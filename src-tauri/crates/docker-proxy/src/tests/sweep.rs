//! Receipts of what another engine client removed: what proves the removal,
//! and everything that does not.
use super::{proxy, run};
use crate::{Error, images::Tag, model::OWNER, proxy::Proxy, sweep::QUESTIONS};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const STAMP: &str = "io.github.nrubinmosin.luna.receipt";
const IMAGES: &str = "GET /images/json";
const NETWORKS: &str = "GET /networks?";
const VOLUMES: &str = "GET /volumes?";
const INFO: &str = "GET /info";
const LONG: Duration = Duration::from_secs(600);

#[derive(Clone)]
enum Answer {
    Json(u16, Value),
    /// The connection ends in the middle of the body.
    Cut(Value),
    /// The connection ends with no answer at all.
    Lost,
    /// These bytes, and the connection ends.
    Raw(String),
}
use Answer::{Cut, Json, Lost, Raw};
type Hook = Box<dyn FnOnce() + Send>;

/// An engine that answers by the start of the request, the longest match
/// first, and with 404 for the rest. Each connection has its own thread, so
/// that a hook can use the proxy while an answer is already decided.
#[derive(Default)]
struct Engine {
    answers: Mutex<BTreeMap<String, Answer>>,
    hooks: Mutex<BTreeMap<String, Hook>>,
    calls: Mutex<Vec<String>>,
}
impl Engine {
    fn start(root: &Path) -> Arc<Self> {
        let engine = Arc::new(Self::default());
        let listener = UnixListener::bind(root.join("engine")).unwrap();
        let shared = engine.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let engine = shared.clone();
                std::thread::spawn(move || engine.serve(stream.unwrap()));
            }
        });
        engine
    }
    fn say(&self, request: &str, answer: Answer) {
        self.answers.lock().unwrap().insert(request.into(), answer);
    }
    /// Runs `hook` once, after the answer to `request` is decided and before
    /// it is sent: what the proxy then reads is already old.
    fn meanwhile(&self, request: &str, hook: impl FnOnce() + Send + 'static) {
        self.hooks.lock().unwrap().insert(request.into(), Box::new(hook));
    }
    fn calls(&self, request: &str) -> usize {
        self.calls.lock().unwrap().iter().filter(|call| call.starts_with(request)).count()
    }
    fn serve(&self, stream: UnixStream) {
        let mut reader = BufReader::new(stream);
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut head).unwrap(), 0)
        }
        let size = head.lines().find_map(|s| s.strip_prefix("Content-Length: ")).unwrap().parse::<usize>().unwrap();
        let mut body = vec![0; size];
        reader.read_exact(&mut body).unwrap();
        let request = head.lines().next().unwrap().replace("/v1.45", "").replace(" HTTP/1.1", "");
        self.calls.lock().unwrap().push(request.clone());
        let answer = {
            let answers = self.answers.lock().unwrap();
            answers.iter().rev().find(|(key, _)| request.starts_with(*key)).map_or(Json(404, json!({})), |(_, answer)| answer.clone())
        };
        let hook = {
            let mut hooks = self.hooks.lock().unwrap();
            let key = hooks.keys().find(|key| request.starts_with(*key)).cloned();
            key.and_then(|key| hooks.remove(&key))
        };
        if let Some(hook) = hook {
            hook()
        }
        // The proxy hangs up on an error before it has read the body.
        let _ = match answer {
            // A volume is made with the labels it was asked for.
            Json(201, Value::Null) => crate::wire::reply(reader.get_mut(), 201, &body),
            Json(status, value) => crate::wire::reply(reader.get_mut(), status, value.to_string().as_bytes()),
            Cut(value) => {
                let text = value.to_string();
                write!(reader.get_mut(), "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}", text.len(), &text[..text.len() / 2])
            }
            Lost => Ok(()),
            Raw(text) => reader.get_mut().write_all(text.as_bytes()),
        };
    }
}

fn state(root: &Path, file: &str) -> Value {
    serde_json::from_slice(&std::fs::read(root.join(file)).unwrap()).unwrap()
}
fn image(c: &str) -> String {
    format!("sha256:{}", c.repeat(64))
}
fn tagged(root: &Path, tags: &[(&str, &str)]) -> (Arc<Proxy>, Arc<Engine>) {
    let tags = tags.iter().map(|(name, id)| (Tag::parse(name).unwrap().0, image(id))).collect::<BTreeMap<_, _>>();
    std::fs::write(root.join("images.json"), json!({"environment":"guest","tags":tags}).to_string()).unwrap();
    let (p, engine) = (Arc::new(proxy(root)), Engine::start(root));
    engine.say(INFO, store("overlayfs", true));
    p.images.learn_store().unwrap();
    (p, engine)
}
fn store(driver: &str, containerd: bool) -> Answer {
    let kind = if containerd { ["driver-type", "io.containerd.snapshotter.v1"] } else { ["Backing Filesystem", "extfs"] };
    Json(200, json!({"Driver":driver,"DriverStatus":[kind]}))
}
fn received(root: &Path, networks: &[String], volumes: Value) -> (Arc<Proxy>, Arc<Engine>) {
    let receipts = json!({"environment":"guest","containers":[],"networks":networks,"volumes":volumes,"execs":{}});
    std::fs::write(root.join("receipts.json"), receipts.to_string()).unwrap();
    (Arc::new(proxy(root)), Engine::start(root))
}
fn volume(name: &str, stamp: &str) -> Value {
    json!({"Name":name,"Driver":"local","Labels":{OWNER:"guest",STAMP:stamp}})
}

#[test]
fn a_tag_receipt_outlives_every_answer_that_proves_nothing() {
    let root = tempfile::tempdir().unwrap();
    let (p, engine) = tagged(root.path(), &[("app", "a")]);
    let inspect = "GET /images/docker.io/library/app:latest/json";
    let here = json!([{"Id":image("a"),"RepoTags":["app:latest"]}]);
    let before = state(root.path(), "images.json");
    // The engine does not know the name when asked for it, so that only the
    // list stands between the receipt and its end.
    for list in [
        Json(500, json!({})),
        Json(404, json!({})),
        Json(204, Value::Null),
        Json(200, Value::Null),
        Json(200, json!({})),
        Json(200, json!([null])),
        Json(200, json!([{"RepoTags":[]}])),
        Json(200, json!([{"Id":"short","RepoTags":[]}])),
        Json(200, json!([{"Id":image("b")}])),
        Json(200, json!([{"Id":image("b"),"RepoTags":"app:latest"}])),
        Json(200, json!([{"Id":image("b"),"RepoTags":[1]}])),
        Cut(json!([{"Id":image("b"),"RepoTags":["other:latest"]}])),
        Lost,
    ] {
        engine.say(IMAGES, list);
        assert!(p.images.sweep().is_err());
        assert_eq!(state(root.path(), "images.json"), before);
    }
    assert_eq!(engine.calls(inspect), 0);
    // A whole list without the name is not enough either.
    engine.say(IMAGES, Json(200, json!([])));
    for answer in [Json(500, json!({})), Json(200, json!({})), Json(200, json!({"Id":"short"})), Cut(json!({"Id":image("b")})), Lost] {
        engine.say(inspect, answer);
        assert!(p.images.sweep().is_err());
        assert_eq!(state(root.path(), "images.json"), before);
    }
    engine.say(inspect, Json(200, json!({"Id":image("a")})));
    p.images.sweep().unwrap();
    engine.say(IMAGES, Json(200, here));
    let asked = engine.calls(inspect);
    p.images.sweep().unwrap();
    assert_eq!(engine.calls(inspect), asked, "a listed tag needs no second question");
    assert_eq!(state(root.path(), "images.json"), before);
    // Still the environment's: it can write the name again.
    p.images.reserve([Tag::parse("app").unwrap()].into()).unwrap();
}

#[test]
fn a_removed_tag_leaves_no_right_to_the_next_image_under_its_name() {
    let root = tempfile::tempdir().unwrap();
    let (p, engine) = tagged(root.path(), &[("gone", "a"), ("moved", "a"), ("kept", "a"), ("registry.example:5000/x/kept:1", "b")]);
    engine.say(
        IMAGES,
        Json(
            200,
            json!([
                {"Id":image("a"),"RepoTags":["kept:latest"]},
                {"Id":image("b"),"RepoTags":["registry.example:5000/x/kept:1","<none>:<none>",format!("pinned@{}", image("b"))]},
                {"Id":image("c"),"RepoTags":["moved:latest"]},
                {"Id":image("d"),"RepoTags":null},
            ]),
        ),
    );
    engine.say("GET /images/docker.io/library/moved:latest/json", Json(200, json!({"Id":image("c")})));
    p.images.sweep().unwrap();
    assert_eq!(
        state(root.path(), "images.json")["tags"],
        json!({"docker.io/library/kept:latest":image("a"),"registry.example:5000/x/kept:1":image("b")})
    );
    // Another client now uses both names for the very image the receipts named.
    for p in [&*p, &proxy(root.path())] {
        for name in ["gone", "moved"] {
            engine.say(
                &format!("GET /images/docker.io/library/{name}:latest/json"),
                Json(200, json!({"Id":image("a"),"RepoTags":[format!("{name}:latest")]})),
            );
            assert!(matches!(p.images.reserve([Tag::parse(name).unwrap()].into()), Err(Error::Denied("foreign image name"))));
            assert!(run(p, "DELETE", &format!("/images/{name}"), &[]).starts_with("HTTP/1.1 404 "));
        }
    }
    assert_eq!(engine.calls("DELETE"), 0);
}

#[test]
fn a_tag_written_while_the_engine_answers_keeps_its_receipt() {
    let name = || Tag::parse("app").unwrap();
    let inspect = "GET /images/docker.io/library/app:latest/json";
    // The old answers say the tag is gone. The environment has written it
    // again since, as the same image, before the proxy reads them.
    for (request, id) in [(IMAGES, "a"), (inspect, "a"), (IMAGES, "b"), (inspect, "b")] {
        let root = tempfile::tempdir().unwrap();
        let (p, engine) = tagged(root.path(), &[("app", "a")]);
        engine.say(IMAGES, Json(200, json!([])));
        let (images, shared) = (p.images.clone(), engine.clone());
        engine.meanwhile(request, move || {
            let lease = images.reserve([name()].into()).unwrap();
            shared.say(inspect, Json(200, json!({"Id":image(id)})));
            lease.record(&image(id)).unwrap();
            drop(lease);
            shared.say(inspect, Json(404, json!({})));
        });
        p.images.sweep().unwrap();
        assert_eq!(state(root.path(), "images.json")["tags"], json!({name().0:image(id)}), "{request}");
        // Nothing holds the receipt once the tag is gone for real.
        p.images.sweep().unwrap();
        assert_eq!(state(root.path(), "images.json")["tags"], json!({}));
    }
    // An operation that began before the pass and is not over.
    let root = tempfile::tempdir().unwrap();
    let (p, engine) = tagged(root.path(), &[("app", "a")]);
    engine.say(IMAGES, Json(200, json!([])));
    let lease = p.images.reserve([name()].into()).unwrap();
    p.images.sweep().unwrap();
    assert_eq!(state(root.path(), "images.json")["tags"], json!({name().0:image("a")}));
    drop(lease);
}

#[test]
fn removed_images_give_their_places_under_the_tag_limit_back() {
    let root = tempfile::tempdir().unwrap();
    let names = (0..4096).map(|i| format!("image{i}")).collect::<Vec<_>>();
    let (p, engine) = tagged(root.path(), &names.iter().map(|name| (name.as_str(), "a")).collect::<Vec<_>>());
    engine.say(IMAGES, Json(200, json!([{"Id":image("a"),"RepoTags":["image0:latest"]}])));
    let new = || [Tag::parse("new").unwrap()].into();
    assert!(matches!(p.images.reserve(new()), Err(Error::Denied("image receipt limit reached"))));
    p.images.sweep().unwrap();
    p.images.reserve(new()).unwrap();
    for _ in 1..names.len().div_ceil(QUESTIONS) {
        p.images.sweep().unwrap();
    }
    assert_eq!(state(root.path(), "images.json")["tags"], json!({"docker.io/library/image0:latest":image("a")}));
}

#[test]
fn a_network_receipt_goes_only_with_the_network() {
    let root = tempfile::tempdir().unwrap();
    let [kept, gone, made] = ["a", "b", "c"].map(|c| c.repeat(64));
    let (p, engine) = received(root.path(), &[kept.clone(), gone.clone()], json!({}));
    let network = |id: &str| json!({"Id":id,"Name":"app","Driver":"bridge","Labels":{OWNER:"guest"}});
    let inspect = format!("GET /networks/{gone}");
    let networks = || state(root.path(), "receipts.json")["networks"].clone();
    for list in [
        Json(500, json!({})),
        Json(404, json!({})),
        Json(200, Value::Null),
        Json(200, json!({})),
        Json(200, json!([network(&kept), {"Name":"app"}])),
        Json(200, json!([network("short")])),
        Cut(json!([network(&kept)])),
        Lost,
    ] {
        engine.say(NETWORKS, list);
        assert!(p.sweep_networks().is_err());
        assert_eq!(networks(), json!([kept, gone]));
    }
    assert_eq!(engine.calls(&inspect), 0);
    engine.say(NETWORKS, Json(200, json!([network(&kept)])));
    for answer in [Json(500, json!({})), Cut(network(&gone)), Lost] {
        engine.say(&inspect, answer);
        assert!(p.sweep_networks().is_err());
        assert_eq!(networks(), json!([kept, gone]));
    }
    engine.say(&inspect, Json(200, network(&gone)));
    p.sweep_networks().unwrap();
    assert_eq!(networks(), json!([kept, gone]));

    // Removed. The environment makes another one while the list is on its way.
    engine.say(&inspect, Json(404, json!({})));
    engine.say("POST /networks/create", Json(201, json!({"Id":made})));
    let creator = p.clone();
    engine.meanwhile(NETWORKS, move || {
        assert!(run(&creator, "POST", "/networks/create", br#"{"Name":"app"}"#).starts_with("HTTP/1.1 201 "));
    });
    p.sweep_networks().unwrap();
    assert_eq!(networks(), json!([kept, made]));
    // Another client's network under the old name has another ID.
    engine.say("GET /networks/app", Json(200, network(&"d".repeat(64))));
    assert!(run(&p, "DELETE", "/networks/app", &[]).starts_with("HTTP/1.1 404 "));
    assert_eq!(engine.calls("DELETE"), 0);
}

#[test]
fn a_volume_receipt_outlives_every_answer_that_proves_nothing() {
    let root = tempfile::tempdir().unwrap();
    let (p, engine) = received(root.path(), &[], json!({"data":"stamp"}));
    let inspect = "GET /volumes/data";
    let volumes = || state(root.path(), "receipts.json")["volumes"].clone();
    for list in [
        Json(500, json!({})),
        Json(404, json!({})),
        Json(200, Value::Null),
        Json(200, json!([])),
        Json(200, json!({"Warnings":null})),
        Json(200, json!({"Volumes":{}})),
        Json(200, json!({"Volumes":[{}]})),
        Json(200, json!({"Volumes":[{"Name":"data"}]})),
        Json(200, json!({"Volumes":[],"Warnings":["a driver did not answer"]})),
        Json(200, json!({"Volumes":[],"Warnings":"odd"})),
        Cut(json!({"Volumes":[volume("other", "x")]})),
        Lost,
    ] {
        engine.say(VOLUMES, list);
        assert!(p.sweep_volumes(Duration::ZERO).is_err());
        assert_eq!(volumes(), json!({"data":"stamp"}));
    }
    assert_eq!(engine.calls(inspect), 0);
    engine.say(VOLUMES, Json(200, json!({"Volumes":null,"Warnings":[]})));
    for answer in [Json(500, json!({})), Json(200, volume("other", "x")), Json(200, json!({"Name":"data"})), Cut(volume("data", "x")), Lost]
    {
        engine.say(inspect, answer);
        assert!(p.sweep_volumes(Duration::ZERO).is_err());
        assert_eq!(volumes(), json!({"data":"stamp"}));
    }
    engine.say(inspect, Json(200, volume("data", "stamp")));
    p.sweep_volumes(Duration::ZERO).unwrap();
    engine.say(VOLUMES, Json(200, json!({"Volumes":[volume("data", "stamp")],"Warnings":null})));
    p.sweep_volumes(Duration::ZERO).unwrap();
    assert_eq!(volumes(), json!({"data":"stamp"}));
}

#[test]
fn a_removed_volume_leaves_no_right_to_the_next_one_under_its_name() {
    let root = tempfile::tempdir().unwrap();
    let (p, engine) = received(root.path(), &[], json!({"gone":"old","reused":"old","kept":"stamp"}));
    // The labels copied, all but the stamp, and none at all.
    for other in [volume("reused", "other"), json!({"Name":"reused","Driver":"local","Labels":null})] {
        engine.say("GET /volumes/reused", Json(200, other.clone()));
        assert!(run(&p, "DELETE", "/volumes/reused", &[]).starts_with("HTTP/1.1 404 "));
        engine.say(VOLUMES, Json(200, json!({"Volumes":[volume("kept", "stamp"), other]})));
        p.sweep_volumes(LONG).unwrap();
        assert_eq!(state(root.path(), "receipts.json")["volumes"].as_object().unwrap().len(), 3);
    }
    p.sweep_volumes(Duration::ZERO).unwrap();
    assert_eq!(state(root.path(), "receipts.json")["volumes"], json!({"kept":"stamp"}));
    assert_eq!(engine.calls("GET /volumes/kept"), 0);
    for p in [&*p, &proxy(root.path())] {
        assert!(run(p, "DELETE", "/volumes/reused", &[]).starts_with("HTTP/1.1 404 "));
    }
    assert_eq!(engine.calls("DELETE"), 0);
}

#[test]
fn a_volume_still_being_made_keeps_its_receipt() {
    let root = tempfile::tempdir().unwrap();
    let (p, engine) = received(root.path(), &[], json!({}));
    engine.say(VOLUMES, Json(200, json!({"Volumes":[]})));
    engine.say("POST /volumes/create", Lost);
    assert!(!run(&p, "POST", "/volumes/create", br#"{"Name":"late"}"#).starts_with("HTTP/1.1 201 "));
    let receipt = || state(root.path(), "receipts.json")["volumes"]["late"].clone();
    let stamp = receipt();
    // The engine does not know the volume yet, and says so.
    p.sweep_volumes(LONG).unwrap();
    p.sweep_volumes(LONG).unwrap();
    assert!(stamp.is_string() && receipt() == stamp);
    let made = volume("late", stamp.as_str().unwrap());
    engine.say("GET /volumes/late", Json(200, made));
    assert!(run(&p, "GET", "/volumes/late", &[]).starts_with("HTTP/1.1 200 "));

    // Gone long enough, but made anew while the engine's last word was on its way.
    engine.say("GET /volumes/late", Json(404, json!({})));
    engine.say("POST /volumes/create", Lost);
    let creator = p.clone();
    engine.meanwhile("GET /volumes/late", move || {
        run(&creator, "POST", "/volumes/create", br#"{"Name":"late"}"#);
    });
    p.sweep_volumes(Duration::ZERO).unwrap();
    let anew = receipt();
    assert!(anew.is_string() && anew != stamp);
    // Its own wait starts over, whatever the one before it had behind it.
    let grace = Duration::from_millis(400);
    std::thread::sleep(grace);
    p.sweep_volumes(grace).unwrap();
    assert_eq!(receipt(), anew);
    std::thread::sleep(grace);
    p.sweep_volumes(grace).unwrap();
    assert!(receipt().is_null());
}

#[test]
fn without_receipts_the_engine_is_not_asked() {
    let root = tempfile::tempdir().unwrap();
    let (p, engine) = received(root.path(), &[], json!({}));
    p.sweep(0);
    assert_eq!(engine.calls(""), 0);
}

#[test]
fn tags_have_their_turn_every_ten_minutes_and_the_rest_every_minute() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("images.json"), json!({"environment":"guest","tags":{"app":image("a")}}).to_string()).unwrap();
    let (p, engine) = received(root.path(), &["a".repeat(64)], json!({"data":"stamp"}));
    for minute in 0..20 {
        p.sweep(minute);
        assert_eq!(engine.calls(IMAGES) as u64, minute / 10 + 1);
    }
    assert_eq!([NETWORKS, VOLUMES].map(|list| engine.calls(list)), [20, 20]);
}

/// The three kinds of receipt, each with `QUESTIONS` + 2 of them that the
/// engine's list lacks: the proxy, its engine, the question about one of them
/// by number, a pass, and how many receipts are left.
type Kind = (Arc<Proxy>, Arc<Engine>, fn(usize) -> String, fn(&Proxy) -> crate::Result<()>, fn(&Path) -> usize);
const MANY: usize = QUESTIONS + 2;
fn kinds(roots: &[tempfile::TempDir; 3]) -> [Kind; 3] {
    let names = (0..MANY).map(|i| format!("app{i:03}")).collect::<Vec<_>>();
    let (tags, tags_engine) = tagged(roots[0].path(), &names.iter().map(|name| (name.as_str(), "a")).collect::<Vec<_>>());
    tags_engine.say(IMAGES, Json(200, json!([])));
    let (networks, networks_engine) = received(roots[1].path(), &(0..MANY).map(|i| format!("{i:064x}")).collect::<Vec<_>>(), json!({}));
    networks_engine.say(NETWORKS, Json(200, json!([])));
    let stamps = names.iter().map(|name| (name.clone(), json!("stamp"))).collect::<serde_json::Map<_, _>>();
    let (volumes, volumes_engine) = received(roots[2].path(), &[], stamps.into());
    volumes_engine.say(VOLUMES, Json(200, json!({"Volumes":[]})));
    [
        (
            tags,
            tags_engine,
            |i| format!("GET /images/docker.io/library/app{i:03}:latest/json"),
            |p| p.images.sweep(),
            |root| state(root, "images.json")["tags"].as_object().unwrap().len(),
        ),
        (
            networks,
            networks_engine,
            |i| format!("GET /networks/{i:064x}"),
            |p| p.sweep_networks(),
            |root| state(root, "receipts.json")["networks"].as_array().unwrap().len(),
        ),
        (
            volumes,
            volumes_engine,
            |i| format!("GET /volumes/app{i:03}"),
            |p| p.sweep_volumes(Duration::ZERO),
            |root| state(root, "receipts.json")["volumes"].as_object().unwrap().len(),
        ),
    ]
}

#[test]
fn a_pass_asks_so_many_questions_and_the_next_goes_on_behind_them() {
    let roots = std::array::from_fn(|_| tempfile::tempdir().unwrap());
    for ((p, engine, question, pass, left), root) in kinds(&roots).into_iter().zip(&roots) {
        let asked = || (0..MANY).map(|i| engine.calls(&question(i))).collect::<Vec<_>>();
        // The engine never has an answer for as many as one pass can ask.
        for i in 0..QUESTIONS {
            engine.say(&question(i), Json(500, json!({})));
        }
        assert!(pass(&p).is_err());
        assert_eq!(asked(), [vec![1; QUESTIONS], vec![0; 2]].concat());
        assert_eq!(left(root.path()), MANY);
        // Those two are gone, and the round begins again.
        assert!(pass(&p).is_err());
        assert_eq!(asked(), [vec![2; QUESTIONS - 2], vec![1; 4]].concat());
        assert_eq!(left(root.path()), QUESTIONS);
    }
}

#[test]
fn a_failing_object_is_passed_over_and_a_lost_connection_ends_the_pass() {
    let roots = std::array::from_fn(|_| tempfile::tempdir().unwrap());
    for ((p, engine, question, pass, left), root) in kinds(&roots).into_iter().zip(&roots) {
        engine.say(&question(0), Json(500, json!({})));
        engine.say(&question(1), Json(200, json!([])));
        engine.say(&question(4), Lost);
        assert!(pass(&p).is_err());
        assert_eq!((engine.calls(&question(4)), engine.calls(&question(5))), (1, 0));
        // What the engine did say before it was lost still counts.
        assert_eq!(left(root.path()), MANY - 2);
        // One that always costs the connection holds up nothing either.
        assert!(pass(&p).is_err());
        assert_eq!(left(root.path()), 3);
        assert_eq!(engine.calls(&question(MANY - 1)), 1);
    }
}

#[test]
fn a_tag_receipt_outlives_an_engine_on_another_image_store() {
    let tags = || {
        let root = tempfile::tempdir().unwrap();
        let (p, engine) = tagged(root.path(), &[("app", "a")]);
        engine.say(IMAGES, Json(200, json!([])));
        let kept = move || state(root.path(), "images.json")["tags"].as_object().unwrap().len() == 1;
        (p, engine, kept)
    };
    for other in
        [store("overlay2", false), store("overlayfs", false), store("btrfs", true), Json(500, json!({})), Json(200, json!({})), Lost]
    {
        // Only before the pass asks its questions, and only after them.
        let (p, engine, kept) = tags();
        engine.say(INFO, other.clone());
        let shared = engine.clone();
        engine.meanwhile("GET /images/docker.io", move || shared.say(INFO, store("overlayfs", true)));
        assert!(p.images.sweep().is_err());
        assert!(kept());
        let (p, engine, kept) = tags();
        let (shared, answer) = (engine.clone(), other.clone());
        engine.meanwhile("GET /images/docker.io", move || shared.say(INFO, answer));
        assert!(p.images.sweep().is_err());
        assert!(kept());
        // Back again, an engine that was elsewhere leaves receipts of both.
        engine.say(INFO, store("overlayfs", true));
        assert_eq!(p.images.sweep().is_err(), matches!(other, Json(200, ref info) if info["Driver"].is_string()));
    }
    // One that did not learn its store at the start cannot tell later.
    let root = tempfile::tempdir().unwrap();
    let (_, engine) = tagged(root.path(), &[("app", "a")]);
    engine.say(IMAGES, Json(200, json!([])));
    assert!(proxy(root.path()).images.sweep().is_err());
    assert_eq!(state(root.path(), "images.json")["tags"].as_object().unwrap().len(), 1);
}

#[test]
fn a_list_cut_anywhere_is_never_a_whole_one() {
    let root = tempfile::tempdir().unwrap();
    let (p, engine) = tagged(root.path(), &[("app", "a")]);
    let list = json!([{"Id":image("b"),"RepoTags":["b:latest"]},{"Id":image("a"),"RepoTags":["app:latest"]}]).to_string();
    let (first, rest) = list.split_at(list.find(",{").unwrap());
    let chunks = format!("{:x}\r\n{first}\r\n{:x}\r\n{rest}\r\n", first.len(), rest.len());
    let ok = "HTTP/1.1 200 OK\r\n";
    // Up to the last byte of the list, the engine's word on `app` is missing.
    for (head, body) in [
        (format!("{ok}Content-Length: {}\r\n\r\n", list.len()), &list),
        (format!("{ok}Transfer-Encoding: chunked\r\n\r\n"), &chunks),
        (format!("{ok}Connection: close\r\n\r\n"), &list),
    ] {
        for end in 0..body.len() {
            engine.say(IMAGES, Raw(format!("{head}{}", &body[..end])));
            assert!(p.images.sweep().is_err(), "{head}{}", &body[..end]);
        }
        for end in 0..head.len() {
            engine.say(IMAGES, Raw(head[..end].into()));
            assert!(p.images.sweep().is_err(), "{}", &head[..end]);
        }
    }
    assert_eq!(engine.calls("GET /images/docker.io"), 0);
    engine.say(IMAGES, Raw(format!("{ok}Transfer-Encoding: chunked\r\n\r\n{chunks}0\r\n\r\n")));
    p.images.sweep().unwrap();
    assert_eq!(state(root.path(), "images.json")["tags"].as_object().unwrap().len(), 1);
}

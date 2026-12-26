use super::{
    Error,
    model::{self, OWNER, parse},
    proxy::Proxy,
    server::exchange,
    strict,
};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::unix::{
    fs::symlink,
    net::{UnixListener, UnixStream},
};
use std::path::Path;
use std::thread;

mod logs;
mod sweep;

fn proxy(root: &Path) -> Proxy {
    let config=strict(br#"{"environment":"guest","environment_name":"work","default_network":"guest-net","gid":1000,"control_uid":1001,"guest_work":"/guest/work","work_volume":"work","socket_volume":"ipc","private_volumes":["management","exe","state"]}"#).unwrap();
    Proxy::new(config, root.join("engine"), root.into(), root.join("work")).unwrap()
}

fn run(p: &Proxy, method: &str, path: &str, data: &[u8]) -> String {
    let (mut client, server) = UnixStream::pair().unwrap();
    write!(client, "{method} /v1.45{path} HTTP/1.1\r\nHost: test\r\nContent-Length: {}\r\n\r\n", data.len()).unwrap();
    client.write_all(data).unwrap();
    client.shutdown(Shutdown::Write).unwrap();
    exchange(server, p);
    let mut reply = String::new();
    client.read_to_string(&mut reply).unwrap();
    reply
}
fn clean_image() -> (u16, Value) {
    (200, json!({"Id":format!("sha256:{}","f".repeat(64)),"Config":{"Labels":null}}))
}
fn created(key: &str) -> (u16, Value) {
    (200, json!({"Id":key,"Image":clean_image().1["Id"]}))
}
pub(crate) fn fake(root: &Path, replies: Vec<(u16, Value)>) -> thread::JoinHandle<Vec<String>> {
    let (count, mut replies) = (replies.len(), replies.into_iter());
    answering(root, count, move |_| replies.next().unwrap())
}
/// An engine that answers `count` requests by what each one says.
fn answering(root: &Path, count: usize, mut answer: impl FnMut(&str) -> (u16, Value) + Send + 'static) -> thread::JoinHandle<Vec<String>> {
    let listener = UnixListener::bind(root.join("engine")).unwrap();
    thread::spawn(move || {
        (0..count)
            .map(|_| {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream);
                let mut req = String::new();
                while !req.ends_with("\r\n\r\n") {
                    assert_ne!(reader.read_line(&mut req).unwrap(), 0)
                }
                let size = req.lines().find_map(|s| s.strip_prefix("Content-Length: ")).unwrap().parse::<usize>().unwrap();
                let mut body = vec![0; size];
                reader.read_exact(&mut body).unwrap();
                req.push_str(&String::from_utf8(body).unwrap());
                let (code, reply) = answer(&req);
                // The proxy discards an engine error immediately after the
                // status line and headers. Its peer can close during the body.
                if let Err(e) = super::wire::reply(reader.get_mut(), code, format!("{reply}\n").as_bytes()) {
                    assert!(code >= 400 && e.kind() == std::io::ErrorKind::BrokenPipe, "{e}");
                }
                req
            })
            .collect()
    })
}

#[test]
fn info_includes_the_compose_event_clock_but_no_host_details() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let expected = json!({
        "OSType":"linux", "Architecture":"x86_64", "ServerVersion":"29.10.1",
        "NCPU":4, "MemTotal":8589934592_u64, "SystemTime":"2026-12-15T13:02:09.123456789+03:00",
    });
    let mut engine = expected.clone();
    engine["Name"] = json!("host");
    engine["DockerRootDir"] = json!("/var/lib/docker");
    engine["HTTPProxy"] = json!("http://private.example");
    engine["Containers"] = json!(17);
    engine["Swarm"] = json!({"ControlAvailable":true});
    let server = fake(root.path(), vec![(200, engine)]);
    let reply = run(&p, "GET", "/info", &[]);
    let (headers, body) = reply.split_once("\r\n\r\n").unwrap();
    assert!(headers.starts_with("HTTP/1.1 200"));
    assert_eq!(serde_json::from_str::<Value>(body).unwrap(), expected);
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn volume_remove_force_succeeds_locally_without_a_receipt() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    // There is no engine socket. Names without a receipt can leave no trace upstream.
    for query in ["force=1", "force=true", "force=t"] {
        for name in ["missing", "foreign", "management"] {
            let reply = run(&p, "DELETE", &format!("/volumes/{name}?{query}"), &[]);
            assert!(reply.starts_with("HTTP/1.1 204 "), "{reply}");
            assert_eq!(reply.split_once("\r\n\r\n").unwrap().1, "");
        }
    }
    for query in ["", "?force=", "?force=0", "?force=No", "?force=%20FALSE%20", "?force=none"] {
        assert!(run(&p, "DELETE", &format!("/volumes/missing{query}"), &[]).starts_with("HTTP/1.1 404 "), "{query}");
    }
    assert!(run(&p, "GET", "/volumes/foreign?force=1", &[]).starts_with("HTTP/1.1 404 "));
    assert!(run(&p, "DELETE", "/volumes/foreign?force=1&extra=1", &[]).starts_with("HTTP/1.1 403 "));
}

#[test]
fn volume_remove_force_checks_stale_receipts_without_deleting() {
    let root = tempfile::tempdir().unwrap();
    let receipts = json!({"environment":"guest","containers":[],"networks":[],"volumes":{"gone":"old","reused":"old"},"execs":{}});
    std::fs::write(root.path().join("receipts.json"), receipts.to_string()).unwrap();
    let p = proxy(root.path());
    let foreign = json!({"Name":"reused","Driver":"local","Labels":{OWNER:"guest","io.github.nrubinmosin.luna.receipt":"other"}});
    let server =
        fake(root.path(), vec![(404, Value::Null), (200, foreign.clone()), (200, foreign), (500, Value::Null), (500, Value::Null)]);
    let gone = run(&p, "DELETE", "/volumes/gone?force=1", &[]);
    assert!(gone.starts_with("HTTP/1.1 204 "));
    assert_eq!(run(&p, "DELETE", "/volumes/reused?force=1", &[]), gone);
    assert!(run(&p, "DELETE", "/volumes/reused", &[]).starts_with("HTTP/1.1 404 "));
    assert_eq!(run(&p, "DELETE", "/volumes/reused?force=1", &[]), gone);
    assert!(run(&p, "DELETE", "/volumes/reused", &[]).starts_with("HTTP/1.1 502 "));
    let requests = server.join().unwrap();
    assert!(requests[0].starts_with("GET /v1.45/volumes/gone "));
    assert!(requests[1..].iter().all(|request| request.starts_with("GET /v1.45/volumes/reused ")));
    assert!(run(&p, "DELETE", "/volumes/gone", &[]).starts_with("HTTP/1.1 404 "));
    let receipts: Value = serde_json::from_slice(&std::fs::read(root.path().join("receipts.json")).unwrap()).unwrap();
    assert_eq!(receipts["volumes"], json!({"reused":"old"}));
}

#[test]
fn volume_remove_force_keeps_owned_volume_conflicts() {
    let root = tempfile::tempdir().unwrap();
    let receipts = json!({"environment":"guest","containers":[],"networks":[],"volumes":{"owned":"stamp"},"execs":{}});
    std::fs::write(root.path().join("receipts.json"), receipts.to_string()).unwrap();
    let p = proxy(root.path());
    let owned = json!({"Name":"owned","Driver":"local","Labels":{OWNER:"guest","io.github.nrubinmosin.luna.receipt":"stamp"}});
    let inactive = json!({"Swarm":{"LocalNodeState":"inactive","ControlAvailable":false}});
    let server = fake(
        root.path(),
        vec![
            (200, owned.clone()),
            (200, inactive.clone()),
            (409, json!({"message":"volume is in use"})),
            (200, owned.clone()),
            (200, inactive.clone()),
            (502, Value::Null),
            (200, owned),
            (200, inactive),
            (204, Value::Null),
        ],
    );
    let reply = run(&p, "DELETE", "/volumes/owned?force=1", &[]);
    assert!(reply.starts_with("HTTP/1.1 409 ") && reply.contains("resource conflict"), "{reply}");
    assert!(run(&p, "DELETE", "/volumes/owned?force=1", &[]).starts_with("HTTP/1.1 502 "));
    assert!(run(&p, "DELETE", "/volumes/owned?force=1", &[]).starts_with("HTTP/1.1 204 "));
    let requests = server.join().unwrap();
    let (removals, remainder) = requests.as_chunks::<3>();
    assert!(remainder.is_empty());
    for [inspect, info, delete] in removals {
        assert!(inspect.starts_with("GET /v1.45/volumes/owned "));
        assert!(info.starts_with("GET /v1.45/info "));
        assert!(delete.starts_with("DELETE /v1.45/volumes/owned "));
    }
    assert!(run(&p, "DELETE", "/volumes/owned", &[]).starts_with("HTTP/1.1 404 "));
}

#[test]
fn volume_remove_force_retires_receipt_when_delete_reports_missing() {
    let root = tempfile::tempdir().unwrap();
    let receipts = json!({"environment":"guest","containers":[],"networks":[],"volumes":{"gone":"stamp"},"execs":{}});
    std::fs::write(root.path().join("receipts.json"), receipts.to_string()).unwrap();
    let p = proxy(root.path());
    let owned = json!({"Name":"gone","Driver":"local","Labels":{OWNER:"guest","io.github.nrubinmosin.luna.receipt":"stamp"}});
    let inactive = json!({"Swarm":{"LocalNodeState":"inactive","ControlAvailable":false}});
    let server = fake(root.path(), vec![(200, owned), (200, inactive), (404, Value::Null)]);
    assert!(run(&p, "DELETE", "/volumes/gone?force=1", &[]).starts_with("HTTP/1.1 204 "));
    assert!(server.join().unwrap()[2].starts_with("DELETE /v1.45/volumes/gone "));
    let p = proxy(root.path());
    assert!(run(&p, "DELETE", "/volumes/gone", &[]).starts_with("HTTP/1.1 404 "));
}

#[test]
fn volume_remove_and_prune_refuse_swarm_managers() {
    let root = tempfile::tempdir().unwrap();
    let receipts = json!({"environment":"guest","containers":[],"networks":[],"volumes":{"owned":"stamp"},"execs":{}});
    std::fs::write(root.path().join("receipts.json"), receipts.to_string()).unwrap();
    let p = proxy(root.path());
    let owned = json!({"Name":"owned","Driver":"local","Labels":{OWNER:"guest","io.github.nrubinmosin.luna.receipt":"stamp"}});
    let manager = json!({"Swarm":{"LocalNodeState":"active","ControlAvailable":true}});
    let server =
        fake(root.path(), vec![(200, owned.clone()), (200, manager.clone()), (200, owned), (200, manager.clone()), (200, manager)]);
    for (method, path) in [
        ("DELETE", "/volumes/owned"),
        ("DELETE", "/volumes/owned?force=1"),
        ("POST", "/volumes/prune?filters=%7B%22all%22%3A%5B%22true%22%5D%7D"),
    ] {
        let reply = run(&p, method, path, &[]);
        assert!(reply.starts_with("HTTP/1.1 403 ") && reply.contains("volume removal is unavailable on a Swarm manager"), "{reply}");
    }
    let requests = server.join().unwrap();
    for (request, expected) in requests.iter().zip(["/volumes/owned", "/info", "/volumes/owned", "/info", "/info"]) {
        assert!(request.starts_with(&format!("GET /v1.45{expected} ")), "{request}");
    }
}

#[test]
fn volume_prune_requires_current_swarm_status() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let inactive = json!({"Swarm":{"LocalNodeState":"inactive","ControlAvailable":false}});
    let server = fake(root.path(), vec![(500, Value::Null), (200, json!({"Swarm":{}})), (200, inactive), (200, json!({"Volumes":[]}))]);
    let prune = "/volumes/prune?filters=%7B%22all%22%3A%5B%22true%22%5D%7D";
    for _ in 0..2 {
        assert!(run(&p, "POST", prune, &[]).starts_with("HTTP/1.1 502 "));
    }
    let reply = run(&p, "POST", prune, &[]);
    assert!(reply.starts_with("HTTP/1.1 200 ") && reply.contains(r#""VolumesDeleted":[]"#), "{reply}");
    let requests = server.join().unwrap();
    assert!(requests[..3].iter().all(|request| request.starts_with("GET /v1.45/info ")));
    assert!(requests[3].starts_with("GET /v1.45/volumes?"));
}

/// Docker Desktop with a clean image and no volume of any name.
fn without_volumes(req: &str) -> (u16, Value) {
    let (head, body) = req.split_once("\r\n\r\n").unwrap();
    let key = "f".repeat(64);
    match head.split(' ').take(2).collect::<Vec<_>>()[..] {
        ["GET", path] if path.starts_with("/v1.45/volumes/") => (404, Value::Null),
        ["GET", path] if path.starts_with("/v1.45/images/") => clean_image(),
        ["GET", "/v1.45/info"] => (200, json!({"OperatingSystem":"Docker Desktop","KernelVersion":"7.0.14-linuxkit"})),
        ["GET", _] => created(&key),
        ["POST", "/v1.45/volumes/create"] => {
            let mut volume = serde_json::from_str::<Value>(body).unwrap();
            volume["Driver"] = "local".into();
            (201, volume)
        }
        _ => (201, json!({"Id":key})),
    }
}
fn posted(calls: &[String]) -> Vec<Value> {
    let bodies = calls.iter().filter(|call| call.starts_with("POST ")).map(|call| call.split_once("\r\n\r\n").unwrap().1);
    bodies.map(|body| serde_json::from_str(body).unwrap()).collect()
}

#[test]
fn cli_and_compose_default_fields_are_modeled() {
    let e: model::Exec = parse(br#"{"Detach":false,"Cmd":["true"]}"#).unwrap();
    assert_eq!(e.Detach, Some(false));
    let mut network: model::Network = parse(br#"{"Name":"app","Scope":"","ConfigOnly":false,"ConfigFrom":null}"#).unwrap();
    network.check("guest").unwrap();
    network.ConfigOnly = Some(true);
    assert!(network.check("guest").is_err());
    network.ConfigOnly = None;
    network.Scope = Some("swarm".into());
    assert!(network.check("guest").is_err());
}

#[test]
fn refusal_before_engine() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    for path in [
        "/plugins",
        "/swarm",
        "/swarm/init",
        "/swarm/join",
        "/services",
        "/secrets",
        "/configs",
        "/nodes",
        "/containers/x/checkpoints",
        "/containers/x/attach/ws",
        "/distribution/x/json",
        "/session",
        "/grpc",
        "/build",
        "/images/create",
        "/images/load",
        "/images/x/tag",
        "/commit",
        "/containers/x/update",
        "/build/prune",
        "/containers/x/stop?t=601",
        "/containers/x/restart?t=-1",
        "/containers/x/kill?t=bad",
    ] {
        assert!(run(&p, "POST", path, &[]).starts_with("HTTP/1.1 403"), "{path}")
    }
    for (method, path) in [("DELETE", "/images/x?force=1"), ("PUT", "/containers/x/archive")] {
        assert!(run(&p, method, path, &[]).starts_with("HTTP/1.1 403"))
    }
    for path in [
        "/containers/json?before=x",
        "/containers/json?since=x",
        "/volumes?limit=1",
        "/networks?limit=2",
        "/containers/json?filters=%7B%22before%22%3A%5B%22x%22%5D%7D",
    ] {
        assert!(run(&p, "GET", path, &[]).starts_with("HTTP/1.1 403"), "{path}")
    }
    for body in [
        r#"{"Image":"i","Image":"j"}"#,
        r#"{"image":"i"}"#,
        r#"{"Image":"i","HostConfig":{"privileged":true}}"#,
        r#"{"Image":"i","HostConfig":{"Extra":0}}"#,
        r#"{"Image":"i","Labels":{"a":"1","\u0061":"2"}}"#,
        r#"{"Image":"i","Labels":{"io.github.nrubinmosin.luna.role":"owner"}}"#,
        r#"{"Image":"i","HostConfig":{"Mounts":[{"Type":"bind","Source":"/guest/work","Target":"/t","Unknown":1}]}}"#,
    ] {
        assert!(run(&p, "POST", "/containers/create", body.as_bytes()).starts_with("HTTP/1.1 403"), "{body}")
    }
    for (path, data) in [
        ("/volumes/create", json!({"Name":"v","Driver":"other"})),
        ("/volumes/create", json!({"Name":"v","DriverOpts":{"o":"bind"}})),
        ("/volumes/create", json!({"Name":"management"})),
        ("/networks/create", json!({"Name":"n","Driver":"host"})),
        ("/networks/create", json!({"Name":"n","Options":{"opt":"1"}})),
    ] {
        assert!(run(&p, "POST", path, data.to_string().as_bytes()).starts_with("HTTP/1.1 403"), "{data}")
    }
    for path in ["/containers/create?name=", "/containers/x/rename?name="] {
        assert!(run(&p, "POST", &format!("{path}{}", "a".repeat(64)), &[]).starts_with("HTTP/1.1 403"))
    }
}

fn prepare(p: &Proxy, host: Value) -> super::Result<(Value, Vec<String>)> {
    let mut c: model::Create = parse(json!({"Image":"i","HostConfig":host}).to_string().as_bytes())?;
    let risks = c.prepare(p, &Default::default(), &mut Default::default())?;
    if risks.is_empty() {
        c.materialize(p)?;
    }
    Ok((serde_json::to_value(c)?, risks))
}

#[test]
fn host_policy() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    for field in [
        json!({"Privileged":true}),
        json!({"CapAdd":["SYS_ADMIN"]}),
        json!({"Devices":[{"PathOnHost":"/dev/x"}]}),
        json!({"DeviceRequests":[{"Count":1}]}),
        json!({"DeviceCgroupRules":["rule"]}),
        json!({"SecurityOpt":["other"]}),
        json!({"Runtime":"custom"}),
    ] {
        assert_eq!(prepare(&p, field.clone()).unwrap().1.len(), 1, "{field}")
    }
    for key in ["NetworkMode", "PidMode", "IpcMode", "UTSMode", "CgroupnsMode", "UsernsMode"] {
        assert_eq!(prepare(&p, json!({key:"host"})).unwrap().1.len(), 1);
        if key != "NetworkMode" {
            assert!(matches!(prepare(&p, json!({key:"container:other"})), Err(Error::Denied("unsupported namespace"))));
        }
    }
    for field in [
        json!({"MaskedPaths":[]}),
        json!({"ReadonlyPaths":[]}),
        json!({"StorageOpt":{"size":"123"}}),
        json!({"Sysctls":{"key":"value"}}),
        json!({"CgroupParent":"parent"}),
        json!({"Links":["other"]}),
        json!({"VolumesFrom":["other"]}),
        json!({"VolumeDriver":"other"}),
        json!({"Binds":["/var/lib/docker/volumes/private:/t"]}),
        json!({"Binds":["/guest/work/../luna:/t"]}),
        json!({"Binds":["/run/docker.sock:/t"]}),
        json!({"Mounts":[{"Type":"volume","Source":"v","Target":"/t","VolumeOptions":{"DriverConfig":{"Name":"other"}}}]}),
    ] {
        assert!(prepare(&p, field.clone()).is_err(), "{field}")
    }
    // Refused by name alone: this proxy has no engine to ask.
    let private = ["management", "exe", "state", "work", "ipc"].map(|source| (source, crate::proxy::VOLUME_TAKEN));
    let (hex, invalid) = ("a".repeat(64), "invalid, reserved or ID-shaped name");
    for (source, why) in private.into_iter().chain([("", invalid), (hex.as_str(), invalid), ("luna-env-x", invalid), ("a/b", invalid)]) {
        for host in [json!({"Binds":[format!("{source}:/t")]}), json!({"Mounts":[{"Type":"volume","Source":source,"Target":"/t"}]})] {
            assert!(matches!(prepare(&p, host), Err(Error::Denied(refused)) if refused == why), "{source:?}");
        }
    }
    assert!(prepare(&p, json!({"SecurityOpt":["no-new-privileges"]})).unwrap().1.is_empty())
}

#[test]
fn a_tmpfs_carries_only_its_size_owner_and_mode() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    for options in ["", "size=64m", "rw,noexec,nosuid,nodev,size=50%", "ro,exec,mode=1777,uid=1000,gid=1000,nr_inodes=10k"] {
        let (sent, risks) = prepare(&p, json!({"Tmpfs":{"/data":options}})).unwrap();
        assert!(risks.is_empty());
        assert_eq!(sent["HostConfig"]["Tmpfs"], json!({"/data":options}));
    }
    for options in ["suid", "dev", "size=", "size=1t", "size=-1", "mode=888", "mode=17777", "uid=root", "mpol=bind:0", "shared", "rw,", " "]
    {
        assert!(matches!(prepare(&p, json!({"Tmpfs":{"/data":options}})), Err(Error::Denied(model::TMPFS_OPTION))), "{options:?}");
    }
    for target in ["/", "data", "/a/../b", "/a//b"] {
        assert!(prepare(&p, json!({"Tmpfs":{target:""}})).is_err(), "{target}");
    }

    let mount = |extra: Value| {
        let mut mount = json!({"Type":"tmpfs","Target":"/data"});
        mount.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        json!({"Mounts":[mount]})
    };
    for extra in [json!({}), json!({"ReadOnly":true}), json!({"TmpfsOptions":{"SizeBytes":67108864,"Mode":0o1777}})] {
        let (sent, risks) = prepare(&p, mount(extra.clone())).unwrap();
        assert!(risks.is_empty());
        assert_eq!(sent["HostConfig"]["Mounts"], mount(extra)["Mounts"]);
    }
    for extra in [
        json!({"Source":"v"}),
        json!({"TmpfsOptions":{"SizeBytes":-1}}),
        json!({"TmpfsOptions":{"Mode":0o10000}}),
        json!({"TmpfsOptions":{"Options":[["suid"]]}}),
        json!({"BindOptions":{}}),
        json!({"VolumeOptions":{}}),
        json!({"Type":"volume","Source":"v","TmpfsOptions":{}}),
        json!({"Type":"bind","Source":"/guest/work/x","TmpfsOptions":{}}),
    ] {
        assert!(prepare(&p, mount(extra.clone())).is_err(), "{extra}");
    }
}

#[test]
fn a_refusal_names_only_the_settings_behind_it() {
    let root = tempfile::tempdir().unwrap();
    // The Docker CLI sends an empty LogConfig with every create.
    let host = json!({"LogConfig":{"Type":"","Config":{}},"Isolation":"default","Sysctls":{"key":"value"}});
    let Err(Error::Refusal(why)) = prepare(&proxy(root.path()), host) else { panic!() };
    assert!(why.contains("(Sysctls)"), "{why}");
    for (name, value) in [
        ("MaskedPaths", json!([])),
        ("ReadonlyPaths", json!([])),
        ("StorageOpt", json!({"size":"1"})),
        ("Annotations", json!({"key":"value"})),
        ("Links", json!(["other"])),
        ("VolumesFrom", json!(["other"])),
        ("CgroupParent", json!("parent")),
        ("Cgroup", json!("x")),
        ("ContainerIDFile", json!("x")),
        ("Isolation", json!("x")),
        ("VolumeDriver", json!("other")),
        ("LogConfig", json!({"Type":"syslog"})),
        ("LogConfig", json!({"Type":"json-file","Config":{"max-size":"1m","tag":"x"}})),
        ("BlkioWeightDevice", json!([{}])),
        ("BlkioDeviceReadBps", json!([{}])),
        ("BlkioDeviceWriteBps", json!([{}])),
        ("BlkioDeviceReadIOps", json!([{}])),
        ("BlkioDeviceWriteIOps", json!([{}])),
    ] {
        let Err(Error::Refusal(why)) = prepare(&proxy(root.path()), json!({name:value})) else { panic!("{name}") };
        assert!(why.contains(&format!("({name})")), "{why}");
    }
}

#[test]
fn a_mount_of_a_free_volume_name_creates_the_volume_first() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    // Both checks look each mount up, and each creation its volume.
    let engine = answering(root.path(), 13, without_volumes);
    let create =
        json!({"Image":"i","HostConfig":{"Binds":["one:/a","one:/b:ro"],"Mounts":[{"Type":"volume","Source":"two","Target":"/c"}]}});
    let answer = run(&p, "POST", "/containers/create", create.to_string().as_bytes());
    assert!(answer.starts_with("HTTP/1.1 201"), "{answer}");
    let receipts: Value = serde_json::from_slice(&std::fs::read(root.path().join("receipts.json")).unwrap()).unwrap();
    let posted = posted(&engine.join().unwrap());
    assert_eq!(posted.len(), 3);
    for (volume, name) in posted.iter().zip(["one", "two"]) {
        assert_eq!(volume["Name"], name);
        assert_eq!(volume["Labels"][OWNER], "guest");
        assert_eq!(volume["Labels"]["io.github.nrubinmosin.luna.receipt"], receipts["volumes"][name]);
    }
    assert_eq!(posted[2]["Image"], "i");
}

#[test]
fn a_mount_never_takes_a_volume_held_outside_the_environment() {
    let foreign = || (200, json!({"Name":"v","Driver":"local","Labels":null}));
    let free = || (404, Value::Null);
    let forged = || (200, json!({"Name":"v","Driver":"local","Labels":{OWNER:"guest"}}));
    for replies in [
        vec![foreign()],
        vec![forged()],
        // Taken while the image is inspected, before the volume is created,
        // and between that check and the creation.
        vec![free(), clean_image(), foreign()],
        vec![free(), clean_image(), free(), foreign()],
        vec![free(), clean_image(), free(), free(), (201, foreign().1)],
    ] {
        let root = tempfile::tempdir().unwrap();
        let engine = fake(root.path(), replies);
        let p = proxy(root.path());
        let answer = run(&p, "POST", "/containers/create", br#"{"Image":"i","HostConfig":{"Binds":["v:/data"]}}"#);
        assert!(answer.starts_with("HTTP/1.1 403") && answer.contains(crate::proxy::VOLUME_TAKEN), "{answer}");
        assert!(engine.join().unwrap().iter().all(|req| !req.contains("/containers/create")));
        assert!(!std::fs::read_to_string(root.path().join("receipts.json")).unwrap_or_default().contains(r#""v""#));
    }
}

#[test]
fn a_volume_whose_creation_got_no_answer_is_still_the_environments() {
    let root = tempfile::tempdir().unwrap();
    let engine = fake(root.path(), vec![(404, Value::Null), (500, Value::Null)]);
    assert!(run(&proxy(root.path()), "POST", "/volumes/create", br#"{"Name":"v"}"#).starts_with("HTTP/1.1 5"));
    let mut made = posted(&engine.join().unwrap()).remove(0);
    made["Driver"] = "local".into();
    std::fs::remove_file(root.path().join("engine")).unwrap();
    let engine = fake(root.path(), vec![(200, made.clone()), (200, made)]);
    assert!(run(&proxy(root.path()), "GET", "/volumes/v", &[]).starts_with("HTTP/1.1 200"));
    engine.join().unwrap();
}

#[test]
fn a_volume_name_the_engine_refuses_is_the_requests_fault() {
    let root = tempfile::tempdir().unwrap();
    let engine = fake(root.path(), vec![(404, Value::Null), clean_image(), (404, Value::Null), (404, Value::Null), (400, Value::Null)]);
    let answer = run(&proxy(root.path()), "POST", "/containers/create", br#"{"Image":"i","HostConfig":{"Binds":["c:/data"]}}"#);
    assert!(answer.starts_with("HTTP/1.1 403") && answer.contains(model::INVALID_NAME), "{answer}");
    engine.join().unwrap();
    assert!(!std::fs::read_to_string(root.path().join("receipts.json")).unwrap().contains(r#""c""#));
}

#[test]
fn a_request_without_approval_leaves_no_volume_behind() {
    let root = tempfile::tempdir().unwrap();
    let engine = fake(root.path(), vec![(404, Value::Null)]);
    let body = br#"{"Image":"i","HostConfig":{"Privileged":true,"Binds":["v:/data"]}}"#;
    assert!(run(&proxy(root.path()), "POST", "/containers/create", body).starts_with("HTTP/1.1 403"));
    assert!(engine.join().unwrap()[0].starts_with("GET /v1.45/volumes/v "));
}

#[test]
fn work_and_socket_rewrites() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    std::fs::create_dir(&p.work).unwrap();
    std::fs::write(p.work.join("file"), "hello").unwrap();
    let (c, risks) = prepare(
        &p,
        json!({"Binds":["/guest/work/dir/new:/t:ro","/var/run/docker.sock:/var/run/docker.sock"],
        "Mounts":[{"Type":"bind","Source":"/guest/work/file","Target":"/file"}]}),
    )
    .unwrap();
    assert!(risks.is_empty());
    assert!(p.work.join("dir/new").is_dir());
    assert!(c["HostConfig"]["Binds"].is_null());
    let m = &c["HostConfig"]["Mounts"];
    assert_eq!(m[0]["VolumeOptions"]["Subpath"], "file");
    assert_eq!(
        m[1],
        json!({"Type":"volume","Source":"work","Target":"/t","ReadOnly":true,"VolumeOptions":{"NoCopy":true,"Subpath":"dir/new"}})
    );
    assert_eq!(m[2]["Source"], "ipc");
    assert_eq!(m[2]["Target"], "/var/run");
    assert_eq!(m[2]["ReadOnly"], true);
    symlink(root.path(), p.work.join("link")).unwrap();
    assert!(prepare(&p, json!({"Binds":["/guest/work/link/missing:/t"]})).is_err());
    assert!(!root.path().join("missing").exists());
}

#[test]
fn projects_are_mountable_and_the_rest_of_the_guest_home_is_private() {
    let root = tempfile::tempdir().unwrap();
    let mut p = proxy(root.path());
    p.config.guest_work = "/home/agent/projects".into();
    std::fs::create_dir(&p.work).unwrap();
    let (container, risks) =
        prepare(&p, json!({"Mounts":[{"Type":"bind","Source":"/home/agent/projects/service","Target":"/service"}]})).unwrap();
    assert!(risks.is_empty());
    assert_eq!(container["HostConfig"]["Mounts"][0]["Source"], "work");
    assert_eq!(container["HostConfig"]["Mounts"][0]["VolumeOptions"]["Subpath"], "service");

    for source in [
        "/home",
        "/home/agent",
        "/home/agent/.luna/accounts",
        "/home/agent/library",
        "/home/agent/pasted/2ad319",
        "/home/agent/projects-other",
    ] {
        for host in [
            json!({"Binds":[format!("{source}:/app")]}),
            json!({"Mounts":[{"Type":"bind","Source":source,"Target":"/app","ReadOnly":true}]}),
        ] {
            let Err(Error::Refusal(message)) = prepare(&p, host) else { panic!("expected a refusal for {source}") };
            assert_eq!(
                message,
                format!(
                    "Luna: bind source \"{source}\" is in or contains the private environment home. In an environment, you can only bind mount guest folders under the projects folder."
                )
            );
        }
    }
}

#[test]
fn refused_bind_messages_use_only_the_client_source() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let cases = [
        (
            "/tmp/scratch",
            "Luna: bind source \"/tmp/scratch\" cannot be mounted. In an environment, you can only bind mount guest folders under the projects folder. Set TMPDIR to a folder under projects and retry.",
        ),
        (
            "/tmp-other/scratch",
            "Luna: bind source \"/tmp-other/scratch\" cannot be mounted. In an environment, you can only bind mount guest folders under the projects folder.",
        ),
        (
            r"E:\invalid.",
            r#"Luna: bind source "E:\\invalid." is not a supported Windows host path. Use a local volume created here or a real directory under the project folder. Create missing parent folders as the project owner."#,
        ),
    ];
    for (source, expected) in cases {
        for host in [json!({"Binds":[format!("{source}:/app")]}), json!({"Mounts":[{"Type":"bind","Source":source,"Target":"/app"}]})] {
            let body = json!({"Image":"i","HostConfig":host}).to_string();
            let reply = run(&p, "POST", "/containers/create", body.as_bytes());
            assert!(reply.starts_with("HTTP/1.1 403"), "{reply}");
            let (_, body) = reply.split_once("\r\n\r\n").unwrap();
            assert_eq!(serde_json::from_str::<Value>(body).unwrap()["message"], expected);
        }
    }

    let source = format!("/tmp/line\n\u{1b}\u{202e}\"{}", "é".repeat(200));
    let host = json!({"Mounts":[{"Type":"bind","Source":source,"Target":"/app"}]});
    let Err(Error::Refusal(message)) = prepare(&p, host) else { panic!("expected an escaped refusal") };
    assert!(message.starts_with(r#"Luna: bind source "/tmp/line\n\u{1b}\u{202e}\""#), "{message:?}");
    assert!(message.contains("...\" cannot be mounted"));
    assert!(message.len() < 600);

    let host = json!({"Mounts":[{"Type":"bind","Source":"E:/valid","Target":"/app\nnext"}]});
    let Err(Error::Refusal(message)) = prepare(&p, host) else { panic!("expected a target refusal") };
    assert_eq!(message, "Luna: bind target contains a control character. Use a target path without control characters.");
}

#[test]
fn receipts_survive_restart_and_names_become_ids() {
    let root = tempfile::tempdir().unwrap();
    let key = "a".repeat(64);
    let owned = json!({"Id":key,"Labels":{OWNER:"guest"}});
    let forged = json!({"Id":"b".repeat(64),"Labels":{OWNER:"guest"}});
    let engine = fake(
        root.path(),
        vec![
            clean_image(),
            (201, json!({"Id":key})),
            created(&key),
            (200, json!([forged, owned, owned])),
            (200, json!({"Id":key,"Config":{"Labels":{OWNER:"guest"}}})),
            (200, json!({"Id":key})),
            (200, json!({"Id":forged["Id"],"Config":forged})),
            (200, json!({"Id":key,"Config":{"Labels":{OWNER:"other"}}})),
        ],
    );
    assert!(run(&proxy(root.path()), "POST", "/containers/create", br#"{"Image":"i"}"#).starts_with("HTTP/1.1 201"));
    let p = proxy(root.path());
    let list = run(&p, "GET", "/containers/json?limit=1", &[]);
    assert_eq!(list.matches(&key).count(), 1);
    assert!(list.contains(&key) && !list.contains(&"b".repeat(64)));
    assert!(run(&p, "GET", "/containers/test/json", &[]).starts_with("HTTP/1.1 200"));
    assert!(run(&p, "GET", "/containers/foreign/logs", &[]).starts_with("HTTP/1.1 404"));
    assert!(run(&p, "GET", "/containers/other/archive", &[]).starts_with("HTTP/1.1 404"));
    assert!(run(&p, "POST", "/exec/foreign/start", br#"{}"#).starts_with("HTTP/1.1 404"));
    let requests = engine.join().unwrap();
    assert!(requests[1].contains(OWNER));
    assert!(!requests[3].contains("limit") && requests[3].contains("all=1"));
    assert!(requests[5].starts_with(&format!("GET /v1.45/containers/{key}/json ")));
}

#[test]
fn prune_uses_individual_owned_ids() {
    let root = tempfile::tempdir().unwrap();
    let key = "a".repeat(64);
    let list = json!([
        {"Id":key,"Labels":{OWNER:"guest"},"State":"exited"},
        {"Id":"b".repeat(64),"Labels":{OWNER:"guest"},"State":"exited"}]);
    let engine = fake(root.path(), vec![clean_image(), (201, json!({"Id":key})), created(&key), (200, list), (200, json!({}))]);
    let p = proxy(root.path());
    run(&p, "POST", "/containers/create", br#"{"Image":"i"}"#);
    let result = run(&p, "POST", "/containers/prune", &[]);
    assert!(result.contains(&key) && !result.contains(&"b".repeat(64)));
    let requests = engine.join().unwrap();
    assert!(requests[4].starts_with(&format!("DELETE /v1.45/containers/{key} ")));
}

#[test]
fn drain_survives_control_disconnect_and_fails_readiness() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let engine = fake(root.path(), vec![(200, json!({})); 3]);
    assert!(run(&p, "GET", "/_ping", &[]).ends_with("OK"));
    let (mut client, peer) = UnixStream::pair().unwrap();
    client.write_all(b"{\"version\":1,\"command\":{\"op\":\"drain\"}}\n").unwrap();
    client.shutdown(Shutdown::Write).unwrap();
    // SAFETY: geteuid has no preconditions.
    p.control.serve(peer, unsafe { libc::geteuid() }).unwrap();
    let reply: Value = serde_json::from_reader(client).unwrap();
    assert_eq!(reply["accepted"], true);
    for method in ["GET", "HEAD"] {
        assert!(run(&p, method, "/_ping", &[]).starts_with("HTTP/1.1 503 "));
    }
    engine.join().unwrap();
}

#[test]
fn version_tells_what_the_clients_need_and_nothing_else_of_the_engine() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let version = json!({
        "Platform":{"Name":"Docker Desktop 4.103.0 (249122)"},
        "Components":[
            {"Name":"Engine","Version":"29.10.2","Details":{"ApiVersion":"1.57","MinAPIVersion":"1.40","KernelVersion":"7.0.14-linuxkit"}},
            {"Name":"containerd","Version":"v2.4.2","Details":{"GitCommit":"b7a2526"}},
        ],
        "Version":"29.10.2", "ApiVersion":"1.57", "MinAPIVersion":"1.40", "Os":"linux", "Arch":"amd64", "GitCommit":"d47b472",
        "GoVersion":"go1.27.5", "KernelVersion":"7.0.14-linuxkit", "BuildTime":"2026-12-10T20:26:38Z", "Added later":"private",
    });
    let engine =
        fake(root.path(), vec![(200, version.clone()), (200, version), (200, json!({"Version":{"Name":"private"}})), (500, json!({}))]);
    assert!(run(&p, "HEAD", "/_ping", &[]).contains("API-Version: 1.45\r\n"));
    let told = |reply: String| serde_json::from_str::<Value>(reply.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(
        told(run(&p, "GET", "/version", &[])),
        json!({"Version":"29.10.2","ApiVersion":"1.45","MinAPIVersion":"1.45","Os":"linux","Arch":"amd64"})
    );
    assert_eq!(told(run(&p, "GET", "/version", &[]))["Version"], Value::Null);
    assert!(run(&p, "GET", "/version", &[]).starts_with("HTTP/1.1 502 "));
    engine.join().unwrap();
}

#[test]
fn published_ports_are_forwarded_on_loopback() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let id = "a".repeat(64);
    let mut image = clean_image();
    image.1["Config"]["ExposedPorts"] = json!({"80/tcp":{},"90/tcp":{},"91/udp":{}});
    let engine = fake(root.path(), vec![image, (201, json!({"Id":id})), created(&id)]);
    let payload = json!({"Image":"i","ExposedPorts":{"90/tcp":{},"92/tcp":{}},"HostConfig":{
        "PublishAllPorts":true,
        "PortBindings":{
            "80":[{"HostIp":"0.0.0.0","HostPort":"8080"},{"HostIp":"[::]","HostPort":"8080"},{"HostIp":"::0","HostPort":"8089"}],
            "81/udp":[{"HostIp":"::","HostPort":"8081"}],
            "82/tcp":[{"HostPort":"8082"}],
            "83/tcp":[{"HostIp":"","HostPort":"8083"}],
            "84/tcp":null,
            "85/tcp":[],
            "86/tcp":[{"HostIp":"127.0.0.2","HostPort":"8086"}],
            "87/tcp":[{"HostIp":"[0:0:0:0:0:0:0:1]","HostPort":"8087"}],
            "88/tcp":[{"HostIp":"0:0:0:0:0:0:0:0","HostPort":"8088"}],
            "89/tcp":[{"HostIp":"::ffff:0.0.0.0","HostPort":"8088"}]
        }
    }});
    assert!(run(&p, "POST", "/containers/create", payload.to_string().as_bytes()).starts_with("HTTP/1.1 201"));
    let requests = engine.join().unwrap();
    let body: Value = serde_json::from_str(requests[1].split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["HostConfig"]["PublishAllPorts"], false);
    assert_eq!(
        body["HostConfig"]["PortBindings"],
        json!({
            "80":[{"HostIp":"127.0.0.1","HostPort":"8080"},{"HostIp":"127.0.0.1","HostPort":"8089"}],
            "81/udp":[{"HostIp":"127.0.0.1","HostPort":"8081"}],
            "82/tcp":[{"HostIp":"127.0.0.1","HostPort":"8082"}],
            "83/tcp":[{"HostIp":"127.0.0.1","HostPort":"8083"}],
            "84/tcp":[{"HostIp":"127.0.0.1","HostPort":""}],
            "85/tcp":[{"HostIp":"127.0.0.1","HostPort":""}],
            "86/tcp":[{"HostIp":"127.0.0.2","HostPort":"8086"}],
            "87/tcp":[{"HostIp":"::1","HostPort":"8087"}],
            "88/tcp":[{"HostIp":"127.0.0.1","HostPort":"8088"}],
            "89/tcp":[{"HostIp":"127.0.0.1","HostPort":"8088"}],
            "90/tcp":[{"HostIp":"127.0.0.1","HostPort":""}],
            "91/udp":[{"HostIp":"127.0.0.1","HostPort":""}],
            "92/tcp":[{"HostIp":"127.0.0.1","HostPort":""}]
        })
    );
}

#[test]
fn published_ports_hold_until_approved() {
    for (approved, changed) in [(true, false), (false, false), (true, true)] {
        let root = tempfile::tempdir().unwrap();
        let p = proxy(root.path());
        std::fs::create_dir(&p.work).unwrap();
        let engine = if changed {
            let network = |c: &str| json!({"Id":c.repeat(64),"Labels":{OWNER:"guest"},"Driver":"bridge"});
            let listener =
                fake(root.path(), vec![(201, network("a")), (201, network("b")), (200, network("a")), clean_image(), (200, network("b"))]);
            for name in ["net1", "net2"] {
                assert!(run(&p, "POST", "/networks/create", json!({"Name":name}).to_string().as_bytes()).starts_with("HTTP/1.1 201"));
            }
            Some(listener)
        } else {
            approved.then(|| fake(root.path(), vec![clean_image(), (201, json!({"Id":"c".repeat(64)})), created(&"c".repeat(64))]))
        };
        thread::scope(|s| {
            let (mut client, server) = UnixStream::pair().unwrap();
            let (controller, peer) = UnixStream::pair().unwrap();
            let mut reader = BufReader::new(controller);
            // SAFETY: geteuid has no preconditions.
            let uid = unsafe { libc::geteuid() };
            let control = &p.control;
            s.spawn(move || control.serve(peer, uid).unwrap());
            s.spawn(|| exchange(server, &p));
            let payload = json!({"Image":"i","Cmd":["true"],"HostConfig":{"NetworkMode":if changed{"net1"}else{"bridge"},
                 "PortBindings":{"80/tcp":[{"HostIp":"192.0.2.1","HostPort":"8080"},{"HostIp":"0.0.0.0","HostPort":"8081"},
                     {"HostIp":"[]","HostPort":"8082"}]},
                 "Binds":["/guest/work/x:/mnt:ro","/var/run/docker.sock:/var/run/docker.sock"]}})
            .to_string();
            write!(client, "POST /v1.45/containers/create?name=workload HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n", payload.len())
                .unwrap();
            client.write_all(payload.as_bytes()).unwrap();
            let mut send = |command: Value| {
                writeln!(reader.get_mut(), "{}", json!({"version":1,"command":command})).unwrap();
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                serde_json::from_str::<Value>(&line).unwrap()
            };
            let start = std::time::Instant::now();
            let held = loop {
                let answer = send(json!({"op":"list"}));
                if !answer["held"].is_null() {
                    break answer["held"].clone();
                }
                assert!(start.elapsed().as_secs() < 3);
                thread::sleep(std::time::Duration::from_millis(5));
            };
            assert!(!p.work.join("x").exists());
            assert_eq!(held["image"], "i");
            assert_eq!(held["command"], json!(["true"]));
            assert_eq!(held["target"], "workload");
            assert_eq!(held["environment"], "guest");
            assert_eq!(
                held["fields"],
                json!([
                    "Publish container port \"80/tcp\" on host address \"192.0.2.1\", port \"8080\"",
                    "Publish container port \"80/tcp\" on host address \"[]\", port \"8082\""
                ])
            );
            if approved {
                let command = json!({"op":"approve","id":held["id"]});
                assert_eq!(send(command.clone())["accepted"], true);
                assert_eq!(send(command)["accepted"], false);
            }
            drop(reader);
            let mut result = String::new();
            client.read_to_string(&mut result).unwrap();
            assert_eq!(p.work.join("x").exists(), approved && !changed);
            if changed {
                assert!(result.contains("request changed during approval"))
            } else if approved {
                assert!(result.starts_with("HTTP/1.1 201"))
            } else {
                assert!(result.starts_with("HTTP/1.1 403"))
            }
        });
        if let Some(engine) = engine {
            let requests = engine.join().unwrap();
            if changed {
                assert_eq!(requests.len(), 5);
                continue;
            }
            let actual: Value = serde_json::from_str(requests[1].split_once("\r\n\r\n").unwrap().1).unwrap();
            let stamp = actual["Labels"]["io.github.nrubinmosin.luna.receipt"].as_str().unwrap();
            assert_eq!(stamp.len(), 32);
            let expected = json!({"Image":"i","Cmd":["true"],"Labels":{OWNER:"guest","io.github.nrubinmosin.luna.receipt":stamp},
                "HostConfig":{"NetworkMode":"guest-net","LogConfig":{"Type":"json-file","Config":{"max-size":"10m","max-file":"3"}},
                "PortBindings":{"80/tcp":[{"HostIp":"192.0.2.1","HostPort":"8080"},{"HostIp":"127.0.0.1","HostPort":"8081"},
                    {"HostIp":"[]","HostPort":"8082"}]},"Mounts":[
                {"Type":"volume","Source":"work","Target":"/mnt","ReadOnly":true,"VolumeOptions":{"NoCopy":true,"Subpath":"x"}},
                {"Type":"volume","Source":"ipc","Target":"/var/run","ReadOnly":true,"VolumeOptions":{"NoCopy":true}}]}});
            let body = serde_json::to_value(parse::<model::Create>(expected.to_string().as_bytes()).unwrap()).unwrap().to_string();
            assert_eq!(
                requests[1],
                format!(
                    "POST /v1.45/containers/create?name=workload HTTP/1.1\r\nHost: docker\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
            );
        }
    }
}

#[test]
fn builtins_are_consistent_and_bridge_is_private() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    for (mode, network) in [("", "guest-net"), ("default", "guest-net"), ("bridge", "guest-net"), ("host", "host"), ("none", "none")] {
        for explicit in [false, true] {
            let mut c: model::Create = parse(
                json!({"Image":"i","HostConfig":{"NetworkMode":if explicit{mode}else{""}},
                "NetworkingConfig":{"EndpointsConfig":{mode:{}}}})
                .to_string()
                .as_bytes(),
            )
            .unwrap();
            let risks = c.prepare(&p, &Default::default(), &mut Default::default()).unwrap();
            assert_eq!(!risks.is_empty(), mode == "host");
            let body = serde_json::to_value(c).unwrap();
            assert_eq!(body["HostConfig"]["NetworkMode"], network);
            assert!(body["NetworkingConfig"]["EndpointsConfig"][network].is_object());
        }
    }
}

#[test]
fn container_network_forwards_owned_target_as_full_id() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let donor = "a".repeat(64);
    let inspect = network_inspect(&donor, "guest", "guest-net");
    let inventory = json!([
        {"Id":donor,"Names":["/project-service-1"],"Labels":{OWNER:"guest"}},
        {"Id":format!("{}b", &donor[..63]),"Names":["/foreign"],"Labels":{OWNER:"other"}},
    ]);
    let mut replies = vec![clean_image(), (201, json!({"Id":donor})), created(&donor)];
    let keys = ["project-service-1", &donor[..12], &donor];
    for (index, key) in keys.into_iter().enumerate() {
        let child = format!("{index:064x}");
        for between in [clean_image(), (201, json!({"Id":child}))] {
            if key != donor {
                replies.push((200, inventory.clone()));
            }
            replies.extend([inspect.clone(), between]);
        }
        replies.push(created(&child));
    }
    let engine = fake(root.path(), replies);
    assert!(run(&p, "POST", "/containers/create", br#"{"Image":"i"}"#).starts_with("HTTP/1.1 201"));
    for key in keys {
        let mut body = json!({"Image":"i","HostConfig":{"NetworkMode":format!("container:{key}")}});
        if key == "project-service-1" {
            body["NetworkingConfig"] = json!({"EndpointsConfig":{}});
        }
        let reply = run(&p, "POST", "/containers/create", body.to_string().as_bytes());
        assert!(reply.starts_with("HTTP/1.1 201"), "{reply}");
    }
    let mut requests = engine.join().unwrap().into_iter().skip(3);
    for key in keys {
        for check in 0..2 {
            if key != donor {
                assert!(requests.next().unwrap().starts_with("GET /v1.45/containers/json?all=1&filters="));
            }
            assert!(requests.next().unwrap().starts_with(&format!("GET /v1.45/containers/{donor}/json ")));
            if check == 0 {
                assert!(requests.next().unwrap().starts_with("GET /v1.45/images/i/json "));
            }
        }
        let create = requests.next().unwrap();
        assert!(create.starts_with("POST /v1.45/containers/create "));
        let (_, body) = create.split_once("\r\n\r\n").unwrap();
        let body: Value = serde_json::from_str(body).unwrap();
        assert_eq!(body["HostConfig"]["NetworkMode"], format!("container:{donor}"));
        requests.next().unwrap();
    }
    assert!(requests.next().is_none());
}

fn network_inspect(id: &str, owner: &str, mode: &str) -> (u16, Value) {
    (200, json!({"Id":id,"Config":{"Labels":{OWNER:owner}},"HostConfig":{"NetworkMode":mode}}))
}

fn pc_network(id: &str) -> (u16, Value) {
    (200, json!({"Id":id,"Name":"pc-deps","Driver":"bridge","Scope":"local","Ingress":false,"ConfigOnly":false,"Labels":{}}))
}

fn joinable_container(id: &str) -> (u16, Value) {
    (
        200,
        json!({"Id":id,"Name":"/work-client","Config":{"Labels":{OWNER:"guest"},"Hostname":"work-client"},
        "HostConfig":{"NetworkMode":"guest-net","Privileged":false,"CapDrop":["NET_RAW"]},"State":{"Running":false}}),
    )
}

const JOINABLE_CREATE: &[u8] = br#"{"Image":"i","Hostname":"work-client","HostConfig":{"CapDrop":["NET_RAW"]}}"#;

#[test]
fn net_join_gates_create_and_connect_and_forwards_only_the_verified_ids() {
    use std::time::{Duration, Instant};
    let net = "a".repeat(64);
    let container = "c".repeat(64);
    let snapshot = pc_network(&net);
    for (form, granted, approve, final_grant) in [
        ("mode", false, true, true),
        ("endpoints", false, false, false),
        ("endpoints", true, true, true),
        ("connect", false, true, true),
        ("connect-bare", true, true, true),
        ("connect", true, true, false),
        ("connect-conflict", true, true, false),
    ] {
        let root = tempfile::tempdir().unwrap();
        let p = proxy(root.path());
        let connect = form.starts_with("connect");
        let mut replies = Vec::new();
        if connect {
            replies.extend([clean_image(), (201, json!({"Id":container})), created(&container), joinable_container(&container)]);
        }
        replies.push(snapshot.clone());
        if approve && !connect {
            replies.extend([clean_image(), snapshot.clone()]);
        }
        if final_grant {
            if connect {
                replies.extend([joinable_container(&container), (200, json!([])), (200, Value::Null)]);
            } else {
                replies.extend([snapshot.clone(), (201, json!({"Id":container})), created(&container)]);
            }
        }
        let access_cases = form == "connect" && final_grant;
        let join_calls = replies.len();
        if access_cases {
            let mut attached = joinable_container(&container);
            attached.1["NetworkSettings"] = json!({"Networks":{"pc-deps":{"NetworkID":net}}});
            replies.extend([
                snapshot.clone(),
                network_inspect(&"d".repeat(64), "other", "pc-deps"),
                (200, json!([snapshot.1])),
                attached.clone(),
                attached.clone(),
                attached.clone(),
                attached.clone(),
                attached,
                snapshot.clone(),
                (200, Value::Null),
            ]);
        }
        let engine = fake(root.path(), replies);
        if connect {
            assert!(run(&p, "POST", "/containers/create?name=work-client", JOINABLE_CREATE).starts_with("HTTP/1.1 201"));
        }
        let mode = &net[..12];
        let connect_path = format!("/networks/{mode}/connect");
        let (path, body) = match form {
            "mode" => ("/containers/create?name=work-client", json!({"Image":"i","HostConfig":{"NetworkMode":mode}})),
            "endpoints" => (
                "/containers/create?name=work-client",
                json!({"Image":"i","NetworkingConfig":{"EndpointsConfig":{
                    "default":{"Aliases":["db"]},"pc-deps":{"Aliases":["db","work-client"],"IPAMConfig":{}}
                }}}),
            ),
            "connect-bare" => (connect_path.as_str(), json!({"Container":"client"})),
            _ => (connect_path.as_str(), json!({"Container":"client","EndpointConfig":{"Aliases":["db","work-client"],"IPAMConfig":{}}})),
        };
        let response = thread::scope(|s| {
            let (mut client, server) = UnixStream::pair().unwrap();
            let (controller, peer) = UnixStream::pair().unwrap();
            client.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
            controller.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
            let mut reader = BufReader::new(controller);
            // SAFETY: geteuid has no preconditions.
            let uid = unsafe { libc::geteuid() };
            let control = &p.control;
            s.spawn(move || control.serve(peer, uid).unwrap());
            s.spawn(|| exchange(server, &p));
            let body = body.to_string();
            write!(client, "POST /v1.45{path} HTTP/1.1\r\nHost: test\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            let mut send = |command: Value| {
                writeln!(reader.get_mut(), "{}", json!({"version":1,"command":command})).unwrap();
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                serde_json::from_str::<Value>(&line).unwrap()
            };
            let start = Instant::now();
            let mut poll = |op: &str, field: &str| loop {
                let answer = send(json!({"op":op}));
                if !answer[field].is_null() {
                    break answer[field].clone();
                }
                assert!(start.elapsed() < Duration::from_secs(5), "missing {field}");
                thread::sleep(Duration::from_millis(5));
            };
            let check = poll("bind_probe", "probe");
            assert_eq!(check["action"], "network_check");
            assert_eq!(check["network_ids"], json!([net]));
            let aliases =
                if matches!(form, "connect" | "connect-conflict" | "endpoints") { json!(["work-db", "work-client"]) } else { json!([]) };
            assert_eq!(
                check["network_join"],
                json!({
                    "container":connect.then_some(&container),"name":"work-client","hostname":"work-client","aliases":{(&net):aliases}
                })
            );
            send(json!({"op":"bind_result","id":check["id"],"networks":[{"name":"pc-deps","id":net,"granted":granted}]}));
            if !granted {
                let held = loop {
                    let reply = send(json!({"op":"list"}));
                    if !reply["held"].is_null() {
                        break reply["held"].clone();
                    }
                    assert!(start.elapsed() < Duration::from_secs(5));
                    thread::sleep(Duration::from_millis(5));
                };
                assert_eq!(held["id"], check["id"]);
                assert_eq!(held["joins_network"], true);
                assert_eq!(held["image"], if connect { "" } else { "i" });
                send(json!({"op":if approve { "approve" } else { "deny" },"id":held["id"]}));
            }
            if approve {
                let probe = loop {
                    let reply = send(json!({"op":"bind_probe"}));
                    if !reply["probe"].is_null() {
                        break reply["probe"].clone();
                    }
                    assert!(start.elapsed() < Duration::from_secs(5));
                    assert!(send(json!({"op":"list"}))["held"].is_null());
                    thread::sleep(Duration::from_millis(5));
                };
                assert_eq!(probe["action"], "network_verify");
                assert_eq!(probe["network_ids"], json!([net]));
                assert_eq!(probe["network_join"], check["network_join"]);
                if form == "connect-conflict" {
                    send(json!({"op":"bind_result","id":probe["id"],"dns_conflict":true}));
                } else {
                    send(json!({"op":"bind_result","id":probe["id"],"networks":[{"name":"pc-deps","id":net,"granted":final_grant}]}));
                }
            }
            drop(reader);
            let mut response = String::new();
            client.read_to_string(&mut response).unwrap();
            response
        });
        let expected = if final_grant { if connect { "200" } else { "201" } } else { "403" };
        assert!(response.starts_with(&format!("HTTP/1.1 {expected}")), "{response}");
        if form == "connect-conflict" {
            assert!(response.contains(super::net_join::DNS_CONFLICT), "{response}");
        }
        if access_cases {
            let path = format!("/networks/{net}");
            assert!(run(&p, "DELETE", &path, &[]).starts_with("HTTP/1.1 404"));
            let disconnect = format!("{path}/disconnect");
            assert!(run(&p, "POST", &disconnect, br#"{"Container":"other"}"#).starts_with("HTTP/1.1 404"));
            let prune = run(&p, "POST", "/networks/prune", &[]);
            assert!(prune.contains(r#""NetworksDeleted":[]"#), "{prune}");
            let renamed = run(&p, "POST", &format!("/containers/{container}/rename?name=work-new"), &[]);
            assert!(renamed.contains("disconnect from the This PC network"), "{renamed}");
            let exec = run(&p, "POST", &format!("/containers/{container}/exec"), br#"{"Privileged":true}"#);
            assert!(exec.contains("privileged exec is unavailable"), "{exec}");
            let shared = network_create(&p, &container);
            assert!(shared.contains("target is attached to a This PC network"), "{shared}");
            let response = run(&p, "POST", &disconnect, br#"{"Container":"work-client"}"#);
            assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        }
        let calls = engine.join().unwrap();
        if final_grant {
            let request = &calls[join_calls - if connect { 1 } else { 2 }];
            let posted: Value = serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
            if connect {
                assert!(request.starts_with(&format!("POST /v1.45/networks/{net}/connect ")), "{request}");
                assert_eq!(posted["Container"], container);
                assert_eq!(posted["EndpointConfig"]["NetworkID"], net);
                if form == "connect-bare" {
                    assert_eq!(posted["EndpointConfig"], json!({"NetworkID":net}));
                } else {
                    assert_eq!(posted["EndpointConfig"]["Aliases"], json!(["work-db", "work-client"]));
                }
            } else {
                assert_eq!(posted["Hostname"], "work-client");
                assert_eq!(posted["HostConfig"]["CapDrop"], json!(["NET_RAW"]));
                let endpoints = &posted["NetworkingConfig"]["EndpointsConfig"];
                assert_eq!(endpoints[&net]["NetworkID"], net);
                if form == "mode" {
                    assert_eq!(posted["HostConfig"]["NetworkMode"], net);
                } else {
                    assert_eq!(endpoints[&net]["Aliases"], json!(["work-db", "work-client"]));
                    assert_eq!(endpoints["guest-net"]["Aliases"], json!(["db"]));
                }
            }
        }
        assert!(calls.iter().all(|call| !call.starts_with("DELETE ")));
    }
}

#[test]
fn net_join_discovery_uses_current_grants_and_filters_foreign_endpoints() {
    use std::time::{Duration, Instant};
    let root = tempfile::tempdir().unwrap();
    let net = "a".repeat(64);
    let replacement = "b".repeat(64);
    let own = "c".repeat(64);
    let other = "d".repeat(64);
    let foreign_container = "e".repeat(64);
    let receipts = json!({"environment":"guest","containers":[own],"networks":[],"volumes":{},"execs":{}});
    std::fs::write(root.path().join("receipts.json"), receipts.to_string()).unwrap();
    let p = proxy(root.path());
    let mut snapshot = pc_network(&net).1;
    snapshot["Labels"] = json!({"com.docker.compose.project":"pc"});
    snapshot["Options"] = json!({"com.docker.network.bridge.name":"pc0"});
    snapshot["IPAM"] = json!({"Config":[{"Subnet":"192.0.2.0/24"}]});
    snapshot["Containers"] = json!({
        (&own):{"Name":"work-client"}, (&other):{"Name":"other-job"}, (&foreign_container):{"Name":"pc-db"}
    });
    snapshot["Services"] = json!({"pc-db":{"Tasks":[{"Name":"pc-peer"}]}});
    snapshot["Peers"] = json!([{"Name":"pc-peer"}]);
    snapshot["OtherEndpoints"] = json!([{"Name":"pc-peer"}]);
    let mut visible = snapshot.clone();
    visible["Containers"] = json!({(&own):{"Name":"work-client"}});
    for key in ["Services", "Peers", "OtherEndpoints"] {
        visible.as_object_mut().unwrap().remove(key);
    }
    let mut ineligible = pc_network(&other).1;
    ineligible["Labels"] = json!({OWNER:"other"});
    let listed = (200, json!([snapshot, pc_network(&replacement).1, ineligible]));
    let inspected = (200, snapshot);
    let engine = fake(
        root.path(),
        vec![
            listed.clone(),
            inspected.clone(),
            (200, json!([])),
            (404, Value::Null),
            listed.clone(),
            inspected.clone(),
            inspected.clone(),
            network_inspect(&foreign_container, "other", "pc-deps"),
            listed,
            inspected,
        ],
    );
    let filters = "/networks?filters=%7B%22name%22%3A%7B%22pc-deps%22%3Atrue%7D%7D";
    let path = format!("/networks/{net}");
    let inspect = format!("{path}?verbose=true");
    let dangling = "/networks?filters=%7B%22dangling%22%3A%7B%22true%22%3Atrue%7D%7D";
    thread::scope(|s| {
        let (controller, peer) = UnixStream::pair().unwrap();
        controller.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
        // SAFETY: geteuid has no preconditions.
        let uid = unsafe { libc::geteuid() };
        let control = &p.control;
        s.spawn(move || control.serve(peer, uid).unwrap());
        let mut reader = BufReader::new(controller);
        let mut send = |command: Value| {
            writeln!(reader.get_mut(), "{}", json!({"version":1,"command":command})).unwrap();
            let mut line = String::new();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            serde_json::from_str::<Value>(&line).unwrap()
        };
        let list = || {
            let reply = run(&p, "GET", filters, &[]);
            assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
            serde_json::from_str::<Value>(reply.split_once("\r\n\r\n").unwrap().1).unwrap()
        };
        // The native link arrives but does not service probes during reads.
        // A hidden match and a real miss must both complete with no round trip.
        let start = Instant::now();
        assert_eq!(list(), json!([]));
        let denied = run(&p, "GET", &inspect, &[]);
        assert!(denied.starts_with("HTTP/1.1 404"));
        assert_eq!(list(), json!([]));
        assert_eq!(run(&p, "GET", &inspect, &[]), denied);
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(send(json!({"op":"bind_probe"}))["probe"].is_null());
        assert_eq!(send(json!({"op":"set_network_grants","ids":[net, other]}))["accepted"], true);
        assert!(run(&p, "GET", dangling, &[]).contains("dangling filter is unavailable"));
        assert_eq!(list(), json!([visible]));
        let reply = run(&p, "GET", &inspect, &[]);
        assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
        assert_eq!(serde_json::from_str::<Value>(reply.split_once("\r\n\r\n").unwrap().1).unwrap(), visible);
        assert!(run(&p, "DELETE", &path, &[]).starts_with("HTTP/1.1 404"));
        assert!(run(&p, "POST", &format!("{path}/connect"), br#"{"Container":"pc-db"}"#).starts_with("HTTP/1.1 404"));
        assert_eq!(send(json!({"op":"set_network_grants","ids":[]}))["accepted"], true);
        assert_eq!(list(), json!([]));
        assert!(run(&p, "GET", &inspect, &[]).starts_with("HTTP/1.1 404"));
    });
    let calls = engine.join().unwrap();
    assert!(calls[0].starts_with(&format!("GET /v1.45{filters} ")), "{}", calls[0]);
    assert!(calls[1].starts_with(&format!("GET /v1.45{inspect} ")), "{}", calls[1]);
    assert!(calls.iter().all(|call| call.starts_with("GET ")));
}

#[test]
fn net_join_start_and_restart_recheck_each_recorded_foreign_id() {
    let net = "a".repeat(64);
    let other = "b".repeat(64);
    let container = "c".repeat(64);
    for (operation, result, allowed) in
        [("start", pc_network(&other), true), ("restart", pc_network(&net), false), ("start", (404, Value::Null), false)]
    {
        let root = tempfile::tempdir().unwrap();
        let receipts = json!({"environment":"guest","containers":[container],"networks":[],"volumes":{},"execs":{},"joinable":[container]});
        std::fs::write(root.path().join("receipts.json"), receipts.to_string()).unwrap();
        let p = proxy(root.path());
        let mut attached = joinable_container(&container);
        attached.1["NetworkSettings"] = json!({"Networks":{
            "pc-deps":{"NetworkID":net}, "second-pc-net":{"NetworkID":other}
        }});
        let mut replies = vec![attached, pc_network(&net), result];
        if allowed {
            replies.push((204, Value::Null));
        }
        let engine = fake(root.path(), replies);
        let response = run(&p, "POST", &format!("/containers/{container}/{operation}"), &[]);
        let calls = engine.join().unwrap();
        assert!(calls[1].starts_with(&format!("GET /v1.45/networks/{net} ")));
        assert!(calls[2].starts_with(&format!("GET /v1.45/networks/{other} ")));
        assert_eq!(calls.len(), if allowed { 4 } else { 3 });
        if allowed {
            assert!(response.starts_with("HTTP/1.1 204"));
        } else {
            assert!(response.contains("no longer resolves to its recorded ID"), "{response}");
        }
    }
}

#[test]
fn a_start_takes_an_own_network_by_its_recorded_id_and_never_by_name() {
    let (own, container) = ("a".repeat(64), "c".repeat(64));
    for joinable in [false, true] {
        for operation in ["start", "restart"] {
            for recorded in [own.as_str(), ""] {
                let root = tempfile::tempdir().unwrap();
                let mut receipts = json!({"environment":"guest","containers":[container],"networks":[own],"volumes":{},"execs":{}});
                if joinable {
                    receipts["joinable"] = json!([container]);
                }
                std::fs::write(root.path().join("receipts.json"), receipts.to_string()).unwrap();
                let p = proxy(root.path());
                let mut unstarted = joinable_container(&container);
                unstarted.1["HostConfig"]["NetworkMode"] = json!(own);
                unstarted.1["NetworkSettings"] = json!({"Networks":{"app_default":{"NetworkID":recorded}}});
                let mut replies = vec![unstarted];
                if !recorded.is_empty() {
                    replies.push((204, Value::Null));
                }
                let engine = fake(root.path(), replies);
                let reply = run(&p, "POST", &format!("/containers/{container}/{operation}"), &[]);
                engine.join().unwrap();
                if recorded.is_empty() {
                    assert!(reply.contains(crate::proxy::NETWORK_UNPINNED), "{reply}");
                } else {
                    assert!(reply.starts_with("HTTP/1.1 204"), "{reply}");
                }
            }
        }
    }
}

#[test]
fn own_networks_are_pinned_by_id_on_create_and_connect() {
    let (own, container) = ("a".repeat(64), "c".repeat(64));
    let mut network = pc_network(&own);
    network.1["Labels"] = json!({OWNER:"guest"});
    for config in [json!(null), json!({"EndpointsConfig":{}}), json!({"EndpointsConfig":{"app":null}})] {
        let root = tempfile::tempdir().unwrap();
        let receipts = json!({"environment":"guest","containers":[container],"networks":[own],"volumes":{},"execs":{}});
        std::fs::write(root.path().join("receipts.json"), receipts.to_string()).unwrap();
        let p = proxy(root.path());
        let lookups = if config["EndpointsConfig"].get("app").is_some() { 2 } else { 1 };
        let mut replies = vec![network.clone(); lookups];
        replies.extend([clean_image()]);
        replies.extend(vec![network.clone(); lookups]);
        replies.extend([(201, json!({"Id":"d".repeat(64)})), created(&"d".repeat(64))]);
        replies.extend([network_inspect(&container, "guest", &own), network.clone(), (200, Value::Null)]);
        let engine = fake(root.path(), replies);
        let create = json!({"Image":"i","HostConfig":{"NetworkMode":"app"},"NetworkingConfig":config});
        let reply = run(&p, "POST", "/containers/create", create.to_string().as_bytes());
        assert!(reply.starts_with("HTTP/1.1 201"), "{reply}");
        let reply = run(&p, "POST", "/networks/app/connect", json!({"Container":container}).to_string().as_bytes());
        assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
        let sent = engine
            .join()
            .unwrap()
            .into_iter()
            .filter(|call| call.starts_with("POST "))
            .map(|call| serde_json::from_str::<Value>(call.split_once("\r\n\r\n").unwrap().1).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(sent[0]["NetworkingConfig"]["EndpointsConfig"], json!({(&own):{"NetworkID":own}}));
        assert_eq!(sent[1]["EndpointConfig"], json!({"NetworkID":own}));
    }
}

#[test]
fn a_primary_network_left_out_of_the_listed_endpoints_is_not_added() {
    let (own, other) = ("a".repeat(64), "b".repeat(64));
    let root = tempfile::tempdir().unwrap();
    let receipts = json!({"environment":"guest","containers":[],"networks":[own,other],"volumes":{},"execs":{}});
    let receipts: crate::proxy::Receipts = serde_json::from_value(receipts).unwrap();
    let p = proxy(root.path());
    let network = |id: &str| {
        let mut network = pc_network(id);
        network.1["Labels"] = json!({OWNER:"guest"});
        network
    };
    let engine = fake(root.path(), vec![network(&own), network(&other)]);
    let body = json!({"Image":"i","HostConfig":{"NetworkMode":"app"},"NetworkingConfig":{"EndpointsConfig":{"back":{}}}});
    let mut create: crate::model::Create = parse(body.to_string().as_bytes()).unwrap();
    create.prepare(&p, &receipts, &mut Default::default()).unwrap();
    engine.join().unwrap();
    let body = serde_json::to_value(create).unwrap();
    assert_eq!(body["NetworkingConfig"]["EndpointsConfig"], json!({(&other):{"NetworkID":other}}));
}

#[test]
fn a_default_gateway_priority_goes_no_further_and_another_is_refused() {
    let (own, container) = ("a".repeat(64), "c".repeat(64));
    let mut network = pc_network(&own);
    network.1["Labels"] = json!({OWNER:"guest"});
    for priority in [0, 1, -1] {
        let root = tempfile::tempdir().unwrap();
        let receipts = json!({"environment":"guest","containers":[container],"networks":[own],"volumes":{},"execs":{}});
        std::fs::write(root.path().join("receipts.json"), receipts.to_string()).unwrap();
        let p = proxy(root.path());
        let endpoint = json!({"Aliases":["db"],"GwPriority":priority});
        let create = json!({"Image":"i","HostConfig":{"NetworkMode":"app"},"NetworkingConfig":{"EndpointsConfig":{"app":endpoint}}});
        let connect = json!({"Container":container,"EndpointConfig":endpoint});
        let member = || network_inspect(&container, "guest", &own);
        let mut replies = vec![network.clone(), network.clone()];
        if priority == 0 {
            // The networks are resolved again before the create is sent.
            replies.extend([
                clean_image(),
                network.clone(),
                network.clone(),
                (201, json!({"Id":"d".repeat(64)})),
                created(&"d".repeat(64)),
            ]);
        }
        replies.extend([member(), network.clone()]);
        if priority == 0 {
            replies.push((200, Value::Null));
        }
        let engine = fake(root.path(), replies);
        let created = run(&p, "POST", "/containers/create", create.to_string().as_bytes());
        let connected = run(&p, "POST", "/networks/app/connect", connect.to_string().as_bytes());
        let calls = engine.join().unwrap();
        let sent = calls.iter().filter(|call| call.starts_with("POST ")).collect::<Vec<_>>();
        assert!(sent.iter().all(|call| !call.contains("GwPriority") && call.contains("db")));
        if priority == 0 {
            assert!(created.starts_with("HTTP/1.1 201") && connected.starts_with("HTTP/1.1 200"), "{created} {connected}");
            assert_eq!(sent.len(), 2);
        } else {
            assert!(created.contains(crate::model::GATEWAY_PRIORITY) && connected.contains(crate::model::GATEWAY_PRIORITY));
            assert!(sent.is_empty());
            let endpoint = || parse::<crate::model::Endpoint>(endpoint.to_string().as_bytes()).unwrap();
            assert!(endpoint().foreign(&own, "work-").is_err());
            let disconnected = run(&p, "POST", "/networks/app/disconnect", connect.to_string().as_bytes());
            assert!(disconnected.contains(crate::model::GATEWAY_PRIORITY), "{disconnected}");
        }
    }
}

#[test]
fn net_join_start_rechecks_primary_mode_and_refuses_a_malformed_attachment_map() {
    let net = "a".repeat(64);
    let container = "c".repeat(64);
    let root = tempfile::tempdir().unwrap();
    let receipts = json!({"environment":"guest","containers":[container],"networks":[],"volumes":{},"execs":{},"joinable":[container]});
    std::fs::write(root.path().join("receipts.json"), receipts.to_string()).unwrap();
    let p = proxy(root.path());
    let mut missing = joinable_container(&container);
    missing.1["HostConfig"]["NetworkMode"] = json!(net);
    let mut empty = missing.clone();
    empty.1["NetworkSettings"] = json!({"Networks":{}});
    let engine = fake(root.path(), vec![missing, empty, pc_network(&"b".repeat(64))]);
    let path = format!("/containers/{container}/start");
    assert!(run(&p, "POST", &path, &[]).contains("attachments could not be verified"));
    assert!(run(&p, "POST", &path, &[]).contains("no longer resolves to its recorded ID"));
    let calls = engine.join().unwrap();
    assert_eq!(calls.len(), 3);
    assert!(calls[2].starts_with(&format!("GET /v1.45/networks/{net} ")));
}

#[test]
fn net_join_discovery_filters_using_grants_after_the_engine_read() {
    let net = "a".repeat(64);
    let inspect = format!("/networks/{net}");
    for (path, initially, finally, expected) in [
        (inspect.as_str(), true, false, "404"),
        ("/networks", true, false, "200"),
        ("/networks?filters=%7B%22dangling%22%3A%7B%22true%22%3Atrue%7D%7D", false, true, "200"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let p = proxy(root.path());
        let listener = UnixListener::bind(root.path().join("engine")).unwrap();
        thread::scope(|s| {
            let (controller, peer) = UnixStream::pair().unwrap();
            // SAFETY: geteuid has no preconditions.
            s.spawn(|| p.control.serve(peer, unsafe { libc::geteuid() }).unwrap());
            let mut reader = BufReader::new(controller);
            let mut publish = |grant| {
                let ids = if grant { vec![&net] } else { Vec::new() };
                writeln!(reader.get_mut(), "{}", json!({"version":1,"command":{"op":"set_network_grants","ids":ids}})).unwrap();
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert_eq!(serde_json::from_str::<Value>(&line).unwrap()["accepted"], true);
            };
            publish(initially);
            let request = s.spawn(|| run(&p, "GET", path, &[]));
            let (upstream, _) = listener.accept().unwrap();
            let mut engine = BufReader::new(upstream);
            let mut request_headers = String::new();
            while !request_headers.ends_with("\r\n\r\n") {
                assert_ne!(engine.read_line(&mut request_headers).unwrap(), 0);
            }
            publish(finally);
            let row = pc_network(&net).1;
            let data = if path == inspect { row } else { json!([row]) };
            super::wire::reply(engine.get_mut(), 200, data.to_string().as_bytes()).unwrap();
            drop(engine);
            let response = request.join().unwrap();
            assert!(response.starts_with(&format!("HTTP/1.1 {expected}")), "{response}");
            if expected == "200" {
                assert_eq!(response.split_once("\r\n\r\n").unwrap().1, "[]");
            }
        });
    }
}

#[test]
fn net_join_refuses_impersonation_settings_on_create_and_connect() {
    let net = "a".repeat(64);
    for (field, value) in [
        ("IPAMConfig", json!({"IPv4Address":"192.0.2.2"})),
        ("MacAddress", json!("02:00:00:00:00:02")),
        ("DNSNames", json!(["db"])),
        ("NetworkID", json!("b".repeat(64))),
    ] {
        let root = tempfile::tempdir().unwrap();
        let p = proxy(root.path());
        let container = "c".repeat(64);
        let engine = fake(
            root.path(),
            vec![
                pc_network(&net),
                clean_image(),
                (201, json!({"Id":container})),
                created(&container),
                joinable_container(&container),
                pc_network(&net),
            ],
        );
        let endpoint = json!({(field):value});
        let create = json!({"Image":"i","NetworkingConfig":{"EndpointsConfig":{"pc-deps":endpoint}}});
        let reply = run(&p, "POST", "/containers/create?name=work-client", create.to_string().as_bytes());
        assert!(reply.starts_with("HTTP/1.1 403") && reply.contains("unsupported endpoint settings"), "{reply}");
        assert!(run(&p, "POST", "/containers/create?name=work-client", JOINABLE_CREATE).starts_with("HTTP/1.1 201"));
        let connect = json!({"Container":"work-client","EndpointConfig":endpoint});
        let reply = run(&p, "POST", "/networks/pc-deps/connect", connect.to_string().as_bytes());
        assert!(reply.starts_with("HTTP/1.1 403") && reply.contains("unsupported endpoint settings"), "{reply}");
        assert_eq!(engine.join().unwrap().iter().filter(|call| call.starts_with("POST ")).count(), 1);
    }

    for (name, body) in [
        ("db", json!({})),
        ("work-client", json!({"Hostname":"db"})),
        ("work-client", json!({"MacAddress":"02:00:00:00:00:02"})),
        ("work-client", json!({"HostConfig":{"Privileged":true}})),
        ("work-client", json!({"HostConfig":{"CapAdd":["cap_NET_RAW"]}})),
        ("work-client", json!({"HostConfig":{"CapAdd":["NET_ADMIN"]}})),
        ("work-client", json!({"HostConfig":{"CapAdd":["ALL"],"CapDrop":["NET_RAW"]}})),
    ] {
        let root = tempfile::tempdir().unwrap();
        let p = proxy(root.path());
        let engine = fake(root.path(), vec![pc_network(&net)]);
        let mut body = body;
        body["Image"] = json!("i");
        body["HostConfig"]["NetworkMode"] = json!("pc-deps");
        let reply = run(&p, "POST", &format!("/containers/create?name={name}"), body.to_string().as_bytes());
        assert!(reply.starts_with("HTTP/1.1 403") && !reply.contains("awaiting approval"), "{reply}");
        assert_eq!(engine.join().unwrap().len(), 1);
    }

    for (section, field, value) in [
        ("", "Name", json!("/db")),
        ("Config", "Hostname", json!("db")),
        ("Config", "MacAddress", json!("02:00:00:00:00:02")),
        ("HostConfig", "CapDrop", json!([])),
        ("HostConfig", "CapAdd", json!(["NET_RAW"])),
        ("HostConfig", "Privileged", json!(true)),
    ] {
        let root = tempfile::tempdir().unwrap();
        let p = proxy(root.path());
        let container = "c".repeat(64);
        let mut inspect = joinable_container(&container);
        if section.is_empty() {
            inspect.1[field] = value;
        } else {
            inspect.1[section][field] = value;
        }
        let engine = fake(root.path(), vec![clean_image(), (201, json!({"Id":container})), created(&container), inspect, pc_network(&net)]);
        assert!(run(&p, "POST", "/containers/create?name=work-client", JOINABLE_CREATE).starts_with("HTTP/1.1 201"));
        let reply = run(&p, "POST", "/networks/pc-deps/connect", br#"{"Container":"work-client"}"#);
        assert!(reply.starts_with("HTTP/1.1 403") && !reply.contains("awaiting approval"), "{reply}");
        assert_eq!(engine.join().unwrap().iter().filter(|call| call.starts_with("POST ")).count(), 1);
    }
}

#[test]
fn net_join_routes_refuse_ineligible_networks_even_by_id() {
    let net = "a".repeat(64);
    for (field, value) in [
        ("Name", json!("host")),
        ("Name", json!("none")),
        ("Name", json!("bridge")),
        ("Labels", json!({OWNER:"other"})),
        ("Labels", json!({"io.github.nrubinmosin.luna.role":"bridge"})),
    ] {
        let root = tempfile::tempdir().unwrap();
        let p = proxy(root.path());
        let container = "c".repeat(64);
        let mut network = pc_network(&net);
        network.1[field] = value;
        let engine = fake(
            root.path(),
            vec![
                clean_image(),
                (201, json!({"Id":container})),
                created(&container),
                network.clone(),
                network.clone(),
                joinable_container(&container),
                network,
            ],
        );
        assert!(run(&p, "POST", "/containers/create?name=work-client", JOINABLE_CREATE).starts_with("HTTP/1.1 201"));
        for body in
            [json!({"Image":"i","HostConfig":{"NetworkMode":net}}), json!({"Image":"i","NetworkingConfig":{"EndpointsConfig":{(&net):{}}}})]
        {
            let reply = run(&p, "POST", "/containers/create?name=work-client", body.to_string().as_bytes());
            assert!(reply.starts_with("HTTP/1.1 403") && reply.contains(crate::proxy::NETWORK_MISSING), "{reply}");
        }
        assert!(run(&p, "POST", &format!("/networks/{net}/connect"), br#"{"Container":"work-client"}"#).starts_with("HTTP/1.1 404"));
        assert_eq!(engine.join().unwrap().iter().filter(|call| call.starts_with("POST ")).count(), 1);
    }
}

fn network_create(p: &Proxy, key: &str) -> String {
    let body = json!({"Image":"i","HostConfig":{"NetworkMode":format!("container:{key}")}});
    run(p, "POST", "/containers/create", body.to_string().as_bytes())
}

#[test]
fn container_network_refuses_missing_foreign_and_host_targets() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let donor = "a".repeat(64);
    let mut host_member = network_inspect(&donor, "guest", &"c".repeat(64));
    host_member.1["NetworkSettings"] = json!({"Networks":{"host":{}}});
    let engine = fake(
        root.path(),
        vec![
            clean_image(),
            (201, json!({"Id":donor})),
            created(&donor),
            (200, json!([{"Id":"b".repeat(64),"Names":["/no-receipt"],"Labels":{OWNER:"guest"}}])),
            (404, json!({"message":"engine detail"})),
            network_inspect(&donor, "other", "guest-net"),
            network_inspect(&donor, "guest", "host"),
            host_member,
        ],
    );
    assert!(run(&p, "POST", "/containers/create", br#"{"Image":"i"}"#).starts_with("HTTP/1.1 201"));
    let unavailable = "container network target is missing or not owned by this environment";
    for (key, reason) in [
        ("no-receipt", unavailable),
        (&donor, unavailable),
        (&donor, unavailable),
        (&donor, "container network target uses the host network"),
        (&donor, "container network target uses the host network"),
        ("", unavailable),
        ("a/b", unavailable),
    ] {
        let reply = network_create(&p, key);
        assert!(reply.starts_with("HTTP/1.1 403") && reply.contains(reason) && !reply.contains("engine detail"), "{reply}");
    }
    let requests = engine.join().unwrap();
    assert!(requests[3..].iter().all(|request| request.starts_with("GET /v1.45/containers/")));
}

#[test]
fn container_network_counts_only_owned_prefix_matches() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let first = format!("c{}", "a".repeat(63));
    let second = format!("c{}", "b".repeat(63));
    let inventory = json!([
        {"Id":first,"Labels":{OWNER:"guest"}},
        {"Id":second,"Labels":{OWNER:"guest"}},
        {"Id":"d".repeat(64),"Names":["/foreign"],"Labels":{OWNER:"other"}},
    ]);
    let mut replies = Vec::new();
    for key in [&first, &second] {
        replies.extend([clean_image(), (201, json!({"Id":key})), created(key)]);
    }
    replies.extend([(200, inventory.clone()), (200, inventory.clone()), (200, inventory)]);
    let engine = fake(root.path(), replies);
    for _ in 0..2 {
        assert!(run(&p, "POST", "/containers/create", br#"{"Image":"i"}"#).starts_with("HTTP/1.1 201"));
    }
    let ambiguous = network_create(&p, "c");
    assert!(ambiguous.starts_with("HTTP/1.1 403") && ambiguous.contains("matches multiple owned container IDs"), "{ambiguous}");
    let foreign = network_create(&p, "d");
    assert_eq!(foreign, network_create(&p, "absent"));
    assert!(foreign.starts_with("HTTP/1.1 403") && foreign.contains("missing or not owned"), "{foreign}");
    let requests = engine.join().unwrap();
    assert!(requests[6..].iter().all(|request| request.starts_with("GET /v1.45/containers/json?all=1&filters=")));
}

#[test]
fn container_network_rechecks_donor_on_start_and_restart() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let donor = "a".repeat(64);
    let child = "b".repeat(64);
    let replacement = "c".repeat(64);
    let donor_inspect = network_inspect(&donor, "guest", "guest-net");
    let child_inspect = network_inspect(&child, "guest", &format!("container:{donor}"));
    let mut reused_name = network_inspect(&replacement, "guest", "guest-net");
    reused_name.1["Name"] = json!(format!("/{donor}"));
    let mut replies = Vec::new();
    for key in [&donor, &replacement] {
        replies.extend([clean_image(), (201, json!({"Id":key})), created(key)]);
    }
    replies.extend([donor_inspect.clone(), clean_image(), donor_inspect.clone(), (201, json!({"Id":child})), created(&child)]);
    for (result, forwarded) in [
        (donor_inspect.clone(), true),
        (donor_inspect, true),
        ((404, Value::Null), false),
        (reused_name, false),
        (network_inspect(&donor, "other", "guest-net"), false),
        (network_inspect(&donor, "guest", "host"), false),
    ] {
        replies.extend([child_inspect.clone(), result]);
        if forwarded {
            replies.push((204, Value::Null));
        }
    }
    let engine = fake(root.path(), replies);
    for _ in 0..2 {
        assert!(run(&p, "POST", "/containers/create", br#"{"Image":"i"}"#).starts_with("HTTP/1.1 201"));
    }
    assert!(network_create(&p, &donor).starts_with("HTTP/1.1 201"));
    for action in ["start", "restart"] {
        let reply = run(&p, "POST", &format!("/containers/{child}/{action}"), &[]);
        assert!(reply.starts_with("HTTP/1.1 204"), "{reply}");
    }
    for (action, reason) in [
        ("start", "missing or not owned"),
        ("restart", "missing or not owned"),
        ("start", "missing or not owned"),
        ("restart", "uses the host network"),
    ] {
        let reply = run(&p, "POST", &format!("/containers/{child}/{action}"), &[]);
        assert!(reply.starts_with("HTTP/1.1 403") && reply.contains(reason), "{reply}");
    }
    let requests = engine.join().unwrap();
    assert!(requests[13].starts_with(&format!("POST /v1.45/containers/{child}/start ")));
    assert!(requests[16].starts_with(&format!("POST /v1.45/containers/{child}/restart ")));
    assert!(requests[17..].iter().skip(1).step_by(2).all(|request| request.starts_with(&format!("GET /v1.45/containers/{donor}/json "))));
    assert!(requests[17..].iter().all(|request| request.starts_with("GET /v1.45/containers/")));
}

#[test]
fn container_network_checks_a_donor_that_shares_a_namespace() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let base = "a".repeat(64);
    let donor = "b".repeat(64);
    let child = "c".repeat(64);
    let base_inspect = network_inspect(&base, "guest", "guest-net");
    let donor_inspect = network_inspect(&donor, "guest", &format!("container:{base}"));
    let engine = fake(
        root.path(),
        vec![
            clean_image(),
            (201, json!({"Id":base})),
            created(&base),
            base_inspect.clone(),
            clean_image(),
            base_inspect.clone(),
            (201, json!({"Id":donor})),
            created(&donor),
            donor_inspect.clone(),
            base_inspect.clone(),
            clean_image(),
            donor_inspect.clone(),
            base_inspect,
            (201, json!({"Id":child})),
            created(&child),
            network_inspect(&child, "guest", &format!("container:{donor}")),
            donor_inspect,
            network_inspect(&base, "guest", "host"),
        ],
    );
    assert!(run(&p, "POST", "/containers/create", br#"{"Image":"i"}"#).starts_with("HTTP/1.1 201"));
    assert!(network_create(&p, &base).starts_with("HTTP/1.1 201"));
    assert!(network_create(&p, &donor).starts_with("HTTP/1.1 201"));
    let reply = run(&p, "POST", &format!("/containers/{child}/start"), &[]);
    assert!(reply.starts_with("HTTP/1.1 403") && reply.contains("uses the host network"), "{reply}");
    let requests = engine.join().unwrap();
    assert!(requests[13].contains(&format!("container:{donor}")));
    assert!(requests[17].starts_with(&format!("GET /v1.45/containers/{base}/json ")));
}

#[test]
fn container_network_refuses_explicit_endpoints() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let reply = run(
        &p,
        "POST",
        "/containers/create",
        br#"{"Image":"i","HostConfig":{"NetworkMode":"container:target"},"NetworkingConfig":{"EndpointsConfig":{"guest-net":{}}}}"#,
    );
    assert!(reply.starts_with("HTTP/1.1 403") && reply.contains("container network mode cannot specify network endpoints"), "{reply}");
}

#[test]
fn creation_limits_and_private_roots() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    for path in [
        "/",
        "/proc",
        "/proc/42/root/etc",
        "/sys",
        "/dev",
        "/run",
        "/var",
        "/var/run",
        "/var/lib",
        "/var/lib/docker",
        "/var/lib/desktop-containerd",
        "/mnt",
        "/mnt/wsl",
        "/mnt/wsl/docker-desktop/sockets",
        "/mnt/host",
        "/mnt/host/d",
        "/host_mnt",
        "/host_mnt/c",
        "/path/docker.sock",
        "/outside/../run",
        "/outside",
        "//var/run",
    ] {
        assert!(prepare(&p, json!({"Binds":[format!("{path}:/data:ro")]})).is_err(), "{path}");
    }
    for key in ["luna-env-x", "luna-seed-x"] {
        for family in ["volumes", "networks"] {
            assert!(run(&p, "POST", &format!("/{family}/create"), json!({"Name":key}).to_string().as_bytes()).starts_with("HTTP/1.1 403"));
        }
        for path in ["create", "target/rename"] {
            assert!(run(&p, "POST", &format!("/containers/{path}?name={key}"), br#"{"Image":"i"}"#).starts_with("HTTP/1.1 403"));
        }
    }
    for field in [
        json!({"OomScoreAdj":-1}),
        json!({"Ulimits":[{"Name":"core","Soft":1,"Hard":1}]}),
        json!({"Ulimits":[{"Name":"nproc","Soft":1,"Hard":4097}]}),
        json!({"Ulimits":[{"Name":"nofile","Soft":1,"Hard":65537}]}),
        json!({"Ulimits":[{"Name":"nofile","Soft":-1,"Hard":1}]}),
        json!({"Ulimits":[{"Name":"nofile","Soft":2,"Hard":1}]}),
        json!({"Cgroup":"x"}),
        json!({"ContainerIDFile":"x"}),
        json!({"Isolation":"x"}),
        json!({"BlkioWeightDevice":[{}]}),
    ] {
        assert!(prepare(&p, field.clone()).is_err(), "{field}")
    }
    assert!(
        prepare(&p, json!({"OomScoreAdj":0,"Ulimits":[{"Name":"nofile","Soft":1,"Hard":65536},{"Name":"nproc","Soft":1,"Hard":4096}]}))
            .is_ok()
    );
}

#[test]
fn conflicts_and_stream_errors_are_generic() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let err = json!({"message":"foreign-id"});
    let server = fake(
        root.path(),
        vec![
            clean_image(),
            (409, err.clone()),
            clean_image(),
            (404, err.clone()),
            (200, json!({"Name":"v","Labels":{"x":"foreign-id"}})),
            (400, err.clone()),
            (500, err.clone()),
            clean_image(),
            (400, err.clone()),
            (503, err),
        ],
    );
    for (status, method, path, body) in [
        (409, "POST", "/containers/create", r#"{"Image":"i"}"#),
        (404, "POST", "/containers/create", r#"{"Image":"i"}"#),
        (409, "POST", "/volumes/create", r#"{"Name":"v"}"#),
        (400, "GET", "/events", ""),
        (500, "GET", "/events", ""),
        (400, "POST", "/containers/create", r#"{"Image":"i"}"#),
        (503, "GET", "/images/json", ""),
    ] {
        let result = run(&p, method, path, body.as_bytes());
        assert!(result.starts_with(&format!("HTTP/1.1 {status}")) && !result.contains("foreign-id"), "{result}");
    }
    server.join().unwrap();
}

#[test]
fn reconciliation_recovers_pending_only_and_retires_stale_ids() {
    let root = tempfile::tempdir().unwrap();
    let a = "a".repeat(64);
    let b = "b".repeat(64);
    let c = "c".repeat(64);
    let e = "e".repeat(64);
    let pending = json!({"environment":"guest","pending":["single-use","later"],"containers":[a,b],"execs":{e.clone():a},"started":[e],"volumes":{},"networks":[]});
    std::fs::write(root.path().join("receipts.json"), pending.to_string()).unwrap();
    let p = proxy(root.path());
    let rows = json!([{"Id":a,"Labels":{OWNER:"guest"}},{"Id":c,"Labels":{OWNER:"guest","io.github.nrubinmosin.luna.receipt":"single-use"}},
        {"Id":"d".repeat(64),"Labels":{OWNER:"guest","io.github.nrubinmosin.luna.receipt":"forged"}}]);
    let server = fake(
        root.path(),
        vec![
            (200, rows.clone()),
            (200, rows),
            (200, json!({"Running":false,"ExitCode":0})),
            (200, json!({"Id":a,"Config":{"Labels":{OWNER:"guest"}}})),
            (200, json!({})),
        ],
    );
    let list = run(&p, "GET", "/containers/json", &[]);
    assert!(list.contains(&c) && !list.contains(&"d".repeat(64)));
    p.reconcile().unwrap();
    let state = || serde_json::from_slice::<Value>(&std::fs::read(root.path().join("receipts.json")).unwrap()).unwrap();
    assert_eq!(state()["containers"], json!([a, c]));
    assert_eq!(state()["execs"], json!({}));
    assert_eq!(state()["pending"], json!(["later"]));
    assert!(run(&p, "DELETE", &format!("/containers/{a}"), &[]).starts_with("HTTP/1.1 200"));
    for action in ["die", "destroy", "start"] {
        assert_eq!(
            p.event_visible(&json!({"Type":"container","Action":action,"Actor":{"ID":a,"Attributes":{OWNER:"guest"}}})),
            action != "start"
        );
    }
    assert!(p.event_visible(&json!({"Type":"container","Action":"create","Actor":{"ID":b,"Attributes":{OWNER:"guest","io.github.nrubinmosin.luna.receipt":"later"}}})));
    assert_eq!(state()["containers"], json!([b, c]));
    assert_eq!(state()["pending"], json!([]));
    server.join().unwrap();
}

#[test]
fn lost_create_reply_leaves_durable_one_shot_receipt() {
    let root = tempfile::tempdir().unwrap();
    let socket = root.path().join("engine");
    let listener = UnixListener::bind(&socket).unwrap();
    let engine = thread::spawn(move || {
        let mut inspect = BufReader::new(listener.accept().unwrap().0);
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            assert_ne!(inspect.read_line(&mut head).unwrap(), 0)
        }
        crate::wire::reply(inspect.get_mut(), 200, clean_image().1.to_string().as_bytes()).unwrap();
        drop(inspect);
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream);
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut head).unwrap(), 0)
        }
        let size = head.lines().find_map(|s| s.strip_prefix("Content-Length: ")).unwrap().parse::<usize>().unwrap();
        let mut data = vec![0; size];
        reader.read_exact(&mut data).unwrap();
        serde_json::from_slice::<Value>(&data).unwrap()["Labels"].clone()
    });
    let _ = run(&proxy(root.path()), "POST", "/containers/create", br#"{"Image":"i"}"#);
    let labels = engine.join().unwrap();
    let p = proxy(root.path());
    let event = |key: &str| json!({"Type":"container","Action":"create","Actor":{"ID":key.repeat(64),"Attributes":labels}});
    std::fs::remove_file(socket).unwrap();
    let row = |k: &str, image: Value| json!({"Id":k.repeat(64),"Image":image,"Config":{"Labels":labels}});
    let engine = fake(
        root.path(),
        vec![
            (200, json!([{"Id":"b".repeat(64),"Labels":labels,"ImageID":"other"}])),
            (200, row("b", json!("other"))),
            (200, row("a", clean_image().1["Id"].clone())),
        ],
    );
    assert!(!run(&p, "GET", "/containers/json", &[]).contains(&"b".repeat(64)));
    assert!(!p.event_visible(&event("b")));
    assert!(p.event_visible(&event("a")));
    assert!(!p.event_visible(&event("b")));
    engine.join().unwrap();
}

#[test]
fn host_bind_refuses_writable_overlap_in_both_orders() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    std::fs::create_dir(&p.work).unwrap();
    let write = bind_source(r"D:\Projects", "dir", false);
    for read in [
        bind_source(r"D:\Projects", "dir", true),
        bind_source(r"D:\Projects\sub", "child", true),
        bind_source(r"D:\Parent", "parent", true),
    ] {
        let mut write = write.clone();
        write.parents.push("parent".into());
        for (first, second) in [(write.clone(), read.clone()), (read, write)] {
            assert!(super::proxy::Receipts::default().check_binds(&[first.clone(), second.clone()]).is_err());
            let state = json!({"environment":"guest","containers":[],"networks":[],"volumes":{},"execs":{},
                "pending_binds":{"claimed":[first]}});
            let receipts = serde_json::from_value::<super::proxy::Receipts>(state).unwrap();
            assert!(receipts.check_binds(&[second]).is_err());
        }
    }
    assert!(super::proxy::Receipts::default().check_binds(&[write, bind_source(r"D:\Projects2", "sibling", true)]).is_ok());
    assert!(prepare(&p, json!({"NetworkMode":"unowned","Binds":["/guest/work/x:/mnt"]})).is_err());
    assert!(!p.work.join("x").exists())
}

fn bind_source(path: &str, identity: &str, read_only: bool) -> super::host_bind::Source {
    super::host_bind::Source { path: path.into(), identity: identity.into(), read_only, parents: vec![] }
}

#[test]
fn host_bind_checks_rewrite_both_syntaxes_and_force_read_only() {
    use super::host_bind::{Backend, Resolved};
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let receipts = super::proxy::Receipts::default();
    let options = [
        json!({"Binds":[r"E:\alias:/fixtures:ro"]}),
        json!({"Mounts":[{"Type":"bind","Source":"/run/desktop/mnt/host/e/alias","Target":"/fixtures",
            "ReadOnly":true,"BindOptions":{"CreateMountpoint":true,"ReadOnlyForceRecursive":true}}]}),
        json!({"Binds":["/host_mnt/e/alias:/fixtures"]}),
    ];
    for (i, options) in options.into_iter().enumerate() {
        let mut create = parse::<model::Create>(json!({"Image":"i","HostConfig":options}).to_string().as_bytes()).unwrap();
        let mut risks = create.prepare(&p, &receipts, &mut Default::default()).unwrap();
        let read_only = i < 2;
        assert_eq!(create.host_binds()[0].read_only, read_only);
        let resolved = Resolved { source: bind_source(r"D:\real location", "file", read_only), granted: true, remember_folder: None };
        create.rewrite_host_binds(Backend::Vmm, &[resolved], &mut risks).unwrap();
        assert_eq!(risks.is_empty(), read_only);
        let config = serde_json::to_value(create).unwrap();
        assert!(config["HostConfig"]["Binds"].is_null());
        let mount = &config["HostConfig"]["Mounts"][0];
        assert_eq!(mount["Source"], "/host_mnt/d/real location");
        assert_eq!(mount["ReadOnly"], read_only);
        assert_eq!(mount["BindOptions"]["CreateMountpoint"], false);
        if read_only {
            assert_eq!(mount["BindOptions"]["ReadOnlyForceRecursive"], true);
        }
    }
}

#[test]
fn host_bind_refusal_names_the_limit_it_met() {
    use super::host_bind::{Action, Bind, OWN_LIMIT, SHARED_LIMIT};
    use std::time::{Duration, Instant};
    for (action, full, said) in [
        (Action::Reserve, "environment", OWN_LIMIT),
        (Action::Reserve, "shared", SHARED_LIMIT),
        // Before the person is asked.
        (Action::Check, "environment", OWN_LIMIT),
        (Action::Verify, "environment", "Windows host bind could not be verified"),
    ] {
        let control = super::control::Control::default();
        let refused = thread::scope(|scope| {
            let (link, sidecar) = UnixStream::pair().unwrap();
            // SAFETY: geteuid has no preconditions or side effects.
            scope.spawn(|| control.serve_with_receipts(sidecar, unsafe { libc::geteuid() }, Some));
            let binds = vec![Bind { source: "E:/data".into(), read_only: true }];
            let asked = scope.spawn(|| control.resolve_binds("guest", &"a".repeat(32), action, binds));
            let mut link = BufReader::new(link);
            let end = Instant::now() + Duration::from_secs(6);
            let mut call = |command: Value| {
                writeln!(link.get_mut(), "{}", json!({"version":1,"command":command})).unwrap();
                let mut line = String::new();
                link.read_line(&mut line).unwrap();
                serde_json::from_str::<Value>(&line).unwrap_or_default()
            };
            while call(json!({"op":"bind_probe"}))["probe"].is_null() {
                assert!(Instant::now() < end);
                thread::sleep(Duration::from_millis(5));
            }
            call(json!({"op":"bind_result","id":"a".repeat(32),"full":full}));
            drop(link);
            asked.join().unwrap().unwrap_err()
        });
        assert!(matches!(refused, super::Error::Denied(why) if why == said), "{refused:?}");
    }
}

#[test]
fn host_bind_grant_uses_the_private_link_and_sends_only_the_resolved_source() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    // The new volume beside the bind is looked up by all three checks and
    // by its own creation.
    let engine = answering(root.path(), 9, without_volumes);
    use std::time::{Duration, Instant};
    let reply = thread::scope(|scope| {
        let (control, sidecar) = UnixStream::pair().unwrap();
        control.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
        let serve = scope.spawn(|| {
            // SAFETY: geteuid has no preconditions or side effects.
            p.control.serve_with_receipts(sidecar, unsafe { libc::geteuid() }, |ids| p.missing_bind_receipts(ids)).unwrap();
        });
        let body = br#"{"Image":"i","HostConfig":{"Binds":["E:/junction:/fixtures:ro","new:/data"]}}"#;
        let client = scope.spawn(|| run(&p, "POST", "/containers/create", body));
        let mut control = BufReader::new(control);
        let mut call = |command: Value| {
            writeln!(control.get_mut(), "{}", json!({"version":1,"command":command})).unwrap();
            let mut line = String::new();
            assert_ne!(control.read_line(&mut line).unwrap(), 0);
            serde_json::from_str::<Value>(&line).unwrap()
        };
        let end = Instant::now() + Duration::from_secs(6);
        let mut check_id = None;
        for action in ["check", "reserve", "commit"] {
            let probe = loop {
                let value = call(json!({"op":"bind_probe"}));
                if !value["probe"].is_null() {
                    break value["probe"].clone();
                }
                assert!(!client.is_finished() && Instant::now() < end);
                thread::sleep(Duration::from_millis(5));
            };
            assert_eq!(probe["environment"], "guest");
            assert_eq!(probe["action"], action);
            assert_eq!(&probe["id"], check_id.get_or_insert_with(|| probe["id"].clone()));
            let absent = "0".repeat(32);
            let lookup = call(json!({"op":"bind_missing","ids":[probe["id"],absent]}));
            let expected = if action == "check" { json!([probe["id"], absent]) } else { json!([absent]) };
            assert_eq!(lookup["missing"], expected);
            let resolved = if action == "commit" {
                assert_eq!(probe["binds"], json!([]));
                json!([])
            } else {
                assert_eq!(probe["binds"][0], json!({"source":"E:/junction","read_only":true}));
                json!([{"source":bind_source(r"D:\Real Fixtures","fixture",true),"granted":true,"remember_folder":null}])
            };
            assert_eq!(call(json!({"op":"bind_result","id":probe["id"],"resolved":resolved}))["accepted"], true);
        }
        drop(control);
        serve.join().unwrap();
        client.join().unwrap()
    });
    assert!(reply.starts_with("HTTP/1.1 201"), "{reply}");
    let calls = engine.join().unwrap();
    let sent = posted(&calls);
    let [volume, create] = &sent[..] else { panic!("{sent:?}") };
    assert_eq!((&volume["Name"], &volume["Labels"][OWNER]), (&json!("new"), &json!("guest")));
    assert_eq!(create["HostConfig"]["Mounts"][0]["Source"], "/host_mnt/d/Real Fixtures");
    assert_eq!(create["HostConfig"]["Mounts"][0]["ReadOnly"], true);
    assert_eq!(create["HostConfig"]["Mounts"][1]["Source"], "new");
    assert!(!create.to_string().contains("junction"));
}

#[test]
fn host_bind_start_and_restart_recheck_path_and_identity_and_reject_legacy_mounts() {
    use std::time::{Duration, Instant};
    let old = bind_source(r"D:\fixture", "original", true);
    for route in ["start", "restart"] {
        for checked in [
            None,
            Some(old.clone()),
            Some(bind_source(r"D:\fixture", "different", true)),
            Some(bind_source(r"D:\elsewhere", "original", true)),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let key = "a".repeat(64);
            let mut state = json!({"environment":"guest","containers":[key],"networks":[],"volumes":{},"execs":{}});
            if checked.is_some() {
                state["host_binds"] = json!({(&key):[old.clone()]});
            }
            std::fs::write(root.join("receipts.json"), state.to_string()).unwrap();
            let p = proxy(root);
            let inspected = json!({"Id":key,"Config":{"Labels":{OWNER:"guest"}},"HostConfig":{"NetworkMode":"guest-net"},
                "Mounts":[{"Type":"bind","Source":"/host_mnt/d/fixture","RW":false}]});
            let allowed = checked.as_ref() == Some(&old);
            let mut replies = vec![(200, inspected)];
            if allowed {
                replies.push((204, Value::Null));
            }
            let engine = fake(root, replies);
            let target = format!("/containers/{key}/{route}");
            let response = thread::scope(|scope| {
                let Some(checked) = checked else { return run(&p, "POST", &target, &[]) };
                let (link, sidecar) = UnixStream::pair().unwrap();
                link.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
                let server = scope.spawn(|| {
                    // SAFETY: geteuid has no preconditions or side effects.
                    p.control.serve(sidecar, unsafe { libc::geteuid() }).unwrap();
                });
                let client = scope.spawn(|| run(&p, "POST", &target, &[]));
                let mut control = BufReader::new(link);
                let mut exchange = |command: Value| {
                    writeln!(control.get_mut(), "{}", json!({"version":1,"command":command})).unwrap();
                    let mut line = String::new();
                    control.read_line(&mut line).unwrap();
                    serde_json::from_str::<Value>(&line).unwrap()
                };
                let deadline = Instant::now() + Duration::from_secs(6);
                let probe = loop {
                    let value = exchange(json!({"op":"bind_probe"}));
                    if !value["probe"].is_null() {
                        break value["probe"].clone();
                    }
                    assert!(!client.is_finished() && Instant::now() < deadline);
                    thread::sleep(Duration::from_millis(5));
                };
                assert_eq!(probe["action"], "verify");
                assert_eq!(probe["binds"][0]["source"], old.path);
                exchange(json!({"op":"bind_result","id":probe["id"],"resolved":[
                    {"source":checked,"granted":false,"remember_folder":null}
                ]}));
                drop(control);
                server.join().unwrap();
                client.join().unwrap()
            });
            let calls = engine.join().unwrap();
            assert_eq!(calls.len(), if allowed { 2 } else { 1 });
            if allowed {
                assert!(response.starts_with("HTTP/1.1 204"), "{response}");
            } else {
                assert!(response.starts_with("HTTP/1.1 403") && response.contains("recreate the container"), "{response}");
            }
        }
    }
}

#[test]
fn classic_tags_checked_before_build_and_proven_afterwards() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    for option in [
        "networkmode=host",
        "extrahosts=x",
        "isolation=hyperv",
        "securityopt=x",
        "ulimits=x",
        "remote=x",
        "version=2",
        "outputs=x",
        "session=x",
        "pull=1",
        "t=*",
        "dockerfile=../x",
        "buildargs=%7B%22x%22:1%7D",
    ] {
        assert!(run(&p, "POST", &format!("/build?{option}"), b"tar").starts_with("HTTP/1.1 403"), "{option}")
    }
    let id = format!("sha256:{}", "a".repeat(64));
    let image = json!({"Id":id});
    let missing = (404, json!({}));
    let server = fake(
        root.path(),
        vec![
            missing.clone(),
            (200, image.clone()), // second tag foreign
            missing.clone(),
            missing.clone(),
            missing.clone(), // recheck both before POST
            missing.clone(),
            (200, json!({"aux":{"ID":id}})),
            (200, image.clone()),
            (200, image.clone()),
            (200, image.clone()),
            missing,
            (201, json!({})),
            (200, image.clone()),
            (200, image.clone()),
            (200, image.clone()),
            (200, json!([])),
            (200, image.clone()),
            (200, image),
        ],
    );
    assert!(run(&p, "POST", "/build?t=a&t=b", b"tar").starts_with("HTTP/1.1 403"));
    assert!(run(&p, "POST", "/build?t=a&t=b", b"tar").contains(&id));
    let p = proxy(root.path());
    assert!(run(&p, "POST", "/images/a/tag?repo=alias&tag=dev", &[]).starts_with("HTTP/1.1 201"));
    assert!(run(&p, "DELETE", "/images/alias:dev", &[]).starts_with("HTTP/1.1 200"));
    assert!(run(&p, "DELETE", "/images/foreign", &[]).starts_with("HTTP/1.1 404"));
    assert!(run(&p, "POST", "/images/foreign/tag?repo=alias", &[]).starts_with("HTTP/1.1 404"));
    let requests = server.join().unwrap();
    assert!(requests[6].contains("networkmode=guest-net") && requests[6].ends_with("\r\n\r\ntar"));
    assert!(requests[6].contains("Content-Type: application/x-tar"));
    assert!(requests[11].contains(&format!("/images/{id}/tag?")));
    assert!(requests[15].contains("/images/docker.io/library/alias:dev?noprune=1"));
}

#[test]
fn pull_is_single_tag_and_image_receipts_are_digest_bound() {
    use crate::images::Tag;
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let id = format!("sha256:{}", "a".repeat(64));
    let manifest = format!("sha256:{}", "b".repeat(64));
    let tag = Tag::parse("test").unwrap();
    assert_eq!(tag, Tag::parse("index.docker.io/library/test:latest").unwrap());
    let server = fake(
        root.path(),
        vec![
            (404, json!({})),
            (200, json!({"status":format!("Digest: {manifest}")})),
            (200, json!({"Id":id})),
            (200, json!({"Id":id})),
            (200, json!({"Id":format!("sha256:{}","b".repeat(64))})),
        ],
    );
    assert!(run(&p, "POST", "/images/create?fromImage=test", &[]).contains(&manifest));
    let lease = p.images.reserve([tag.clone()].into()).unwrap();
    assert!(p.images.reserve([tag.clone()].into()).is_err());
    drop(lease);
    assert!(p.images.reserve([tag].into()).is_err());
    let requests = server.join().unwrap();
    assert!(requests[1].contains("fromImage=docker.io%2Flibrary%2Ftest&tag=latest"));
}

#[test]
fn a_digest_pull_reaches_the_engine_without_a_tag_and_leaves_no_receipt() {
    let digest = format!("sha256:{}", "b".repeat(64));
    let clean = "docker.io%2Flibrary%2Ftest";
    for (query, repo) in [
        (format!("fromImage=test&tag={digest}"), clean),
        (format!("fromImage=docker.io%2Flibrary%2Ftest&tag={digest}"), clean),
        (format!("fromImage=test:latest&tag={digest}"), clean),
        (format!("fromImage=test@{digest}"), clean),
        (format!("fromImage=test@{digest}&tag="), clean),
        (format!("fromImage=test:dev%40{digest}"), clean),
        (format!("fromImage=test@{digest}&tag=dev"), clean),
        (format!("fromImage=test:dev@{digest}&tag={digest}"), clean),
        (format!("fromImage=test:a@{digest}&tag=b"), clean),
        (format!("fromImage=localhost:5000/a/b&tag={digest}"), "localhost%3A5000%2Fa%2Fb"),
        (format!("fromImage=cgr.dev/chainguard/minio:latest@{digest}"), "cgr.dev%2Fchainguard%2Fminio"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let p = proxy(root.path());
        // One reply: nothing is looked up before the pull or after it.
        let server = fake(root.path(), vec![(200, json!({"status":format!("Digest: {digest}")}))]);
        let reply = run(&p, "POST", &format!("/images/create?{query}"), &[]);
        assert!(reply.starts_with("HTTP/1.1 200") && reply.contains(&digest), "{query}: {reply}");
        let expected = format!("POST /v1.45/images/create?fromImage={repo}&tag=sha256%3A{} HTTP/1.1\r\n", "b".repeat(64));
        assert!(server.join().unwrap()[0].starts_with(&expected), "{query}");
        assert!(!root.path().join("images.json").exists(), "{query}");
    }
}

#[test]
fn malformed_and_conflicting_digest_pulls_never_reach_the_engine() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let (hex, digest) = ("b".repeat(64), format!("sha256:{}", "b".repeat(64)));
    let bad = [
        "sha256:".into(),
        "sha256:bb".into(),
        format!("{digest}b"),
        format!("sha256:{}", "g".repeat(64)),
        format!("sha256:{}", "B".repeat(64)),
        format!("SHA256:{hex}"),
        format!("sha512:{hex}{hex}"),
        format!("{digest}@{digest}"),
        format!("{digest}%20"),
        format!("{digest}%26all=1"),
        format!("latest@{digest}"),
    ];
    for value in &bad {
        for query in [format!("fromImage=test&tag={value}"), format!("fromImage=test@{value}"), format!("fromImage=test@{value}&tag=dev")] {
            let reply = run(&p, "POST", &format!("/images/create?{query}"), &[]);
            assert!(reply.starts_with("HTTP/1.1 403") && reply.contains("invalid image digest"), "{query}: {reply}");
            assert!(reply.contains("64 lowercase hex") && !reply.contains("tags are protected"), "{reply}");
        }
    }
    assert!(run(&p, "POST", "/images/create?fromImage=test@&tag=dev", &[]).contains("invalid image digest"));
    let other = format!("sha256:{}", "c".repeat(64));
    let reply = run(&p, "POST", &format!("/images/create?fromImage=test@{digest}&tag={other}"), &[]);
    assert!(reply.contains("conflicting image digests"), "{reply}");
    // A digest loosens nothing about the name beside it.
    for name in ["", "Test", "a//b", "../a", "host:x/a", "sha256", "test:", "test:-x", "test:a:b", &hex] {
        for query in [format!("fromImage={name}&tag={digest}"), format!("fromImage={name}@{digest}")] {
            let reply = run(&p, "POST", &format!("/images/create?{query}"), &[]);
            assert!(reply.starts_with("HTTP/1.1 403") && reply.contains("invalid image name"), "{query}: {reply}");
        }
    }
    // The tag beside a digest replaces the name's and is still checked.
    for query in [format!("fromImage=test:-a@{digest}&tag=b"), format!("fromImage=test:a@{digest}&tag=-b")] {
        let reply = run(&p, "POST", &format!("/images/create?{query}"), &[]);
        assert!(reply.contains("invalid image name"), "{query}: {reply}");
    }
    // Docker's domain grammar, and a port of digits only.
    for name in ["a_b.io/x", "a..b.io/x", "-a.io/x", "a.io:+1/x", "a.io:/x", "[::1]:5000/x", "A.io/x"] {
        assert!(crate::images::Tag::parse(name).is_err(), "{name}");
    }
    for name in ["a-b.io/x", "localhost:5000/x", "127.0.0.1:5000/x_y", "registry.io/a__b/c.d"] {
        assert!(crate::images::Tag::parse(name).is_ok(), "{name}");
    }
}

#[test]
fn a_digest_pull_still_checks_the_platform() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let digest = format!("sha256:{}", "b".repeat(64));
    let version = (200, json!({"Arch":"amd64","Os":"linux"}));
    let server = fake(root.path(), vec![version.clone(), version, (200, json!({"status":"done"}))]);
    let pull = |platform: &str| run(&p, "POST", &format!("/images/create?fromImage=test&tag={digest}&platform={platform}"), &[]);
    assert!(pull("linux/arm64").contains("non-native image platform"));
    assert!(pull("Linux/AMD64").contains("done"));
    assert!(server.join().unwrap()[2].contains("&platform=linux%2Famd64 "));
}

#[test]
fn a_digest_pull_claims_no_tag_and_a_digest_names_none_to_write_or_remove() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let digest = format!("sha256:{}", "b".repeat(64));
    let foreign = (200, json!({"Id":digest,"RepoTags":["test:latest"],"RepoDigests":[format!("test@{digest}")]}));
    let pulled = (200, json!({"status":format!("Digest: {digest}")}));
    let server = fake(root.path(), vec![pulled, foreign.clone(), foreign.clone(), foreign.clone(), foreign]);
    assert!(run(&p, "POST", &format!("/images/create?fromImage=test:latest&tag={digest}"), &[]).contains("Digest: "));
    // This PC's tag of the same image stays out of reach.
    assert!(run(&p, "POST", "/build?t=test", b"tar").contains("foreign image name"));
    assert!(run(&p, "POST", "/images/create?fromImage=test", &[]).contains("foreign image name"));
    assert!(run(&p, "DELETE", "/images/test:latest", &[]).starts_with("HTTP/1.1 404"));
    assert!(run(&p, "DELETE", &format!("/images/{digest}"), &[]).starts_with("HTTP/1.1 404"));
    let requests = server.join().unwrap();
    assert!(requests[1..].iter().all(|r| r.starts_with("GET ")), "{requests:?}");
    // From here on nothing asks the engine, which is gone.
    for name in [format!("test@{digest}"), format!("test:latest@{digest}")] {
        for (method, path) in [("DELETE", format!("/images/{name}")), ("POST", format!("/images/{name}/tag?repo=mine"))] {
            assert!(run(&p, method, &path, &[]).starts_with("HTTP/1.1 404"), "{method} {path}");
        }
        for (path, body) in [
            (format!("/build?t={name}"), b"tar".to_vec()),
            (format!("/images/a/tag?repo={name}"), vec![]),
            (format!("/images/create?fromSrc=-&repo={name}"), b"tar".to_vec()),
            ("/images/load".into(), crate::archive::fixture(&[("manifest.json", &format!(r#"[{{"RepoTags":["{name}"]}}]"#))])),
        ] {
            let reply = run(&p, "POST", &path, &body);
            assert!(reply.starts_with("HTTP/1.1 403"), "{path}: {reply}");
        }
    }
    assert!(run(&p, "POST", &format!("/images/a/tag?repo=test&tag={digest}"), &[]).contains("invalid image name"));
    assert!(run(&p, "POST", &format!("/images/create?fromSrc=-&repo=test&tag={digest}"), b"tar").contains("invalid image name"));
    assert!(!root.path().join("images.json").exists());
}

#[test]
fn build_load_and_import_do_not_ask_and_load_rechecks_the_destination() {
    for (route, payload) in [
        ("/build", b"tar".to_vec()),
        ("/images/load", crate::archive::fixture(&[("manifest.json", "[]")])),
        ("/images/create?fromSrc=-", b"tar".to_vec()),
    ] {
        let root = tempfile::tempdir().unwrap();
        let p = proxy(root.path());
        let server = fake(root.path(), vec![(200, json!({"stream":"done"}))]);
        assert!(run(&p, "POST", route, &payload).contains("done"));
        assert!(server.join().unwrap()[0].starts_with("POST "));
    }
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let payload = crate::archive::fixture(&[("manifest.json", r#"[{"RepoTags":["local:tag"]}]"#)]);
    let server = fake(root.path(), vec![(404, json!({})), (404, json!({})), (200, json!({"stream":"loaded"})), clean_image()]);
    assert!(run(&p, "POST", "/images/load", &payload).contains("unexpected image"));
    assert_eq!(server.join().unwrap().len(), 4);
    assert!(!root.path().join("images.json").exists());
}

#[test]
fn a_refused_archive_is_told_what_is_wrong_with_it() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let payload = crate::archive::fixture(&[("manifest.json", "[{\"caf\u{e9}\":1}]")]);
    let reply = run(&p, "POST", "/images/load", &payload);
    assert!(reply.starts_with("HTTP/1.1 403") && reply.contains("not plain ASCII") && reply.contains("docker save"), "{reply}");
}

#[test]
fn load_sends_the_archive_it_rebuilt() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let payload = crate::archive::fixture(&[("a-blob", "first"), ("manifest.json", "[]")]);
    let sent = crate::archive::rebuild(&payload).unwrap();
    assert_ne!(sent, payload);
    let server = fake(root.path(), vec![(200, json!({"stream":"done"}))]);
    assert!(run(&p, "POST", "/images/load", &payload).contains("done"));
    let requests = server.join().unwrap();
    assert_eq!(requests[0].split_once("\r\n\r\n").unwrap().1, std::str::from_utf8(&sent).unwrap());
}

#[test]
fn import_rejects_an_unexpected_destination_after_upload() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let imported = (200, json!({"status":format!("sha256:{}","e".repeat(64))}));
    let server = fake(root.path(), vec![(404, json!({})), (404, json!({})), imported, clean_image()]);
    assert!(run(&p, "POST", "/images/create?fromSrc=-&repo=example", b"tar").contains("import destination could not be verified"));
    assert_eq!(server.join().unwrap().len(), 4);
    assert!(!root.path().join("images.json").exists());
}

#[test]
fn no_receipt_from_a_changed_tag_or_an_unrelated_alias() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let id = format!("sha256:{}", "a".repeat(64));
    let name = crate::images::Tag::parse("test").unwrap();
    let other = format!("sha256:{}", "b".repeat(64));
    let server = fake(
        root.path(),
        vec![
            (404, json!({})),
            (200, json!({"Id":other})),
            (404, json!({})),
            (200, json!({"Id":id})),
            (200, json!({"Id":id,"RepoTags":["test:latest","another:latest"]})),
            (200, json!({"Id":id})),
            (200, json!({"Id":id,"RepoTags":["other:latest"]})),
        ],
    );
    {
        let lease = p.images.reserve([name.clone()].into()).unwrap();
        assert!(lease.record(&id).is_err());
    }
    assert!(!root.path().join("images.json").exists());
    p.images.reserve([name].into()).unwrap().record(&id).unwrap();
    assert!(run(&p, "DELETE", &format!("/images/{id}"), &[]).starts_with("HTTP/1.1 403"));
    assert!(run(&p, "POST", &format!("/images/{id}/tag?repo=dest"), &[]).starts_with("HTTP/1.1 404"));
    assert!(server.join().unwrap().iter().all(|r| r.starts_with("GET ")));
}

#[test]
fn classic_build_rechecks_tags_before_forwarding() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let engine = fake(root.path(), vec![(404, json!({})), clean_image()]);
    let reply = run(&p, "POST", "/build?t=app:x", b"tar");
    assert!(reply.starts_with("HTTP/1.1 403") && reply.contains("foreign image name"));
    let requests = engine.join().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().all(|r| r.starts_with("GET /v1.45/images/docker.io/library/app:x/json ")));
}

#[test]
fn native_platform_only_and_classic_intermediates_removed() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let version = (200, json!({"Arch":"amd64","Os":"linux"}));
    let server = fake(root.path(), vec![version.clone(), version.clone(), version, (200, json!({"stream":"done"}))]);
    for (path, body) in
        [("/build?platform=linux%2Farm64", &b"tar"[..]), ("/images/create?fromImage=test&platform=windows%2Famd64", &[][..])]
    {
        assert!(run(&p, "POST", path, body).contains("non-native image platform"));
    }
    let route = "/build?platform=linux%2Famd64&q=1&rm=0&forcerm=false";
    assert!(run(&p, "POST", route, b"tar").contains("done"));
    let req = &server.join().unwrap()[3];
    for key in ["q=1", "rm=1", "forcerm=1", "platform=linux%2Famd64"] {
        assert!(req.contains(key))
    }
    assert!(!req.contains("rm=0"));
}

#[test]
fn foreign_load_tag_and_inherited_luna_labels_refused_before_post() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let mut image = clean_image();
    image.1["Config"]["Labels"] = json!({"IO.github.nrubinmosin.luna.receipt":"x"});
    let server = fake(root.path(), vec![(404, json!({})), image.clone(), image]);
    let data = crate::archive::fixture(&[("manifest.json", r#"[{"RepoTags":["a","foreign"]}]"#)]);
    assert!(run(&p, "POST", "/images/load", &data).contains("foreign image name"));
    assert!(run(&p, "POST", "/containers/create", br#"{"Image":"i"}"#).contains("reserved image label"));
    assert!(server.join().unwrap().iter().all(|r| r.starts_with("GET ")));
}

#[test]
fn short_image_id_requires_all_digest_repositories_to_be_owned() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let id = format!("sha256:{}", "a".repeat(64));
    let image = |repo: &str| (200, json!({"Id":id,"RepoTags":["test:tag"],"RepoDigests":[format!("{repo}@{id}")]}));
    let server = fake(root.path(), vec![(404, json!({})), image("test"), image("foreign"), image("test"), image("test"), (200, json!([]))]);
    p.images.reserve([crate::images::Tag::parse("test:tag").unwrap()].into()).unwrap().record(&id).unwrap();
    let path = "/images/aaaaaaaaaaaa";
    assert!(run(&p, "DELETE", path, &[]).contains("unowned image digest"));
    assert!(run(&p, "DELETE", path, &[]).starts_with("HTTP/1.1 200"));
    assert!(server.join().unwrap()[5].starts_with(&format!("DELETE /v1.45/images/{id}?noprune=1 ")));
}

#[test]
fn no_removal_while_a_pull_without_receipt_pins_the_image_by_digest() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let id = format!("sha256:{}", "a".repeat(64));
    let manifest = format!("sha256:{}", "b".repeat(64));
    let derived = format!("test@{id}");
    // The containerd store lists a pin in RepoTags. The graph store lists
    // one in RepoDigests under the manifest digest. A RepoDigests entry
    // derived from a tag and the image ID pins nothing.
    let images = [
        json!({"Id":id,"RepoTags":["test:tag",format!("test@{id}")],"RepoDigests":[derived]}),
        json!({"Id":id,"RepoTags":["test:tag",format!("test:old@{id}")],"RepoDigests":[derived]}),
        json!({"Id":id,"RepoTags":["test:tag",format!("other@{id}")],"RepoDigests":[derived]}),
        json!({"Id":id,"RepoTags":["test:tag"],"RepoDigests":[format!("test@{manifest}")]}),
    ];
    let mut replies = vec![(404, json!({})), (200, json!({"Id":id}))];
    for image in &images {
        replies.extend([(200, image.clone()), (200, image.clone()), (200, image.clone())]);
    }
    let clean = json!({"Id":id,"RepoTags":["test:tag"],"RepoDigests":[derived]});
    replies.extend([(200, clean.clone()), (200, clean), (200, json!([]))]);
    let server = fake(root.path(), replies);
    p.images.reserve([crate::images::Tag::parse("test:tag").unwrap()].into()).unwrap().record(&id).unwrap();
    for image in &images {
        for path in [format!("/images/{id}"), "/images/aaaaaaaaaaaa".into(), "/images/test:tag".into()] {
            let reply = run(&p, "DELETE", &path, &[]);
            assert!(reply.starts_with("HTTP/1.1 403") && reply.contains("pinned by digest"), "{image} {path}: {reply}");
            assert!(reply.contains("Remove the image from This PC"), "{reply}");
        }
    }
    assert!(run(&p, "DELETE", "/images/test:tag", &[]).starts_with("HTTP/1.1 200"));
    let requests = server.join().unwrap();
    assert!(requests[..requests.len() - 1].iter().all(|r| r.starts_with("GET ")));
    assert!(requests.last().unwrap().starts_with("DELETE /v1.45/images/docker.io/library/test:tag?noprune=1 "));
    let receipts: Value = serde_json::from_slice(&std::fs::read(root.path().join("images.json")).unwrap()).unwrap();
    assert_eq!(receipts["tags"], json!({}));
}

#[test]
fn incomplete_pull_does_not_inspect_or_record() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let server = fake(root.path(), vec![(404, json!({})), (200, json!({"status":"Pulling layer"}))]);
    assert!(run(&p, "POST", "/images/create?fromImage=test", &[]).contains("Pulling layer"));
    assert_eq!(server.join().unwrap().len(), 2);
    assert!(!root.path().join("images.json").exists());
}

#[test]
fn original_name_is_preserved_and_tag_race_discards_only_created_id() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let key = "c".repeat(64);
    let server = fake(
        root.path(),
        vec![
            (200, json!({"Id":clean_image().1["Id"],"Config":null})),
            (201, json!({"Id":key})),
            (200, json!({"Id":key,"Image":format!("sha256:{}","a".repeat(64))})),
            (204, Value::Null),
        ],
    );
    let result = run(&p, "POST", "/containers/create?name=workload", br#"{"Image":"image:latest"}"#);
    assert!(result.contains("container image changed during creation"), "{result}");
    let requests = server.join().unwrap();
    assert!(requests[1].contains(r#""Image":"image:latest""#));
    assert!(requests[2].starts_with(&format!("GET /v1.45/containers/{key}/json ")));
    assert!(requests[3].starts_with(&format!("DELETE /v1.45/containers/{key}?force=1&v=1 ")));
    let state: Value = serde_json::from_slice(&std::fs::read(root.path().join("receipts.json")).unwrap()).unwrap();
    assert_eq!(state["pending"], json!([]));
    assert_eq!(state["pending_images"], json!({}));
    assert_eq!(state["containers"], json!([]));
}

#[test]
fn platform_normalization_keeps_only_native_variants() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let version = |arch: &str| (200, json!({"Os":"linux","Arch":arch}));
    let missing = (404, json!({}));
    let pull = (200, json!({"error":"missing"}));
    let server = fake(
        root.path(),
        vec![
            missing.clone(),
            pull.clone(),
            version("arm64"),
            missing.clone(),
            pull.clone(),
            version("arm"),
            (200, json!({"Architecture":"armv7l"})),
            missing,
            pull,
            version("arm"),
            version("arm"),
            (200, json!({"Architecture":"armv6l"})),
        ],
    );
    for platform in ["", "Linux/ARM64/V8", "linux/arm/v7"] {
        assert!(run(&p, "POST", &format!("/images/create?fromImage=app&platform={platform}"), &[]).contains("missing"));
    }
    assert!(run(&p, "POST", "/build?platform=linux/arm/v6", b"tar").contains("non-native"));
    assert!(run(&p, "POST", "/build?platform=linux/arm/v7", b"tar").contains("non-native"));
    let requests = server.join().unwrap();
    assert!(!requests[1].contains("platform="));
    assert!(requests[4].contains("platform=linux%2Farm64%2Fv8"));
    assert!(requests[8].contains("platform=linux%2Farm%2Fv7"));
}

#[test]
fn no_subpath_into_management_data_while_work_is_shared() {
    let root = tempfile::tempdir().unwrap();
    let mut p = proxy(root.path());
    p.config.work_volume = None;
    for source in ["/guest/work", "/guest/work/project"] {
        let value = json!({"Image":"alpine","HostConfig":{"Binds":[format!("{source}:/app")]}});
        assert!(run(&p, "POST", "/containers/create", &serde_json::to_vec(&value).unwrap()).contains("isolated work volume"));
    }
}

#[test]
fn docker_py_early_reply_and_canonical_retry() {
    for different in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let p = proxy(root.path());
        let body = r#"{"Image":"i","HostConfig":{"Privileged":true,"NetworkMode":"none"}}"#;
        let engine =
            (!different).then(|| fake(root.path(), vec![clean_image(), (201, json!({"Id":"c".repeat(64)})), created(&"c".repeat(64))]));
        thread::scope(|s| {
            let (mut client, server) = UnixStream::pair().unwrap();
            let (controller, peer) = UnixStream::pair().unwrap();
            let mut reader = BufReader::new(controller);
            // SAFETY: geteuid has no preconditions.
            let uid = unsafe { libc::geteuid() };
            let control = &p.control;
            s.spawn(move || control.serve(peer, uid).unwrap());
            s.spawn(|| exchange(server, &p));
            write!(client,"POST /v1.45/containers/create?name=workload&platform=linux%2Famd64 HTTP/1.1\r\nHost: local\r\nUser-Agent: docker-sdk-python/7.1.0\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
            let mut send = |command: Value| {
                writeln!(reader.get_mut(), "{}", json!({"version":1,"command":command})).unwrap();
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                serde_json::from_str::<Value>(&line).unwrap()
            };
            let start = std::time::Instant::now();
            let id = loop {
                let r = send(json!({"op":"list"}));
                if r["held"]["waiting"] == true {
                    break r["held"]["id"].clone();
                }
                assert!(start.elapsed().as_secs() < 3);
                thread::sleep(std::time::Duration::from_millis(5));
            };
            p.control.advance(46);
            client.set_read_timeout(Some(std::time::Duration::from_secs(3))).unwrap();
            let mut reply = String::new();
            client.read_to_string(&mut reply).unwrap();
            assert!(reply.contains("waiting for operator approval in the Luna window; retry the same command after they approve"));
            assert_eq!(send(json!({"op":"list"}))["held"]["waiting"], false);
            assert_eq!(send(json!({"op":"approve","id":id}))["accepted"], true);
            let retry = r#" { "HostConfig":{"NetworkMode":"none","Privileged":true}, "Image":"i" } "#;
            let retry = if different { retry.replace("\"i\"", "\"j\"") } else { retry.to_owned() };
            let reply = run(&p, "POST", "/containers/create?platform=linux%2Famd64&name=workload", retry.as_bytes());
            assert_eq!(reply.starts_with("HTTP/1.1 201"), !different, "{reply}");
            assert_eq!(!send(json!({"op":"list"}))["held"].is_null(), different);
            drop(reader);
        });
        if let Some(engine) = engine {
            assert_eq!(engine.join().unwrap().len(), 3);
        }
    }
}

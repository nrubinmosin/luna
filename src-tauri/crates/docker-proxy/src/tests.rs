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

fn proxy(root: &Path) -> Proxy {
    let config=strict(br#"{"environment":"guest","default_network":"guest-net","gid":1000,"control_uid":1001,"guest_work":"/guest/work","work_volume":"work","socket_volume":"ipc","private_volumes":["management","exe","state"]}"#).unwrap();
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
fn fake(root: &Path, replies: Vec<(u16, Value)>) -> thread::JoinHandle<Vec<String>> {
    let listener = UnixListener::bind(root.join("engine")).unwrap();
    thread::spawn(move || {
        replies
            .into_iter()
            .map(|(code, reply)| {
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
                super::wire::reply(reader.get_mut(), code, reply.to_string().as_bytes()).unwrap();
                req
            })
            .collect()
    })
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
    for (method, path) in [("DELETE", "/images/x"), ("PUT", "/containers/x/archive")] {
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
    let risks = c.prepare(p, &Default::default())?;
    if risks.is_empty() {
        c.materialize(p, &mut Default::default())?;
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
        json!({"Binds":["/outside:/work"]}),
    ] {
        assert_eq!(prepare(&p, field.clone()).unwrap().1.len(), 1, "{field}")
    }
    for key in ["NetworkMode", "PidMode", "IpcMode", "UTSMode", "CgroupnsMode", "UsernsMode"] {
        assert_eq!(prepare(&p, json!({key:"host"})).unwrap().1.len(), 1);
        assert!(prepare(&p, json!({key:"container:other"})).is_err())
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
    for source in ["management", "exe", "state", "work", "ipc", "other", "", &"a".repeat(64)] {
        for host in [json!({"Binds":[format!("{source}:/t")]}), json!({"Mounts":[{"Type":"volume","Source":source,"Target":"/t"}]})] {
            assert!(matches!(prepare(&p, host), Err(Error::Missing)));
        }
    }
    assert!(prepare(&p, json!({"SecurityOpt":["no-new-privileges"]})).unwrap().1.is_empty())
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
fn receipts_survive_restart_and_names_become_ids() {
    let root = tempfile::tempdir().unwrap();
    let key = "a".repeat(64);
    let owned = json!({"Id":key,"Labels":{OWNER:"guest"}});
    let forged = json!({"Id":"b".repeat(64),"Labels":{OWNER:"guest"}});
    let engine = fake(
        root.path(),
        vec![
            (201, json!({"Id":key})),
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
    assert!(requests[0].contains(OWNER));
    assert!(!requests[1].contains("limit") && requests[1].contains("all=1"));
    assert!(requests[3].starts_with(&format!("GET /v1.45/containers/{key}/json ")));
}

#[test]
fn prune_uses_individual_owned_ids() {
    let root = tempfile::tempdir().unwrap();
    let key = "a".repeat(64);
    let list = json!([
        {"Id":key,"Labels":{OWNER:"guest"},"State":"exited"},
        {"Id":"b".repeat(64),"Labels":{OWNER:"guest"},"State":"exited"}]);
    let engine = fake(root.path(), vec![(201, json!({"Id":key})), (200, list), (200, json!({}))]);
    let p = proxy(root.path());
    run(&p, "POST", "/containers/create", br#"{"Image":"i"}"#);
    let result = run(&p, "POST", "/containers/prune", &[]);
    assert!(result.contains(&key) && !result.contains(&"b".repeat(64)));
    let requests = engine.join().unwrap();
    assert!(requests[2].starts_with(&format!("DELETE /v1.45/containers/{key} ")));
}

#[test]
fn version_response_and_ping_advertise_only_145() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let version = json!({"ApiVersion":"1.57","Components":[{"Name":"Engine","Details":{"ApiVersion":"1.57","MinAPIVersion":"1.40"}}]});
    let engine = fake(root.path(), vec![(200, version); 2]);
    assert!(run(&p, "HEAD", "/_ping", &[]).contains("API-Version: 1.45\r\n"));
    let v = run(&p, "GET", "/version", &[]);
    assert!(v.contains(r#""ApiVersion":"1.45""#) && v.contains(r#""MinAPIVersion":"1.45""#));
    assert!(!v.contains("1.57") && !v.contains("1.40"));
    engine.join().unwrap();
}

#[test]
fn actual_approval_forwards_one_prepared_request() {
    for (approved, changed) in [(true, false), (false, false), (true, true)] {
        let root = tempfile::tempdir().unwrap();
        let p = proxy(root.path());
        std::fs::create_dir(&p.work).unwrap();
        let engine = if changed {
            let network = |c: &str| json!({"Id":c.repeat(64),"Labels":{OWNER:"guest"},"Driver":"bridge"});
            let listener = fake(root.path(), vec![(201, network("a")), (201, network("b")), (200, network("a")), (200, network("b"))]);
            for name in ["net1", "net2"] {
                assert!(run(&p, "POST", "/networks/create", json!({"Name":name}).to_string().as_bytes()).starts_with("HTTP/1.1 201"));
            }
            Some(listener)
        } else {
            approved.then(|| fake(root.path(), vec![(201, json!({"Id":"c".repeat(64)}))]))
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
            let payload = json!({"Image":"i","Cmd":["true"],"HostConfig":{"Privileged":true,"NetworkMode":if changed{"net1"}else{"bridge"},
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
            assert_eq!(held["fields"], json!(["Privileged container"]));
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
                assert_eq!(requests.len(), 4);
                continue;
            }
            let actual: Value = serde_json::from_str(requests[0].split_once("\r\n\r\n").unwrap().1).unwrap();
            let stamp = actual["Labels"]["io.github.nrubinmosin.luna.receipt"].as_str().unwrap();
            assert_eq!(stamp.len(), 32);
            let expected = json!({"Image":"i","Cmd":["true"],"Labels":{OWNER:"guest","io.github.nrubinmosin.luna.receipt":stamp},
                "HostConfig":{"Privileged":true,"NetworkMode":"guest-net","Mounts":[
                {"Type":"volume","Source":"work","Target":"/mnt","ReadOnly":true,"VolumeOptions":{"NoCopy":true,"Subpath":"x"}},
                {"Type":"volume","Source":"ipc","Target":"/var/run","ReadOnly":true,"VolumeOptions":{"NoCopy":true}}]}});
            let body = serde_json::to_value(parse::<model::Create>(expected.to_string().as_bytes()).unwrap()).unwrap().to_string();
            assert_eq!(
                requests[0],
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
            let risks = c.prepare(&p, &Default::default()).unwrap();
            assert_eq!(!risks.is_empty(), mode == "host");
            let body = serde_json::to_value(c).unwrap();
            assert_eq!(body["HostConfig"]["NetworkMode"], network);
            assert!(body["NetworkingConfig"]["EndpointsConfig"][network].is_object());
        }
    }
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
        "//var/run",
    ] {
        assert!(prepare(&p, json!({"Binds":[format!("{path}:/data:ro")]})).is_err(), "{path}");
    }
    let (_, risks) = prepare(&p, json!({"Binds":["/host_mnt/c/Users/test:/data:ro","/outside:/other"]})).unwrap();
    assert!(risks[0].contains(r"Windows folder C:\Users\test") && risks[0].contains("read-only"));
    let (_, wsl) = prepare(&p, json!({"Binds":["/mnt/host/c/Users/test:/data:ro"]})).unwrap();
    assert_eq!(risks[0], wsl[0]);
    assert!(wsl[0].contains("engine follows symlinks"));
    assert!(risks[1].contains("Docker VM path /outside") && risks[1].contains("read-write"));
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
        json!({"Tmpfs":{"/tmp":"rw"}}),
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
            (409, err.clone()),
            (404, err.clone()),
            (200, json!({"Name":"v","Labels":{"x":"foreign-id"}})),
            (400, err.clone()),
            (500, err.clone()),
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
    assert!(p.event_visible(&event("a")));
    assert!(!p.event_visible(&event("b")));
}

#[test]
fn no_nested_binds_under_writable_roots_or_early_directories() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    std::fs::create_dir(&p.work).unwrap();
    let mut r = super::proxy::Receipts::default();
    let create = |bind: &str| parse::<model::Create>(json!({"Image":"i","HostConfig":{"Binds":[bind]}}).to_string().as_bytes()).unwrap();
    for bind in ["/mnt/host/d/Projects:/a", "/vm/project:/b"] {
        let mut c = create(bind);
        assert!(!c.prepare(&p, &r).unwrap().is_empty());
        c.materialize(&p, &mut r).unwrap();
    }
    for bind in ["/host_mnt/D/projects/sub:/a:ro", "/vm/project/sub:/b"] {
        assert!(create(bind).prepare(&p, &r).is_err());
    }
    assert!(create("/vm/project2/sub:/b").prepare(&p, &r).is_ok());
    assert!(prepare(&p, json!({"Binds":["/vm:/x","/vm/sub:/y"]})).is_err());
    assert!(prepare(&p, json!({"NetworkMode":"unowned","Binds":["/guest/work/x:/mnt"]})).is_err());
    assert!(!p.work.join("x").exists())
}

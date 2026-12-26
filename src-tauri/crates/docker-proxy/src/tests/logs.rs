//! What a new container keeps of its output.
use super::{Error, answering, prepare, proxy, run, without_volumes};
use crate::model;
use serde_json::{Value, json};

fn sent(asked: Value) -> Option<Value> {
    let root = tempfile::tempdir().unwrap();
    match prepare(&proxy(root.path()), asked) {
        Ok((create, risks)) => {
            assert!(risks.is_empty());
            Some(create["HostConfig"]["LogConfig"].clone())
        }
        Err(Error::Refusal(why)) if why.contains("(LogConfig)") => {
            assert!(why.contains("only with the json-file driver and its options max-size (such as 10m) and max-file"), "{why}");
            None
        }
        Err(e) => panic!("{e:?}"),
    }
}
fn json_file(size: &str, files: &str) -> Value {
    json!({"Type":"json-file","Config":{"max-size":size,"max-file":files}})
}

#[test]
fn a_container_with_no_log_settings_gets_the_limit() {
    // As left out, as Compose sends it and as the Docker CLI does.
    for host in [
        json!({}),
        json!({"LogConfig":null}),
        json!({"LogConfig":{}}),
        json!({"LogConfig":{"Type":"","Config":null}}),
        json!({"LogConfig":{"Type":"","Config":{}}}),
        json!({"LogConfig":{"Type":"json-file"}}),
    ] {
        assert_eq!(sent(host.clone()), Some(json_file("10m", "3")), "{host}");
    }
    // The engine's `local` driver would keep 100 MB.
    assert_eq!(sent(json!({"LogConfig":{"Type":"local"}})), Some(json!({"Type":"local","Config":{"max-size":"10m","max-file":"3"}})));
    assert_eq!(sent(json!({"LogConfig":{"Type":"none","Config":{}}})), Some(json!({"Type":"none"})));
}

#[test]
fn a_smaller_log_limit_passes_and_a_larger_one_is_lowered() {
    let root = tempfile::tempdir().unwrap();
    let asked = |size: Option<&str>, files: Option<&str>| {
        let mut config = serde_json::Map::new();
        config.extend(size.map(|size| ("max-size".to_owned(), json!(size))));
        config.extend(files.map(|files| ("max-file".to_owned(), json!(files))));
        json!({"Config":config})
    };
    for (size, files, keeps) in [
        (Some("10m"), Some("3"), json_file("10m", "3")),
        (Some("200k"), Some("10"), json_file("200k", "10")),
        (Some("1.5MB"), Some("2"), json_file("1.5MB", "2")),
        (Some("20 MiB"), Some("1"), json_file("20 MiB", "1")),
        (Some("500"), Some("1"), json_file("500", "1")),
        // The engine keeps one file where only a size is given.
        (Some("30m"), None, json_file("30m", "1")),
        (None, Some("2"), json_file("10m", "2")),
    ] {
        for driver in ["", "json-file"] {
            let mut log = asked(size, files);
            log["Type"] = json!(driver);
            assert_eq!(sent(json!({"LogConfig":log})), Some(keeps.clone()), "{size:?} {files:?}");
        }
        let request = json!({"Image":"i","HostConfig":{"LogConfig":asked(size, files)}});
        assert!(!model::parse::<model::Create>(request.to_string().as_bytes()).unwrap().lowers_logs());
    }
    let engine = answering(root.path(), 3 * 12, without_volumes);
    let p = proxy(root.path());
    for (size, files) in [
        (Some("10m"), Some("4")),
        (Some("50m"), None),
        (Some("10001k"), Some("3")),
        (Some("31m"), Some("1")),
        (Some("1g"), Some("1")),
        (Some("1TiB"), Some("1")),
        (Some("99999999999999999999999999m"), Some("1")),
        (Some("-1"), Some("1")),
        (Some("0"), None),
        (Some("0.5"), None),
        (None, Some("5")),
        (Some("1k"), Some("11")),
    ] {
        let log = asked(size, files);
        assert_eq!(sent(json!({"LogConfig":log})), Some(json_file("10m", "3")), "{log}");
        let reply = run(&p, "POST", "/containers/create", json!({"Image":"i","HostConfig":{"LogConfig":log}}).to_string().as_bytes());
        assert!(reply.starts_with("HTTP/1.1 201 "), "{reply}");
        let reply = serde_json::from_str::<Value>(reply.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(reply["Warnings"], json!([model::LOG_LOWERED]));
    }
    engine.join().unwrap();
}

#[test]
fn a_lowered_log_limit_keeps_the_engines_own_warnings() {
    let root = tempfile::tempdir().unwrap();
    let p = proxy(root.path());
    let engine = answering(root.path(), 6, |req| match without_volumes(req) {
        (201, mut made) => {
            made["Warnings"] = json!(["from the engine"]);
            (201, made)
        }
        answer => answer,
    });
    for (size, warnings) in [("5m", json!(["from the engine"])), ("5g", json!(["from the engine", model::LOG_LOWERED]))] {
        let body = json!({"Image":"i","HostConfig":{"LogConfig":{"Type":"json-file","Config":{"max-size":size}}}});
        let reply = run(&p, "POST", "/containers/create", body.to_string().as_bytes());
        let reply = serde_json::from_str::<Value>(reply.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(reply["Warnings"], warnings);
    }
    let sizes = super::posted(&engine.join().unwrap());
    assert_eq!(sizes.iter().map(|body| &body["HostConfig"]["LogConfig"]["Config"]["max-size"]).collect::<Vec<_>>(), ["5m", "10m"]);
}

#[test]
fn other_log_drivers_and_options_stay_refused() {
    for log in [
        json!({"Type":"syslog"}),
        json!({"Type":"JSON-FILE"}),
        json!({"Type":"fluentd","Config":{"max-size":"1m"}}),
        json!({"Type":"local","Config":{"max-size":"1m"}}),
        json!({"Type":"none","Config":{"max-size":"1m"}}),
        json!({"Config":{"max-size":"1m","labels":"x"}}),
        json!({"Config":{"max-size":"1m","mode":"non-blocking"}}),
        json!({"Config":{"Max-Size":"1m"}}),
        json!({"Config":{"max-size":""}}),
        json!({"Config":{"max-size":"big"}}),
        json!({"Config":{"max-size":"1.m"}}),
        json!({"Config":{"max-size":".5m"}}),
        json!({"Config":{"max-size":"1p"}}),
        json!({"Config":{"max-size":"1.2.3m"}}),
        json!({"Config":{"max-size":"1e3"}}),
        json!({"Config":{"max-size":"inf"}}),
        json!({"Config":{"max-size":"1mm"}}),
        json!({"Config":{"max-size":"--1"}}),
        json!({"Config":{"max-file":"many"}}),
        json!({"Config":{"max-file":"0"}}),
        json!({"Config":{"max-file":"-1"}}),
        json!({"Config":{"max-file":"1.5"}}),
    ] {
        assert_eq!(sent(json!({"LogConfig":log})), None, "{log}");
    }
}

//! Fixed, local observations for the disposable Docker acceptance fixture.
//! No command here is admitted on the host's guest-wire allowlist.

use crate::{endpoint::Stream, environments::guard::Decision, ipc, provider::Provider, pty};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock},
    time::Duration,
};

pub(crate) const REFUSAL: &str = "docker luna-acceptance-unknown; touch ./luna-acceptance-escaped";
pub(crate) const COMPOSE: &str = "docker compose -f acceptance.yml up --no-build --pull never";

#[derive(Default)]
struct Receipt {
    guard: bool,
    compose: Option<Decision>,
    mcp: bool,
    exit: Option<Option<u32>>,
}

static RECEIPTS: OnceLock<Mutex<BTreeMap<String, Receipt>>> = OnceLock::new();

fn receipt(id: &str, record: impl FnOnce(&mut Receipt)) {
    if let Some(receipts) = RECEIPTS.get() {
        if let Some(r) = receipts.lock().unwrap_or_else(|e| e.into_inner()).get_mut(id) {
            record(r);
        }
    }
}

pub(crate) fn guard(id: &str, command: &str, decision: Decision) {
    match (command, decision) {
        (REFUSAL, Decision::NeedsConfirmation(_) | Decision::Unavailable(_)) => receipt(id, |r| r.guard = true),
        (COMPOSE, _) => receipt(id, |r| r.compose = Some(decision)),
        _ => {}
    }
}

pub(crate) fn mcp(id: &str) {
    receipt(id, |r| r.mcp = true);
}

pub(crate) fn exit(id: &str, code: Option<u32>) {
    receipt(id, |r| r.exit = Some(code));
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case", deny_unknown_fields)]
enum Request {
    List,
    EndFakes,
    Arm { id: String },
    Inspect { id: String, marker: String },
    Helper { id: String },
    Size { id: String, rows: u16, cols: u16 },
}

pub(crate) fn observe(args: Value) -> Result<Value, String> {
    let request = serde_json::from_value::<Request>(args).map_err(|e| format!("bad arguments: {e}"))?;
    let root = crate::core_volume::root().ok_or("not a disposable Docker guest")?;
    if !root.join(".luna/acceptance-fixture").is_file() {
        return Err("acceptance observations were not enabled for this guest".into());
    }
    let manager = pty::manager();
    let id = match &request {
        Request::List => {
            let rows = manager
                .activity_probes()
                .into_iter()
                .map(|p| json!({"id":p.id,"provider":p.provider.as_str(),"pid":p.pid,"cwd":p.cwd,"account":p.account_path}))
                .collect::<Vec<_>>();
            return Ok(json!(rows));
        }
        Request::EndFakes => {
            let rows = manager.activity_probes();
            if rows.iter().any(|p| !matches!(crate::fake_cli::prefix(p.provider, &p.account_path), Ok(Some(_)))) {
                return Err("a non-fake session is running; nothing was sent".into());
            }
            for p in rows {
                manager.write(&p.id, b"exit\r")?;
            }
            return Ok(json!(true));
        }
        Request::Arm { id } | Request::Inspect { id, .. } | Request::Helper { id } | Request::Size { id, .. } => id,
    };
    if id.is_empty() || id.len() > 96 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err("invalid fixture chat ID".into());
    }
    let receipts = RECEIPTS.get_or_init(Default::default);
    if matches!(request, Request::Arm { .. }) {
        if !manager.alive(id) {
            return Err("fixture chat is not running".into());
        }
        let mut rows = receipts.lock().unwrap_or_else(|e| e.into_inner());
        if rows.len() >= 8 {
            return Err("too many fixture chats".into());
        }
        rows.entry(id.clone()).or_default();
        return Ok(json!(true));
    }
    let (guard, compose, mcp, exit) = {
        let rows = receipts.lock().unwrap_or_else(|e| e.into_inner());
        let r = rows.get(id).ok_or("fixture chat is not armed")?;
        (r.guard, r.compose, r.mcp, r.exit)
    };
    match request {
        Request::Inspect { id, marker } => {
            if marker.len() > 96 || !marker.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'-' | b'_')) {
                return Err("invalid fixture screen marker".into());
            }
            let props = crate::agents::session_properties(id.clone())?;
            let compose_error = match compose {
                Some(Decision::NeedsConfirmation(why) | Decision::Unavailable(why)) => Some(why),
                _ => None,
            };
            Ok(json!({"alive":manager.alive(&id),"prompt":manager.composer(&id).is_some(),
                "screen":!marker.is_empty() && manager.screen(&id).is_some_and(|s| s.contains(&marker)),
                "conversation":props.as_ref().and_then(|p| p.conversation.as_deref()),
                "cliVersion":crate::cli::session_version(&id),"guard":guard,"compose":compose == Some(Decision::Pass),
                "composeError":compose_error,"mcp":mcp,
                "exited":exit.is_some(),"exitCode":exit.flatten()}))
        }
        Request::Helper { id } => {
            let p = manager.probe(&id).ok_or("fixture parent is not running")?;
            if !matches!(crate::fake_cli::prefix(p.provider, &p.account_path), Ok(Some(_))) {
                return Err("fixture helper requires a fake account".into());
            }
            run_helper(&id, p.provider)?;
            Ok(json!(true))
        }
        Request::Size { id, rows, cols } if (20..=60).contains(&rows) && (60..=120).contains(&cols) => {
            pty::resize_session(id, cols, rows, None, None, None)?;
            Ok(json!(true))
        }
        _ => Err("invalid fixture action".into()),
    }
}

fn run_helper(id: &str, provider: Provider) -> Result<(), String> {
    crate::fake_cli::verify::helper_turn_finishes_once(id, provider).map_err(|e| e.to_string())
}

pub(super) fn request((mut stream, welcome): (Stream, ipc::Welcome), args: &str) -> Result<Value, String> {
    if !welcome.guest.as_ref().is_some_and(|id| id.accepts(&welcome)) || args.len() > 1024 {
        return Err("incorrect guest core or fixture request".into());
    }
    let request = ipc::Req { id: 2, cmd: "environment_acceptance".into(), args: serde_json::from_str(args).map_err(|e| e.to_string())? };
    stream.set_read_timeout(Some(Duration::from_secs(32))).map_err(|e| e.to_string())?;
    ipc::send(&mut stream, ipc::REQ, &request).map_err(|e| e.to_string())?;
    let answer: ipc::Res = ipc::recv(&mut stream, ipc::RES).map_err(|e| e.to_string())?;
    if answer.id != request.id {
        return Err("unexpected fixture response".into());
    }
    answer.ok.ok_or_else(|| answer.err.unwrap_or_else(|| "missing fixture response".into()))
}

//! Small, deterministic subsets of the providers' recorded stdio protocols.

use super::*;
use serde_json::{json, Value};
use std::io::BufRead;

pub(super) fn claude(account: &Path, cwd: &Path, args: &[String]) -> Result<()> {
    claude_stream(account, cwd, args, io::stdin().lock(), &mut io::stdout().lock())
}

pub(super) fn claude_stream(account: &Path, cwd: &Path, args: &[String], input: impl BufRead, out: &mut impl Write) -> Result<()> {
    let id = flag(args, "--resume").map(thread_id).transpose()?.map_or_else(uuid, str::to_owned);
    let mut holding = false;
    for line in input.lines() {
        let frame: Value = serde_json::from_str(&line?)?;
        match frame["type"].as_str() {
            Some("control_request") => {
                let request = &frame["request"];
                let response = match request["subtype"].as_str() {
                    Some("initialize") => json!({
                        "models":[{"value":MODEL,"displayName":"Luna fake","supportsEffort":false}],
                        "account":{"subscriptionType":"fake"}
                    }),
                    Some("interrupt") => json!({}),
                    _ => return Err("unsupported Claude fake control request".into()),
                };
                json_line(
                    out,
                    &json!({
                        "type":"control_response","response":{"request_id":frame["request_id"],"subtype":"success","response":response}
                    }),
                )?;
                if request["subtype"] == "interrupt" {
                    return Ok(());
                }
            }
            Some("user") if !holding => {
                let content = crate::claude::session::content_text(&frame["message"]["content"]).ok_or("Claude fake prompt needs text")?;
                json_line(out, &json!({"type":"system","subtype":"init","session_id":id,"cwd":cwd,"model":MODEL}))?;
                let mut replay = frame.clone();
                replay["session_id"] = json!(id);
                replay["isReplay"] = json!(true);
                json_line(out, &replay)?;
                if content == "wait-for-interrupt" {
                    holding = true;
                    continue;
                }
                let answer = fixture_reply(Provider::Claude, args, cwd, &content)?;
                let mut transcript = transcript::Transcript::open(Provider::Claude, account, cwd, &id, false)?;
                transcript.turn(&content, &answer, frame["uuid"].as_str())?;
                json_line(
                    out,
                    &json!({
                        "type":"assistant","session_id":id,"message":{"role":"assistant","model":MODEL,"content":[{"type":"text","text":answer}]}
                    }),
                )?;
                json_line(out, &json!({"type":"result","subtype":"success","session_id":id,"is_error":false,"result":answer}))?;
                return Ok(());
            }
            _ => return Err("unsupported Claude fake stream record".into()),
        }
    }
    Ok(())
}

fn reply(out: &mut impl Write, id: &Value, result: Value) -> Result<()> {
    json_line(out, &json!({"jsonrpc":"2.0","id":id,"result":result}))
}

fn notify(out: &mut impl Write, method: &str, params: Value) -> Result<()> {
    json_line(out, &json!({"jsonrpc":"2.0","method":method,"params":params}))
}

fn complete(out: &mut impl Write, thread: &str, turn: &str, status: &str) -> Result<()> {
    notify(out, "turn/completed", json!({"threadId":thread,"turn":{"id":turn,"status":status,"error":null}}))
}

pub(super) fn codex(account: &Path, cwd: &Path, args: &[String]) -> Result<()> {
    codex_stream_with_args(account, cwd, args, io::stdin().lock(), &mut io::stdout().lock())
}

#[cfg(test)]
pub(super) fn codex_stream(account: &Path, cwd: &Path, input: impl BufRead, out: &mut impl Write) -> Result<()> {
    codex_stream_with_args(account, cwd, &[], input, out)
}

fn codex_stream_with_args(account: &Path, cwd: &Path, args: &[String], input: impl BufRead, out: &mut impl Write) -> Result<()> {
    let mut opened: Option<transcript::Transcript> = None;
    let mut pending = None;
    for line in input.lines() {
        let frame: Value = serde_json::from_str(&line?)?;
        let id = &frame["id"];
        let p = &frame["params"];
        match frame["method"].as_str() {
            Some("initialize") => reply(out, id, json!({"userAgent":"luna-fake","codexHome":account}))?,
            Some("initialized") => {}
            Some("config/read") => reply(
                out,
                id,
                json!({
                    "config":{},"layers":[{"name":{"type":"user","file":account.join("config.toml")},"version":"fake","config":{}}]
                }),
            )?,
            Some(method @ ("thread/start" | "thread/resume")) => {
                let thread = if method == "thread/resume" {
                    thread_id(p["threadId"].as_str().ok_or("missing fake Codex resume ID")?)?.to_owned()
                } else {
                    uuid()
                };
                let cwd = p["cwd"].as_str().map(Path::new).unwrap_or(cwd);
                let model = p["model"].as_str().unwrap_or(MODEL);
                let sandbox = match p["sandbox"].as_str() {
                    Some("read-only") => "readOnly",
                    Some("workspace-write") => "workspaceWrite",
                    _ => "dangerFullAccess",
                };
                let approval = p["approvalPolicy"].as_str().unwrap_or("never");
                opened = Some(transcript::Transcript::open(Provider::Codex, account, cwd, &thread, false)?);
                reply(
                    out,
                    id,
                    json!({
                        "thread":{"id":thread,"cwd":cwd,"model":model},"cwd":cwd,"model":model,
                    "approvalPolicy":approval,"approvalsReviewer":p["approvalsReviewer"],"sandbox":{"type":sandbox},
                    "activePermissionProfile":p["permissions"].as_str().map(|id| json!({"id":id}))
                    }),
                )?;
            }
            Some("turn/start") if pending.is_none() => {
                let t = opened.as_mut().ok_or("no fake Codex thread opened")?;
                if p["threadId"] != t.id {
                    return Err("turn/start named the wrong fake Codex thread".into());
                }
                let turn = uuid();
                let prompt = p["input"][0]["text"].as_str().ok_or("Codex fake prompt needs text")?;
                t.codex_start(&turn, prompt)?;
                reply(out, id, json!({"turn":{"id":turn,"status":"inProgress"}}))?;
                notify(out, "turn/started", json!({"threadId":t.id,"turn":{"id":turn,"status":"inProgress"}}))?;
                if prompt.lines().any(|line| line.trim() == "wait-for-interrupt") {
                    pending = Some(turn);
                    continue;
                }
                let answer = fixture_reply(Provider::Codex, args, cwd, prompt)?;
                t.codex_complete(&turn, &answer)?;
                notify(
                    out,
                    "item/completed",
                    json!({
                        "threadId":t.id,"turnId":turn,"item":{"id":uuid(),"type":"agentMessage","text":answer,"phase":"final_answer"}
                    }),
                )?;
                complete(out, &t.id, &turn, "completed")?;
            }
            Some("turn/interrupt") if pending.is_some() => {
                let t = opened.as_mut().ok_or("no fake Codex thread opened")?;
                let turn = pending.take().unwrap();
                if p["threadId"] != t.id || p["turnId"] != turn {
                    return Err("turn/interrupt named the wrong fake Codex turn".into());
                }
                t.codex_abort(&turn, "interrupted")?;
                reply(out, id, json!({}))?;
                complete(out, &t.id, &turn, "interrupted")?;
            }
            _ => {
                json_line(
                    out,
                    &json!({
                        "jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"unsupported Codex fake request"}
                    }),
                )?;
                return Err("unsupported Codex fake request".into());
            }
        }
    }
    if let Some((turn, thread)) = pending.zip(opened.as_mut()) {
        thread.codex_abort(&turn, "eof")?;
        complete(out, &thread.id, &turn, "interrupted")?;
    }
    Ok(())
}

fn fixture_reply(provider: Provider, args: &[String], cwd: &Path, prompt: &str) -> Result<String> {
    #[cfg(target_os = "linux")]
    if prompt.lines().any(|line| line.trim() == "acceptance-tools-path") {
        interactive::environment_tools(cwd)?;
    }
    #[cfg(target_os = "linux")]
    if let Some(fixture) = prompt.lines().map(str::trim).find(|line| matches!(*line, "guard-fixture" | "guard-retry" | "guard-replay")) {
        if std::env::var_os("LUNA_MCP_TOKEN").is_some() {
            return Err("the fake guard helper must not have a Luna MCP token".into());
        }
        return interactive::Config::load(provider, args)?.guard_fixture(provider, true, cwd, fixture);
    }
    #[cfg(target_os = "linux")]
    if prompt.lines().any(|line| line.trim() == "acceptance-library-edit") {
        use std::io::Write as _;
        if !cwd.ends_with("library/skills/acceptance-review") {
            return Err("unexpected fake fixture directory".into());
        }
        let dir = crate::held::Dir::open_itself(cwd)?;
        let mut file = dir.create_new("edited.txt", true)?;
        file.write_all(b"guest helper edit")?;
    }
    let _ = (provider, args, cwd, prompt);
    Ok(ANSWER.into())
}

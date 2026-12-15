use super::{consent, launch, startup, Decision, EnvironmentPolicy};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

static POLICY: OnceLock<Option<EnvironmentPolicy>> = OnceLock::new();
static STATE: OnceLock<Mutex<State>> = OnceLock::new();

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone)]
struct Session {
    token: String,
    generation: String,
    mode: launch::Mode,
}

#[derive(Default)]
struct State {
    launches: HashMap<String, Session>,
    consent: consent::Pending,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    FailedStart,
    Exited,
    Completed,
}

const MAX_LAUNCHES: usize = 512;

impl State {
    fn register(&mut self, id: &str, session: Session) -> Result<(), String> {
        if !self.launches.contains_key(id) && self.launches.len() >= MAX_LAUNCHES {
            return Err("too many Docker guard launches".into());
        }
        let generation = session.generation.clone();
        let mode = session.mode;
        if let Some(old) = self.launches.insert(id.into(), session) {
            self.consent.end(id, &old.generation, old.mode, End::Exited);
        }
        self.consent.start(id, &generation, mode);
        Ok(())
    }

    fn retire(&mut self, id: &str, generation: &str, end: End) {
        if self.launches.get(id).is_some_and(|s| s.generation == generation) {
            let session = self.launches.remove(id).expect("checked while locked");
            self.consent.end(id, generation, session.mode, end);
        }
    }

    fn approve_retry(&mut self, now: Instant, key: &consent::CommandKey, decision: Decision) -> bool {
        !matches!(decision, Decision::Unavailable(_)) && self.consent.take(now, key)
    }
}

pub(crate) fn configure() -> Result<(), &'static str> {
    // All chat, helper and login paths require a policy before adding
    // either provider's guard hook. Layout 2 has one enforcement point.
    if std::env::var(crate::environments::PROXY_MARKER).as_deref() == Ok("2")
        && crate::core_volume::root().is_some()
        && std::env::var_os(crate::environments::GUEST_ENV).is_some()
    {
        return Ok(());
    }
    let policy = startup::configured()?;
    let _ = POLICY.set(policy);
    Ok(())
}

#[cfg(all(luna_test, target_os = "linux"))]
pub(crate) fn configure_fake_volume(stage: &Path) -> Result<Option<std::path::PathBuf>, &'static str> {
    use crate::environments::{GUEST_VOLUME, SUFFIX};
    let Some(raw) = std::env::var_os(GUEST_VOLUME) else {
        return startup::read(None).map(|_| None);
    };
    // The smoke uses the same ID and workspace parser, on a private
    // substitute for the engine volume. It never uses the host's volume
    // directories or Docker socket.
    let volume = stage.join(format!("fixture{SUFFIX}/_data"));
    if raw != volume.as_os_str() {
        return Err("guard smoke needs its staged fixture volume");
    }
    let policy = startup::read(Some(&volume))?.ok_or("guard smoke needs a provisioned ID")?;
    let work = policy.work.clone();
    POLICY.set(Some(policy)).map_err(|_| "Docker guard is already configured")?;
    Ok(Some(work))
}

#[cfg(all(luna_test, target_os = "linux"))]
pub(crate) fn provision_bind_check(image: &str) -> Result<Value, String> {
    crate::environments::ImageDescriptor::local_test_image(image)?;
    configure()?;
    let policy = POLICY.get().and_then(Option::as_ref).ok_or("not a provisioned Docker environment")?;
    let bind = |source| {
        let command = format!(
            "docker create --label {}={} --pull=never --mount type=bind,source={source},target=/fixture {image}",
            super::OWNER_LABEL,
            policy.id
        );
        inspect(
            policy,
            &super::ShellAction { command: &command, cwd: &policy.work, shell: super::shell::Dialect::Bash, plain: true, profiles: "" },
        )
    };
    // Only the guard's read-only policy runs, never either example command.
    let own = bind("./");
    let outside = bind("/etc");
    if own != Decision::Pass || outside != super::BIND {
        return Err(format!("unexpected provisioned bind decisions: own work {own:?}, outside {outside:?}"));
    }
    Ok(json!({"environment": policy.id, "work": policy.work, "ownWork": "pass", "outside": "ask"}))
}

pub(crate) struct Launch {
    pub command: String,
    pub url: String,
    id: String,
    generation: String,
}

impl Launch {
    pub(crate) fn for_session(id: &str, mode: launch::Mode) -> Result<Option<Self>, String> {
        let Some(Some(_)) = POLICY.get() else { return Ok(None) };
        let command = launch::command(&std::env::current_exe().map_err(|_| "cannot find the Docker guard executable")?, mode)?;
        let token = crate::secret::random_hex(16);
        let url = crate::hub::guard_url(id, &token).ok_or("Docker guard listener is unavailable")?;
        let generation = crate::secret::random_hex(16);
        state().register(id, Session { token, generation: generation.clone(), mode })?;
        Ok(Some(Self { command, url, id: id.into(), generation }))
    }

    pub(crate) fn finished(self, completed: bool) {
        state().retire(&self.id, &self.generation, if completed { End::Completed } else { End::Exited });
    }
}

impl Drop for Launch {
    fn drop(&mut self) {
        state().retire(&self.id, &self.generation, End::FailedStart);
    }
}

pub(crate) fn admit(id: &str, token: &str) -> bool {
    state().launches.get(id).is_some_and(|session| crate::secret::same(token, &session.token))
}

pub(crate) fn hook(id: &str, token: &str, body: &str) -> Option<String> {
    let policy = POLICY.get()?.as_ref()?;
    let session = state().launches.get(id).filter(|s| crate::secret::same(token, &s.token))?.clone();
    let payload: Value = serde_json::from_str(body).ok()?;
    let event = &payload["hook"];
    let name = event["tool_name"].as_str()?;
    if event["hook_event_name"] != "PreToolUse" || !session.mode.matcher().split('|').any(|allowed| allowed == name) {
        return None;
    }
    let command = event["tool_input"]["command"].as_str()?;
    let cwd = event["tool_input"]["workdir"]
        .as_str()
        .or_else(|| event["tool_input"]["cwd"].as_str())
        .or_else(|| event["cwd"].as_str())
        .or_else(|| payload["cwd"].as_str())?;
    let cwd = Path::new(cwd);
    let action = super::ShellAction {
        command,
        cwd,
        shell: if name == "PowerShell" { super::shell::Dialect::PowerShell } else { super::shell::Dialect::Bash },
        plain: payload["plain"].as_bool()?,
        profiles: payload["profiles"].as_str()?,
    };
    let decision = inspect(policy, &action);
    let key = consent::CommandKey::new(&policy.id, id, &session.generation, cwd, command).map(|key| key.with_execution(&action));
    let mut state = state();
    if !state.launches.get(id).is_some_and(|s| s.generation == session.generation) {
        return None;
    }
    #[cfg(all(luna_test, target_os = "linux"))]
    crate::environments::acceptance_test::guard(id, command, decision);
    let now = Instant::now();
    if key.as_ref().is_some_and(|key| state.approve_retry(now, key, decision)) {
        return Some(session.mode.reply(Decision::Pass).to_string());
    }
    if let Decision::NeedsConfirmation(reason) = decision {
        if session.mode != launch::Mode::ClaudeChat {
            let Some(key) = key.filter(consent::CommandKey::fits_ask) else {
                return Some(
                    session
                        .mode
                        .reply(Decision::Unavailable("This command cannot be recorded for an exact retry. Shorten it and try again."))
                        .to_string(),
                );
            };
            if let Some(ask) = state.consent.offer(now, crate::secret::random_hex(16), key) {
                let key = ask.command;
                let data = json!({
                    "nonce": ask.nonce, "environment": key.environment, "session": key.session, "launch": key.launch,
                    "cwd": key.cwd, "command": key.command, "reason": reason,
                });
                drop(state);
                crate::emit::to_ui("docker-guard://ask", data);
            }
        }
    }
    Some(session.mode.reply(decision).to_string())
}

fn inspect(policy: &EnvironmentPolicy, action: &super::ShellAction<'_>) -> Decision {
    #[cfg(target_os = "linux")]
    {
        let inspect = super::engine::Engine::new(policy, Duration::from_secs(3));
        super::evaluate(action, policy, &inspect)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (policy, action);
        Decision::Unavailable("The Docker check is only available in a Linux guest.")
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WindowAnswer {
    nonce: String,
    environment: String,
    session: String,
    launch: String,
    cwd: String,
    command: String,
    allow: bool,
}

pub(crate) fn answer(answer: WindowAnswer) -> Result<(), String> {
    answer_in(&mut state(), Instant::now(), answer)
}

fn answer_in(state: &mut State, now: Instant, answer: WindowAnswer) -> Result<(), String> {
    let valid_launch = state.launches.get(&answer.session).is_some_and(|s| s.generation == answer.launch);
    let key = consent::CommandKey::new(&answer.environment, &answer.session, &answer.launch, Path::new(&answer.cwd), &answer.command);
    if key.is_some_and(|key| state.consent.answer(now, &answer.nonce, &key, answer.allow, valid_launch)) {
        return Ok(());
    }
    Err("This Docker approval is no longer pending for that exact command.".into())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn native_launch_has_no_docker_guard() {
        assert!(Launch::for_session("native", launch::Mode::ClaudeChat).unwrap().is_none());
        assert!(Launch::for_session("native", launch::Mode::ClaudeHelper).unwrap().is_none());
        assert!(Launch::for_session("native", launch::Mode::Codex).unwrap().is_none());
    }

    #[test]
    fn a_window_answer_cannot_create_an_ask_or_approve_an_old_launch() {
        let ask = |session: &str, launch: &str, command: &str| WindowAnswer {
            nonce: "pending-ask".into(),
            environment: "environment".into(),
            session: session.into(),
            launch: launch.into(),
            cwd: "/work".into(),
            command: command.into(),
            allow: true,
        };
        let now = Instant::now();
        let mut state = State::default();
        state.launches.insert("chat".into(), Session { token: "token".into(), generation: "current".into(), mode: launch::Mode::Codex });
        assert!(answer_in(&mut state, now, ask("chat", "current", "docker stop id")).is_err());
        let exact = consent::CommandKey::new("environment", "chat", "current", Path::new("/work"), "docker stop id").unwrap();
        state.consent.offer(now, "pending-ask".into(), exact.clone()).unwrap();
        assert!(answer_in(&mut state, now, ask("different", "current", "docker stop id")).is_err());
        assert!(answer_in(&mut state, now, ask("chat", "previous", "docker stop id")).is_err());
        assert!(answer_in(&mut state, now, ask("chat", "current", "docker stop another")).is_err());
        assert!(answer_in(&mut state, now, ask("chat", "current", "docker stop id")).is_ok());
        assert!(state.consent.take(now, &exact));
        assert!(answer_in(&mut state, now, ask("chat", "current", "docker stop id")).is_err());
    }

    #[test]
    fn failed_launch_releases_capacity_without_revoking_a_newer_generation() {
        let session = |g: &str| Session { token: "secret".into(), generation: g.into(), mode: launch::Mode::Codex };
        let mut state = State::default();
        for id in 0..MAX_LAUNCHES {
            state.register(&id.to_string(), session("attempt")).unwrap();
        }
        assert!(state.register("extra", session("attempt")).is_err());
        state.retire("0", "older", End::FailedStart);
        assert!(state.register("extra", session("attempt")).is_err());
        state.retire("0", "attempt", End::FailedStart);
        state.register("extra", session("attempt")).unwrap();
        state.register("extra", session("replacement")).unwrap();
        state.retire("extra", "attempt", End::FailedStart);
        assert_eq!(state.launches["extra"].generation, "replacement");
    }

    #[test]
    fn returning_a_launch_error_drops_its_registration() {
        let id = "unstarted-guard-test";
        let generation = "attempt";
        let fail = || -> Result<(), &'static str> {
            state().register(id, Session { token: "secret".into(), generation: generation.into(), mode: launch::Mode::Codex }).unwrap();
            let _reservation = Launch { id: id.into(), generation: generation.into(), command: String::new(), url: String::new() };
            assert!(admit(id, "secret"));
            Err("launch failed")
        };
        assert!(fail().is_err());
        assert!(!admit(id, "secret"));
    }

    #[test]
    fn first_proceeding_retry_consumes_a_grant_even_if_now_safe() {
        let now = Instant::now();
        let mut state = State::default();
        let key = consent::CommandKey::new("env", "chat", "launch", Path::new("/work"), "docker stop id").unwrap();
        state.consent.offer(now, "nonce".into(), key.clone()).unwrap();
        assert!(state.consent.answer(now, "nonce", &key, true, true));
        assert!(!state.approve_retry(now, &key, super::super::INSPECT));
        assert!(state.approve_retry(now, &key, Decision::Pass));
        assert!(!state.approve_retry(now, &key, super::super::FOREIGN));
    }
}

pub(crate) fn from_args() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new("docker-guard")) {
        return false;
    }
    if let Some(answer) = request() {
        println!("{answer}");
    } else {
        // The fixed launcher prints a provider-specific denial.
        std::process::exit(1);
    }
    true
}

fn request() -> Option<Value> {
    let mut input = Vec::new();
    std::io::stdin().lock().take(48 * 1024 + 1).read_to_end(&mut input).ok()?;
    if input.len() > 48 * 1024 {
        return None;
    }
    let payload = json!({
        "hook": serde_json::from_slice::<Value>(&input).ok()?,
        "cwd": std::env::current_dir().ok()?,
        "plain": plain_environment(),
        // A non-UTF-8 profile list cannot be modeled by the renderer.
        "profiles": std::env::var("COMPOSE_PROFILES").unwrap_or_else(|e| match e {
            std::env::VarError::NotPresent => String::new(),
            std::env::VarError::NotUnicode(_) => "\u{fffd}".into(),
        }),
    });
    let url = std::env::var(launch::URL_ENV).ok()?;
    let (port, rest) = url.strip_prefix("http://127.0.0.1:")?.split_once("/docker-guard/")?;
    if rest.len() > 512 || !rest.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./:".contains(&b)) {
        return None;
    }
    let stream =
        TcpStream::connect_timeout(&SocketAddrV4::new(Ipv4Addr::LOCALHOST, port.parse().ok()?).into(), Duration::from_secs(1)).ok()?;
    let body = payload.to_string();
    let mut write = crate::admit::Deadline::new(&stream, Duration::from_secs(1));
    write!(write, "POST /docker-guard/{rest} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n{body}", body.len()).ok()?;
    let mut reader = BufReader::new(crate::admit::Deadline::new(&stream, Duration::from_secs(5)).take(4096));
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    if line != "HTTP/1.1 200 OK\r\n" {
        return None;
    }
    loop {
        line.clear();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if line == "\r\n" {
            break;
        }
    }
    // Close our write half so the hub does not wait to drain a client that
    // has already finished sending the only request.
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let mut response = Vec::new();
    reader.read_to_end(&mut response).ok()?;
    let decoded: Value = serde_json::from_slice(&response).ok()?;
    decoded.is_object().then_some(decoded)
}

fn plain_environment() -> bool {
    for (name, value) in std::env::vars_os() {
        if !value.is_empty()
            && name != "COMPOSE_PROFILES"
            && (name.to_string_lossy().starts_with("DOCKER_") || name.to_string_lossy().starts_with("COMPOSE_"))
        {
            return false;
        }
    }
    let Some(home) = std::env::var_os("HOME") else { return false };
    let docker = Path::new(&home).join(".docker");
    ["config.json", "cli-plugins/docker-compose"]
        .iter()
        .all(|file| matches!(docker.join(file).symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound))
}

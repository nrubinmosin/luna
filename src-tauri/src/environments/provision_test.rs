use std::path::PathBuf;

#[cfg(target_os = "linux")]
pub(crate) use super::acceptance_test::observe;

#[cfg(windows)]
pub(crate) fn creation_fixture(port: u16, version: u32) -> Result<super::ImageDescriptor, String> {
    use std::io::Read;
    let root = crate::paths::data_dir();
    let staging = crate::held::Dir::open_itself(&root.join("environment-test")).map_err(|e| e.to_string())?;
    let read = |name| -> Result<Vec<u8>, String> {
        let file = staging.open_file(name).map_err(|e| e.to_string())?.ok_or("missing signed image fixture")?;
        let mut bytes = vec![];
        file.take(4097).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.len() > 4096 {
            return Err("signed image fixture exceeds its limit".into());
        }
        Ok(bytes)
    };
    let key = String::from_utf8(read("image-fixture-key.txt")?).map_err(|e| e.to_string())?;
    super::image::fixture(&root, &read("image-fixture.json")?, key.trim(), version, port)
}

#[cfg(any(windows, target_os = "linux"))]
fn ctl() -> Result<Option<(crate::endpoint::Stream, crate::ipc::Welcome)>, String> {
    fixture_connection("ctl")
}

#[cfg(any(windows, target_os = "linux"))]
fn fixture_connection(role: &str) -> Result<Option<(crate::endpoint::Stream, crate::ipc::Welcome)>, String> {
    use std::io::Read;
    let bytes = match std::fs::File::open(crate::ipc::discovery_file()) {
        Ok(file) => {
            let mut bytes = vec![];
            file.take(8193).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            bytes
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let Some(crate::ipc::Found::Current(found)) = crate::ipc::Found::parse(&bytes) else {
        return Err("unrecognized fixture core discovery".into());
    };
    crate::corelink::hello(&found, role).map(Some).map_err(|e| e.to_string())
}

pub(crate) fn from_args() -> bool {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some("--environment-provision-test") {
        return false;
    }
    let Some(report) = args.next().map(PathBuf::from) else { std::process::exit(2) };
    let (result, code) = match run(args.collect()) {
        Ok(value) => (value, 0),
        Err(error) => (serde_json::json!({ "error": error }), 1),
    };
    if std::fs::write(report, result.to_string()).is_err() {
        std::process::exit(2);
    }
    std::process::exit(code);
}

#[cfg(windows)]
fn run(args: Vec<String>) -> Result<serde_json::Value, String> {
    use super::{
        artifact,
        driver::{Driver, State},
        EnvironmentId, EnvironmentName, ImageDescriptor,
    };
    match args.as_slice() {
        [op, seconds, mode, rest @ ..] if op == "fixture-process" => fixture_process(mode, seconds, rest),
        [op] if op == "stop-native-idle" => stop_native_idle(),
        [op, max] if op == "seed-settings" && matches!(max.as_str(), "7" | "9") => {
            crate::paths::set_data_dir(crate::paths::exe_dir().ok_or("missing fixture data directory")?);
            crate::settings::update(|s| {
                s.max_helpers = if max == "7" { 7 } else { 9 };
                s.settings_parents.claude = Some("template".into());
                s.settings_parents.codex = Some("template".into());
                s.settings_sync_on_start = false;
                s.library.skills.insert("acceptance-review".into(), vec!["all".into()]);
            })?;
            Ok(serde_json::json!({"saved":true}))
        }
        [op, id] if matches!(op.as_str(), "SettingsDelivery" | "WindDown") => {
            use crate::ipc;
            crate::paths::set_data_dir(crate::paths::exe_dir().ok_or("missing fixture data directory")?);
            let id = EnvironmentId::try_from(id.clone())?;
            let (mut stream, welcome) = fixture_connection("ui")?.ok_or("missing native fixture core")?;
            if welcome.guest.is_some() || welcome.fingerprint != env!("LUNA_CORE_FP") {
                return Err("wrong native fixture core".into());
            }
            let args = serde_json::json!({"op":op,"id":id});
            ipc::send(&mut stream, ipc::REQ, &ipc::Req { id: 2, cmd: super::coordinator::COMMAND.into(), args })
                .map_err(|e| e.to_string())?;
            let until = std::time::Instant::now() + std::time::Duration::from_secs(18);
            let reply = loop {
                let left = until.saturating_duration_since(std::time::Instant::now());
                if left.is_zero() {
                    return Err("fixture reply timed out".into());
                }
                stream.set_read_timeout(Some(left)).map_err(|e| e.to_string())?;
                let (kind, body) = ipc::read_frame(&mut stream).map_err(|e| e.to_string())?;
                if kind == ipc::EVENT {
                    continue;
                }
                if kind != ipc::RES {
                    return Err("wrong fixture response".into());
                }
                let reply: ipc::Res = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
                if reply.id == 2 {
                    break reply;
                }
            };
            if let Some(why) = reply.err {
                return Err(why);
            }
            Ok(serde_json::json!({"result":reply.ok}))
        }
        [op, id] if op == "stop-idle" => {
            Driver::new()?.test_stop_idle(&EnvironmentId::try_from(id.clone())?)?;
            Ok(serde_json::json!({"stopped": true}))
        }
        [op, id] if op == "refresh-signed" => {
            let record = Driver::new()?.test_refresh(&EnvironmentId::try_from(id.clone())?)?;
            serde_json::to_value(record).map_err(|e| e.to_string())
        }
        [op, digest, version] if op == "signed-update-fixture" => {
            let version = super::image_claims::parse_tag(version)?;
            if !super::digest(digest) {
                return Err("invalid signed fixture digest".into());
            }
            let (envelope, key) = super::image::fixture_signature(&serde_json::json!({
                "schema": 1, "purpose": "environment-image", "version": version,
                "repository": super::REPOSITORY, "platform": super::PLATFORM, "digest": digest,
                "min_luna": "0.1.0", "signed_at": 1, "installer_contract": 1
            }));
            let envelope: serde_json::Value = serde_json::from_slice(&envelope).map_err(|e| e.to_string())?;
            Ok(serde_json::json!({ "envelope": envelope, "key": key }))
        }
        [op, name, source @ ..] if op == "create-signed" => {
            let image = match source {
                [version, port] => creation_fixture(
                    port.parse().map_err(|_| "invalid loopback registry port")?,
                    version.parse().map_err(|_| "invalid fixture version")?,
                )?,
                [offered] if offered == "offered" => {
                    if std::env::var_os("LUNA_TEST_UPDATE_REGISTRY").is_none() {
                        return Err("missing signed test update registry".into());
                    }
                    super::image::update_offer()?
                }
                _ => return Err("expected create-signed <name> <version> <port> or create-signed <name> offered".into()),
            };
            let core = artifact::linux_core(env!("CARGO_PKG_VERSION"), artifact::TARGET)?;
            let record = Driver::new()?.create(EnvironmentName::try_from(name.clone())?, &image, &core, None)?;
            serde_json::to_value(record).map_err(|e| e.to_string())
        }
        [op, name, image] if op == "create" => {
            let d = Driver::new()?;
            let image = ImageDescriptor::local_test_image(image)?;
            let core = artifact::linux_core(env!("CARGO_PKG_VERSION"), artifact::TARGET)?;
            let record = d.create(EnvironmentName::try_from(name.clone())?, &image, &core, None)?;
            let found = d.list()?.into_iter().filter(|e| e.name == record.name).collect::<Vec<_>>();
            if found.as_slice() != std::slice::from_ref(&record) {
                return Err("the registry did not keep one matching Docker environment".into());
            }
            serde_json::to_value(record).map_err(|e| e.to_string())
        }
        [op, id] if matches!(op.as_str(), "status" | "start") => {
            let d = Driver::new()?;
            let id = EnvironmentId::try_from(id.clone())?;
            if op == "start" {
                d.start_fixture(&id)?;
            }
            let inspection = d.inspect(&id)?;
            if inspection.state != State::Running {
                return Err("the test environment is not running".into());
            }
            let welcome = d.test_welcome(&id)?;
            artifact::check_guest(&welcome)?;
            Ok(serde_json::json!({ "record": inspection.record, "welcome": welcome }))
        }
        _ => Err("expected create <name> <image ID>, status <id>, or start <id>".into()),
    }
}

#[cfg(windows)]
fn stop_native_idle() -> Result<serde_json::Value, String> {
    use crate::ipc;
    use std::time::{Duration, Instant};

    crate::paths::set_data_dir(crate::paths::exe_dir().ok_or("native fixture executable has no directory")?);
    let Some((mut stream, welcome)) = ctl()? else { return Ok(serde_json::json!({"stopped": true})) };
    if welcome.guest.is_some() || welcome.fingerprint != env!("LUNA_CORE_FP") || welcome.sessions != 0 {
        return Err(format!("cannot prove fixture core {} is idle and of this build", welcome.pid));
    }
    let describe = |e: std::io::Error| format!("fixture core {}: {e}", welcome.pid);
    stream.set_read_timeout(Some(Duration::from_secs(8))).map_err(describe)?;
    stream.set_write_timeout(Some(Duration::from_secs(8))).map_err(describe)?;
    ipc::send(&mut stream, ipc::REQ, &ipc::Req { id: 2, cmd: "fixture_idle_shutdown".into(), args: serde_json::Value::Null })
        .map_err(describe)?;
    let reply: ipc::Res = ipc::recv(&mut stream, ipc::RES).map_err(describe)?;
    if reply.id != 2 || reply.err.is_some() || reply.ok.is_none() {
        return Err(format!("fixture core {} refused the idle stop: {}", welcome.pid, reply.err.as_deref().unwrap_or("unverified reply")));
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    while crate::procs::alive(welcome.pid) {
        if Instant::now() >= deadline {
            return Err(format!("fixture core {} did not exit after idle admission", welcome.pid));
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Ok(serde_json::json!({"stopped": true}))
}

#[cfg(windows)]
fn fixture_process(mode: &str, seconds: &str, args: &[String]) -> Result<serde_json::Value, String> {
    use super::process::{capture, Docker, Input};
    use std::{process::Command, time::Duration};
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let stage = exe.parent().ok_or("no provisioning fixture directory")?;
    // A cold image build is mostly downloads, and a driver call may create an
    // environment on a loaded PC: these two may take longer.
    let build = mode == "docker" && args.starts_with(&["buildx".into(), "build".into()]);
    let limit = match mode {
        _ if build => 1200,
        "driver" => 600,
        _ => 360,
    };
    let timeout = seconds.parse::<u64>().ok().filter(|n| (1..=limit).contains(n)).ok_or("invalid fixture deadline")?;
    let mut command = match mode {
        "docker" => Docker::new(stage.join("docker-config"))?.fixture_command(&args.iter().map(String::as_str).collect::<Vec<_>>()),
        "driver" | "window-tool" => {
            let mut command = Command::new(&exe);
            if mode == "driver" {
                command.arg("--environment-provision-test").arg(stage.join("report.json"));
            } else if !matches!(args.first().map(String::as_str), Some("fake-cli-provision")) {
                return Err("unsupported window fixture tool".into());
            }
            command.args(args);
            command
        }
        _ => return Err("unsupported fixture process".into()),
    };
    let (status, out, err) = capture(&mut command, Input::None, Duration::from_secs(timeout)).map_err(|e| {
        if build {
            format!("image build of {}, {timeout} s allowed: {e}", args.last().map_or("", String::as_str))
        } else {
            e
        }
    })?;
    Ok(serde_json::json!({
        "Code": status.code().unwrap_or(-1), "Out": String::from_utf8_lossy(&out).trim(), "Err": String::from_utf8_lossy(&err).trim(),
    }))
}

#[cfg(target_os = "linux")]
fn run(args: Vec<String>) -> Result<serde_json::Value, String> {
    use crate::{accounts, core_volume, provider::Provider};
    let data = crate::paths::exe_dir().ok_or("guest executable must have a directory")?;
    core_volume::init(&data)?;
    crate::paths::set_data_dir(data.clone());
    core_volume::root().ok_or("not a Docker environment")?;
    if let [op, request] = args.as_slice() {
        if op == "guest-acceptance" {
            return super::acceptance_test::request(ctl()?.ok_or("guest core is not running")?, request);
        }
    }
    if !matches!(args.as_slice(), [op] if op == "guest-accounts") {
        return Err("expected guest-accounts".into());
    }
    let root = accounts::accounts_root()?;
    if root != data.join("accounts") {
        return Err("the core did not use the provisioned volume's accounts root".into());
    }
    let refused = data.parent().unwrap().join("outside-accounts");
    if crate::settings::set_accounts_root(refused.to_string_lossy().into()).is_ok() || refused.exists() {
        return Err("guest accounts root could be changed".into());
    }
    for p in Provider::ALL {
        let account = accounts::create_account(p, "provision-test".into())?;
        if !PathBuf::from(&account.account.path).starts_with(&root) {
            return Err("account created outside the environment's accounts root".into());
        }
        let outside = data.parent().unwrap().join("projects");
        if crate::boundary::account(&outside.to_string_lossy()).is_ok() {
            return Err("a non-account path was accepted".into());
        }
    }
    Ok(serde_json::json!({ "root": root, "accounts": accounts::list_accounts()? }))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn run(_args: Vec<String>) -> Result<serde_json::Value, String> {
    Err("Docker environment provisioning is not supported on this OS".into())
}

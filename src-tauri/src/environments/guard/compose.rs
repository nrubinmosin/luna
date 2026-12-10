use super::{destination, direct, identifier, Check, Checker, ComposeError, Kind, AMBIGUOUS, FOREIGN, INSPECT, OWNER_LABEL, PRIVILEGE};
use serde_json::{Map, Value};
use std::path::Path;

pub(super) fn check(c: &Checker<'_>, args: &[&str], inherited_profiles: &str) -> Check {
    let mut args = args.iter().copied();
    let mut files = Vec::new();
    let mut project = None;
    let mut profiles = Vec::new();
    let verb = loop {
        match args.next().ok_or(AMBIGUOUS)? {
            flag if matches!(flag.split('=').next(), Some("-f" | "--file")) && files.len() < 8 => {
                let file = value(flag, &mut args).filter(|v| !v.starts_with('-') && !v.contains("://")).ok_or(AMBIGUOUS)?;
                c.bind(file, true)?;
                files.push(file.to_owned());
            }
            flag if flag.split('=').next() == Some("--profile") && profiles.len() < 16 => {
                profiles.push(value(flag, &mut args).filter(|v| profile_name(v)).ok_or(AMBIGUOUS)?);
            }
            "-p" | "--project-name" if project.is_none() => {
                project = Some(args.next().filter(|v| project_name(v)).ok_or(AMBIGUOUS)?);
            }
            "version" | "ls" | "ps" | "logs" | "images" | "top" | "port" if args.next().is_none() => return Ok(()),
            verb @ ("up" | "create" | "down" | "start" | "stop" | "restart" | "kill" | "pause" | "unpause" | "rm" | "run") => {
                break verb;
            }
            _ => return Err(AMBIGUOUS),
        }
    };
    let mut no_pull = false;
    let mut selected = Vec::new();
    while let Some(arg) = args.next() {
        match (verb, arg) {
            ("up", "-d" | "--detach" | "--wait" | "--no-build") | ("run", "--rm" | "-T") | ("rm", "-f" | "--force") => {}
            ("up" | "run" | "create", "--pull") if args.next() == Some("never") => no_pull = true,
            ("up" | "run" | "create", "--pull=never") => no_pull = true,
            (_, service) if project_name(service) && selected.len() < 32 => selected.push(service),
            _ => return Err(AMBIGUOUS),
        }
    }
    // Without a file, down can reconstruct its model from engine labels.
    // Rendering the working tree would not account for that resource set.
    if (verb == "run" && selected.len() != 1) || (verb == "down" && files.is_empty()) {
        return Err(AMBIGUOUS);
    }
    if !inherited_profiles.is_empty() {
        // Do not guess the precedence of flag profiles over inherited
        // profiles across Compose versions. Either spelling alone is modeled.
        if !profiles.is_empty() {
            return Err(AMBIGUOUS);
        }
        profiles.extend(inherited_profiles.split(',').take(17));
        if profiles.len() > 16 || !profiles.iter().all(|p| profile_name(p)) {
            return Err(AMBIGUOUS);
        }
    }
    let model = c.inspect.compose_config(c.cwd, &files, project, &profiles).map_err(|e| match e {
        ComposeError::Unsupported => super::Ask("The Compose configuration uses inputs Luna cannot verify."),
        ComposeError::Failed => INSPECT,
    })?;
    if dynamic(&model) {
        return Err(AMBIGUOUS);
    }
    let top = only(&model, &["name", "services", "networks", "volumes"])?;
    let name = model["name"].as_str().filter(|name| project_name(name)).ok_or(INSPECT)?;
    if project.is_some_and(|p| p != name) {
        return Err(INSPECT);
    }
    let services = object(&model["services"])?;
    if services.is_empty() || selected.iter().any(|s| !services.contains_key(*s)) {
        return Err(AMBIGUOUS);
    }
    let starts = matches!(verb, "up" | "create" | "run" | "start" | "restart" | "unpause");
    let creates = matches!(verb, "up" | "create" | "run");
    let cwd = files.first().and_then(|f| Path::new(f).parent()).map(|p| c.cwd.join(p));
    let relative = Checker { cwd: cwd.as_deref().unwrap_or(c.cwd), ..*c };

    // Compose selects containers by project label, which does not establish
    // ownership. Check even the existing orphans before changing a project.
    let existing = c.inspect.project_containers(name).map_err(|_| INSPECT)?;
    if existing.len() > 32 {
        return Err(AMBIGUOUS);
    }
    for id in existing {
        c.owned(Kind::Container, &id, false, starts)?;
    }
    let networks = resources(c, top.get("networks"), Kind::Network)?;
    let volumes = resources(c, top.get("volumes"), Kind::Volume)?;
    for service in services.values() {
        check_service(&relative, service, &networks, &volumes, creates, no_pull)?;
    }
    Ok(())
}

fn value<'a>(flag: &'a str, args: &mut impl Iterator<Item = &'a str>) -> Option<&'a str> {
    flag.split_once('=').map(|(_, v)| v).or_else(|| args.next()).filter(|v| !v.is_empty())
}

fn profile_name(s: &str) -> bool {
    (2..=100).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn project_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

fn object(value: &Value) -> Check<&Map<String, Value>> {
    value.as_object().filter(|obj| obj.len() <= 64).ok_or(AMBIGUOUS)
}

fn only<'a>(value: &'a Value, names: &[&str]) -> Check<&'a Map<String, Value>> {
    let obj = object(value)?;
    if obj.keys().any(|k| !names.contains(&k.as_str())) {
        return Err(AMBIGUOUS);
    }
    Ok(obj)
}

fn dynamic(value: &Value) -> bool {
    match value {
        Value::String(s) => s.contains('$'),
        Value::Array(values) => values.iter().any(dynamic),
        Value::Object(values) => values.iter().any(|(k, v)| k.contains('$') || dynamic(v)),
        _ => false,
    }
}

fn resources(c: &Checker<'_>, definitions: Option<&Value>, kind: Kind) -> Check<Vec<String>> {
    let mut keys = Vec::new();
    let Some(definitions) = definitions else { return Ok(keys) };
    for (key, def) in object(definitions)? {
        only(def, &["name", "driver", "external", "labels", "internal", "attachable"])?;
        let name = def["name"].as_str().filter(|s| identifier(s)).ok_or(INSPECT)?;
        let external = bool_or_absent(def, "external")?;
        if let Some(driver) = def.get("driver") {
            let ordinary = if kind == Kind::Network { "bridge" } else { "local" };
            if driver.as_str() != Some(ordinary) {
                return Err(PRIVILEGE);
            }
        }
        if !external && def["labels"][OWNER_LABEL].as_str() != Some(&c.env.id) {
            return Err(FOREIGN);
        }
        c.owned(kind, name, !external, true)?;
        keys.push(key.clone());
    }
    Ok(keys)
}

fn bool_or_absent(value: &Value, key: &str) -> Check<bool> {
    value.get(key).map(|v| v.as_bool().ok_or(AMBIGUOUS)).unwrap_or(Ok(false))
}

fn check_service(c: &Checker<'_>, service: &Value, networks: &[String], volumes: &[String], creates: bool, no_pull: bool) -> Check {
    if bool_or_absent(service, "privileged")?
        || ["cap_add", "devices", "device_cgroup_rules", "gpus", "volumes_from", "security_opt", "runtime", "post_start", "pre_stop"]
            .iter()
            .any(|k| service.get(*k).is_some_and(|v| !v.as_array().is_some_and(Vec::is_empty)))
        || ["pid", "ipc", "uts", "userns_mode", "cgroup", "cgroup_parent"].iter().any(|k| service.get(*k).is_some())
        || service.get("network_mode").is_some_and(|v| !matches!(v.as_str(), Some("none" | "bridge")))
    {
        return Err(PRIVILEGE);
    }
    only(
        service,
        &[
            "image",
            "pull_policy",
            "profiles",
            "labels",
            "command",
            "entrypoint",
            "environment",
            "working_dir",
            "user",
            "init",
            "read_only",
            "restart",
            "depends_on",
            "healthcheck",
            "privileged",
            "cap_drop",
            "cap_add",
            "devices",
            "network_mode",
            "networks",
            "volumes",
            "container_name",
            "tty",
            "stdin_open",
            "stop_grace_period",
            "stop_signal",
            "hostname",
        ],
    )?;
    if service["labels"][OWNER_LABEL].as_str() != Some(&c.env.id) {
        return Err(FOREIGN);
    }
    if let Some(container) = service.get("container_name") {
        c.owned(Kind::Container, container.as_str().ok_or(AMBIGUOUS)?, true, true)?;
    }
    if let Some(used) = service.get("networks") {
        for network in object(used)?.keys() {
            if !networks.contains(network) {
                return Err(FOREIGN);
            }
        }
    } else if service.get("network_mode").is_none() && !networks.iter().any(|n| n == "default") {
        // An implicit default network would be created without an owner.
        return Err(FOREIGN);
    }
    if let Some(mounts) = service.get("volumes") {
        let mounts = mounts.as_array().filter(|items| items.len() <= 64).ok_or(AMBIGUOUS)?;
        for mount in mounts {
            if let Some(spec) = mount.as_str() {
                if spec.starts_with(['/', '.']) || direct::windows_short_source(spec) {
                    direct::short_mount(c, spec)?;
                } else {
                    let mut fields = spec.split(':');
                    let (Some(key), Some(to)) = (fields.next(), fields.next()) else { return Err(AMBIGUOUS) };
                    destination(to)?;
                    if !volumes.iter().any(|v| v == key) || !matches!(fields.next(), None | Some("ro" | "rw")) || fields.next().is_some() {
                        return Err(AMBIGUOUS);
                    }
                }
                continue;
            }
            only(mount, &["type", "source", "target", "read_only", "bind", "volume"])?;
            destination(mount["target"].as_str().ok_or(AMBIGUOUS)?)?;
            match mount["type"].as_str() {
                Some("bind") if mount.get("volume").is_none() => {
                    if let Some(bind) = mount.get("bind") {
                        only(bind, &["create_host_path", "propagation"])?;
                        if bind.get("propagation").is_some_and(|v| !matches!(v.as_str(), Some("private" | "rprivate"))) {
                            return Err(PRIVILEGE);
                        }
                    }
                    c.bind(mount["source"].as_str().ok_or(AMBIGUOUS)?, true)?;
                }
                Some("volume") if mount.get("bind").is_none() => {
                    if let Some(volume) = mount.get("volume") {
                        only(volume, &["nocopy"])?;
                    }
                    if !mount["source"].as_str().is_some_and(|s| volumes.iter().any(|v| v == s)) {
                        return Err(FOREIGN);
                    }
                }
                Some("tmpfs") if mount.get("source").is_none() && mount.get("bind").is_none() && mount.get("volume").is_none() => {}
                _ => return Err(AMBIGUOUS),
            }
        }
    }
    if creates {
        if !no_pull && service["pull_policy"].as_str() != Some("never") {
            return Err(AMBIGUOUS);
        }
        c.local_image(service["image"].as_str().ok_or(AMBIGUOUS)?, false)?;
    }
    Ok(())
}

use super::{destination, identifier, windows_bind_source, Check, Checker, Kind, AMBIGUOUS, BIND, FOREIGN, OWNER_LABEL, PRIVILEGE};

pub(super) fn check(c: &Checker<'_>, args: &[&str]) -> Check {
    let (kind, args) = match args {
        ["container", args @ ..] => (Kind::Container, args),
        ["network", args @ ..] => (Kind::Network, args),
        ["volume", args @ ..] => (Kind::Volume, args),
        ["image", args @ ..] => (Kind::Image, args),
        ["rmi", args @ ..] => return remove_images(c, args),
        ["tag", args @ ..] => return tag_image(c, args),
        ["ps" | "images" | "info" | "version", ..] => return Ok(()),
        args => (Kind::Container, args),
    };
    match (kind, args) {
        (_, ["inspect" | "ls" | "list", ..]) => Ok(()),
        (Kind::Container, ["logs" | "top" | "stats" | "port" | "wait" | "diff" | "ps", ..]) => Ok(()),
        (Kind::Container, ["run" | "create", args @ ..]) => run(c, args),
        (Kind::Container, ["start" | "restart" | "unpause", args @ ..]) => targets(c, kind, args, &[], true),
        (Kind::Container, ["stop" | "kill" | "pause", args @ ..]) => targets(c, kind, args, &[], false),
        (Kind::Container, ["rm", args @ ..]) => targets(c, kind, args, &["-f", "--force"], false),
        (Kind::Container, ["exec", args @ ..]) => exec(c, args),
        (Kind::Volume | Kind::Network, ["create", args @ ..]) => create(c, kind, args),
        (Kind::Volume | Kind::Network, ["rm", args @ ..]) => targets(c, kind, args, &[], false),
        (Kind::Network, ["connect" | "disconnect", network, container]) => {
            c.owned(Kind::Network, network, false, true)?;
            c.owned(Kind::Container, container, false, true)
        }
        (Kind::Image, ["rm" | "remove", args @ ..]) => remove_images(c, args),
        (Kind::Image, ["tag", args @ ..]) => tag_image(c, args),
        _ => Err(AMBIGUOUS),
    }
}

fn targets(c: &Checker<'_>, kind: Kind, args: &[&str], flags: &[&str], ordinary: bool) -> Check {
    let args = args.iter().copied().skip_while(|a| flags.contains(a)).collect::<Vec<_>>();
    if args.is_empty() || args.len() > 32 {
        return Err(AMBIGUOUS);
    }
    args.into_iter().try_for_each(|a| c.owned(kind, a, false, ordinary))
}

fn remove_images(c: &Checker<'_>, args: &[&str]) -> Check {
    if !args.contains(&"--no-prune") {
        return Err(AMBIGUOUS);
    }
    targets(c, Kind::Image, args, &["--no-prune", "--force", "-f"], false)
}

fn tag_image(c: &Checker<'_>, args: &[&str]) -> Check {
    let [source, target] = args else { return Err(AMBIGUOUS) };
    c.owned(Kind::Image, source, false, false)?;
    c.owned(Kind::Image, target, true, false)
}

fn option<'a>(arg: &'a str, args: &mut impl Iterator<Item = &'a str>) -> Check<(&'a str, &'a str)> {
    arg.split_once('=').or_else(|| Some((arg, args.next()?))).filter(|(_, value)| !value.is_empty()).ok_or(AMBIGUOUS)
}

fn owner(c: &Checker<'_>, value: &str) -> Check<bool> {
    let (key, value) = value.split_once('=').ok_or(AMBIGUOUS)?;
    if key == OWNER_LABEL && value != c.env.id {
        return Err(FOREIGN);
    }
    Ok(key == OWNER_LABEL)
}

fn create(c: &Checker<'_>, kind: Kind, args: &[&str]) -> Check {
    let mut args = args.iter().copied();
    let mut owned = false;
    while let Some(arg) = args.next() {
        match arg.split('=').next().unwrap_or_default() {
            "--label" => owned |= owner(c, option(arg, &mut args)?.1)?,
            "--driver" | "-d" if option(arg, &mut args)?.1 == if kind == Kind::Network { "bridge" } else { "local" } => {}
            name if name == arg && identifier(name) && args.next().is_none() && owned => return c.owned(kind, name, true, true),
            _ => return Err(AMBIGUOUS),
        }
    }
    Err(AMBIGUOUS)
}

fn exec(c: &Checker<'_>, args: &[&str]) -> Check {
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        match arg {
            "-i" | "-t" | "-it" | "-ti" | "-d" | "--interactive" | "--tty" | "--detach" => {}
            target if identifier(target) && args.next().is_some() => return c.owned(Kind::Container, target, false, true),
            _ => return Err(AMBIGUOUS),
        }
    }
    Err(AMBIGUOUS)
}

fn run(c: &Checker<'_>, args: &[&str]) -> Check {
    let mut args = args.iter().copied();
    let mut owned = false;
    while let Some(arg) = args.next() {
        match arg {
            "-d" | "--detach" | "-i" | "--interactive" | "-t" | "--tty" | "-it" | "-ti" | "--rm" | "--init" | "--read-only" => continue,
            "--" => break,
            target if identifier(target) => {
                return if owned { c.local_image(target, false) } else { Err(FOREIGN) };
            }
            _ => {}
        }
        match arg.split('=').next().unwrap_or_default() {
            "--privileged"
            | "--cap-add"
            | "--device"
            | "--device-cgroup-rule"
            | "--device-read-bps"
            | "--device-write-bps"
            | "--device-read-iops"
            | "--device-write-iops"
            | "--gpus"
            | "--security-opt"
            | "--pid"
            | "--userns"
            | "--ipc"
            | "--uts"
            | "--cgroupns"
            | "--volumes-from"
            | "--runtime" => return Err(PRIVILEGE),
            "--label" | "-l" => owned |= owner(c, option(arg, &mut args)?.1)?,
            "--volume" | "-v" => short_mount(c, option(arg, &mut args)?.1)?,
            "--mount" => long_mount(c, option(arg, &mut args)?.1)?,
            "--network" | "--net" => {
                let net = option(arg, &mut args)?.1;
                match net {
                    "bridge" | "none" => {}
                    "host" => return Err(PRIVILEGE),
                    _ if net.starts_with("container:") => return Err(PRIVILEGE),
                    _ => c.owned(Kind::Network, net, false, true)?,
                }
            }
            "--name" => c.owned(Kind::Container, option(arg, &mut args)?.1, true, true)?,
            "--pull" if option(arg, &mut args)?.1 == "never" => {}
            "--hostname" | "-h" | "--workdir" | "-w" | "--env" | "-e" | "--user" | "-u" | "--entrypoint" | "--cap-drop" => {
                option(arg, &mut args)?;
            }
            _ => return Err(AMBIGUOUS),
        }
    }
    match args.next() {
        Some(target) if owned => c.local_image(target, false),
        _ => Err(AMBIGUOUS),
    }
}

pub(super) fn windows_short_source(spec: &str) -> bool {
    spec.starts_with("\\\\")
        || spec.split_once(':').is_some_and(|(drive, tail)| {
            matches!(drive.as_bytes(), [letter] if letter.is_ascii_alphabetic()) && tail.starts_with(['/', '\\']) && tail.contains(':')
        })
}

pub(super) fn short_mount(c: &Checker<'_>, spec: &str) -> Check {
    // The colon after a drive letter is part of the source, not a
    // separator between a named volume and the container destination.
    if windows_short_source(spec) {
        return Err(BIND);
    }
    let mut fields = spec.split(':');
    let (Some(from), Some(to)) = (fields.next(), fields.next()) else { return Err(AMBIGUOUS) };
    if !matches!(fields.next(), None | Some("ro" | "rw")) || fields.next().is_some() {
        return Err(AMBIGUOUS);
    }
    destination(to)?;
    if from.starts_with('/') || from.starts_with('.') {
        c.bind(from, true)
    } else {
        c.owned(Kind::Volume, from, false, true)
    }
}

fn long_mount(c: &Checker<'_>, spec: &str) -> Check {
    let (mut kind, mut from, mut to, mut readonly) = (None, None, None, false);
    for field in spec.split(',') {
        if field.contains(['"', '\'']) {
            return Err(AMBIGUOUS);
        }
        match field.split_once('=') {
            Some(("type", value)) if kind.replace(value).is_none() => {}
            Some(("source" | "src", value)) if from.replace(value).is_none() => {}
            Some(("target" | "dst" | "destination", value)) if to.replace(value).is_none() => {}
            None if matches!(field, "ro" | "readonly") && !readonly => readonly = true,
            _ => return Err(AMBIGUOUS),
        }
    }
    destination(to.ok_or(AMBIGUOUS)?)?;
    match (kind, from) {
        (Some("bind"), Some(src)) if src.starts_with('/') || src.starts_with("./") || src == "." || windows_bind_source(src) => {
            c.bind(src, true)
        }
        (Some("volume") | None, Some(src)) => c.owned(Kind::Volume, src, false, true),
        (Some("tmpfs"), None) => Ok(()),
        _ => Err(AMBIGUOUS),
    }
}

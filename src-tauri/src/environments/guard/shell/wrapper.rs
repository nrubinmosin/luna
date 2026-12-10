use super::{basename, classify_at, classify_words, is_docker, plain_executable, Action, Dialect, Word};

enum Kind {
    Sh,
    UnmodeledShell,
    PowerShell,
    Cmd,
    Busybox,
    Wsl,
    Eval,
    Runner,
    Opaque,
    Call,
    Find,
    Interpreter,
    ProgramFilter,
    Ordinary,
}

fn kind(name: &str) -> Kind {
    match name {
        "sh" | "bash" | "dash" | "ash" => Kind::Sh,
        "zsh" | "fish" | "csh" | "tcsh" | "ksh" | "mksh" | "lksh" | "yash" | "elvish" | "nu" | "xonsh" | "osh" | "oil" | "rc" | "es" => {
            Kind::UnmodeledShell
        }
        "pwsh" | "powershell" => Kind::PowerShell,
        "cmd" => Kind::Cmd,
        "busybox" => Kind::Busybox,
        "wsl" => Kind::Wsl,
        "eval" => Kind::Eval,
        "env" | "nohup" | "nice" | "setsid" | "stdbuf" | "timeout" | "exec" | "command" | "builtin" | "time" | "xargs" => Kind::Runner,
        // These either execute outside the current context or use a
        // grammar whose command positions we do not model here.
        "sudo" | "doas" | "." | "source" | "coproc" | "if" | "then" | "else" | "elif" | "while" | "until" | "for" | "do" | "case"
        | "select" | "and" | "or" | "not" | "invoke-expression" | "iex" | "invoke-command" | "icm" | "start-process" | "start" | "saps"
        | "su" | "runuser" | "unshare" | "nsenter" | "chroot" => Kind::Opaque,
        "call" => Kind::Call,
        "find" => Kind::Find,
        "awk" | "gawk" | "mawk" | "nawk" | "sed" | "jq" => Kind::ProgramFilter,
        name if interpreter(name) => Kind::Interpreter,
        _ => Kind::Ordinary,
    }
}

fn interpreter(name: &str) -> bool {
    matches!(name, "node" | "nodejs" | "deno" | "bun" | "php" | "luajit" | "julia" | "rscript" | "groovy")
        || ["python", "pypy", "perl", "ruby", "lua", "tclsh"].iter().any(|stem| {
            name.strip_prefix(stem).is_some_and(|version| {
                version.is_empty()
                    || (version.starts_with(|c: char| c.is_ascii_digit()) && version.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
            })
        })
}

pub(super) fn classify(name: &str, args: &[Word], caller: Dialect, depth: u8) -> Action {
    let next = || depth.checked_sub(1);
    let action = match kind(name) {
        Kind::Sh => run_shell(args, Dialect::Bash, next()),
        Kind::UnmodeledShell => next().and_then(|_| unmodeled_shell_script(args)),
        Kind::PowerShell => run_shell(args, Dialect::PowerShell, next()),
        Kind::Cmd => run_shell(args, Dialect::Cmd, next()).map(in_other_context),
        Kind::Busybox => next().map(|limit| classify_words(args, Dialect::Bash, limit)),
        Kind::Wsl => next().and_then(|limit| match first(args)? {
            "-e" | "--exec" => Some(in_other_context(classify_words(&args[1..], Dialect::Bash, limit))),
            "--" => Some(in_other_context(command_line(&args[1..], Dialect::Bash, limit)?)),
            _ => None,
        }),
        Kind::Eval => next().and_then(|limit| {
            let payload = join(args, false)?;
            Some(classify_at(&payload, caller, limit))
        }),
        Kind::Runner => next().and_then(|limit| {
            let (target, changes_context) = runner_target(name, args)?;
            // Stdin can provide options or code, not just filenames. A
            // benign-looking prefix proves nothing for an interpreter,
            // command runner, Docker, or find.
            if name == "xargs" && !xargs_target_is_literal_program(first(target)?) {
                return None;
            }
            let action = classify_words(target, caller, limit);
            Some(if changes_context { in_other_context(action) } else { action })
        }),
        Kind::Interpreter => next().and_then(|_| {
            let args = if first(args)? == "--" { &args[1..] } else { args };
            script(args)
        }),
        Kind::Opaque => None,
        Kind::Call if caller == Dialect::Cmd => None,
        Kind::Find if args.iter().any(|arg| arg.dynamic || matches!(arg.text.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir")) => None,
        Kind::Call | Kind::Find | Kind::ProgramFilter | Kind::Ordinary => Some(Action::Other),
    };
    action.unwrap_or(Action::Ambiguous)
}

fn xargs_target_is_literal_program(target: &str) -> bool {
    let name = basename(target).to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    !is_docker(target) && matches!(kind(name), Kind::Ordinary)
}

pub(super) fn in_other_context(action: Action) -> Action {
    match action {
        // A WSL or CMD invocation can use another engine.
        Action::Docker(_) => Action::Ambiguous,
        action => action,
    }
}

fn first(args: &[Word]) -> Option<&str> {
    let arg = args.first()?;
    (!arg.dynamic && !arg.text.is_empty() && arg.text != "--%").then_some(&arg.text)
}

fn take<'a>(args: &mut &'a [Word]) -> Option<&'a str> {
    let value = first(args)?;
    *args = &args[1..];
    Some(value)
}

fn join(args: &[Word], atoms_only: bool) -> Option<String> {
    if args.is_empty() || args.iter().any(|w| w.dynamic || (atoms_only && !plain_executable(w.text.trim_start_matches('-')))) {
        return None;
    }
    Some(args.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "))
}

fn command_line(args: &[Word], shell: Dialect, depth: u8) -> Option<Action> {
    let payload = join(args, args.len() > 1)?;
    // CMD has special rules for removing the first and last double quote
    // of a command line. Only decode shapes that cannot use those rules.
    if shell == Dialect::Cmd && payload.contains(['"', '^', '\r', '\n']) {
        return None;
    }
    Some(classify_at(&payload, shell, depth))
}

fn run_shell(mut args: &[Word], shell: Dialect, depth: Option<u8>) -> Option<Action> {
    let depth = depth?;
    let mut login = false;
    while let Some(flag) = take(&mut args) {
        match shell {
            Dialect::Bash => {
                if flag == "--" {
                    return script(args);
                }
                if flag == "--login" {
                    login = true;
                    continue;
                }
                if matches!(flag, "--noprofile" | "--norc") {
                    continue;
                }
                if !flag.starts_with('-') {
                    // Shell option negation can also start with '+'. It
                    // must not be mistaken for a script-file operand.
                    return script_path(flag).then_some(Action::Other);
                }
                let options = flag.strip_prefix('-')?;
                if options.is_empty() || !options.bytes().all(|b| b"ceflnuvx".contains(&b)) {
                    return None;
                }
                login |= options.contains('l');
                if options.contains('c') {
                    // Shell switches may follow -c, so use the next
                    // literal non-option as its payload.
                    while let Some(arg) = first(args) {
                        if arg == "--" {
                            args = &args[1..];
                            break;
                        }
                        if !arg.starts_with('-') {
                            break;
                        }
                        if arg.len() < 2 || !arg[1..].bytes().all(|b| b"eflnuvx".contains(&b)) {
                            return None;
                        }
                        login |= arg.contains('l');
                        args = &args[1..];
                    }
                    let action = classify_at(first(args)?, shell, depth);
                    return Some(if login { in_other_context(action) } else { action });
                }
            }
            Dialect::PowerShell => match flag.to_ascii_lowercase().as_str() {
                "-nologo" | "-noprofile" | "-noninteractive" => {}
                "-file" | "-f" => return script(args),
                "-command" | "-c" => return command_line(args, shell, depth),
                file if script_path(file) && file.ends_with(".ps1") => return Some(Action::Other),
                _ => return None,
            },
            Dialect::Cmd => match flag.to_ascii_lowercase().as_str() {
                "/d" | "/q" => {}
                "/c" | "/k" => return command_line(args, shell, depth),
                _ => return None,
            },
        }
    }
    None
}

fn unmodeled_shell_script(mut args: &[Word]) -> Option<Action> {
    // Identify a script-file operand without ever interpreting inline text
    // in the Bash grammar. Ambiguous options, including -c, are not files.
    while let Some(word) = first(args) {
        if word == "--" {
            return script(&args[1..]);
        }
        if !matches!(word, "--login" | "--noprofile" | "--norc")
            && !word.strip_prefix('-').is_some_and(|options| !options.is_empty() && options.bytes().all(|b| b"eflnuvx".contains(&b)))
        {
            return script(args);
        }
        args = &args[1..];
    }
    None
}

fn script(args: &[Word]) -> Option<Action> {
    script_path(first(args)?).then_some(Action::Other)
}

fn script_path(path: &str) -> bool {
    !path.starts_with(['-', '+'])
        && !matches!(path, "/dev/stdin" | "/dev/tty")
        && !path.starts_with("/dev/fd/")
        && !path.starts_with("/proc/self/fd/")
}

fn runner_target<'a>(runner: &str, mut args: &'a [Word]) -> Option<(&'a [Word], bool)> {
    let mut changes_context = false;
    while let Some(flag) = first(args) {
        if !flag.starts_with('-') || flag == "-" {
            break;
        }
        args = &args[1..];
        if flag == "--" {
            break;
        }
        match (runner, flag) {
            ("env", "-i" | "--ignore-environment") | ("exec", "-c") | ("command", "-p") => changes_context = true,
            ("exec", "-l")
            | ("setsid", "-c" | "-f" | "-w" | "--ctty" | "--fork" | "--wait")
            | ("time", "-p" | "--portability")
            | ("timeout", "--preserve-status" | "--foreground" | "--verbose" | "-v")
            | ("xargs", "-0" | "-r" | "-x" | "-t" | "--null" | "--no-run-if-empty" | "--exit" | "--verbose") => {}
            ("nice", "-n" | "--adjustment") => {
                let _ = take(&mut args)?.parse::<i32>().ok()?;
            }
            ("nice", flag) if flag.strip_prefix("--adjustment=").is_some_and(|n| n.parse::<i32>().is_ok()) => {}
            ("stdbuf", "-i" | "-o" | "-e" | "--input" | "--output" | "--error")
            | ("timeout", "--signal" | "-s" | "--kill-after" | "-k")
            | ("xargs", "-n" | "-P" | "-s" | "--max-args" | "--max-procs" | "--max-chars") => {
                take(&mut args)?;
            }
            ("stdbuf", flag) if attached(flag, &["-i", "-o", "-e", "--input=", "--output=", "--error="]) => {}
            ("timeout", flag) if attached(flag, &["-s", "-k", "--signal=", "--kill-after="]) => {}
            ("xargs", flag) if attached(flag, &["-n", "-P", "-s", "--max-args=", "--max-procs=", "--max-chars="]) => {}
            _ => return None,
        }
    }
    if runner == "timeout" && !duration(take(&mut args)?) {
        return None;
    }
    if runner == "env" {
        while let Some((name, _)) = first(args).and_then(|word| word.split_once('=')) {
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                return None;
            }
            changes_context |= matches!(name, "HOME" | "USERPROFILE" | "PATH" | "BASH_ENV" | "ENV" | "SHELLOPTS" | "BASHOPTS" | "IFS")
                || ["DOCKER_", "COMPOSE_", "XDG_", "LD_", "DYLD_"].iter().any(|prefix| name.starts_with(prefix));
            args = &args[1..];
        }
    }
    Some((args, changes_context))
}

fn attached(flag: &str, options: &[&str]) -> bool {
    options.iter().any(|option| flag.strip_prefix(option).is_some_and(|value| !value.is_empty()))
}

fn duration(word: &str) -> bool {
    let number = word.strip_suffix(['s', 'm', 'h', 'd']).unwrap_or(word);
    number.parse::<f64>().is_ok_and(|seconds| seconds.is_finite() && seconds >= 0.0)
}

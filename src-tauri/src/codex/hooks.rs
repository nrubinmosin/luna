//! Luna's status hooks for a Codex chat (activity/hooks.rs takes what they
//! post): each event Luna listens to, given at launch as a `-c hooks.<Event>`
//! override, and trusted one by one by a `-c hooks.state` entry of Luna's own
//! with the hash Codex itself computes for that hook. Nothing is written into
//! the account: its own `hooks.state`, which Codex reads from the user layer
//! beside the session flags', stays as it is. A chat combines its status
//! hooks' grants with any project grants. The URL travels in the environment
//! (`HOOK_URL_ENV`), so the
//! hooks and their hashes are the same for every chat on one machine, and the
//! curl they run is resolved at launch by the caller.

use sha2::Digest;

/// The variable that carries the chat's hook URL, with its secret, into the
/// hooks' environment: never on a command line, which other users may read off
/// Windows (`ps`, `/proc/<pid>/cmdline`). Codex runs a hook with its own
/// environment (0.169.0 `hooks/src/registry.rs`).
pub(crate) const HOOK_URL_ENV: &str = "LUNA_HOOK_URL";

/// Each event Luna listens to, Codex's name for it in `-c hooks.<Event>`, the
/// label its trust key and hash use (`hook_event_key_label`, 0.169.0
/// `hooks/src/lib.rs`), and its timeout in seconds: `Interrupt` and
/// `SessionEnd` are held to at most 3 (`normalize_command_hook`), and the hash
/// is of the timeout as Codex holds it.
pub(crate) const EVENTS: [(&str, &str, u64); 8] = [
    ("UserPromptSubmit", "user_prompt_submit", 5),
    ("PostToolUse", "post_tool_use", 5),
    ("PermissionRequest", "permission_request", 5),
    ("Stop", "stop", 5),
    ("SubagentStart", "subagent_start", 5),
    ("SubagentStop", "subagent_stop", 5),
    ("Interrupt", "interrupt", 3),
    ("SessionEnd", "session_end", 3),
];

/// The hook's command: its stdin, the event's JSON, posted to the URL in
/// `HOOK_URL_ENV`, by the curl at `curl`, an absolute path resolved at launch
/// (pty/start.rs `codex_hook_curl`), so no shell looks for one in the
/// project's folder (cmd does, before PATH). Codex runs it in the session's
/// own shell (pwsh or Windows PowerShell on Windows, cmd where it has neither,
/// sh, bash or zsh elsewhere: 0.169.0 `build_hooks_config`), so nothing here is
/// any shell's syntax: the path is bare (`usable_curl` takes none a shell
/// would read otherwise), the variable is read by curl itself (`--variable`,
/// curl 8.3 and later), `"@-"` and `"*"` are quoted for PowerShell. And it
/// stays on loopback and quiet: `-q` first, so no `.curlrc` or `_curlrc` adds a
/// proxy or a trace; `--stderr` before anything curl may refuse (`-s` does not
/// hold back what it says of its own options); `--noproxy "*"`, so no proxy
/// variable the session inherits sends the URL and its secret, or the hook's
/// body, anywhere; the hub's empty answer to the null device and `-s`, so
/// nothing comes back for Codex to read as the hook's output. Nor may curl's
/// exit code stop anything: Codex takes a hook's exit 2, which curl gives for
/// an option or a variable it cannot use, as a block only with a reason on
/// its stderr (0.171.0 `hooks/src/events/`), and there is none.
pub(crate) fn command(curl: &str, windows: bool) -> String {
    let null = if windows { "NUL" } else { "/dev/null" };
    format!(
        "{curl} -q --stderr {null} -s -o {null} --noproxy \"*\" -m 2 -X POST --data-binary \"@-\" --variable \"%{HOOK_URL_ENV}\" --expand-url \"{{{{{HOOK_URL_ENV}}}}}\""
    )
}

/// Whether a curl path can stand bare at the head of the command in every
/// shell Codex may run it in: absolute, and of letters, digits and `/ . _ + -`
/// only (on Windows also `\` and the drive's `:`), so no space splits it and no
/// shell expands or unescapes anything in it (a POSIX shell drops a
/// backslash). One that cannot gives the chat no hooks.
pub(crate) fn usable_curl(path: &str, windows: bool) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '+' | '-');
    if windows {
        path.get(1..3) == Some(":\\") && path.chars().enumerate().all(|(i, c)| plain(c) || c == '\\' || (c == ':' && i == 1))
    } else {
        path.starts_with('/') && path.chars().all(plain)
    }
}

/// Whether a curl's `--version` says it takes the command: 8.3 is the first
/// with `--variable` and `--expand-url`.
pub(crate) fn new_enough(version: &str) -> bool {
    let said = version.lines().find_map(|l| l.strip_prefix("curl ")).and_then(|l| l.split_whitespace().next());
    let mut parts = said.unwrap_or_default().split(['.', '-']).map(|n| n.parse::<u32>().ok());
    matches!((parts.next().flatten(), parts.next().flatten()), (Some(major), Some(minor)) if (major, minor) >= (8, 3))
}

/// Where Codex says a `-c` override comes from, as its hooks' trust keys name
/// it (`synthetic_layer_path("<session-flags>/config.toml")`, 0.169.0
/// `hooks/src/engine/discovery.rs`).
fn session_flags_source(windows: bool) -> &'static str {
    if windows {
        r"C:\<session-flags>\config.toml"
    } else {
        "/<session-flags>/config.toml"
    }
}

/// The trust key of the one hook Luna gives `label`: its source, the event,
/// and its place, the first handler of the first group (`hook_key`).
pub(crate) fn trust_key(label: &str, windows: bool) -> String {
    format!("{}:{label}:0:0", session_flags_source(windows))
}

/// The hash Codex trusts a hook by (`hook_hash`, 0.169.0): SHA-256 of the
/// hook's normalized identity as JSON, keys sorted, no spaces — the event's
/// label, and the one handler as Codex holds it (its `async` false, no matcher,
/// no status message: what is absent is left out).
pub(crate) fn trusted_hash(label: &str, command: &str, timeout: u64) -> String {
    // Keys in sorted order, as Codex sorts them before it hashes.
    let identity = serde_json::json!({
        "event_name": label,
        "hooks": [{ "async": false, "command": command, "timeout": timeout, "type": "command" }],
    });
    identity_hash(identity)
}

pub(super) fn identity_hash(mut identity: serde_json::Value) -> String {
    identity.sort_all_objects();
    let digest = sha2::Sha256::digest(identity.to_string().as_bytes());
    format!("sha256:{}", digest.iter().map(|b| format!("{b:02x}")).collect::<String>())
}

pub(super) fn trust(state: &mut toml_edit::InlineTable, key: &str, hash: String) {
    let mut entry = toml_edit::InlineTable::new();
    entry.insert("trusted_hash", hash.into());
    state.insert(key, toml_edit::Value::InlineTable(entry));
}

pub(crate) fn append_trust(args: &mut Vec<String>, state: &toml_edit::InlineTable) {
    if !state.is_empty() {
        args.extend(["-c".to_string(), format!("hooks.state={state}")]);
    }
}

/// The `-c` overrides that give a chat Luna's hooks and trust each of them:
/// one `hooks.<Event>` per event, then one `hooks.state` table naming them
/// all, as a later `-c` of the same key would replace the whole table.
#[cfg(test)]
pub(crate) fn status_hook_args(curl: &str, windows: bool, state: toml_edit::InlineTable) -> Vec<String> {
    args_with_guard(Some(curl), windows, state, None)
}

pub(crate) fn args_with_guard(curl: Option<&str>, windows: bool, mut state: toml_edit::InlineTable, guard: Option<&str>) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(curl) = curl {
        let command = command(curl, windows);
        for (event, label, timeout) in EVENTS {
            hook_arg(&mut args, event, None, &command, timeout);
            trust(&mut state, &trust_key(label, windows), trusted_hash(label, &command, timeout));
        }
    }
    if let Some(command) = guard {
        let timeout = crate::environments::guard::TIMEOUT;
        let matcher = crate::environments::guard::Mode::Codex.matcher();
        let label = "pre_tool_use";
        hook_arg(&mut args, "PreToolUse", Some(matcher), command, timeout);
        trust(&mut state, &trust_key(label, windows), guard_hash(command));
    }
    append_trust(&mut args, &state);
    args
}

pub(crate) fn guard_hash(command: &str) -> String {
    identity_hash(serde_json::json!({
        "event_name": "pre_tool_use",
        "matcher": crate::environments::guard::Mode::Codex.matcher(),
        "hooks": [{ "async": false, "command": command, "timeout": crate::environments::guard::TIMEOUT, "type": "command" }],
    }))
}

fn hook_arg(args: &mut Vec<String>, event: &str, matcher: Option<&str>, command: &str, timeout: u64) {
    let mut handler = toml_edit::InlineTable::new();
    handler.insert("type", "command".into());
    handler.insert("command", command.into());
    handler.insert("timeout", (timeout as i64).into());
    let mut group = toml_edit::InlineTable::new();
    if let Some(matcher) = matcher {
        group.insert("matcher", matcher.into());
    }
    group.insert("hooks", toml_edit::Value::Array([toml_edit::Value::InlineTable(handler)].into_iter().collect()));
    let groups: toml_edit::Array = [toml_edit::Value::InlineTable(group)].into_iter().collect();
    args.extend(["-c".to_string(), format!("hooks.{event}={groups}")]);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The curl Windows has, as the clone's checks resolved it.
    const WINDOWS_CURL: &str = r"C:\WINDOWS\System32\curl.exe";
    const UNIX_CURL: &str = "/usr/bin/curl";

    /// The hashes Codex 0.171.0 itself computed for these hooks on Windows,
    /// the curl at `WINDOWS_CURL` (`hooks/list` over `codex app-server`,
    /// 2026-11-24: each `trusted`, its `currentHash` this; without Luna's
    /// entries each `untrusted`). Fixed strings: a Codex that hashes otherwise
    /// is caught live (docs/cli-compatibility.md), not here.
    #[test]
    fn the_hashes_are_the_ones_codex_computes() {
        let command = command(WINDOWS_CURL, true);
        let seen = [
            ("user_prompt_submit", 5, "sha256:76fe801755c0d48ef172e4aea2fe5fde64429f27a23be21b6e0a0bf109dd02db"),
            ("post_tool_use", 5, "sha256:5078d1ea540a8a8a6538c0840b687e75b620676c16b46061f0a67ea6b2905a3e"),
            ("permission_request", 5, "sha256:a3b17ab16695e4dac6b610c37730426adbd946216b88a0ac205cb19cb3d42983"),
            ("stop", 5, "sha256:4ada55a2cc674072066df30dc0bcf519449976f8c0ac91117f761bc290226c26"),
            ("subagent_start", 5, "sha256:e852a69f9249688331598944926efabdbaf14efb1856d56c37859e2705ad6d33"),
            ("subagent_stop", 5, "sha256:16f5c522e0b5be04d4db806168041b098c150dbecfe0b78fccc59c53e04e96a6"),
            ("interrupt", 3, "sha256:65091a096dfd79703dcf65229f101e7fd962c51130a17603c6ce5081fa455925"),
            ("session_end", 3, "sha256:048da677658d9107d40c54b58146043ba835c25938c6318fbc59975ce5d87a77"),
        ];
        for (label, timeout, hash) in seen {
            assert_eq!(trusted_hash(label, &command, timeout), hash, "{label}");
            assert!(EVENTS.iter().any(|e| e.1 == label && e.2 == timeout), "{label}");
        }
        assert_eq!(trust_key("stop", true), r"C:\<session-flags>\config.toml:stop:0:0");
    }

    /// Off Windows the key's source is `synthetic_layer_path` resolved against
    /// `/` (0.169.0 `hooks/src/engine/discovery.rs`); read in the source, not
    /// seen live. A wrong one shows Codex's review dialog in every chat there.
    #[test]
    fn the_unix_trust_key_is_the_session_flags_path_from_root() {
        assert_eq!(trust_key("user_prompt_submit", false), "/<session-flags>/config.toml:user_prompt_submit:0:0");
        for (_, label, _) in EVENTS {
            let key = trust_key(label, false);
            assert!(key.starts_with("/<session-flags>/config.toml:") && key.ends_with(":0:0") && !key.contains('\\'), "{key}");
        }
    }

    /// What the overrides say, read back as Codex parses a `-c` value: each
    /// event's one command, and one trust entry for each by its key.
    #[test]
    fn every_hook_is_given_and_trusted_by_one_table() {
        for (curl, windows) in [(WINDOWS_CURL, true), (UNIX_CURL, false)] {
            let mut project = toml_edit::InlineTable::new();
            let project_key = "/project/.codex/hooks.json:stop:0:0";
            trust(&mut project, project_key, trusted_hash("stop", "project command", 600));
            let args = status_hook_args(curl, windows, project);
            assert_eq!(args.len(), 2 * (EVENTS.len() + 1));
            assert!(args.iter().step_by(2).all(|a| a == "-c"));
            let values: Vec<&String> = args.iter().skip(1).step_by(2).collect();
            for (i, (event, _, timeout)) in EVENTS.iter().enumerate() {
                let (key, value) = values[i].split_once('=').unwrap();
                assert_eq!(key, format!("hooks.{event}"));
                let doc: toml_edit::DocumentMut = format!("v = {value}").parse().unwrap();
                let handler = &doc["v"][0]["hooks"][0];
                assert_eq!(handler["type"].as_str(), Some("command"));
                assert_eq!(handler["command"].as_str(), Some(command(curl, windows).as_str()));
                assert_eq!(handler["timeout"].as_integer(), Some(*timeout as i64));
            }
            let (key, value) = values[EVENTS.len()].split_once('=').unwrap();
            assert_eq!(key, "hooks.state", "a dotted key would split the trust key at its dots");
            let doc: toml_edit::DocumentMut = format!("v = {value}").parse().unwrap();
            let state = doc["v"].as_inline_table().unwrap();
            assert_eq!(state.len(), EVENTS.len() + 1);
            assert!(state.contains_key(project_key));
            for (_, label, timeout) in EVENTS {
                let entry = state.get(&trust_key(label, windows)).and_then(|v| v.as_inline_table()).expect(label);
                assert_eq!(
                    entry.get("trusted_hash").and_then(|v| v.as_str()),
                    Some(trusted_hash(label, &command(curl, windows), timeout).as_str())
                );
            }
        }
    }

    #[test]
    fn docker_guard_joins_status_and_project_grants_or_runs_alone() {
        let project_key = "/project/.codex/hooks.json:stop:0:0";
        for curl in [Some(UNIX_CURL), None] {
            let mut project = toml_edit::InlineTable::new();
            trust(&mut project, project_key, "sha256:project".into());
            let args = args_with_guard(curl, false, project, Some("/guest/luna docker-guard codex"));
            let values: Vec<&str> = args.iter().skip(1).step_by(2).map(String::as_str).collect();
            assert_eq!(values.len(), if curl.is_some() { EVENTS.len() + 2 } else { 2 });
            let handler = values[values.len() - 2].strip_prefix("hooks.PreToolUse=").unwrap();
            let doc: toml_edit::DocumentMut = format!("v = {handler}").parse().unwrap();
            assert_eq!(doc["v"][0]["matcher"].as_str(), Some("Bash"));
            assert_eq!(doc["v"][0]["hooks"][0]["command"].as_str(), Some("/guest/luna docker-guard codex"));
            let grant = values.last().unwrap().strip_prefix("hooks.state=").unwrap();
            let doc: toml_edit::DocumentMut = format!("v = {grant}").parse().unwrap();
            let grants = doc["v"].as_inline_table().unwrap();
            assert_eq!(grants.len(), if curl.is_some() { EVENTS.len() + 2 } else { 2 });
            assert!(grants.contains_key(project_key));
            let key = "/<session-flags>/config.toml:pre_tool_use:0:0";
            let entry = grants.get(key).unwrap().as_inline_table().unwrap();
            assert_eq!(
                entry.get("trusted_hash").unwrap().as_str().unwrap(),
                "sha256:8f57f3a6234726d2237d512d145ec39ff0788bfb473829842d495ad341d84ade"
            );
        }
    }

    /// The command, word for word: curl by its absolute path, no curlrc, no
    /// proxy, nothing printed, and the URL (with its secret) only by the
    /// variable's name.
    #[test]
    fn the_command_stays_on_loopback_quiet_and_names_the_variable_not_the_url() {
        assert_eq!(
            command(WINDOWS_CURL, true),
            r#"C:\WINDOWS\System32\curl.exe -q --stderr NUL -s -o NUL --noproxy "*" -m 2 -X POST --data-binary "@-" --variable "%LUNA_HOOK_URL" --expand-url "{{LUNA_HOOK_URL}}""#
        );
        assert_eq!(
            command(UNIX_CURL, false),
            r#"/usr/bin/curl -q --stderr /dev/null -s -o /dev/null --noproxy "*" -m 2 -X POST --data-binary "@-" --variable "%LUNA_HOOK_URL" --expand-url "{{LUNA_HOOK_URL}}""#
        );
        for (curl, windows) in [(WINDOWS_CURL, true), (UNIX_CURL, false)] {
            let c = command(curl, windows);
            assert!(c.starts_with(&format!("{curl} -q --stderr ")), "-q is read only as the first argument: {c}");
            assert!(!c.contains("http"), "{c}");
        }
    }

    #[test]
    fn a_curl_is_new_enough_from_8_3_on() {
        for yes in [
            "curl 8.3.0 (x86_64-pc-linux-gnu) libcurl/8.3.0",
            "curl 8.22.0 (Windows) libcurl/8.22.0 Schannel",
            "WARNING: this libcurl is Debug-enabled, do not use in production\n\ncurl 8.23.0-DEV (x86_64-w64-mingw32)",
            "curl 9.0.0",
        ] {
            assert!(new_enough(yes), "{yes}");
        }
        for no in ["curl 8.2.1 (x86_64-pc-linux-gnu) libcurl/8.2.1", "curl 7.88.1", "", "curl ", "curl x.y", "8.5.0", "curl: no 8.5"] {
            assert!(!new_enough(no), "{no}");
        }
    }

    /// Only a path every shell takes bare: absolute, nothing a shell splits on
    /// or expands.
    #[test]
    fn only_a_bare_absolute_curl_is_used() {
        assert!(usable_curl(r"C:\WINDOWS\System32\curl.exe", true));
        assert!(usable_curl("/usr/bin/curl", false));
        assert!(usable_curl("/opt/homebrew/opt/curl-8.9_1/bin/curl", false));
        assert!(usable_curl("/nix/store/abc-curl+http3-8.9/bin/curl", false));
        for (path, windows) in [
            ("curl.exe", true),
            (r"System32\curl.exe", true),
            (r"C:\Program Files\curl\curl.exe", true),
            (r"C:\x&y\curl.exe", true),
            (r"C:\%P%\curl.exe", true),
            ("curl", false),
            ("/home/a b/curl", false),
            ("/home/$USER/curl", false),
            ("/opt/`x`/curl", false),
            ("/opt/x'y/curl", false),
            (r"/opt/x\y/curl", false),
            ("/opt/a:b/curl", false),
            ("/opt/a;b/curl", false),
            ("/opt/*/curl", false),
            (r"C:\a:b\curl.exe", true),
        ] {
            assert!(!usable_curl(path, windows), "{path}");
        }
    }
}

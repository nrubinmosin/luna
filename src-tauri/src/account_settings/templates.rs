//! Cross-machine templates are a projection, never a copy of the account
//! directory or even of its whole config. Re-encoding also drops comments.
use crate::{accounts, held::Dir, provider::Provider, settings::Settings};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
#[cfg(any(test, target_os = "linux"))]
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, io, io::Read, path::Path};

#[cfg(target_os = "linux")]
pub(crate) mod guest;
#[cfg(target_os = "linux")]
mod merge;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Templates {
    claude: Option<Value>,
    codex: Option<Value>,
}

pub(crate) type Skips = BTreeSet<String>;

pub(super) fn filename(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "settings.json",
        Provider::Codex => "config.toml",
    }
}

#[derive(PartialEq)]
struct Stamp {
    file: String,
    len: u64,
    modified: std::time::SystemTime,
}

fn parent(root: &Path, provider: Provider, name: &str) -> io::Result<Option<(Dir, Stamp)>> {
    accounts::validate_name(name).map_err(io::Error::other)?;
    let dir = match Dir::open_itself(root) {
        Ok(d) => d,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let Some(dir) = dir.read_child(provider.accounts_dir())? else { return Ok(None) };
    let Some(dir) = dir.read_child(name)? else { return Ok(None) };
    let Some(file) = dir.open_file(filename(provider))? else { return Ok(None) };
    if !Dir::single_link(&file)? {
        return Err(io::Error::other("expected a single-link parent"));
    }
    let meta = file.metadata()?;
    Ok(Some((dir, Stamp { file: Dir::file_id(&file)?, len: meta.len(), modified: meta.modified()? })))
}

pub(super) fn read_file(dir: &Dir, name: &str) -> io::Result<Option<String>> {
    let Some(file) = dir.open_file(name)? else { return Ok(None) };
    let mut text = String::new();
    let max = crate::boundary::SETTINGS_MAX;
    if !Dir::single_link(&file)? {
        return Err(io::Error::other("expected a single-link settings file"));
    }
    if file.take(max + 1).read_to_string(&mut text)? as u64 > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "settings file exceeds the limit"));
    }
    Ok(Some(text))
}

fn parse(provider: Provider, text: &str) -> Result<Value, ()> {
    let value: Value = match provider {
        Provider::Claude => serde_json::from_str(text).map_err(|_| ())?,
        Provider::Codex => toml::from_str(text).map_err(|_| ())?,
    };
    value.is_object().then_some(value).ok_or(())
}

impl Templates {
    #[cfg(target_os = "linux")]
    pub fn any(&self) -> bool {
        self.claude.is_some() || self.codex.is_some()
    }

    // Even a well-hashed payload must use the portable schema. Resolve
    // the two reserved roots only in a recognized path field.
    #[cfg(any(test, target_os = "linux"))]
    pub fn valid(&self) -> bool {
        let paths = Paths { key: &[], accounts: "@luna/accounts", library: Some("@luna/library") };
        [(Provider::Claude, &self.claude), (Provider::Codex, &self.codex)].into_iter().all(|(provider, doc)| {
            doc.as_ref().is_none_or(|value| {
                let mut projected = value.clone();
                project(provider, &mut projected, &paths, &mut Skips::new()).is_ok() && projected == *value
            })
        })
    }

    pub fn read(settings: &Settings) -> (Self, Skips) {
        let mut skips = Skips::default();
        let mut templates = Self::default();
        let parents = &settings.settings_parents;
        for (provider, name, out) in
            [(Provider::Claude, &parents.claude, &mut templates.claude), (Provider::Codex, &parents.codex, &mut templates.codex)]
        {
            let Some(name) = name else { continue };
            let mut load = || -> Result<Option<Value>, ()> {
                let root = accounts::accounts_root_for(settings.accounts_root.as_deref(), None, accounts::default_accounts_root)
                    .map_err(|_| ())?;
                let Some(mut value) = cached_parent(provider, || parent(&root, provider, name))? else { return Ok(None) };
                let default_library = crate::paths::data_dir().join("library");
                let library = settings.library.source.as_deref().or_else(|| default_library.to_str());
                let key = marker_key(&crate::paths::data_dir()).map_err(|_| ())?;
                let paths = Paths { key: &key, accounts: &root.to_string_lossy(), library };
                project(provider, &mut value, &paths, &mut skips)?;
                Ok(Some(value))
            };
            let reason = match load() {
                Ok(Some(value)) => {
                    *out = Some(value);
                    continue;
                }
                Ok(None) => "missing parent",
                Err(()) => "unreadable or invalid parent",
            };
            skips.insert(format!("{} {reason}", provider.as_str()));
        }
        (templates, skips)
    }
}

// Only two parents. Reopen through held directories every time, including
// the link check, but debounce content only for a new file or a change.
fn cached_parent(provider: Provider, open: impl FnMut() -> io::Result<Option<(Dir, Stamp)>>) -> Result<Option<Value>, ()> {
    use std::sync::Mutex;
    type Cache = Mutex<Option<(Stamp, Value)>>;
    static CLAUDE: Cache = Mutex::new(None);
    static CODEX: Cache = Mutex::new(None);
    let slot = if provider == Provider::Claude { &CLAUDE } else { &CODEX };
    read_cached(provider, &mut slot.lock().unwrap_or_else(|e| e.into_inner()), open)
}

fn read_cached(
    provider: Provider,
    cache: &mut Option<(Stamp, Value)>,
    mut open: impl FnMut() -> io::Result<Option<(Dir, Stamp)>>,
) -> Result<Option<Value>, ()> {
    let Some((_, stamp)) = open().map_err(|_| ())? else {
        *cache = None;
        return Ok(None);
    };
    if let Some((last, value)) = &*cache {
        if *last == stamp {
            return Ok(Some(value.clone()));
        }
    }
    *cache = None;
    let mut last = None;
    let doc = stable_parent(provider, || {
        let Some((dir, current)) = open()? else { return Ok(None) };
        let text = read_file(&dir, filename(provider))?;
        let Some((_, after)) = open()? else { return Ok(None) };
        if current != after {
            return Ok(Some(String::new()));
        }
        last = Some(after);
        Ok(text)
    })?;
    if let (Some(stamp), Some(doc)) = (last, &doc) {
        *cache = Some((stamp, doc.clone()));
    }
    Ok(doc)
}

// A truncate before write is legal TOML. Require two matching reads,
// and never use a blank, torn or missing file as a deletion instruction.
fn stable_parent(provider: Provider, mut read: impl FnMut() -> io::Result<Option<String>>) -> Result<Option<Value>, ()> {
    let mut last = None;
    for attempt in 0..5 {
        if attempt != 0 {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let Some(text) = read().map_err(|_| ())? else { return Ok(None) };
        if !text.trim().is_empty() && last.as_ref() == Some(&text) {
            if let Ok(doc) = parse(provider, &text) {
                return Ok(Some(doc));
            }
        }
        last = Some(text);
    }
    Err(())
}

struct Paths<'a> {
    key: &'a [u8],
    accounts: &'a str,
    library: Option<&'a str>,
}

// Carry a root and a relative suffix only in fields that explicitly name
// folders. Each environment has its own mount point.
impl Paths<'_> {
    fn map(&self, input: &str) -> Option<String> {
        let path = input.replace('\\', "/");
        if path.split('/').any(|p| p == ".." || p == ".") || input.chars().any(char::is_control) {
            return None;
        }
        for (root, alias) in [(Some(self.accounts), "accounts"), (self.library, "library")] {
            let Some(root) = root.filter(|r| !r.is_empty()) else { continue };
            let root = root.replace('\\', "/");
            let root = root.trim_end_matches('/');
            let Some(head) = path.get(..root.len()) else { continue };
            if root.is_empty() || !(head == root || (windows(root) && head.eq_ignore_ascii_case(root))) {
                continue;
            }
            let tail = &path[root.len()..];
            if (tail.is_empty() || tail.starts_with('/')) && !tail.contains(':') {
                return Some(format!("@luna/{alias}{tail}"));
            }
        }
        (!host_path(&path) && !input.starts_with("@luna/")).then_some(path)
    }
}

fn boundary(b: u8) -> bool {
    !b.is_ascii_alphanumeric() && b != b'_'
}

fn windows(text: &str) -> bool {
    text.contains("\\\\")
        || text.starts_with('\\')
        || text
            .as_bytes()
            .windows(3)
            .enumerate()
            .any(|(i, w)| w[0].is_ascii_alphabetic() && matches!(&w[1..], b":/" | b":\\") && (i == 0 || boundary(text.as_bytes()[i - 1])))
}

// A slash at the start of an argument or inside a permission like
// Edit(//e/...) is rooted. The slashes after a URL scheme are not.
fn host_path(text: &str) -> bool {
    windows(text)
        || text.match_indices('/').any(|(i, _)| {
            i == 0
                || (!["\"$CLAUDE_PROJECT_DIR\"", "\"${CLAUDE_PROJECT_DIR}\""].iter().any(|prefix| text[..i].ends_with(prefix))
                    && matches!(
                        text.as_bytes()[i - 1],
                        b' ' | b'\t' | b'\n' | b'(' | b'=' | b'"' | b'\'' | b'<' | b'>' | b';' | b'|' | b'&' | b'[' | b'{' | b','
                    ))
        })
}

fn portable(s: &str) -> bool {
    if host_path(s) || s.contains('\\') {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    let text = lower.as_str();
    if [".exe", ".ps1", "%userprofile%"].iter().any(|x| text.contains(x)) {
        return false;
    }
    !["powershell", "pwsh", "secret", "password", "api_key", "api-key", "apikey", "authorization", "bearer", "sk-", "token"].iter().any(
        |&hint| {
            text.match_indices(hint).any(|(i, _)| {
                if i != 0 && !boundary(text.as_bytes()[i - 1]) && text.as_bytes()[i - 1] != b'_' {
                    return false;
                }
                let rest = &text[i + hint.len()..];
                if hint == "sk-" {
                    return true;
                }
                if rest.as_bytes().first().is_some_and(|&b| !boundary(b)) {
                    return false;
                }
                hint != "token" || text[..i].ends_with(['-', '_']) || rest.trim_start().starts_with(['=', ':'])
            })
        },
    )
}

fn scalar(provider: Provider, key: &str) -> bool {
    match provider {
        Provider::Claude => matches!(
            key,
            "model"
                | "effortLevel"
                | "alwaysThinkingEnabled"
                | "outputStyle"
                | "language"
                | "verbose"
                | "cleanupPeriodDays"
                | "spinnerTipsEnabled"
                | "showTurnDuration"
                | "includeCoAuthoredBy"
                | "respectGitignore"
                | "autoUpdatesChannel"
        ),
        Provider::Codex => matches!(
            key,
            "model"
                | "model_reasoning_effort"
                | "model_reasoning_summary"
                | "model_verbosity"
                | "model_context_window"
                | "model_auto_compact_token_limit"
                | "review_model"
                | "personality"
                | "approval_policy"
                | "sandbox_mode"
                | "web_search"
                | "service_tier"
                | "hide_agent_reasoning"
                | "show_raw_agent_reasoning"
                | "check_for_update_on_startup"
                | "suppress_unstable_features_warning"
        ),
    }
}

fn hook_event(provider: Provider, event: &str) -> bool {
    match event {
        "PreToolUse" | "PostToolUse" | "PermissionRequest" | "PreCompact" | "PostCompact" | "SessionStart" | "SessionEnd"
        | "UserPromptSubmit" | "SubagentStart" | "SubagentStop" | "Stop" => true,
        "PreModelRequest" | "PostModelRequest" | "Interrupt" => provider == Provider::Codex,
        "PostToolUseFailure"
        | "Notification"
        | "WorktreeCreate"
        | "WorktreeRemove"
        | "TeammateIdle"
        | "TaskCreated"
        | "TaskCompleted"
        | "StopFailure"
        | "PermissionDenied"
        | "ConfigChange"
        | "InstructionsLoaded"
        | "Elicitation"
        | "ElicitationResult"
        | "CwdChanged"
        | "FileChanged"
        | "PostToolBatch"
        | "PreModelSwitch"
        | "PostModelSwitch"
        | "UserPromptExpansion"
        | "PreSkillShellCommand" => provider == Provider::Claude,
        _ => false,
    }
}

fn command(provider: Provider, value: &Value, status: bool) -> bool {
    value.get("type").and_then(Value::as_str) == Some("command")
        && value.get("command").is_some_and(Value::is_string)
        && value.as_object().is_some_and(|m| {
            m.iter().all(|(k, v)| match k.as_str() {
                "command" | "statusMessage" | "type" => v.as_str().is_some_and(portable),
                "if" if provider == Provider::Claude => v.as_str().is_some_and(portable),
                "padding" if status => v.is_number(),
                "timeout" => v.is_number(),
                "async" => v.is_boolean(),
                _ => false,
            })
        })
}

fn granular(v: &Value) -> bool {
    let required = ["sandbox_approval", "rules", "mcp_elicitations"];
    v.as_object().is_some_and(|m| m.len() == 1)
        && v.get("granular").and_then(Value::as_object).is_some_and(|m| {
            required.iter().all(|k| m.contains_key(*k))
                && m.iter().all(|(k, v)| {
                    v.is_boolean() && (required.contains(&k.as_str()) || matches!(k.as_str(), "skill_approval" | "request_permissions"))
                })
        })
}

#[cfg(any(test, target_os = "linux"))]
fn digest(value: &Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string()))
}

fn marker_key(data: &Path) -> io::Result<Vec<u8>> {
    // All observers share the native singleton. Never send this key
    // with the projection or fall back to a public digest on failure.
    use crate::secret::{random_hex, read_private, write_private_synced};
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = data.join("template-marker.key");
    if let Some(key) = read_private(&path, 64)? {
        return if key.len() == 64 && key.iter().all(u8::is_ascii_hexdigit) {
            Ok(key)
        } else {
            Err(io::Error::other("invalid template key"))
        };
    }
    let key = random_hex(32).into_bytes();
    write_private_synced(&path, &key)?;
    Ok(key)
}

impl Paths<'_> {
    fn source(&self, value: &Value) -> String {
        crate::secret::hmac_hex(self.key, value.to_string().as_bytes())
    }

    fn skipped(&self, value: &Value) -> Value {
        json!({"skip":self.source(value)})
    }
}

fn is_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

// A portable entry can later become a skip. Its keyed source identity
// must match across that transition, independently of its guest hash.
fn visible(value: &Value) -> Option<&Value> {
    let m = value.as_object()?;
    (m.len() == 2 && m.get("source")?.as_str().is_some_and(is_digest)).then(|| m.get("value")).flatten()
}

fn marker(value: &Value) -> Option<&str> {
    let m = value.as_object()?;
    let hash = m.get("skip")?.as_str()?;
    (m.len() == 1 && is_digest(hash)).then_some(hash)
}

// Scalars identify themselves by field name. Lists have no stable
// positions, so carry the source hash for skips and translated values.
fn project(provider: Provider, value: &mut Value, paths: &Paths<'_>, skips: &mut Skips) -> Result<(), ()> {
    let checking = paths.key.is_empty();
    let mut skip = |reason: &str| {
        skips.insert(format!("{} {reason}", provider.as_str()));
        Value::Null
    };
    let map = value.as_object_mut().ok_or(())?;
    for (key, mut v) in std::mem::take(map) {
        match (provider, key.as_str()) {
            (_, "hooks") => {
                let events = v.as_object_mut().ok_or(())?;
                for (event, mut rules) in std::mem::take(events) {
                    if !hook_event(provider, &event) {
                        skip(if event == "state" { "local trust" } else { "unsupported hooks" });
                        continue;
                    }
                    for rule in rules.as_array_mut().ok_or(())? {
                        let valid = rule.as_object().is_some_and(|m| {
                            m.iter().all(|(k, v)| match k.as_str() {
                                "matcher" => v.as_str().is_some_and(portable),
                                "hooks" => v.is_array(),
                                _ => false,
                            })
                        });
                        let matcher = rule["matcher"].clone();
                        if !valid || !rule["hooks"].is_array() {
                            skip("nonportable hooks");
                            let entries: Vec<_> =
                                rule["hooks"].as_array().into_iter().flatten().map(|h| paths.skipped(&json!([matcher, h]))).collect();
                            *rule = json!({"hooks":entries});
                            continue;
                        }
                        for handler in rule["hooks"].as_array_mut().ok_or(())? {
                            if checking && (marker(handler).is_some() || visible(handler).is_some_and(|v| command(provider, v, false))) {
                                continue;
                            }
                            let identity = json!([matcher, handler]);
                            if !command(provider, handler, false) {
                                skip("nonportable hooks");
                                *handler = paths.skipped(&identity);
                            } else if !checking {
                                *handler = json!({"source":paths.source(&identity),"value":handler});
                            }
                        }
                    }
                    events.insert(event, rules);
                }
                if events.is_empty() {
                    continue;
                }
            }
            (Provider::Codex, "windows" | "windows_sandbox") => {
                skip("Windows sandbox");
                continue;
            }
            (Provider::Claude, "statusLine") => {
                if !command(provider, &v, true) {
                    v = skip("nonportable commands");
                }
            }
            (Provider::Codex, "notify") => {
                if !v.as_array().is_some_and(|a| a.iter().all(|s| s.as_str().is_some_and(portable))) {
                    v = skip("nonportable commands");
                }
            }
            (Provider::Claude, "plansDirectory") | (Provider::Codex, "log_dir") => {
                v = v.as_str().and_then(|s| paths.map(s)).map(Value::String).unwrap_or_else(|| skip("unmapped paths"));
            }
            (Provider::Claude, "permissions" | "attribution") | (Provider::Codex, "sandbox_workspace_write") => {
                let entries = v.as_object_mut().ok_or(())?;
                for (field, mut entry) in std::mem::take(entries) {
                    match (key.as_str(), field.as_str()) {
                        ("permissions", "additionalDirectories") | ("sandbox_workspace_write", "writable_roots") => {
                            for dir in entry.as_array_mut().ok_or(())? {
                                if checking && marker(dir).is_some() {
                                    continue;
                                }
                                if checking
                                    && dir.as_object().is_some_and(|m| m.len() == 2)
                                    && dir["source"].as_str().is_some_and(is_digest)
                                    && dir["path"].as_str().is_some_and(|s| paths.map(s).as_deref() == Some(s))
                                {
                                    continue;
                                }
                                *dir = match dir.as_str().and_then(|s| paths.map(s)) {
                                    Some(path) if checking && *dir == path => Value::String(path),
                                    Some(path) => json!({"source":paths.source(dir),"path":path}),
                                    None => {
                                        skip("unmapped paths");
                                        paths.skipped(dir)
                                    }
                                };
                            }
                        }
                        ("permissions", "allow" | "ask" | "deny") => {
                            for rule in entry.as_array_mut().ok_or(())? {
                                let allowed =
                                    |v: &Value| v.as_str().is_some_and(|s| if field == "deny" { !host_path(s) } else { portable(s) });
                                if checking && (marker(rule).is_some() || visible(rule).is_some_and(allowed)) {
                                    continue;
                                }
                                if !allowed(rule) {
                                    skip("nonportable rules");
                                    *rule = paths.skipped(rule);
                                } else if !checking {
                                    *rule = json!({"source":paths.source(rule),"value":rule});
                                }
                            }
                        }
                        ("permissions", "defaultMode") | ("attribution", "commit" | "pr") => {
                            if !entry.as_str().is_some_and(portable) {
                                entry = skip("local or unsupported options");
                            }
                        }
                        ("sandbox_workspace_write", "network_access" | "exclude_tmpdir_env_var" | "exclude_slash_tmp")
                            if entry.is_boolean() => {}
                        _ => {
                            skip("local or unsupported options");
                            continue;
                        }
                    }
                    entries.insert(field, entry);
                }
                if entries.is_empty() {
                    continue;
                }
            }
            (Provider::Codex, "approval_policy") if granular(&v) => (),
            _ if scalar(provider, &key) => {
                if !(v.is_boolean() || v.is_number() || v.as_str().is_some_and(portable)) {
                    v = skip("local or unsupported options");
                }
            }
            _ => {
                skip("local or unsupported options");
                continue;
            }
        }
        map.insert(key, v);
    }
    Ok(())
}

/// A fixed budget keeps even a large accounts tree inside a control reply.
/// The host checks both the prefix and account name before showing either.
#[derive(Clone, Default, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Report {
    pub pending: Vec<String>,
    pub more: u32,
    pub failures: Vec<String>,
    pub failed_more: u32,
    pub failed: bool,
    pub busy: bool,
    #[serde(default)]
    pub account_busy: bool,
    #[serde(default)]
    pub previous_job: bool,
    #[serde(default)]
    pub rebuilt: bool,
}

impl Report {
    const LIMIT: usize = 24;
    pub fn sanitize(mut self) -> Self {
        for (names, more) in [(&mut self.pending, &mut self.more), (&mut self.failures, &mut self.failed_more)] {
            let mut shown = 0;
            names.retain(|key| {
                let safe = shown < Self::LIMIT
                    && key.split_once('/').is_some_and(|(provider, name)| {
                        matches!(provider, "claude" | "codex")
                            && accounts::validate_name(name).is_ok()
                            && !name.chars().any(
                                |c| matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'),
                            )
                    });
                if safe {
                    shown += 1;
                } else {
                    *more = more.saturating_add(1);
                }
                safe
            });
        }
        self.failed |= !self.failures.is_empty() || self.failed_more != 0;
        self
    }

    pub fn waiting(&self) -> bool {
        self.busy || self.account_busy || (!self.previous_job && (!self.pending.is_empty() || self.more != 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn only_explicit_folders_translate_and_opaque_hooks_are_atomic() {
        let paths = Paths { key: b"test", accounts: "C:\\People", library: Some("D:/library") };
        let mut skips = Skips::default();
        let mut claude = json!({
            "model":"sonnet","env":{"ANTHROPIC_AUTH_TOKEN":"private"},
            "apiKeyHelper":"private", "plansDirectory":"D:/library/notes",
            "permissions":{"additionalDirectories":["c:/People/anthropic/one","D:/private","C:/People/../private","C:/People2"]},
            "hooks":{"PreToolUse":[
                {"hooks":[{"type":"command","command":"echo 'hello world'"}]},
                {"hooks":[{"type":"command","command":"PwSh ./private"}]},
                {"hooks":[{"type":"command","command":"helper.EXE private"}]},
                {"hooks":[{"type":"command","command":"echo C:/People/private"}]},
                {"hooks":[{"type":"http","headers":{"Authorization":"private"}}]}
            ]}
        });
        project(Provider::Claude, &mut claude, &paths, &mut skips).unwrap();
        let dirs = claude["permissions"]["additionalDirectories"].as_array().unwrap();
        assert_eq!(dirs[0]["path"], "@luna/accounts/anthropic/one");
        assert!(dirs[1..].iter().all(|v| marker(v).is_some()));
        assert_eq!(claude["plansDirectory"], "@luna/library/notes");
        assert_eq!(claude["hooks"]["PreToolUse"][0]["hooks"][0]["value"], json!({"type":"command","command":"echo 'hello world'"}));
        let mut codex = parse(
            Provider::Codex,
            r#"
            model = "good" # private
            notify = ["powershell","private"]
            [sandbox_workspace_write]
            writable_roots = ['D:\library\skills','Z:\private','/srv']
            [windows]
            sandbox = "private"
            [hooks.state]
            private = true
            [projects.private]
            trust_level = "trusted"
            [model_providers.custom]
            experimental_bearer_token = "private"
        "#,
        )
        .unwrap();
        project(Provider::Codex, &mut codex, &paths, &mut skips).unwrap();
        let roots = codex["sandbox_workspace_write"]["writable_roots"].as_array().unwrap();
        assert_eq!(roots[0]["path"], "@luna/library/skills");
        assert!(roots[1..].iter().all(|v| marker(v).is_some()));
        assert!(Templates { claude: Some(claude.clone()), codex: Some(codex.clone()) }.valid());
        assert!(!format!("{claude}{codex}{skips:?}").contains("private"));
        assert!(skips.contains("codex Windows sandbox") && skips.contains("claude nonportable hooks"));
    }

    #[test]
    fn project_variables_with_and_without_quotes_are_relative_to_the_project() {
        for prefix in ["$CLAUDE_PROJECT_DIR", "${CLAUDE_PROJECT_DIR}", "\"$CLAUDE_PROJECT_DIR\"", "\"${CLAUDE_PROJECT_DIR}\""] {
            let cmd = format!("{prefix}/.claude/hooks/x.sh");
            assert!(portable(&cmd), "{cmd}");
            assert!(!portable(&format!("{cmd} \"/home/alice\"")));
        }
    }

    #[test]
    fn private_source_markers_are_stable_only_on_one_host() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let project_on = |data: &Path| {
            let key = marker_key(data).unwrap();
            let paths = Paths { key: &key, accounts: "D:/alice", library: None };
            let mut doc = json!({"permissions":{"additionalDirectories":["D:/alice/x","D:/hidden"]}});
            project(Provider::Claude, &mut doc, &paths, &mut Skips::new()).unwrap();
            assert!(!doc.to_string().contains(std::str::from_utf8(&key).unwrap()));
            doc["permissions"]["additionalDirectories"].clone()
        };
        let a = project_on(root.path());
        assert_eq!(a, project_on(root.path()));
        let b = project_on(other.path());
        assert_ne!(a[1]["skip"], b[1]["skip"]);
        assert_ne!(a[0]["source"], b[0]["source"]);
        assert_ne!(a[0]["source"], digest(&json!("D:/alice/x")));
        assert_ne!(a[1]["skip"], digest(&json!("D:/hidden")));
        fs::write(root.path().join("template-marker.key"), "short").unwrap();
        assert!(marker_key(root.path()).is_err());
    }

    #[test]
    fn unchanged_parent_only_rechecks_held_identity_size_time_and_links() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("openai/parent");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        fs::write(&path, "model='first'").unwrap();
        let mut cache = None;
        let mut load = || {
            let mut count = 0;
            let doc = read_cached(Provider::Codex, &mut cache, || {
                count += 1;
                parent(root.path(), Provider::Codex, "parent")
            });
            (doc, count)
        };
        assert_eq!(load().0.unwrap().unwrap()["model"], "first");
        assert_eq!(load().1, 1);
        fs::write(&path, "model='other'").unwrap();
        fs::OpenOptions::new().write(true).open(&path).unwrap().set_modified(std::time::SystemTime::UNIX_EPOCH).unwrap();
        assert_eq!(load().0.unwrap().unwrap()["model"], "other");
        assert_eq!(load().1, 1);
        fs::write(&path, "model='second'").unwrap();
        assert_eq!(load().0.unwrap().unwrap()["model"], "second");
        fs::hard_link(&path, dir.join("alias")).unwrap();
        assert!(load().0.is_err());
    }

    #[test]
    fn bad_parent_skips_only_that_provider() {
        let root = tempfile::tempdir().unwrap();
        let mut s = Settings { accounts_root: Some(root.path().to_str().unwrap().into()), ..Settings::default() };
        s.settings_parents.codex = Some("parent".into());
        let (templates, skipped) = Templates::read(&s);
        assert!(templates.codex.is_none() && skipped.contains("codex missing parent"));
        let account = root.path().join("openai/parent");
        fs::create_dir_all(&account).unwrap();
        let file = account.join("config.toml");
        let good = root.path().join("anthropic/parent");
        fs::create_dir_all(&good).unwrap();
        fs::write(good.join("settings.json"), r#"{"model":"good"}"#).unwrap();
        s.settings_parents.claude = Some("parent".into());
        fs::write(&file, "[").unwrap();
        let (t, skips) = Templates::read(&s);
        assert!(t.codex.is_none() && t.claude.is_some() && skips.contains("codex unreadable or invalid parent"));
        fs::write(&file, "model='one'").unwrap();
        assert_eq!(Templates::read(&s).0.codex.unwrap()["model"], "one");
        fs::hard_link(&file, account.join("alias")).unwrap();
        let (t, skips) = Templates::read(&s);
        assert!(t.codex.is_none() && t.claude.is_some() && skips.contains("codex unreadable or invalid parent"));
        s.settings_parents.codex = Some("..".into());
        let (t, skips) = Templates::read(&s);
        assert!(t.codex.is_none() && t.claude.is_some() && skips.contains("codex unreadable or invalid parent"));
    }

    #[test]
    fn guest_refuses_unprojected_paths_and_local_keys_even_with_a_matching_hash() {
        for value in [
            json!({"log_dir":"@luna/library/../private"}),
            json!({"projects":{"x":{"trust_level":"trusted"}}}),
            json!({"hooks":{"state":{"trick":1}}}),
            json!({"mcp_servers":{"x":{}}}),
        ] {
            assert!(!Templates { claude: None, codex: Some(value) }.valid());
        }
    }

    #[test]
    fn labels_are_bounded_and_redacted_without_refusing_status() {
        for name in [
            "codex/a/b",
            "other/me",
            "claude/a\nb",
            "claude/\u{202e}",
            "codex/a\u{2028}",
            "codex/\u{061c}",
            "codex/\u{200e}",
            "codex/\u{200f}",
        ] {
            let r =
                Report { pending: vec![name.into()], failures: vec!["claude/work".into(), name.into()], ..Default::default() }.sanitize();
            assert!(r.waiting() && r.pending.is_empty() && r.more == 1);
            assert!(r.failed && r.failures == ["claude/work"] && r.failed_more == 1);
        }
        let r = Report { pending: vec!["claude/work".into(); Report::LIMIT + 1], ..Default::default() }.sanitize();
        assert_eq!((r.pending.len(), r.more), (Report::LIMIT, 1));
    }

    #[test]
    fn truncate_and_torn_toml_never_publish_deletions() {
        let mut reads = ["", "[", "model='part'", "model='done'", "model='done'"].into_iter();
        let value = stable_parent(Provider::Codex, || Ok(reads.next().map(String::from))).unwrap().unwrap();
        assert_eq!(value["model"], "done");
        assert!(stable_parent(Provider::Codex, || Ok(Some("  ".into()))).is_err());
    }

    #[test]
    fn list_entries_and_handlers_are_independent_and_denies_are_policy() {
        let paths = Paths { key: b"test", accounts: "C:/root", library: None };
        let mut doc = json!({
            "permissions":{"allow":["WebFetch(domain:https://example.org)","Bash(task-run)","Bash(disk-check)","Read(//e/LLM/a)"],
                "ask":["Bash(/home/user/x)","Edit(./x)"], "deny":["Read(.secret)","Read(.token)","Edit(//e/LLM/project)", "Read(.password)"]},
            "statusLine":{"type":"command","command":"echo token count"},
            "hooks":{"Stop":[{"matcher":"a","hooks":[{"type":"command","command":"echo https://example.org/ok"},
                {"type":"command","command":"pwsh ./bad"}, {"type":"command","command":"sh /c/Users/alice/cmd"}]}],
                "Interrupt":[]},
            "attribution":{"commit":"custom","pr":""}
        });
        project(Provider::Claude, &mut doc, &paths, &mut Skips::new()).unwrap();
        assert!(Templates { claude: Some(doc.clone()), codex: None }.valid());
        for field in ["allow", "ask", "deny"] {
            for rule in doc["permissions"][field].as_array_mut().unwrap() {
                if let Some(v) = visible(rule) {
                    *rule = v.clone();
                }
            }
        }
        assert_eq!(
            doc["permissions"]["allow"],
            json!(["WebFetch(domain:https://example.org)", "Bash(task-run)", "Bash(disk-check)", paths.skipped(&json!("Read(//e/LLM/a)"))])
        );
        assert_eq!(doc["permissions"]["ask"], json!([paths.skipped(&json!("Bash(/home/user/x)")), "Edit(./x)"]));
        assert_eq!(
            doc["permissions"]["deny"],
            json!(["Read(.secret)", "Read(.token)", paths.skipped(&json!("Edit(//e/LLM/project)")), "Read(.password)"])
        );
        let handlers = doc["hooks"]["Stop"][0]["hooks"].as_array().unwrap();
        assert_eq!(handlers[0]["value"], json!({"type":"command","command":"echo https://example.org/ok"}));
        assert!(handlers[1..].iter().all(|v| marker(v).is_some()));
        assert!(doc["hooks"].get("Interrupt").is_none());
        assert_eq!(doc["attribution"]["commit"], "custom");
        assert_eq!(doc["statusLine"]["command"], "echo token count");
        let mut codex = json!({"hooks":{"Interrupt":[{"hooks":[{"type":"command","command":"ok"}]}],"Notification":[]}});
        project(Provider::Codex, &mut codex, &paths, &mut Skips::new()).unwrap();
        assert_eq!(codex["hooks"]["Interrupt"][0]["hooks"][0]["value"]["command"], "ok");
        assert!(codex["hooks"].get("Notification").is_none());
    }

    #[test]
    fn unmapped_absolute_folders_and_command_arguments_do_not_travel() {
        let paths = Paths { key: b"test", accounts: "C:/root", library: None };
        for path in ["//e/LLM/x", "/c/Users/person", "/home/name/x", "D:/work", r"D:\work"] {
            let mut claude = json!({"plansDirectory":path,"permissions":{"additionalDirectories":[path]},
                "statusLine":{"type":"command","command":format!("exec '{path}'")}});
            let mut codex = json!({"log_dir":path,"sandbox_workspace_write":{"writable_roots":[path]},"notify":["sh",path]});
            for (p, v) in [(Provider::Claude, &mut claude), (Provider::Codex, &mut codex)] {
                project(p, v, &paths, &mut Skips::new()).unwrap();
            }
            assert_eq!(
                claude,
                json!({"plansDirectory":null,"permissions":{"additionalDirectories":[paths.skipped(&json!(path))]},"statusLine":null})
            );
            assert_eq!(
                codex,
                json!({"log_dir":null,"sandbox_workspace_write":{"writable_roots":[paths.skipped(&json!(path))]},"notify":null})
            );
        }
    }
}

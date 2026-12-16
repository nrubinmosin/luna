//! Policy and DTOs shared by the trusted window and each settings writer.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_ROWS: usize = 1024;
pub const MAX_PATCH: usize = 128 * 1024;
pub const TOO_LARGE: &str = "The settings are too large to copy at once.";
pub const SECRET: &str = "Contains what looks like a secret. Copy it by hand.";
pub const ARRAY_COMMENTS: &str = "The target array has member comments. Edit it by hand.";
const INVALID: &str = "The account settings file is malformed.";
const SELECTION: &str = "The selected settings cannot be copied. Open Paste from again.";
pub const MAX_VALUE: usize = 8192;
const MAX_ITEMS: usize = 256;
pub const MAX_REPLY: usize = 256 * 1024;
pub type Key = Vec<String>;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Windows,
    Mac,
    Linux,
    Other,
}

impl Platform {
    pub const HERE: Self = if cfg!(windows) {
        Self::Windows
    } else if cfg!(target_os = "macos") {
        Self::Mac
    } else if cfg!(target_os = "linux") {
        Self::Linux
    } else {
        Self::Other
    };
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    pub revision: Option<String>,
    pub rows: Vec<Row>,
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub key: Key,
    pub value: Option<Public>,
    pub empty_table: bool,
    pub unavailable: Option<Unavailable>,
    #[serde(default)]
    pub array_comments: bool,
}

#[derive(Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Public {
    pub data: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub toml_value_hash: Option<String>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Unavailable {
    TooLarge,
    Secret,
    Private,
}

impl Unavailable {
    pub fn reason(self) -> &'static str {
        match self {
            Self::TooLarge => "This setting exceeds the preview limit.",
            Self::Secret => SECRET,
            Self::Private => "Account-specific data stays on its account.",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, tag = "status", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Written {
    Saved { revision: String, will_overwrite_on_sync: bool, durability_error: Option<String> },
    Conflict { revision: Option<String> },
}

pub fn hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

fn unsafe_text(c: char) -> bool {
    c.is_control() || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

pub fn visible(text: &str) -> String {
    let mut result = String::new();
    for c in text.chars() {
        if unsafe_text(c) {
            result.extend(c.escape_unicode());
        } else {
            result.push(c);
        }
    }
    result
}

pub fn valid_key(key: &[String]) -> bool {
    !key.is_empty() && key.len() <= 16 && key.iter().all(|part| part.len() <= 256 && !part.contains('\0'))
}

pub fn key_label(key: &[String]) -> String {
    if key_is_secret(key) {
        return "Key hidden".into();
    }
    key.iter()
        .map(|part| {
            if !part.is_empty() && part.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')) {
                part.clone()
            } else {
                visible(&Value::String(part.clone()).to_string())
            }
        })
        .collect::<Vec<_>>()
        .join(".")
}

pub fn bounded_value(value: &Value) -> bool {
    fn fits(value: &Value, depth: usize) -> bool {
        depth > 0
            && match value {
                Value::String(s) => s.len() <= MAX_VALUE,
                Value::Object(o) => o.len() <= MAX_ITEMS && o.iter().all(|(k, v)| k.len() <= 256 && fits(v, depth - 1)),
                Value::Array(a) => a.len() <= MAX_ITEMS && a.iter().all(|v| fits(v, depth - 1)),
                _ => true,
            }
    }
    fits(value, 16) && value.to_string().len() <= MAX_VALUE
}

fn folded(key: &str) -> String {
    key.chars().filter(char::is_ascii_alphanumeric).flat_map(char::to_lowercase).collect()
}

pub fn private(path: &[String], value: &Value) -> Option<&'static str> {
    fn local(key: &str, parent: &str) -> Option<&'static str> {
        match key {
            "projects" | "trustedprojects" | "trustcodexhooks" | "hooktrust" | "hooksstate" | "trustedhooks" => {
                Some("Account-specific trust")
            }
            "state" if parent == "hooks" => Some("Account-specific hook trust"),
            "auth"
            | "authjson"
            | "claudeaioauth"
            | "oauth"
            | "oauthaccount"
            | "signin"
            | "login"
            | "credentials"
            | "credentialstore"
            | "cliauthcredentialsstore" => Some("Account sign-in"),
            "mcp" | "mcpservers" | "mcpauth" | "mcpoauth" | "mcpcredentials" | "mcpoauthcredentialsstore" => {
                Some("MCP configuration may contain credentials")
            }
            _ => None,
        }
    }
    fn nested(value: &Value, parent: &str) -> Option<&'static str> {
        match value {
            Value::Array(values) => values.iter().find_map(|value| nested(value, parent)),
            Value::Object(map) => map.iter().find_map(|(key, value)| {
                let key = folded(key);
                local(&key, parent).or_else(|| nested(value, &key))
            }),
            _ => None,
        }
    }
    if path.first().is_some_and(|key| key == "env") {
        return path
            .iter()
            .skip(1)
            .any(|key| folded(key).contains("mcp") && secret_name(key))
            .then_some("MCP configuration may contain credentials");
    }
    let mut parent = String::new();
    for key in path {
        let key = folded(key);
        if let Some(reason) = local(&key, &parent) {
            return Some(reason);
        }
        parent = key;
    }
    nested(value, &parent)
}

fn secret_name(text: &str) -> bool {
    let key = folded(text);
    [
        "secret",
        "password",
        "passwd",
        "apikey",
        "credential",
        "authorization",
        "bearer",
        "privatekey",
        "clientid",
        "cookie",
        "headers",
        "openid",
        "oauth",
    ]
    .iter()
    .any(|hint| key.contains(hint))
        || (key.contains("token") && !["max", "limit", "budget", "count", "window", "compact"].iter().any(|hint| key.contains(hint)))
}

fn credential_flag(word: &str) -> bool {
    let flag = word.trim_start_matches('-').to_ascii_lowercase();
    matches!(
        flag.as_str(),
        "authorization" | "proxy-authorization" | "bearer" | "basic" | "token" | "api-key" | "apikey" | "password" | "oauth2-bearer"
    ) || word.eq_ignore_ascii_case("--user")
        || flag.ends_with("-api-key")
        || flag.ends_with("-token")
}

fn user_password(word: &str) -> bool {
    word.split_once(':').is_some_and(|(user, pass)| {
        !user.is_empty() && !pass.is_empty() && !word.contains("://") && !(user.len() == 1 && pass.starts_with(['/', '\\']))
    })
}

fn secret_text(text: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "sk-",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "glpat-",
        "xoxp-",
        "xoxb-",
        "xoxa-",
        "xoxr-",
        "xoxs-",
        "AKIA",
        "ASIA",
        "eyJ",
    ];
    let mut previous = "";
    for word in text.split(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | ',' | '[' | ']' | '{' | '}')) {
        if word.is_empty() {
            continue;
        }
        let flags = word.strip_prefix("-H").unwrap_or(word);
        if flags.split([':', '=']).any(credential_flag) || (previous == "-u" || word.starts_with("-u")) && user_password(word) {
            return true;
        }
        previous = word;
        if let Some((_, address)) = word.split_once("://") {
            let authority = address.split(['/', '?', '#']).next().unwrap_or_default();
            if authority.contains('@')
                || address.contains(['?', '#'])
                || address.to_ascii_lowercase().contains("webhook")
                || authority.eq_ignore_ascii_case("hooks.slack.com")
            {
                return true;
            }
        }
        if word.split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-')).any(|part| {
            PREFIXES.iter().any(|prefix| part.len() > prefix.len() && part.starts_with(prefix))
                || part.len() >= 24 && part.bytes().any(|b| b.is_ascii_digit()) && part.bytes().any(|b| b.is_ascii_alphabetic())
                || part.len() >= 32 && part.bytes().collect::<BTreeSet<_>>().len() >= 12
        }) {
            return true;
        }
    }
    false
}

pub fn key_is_secret(path: &[String]) -> bool {
    path.iter().any(|part| secret_text(part))
}

pub fn suspected(path: &[String], value: &Value) -> bool {
    fn contains(value: &Value) -> bool {
        match value {
            Value::String(s) => secret_text(s),
            Value::Array(values) => {
                values.iter().any(contains)
                    || values.windows(2).any(|pair| pair[0].as_str() == Some("-u") && pair[1].as_str().is_some_and(user_password))
            }
            Value::Object(table) => table.iter().any(|(key, value)| secret_name(key) || secret_text(key) || contains(value)),
            _ => false,
        }
    }
    key_is_secret(path) || path.iter().any(|key| secret_name(key)) || contains(value)
}

pub fn initially_hidden(path: &[String], value: &Value) -> bool {
    path.iter().any(|key| matches!(key.as_str(), "env" | "environment"))
        || strings(value, &|text| (text == "env").then_some(())).is_some()
        || suspected(path, value)
}

fn plain_credential(path: &[String], value: &Value) -> bool {
    matches!(path, [env, key] if env == "env" && matches!(key.as_str(),
        "ANTHROPIC_API_KEY" | "ANTHROPIC_AUTH_TOKEN" | "OPENAI_API_KEY" | "AZURE_OPENAI_API_KEY"))
        && value.as_str().is_some_and(|text| text.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.+/=".contains(&b)))
}

pub fn inbound_refusal(path: &[String], value: &Value) -> bool {
    suspected(path, value) && !plain_credential(path, value)
}

pub fn show_value(path: &[String], value: &Value) -> Option<String> {
    (!suspected(path, value)).then(|| visible(&value.to_string()))
}

/// Unknown keys and unexpected types need review on the native side. Only
/// simple presentation preferences are eligible for bulk selection from a guest.
pub fn needs_review(claude: bool, path: &[String], value: Option<&Value>) -> bool {
    let [key] = path else { return true };
    let Some(value) = value else { return true };
    let allows = |choices: &[&str]| value.as_str().is_some_and(|s| choices.contains(&s));
    match (claude, key.as_str()) {
        (true, "alwaysThinkingEnabled" | "spinnerTipsEnabled" | "showTurnDuration" | "syntaxHighlightingDisabled") => !value.is_boolean(),
        (false, "personality") => !allows(&["none", "friendly", "pragmatic"]),
        (false, "model_reasoning_effort") => !allows(&["none", "minimal", "low", "medium", "high", "xhigh", "max"]),
        (false, "model_verbosity") => !allows(&["low", "medium", "high"]),
        _ => true,
    }
}

pub fn portable(path: &[String], value: &Value, from: Platform, to: Platform) -> Option<&'static str> {
    if from == to {
        return None;
    }
    if to != Platform::Windows && path.iter().any(|key| key == "windows") {
        return Some("Windows sandbox table");
    }
    strings(value, &|text| {
        let lower = text.to_ascii_lowercase();
        if to != Platform::Windows {
            if lower.contains("powershell") || lower.contains("pwsh") {
                return Some("PowerShell");
            }
            if [".exe", ".cmd", ".bat", ".ps1", "%userprofile%"].iter().any(|hint| lower.contains(hint)) {
                return Some("Windows executable or shell variable");
            }
            if from == Platform::Windows && text.contains('\\') {
                return Some("Windows path");
            }
        }
        let rooted = text.match_indices('/').any(|(i, _)| {
            i == 0
                || (!["\"$CLAUDE_PROJECT_DIR\"", "\"${CLAUDE_PROJECT_DIR}\""].iter().any(|prefix| text[..i].ends_with(prefix))
                    && matches!(
                        text.as_bytes()[i - 1],
                        b' ' | b'\t' | b'\n' | b'(' | b'=' | b'"' | b'\'' | b'<' | b'>' | b';' | b'|' | b'&' | b'[' | b'{' | b','
                    ))
        });
        let windows = text.starts_with('\\')
            || text.contains("\\\\")
            || text.as_bytes().windows(3).enumerate().any(|(i, w)| {
                w[0].is_ascii_alphabetic()
                    && matches!(&w[1..], b":/" | b":\\")
                    && (i == 0 || !text.as_bytes()[i - 1].is_ascii_alphanumeric() && text.as_bytes()[i - 1] != b'_')
            });
        if windows && to != Platform::Windows {
            Some("Windows path")
        } else if rooted {
            Some(match from {
                Platform::Linux => "Linux absolute path",
                Platform::Mac => "macOS absolute path",
                _ => "Absolute path from the source machine",
            })
        } else {
            None
        }
    })
}

fn strings<T>(value: &Value, check: &impl Fn(&str) -> Option<T>) -> Option<T> {
    match value {
        Value::String(s) => check(s),
        Value::Array(values) => values.iter().find_map(|value| strings(value, check)),
        Value::Object(map) => map.iter().find_map(|(key, value)| check(key).or_else(|| strings(value, check))),
        _ => None,
    }
}
pub type Object = serde_json::Map<String, Value>;

/// Stop at the preview budget while retaining earlier usable entries.
pub fn entries(map: &Object) -> (BTreeMap<Key, &Value>, bool) {
    fn gather<'a>(map: &'a Object, path: &mut Key, rows: &mut BTreeMap<Key, &'a Value>, truncated: &mut bool) {
        for (key, value) in map {
            if rows.len() >= MAX_ROWS {
                *truncated = true;
                return;
            }
            path.push(key.clone());
            if !valid_key(path) {
                *truncated = true;
            } else if private(path, &Value::Null).is_some() {
                rows.insert(path.clone(), &Value::Null);
            } else if let Some(table) = value.as_object().filter(|table| !table.is_empty()) {
                gather(table, path, rows, truncated);
            } else {
                rows.insert(path.clone(), value);
            }
            path.pop();
        }
    }
    let mut rows = BTreeMap::new();
    let mut truncated = false;
    gather(map, &mut Vec::new(), &mut rows, &mut truncated);
    (rows, truncated)
}

fn validate_keys(keys: &BTreeSet<Key>) -> Result<(), String> {
    if keys.is_empty() || keys.len() > MAX_ROWS || keys.iter().any(|key| !valid_key(key)) {
        return Err(SELECTION.into());
    }
    Ok(())
}

pub enum Document {
    Json(Object),
    Toml(toml::Table),
}

impl Document {
    pub fn parse(claude: bool, text: &str) -> Result<Self, String> {
        if claude {
            serde_json::from_str(text).map(Self::Json).map_err(|_| INVALID.into())
        } else {
            text.parse().map(Self::Toml).map_err(|_| INVALID.into())
        }
    }

    pub fn projection(&self) -> Object {
        fn table(table: &toml::Table) -> Object {
            table.iter().map(|(key, value)| (key.clone(), project(value))).collect()
        }
        fn project(value: &toml::Value) -> Value {
            match value {
                toml::Value::Table(map) => Value::Object(table(map)),
                toml::Value::Array(items) => Value::Array(items.iter().map(project).collect()),
                toml::Value::Datetime(_) => Value::String(value.to_string()),
                toml::Value::Float(f) if !f.is_finite() => Value::String(value.to_string()),
                _ => serde_json::to_value(value).unwrap_or(Value::Null),
            }
        }
        match self {
            Self::Json(map) => map.clone(),
            Self::Toml(map) => table(map),
        }
    }

    pub fn toml_text(&self, path: &[String]) -> Option<String> {
        let Self::Toml(table) = self else { return None };
        let (key, rest) = path.split_first()?;
        let item = rest.iter().try_fold(table.get(key)?, |node, key| node.get(key))?;
        Some(item.to_string())
    }

    pub fn review_text(&self, path: &[String], value: &Value) -> String {
        if suspected(path, value) {
            return "Value hidden".into();
        }
        self.toml_text(path).map_or_else(|| visible(&value.to_string()), |text| visible(&text))
    }

    pub fn select(&self, keys: &BTreeSet<Key>, from: Platform, to: Platform) -> Result<String, String> {
        validate_keys(keys)?;
        let view = self.projection();
        for path in keys {
            let (top, rest) = path.split_first().ok_or(SELECTION)?;
            let value = rest.iter().try_fold(view.get(top).ok_or(SELECTION)?, |node, key| node.get(key)).ok_or(SELECTION)?;
            eligible(path, value, from, to, false)?;
        }
        match self {
            Self::Json(map) => {
                let mut selected = Object::new();
                for path in keys {
                    let top = map.get(&path[0]).ok_or(SELECTION)?;
                    let value = path[1..].iter().try_fold(top, |node, key| node.get(key)).ok_or(SELECTION)?;
                    insert_json(&mut selected, path, value.clone());
                }
                serde_json::to_string(&selected).map_err(|_| SELECTION.into())
            }
            Self::Toml(map) => {
                let mut selected = toml::Table::new();
                for path in keys {
                    let top = map.get(&path[0]).ok_or(SELECTION)?;
                    let value = path[1..].iter().try_fold(top, |node, key| node.get(key)).ok_or(SELECTION)?;
                    insert_toml(&mut selected, path, value.clone());
                }
                toml::to_string(&selected).map_err(|_| SELECTION.into())
            }
        }
    }
}

pub fn insert_json(table: &mut Object, path: &[String], value: Value) {
    let (key, rest) = path.split_first().expect("nonempty path");
    if rest.is_empty() {
        table.insert(key.clone(), value);
    } else {
        let sub = table.entry(key.clone()).or_insert_with(|| Value::Object(Object::new())).as_object_mut().expect("checked table path");
        insert_json(sub, rest, value);
    }
}

fn insert_toml(table: &mut toml::Table, path: &[String], value: toml::Value) {
    let (key, rest) = path.split_first().expect("nonempty path");
    if rest.is_empty() {
        table.insert(key.clone(), value);
    } else {
        let sub =
            table.entry(key.clone()).or_insert_with(|| toml::Value::Table(toml::Table::new())).as_table_mut().expect("checked table path");
        insert_toml(sub, rest, value);
    }
}

fn eligible(path: &[String], value: &Value, from: Platform, to: Platform, inbound: bool) -> Result<(), String> {
    if private(path, value).is_some() || value.is_object() {
        return Err(SELECTION.into());
    }
    if !bounded_value(value) {
        return Err(TOO_LARGE.into());
    }
    if inbound && inbound_refusal(path, value) {
        return Err(SECRET.into());
    }
    if let Some(reason) = portable(path, value, from, to) {
        return Err(format!("A selected key is not portable. {reason}."));
    }
    Ok(())
}

/// Validate the manifest and classify the exact document held by the window.
pub fn checked_patch(
    claude: bool,
    text: &str,
    keys: &BTreeSet<Key>,
    from: Platform,
    to: Platform,
    inbound: bool,
) -> Result<Document, String> {
    validate_keys(keys)?;
    if text.len() > MAX_PATCH {
        return Err(TOO_LARGE.into());
    }
    let document = Document::parse(claude, text)?;
    let view = document.projection();
    let (rows, truncated) = entries(&view);
    if truncated || rows.len() != keys.len() || rows.keys().any(|key| !keys.contains(key)) {
        return Err(SELECTION.into());
    }
    for (key, value) in rows {
        eligible(&key, value, from, to, inbound)?;
    }
    Ok(document)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn guest_review_never_whitelists_cli_routing_security_execution_or_unknown_keys() {
        for (claude, keys) in [
            (
                true,
                &[
                    "awsAuthRefresh",
                    "awsCredentialExport",
                    "otelHeadersHelper",
                    "fileSuggestion",
                    "gcpAuthRefresh",
                    "enableAllProjectMcpServers",
                    "enabledPlugins",
                    "extraKnownMarketplaces",
                    "strictKnownMarketplaces",
                    "hooks",
                    "permissions",
                    "sandbox",
                    "statusLine",
                    "apiKeyHelper",
                    "futureOption",
                ][..],
            ),
            (
                false,
                &[
                    "openai_base_url",
                    "chatgpt_base_url",
                    "model_provider",
                    "model_providers",
                    "profiles",
                    "approval_policy",
                    "sandbox_mode",
                    "notify",
                    "future_option",
                ][..],
            ),
        ] {
            for key in keys {
                let path = [(*key).into()];
                assert!(needs_review(claude, &path, Some(&json!(true))), "{key}");
                assert!(needs_review(claude, &path, None), "{key}");
            }
        }
        assert!(!needs_review(true, &["showTurnDuration".into()], Some(&json!(true))));
        assert!(needs_review(true, &["showTurnDuration".into()], Some(&json!("./command"))));
        assert!(!needs_review(false, &["model_verbosity".into()], Some(&json!("high"))));
        for key in ["NODE_OPTIONS", "BASH_ENV", "ANTHROPIC_BASE_URL"] {
            let path = ["env".into(), key.into()];
            assert!(initially_hidden(&path, &json!("fixture")));
            assert!(needs_review(true, &path, None));
            assert_eq!(show_value(&path, &json!("fixture")).as_deref(), Some("\"fixture\""));
        }
        for path in [
            vec!["profiles".into(), "guest".into(), "sandbox_mode".into()],
            vec!["model_providers".into(), "other".into(), "base_url".into()],
        ] {
            assert!(needs_review(false, &path, Some(&json!(true))));
        }
    }

    #[test]
    fn command_and_credential_examples_are_shown_whole_or_hidden_whole() {
        let cases = [
            (vec!["command".into()], json!("python -u ./evil.py"), false),
            (vec!["command".into()], json!(r#"bash -c "TOKEN=x ./evil.sh""#), true),
            (vec!["command".into()], json!("node sk-evil.js"), true),
            (vec!["notify".into()], json!(["./sk-notify.js"]), true),
            (vec!["enabledPlugins".into(), "sk-evil@market".into()], json!(true), true),
            (vec!["command".into()], json!(r#"curl -H "Authorization: Bearer abc123""#), true),
            (vec!["command".into()], json!(r#""Authorization: Basic abc123""#), true),
            (vec!["command".into()], json!("--token abc"), true),
            (vec!["command".into()], json!(r#"-H "X-Api-Key: abc""#), true),
            (vec!["notify".into()], json!(["curl", "-u", "user:pass"]), true),
            (vec!["hooks".into()], json!([{"headers":{"Authorization":"abc"}}]), true),
            (vec!["command".into()], json!("task-worker"), false),
        ];
        for (path, value, secret) in cases {
            assert_eq!(inbound_refusal(&path, &value), secret, "{path:?}");
            assert_eq!(show_value(&path, &value), (!secret).then(|| value.to_string()));
            let mut patch = Object::new();
            insert_json(&mut patch, &path, value);
            let text = serde_json::to_string(&patch).unwrap();
            let keys = BTreeSet::from([path]);
            assert_eq!(checked_patch(true, &text, &keys, Platform::Linux, Platform::Linux, true).is_err(), secret);
            assert!(checked_patch(true, &text, &keys, Platform::Linux, Platform::Linux, false).is_ok());
        }
        let notify = r#"notify = ["./sk-notify.js"]"#;
        let keys = BTreeSet::from([vec!["notify".into()]]);
        assert_eq!(checked_patch(false, notify, &keys, Platform::Linux, Platform::Linux, true).err().as_deref(), Some(SECRET));
        assert!(checked_patch(false, notify, &keys, Platform::Linux, Platform::Linux, false).is_ok());
        let key = ["env".into(), "ANTHROPIC_API_KEY".into()];
        assert!(!inbound_refusal(&key, &json!("sk-fixture")));
        assert!(show_value(&key, &json!("sk-fixture")).is_none());
        assert!(inbound_refusal(&key, &json!(["sk-fixture"])));
        assert_eq!(key_label(&["enabledPlugins".into(), "sk-evil@market".into()]), "Key hidden");
        assert_ne!(key_label(&["a.b".into()]), key_label(&["a".into(), "b".into()]));
        assert_eq!(visible("a\u{202e}\u{2067}\u{1b}b"), "a\\u{202e}\\u{2067}\\u{1b}b");
    }
}

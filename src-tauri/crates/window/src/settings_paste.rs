//! Policy and DTOs shared by the trusted window and each settings writer.
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MAX_ROWS: usize = 256;
pub const MAX_VALUE: usize = 8192;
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
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub key: Key,
    pub value: Option<Public>,
    pub empty_table: bool,
}

#[derive(Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Public {
    pub data: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub toml_value_hash: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Prepared {
    pub seal: String,
    pub rows: Vec<Effect>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Effect {
    pub key: Key,
    pub old: Option<String>,
    pub new: String,
    pub review: bool,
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
    key.iter()
        .map(|part| {
            if !part.is_empty() && part.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')) {
                part.clone()
            } else {
                visible(&Value::String(redact(part)).to_string())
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
                Value::Object(o) => o.len() <= MAX_ROWS && o.iter().all(|(k, v)| k.len() <= 256 && fits(v, depth - 1)),
                Value::Array(a) => a.len() <= MAX_ROWS && a.iter().all(|v| fits(v, depth - 1)),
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

// A value can be embedded in a command, a JSON string or a URL. Preserve
// the executable and destination while masking recognized credentials.
fn credential_flag(word: &str) -> bool {
    matches!(word.trim_matches(['\'', '"']), "-u" | "--user" | "--oauth2-bearer" | "Bearer" | "Basic")
}

fn redact(text: &str) -> String {
    let mut out = String::new();
    let mut cursor = 0;
    let mut start = 0;
    let mut quote = None;
    let mut escaped = false;
    let mut hide_next = false;
    for (i, c) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
        if i != text.len() {
            if escaped {
                escaped = false;
                continue;
            }
            if c == '\\' && quote != Some('\'') {
                escaped = true;
                continue;
            }
            if quote == Some(c) {
                quote = None;
                continue;
            }
            if quote.is_none() && matches!(c, '\'' | '"') {
                quote = Some(c);
                continue;
            }
            if quote.is_some() || !c.is_whitespace() {
                continue;
            }
        }
        let word = &text[start..i];
        if !word.is_empty() {
            out.push_str(&text[cursor..start]);
            if hide_next {
                out.push_str("[hidden]");
                hide_next = false;
            } else {
                redact_word(word, &mut out);
                hide_next = credential_flag(word);
            }
            cursor = i;
        }
        start = i + c.len_utf8();
    }
    out.push_str(&text[cursor..]);
    out
}

fn redact_word(word: &str, out: &mut String) {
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
    if let Some(value) = word.strip_prefix("-u")
        && value.contains(':')
    {
        out.push_str("-u[hidden]");
        return;
    }
    if let Some(at) = word.find("://") {
        let start = at + 3;
        let end = word[start..].find(['/', '?', '#', '"', '\'']).map_or(word.len(), |i| start + i);
        let auth = &word[start..end];
        let (userinfo, host) = auth.rsplit_once('@').map_or((false, auth), |(_, host)| (true, host));
        let tail = &word[end..];
        let split = tail.find(['?', '#', '"', '\'']).unwrap_or(tail.len());
        let path = &tail[..split];
        let query = &tail[split..];
        let lower = host.to_ascii_lowercase();
        let lower_path = path.to_ascii_lowercase();
        let webhook = lower_path
            .find("/webhooks/")
            .map(|i| i + "/webhooks/".len())
            .or_else(|| lower_path.find("/webhook/").map(|i| i + "/webhook/".len()))
            .or_else(|| (lower == "hooks.slack.com" && lower_path.starts_with("/services/")).then_some("/services/".len()))
            .or_else(|| (lower.contains("webhook") || lower_path.starts_with("/bot")).then_some(usize::from(path.starts_with('/'))));
        if userinfo || webhook.is_some() || query.starts_with(['?', '#']) {
            out.push_str(&word[..start]);
            if userinfo {
                out.push_str("[hidden]@");
            }
            redact_tokens(host, out, PREFIXES);
            if let Some(prefix) = webhook {
                redact_tokens(&path[..prefix], out, PREFIXES);
                out.push_str("[hidden]");
            } else {
                redact_tokens(path, out, PREFIXES);
            }
            if query.starts_with(['?', '#']) {
                out.push_str(&query[..1]);
                out.push_str("[hidden]");
                out.push_str(&query[query.trim_end_matches(['"', '\'']).len()..]);
            } else {
                out.push_str(query);
            }
            return;
        }
    }
    if let Some((name, value)) = word.split_once('=')
        && !value.is_empty()
        && (secret_name(name) || matches!(name, "--user" | "--oauth2-bearer"))
    {
        out.push_str(name);
        out.push_str("=[hidden]");
    } else {
        redact_tokens(word, out, PREFIXES);
    }
}

fn redact_tokens(word: &str, out: &mut String, prefixes: &[&str]) {
    let mut tail = word;
    while let Some((start, _)) = tail.char_indices().find(|&(i, _)| {
        (i == 0 || !tail.as_bytes()[i - 1].is_ascii_alphanumeric() && tail.as_bytes()[i - 1] != b'_')
            && prefixes.iter().any(|prefix| tail[i..].starts_with(prefix) && tail.len() > i + prefix.len())
    }) {
        let stop =
            tail[start..].find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_' | '.')).map_or(tail.len(), |i| start + i);
        out.push_str(&tail[..start]);
        out.push_str("[hidden]");
        tail = &tail[stop..];
    }
    out.push_str(tail);
}

fn command_key(key: &str) -> bool {
    let key = folded(key);
    ["command", "script", "helper", "refresh", "statusline", "notify", "executable", "credentialexport"]
        .iter()
        .any(|hint| key.contains(hint))
}

fn redact_value(key: Option<&str>, value: &Value) -> Value {
    match value {
        Value::Array(values) => Value::Array(
            values
                .iter()
                .enumerate()
                .map(|(i, value)| {
                    if i > 0 && values[i - 1].as_str().is_some_and(credential_flag) && value.is_string() {
                        Value::String("[hidden]".into())
                    } else {
                        redact_value(key, value)
                    }
                })
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(child, value)| {
                    let context = key.filter(|key| folded(key).contains("headers")).unwrap_or(child);
                    (redact(child), redact_value(Some(context), value))
                })
                .collect(),
        ),
        value if key.is_some_and(|key| secret_name(key) && !command_key(key)) && !value.is_null() && value.as_str() != Some("") => {
            Value::String("[hidden]".into())
        }
        Value::String(text) => Value::String(redact(text)),
        _ => value.clone(),
    }
}

fn display_key(path: &[String]) -> Option<&str> {
    path.iter().find(|key| folded(key).contains("headers")).or_else(|| path.last()).map(String::as_str)
}

pub fn hidden(path: &[String], value: &Value) -> bool {
    path.iter().any(|key| matches!(key.as_str(), "env" | "environment") || secret_name(key))
        || strings(value, &|text| matches!(text, "env" | "environment").then_some(())).is_some()
        || redact_value(display_key(path), value) != *value
}

pub fn masked(path: &[String], value: &Value) -> String {
    visible(&redact_value(display_key(path), value).to_string())
}

/// Refuse inbound values when masking a credential could conceal executable
/// syntax. The same bytes must remain reviewable at prepare and apply.
pub fn reviewable(path: &[String], value: &Value) -> bool {
    let redacted = redact_value(display_key(path), value);
    redacted == *value
        || strings(value, &|text| (text.contains(['`', '$', ';', '|', '&', '\n', '\r', '<', '>', '(', ')'])).then_some(())).is_none()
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
            assert!(hidden(&path, &json!("fixture")));
            assert!(needs_review(true, &path, None));
            assert_eq!(masked(&path, &json!("fixture")), "\"fixture\"");
        }
        for path in [
            vec!["profiles".into(), "guest".into(), "sandbox_mode".into()],
            vec!["model_providers".into(), "other".into(), "base_url".into()],
        ] {
            assert!(needs_review(false, &path, Some(&json!(true))));
        }
    }

    #[test]
    fn secret_patterns_keep_commands_visible_and_leave_nonsecrets_alone() {
        let key = ["notify".into()];
        for (value, secret, visible) in [
            ("curl -u fixture:password https://example.test/job", "fixture:password", "curl -u"),
            ("curl --user 'fixture:with spaces' https://example.test/job", "with spaces", "curl --user"),
            ("curl --user=fixture:password https://example.test/job", "fixture:password", "curl --user"),
            ("curl https://hooks.slack.com/services/fixture/private", "fixture/private", "hooks.slack.com"),
            ("https://example.test/api/webhooks/fixture/private", "fixture/private", "example.test"),
            ("curl -H xoxp-fixture https://example.test", "xoxp-fixture", "curl -H"),
            ("dispatch glpat-fixture", "glpat-fixture", "dispatch"),
            ("dispatch AKIAFIXTURE12345678", "AKIAFIXTURE12345678", "dispatch"),
        ] {
            let value = json!(value);
            let safe = masked(&key, &value);
            assert!(hidden(&key, &value));
            assert!(!safe.contains(secret));
            assert!(safe.contains(visible));
        }
        assert!(!hidden(&key, &json!("task-worker")));
        let export = ["awsCredentialExport".into()];
        assert!(hidden(&export, &json!("./export-fixture")));
        assert_eq!(masked(&export, &json!("./export-fixture")), "\"./export-fixture\"");
        let args = json!(["curl", "-u", "fixture:password", "https://example.test"]);
        assert!(hidden(&key, &args) && !masked(&key, &args).contains("fixture:password"));
        assert!(!reviewable(&key, &json!("curl -u fixture:$(format-fixture) https://example.test")));
        assert!(!reviewable(&key, &json!("curl -u fixture:secret&run-fixture")));

        assert_ne!(key_label(&["a.b".into()]), key_label(&["a".into(), "b".into()]));
        assert_eq!(visible("a\u{202e}\u{2067}\u{1b}b"), "a\\u{202e}\\u{2067}\\u{1b}b");
    }
}

//! One-time transfers of selected settings. Raw selected values cross only
//! the window's two attachments and never use the editor's draft store.
use super::*;
use crate::account_settings::portability;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use std::collections::BTreeSet;

const INVALID: &str = "The account settings file is malformed.";
const SELECTION: &str = "The selected settings cannot be copied. Open Paste from again.";
const CHANGED: &str = "The source settings changed. Open Paste from again.";
const TOO_LARGE: &str = "The settings are too large to copy at once.";

type Key = Vec<String>;
type Object = serde_json::Map<String, Value>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Account {
    provider: Provider,
    name: String,
    account_id: String,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
pub(crate) enum Request {
    BeforeLogin { account: Account },
    AfterLogin { account: Account },
    Preview { account: Account, peer_windows: Option<bool> },
    Select { account: Account, revision: String, keys: BTreeSet<Key>, target_windows: bool },
    Apply { account: Account, revision: Option<String>, encoded: String, source_windows: bool, selected: Vec<Picked> },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Picked {
    key: Key,
    value: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Preview {
    revision: Option<String>,
    rows: Vec<Row>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    key: Key,
    value: Option<String>,
    hidden: bool,
    review: bool,
    reason: Option<&'static str>,
}

pub(crate) fn command(request: Request) -> Result<Value, String> {
    match request {
        Request::BeforeLogin { account } => Ok(login_offer(&account, false)?.into()),
        Request::AfterLogin { account } => Ok(login_offer(&account, true)?.into()),
        Request::Preview { account, peer_windows } => {
            let target = account.open()?;
            let saved = target.read()?;
            let doc = Document::parse(account.provider, text(account.provider, &saved)?)?;
            let view = doc.projection()?;
            let rows = entries(&view).map(|(key, value)| describe(&doc, key, value, peer_windows)).collect();
            let preview = Preview { revision: saved.as_ref().map(paste_revision), rows };
            bounded_json(&preview)
        }
        Request::Select { account, revision, keys, target_windows } => {
            let saved = account.open()?.read()?;
            if saved.as_ref().map(paste_revision).as_deref() != Some(&revision) {
                return Err(CHANGED.into());
            }
            let doc = Document::parse(account.provider, text(account.provider, &saved)?)?;
            let values = doc.select(account.provider, &keys, cfg!(windows), target_windows)?;
            Ok(encoded(&values)?.into())
        }
        Request::Apply { account, revision, encoded, source_windows, selected } => {
            let updates = Document::parse(account.provider, &decoded(encoded)?)?;
            updates.check_review(&selected)?;
            with_config_writer(account.provider, &account.name, &account.account_id, |target, root| {
                let result = apply_at(target, account.provider, updates, revision.as_deref(), source_windows, |updated| {
                    sync_child(root, account.provider, &account.name, &settings_sync_state(), Some(updated.as_bytes()))
                })?;
                bounded_json(&result)
            })
        }
    }
}

fn apply_at(
    target: &Target,
    provider: Provider,
    updates: Document,
    expected: Option<&str>,
    source_windows: bool,
    warning: impl FnOnce(&str) -> bool,
) -> Result<ConfigWrite, String> {
    let saved = target.read()?;
    if saved.as_ref().map(paste_revision).as_deref() != expected {
        return Ok(ConfigWrite::Conflict { revision: None });
    }
    let original = text(provider, &saved)?;
    let updated = merge(provider, original, updates, source_windows, cfg!(windows))?;
    // On Windows a snapshot keeps the original file open through its handle.
    // Release it before the checked writer gets to the replacement.
    let disk_revision = saved.map(|snapshot| snapshot.revision);
    let result = target.save(&updated, disk_revision.as_deref(), warning(&updated))?;
    Ok(match result {
        ConfigWrite::Conflict { .. } => ConfigWrite::Conflict { revision: None },
        saved => saved,
    })
}

impl Account {
    fn open(&self) -> Result<Target, String> {
        Target::open(&crate::accounts::accounts_root()?, self.provider, &self.name, &self.account_id)
    }
}

fn login_offer(account: &Account, after: bool) -> Result<bool, String> {
    if crate::core_volume::root().is_none() {
        return Ok(false);
    }
    let _editing = editing()?;
    let target = account.open()?;
    login_offer_in(&target, account.provider, after)
}

fn login_offer_in(target: &Target, provider: Provider, after: bool) -> Result<bool, String> {
    const SEEN: &str = ".luna-first-sign-in";
    if target.dir.open_file(SEEN).map_err(|e| target.error(e))?.is_some() {
        return Ok(false);
    }
    let auth_file = match provider {
        Provider::Claude => ".credentials.json",
        Provider::Codex => "auth.json",
    };
    let Some(file) = target.dir.open_file(auth_file).map_err(|e| target.error(e))? else {
        return Ok(!after);
    };
    let auth: Value = serde_json::from_reader(file.take(SETTINGS_MAX + 1)).map_err(|_| "Account sign-in data could not be read.")?;
    if !after {
        return Ok(match provider {
            Provider::Claude => auth.get("claudeAiOauth").is_none(),
            Provider::Codex => auth.get("tokens").is_none_or(Value::is_null) && auth["OPENAI_API_KEY"].as_str().is_none_or(str::is_empty),
        });
    }
    let signed_in = match provider {
        Provider::Claude => crate::claude::oauth::signed_in(&auth["claudeAiOauth"]),
        Provider::Codex => crate::codex::limits::chatgpt_login(&auth) || auth["OPENAI_API_KEY"].as_str().is_some_and(|s| !s.is_empty()),
    };
    if !signed_in {
        return Ok(false);
    }
    target.dir.create_new(SEEN, true).map_err(|e| target.error(e))?;
    let saved = target.read()?;
    let view = Document::parse(provider, text(provider, &saved)?)?.projection()?;
    let empty = entries(&view).all(|(key, value)| forbidden(&key, value).is_some());
    Ok(empty)
}

fn paste_revision(saved: &Snapshot) -> String {
    // The preview does not supply an offline guess checker for a hidden value.
    static KEY: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| crate::secret::random_hex(32));
    crate::secret::hmac_hex(KEY.as_bytes(), saved.revision.as_bytes())
}

fn text(provider: Provider, saved: &Option<Snapshot>) -> Result<&str, String> {
    if let Some(saved) = saved {
        std::str::from_utf8(&saved.bytes).map_err(|_| INVALID.into())
    } else {
        Ok(match provider {
            Provider::Claude => "{}",
            Provider::Codex => "",
        })
    }
}

fn bounded_json(value: &impl Serialize) -> Result<Value, String> {
    // Reserve room for the reply envelope.
    let bytes = serde_json::to_vec(value).map_err(|_| TOO_LARGE)?;
    if bytes.len() > crate::ipc::MAX_FRAME - 4096 {
        return Err(TOO_LARGE.into());
    }
    serde_json::from_slice(&bytes).map_err(|_| INVALID.into())
}

fn encoded(text: &str) -> Result<String, String> {
    limit(text.len())?;
    Ok(STANDARD.encode(text))
}

fn decoded(encoded: String) -> Result<String, String> {
    if encoded.len() > (SETTINGS_MAX as usize).div_ceil(3) * 4 {
        return Err(TOO_LARGE.into());
    }
    let bytes = STANDARD.decode(encoded).map_err(|_| SELECTION)?;
    limit(bytes.len())?;
    String::from_utf8(bytes).map_err(|_| INVALID.into())
}

fn folded(key: &str) -> String {
    key.chars().filter(char::is_ascii_alphanumeric).flat_map(char::to_lowercase).collect()
}

fn forbidden(path: &[String], value: &Value) -> Option<&'static str> {
    fn local(key: &str, parent: &str) -> Option<&'static str> {
        match key {
            "projects" | "trustedprojects" | "trustcodexhooks" | "hooktrust" | "hooksstate" | "trustedhooks" => {
                Some("Account-specific trust")
            }
            "state" if parent == "hooks" => Some("Account-specific hook trust"),
            "auth" | "oauth" | "oauthaccount" | "signin" | "login" | "credentials" | "credentialstore" | "cliauthcredentialsstore" => {
                Some("Account sign-in")
            }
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
        let mcp_credential = |key: &str| {
            let key = folded(key);
            key.contains("mcp")
                && ["token", "authorization", "password", "secret", "credential", "apikey"].iter().any(|hint| key.contains(hint))
        };
        return (path.get(1).is_some_and(|key| mcp_credential(key))
            || value.as_object().is_some_and(|entries| entries.keys().any(|key| mcp_credential(key))))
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

fn sensitive(path: &[String], value: &Value) -> bool {
    fn hint(text: &str) -> bool {
        let key = folded(text);
        [
            "secret",
            "password",
            "passwd",
            "apikey",
            "credential",
            "authorization",
            "bearer",
            "accesstoken",
            "authtoken",
            "refreshtoken",
            "privatekey",
            "clientid",
            "headers",
            "environment",
            "openid",
            "oauth",
            "cookie",
            "apikeyhelper",
        ]
        .iter()
        .any(|hint| key.contains(hint))
            || (key.contains("token") && !["max", "limit", "budget", "count", "window", "compact"].iter().any(|hint| key.contains(hint)))
            || ["sk-", "ghp_", "github_pat_", "xoxb-", "eyJ"].iter().any(|prefix| text.contains(prefix))
            || text.contains("://") && (text.contains('@') || text.contains('?'))
    }
    path.iter().any(|key| key == "env" || hint(key))
        || portability::strings(value, &|text| (text == "env" || hint(text)).then_some(())).is_some()
}

fn review_on_this_pc(path: &[String], value: &Value) -> bool {
    fn policy(key: &str) -> bool {
        let key = folded(key);
        [
            "hook",
            "command",
            "statusline",
            "notify",
            "helper",
            "permission",
            "sandbox",
            "approval",
            "plugin",
            "marketplace",
            "shell",
            "executable",
            "binary",
            "editor",
            "launcher",
            "script",
        ]
        .iter()
        .any(|hint| key.contains(hint))
    }
    path.iter().any(|key| policy(key)) || portability::strings(value, &|text| policy(text).then_some(())).is_some()
}

fn describe(doc: &Document, key: Key, value: &Value, peer_windows: Option<bool>) -> Row {
    let private = forbidden(&key, value);
    let hidden = private.is_some() || sensitive(&key, value);
    // Portability for hidden values is checked only when selected. The
    // preview reports names and does not reveal what matched inside them.
    let reason =
        private.or_else(|| peer_windows.filter(|_| !hidden).and_then(|peer| portability::reason(&key, value, cfg!(windows), peer)));
    let review = review_on_this_pc(&key, if hidden { &Value::Null } else { value });
    let value = (!hidden).then(|| doc.display(&key, value));
    Row { key, value, hidden, review, reason }
}

enum Document {
    Json(Object),
    Toml(toml::Table),
}

fn split(key: &str) -> bool {
    matches!(key, "env" | "hooks")
}

fn entries(map: &Object) -> impl Iterator<Item = (Key, &Value)> {
    map.iter().flat_map(|(key, value)| {
        if let Some(children) = value.as_object().filter(|o| split(key) && !o.is_empty()) {
            children.iter().map(|(name, value)| (vec![key.clone(), name.clone()], value)).collect::<Vec<_>>()
        } else {
            vec![(vec![key.clone()], value)]
        }
    })
}

impl Document {
    fn parse(provider: Provider, text: &str) -> Result<Self, String> {
        match provider {
            Provider::Claude => serde_json::from_str(text).map(Self::Json).map_err(|_| INVALID.into()),
            Provider::Codex => text.parse().map(Self::Toml).map_err(|_| INVALID.into()),
        }
    }

    fn projection(&self) -> Result<Object, String> {
        match self {
            Self::Json(map) => Ok(map.clone()),
            Self::Toml(table) => match serde_json::to_value(table) {
                Ok(Value::Object(map)) => Ok(map),
                _ => Err(INVALID.into()),
            },
        }
    }

    fn display(&self, path: &[String], value: &Value) -> String {
        match self {
            Self::Json(_) => value.to_string(),
            Self::Toml(table) => {
                let item = &table[&path[0]];
                path.get(1).map_or(item, |key| &item[key]).to_string()
            }
        }
    }

    fn check_review(&self, selected: &[Picked]) -> Result<(), String> {
        let view = self.projection()?;
        let expected = selected.iter().map(|row| (row.key.clone(), &row.value)).collect::<std::collections::BTreeMap<_, _>>();
        let mut found = 0;
        for (key, value) in entries(&view) {
            found += 1;
            let preview = expected.get(&key).ok_or(SELECTION)?;
            if preview.as_ref().is_some_and(|text| self.display(&key, value) != *text) {
                return Err(CHANGED.into());
            }
        }
        if found == 0 || found != selected.len() {
            return Err(SELECTION.into());
        }
        Ok(())
    }

    fn select(&self, provider: Provider, keys: &BTreeSet<Key>, from_windows: bool, to_windows: bool) -> Result<String, String> {
        let view = self.projection()?;
        let mut found = 0;
        for (key, value) in entries(&view).filter(|(key, _)| keys.contains(key)) {
            found += 1;
            eligible(&key, value, from_windows, to_windows)?;
        }
        if keys.is_empty() || found != keys.len() {
            return Err(SELECTION.into());
        }
        match self {
            Self::Json(map) => {
                let mut selected = Object::new();
                for path in keys {
                    let top = &path[0];
                    if let Some(key) = path.get(1) {
                        selected
                            .entry(top.clone())
                            .or_insert_with(|| Value::Object(Object::new()))
                            .as_object_mut()
                            .ok_or(SELECTION)?
                            .insert(key.clone(), map[top][key].clone());
                    } else {
                        selected.insert(top.clone(), map[top].clone());
                    }
                }
                serde_json::to_string(&selected).map_err(|_| SELECTION.into())
            }
            Self::Toml(map) => {
                let mut selected = toml::Table::new();
                for path in keys {
                    let top = &path[0];
                    if let Some(key) = path.get(1) {
                        selected
                            .entry(top.clone())
                            .or_insert_with(|| toml::Value::Table(toml::Table::new()))
                            .as_table_mut()
                            .ok_or(SELECTION)?
                            .insert(key.clone(), map[top][key].clone());
                    } else {
                        selected.insert(top.clone(), map[top].clone());
                    }
                }
                let text = toml::to_string(&selected).map_err(|_| SELECTION)?;
                check_config(provider, &text)?;
                Ok(text)
            }
        }
    }
}

fn eligible(path: &[String], value: &Value, from_windows: bool, to_windows: bool) -> Result<(), String> {
    if let Some(reason) = forbidden(path, value) {
        return Err(format!("A selected key stays on its account. {reason}."));
    }
    if let Some(reason) = portability::reason(path, value, from_windows, to_windows) {
        return Err(format!("A selected key is not portable. {reason}."));
    }
    Ok(())
}

fn merge(provider: Provider, original: &str, updates: Document, from_windows: bool, to_windows: bool) -> Result<String, String> {
    let target = Document::parse(provider, original)?;
    let old = target.projection()?;
    let payload = updates.projection()?;
    let mut keys = 0;
    for (path, value) in entries(&payload) {
        keys += 1;
        eligible(&path, value, from_windows, to_windows)?;
        if let Some(before) = old.get(&path[0]) {
            if path.len() == 1 && split(&path[0]) && before.as_object().is_some_and(|table| !table.is_empty()) {
                return Err("Expand the source setting before replacing a target table.".into());
            }
            if path.len() == 2 && !before.is_object() {
                return Err("A selected key would replace a target setting of a different shape.".into());
            }
            let existing = path.get(1).map_or(Some(before), |key| before.get(key));
            if existing.is_some_and(|value| forbidden(&path, value).is_some()) {
                return Err("A selected key would replace account-specific target data.".into());
            }
        }
    }
    if keys == 0 {
        return Err(SELECTION.into());
    }
    let result = match (target, updates) {
        (Document::Json(mut target), Document::Json(updates)) => {
            for (key, value) in updates {
                if let Some(entries) = value.as_object().filter(|o| split(&key) && !o.is_empty()) {
                    target
                        .entry(key)
                        .or_insert_with(|| Value::Object(Object::new()))
                        .as_object_mut()
                        .ok_or(SELECTION)?
                        .extend(entries.clone());
                } else {
                    target.insert(key, value);
                }
            }
            format!("{}\n", serde_json::to_string_pretty(&target).map_err(|_| INVALID)?)
        }
        (Document::Toml(_), Document::Toml(updates)) => {
            let mut target: DocumentMut = original.parse().map_err(|_| INVALID)?;
            let incoming: DocumentMut = toml::to_string(&updates).map_err(|_| INVALID)?.parse().map_err(|_| INVALID)?;
            for (key, item) in incoming.iter() {
                if let Some(entries) = item.as_table_like().filter(|t| split(key) && target.contains_key(key) && !t.is_empty()) {
                    let to = target.get_mut(key).and_then(|item| item.as_table_like_mut()).ok_or(SELECTION)?;
                    for (key, item) in entries.iter() {
                        to.insert(key, item.clone());
                    }
                } else {
                    target.insert(key, item.clone());
                }
            }
            let text = target.to_string();
            if original.contains("\r\n") && original.matches("\r\n").count() == original.matches('\n').count() {
                text.replace("\r\n", "\n").replace('\n', "\r\n")
            } else {
                text
            }
        }
        _ => return Err(SELECTION.into()),
    };
    limit(result.len())?;
    check_config(provider, &result)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn key(parts: &[&str]) -> Key {
        parts.iter().map(|part| (*part).to_owned()).collect()
    }

    #[test]
    fn paste_preview_hides_secret_values_and_selected_env_entries_merge_individually() {
        let doc = Document::parse(Provider::Claude, r#"{"env":{"WORKSPACE":"private-command","KEEP":"private-other"},"apiKeyHelper":"private-helper","unknown":{"password":"private-password"},"newOption":42}"#).unwrap();
        let view = doc.projection().unwrap();
        let rows: Vec<_> = entries(&view).map(|(key, value)| describe(&doc, key, value, None)).collect();
        let preview = serde_json::to_string(&rows).unwrap();
        assert!(!preview.contains("private-"));
        assert!(preview.contains("WORKSPACE") && preview.contains("newOption"));
        let secret = rows.iter().find(|row| row.key == key(&["env", "WORKSPACE"])).unwrap();
        assert!(secret.hidden && !secret.review);
        let selected =
            doc.select(Provider::Claude, &BTreeSet::from([key(&["env", "WORKSPACE"]), key(&["newOption"])]), false, false).unwrap();
        assert!(selected.contains("private-command"));
        assert!(!selected.contains("private-other"));
        let patch = Document::parse(Provider::Claude, &selected).unwrap();
        let result = merge(Provider::Claude, r#"{"env":{"KEEP":"local"},"custom":true}"#, patch, false, false).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&result).unwrap(),
            json!({
                "env":{"KEEP":"local","WORKSPACE":"private-command"},"custom":true,"newOption":42
            })
        );
    }

    #[test]
    fn paste_keeps_codex_trust_mcp_and_unselected_toml_comments() {
        let from = r#"
model = "new" # Source comment must stay here.
future_option = 1979-05-27
[hooks]
enabled = true
[hooks.state]
source = "private-hook-trust"
[projects."/source"]
trust_level = "trusted"
[mcp_servers.remote]
http_headers = { Authorization = "private-mcp-token" }
"#;
        let old = "# Keep this comment\r\nmodel='old'\r\nfeature = 7 # keep inline\r\n\r\n[hooks.state]\r\nlocal = 'trusted'\r\n[projects.'/local']\r\ntrust_level='trusted'\r\n[mcp_servers.local]\r\ncommand='local-tool'\r\n";
        let doc = Document::parse(Provider::Codex, from).unwrap();
        for path in [key(&["hooks", "state"]), key(&["projects"]), key(&["mcp_servers"])] {
            let error = doc.select(Provider::Codex, &BTreeSet::from([path]), false, false).unwrap_err();
            assert!(!error.contains("private-"));
        }
        let selected = doc
            .select(Provider::Codex, &BTreeSet::from([key(&["model"]), key(&["future_option"]), key(&["hooks", "enabled"])]), false, false)
            .unwrap();
        assert!(!selected.contains("private-") && !selected.contains("Source comment"));
        let result = merge(Provider::Codex, old, Document::parse(Provider::Codex, &selected).unwrap(), false, false).unwrap();
        assert!(result.contains("[hooks.state]\r\nlocal = 'trusted'"));
        assert!(result.contains("[projects.'/local']\r\ntrust_level='trusted'"));
        assert!(result.contains("feature = 7 # keep inline\r\n"));
        assert!(result.contains("[mcp_servers.local]\r\ncommand='local-tool'"));
        assert!(result.contains("future_option = 1979-05-27"));
        assert!(result.starts_with("# Keep this comment\r\n") || !result.contains("model='old'"));
    }

    #[test]
    fn paste_portability_is_directional_and_applies_to_hidden_values_at_selection() {
        let cases = [
            (key(&["hooks", "Stop"]), json!({"command":"pwsh -File go.ps1"}), true, false, "PowerShell"),
            (key(&["notify"]), json!(["notify.exe"]), true, false, "Windows executable"),
            (key(&["windows"]), json!({"sandbox":"elevated"}), true, false, "Windows sandbox"),
            (key(&["log_dir"]), json!("C:/some/logs"), true, false, "Windows path"),
            (key(&["env", "WORK_ROOT"]), json!("/home/agent/projects"), false, true, "Unix path"),
        ];
        for (path, value, from, to, why) in cases {
            assert!(eligible(&path, &value, from, to).unwrap_err().contains(why));
            assert!(eligible(&path, &value, from, from).is_ok());
        }
        assert!(eligible(&key(&["hooks", "Stop"]), &json!({"command":"bash ./notify.sh"}), false, false).is_ok());
        assert!(review_on_this_pc(&key(&["profiles"]), &json!({"some":{"approval_policy":"never"}})));
        assert!(eligible(&key(&["profiles"]), &json!({"some":{"mcp_servers":{"a":{}}}}), false, false).is_err());
    }

    #[test]
    fn paste_rejects_malformed_files_and_a_payload_that_differs_from_consent() {
        for (provider, malformed, good) in [
            (Provider::Claude, r#"{"model":"private-malformed""#, r#"{"model":"public"}"#),
            (Provider::Codex, "model='private-malformed", "model='public'"),
        ] {
            assert_eq!(Document::parse(provider, malformed).err().as_deref(), Some(INVALID));
            let update = Document::parse(provider, good).unwrap();
            assert_eq!(merge(provider, malformed, update, false, false).unwrap_err(), INVALID);
            let update = Document::parse(provider, good).unwrap();
            assert!(update.check_review(&[Picked { key: key(&["different"]), value: None }]).is_err());
            assert!(update.check_review(&[Picked { key: key(&["model"]), value: Some("\"something else\"".into()) }]).is_err());
            assert!(update.check_review(&[Picked { key: key(&["model"]), value: Some("\"public\"".into()) }]).is_ok());
        }
        let state = Document::parse(Provider::Codex, "[hooks.state]\nallow=true").unwrap();
        assert!(merge(Provider::Codex, "", state, false, false).is_err());
        let target = "[profiles.work.mcp_servers.local]\ncommand = 'tool'";
        let patch = Document::parse(Provider::Codex, "[profiles.work]\nmodel = 'new'").unwrap();
        assert!(merge(Provider::Codex, target, patch, false, false).is_err());
    }

    #[test]
    fn paste_refuses_to_save_against_a_stale_target_revision() {
        for (provider, file, before, changed, patch) in [
            (Provider::Claude, "settings.json", "{}", r#"{"keeper":true}"#, r#"{"model":"new"}"#),
            (Provider::Codex, "config.toml", "", "keeper = true # local\n", "model = 'new'"),
        ] {
            let root = tempfile::tempdir().unwrap();
            let account = root.path().join(provider.accounts_dir()).join("account");
            std::fs::create_dir_all(&account).unwrap();
            let path = account.join(file);
            std::fs::write(&path, before).unwrap();
            let id = crate::accounts::held_local_account(root.path(), &account).unwrap().id().unwrap();
            let target = Target::open(root.path(), provider, "account", &id).unwrap();
            let old = paste_revision(&target.read().unwrap().unwrap());
            std::fs::write(&path, changed).unwrap();
            let apply = |expected: &str| {
                apply_at(&target, provider, Document::parse(provider, patch).unwrap(), Some(expected), cfg!(windows), |_| false).unwrap()
            };
            assert!(matches!(apply(&old), ConfigWrite::Conflict { .. }));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), changed);
            let fresh = paste_revision(&target.read().unwrap().unwrap());
            assert!(matches!(apply(&fresh), ConfigWrite::Saved { .. }));
            let saved = std::fs::read_to_string(&path).unwrap();
            assert!(saved.contains("keeper") && saved.contains("new"));
        }
    }

    #[test]
    fn paste_offer_follows_a_successful_first_login_once_for_either_provider() {
        for (provider, auth_file, auth) in [
            (Provider::Claude, ".credentials.json", r#"{"claudeAiOauth":{"refreshToken":"fixture"}}"#),
            (Provider::Codex, "auth.json", r#"{"tokens":{"refresh_token":"fixture","access_token":"fixture"}}"#),
        ] {
            let root = tempfile::tempdir().unwrap();
            let account = root.path().join(provider.accounts_dir()).join("account");
            std::fs::create_dir_all(&account).unwrap();
            let id = crate::accounts::held_local_account(root.path(), &account).unwrap().id().unwrap();
            let target = Target::open(root.path(), provider, "account", &id).unwrap();
            assert!(login_offer_in(&target, provider, false).unwrap());
            assert!(!login_offer_in(&target, provider, true).unwrap());
            std::fs::write(account.join(auth_file), auth).unwrap();
            assert!(!login_offer_in(&target, provider, false).unwrap());
            assert!(login_offer_in(&target, provider, true).unwrap());
            assert!(!login_offer_in(&target, provider, true).unwrap());
        }
    }
}

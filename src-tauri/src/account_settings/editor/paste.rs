//! One-time transfers through the window's two attachments.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use luna_window::settings_paste::*;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

const INVALID: &str = "The account settings file is malformed.";
const SELECTION: &str = "The selected settings cannot be copied. Open Paste from again.";
const SHAPE: &str = "A selected key would replace a target setting of a different shape.";
const CHANGED: &str = "The source settings changed. Open Paste from again.";
const STALE: &str = "The target settings changed. Go back and open a fresh preview.";
const MASKED_COMMAND: &str = "Luna cannot show the selected setting without hiding command syntax.";
const TOO_LARGE: &str = "The settings are too large to copy at once.";

type Object = serde_json::Map<String, Value>;

#[derive(Deserialize, Serialize)]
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
    Preview { account: Account },
    Select { account: Account, revision: String, keys: BTreeSet<Key>, target_platform: Platform },
    Prepare { transfer: Transfer },
    Apply { transfer: Transfer, seal: String },
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Transfer {
    account: Account,
    revision: Option<String>,
    encoded: String,
    source_platform: Platform,
    source_guest: bool,
    keys: BTreeSet<Key>,
}

impl Transfer {
    fn seal(&self) -> Result<String, String> {
        static KEY: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| crate::secret::random_hex(32));
        Ok(crate::secret::hmac_hex(KEY.as_bytes(), &serde_json::to_vec(self).map_err(|_| SELECTION)?))
    }

    fn reviewed(&self, seal: &str) -> Result<Document, String> {
        if self.encoded.len() > MAX_REPLY || !hash(seal) || !crate::secret::same(seal, &self.seal()?) {
            return Err(SELECTION.into());
        }
        self.updates()
    }

    fn updates(&self) -> Result<Document, String> {
        validate_keys(&self.keys)?;
        let updates = Document::parse(self.account.provider, &decoded(&self.encoded)?)?;
        let view = updates.projection();
        let rows = entries(&view)?;
        if rows.len() != self.keys.len() || rows.keys().any(|key| !self.keys.contains(key)) {
            return Err(SELECTION.into());
        }
        for (key, value) in rows {
            eligible(&key, value, self.source_platform, Platform::HERE)?;
        }
        Ok(updates)
    }
}

pub(crate) fn command(request: Request) -> Result<Value, String> {
    serve(request, Account::open, |transfer, seal| {
        let updates = transfer.reviewed(&seal)?;
        let Account { provider, name, account_id } = transfer.account;
        with_config_writer(provider, &name, &account_id, provider == Provider::Codex, |target, root| {
            let result = apply_at(target, provider, updates, transfer.revision.as_deref(), transfer.source_guest, |updated| {
                sync_child(root, provider, &name, &settings_sync_state(), Some(updated.as_bytes()))
            })?;
            bounded_json(&result)
        })
    })
}

fn serve(
    request: Request,
    open: impl FnOnce(&Account) -> Result<Target, String>,
    apply: impl FnOnce(Transfer, String) -> Result<Value, String>,
) -> Result<Value, String> {
    match request {
        Request::BeforeLogin { account } => Ok(login_offer(&account, false)?.into()),
        Request::AfterLogin { account } => Ok(login_offer(&account, true)?.into()),
        Request::Preview { account } => preview(&open(&account)?, account.provider),
        Request::Select { account, revision, keys, target_platform } => {
            select(&open(&account)?, account.provider, &revision, &keys, target_platform)
        }
        Request::Prepare { transfer } => prepare(&open(&transfer.account)?, &transfer),
        Request::Apply { transfer, seal } => apply(transfer, seal),
    }
}

fn preview(target: &Target, provider: Provider) -> Result<Value, String> {
    let saved = target.read()?;
    let doc = Document::parse(provider, text(provider, &saved)?)?;
    let view = doc.projection();
    let rows = entries(&view)?
        .into_iter()
        .map(|(key, value)| {
            let empty_table = value.as_object().is_some_and(Object::is_empty);
            let value = (!empty_table && private(&key, value).is_none() && !hidden(&key, value)).then(|| Public {
                data: value.clone(),
                // A TOML date, nonfinite number and string may look the
                // same in the preview's JSON projection.
                toml_value_hash: doc.toml_text(&key).map(|text| format!("{:x}", Sha256::digest(text.as_bytes()))),
            });
            Row { key, value, empty_table }
        })
        .collect();
    bounded_json(&Preview { revision: saved.as_ref().map(paste_revision), rows })
}

fn select(target: &Target, provider: Provider, revision: &str, keys: &BTreeSet<Key>, to: Platform) -> Result<Value, String> {
    let saved = target.read()?;
    if saved.as_ref().map(paste_revision).as_deref() != Some(revision) {
        return Err(CHANGED.into());
    }
    let doc = Document::parse(provider, text(provider, &saved)?)?;
    let values = doc.select(keys, Platform::HERE, to)?;
    Ok(encoded(&values)?.into())
}

fn prepare(target: &Target, transfer: &Transfer) -> Result<Value, String> {
    let saved = target.read()?;
    if saved.as_ref().map(paste_revision) != transfer.revision {
        return Err(STALE.into());
    }
    let original = Document::parse(transfer.account.provider, text(transfer.account.provider, &saved)?)?;
    let updates = transfer.updates()?;
    let rows = effects(transfer.account.provider, &original, &updates, transfer.source_guest)?;
    bounded_json(&Prepared { seal: transfer.seal()?, rows })
}

fn apply_at(
    target: &Target,
    provider: Provider,
    updates: Document,
    expected: Option<&str>,
    source_guest: bool,
    warning: impl FnOnce(&str) -> bool,
) -> Result<ConfigWrite, String> {
    let saved = target.read()?;
    if saved.as_ref().map(paste_revision).as_deref() != expected {
        return Ok(ConfigWrite::Conflict { revision: None });
    }
    let original = text(provider, &saved)?;
    let document = Document::parse(provider, original)?;
    effects(provider, &document, &updates, source_guest)?;
    let updated = merge(provider, original, document, updates)?;
    // The Windows snapshot holds the original file open. Release it before replacement.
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
    let view = Document::parse(provider, text(provider, &saved)?)?.projection();
    let empty = entries(&view)?.iter().all(|(key, value)| private(key, value).is_some() || value.is_object());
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
    let bytes = serde_json::to_vec(value).map_err(|_| TOO_LARGE)?;
    if bytes.len() > MAX_REPLY {
        return Err(TOO_LARGE.into());
    }
    serde_json::from_slice(&bytes).map_err(|_| INVALID.into())
}

fn encoded(text: &str) -> Result<String, String> {
    if text.len() > MAX_REPLY / 2 {
        return Err(TOO_LARGE.into());
    }
    Ok(STANDARD.encode(text))
}

fn decoded(encoded: &str) -> Result<String, String> {
    if encoded.len() > (MAX_REPLY / 2).div_ceil(3) * 4 {
        return Err(TOO_LARGE.into());
    }
    let bytes = STANDARD.decode(encoded).map_err(|_| SELECTION)?;
    String::from_utf8(bytes).map_err(|_| INVALID.into())
}

fn validate_keys(keys: &BTreeSet<Key>) -> Result<(), String> {
    if keys.is_empty() || keys.len() > MAX_ROWS || keys.iter().any(|key| !valid_key(key)) {
        return Err(SELECTION.into());
    }
    Ok(())
}

fn entries(map: &Object) -> Result<BTreeMap<Key, &Value>, String> {
    fn gather<'a>(map: &'a Object, path: &mut Key, rows: &mut BTreeMap<Key, &'a Value>) -> Result<(), String> {
        for (key, value) in map {
            path.push(key.clone());
            if !valid_key(path) || rows.len() >= MAX_ROWS {
                return Err(TOO_LARGE.into());
            }
            if private(path, &Value::Null).is_some() {
                rows.insert(path.clone(), &Value::Null);
            } else if let Some(table) = value.as_object().filter(|table| !table.is_empty()) {
                gather(table, path, rows)?;
            } else {
                if !bounded_value(value) {
                    return Err(TOO_LARGE.into());
                }
                rows.insert(path.clone(), value);
            }
            path.pop();
        }
        Ok(())
    }
    let mut rows = BTreeMap::new();
    gather(map, &mut Vec::new(), &mut rows)?;
    Ok(rows)
}

enum Document {
    Json(Object),
    Toml(toml::Table),
}

impl Document {
    fn parse(provider: Provider, text: &str) -> Result<Self, String> {
        match provider {
            Provider::Claude => serde_json::from_str(text).map(Self::Json).map_err(|_| INVALID.into()),
            Provider::Codex => text.parse().map(Self::Toml).map_err(|_| INVALID.into()),
        }
    }

    fn projection(&self) -> Object {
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

    fn toml_text(&self, path: &[String]) -> Option<String> {
        let Self::Toml(table) = self else { return None };
        let (key, rest) = path.split_first()?;
        let item = rest.iter().try_fold(table.get(key)?, |node, key| node.get(key))?;
        Some(item.to_string())
    }

    fn review_text(&self, path: &[String], value: &Value) -> String {
        let redacted = masked(path, value);
        if redacted != visible(&value.to_string()) {
            return redacted;
        }
        self.toml_text(path).map_or(redacted, |text| visible(&text))
    }

    fn select(&self, keys: &BTreeSet<Key>, from: Platform, to: Platform) -> Result<String, String> {
        validate_keys(keys)?;
        let view = self.projection();
        let rows = entries(&view)?;
        for path in keys {
            eligible(path, rows.get(path).ok_or(SELECTION)?, from, to)?;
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

fn insert_json(table: &mut Object, path: &[String], value: Value) {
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

fn eligible(path: &[String], value: &Value, from: Platform, to: Platform) -> Result<(), String> {
    if private(path, value).is_some() || value.is_object() {
        return Err(SELECTION.into());
    }
    if let Some(reason) = portable(path, value, from, to) {
        return Err(format!("A selected key is not portable. {reason}."));
    }
    Ok(())
}

fn previous<'a>(map: &'a Object, path: &[String]) -> Result<Option<&'a Value>, String> {
    let (key, rest) = path.split_first().ok_or(SELECTION)?;
    let Some(value) = map.get(key) else { return Ok(None) };
    if rest.is_empty() {
        if value.is_object() {
            return Err(SHAPE.into());
        }
        return Ok(Some(value));
    }
    previous(value.as_object().ok_or(SHAPE)?, rest)
}

fn effects(provider: Provider, target: &Document, updates: &Document, source_guest: bool) -> Result<Vec<Effect>, String> {
    let old = target.projection();
    let guarded = source_guest && crate::core_volume::root().is_none();
    entries(&updates.projection())?
        .into_iter()
        .map(|(key, value)| {
            let before = previous(&old, &key)?;
            if before.is_some_and(|before| private(&key, before).is_some()) {
                return Err(SELECTION.into());
            }
            if guarded && !reviewable(&key, value) {
                return Err(MASKED_COMMAND.into());
            }
            if before.is_some_and(|value| !bounded_value(value)) {
                return Err(TOO_LARGE.into());
            }
            let old = before.map(|before| target.review_text(&key, before));
            let new = updates.review_text(&key, value);
            if new.len() > 2 * MAX_VALUE || old.as_ref().is_some_and(|value| value.len() > 2 * MAX_VALUE) {
                return Err(TOO_LARGE.into());
            }
            Ok(Effect { old, new, review: guarded && needs_review(provider == Provider::Claude, &key, Some(value)), key })
        })
        .collect()
}

fn merge(provider: Provider, original: &str, target: Document, updates: Document) -> Result<String, String> {
    let result = match (target, updates) {
        (Document::Json(mut target), Document::Json(updates)) => {
            for (key, value) in entries(&updates)? {
                insert_json(&mut target, &key, value.clone());
            }
            format!("{}\n", serde_json::to_string_pretty(&target).map_err(|_| INVALID)?)
        }
        (Document::Toml(_), Document::Toml(updates)) => {
            let mut target: DocumentMut = original.parse().map_err(|_| INVALID)?;
            use toml_edit::visit_mut::VisitMut;
            let mut incoming: DocumentMut = toml::to_string(&updates).map_err(|_| INVALID)?.parse().map_err(|_| INVALID)?;
            PasteTables.visit_document_mut(&mut incoming);
            merge_toml(target.as_table_mut(), incoming.as_table())?;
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

// A position from the source document can move a new array entry ahead
// of the destination's existing headers. Use the destination's positions.
struct PasteTables;

impl toml_edit::visit_mut::VisitMut for PasteTables {
    fn visit_table_mut(&mut self, table: &mut toml_edit::Table) {
        table.set_position(None);
        toml_edit::visit_mut::visit_table_mut(self, table);
    }
}

fn merge_toml(target: &mut dyn toml_edit::TableLike, updates: &dyn toml_edit::TableLike) -> Result<(), String> {
    for (key, item) in updates.iter() {
        let Some(old) = target.get_mut(key) else {
            target.insert(key, item.clone());
            continue;
        };
        if let Some(table) = item.as_table_like() {
            merge_toml(old.as_table_like_mut().ok_or(SHAPE)?, table)?;
        } else if let Some(value) = old.as_value() {
            // Keep an existing value in key/value form even if serialization
            // of a selected array used the array-of-tables notation.
            let mut next = item.clone().into_value().map_err(|_| SHAPE)?;
            *next.decor_mut() = value.decor().clone();
            *old = toml_edit::Item::Value(next);
        } else {
            let mut next = item.clone();
            if let (Some(before), Some(after)) = (old.as_array_of_tables(), next.as_array_of_tables_mut()) {
                for (before, after) in before.iter().zip(after.iter_mut()) {
                    *after.decor_mut() = before.decor().clone();
                    after.set_position(before.position());
                }
            }
            *old = next;
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) use tests::transfer_between_accounts;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn key(parts: &[&str]) -> Key {
        parts.iter().map(|part| (*part).to_owned()).collect()
    }

    fn account(root: &Path, provider: Provider, name: &str, settings: &str) -> (Account, Target, PathBuf) {
        let path = root.join(provider.accounts_dir()).join(name);
        std::fs::create_dir_all(&path).unwrap();
        let id = crate::accounts::held_local_account(root, &path).unwrap().id().unwrap();
        let target = Target::open(root, provider, name, &id).unwrap();
        let file = path.join(&target.file);
        std::fs::write(&file, settings).unwrap();
        (Account { provider, name: name.into(), account_id: id }, target, file)
    }

    pub(crate) fn transfer_between_accounts(guest_source: bool, relay: impl Fn(Value, &dyn Fn(Value) -> Value) -> Value) {
        for (provider, source, target) in [
            (Provider::Claude, r#"{"model":"new","env":{"SECRET_KEY":"fixture-secret"}}"#, r#"{"model":"old","keep":true}"#),
            (Provider::Codex, "model='new'\n", "# Target header\nmodel='old' # inline\nkeep=true\n"),
        ] {
            let from_root = tempfile::tempdir().unwrap();
            let to_root = tempfile::tempdir().unwrap();
            let (from_account, _, _) = account(from_root.path(), provider, "source", source);
            let (to_account, _, destination) = account(to_root.path(), provider, "target", target);
            let route = |from: bool, args: Value| {
                let root = if from { from_root.path() } else { to_root.path() };
                let open = |account: &Account| Target::open(root, account.provider, &account.name, &account.account_id);
                let respond = |request| {
                    serve(serde_json::from_value(request).unwrap(), open, |transfer, seal| {
                        let updates = transfer.reviewed(&seal)?;
                        let target = open(&transfer.account)?;
                        let result = apply_at(&target, provider, updates, transfer.revision.as_deref(), transfer.source_guest, |_| false)?;
                        bounded_json(&result)
                    })
                    .unwrap()
                };
                if from == guest_source {
                    relay(args, &respond)
                } else {
                    respond(args)
                }
            };
            let source_preview = route(true, json!({"action":"preview","account":from_account}));
            let target_preview = route(false, json!({"action":"preview","account":to_account}));
            assert!(!source_preview.to_string().contains("fixture-secret"));
            let keys = BTreeSet::from([key(&["model"])]);
            let selected = route(
                true,
                json!({"action":"select","account":from_account,"revision":source_preview["revision"],
                "keys":keys,"targetPlatform":Platform::HERE}),
            );
            let transfer = Transfer {
                account: to_account,
                revision: target_preview["revision"].as_str().map(str::to_owned),
                encoded: selected.as_str().unwrap().into(),
                source_platform: Platform::HERE,
                source_guest: guest_source,
                keys,
            };
            let prepared = route(false, json!({"action":"prepare","transfer":transfer}));
            assert_eq!(prepared["rows"][0]["review"], guest_source);
            assert_eq!(prepared["rows"][0]["new"], "\"new\"");
            assert_eq!(std::fs::read_to_string(&destination).unwrap(), target);
            let written = route(false, json!({"action":"apply","transfer":transfer,"seal":prepared["seal"]}));
            assert_eq!(written["status"], "saved");
            let saved = std::fs::read_to_string(destination).unwrap();
            assert!(saved.contains("new") && saved.contains("keep"));
            assert!(!saved.contains("fixture-secret"));
            if provider == Provider::Codex {
                assert!(saved.starts_with("# Target header\nmodel=\"new\" # inline\n"), "{saved}");
            }
        }
    }

    #[test]
    fn paste_refuses_unreviewed_or_substituted_guest_payload_and_stale_target() {
        let root = tempfile::tempdir().unwrap();
        let (account, target, file) = account(root.path(), Provider::Claude, "target", "{}");
        let revision = paste_revision(&target.read().unwrap().unwrap());
        let keys = BTreeSet::from([key(&["env", "BASH_ENV"])]);
        let mut transfer = Transfer {
            account,
            revision: Some(revision),
            encoded: encoded(r#"{"env":{"BASH_ENV":"./local.sh"}}"#).unwrap(),
            source_platform: Platform::HERE,
            source_guest: true,
            keys,
        };
        assert!(transfer.reviewed("").is_err());
        let prepared = prepare(&target, &transfer).unwrap();
        assert_eq!(prepared["rows"][0]["new"], "\"./local.sh\"");
        assert_eq!(prepared["rows"][0]["review"], true);
        let receipt = prepared["seal"].as_str().unwrap();
        let original = std::mem::replace(&mut transfer.encoded, encoded(r#"{"env":{"BASH_ENV":"./different.sh"}}"#).unwrap());
        assert!(transfer.reviewed(receipt).is_err());
        transfer.encoded = original;
        transfer.source_guest = false;
        assert!(transfer.reviewed(receipt).is_err());
        transfer.source_guest = true;
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{}");
        std::fs::write(&file, r#"{"keep":true}"#).unwrap();
        let update = transfer.reviewed(receipt).unwrap();
        let written = apply_at(&target, Provider::Claude, update, transfer.revision.as_deref(), true, |_| false).unwrap();
        assert!(matches!(written, ConfigWrite::Conflict { .. }));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), r#"{"keep":true}"#);
    }

    #[test]
    fn paste_keeps_codex_trust_mcp_siblings_and_comments() {
        let old = "# Header\r\n\r\n# Above the replaced key\r\nmodel='old' # on the replaced key\r\n[profiles.work]\r\napproval_policy='never'\r\n[profiles.local]\r\nmodel='local'\r\n[hooks.state]\r\nlocal='trusted'\r\n[projects.'/local']\r\ntrust_level='trusted'\r\n[mcp_servers.local]\r\ncommand='local-tool'\r\n";
        let from = "model='new'\nfuture_option=1979-05-27\n[profiles.work]\nmodel='guest'\n[hooks.state]\nallow=true\n[mcp_servers.remote]\ntoken='fixture-secret'";
        let source = Document::parse(Provider::Codex, from).unwrap();
        for path in [key(&["hooks", "state"]), key(&["mcp_servers"])] {
            assert!(source.select(&BTreeSet::from([path]), Platform::Linux, Platform::Linux).is_err());
        }
        let paths = BTreeSet::from([key(&["model"]), key(&["profiles", "work", "model"]), key(&["future_option"])]);
        let patch = source.select(&paths, Platform::Linux, Platform::Linux).unwrap();
        let update = Document::parse(Provider::Codex, &patch).unwrap();
        let original = Document::parse(Provider::Codex, old).unwrap();
        assert!(effects(Provider::Codex, &original, &update, true).is_ok());
        let result = merge(Provider::Codex, old, original, update).unwrap();
        assert!(result.starts_with("# Header\r\n\r\n# Above the replaced key\r\nmodel=\"new\" # on the replaced key\r\n"));
        for fragment in [
            "[profiles.work]\r\napproval_policy='never'\r\nmodel = \"guest\"",
            "[profiles.local]\r\nmodel='local'",
            "[hooks.state]\r\nlocal='trusted'",
            "[projects.'/local']\r\ntrust_level='trusted'",
            "[mcp_servers.local]\r\ncommand='local-tool'",
            "future_option = 1979-05-27",
        ] {
            assert!(result.contains(fragment), "{fragment:?}");
        }
        assert!(!result.contains("fixture-secret"));
    }

    #[test]
    fn paste_distinguishes_toml_dates_from_strings_in_both_reviews() {
        let root = tempfile::tempdir().unwrap();
        let (_, before, _) = account(root.path(), Provider::Codex, "target", "future = '1979-05-27'");
        let (_, after, _) = account(root.path(), Provider::Codex, "source", "future = 1979-05-27");
        let before_row = preview(&before, Provider::Codex).unwrap()["rows"][0]["value"].clone();
        let after_row = preview(&after, Provider::Codex).unwrap()["rows"][0]["value"].clone();
        assert_eq!(before_row["data"], after_row["data"]);
        assert_ne!(before_row["toml_value_hash"], after_row["toml_value_hash"]);
        let original = Document::parse(Provider::Codex, "future='1979-05-27'").unwrap();
        let change = Document::parse(Provider::Codex, "future=1979-05-27").unwrap();
        let rows = effects(Provider::Codex, &original, &change, true).unwrap();
        assert_eq!(rows[0].old.as_deref(), Some("\"1979-05-27\""));
        assert_eq!(rows[0].new, "1979-05-27");
    }

    #[test]
    fn paste_keeps_toml_array_key_comments_across_notations() {
        let old = "# Header\nitems = [{ name = 'old' }] # inline\nkeep = true\n";
        let patch = "[[items]]\nname = 'new'\n";
        let source = Document::parse(Provider::Codex, patch).unwrap();
        let original = Document::parse(Provider::Codex, old).unwrap();
        let merged = merge(Provider::Codex, old, original, source).unwrap();
        assert!(merged.starts_with("# Header\nitems = ["));
        assert!(merged.contains("] # inline\nkeep = true\n"));
        assert_eq!(merged.parse::<toml::Table>().unwrap()["items"].as_array().unwrap()[0]["name"].as_str(), Some("new"));

        let old = "# Header\n[keep]\nflag = true\n[alsoKeep]\nflag = false\n[[items]] # inline\nname = 'old'\n";
        let patch = "[[items]]\nname = 'first'\n[[items]]\nname = 'second'\n";
        let source = Document::parse(Provider::Codex, patch).unwrap();
        let original = Document::parse(Provider::Codex, old).unwrap();
        let merged = merge(Provider::Codex, old, original, source).unwrap();
        assert!(merged.starts_with("# Header\n[keep]\nflag = true\n"));
        assert!(merged.contains("[[items]] # inline\n"));
        let table = merged.parse::<toml::Table>().unwrap();
        let names: Vec<_> = table["items"].as_array().unwrap().iter().map(|item| item["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["first", "second"]);
    }

    #[test]
    fn paste_merges_claude_leaves_and_preserves_literal_dotted_keys() {
        let source = Document::parse(Provider::Claude, r#"{"env":{"COPY":"copy","SKIP":"skip"},"a.b":1,"a":{"b":2}}"#).unwrap();
        let paths = BTreeSet::from([key(&["env", "COPY"]), key(&["a.b"]), key(&["a", "b"])]);
        let selected = source.select(&paths, Platform::Linux, Platform::Linux).unwrap();
        let old = r#"{"env":{"KEEP":"keep"},"a":{"other":3},"a.b":0}"#;
        let target = Document::parse(Provider::Claude, old).unwrap();
        let updates = Document::parse(Provider::Claude, &selected).unwrap();
        let rows = effects(Provider::Claude, &target, &updates, false).unwrap();
        assert_eq!(rows.iter().find(|row| row.key == key(&["a.b"])).unwrap().old.as_deref(), Some("0"));
        let result = merge(Provider::Claude, old, target, updates).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&result).unwrap(),
            json!({"env":{"COPY":"copy","KEEP":"keep"},"a.b":1,"a":{"b":2,"other":3}})
        );
    }

    #[test]
    fn paste_refuses_shape_changes_and_handles_empty_and_malformed_settings() {
        for (provider, malformed, original, patch) in [
            (Provider::Claude, "{", r#"{"x":{"keep":true}}"#, r#"{"x":"replace"}"#),
            (Provider::Codex, "[", "[x]\nkeep = true", "x = 'replace'"),
        ] {
            assert_eq!(Document::parse(provider, malformed).err().as_deref(), Some(INVALID));
            let original = Document::parse(provider, original).unwrap();
            let patch = Document::parse(provider, patch).unwrap();
            assert_eq!(effects(provider, &original, &patch, false).err().as_deref(), Some(SHAPE));
        }
        let root = tempfile::tempdir().unwrap();
        let (_, target, _) = account(root.path(), Provider::Claude, "target", r#"{"hooks":{},"falseValue":null}"#);
        let view = preview(&target, Provider::Claude).unwrap();
        assert_eq!(view["rows"][1]["empty_table"], true);
        assert!(view["rows"][0]["value"].get("data").is_some());
        let rev = view["revision"].as_str().unwrap();
        assert!(select(&target, Provider::Claude, rev, &BTreeSet::from([key(&["hooks"])]), Platform::Linux).is_err());
    }

    #[test]
    fn paste_portability_rechecks_hidden_values_and_distinguishes_linux_and_macos() {
        for (path, value, from, to, why) in [
            (key(&["hooks", "Stop", "command"]), json!("pwsh -File go.ps1"), Platform::Windows, Platform::Linux, "PowerShell"),
            (key(&["notify"]), json!(["notify.exe"]), Platform::Windows, Platform::Linux, "Windows executable"),
            (key(&["windows", "sandbox"]), json!("elevated"), Platform::Windows, Platform::Linux, "Windows sandbox"),
            (key(&["log_dir"]), json!("C:/some/logs"), Platform::Windows, Platform::Mac, "Windows path"),
            (key(&["env", "ROOT"]), json!("/home/agent/projects"), Platform::Linux, Platform::Mac, "Linux absolute path"),
            (key(&["env", "ROOT"]), json!("/Users/home/projects"), Platform::Mac, Platform::Linux, "macOS absolute path"),
        ] {
            let refusal = eligible(&path, &value, from, to).unwrap_err();
            assert!(refusal.contains(why), "{path:?}: {refusal}");
            assert!(eligible(&path, &value, from, from).is_ok());
        }
    }

    #[test]
    fn paste_offer_follows_a_successful_first_login_once_for_either_provider() {
        for (provider, settings, auth_file, auth) in [
            (Provider::Claude, r#"{"hooks":{}}"#, ".credentials.json", r#"{"claudeAiOauth":{"refreshToken":"fixture"}}"#),
            (Provider::Codex, "", "auth.json", r#"{"tokens":{"refresh_token":"fixture","access_token":"fixture"}}"#),
        ] {
            let root = tempfile::tempdir().unwrap();
            let (_, target, file) = account(root.path(), provider, "target", settings);
            assert!(login_offer_in(&target, provider, false).unwrap());
            assert!(!login_offer_in(&target, provider, true).unwrap());
            std::fs::write(file.parent().unwrap().join(auth_file), auth).unwrap();
            assert!(!login_offer_in(&target, provider, false).unwrap());
            assert!(login_offer_in(&target, provider, true).unwrap());
            assert!(!login_offer_in(&target, provider, true).unwrap());
        }
    }
}

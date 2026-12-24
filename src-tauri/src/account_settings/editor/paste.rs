//! One-time transfers through the window's two attachments.
use super::*;
use luna_window::settings_paste::*;
use serde::Deserialize;
use std::collections::BTreeSet;

const INVALID: &str = "The account settings file is malformed.";
const SELECTION: &str = "The selected settings cannot be copied. Open Paste from again.";
const SHAPE: &str = "A selected key would replace a target setting of a different shape.";
const STALE: &str = "The target settings changed. Go back and open a fresh preview.";
const CHANGED: &str = "The source settings changed. Open Paste from again.";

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
    BeforeLogin {
        account: Account,
    },
    AfterLogin {
        account: Account,
    },
    Preview {
        account: Account,
        #[serde(default)]
        inbound: bool,
    },
    Current {
        account: Account,
        revision: Option<String>,
        keys: BTreeSet<Key>,
    },
    Select {
        account: Account,
        revision: String,
        keys: BTreeSet<Key>,
        target_platform: Platform,
    },
    Apply {
        transfer: Transfer,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Transfer {
    account: Account,
    revision: Option<String>,
    text: String,
    source_platform: Platform,
    source_guest: bool,
    keys: BTreeSet<Key>,
}

impl Transfer {
    fn updates(&self) -> Result<Document, String> {
        checked_patch(
            self.account.provider == Provider::Claude,
            &self.text,
            &self.keys,
            self.source_platform,
            Platform::HERE,
            self.source_guest && crate::core_volume::root().is_none(),
        )
    }
}

pub(crate) fn command(request: Request) -> Result<Value, String> {
    serve(request, Account::open, |transfer| {
        let updates = transfer.updates()?;
        let Account { provider, name, account_id } = transfer.account;
        with_config_writer(provider, &name, &account_id, provider == Provider::Codex, |target, root| {
            let result = apply_at(&target, provider, updates, transfer.revision.as_deref(), |updated| {
                sync_child(root, provider, &name, &settings_sync_state(), Some(updated.as_bytes()))
            })?;
            bounded_json(&result)
        })
    })
}

fn serve(
    request: Request,
    open: impl FnOnce(&Account) -> Result<Target, String>,
    apply: impl FnOnce(Transfer) -> Result<Value, String>,
) -> Result<Value, String> {
    match request {
        Request::BeforeLogin { account } => Ok(login_offer(&account, false)?.into()),
        Request::AfterLogin { account } => Ok(login_offer(&account, true)?.into()),
        Request::Preview { account, inbound } => preview(&open(&account)?, account.provider, inbound),
        Request::Current { account, revision, keys } => {
            inventory(&open(&account)?, account.provider, false, Some((&keys, revision.as_deref())))
        }
        Request::Select { account, revision, keys, target_platform } => {
            select(&open(&account)?, account.provider, &revision, &keys, target_platform)
        }
        Request::Apply { transfer } => apply(transfer),
    }
}

fn preview(target: &Target, provider: Provider, inbound: bool) -> Result<Value, String> {
    inventory(target, provider, inbound, None)
}

fn inventory(target: &Target, provider: Provider, inbound: bool, current: Option<(&BTreeSet<Key>, Option<&str>)>) -> Result<Value, String> {
    let saved = target.read()?;
    let revision = saved.as_ref().map(paste_revision);
    if current.is_some_and(|(_, expected)| revision.as_deref() != expected) {
        return Err(STALE.into());
    }
    // The Library's hooks are neither offered nor written over: each account
    // has its own ticks (docs/adr/0049).
    let original = hook_files::without(provider, text(provider, &saved)?)?;
    let doc = Document::parse(provider == Provider::Claude, &original)?;
    let view = doc.projection();
    let (entries, mut truncated) = if let Some((keys, _)) = current {
        validate_keys(keys)?;
        let mut rows = std::collections::BTreeMap::new();
        for key in keys {
            if let Some(value) = previous(&view, key)? {
                rows.insert(key.clone(), value);
            }
        }
        (rows, false)
    } else {
        entries(&view)
    };
    let mut rows = Vec::new();
    let mut used = 128;
    let mut public = 0;
    for (key, value) in entries {
        let empty_table = value.as_object().is_some_and(Object::is_empty);
        let unavailable = if key_is_secret(&key) {
            Some(Unavailable::Secret)
        } else if private(&key, value).is_some() {
            Some(Unavailable::Private)
        } else if !bounded_value(value) {
            Some(Unavailable::TooLarge)
        } else if inbound && inbound_refusal(&key, value) {
            Some(Unavailable::Secret)
        } else {
            None
        };
        let hidden = if current.is_some() { suspected(&key, value) } else { initially_hidden(&key, value) };
        let value = (unavailable.is_none() && !empty_table && !hidden).then(|| Public { data: value.clone(), toml: doc.toml_text(&key) });
        let mut row = Row { key, value, empty_table, unavailable };
        let mut size = serde_json::to_vec(&row).map_err(|_| INVALID)?.len() + 1;
        if row.value.is_some() {
            if public + size > MAX_REPLY / 2 {
                row.unavailable = Some(Unavailable::TooLarge);
                row.value = None;
                size = serde_json::to_vec(&row).map_err(|_| INVALID)?.len() + 1;
            } else {
                public += size;
            }
        }
        if used + size > MAX_REPLY {
            truncated = true;
            break;
        }
        used += size;
        rows.push(row);
    }
    bounded_json(&Preview { revision, rows, truncated })
}

fn select(target: &Target, provider: Provider, revision: &str, keys: &BTreeSet<Key>, to: Platform) -> Result<Value, String> {
    let saved = target.read()?;
    if saved.as_ref().map(paste_revision).as_deref() != Some(revision) {
        return Err(CHANGED.into());
    }
    let original = hook_files::without(provider, text(provider, &saved)?)?;
    let doc = Document::parse(provider == Provider::Claude, &original)?;
    let selected = doc.select(keys, Platform::HERE, to)?;
    if selected.len() > MAX_PATCH {
        return Err(TOO_LARGE.into());
    }
    Ok(selected.into())
}

fn apply_at(
    target: &Target,
    provider: Provider,
    updates: Document,
    expected: Option<&str>,
    warning: impl FnOnce(&str) -> bool,
) -> Result<ConfigWrite, String> {
    let saved = target.read()?;
    if saved.as_ref().map(paste_revision).as_deref() != expected {
        return Ok(ConfigWrite::Conflict { revision: None });
    }
    let original = text(provider, &saved)?;
    let document = Document::parse(provider == Provider::Claude, original)?;
    let old = document.projection();
    for (path, _) in entries(&updates.projection()).0 {
        if previous(&old, &path)?.is_some_and(|value| private(&path, value).is_some()) {
            return Err(SELECTION.into());
        }
    }
    let updated = match merge(provider, original, document, updates) {
        Ok(text) => text,
        Err(MergeError::CommentLoss(key)) => return Ok(ConfigWrite::CommentLoss { key }),
        Err(MergeError::Settings(error)) => return Err(error),
    };
    let updated = hook_files::with_kept(provider, updated, original)?;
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
    let view = Document::parse(provider == Provider::Claude, text(provider, &saved)?)?.projection();
    let (rows, truncated) = entries(&view);
    let empty = !truncated && rows.iter().all(|(key, value)| private(key, value).is_some() || value.is_object());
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

#[derive(Debug)]
enum MergeError {
    Settings(String),
    CommentLoss(Key),
}

impl From<String> for MergeError {
    fn from(error: String) -> Self {
        Self::Settings(error)
    }
}

impl From<&str> for MergeError {
    fn from(error: &str) -> Self {
        Self::Settings(error.to_owned())
    }
}

fn merge(provider: Provider, original: &str, target: Document, updates: Document) -> Result<String, MergeError> {
    let result = match (target, updates) {
        (Document::Json(mut target), Document::Json(updates)) => {
            for (key, value) in entries(&updates).0 {
                insert_json(&mut target, &key, value.clone());
            }
            format!("{}\n", serde_json::to_string_pretty(&target).map_err(|_| INVALID)?)
        }
        (Document::Toml(_), Document::Toml(updates)) => {
            let incoming = toml::to_string(&updates).map_err(|_| INVALID)?;
            let merged = merge_toml_text(original, &incoming)?;
            let comments = toml_comments(original);
            if !keeps_comments(&comments, &merged) {
                let updates = Document::Toml(updates);
                let keys: Vec<_> = entries(&updates.projection()).0.into_keys().collect();
                if keys.is_empty() {
                    return Err(INVALID.into());
                }
                // Identify a responsible key only on loss. Each step compares the
                // entire document and narrows the failing selection prefix.
                let (mut kept, mut lost) = (0, keys.len());
                while kept + 1 < lost {
                    let middle = kept + (lost - kept) / 2;
                    let prefix = keys[..middle].iter().cloned().collect();
                    let patch = updates.select(&prefix, Platform::HERE, Platform::HERE)?;
                    if keeps_comments(&comments, &merge_toml_text(original, &patch)?) {
                        kept = middle;
                    } else {
                        lost = middle;
                    }
                }
                return Err(MergeError::CommentLoss(keys[lost - 1].clone()));
            }
            merged
        }
        _ => return Err(SELECTION.into()),
    };
    limit(result.len())?;
    check_config(provider, &result)?;
    Ok(result)
}

fn merge_toml_text(original: &str, selected: &str) -> Result<String, String> {
    use toml_edit::visit_mut::VisitMut;
    let mut target: DocumentMut = original.parse().map_err(|_| INVALID)?;
    let mut incoming: DocumentMut = selected.parse().map_err(|_| INVALID)?;
    PasteTables.visit_document_mut(&mut incoming);
    merge_toml(target.as_table_mut(), incoming.as_table())?;
    let text = target.to_string();
    if original.contains("\r\n") && original.matches("\r\n").count() == original.matches('\n').count() {
        Ok(text.replace("\r\n", "\n").replace('\n', "\r\n"))
    } else {
        Ok(text)
    }
}

fn toml_comments(text: &str) -> std::collections::BTreeMap<&str, usize> {
    use toml_parser::{lexer::TokenKind, Source};
    let mut comments = std::collections::BTreeMap::new();
    for token in Source::new(text).lex() {
        if token.kind() == TokenKind::Comment {
            let span = token.span();
            *comments.entry(&text[span.start()..span.end()]).or_default() += 1;
        }
    }
    comments
}

fn keeps_comments(before: &std::collections::BTreeMap<&str, usize>, after: &str) -> bool {
    let after = toml_comments(after);
    before.iter().all(|(comment, count)| after.get(comment).is_some_and(|after| after >= count))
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
                    serve(serde_json::from_value(request).unwrap(), open, |transfer| {
                        let updates = transfer.updates()?;
                        let target = open(&transfer.account)?;
                        let result = apply_at(&target, provider, updates, transfer.revision.as_deref(), |_| false)?;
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
            let current = route(false, json!({"action":"current","account":to_account,"revision":target_preview["revision"],"keys":keys}));
            assert_eq!(current["rows"][0]["value"]["data"], "old");
            let transfer = Transfer {
                account: to_account,
                revision: target_preview["revision"].as_str().map(str::to_owned),
                text: selected.as_str().unwrap().into(),
                source_platform: Platform::HERE,
                source_guest: guest_source,
                keys,
            };
            let reviewed =
                checked_patch(provider == Provider::Claude, &transfer.text, &transfer.keys, Platform::HERE, Platform::HERE, guest_source)
                    .unwrap();
            let view = reviewed.projection();
            assert_eq!(reviewed.review_text(provider == Provider::Claude, &key(&["model"]), &view["model"]).text, "\"new\"");
            assert_eq!(std::fs::read_to_string(&destination).unwrap(), target);
            let written = route(false, json!({"action":"apply","transfer":transfer}));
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
    fn paste_refuses_guest_secret_commands_extra_keys_and_stale_target() {
        let root = tempfile::tempdir().unwrap();
        let (account, target, file) = account(root.path(), Provider::Claude, "target", "{}");
        let revision = paste_revision(&target.read().unwrap().unwrap());
        let keys = BTreeSet::from([key(&["env", "BASH_ENV"])]);
        let mut transfer = Transfer {
            account,
            revision: Some(revision),
            text: r#"{"env":{"BASH_ENV":"./local.sh"}}"#.into(),
            source_platform: Platform::HERE,
            source_guest: true,
            keys,
        };
        let original = std::mem::replace(&mut transfer.text, r#"{"env":{"BASH_ENV":"./sk-secret.sh"}}"#.into());
        assert_eq!(transfer.updates().err().as_deref(), Some(SECRET));
        transfer.text = r#"{"env":{"BASH_ENV":"./local.sh"},"extra":true}"#.into();
        assert_eq!(transfer.updates().err().as_deref(), Some(SELECTION));
        transfer.text = original;
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{}");
        std::fs::write(&file, r#"{"keep":true}"#).unwrap();
        let update = transfer.updates().unwrap();
        let written = apply_at(&target, Provider::Claude, update, transfer.revision.as_deref(), |_| false).unwrap();
        assert!(matches!(written, ConfigWrite::Conflict { .. }));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), r#"{"keep":true}"#);
    }

    #[test]
    fn paste_over_an_events_hooks_leaves_a_kept_one_of_the_librarys() {
        let root = tempfile::tempdir().unwrap();
        let run = format!("bash /srv/luna/library-hooks/{}/guard.sh", "a".repeat(64));
        let handler = json!({"type": "command", "command": run, "statusMessage": "Checking"});
        let group = json!({"matcher": "Bash", "hooks": [handler]});
        let mine = json!({"hooks": [{"type": "command", "command": "echo mine"}]});
        let settings = json!({"hooks": {"PreToolUse": [group, mine]}}).to_string();
        let (_, target, file) = account(root.path(), Provider::Claude, "target", &settings);
        let shown = preview(&target, Provider::Claude, false).unwrap().to_string();
        assert!(shown.contains("echo mine") && !shown.contains("guard.sh"), "neither offered nor shown: {shown}");
        let revision = paste_revision(&target.read().unwrap().unwrap());
        let pasted = r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"echo new"}]}]}}"#;
        let updates = Document::parse(true, pasted).unwrap();
        let written = apply_at(&target, Provider::Claude, updates, Some(&revision), |_| false).unwrap();
        assert!(matches!(written, ConfigWrite::Saved { .. }));
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let groups = saved["hooks"]["PreToolUse"].as_array().unwrap();
        assert!(groups.contains(&group), "{saved}");
        assert!(saved.to_string().contains("echo new") && !saved.to_string().contains("echo mine"), "{saved}");
    }

    #[test]
    fn paste_keeps_codex_trust_mcp_siblings_and_comments() {
        let old = "# Header\r\n\r\n# Above the replaced key\r\nmodel='old' # on the replaced key\r\n[profiles.work]\r\napproval_policy='never'\r\n[profiles.local]\r\nmodel='local'\r\n[hooks.state]\r\nlocal='trusted'\r\n[projects.'/local']\r\ntrust_level='trusted'\r\n[mcp_servers.local]\r\ncommand='local-tool'\r\n";
        let from = "model='new'\nfuture_option=1979-05-27\n[profiles.work]\nmodel='guest'\n[hooks.state]\nallow=true\n[mcp_servers.remote]\ntoken='fixture-secret'";
        let source = Document::parse(false, from).unwrap();
        for path in [key(&["hooks", "state"]), key(&["mcp_servers"])] {
            assert!(source.select(&BTreeSet::from([path]), Platform::Linux, Platform::Linux).is_err());
        }
        let paths = BTreeSet::from([key(&["model"]), key(&["profiles", "work", "model"]), key(&["future_option"])]);
        let patch = source.select(&paths, Platform::Linux, Platform::Linux).unwrap();
        let update = Document::parse(false, &patch).unwrap();
        let original = Document::parse(false, old).unwrap();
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
        let before_row = preview(&before, Provider::Codex, false).unwrap()["rows"][0]["value"].clone();
        let after_row = preview(&after, Provider::Codex, false).unwrap()["rows"][0]["value"].clone();
        assert_eq!(before_row["data"], after_row["data"]);
        assert_ne!(before_row["toml"], after_row["toml"]);
        let original = Document::parse(false, "future='1979-05-27'").unwrap();
        let change = Document::parse(false, "future=1979-05-27").unwrap();
        let k = key(&["future"]);
        assert_eq!(original.review_text(false, &k, &original.projection()["future"]).text, "\"1979-05-27\"");
        assert_eq!(change.review_text(false, &k, &change.projection()["future"]).text, "1979-05-27");
    }

    #[test]
    fn paste_keeps_toml_array_key_comments_across_notations() {
        let old = "# Header\nitems = [{ name = 'old' }] # inline\nkeep = true\n";
        let patch = "[[items]]\nname = 'new'\n";
        let source = Document::parse(false, patch).unwrap();
        let original = Document::parse(false, old).unwrap();
        let merged = merge(Provider::Codex, old, original, source).unwrap();
        assert!(merged.starts_with("# Header\nitems = ["));
        assert!(merged.contains("] # inline\nkeep = true\n"));
        assert_eq!(merged.parse::<toml::Table>().unwrap()["items"].as_array().unwrap()[0]["name"].as_str(), Some("new"));

        let old = "# Header\n[keep]\nflag = true\n[alsoKeep]\nflag = false\n[[items]] # inline\nname = 'old'\n";
        let patch = "[[items]]\nname = 'first'\n[[items]]\nname = 'second'\n";
        let source = Document::parse(false, patch).unwrap();
        let original = Document::parse(false, old).unwrap();
        let merged = merge(Provider::Codex, old, original, source).unwrap();
        assert!(merged.starts_with("# Header\n[keep]\nflag = true\n"));
        assert!(merged.contains("[[items]] # inline\n"));
        let table = merged.parse::<toml::Table>().unwrap();
        let names: Vec<_> = table["items"].as_array().unwrap().iter().map(|item| item["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["first", "second"]);
    }

    #[test]
    fn paste_refuses_an_array_with_member_comments() {
        let root = tempfile::tempdir().unwrap();
        for old in ["[[items]]\n# Keep this member\nname='old'\n", "[[items]]\nname='old' # Keep this member\n"] {
            let (_, target, file) = account(root.path(), Provider::Codex, "target", old);
            let view = preview(&target, Provider::Codex, false).unwrap();
            let patch = Document::parse(false, "[[items]]\nname='new'").unwrap();
            let error = apply_at(&target, Provider::Codex, patch, view["revision"].as_str(), |_| false).unwrap();
            assert!(matches!(error, ConfigWrite::CommentLoss { key: lost } if lost == key(&["items"])));
            assert_eq!(std::fs::read_to_string(file).unwrap(), old);
        }
    }

    #[test]
    fn confirmation_reads_checked_destination_env_values_at_the_preview_revision() {
        let root = tempfile::tempdir().unwrap();
        let (_, target, file) =
            account(root.path(), Provider::Claude, "target", r#"{"env":{"BASH_ENV":"./old.sh","OPENAI_API_KEY":"sk-fixture"}}"#);
        let preview = preview(&target, Provider::Claude, false).unwrap();
        assert!(preview["rows"][0]["value"].is_null());
        let keys = BTreeSet::from([key(&["env", "BASH_ENV"]), key(&["env", "OPENAI_API_KEY"])]);
        let current = inventory(&target, Provider::Claude, false, Some((&keys, preview["revision"].as_str()))).unwrap();
        assert_eq!(current["rows"][0]["value"]["data"], "./old.sh");
        assert!(current["rows"][1]["value"].is_null());
        std::fs::write(&file, r#"{"env":{"BASH_ENV":"./changed.sh"}}"#).unwrap();
        assert_eq!(inventory(&target, Provider::Claude, false, Some((&keys, preview["revision"].as_str()))).err().as_deref(), Some(STALE));
    }

    fn assert_comment_loss(original: &str, change: &str, expected: &[&str]) {
        let old = Document::parse(false, original).unwrap();
        let update = Document::parse(false, change).unwrap();
        assert!(matches!(merge(Provider::Codex, original, old, update), Err(MergeError::CommentLoss(k)) if k == key(expected)));
    }

    #[test]
    fn refuses_losing_a_nested_hook_array_header_comment() {
        assert_comment_loss(
            "[[hooks.Stop.hooks]] # Keep this header\ncommand = 'old'\n",
            "[hooks.Stop]\nhooks = []\n",
            &["hooks", "Stop", "hooks"],
        );
    }

    #[test]
    fn refuses_losing_an_array_members_detail_header_comment() {
        assert_comment_loss("a=1\n[[items]]\n[items.detail] # Keep this detail\na=2\n", "a=4\n[[items]]\nnew=true\n", &["items"]);
    }

    #[test]
    fn refuses_losing_a_shortened_array_members_duplicate_comment() {
        assert_comment_loss("[[items]] # Keep both\na = 1\n[[items]] # Keep both\na = 2\n", "[[items]]\na = 3\n", &["items"]);
    }

    #[test]
    fn refuses_losing_a_comment_in_an_ordinary_multiline_array() {
        assert_comment_loss("a=1\nitems = [\n  'old', # Keep this element\n]\n# File footer\n", "a=4\nitems = ['new']\n", &["items"]);
    }

    #[test]
    fn toml_comment_comparison_keeps_decor_and_ignores_hashes_in_strings() {
        let original = "# Header\nitems = ['# A string'] # Inline\n# File footer\n";
        let update = Document::parse(false, "items=['new']").unwrap();
        let merged = merge(Provider::Codex, original, Document::parse(false, original).unwrap(), update).unwrap();
        assert_eq!(toml_comments(original), toml_comments(&merged));
        assert_eq!(toml_comments(original).len(), 3);
    }

    #[test]
    fn oversized_rows_leave_other_settings_available() {
        let root = tempfile::tempdir().unwrap();
        let mut settings = json!({"model":"fixture","permissions":{"allow":vec!["rule"; 257]}, "oversized":"x".repeat(MAX_VALUE + 1)});
        for i in 0..MAX_ROWS {
            settings[format!("z{i:04}")] = json!(i);
        }
        let (_, target, _) = account(root.path(), Provider::Claude, "target", &settings.to_string());
        let view = preview(&target, Provider::Claude, true).unwrap();
        assert_eq!(view["truncated"], true);
        let rows = view["rows"].as_array().unwrap();
        assert_eq!(rows[0]["value"]["data"], "fixture");
        assert_eq!(rows[1]["unavailable"], "tooLarge");
        assert_eq!(rows[2]["unavailable"], "tooLarge");
        let picked =
            select(&target, Provider::Claude, view["revision"].as_str().unwrap(), &BTreeSet::from([key(&["model"])]), Platform::HERE);
        assert!(picked.is_ok());
    }

    #[test]
    fn paste_merges_claude_leaves_and_preserves_literal_dotted_keys() {
        let source = Document::parse(true, r#"{"env":{"COPY":"copy","SKIP":"skip"},"a.b":1,"a":{"b":2}}"#).unwrap();
        let paths = BTreeSet::from([key(&["env", "COPY"]), key(&["a.b"]), key(&["a", "b"])]);
        let selected = source.select(&paths, Platform::Linux, Platform::Linux).unwrap();
        let old = r#"{"env":{"KEEP":"keep"},"a":{"other":3},"a.b":0}"#;
        let target = Document::parse(true, old).unwrap();
        let updates = Document::parse(true, &selected).unwrap();
        assert_eq!(previous(&target.projection(), &key(&["a.b"])).unwrap(), Some(&json!(0)));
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
            assert_eq!(Document::parse(provider == Provider::Claude, malformed).err().as_deref(), Some(INVALID));
            let original = Document::parse(provider == Provider::Claude, original).unwrap();
            assert!(Document::parse(provider == Provider::Claude, patch).is_ok());
            assert_eq!(previous(&original.projection(), &key(&["x"])).err().as_deref(), Some(SHAPE));
        }
        let root = tempfile::tempdir().unwrap();
        let (_, target, _) = account(root.path(), Provider::Claude, "target", r#"{"hooks":{},"falseValue":null}"#);
        let view = preview(&target, Provider::Claude, false).unwrap();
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
            let refusal = portable(&path, &value, from, to).unwrap();
            assert!(refusal.contains(why), "{path:?}: {refusal}");
            assert!(portable(&path, &value, from, from).is_none());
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

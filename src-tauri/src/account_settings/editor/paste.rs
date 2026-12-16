//! One-time transfers through the window's two attachments.
use super::*;
use luna_window::settings_paste::*;
use serde::Deserialize;
use std::collections::BTreeSet;

const INVALID: &str = "The account settings file is malformed.";
const SELECTION: &str = "The selected settings cannot be copied. Open Paste from again.";
const SHAPE: &str = "A selected key would replace a target setting of a different shape.";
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
            let result = apply_at(target, provider, updates, transfer.revision.as_deref(), |updated| {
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
        Request::Select { account, revision, keys, target_platform } => {
            select(&open(&account)?, account.provider, &revision, &keys, target_platform)
        }
        Request::Apply { transfer } => apply(transfer),
    }
}

fn preview(target: &Target, provider: Provider, inbound: bool) -> Result<Value, String> {
    let saved = target.read()?;
    let original = text(provider, &saved)?;
    let doc = Document::parse(provider == Provider::Claude, original)?;
    let view = doc.projection();
    let toml = if provider == Provider::Codex { Some(original.parse::<DocumentMut>().map_err(|_| INVALID)?) } else { None };
    let (entries, mut truncated) = entries(&view);
    let mut rows = Vec::new();
    let mut used = 128;
    let mut public = 0;
    for (key, value) in entries {
        let empty_table = value.as_object().is_some_and(Object::is_empty);
        let unavailable = if private(&key, value).is_some() {
            Some(Unavailable::Private)
        } else if !bounded_value(value) {
            Some(Unavailable::TooLarge)
        } else if inbound && inbound_refusal(&key, value) {
            Some(Unavailable::Secret)
        } else {
            None
        };
        let array_comments = toml.as_ref().and_then(|doc| toml_item(doc, &key)).is_some_and(array_member_comments);
        let value = (unavailable.is_none() && !empty_table && !initially_hidden(&key, value)).then(|| Public {
            data: value.clone(),
            toml_value_hash: doc.toml_text(&key).map(|text| format!("{:x}", Sha256::digest(text.as_bytes()))),
        });
        let mut row = Row { key, value, empty_table, unavailable, array_comments };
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
    bounded_json(&Preview { revision: saved.as_ref().map(paste_revision), rows, truncated })
}

fn select(target: &Target, provider: Provider, revision: &str, keys: &BTreeSet<Key>, to: Platform) -> Result<Value, String> {
    let saved = target.read()?;
    if saved.as_ref().map(paste_revision).as_deref() != Some(revision) {
        return Err(CHANGED.into());
    }
    let doc = Document::parse(provider == Provider::Claude, text(provider, &saved)?)?;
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

fn merge(provider: Provider, original: &str, target: Document, updates: Document) -> Result<String, String> {
    let result = match (target, updates) {
        (Document::Json(mut target), Document::Json(updates)) => {
            for (key, value) in entries(&updates).0 {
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

fn toml_item<'a>(doc: &'a DocumentMut, key: &[String]) -> Option<&'a toml_edit::Item> {
    let (top, rest) = key.split_first()?;
    rest.iter().try_fold(doc.get(top)?, |item, part| item.get(part))
}

fn array_member_comments(item: &toml_edit::Item) -> bool {
    use toml_edit::visit::{self, Visit};
    #[derive(Default)]
    struct Comments(bool);
    impl<'doc> Visit<'doc> for Comments {
        fn visit_table_like(&mut self, table: &'doc dyn toml_edit::TableLike) {
            let comment = |decor: &toml_edit::Decor| {
                [decor.prefix(), decor.suffix()].into_iter().flatten().any(|raw| raw.as_str().is_some_and(|s| s.contains('#')))
            };
            self.0 |= table.iter().any(|(name, item)| {
                table.key(name).is_some_and(|key| comment(key.leaf_decor()) || comment(key.dotted_decor()))
                    || item.as_value().is_some_and(|value| comment(value.decor()))
            });
            visit::visit_table_like(self, table);
        }
    }
    item.as_array_of_tables().is_some_and(|array| {
        let mut comments = Comments::default();
        comments.visit_array_of_tables(array);
        comments.0
    })
}

fn merge_toml(target: &mut dyn toml_edit::TableLike, updates: &dyn toml_edit::TableLike) -> Result<(), String> {
    for (key, item) in updates.iter() {
        let Some(old) = target.get_mut(key) else {
            target.insert(key, item.clone());
            continue;
        };
        if array_member_comments(old) {
            return Err(ARRAY_COMMENTS.into());
        }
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
            assert_eq!(reviewed.review_text(&key(&["model"]), &view["model"]), "\"new\"");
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
        assert_ne!(before_row["toml_value_hash"], after_row["toml_value_hash"]);
        let original = Document::parse(false, "future='1979-05-27'").unwrap();
        let change = Document::parse(false, "future=1979-05-27").unwrap();
        let k = key(&["future"]);
        assert_eq!(original.review_text(&k, &original.projection()["future"]), "\"1979-05-27\"");
        assert_eq!(change.review_text(&k, &change.projection()["future"]), "1979-05-27");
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
            assert_eq!(view["rows"][0]["array_comments"], true);
            let patch = Document::parse(false, "[[items]]\nname='new'").unwrap();
            let error = apply_at(&target, Provider::Codex, patch, view["revision"].as_str(), |_| false).err();
            assert_eq!(error.as_deref(), Some(ARRAY_COMMENTS));
            assert_eq!(std::fs::read_to_string(file).unwrap(), old);
        }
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

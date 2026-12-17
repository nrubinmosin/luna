//! One desired document. Replacing it supersedes all outstanding retries.
//! An account receipt belongs to a name AND an open-directory identity.
use super::{filename, merge::merge, parse, read_file, Dir, Path, Provider, Report, Templates, Value};
use crate::{
    account_settings::{editing_within, sync::codex_copy},
    accounts::{
        guest_provider,
        guest_sync::{identity, Identity, Watch},
    },
};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    io::Write,
    time::Duration,
};

struct Receipt {
    identity: Identity,
    desired: u64,
    rebuilt: bool,
    applied: Option<(u64, [u8; 32])>,
}

#[derive(Default)]
pub(crate) struct Writer {
    desired: Option<(u64, Templates)>,
    receipts: HashMap<String, Receipt>,
    pub blocked: Blocked,
    pub recovery: crate::background::GuestJobs,
}

#[derive(Default, Clone)]
pub(crate) struct Blocked {
    accounts: HashSet<String>,
    providers: HashSet<Provider>,
}

impl Blocked {
    pub fn contains(&self, provider: Provider, path: &str) -> bool {
        self.providers.contains(&provider) || self.accounts.contains(path)
    }
    fn failed(&mut self, report: &mut Report, key: String, path: String) {
        report.failures.push(key);
        self.accounts.insert(path);
    }
}

impl Writer {
    pub fn replace(&mut self, revision: u64, templates: Templates) {
        if !templates.any() {
            self.receipts.clear();
        }
        self.desired = Some((revision, templates));
    }

    pub fn suspend(&mut self) {
        self.desired = None;
    }

    pub fn reconcile(&mut self, volume: &Path) -> Report {
        self.recovery.scan();
        self.blocked = Blocked::default();
        let mut report = Report::default();
        let Some((revision, templates)) = &self.desired else { return report };
        if !templates.any() && !self.recovery.any() {
            return report;
        }
        report.previous_job = self.recovery.any();
        for path in self.recovery.affected() {
            if let Some(path) = path {
                self.blocked.accounts.insert(path.into());
            } else {
                self.blocked.providers.extend([Provider::Claude, Provider::Codex]);
            }
        }
        let Ok(edit) = editing_within(Duration::from_secs(1)) else {
            report.busy = true;
            return report;
        };
        let mut old = std::mem::take(&mut self.receipts);
        for (provider, template) in [(Provider::Claude, &templates.claude), (Provider::Codex, &templates.codex)] {
            if template.is_none() && !report.previous_job {
                continue;
            }
            let mut visit = || -> Result<(), ()> {
                let Some(tree) = guest_provider(volume, provider).map_err(|_| ())? else { return Ok(()) };
                let (mut snapshot, accounts) = tree.sync_snapshot(&identity, Watch::new, Ok(&edit)).map_err(|_| ())?;
                let mut doc = template.clone().unwrap_or_default();
                expand(provider, &mut doc, &volume.join(".luna"))?;
                let hash: [u8; 32] = Sha256::digest(serde_json::to_vec(&doc).map_err(|_| ())?).into();
                for account in accounts {
                    let key = format!("{}/{}", provider.as_str(), account.info.name);
                    if self.recovery.blocks(&account.info.path) {
                        report.pending.push(key);
                        continue;
                    }
                    if template.is_none() {
                        continue;
                    }
                    let Ok(id) = &account.identity else {
                        self.blocked.failed(&mut report, key, account.info.path);
                        continue;
                    };
                    let receipt = self.receipts.entry(key.clone()).or_insert_with(|| {
                        old.remove(&key).filter(|r| r.identity == *id).unwrap_or_else(|| Receipt {
                            identity: id.clone(),
                            desired: *revision,
                            applied: None,
                            rebuilt: false,
                        })
                    });
                    receipt.desired = *revision;
                    if receipt.applied.is_some_and(|(_, h)| h == hash)
                        && snapshot.reopen(&account, &identity).is_ok_and(|dir| {
                            dir.open_file(filename(provider)).is_ok_and(|f| f.is_some_and(|file| Dir::single_link(&file).unwrap_or(false)))
                        })
                    {
                        report.rebuilt |= receipt.rebuilt;
                        receipt.applied = Some((receipt.desired, hash));
                        continue;
                    }
                    let Some(_hold) = crate::account_use::try_hold(&account.info.path) else {
                        report.account_busy = true;
                        if report.pending.len() < Report::LIMIT {
                            report.pending.push(key);
                        } else {
                            report.more = report.more.saturating_add(1);
                        }
                        continue;
                    };
                    let mut copy = || -> Result<bool, ()> {
                        let child = snapshot.reopen(&account, &identity).map_err(|_| ())?;
                        snapshot.check_entries().map_err(|_| ())?;
                        write(&child, provider, &doc)
                    };
                    if let Ok(rebuilt) = copy() {
                        receipt.rebuilt = rebuilt;
                        report.rebuilt |= rebuilt;
                        receipt.applied = Some((receipt.desired, hash));
                    } else {
                        // A failed readback cannot certify even the old contents.
                        report.rebuilt |= receipt.rebuilt;
                        receipt.applied = None;
                        self.blocked.failed(&mut report, key, account.info.path);
                    }
                }
                Ok(())
            };
            if visit().is_err() {
                self.blocked.providers.insert(provider);
                report.failed = true;
            }
        }
        report.sanitize()
    }
}

fn expand(provider: Provider, doc: &mut Value, data: &Path) -> Result<(), ()> {
    let (path, group, list) = match provider {
        Provider::Claude => ("plansDirectory", "permissions", "additionalDirectories"),
        Provider::Codex => ("log_dir", "sandbox_workspace_write", "writable_roots"),
    };
    let folder = |v: &mut Value| -> Result<(), ()> {
        if v.is_null() {
            return Ok(());
        }
        if let Some(relative) = v.as_str().ok_or(())?.strip_prefix("@luna/") {
            if !matches!(relative.split('/').next(), Some("accounts" | "library")) || relative.split('/').any(|p| p == "..") {
                return Err(());
            }
            let base = if relative.split('/').next() == Some("library") { crate::core_volume::root().unwrap_or(data) } else { data };
            *v = Value::String(base.join(relative).to_str().ok_or(())?.into());
        }
        Ok(())
    };
    if let Some(v) = doc.get_mut(path) {
        folder(v)?;
    }
    if let Some(v) = doc.get_mut(group).and_then(|v| v.get_mut(list)) {
        for dir in v.as_array_mut().ok_or(())? {
            if super::marker(dir).is_none() {
                if dir.is_object() {
                    folder(&mut dir["path"])?;
                } else {
                    folder(dir)?;
                }
            }
        }
    }
    Ok(())
}

const RECEIPT: &str = ".luna-template.json";

fn render(provider: Provider, before: Option<&str>, template: &Value, previous: &Value) -> Result<(String, Value), ()> {
    let mut local = before.map(|text| parse(provider, text)).transpose()?.unwrap_or_else(|| serde_json::json!({}));
    let original = local.clone();
    let next = merge(provider, "", local.as_object_mut().ok_or(())?, previous, template)?;
    if let Some(text) = before.filter(|_| local == original) {
        return Ok((text.into(), next));
    }
    let text = match provider {
        Provider::Claude => serde_json::to_string_pretty(&local).map_err(|_| ())?,
        Provider::Codex => {
            let child: toml_edit::DocumentMut = before.unwrap_or_default().parse().map_err(|_| ())?;
            // Leave all unaffected tables in their native TOML form.
            let mut doc = child.clone();
            for (key, _) in child.iter() {
                if local.get(key) != original.get(key) {
                    doc.remove(key);
                }
            }
            local.as_object_mut().ok_or(())?.retain(|key, value| original.get(key) != Some(value));
            let delta: toml_edit::DocumentMut = toml::to_string(&local).map_err(|_| ())?.parse().map_err(|_| ())?;
            for (key, item) in delta.iter() {
                doc.insert(key, item.clone());
            }
            codex_copy(&doc.to_string(), &child).map_err(|_| ())?
        }
    };
    Ok((text, next))
}

fn write(dir: &Dir, provider: Provider, template: &Value) -> Result<bool, ()> {
    commit(dir, provider, template, || Ok(()))
}

// Until the config rename commits, only the previous receipt applies.
// Keep both generations and select by the verified on-disk contents.
fn installed(provider: Provider, saved: &str, config: Option<&str>) -> Option<Value> {
    let v: Value = serde_json::from_str(saved).ok()?;
    let valid = |v: &Value| super::merge::valid(provider, "", v);
    if valid(&v) {
        return Some(v);
    }
    let hash = v["installed"].as_str().filter(|s| super::is_digest(s))?;
    if v.as_object()?.len() != 3 || !valid(&v["previous"]) || !valid(&v["next"]) {
        return None;
    }
    let committed = config.is_some_and(|s| hash == format!("{:x}", Sha256::digest(s)));
    Some(v[if committed { "next" } else { "previous" }].clone())
}

fn commit(dir: &Dir, provider: Provider, template: &Value, mut checkpoint: impl FnMut() -> Result<(), ()>) -> Result<bool, ()> {
    let name = filename(provider);
    let read = |name| read_file(dir, name).map_err(|_| ());
    let before = read(name)?;
    let saved = match read_file(dir, RECEIPT) {
        Ok(value) => value,
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Some(String::new()),
        Err(_) => return Err(()),
    };
    let previous = saved.as_deref().and_then(|s| installed(provider, s, before.as_deref()));
    let rebuilt = saved.is_some() && previous.is_none();
    let previous = previous.unwrap_or_else(|| serde_json::json!({}));
    let (text, next) = render(provider, before.as_deref(), template, &previous)?;
    let receipt = next.to_string();
    let intent = if before.as_ref() == Some(&text) {
        receipt.clone()
    } else {
        serde_json::json!({"installed":format!("{:x}",Sha256::digest(&text)), "previous":previous, "next":next}).to_string()
    };
    if [text.len(), receipt.len(), intent.len()].iter().any(|&len| len as u64 > crate::boundary::SETTINGS_MAX) {
        return Err(());
    }
    for (name, old, new) in [(RECEIPT, saved.as_ref(), &intent), (name, before.as_ref(), &text), (RECEIPT, Some(&intent), &receipt)] {
        dir.sweep_locked_temps(|file| {
            file.strip_prefix(name)
                .and_then(|s| s.strip_prefix('.'))
                .and_then(|s| s.strip_suffix(".tmp"))
                .is_some_and(|hex| hex.len() == 32 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        })
        .map_err(|_| ())?;
        if name != RECEIPT && read(name)?.as_ref() != old {
            return Err(());
        }
        if old != Some(new) {
            let tmp = format!("{name}.{}.tmp", crate::secret::random_hex(16));
            let mut file = dir.create_new(&tmp, true).map_err(|_| ())?;
            let result =
                file.write_all(new.as_bytes()).and_then(|()| file.sync_all()).and_then(|()| dir.rename(dir, &file, &tmp, name, true));
            if result.is_err() {
                dir.remove_file(&file, &tmp);
                return Err(());
            }
            dir.sync().map_err(|_| ())?;
        }
        if read(name)?.as_ref() != Some(new) {
            return Err(());
        }
        checkpoint()?;
    }
    Ok(rebuilt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    // Other account tests intentionally hold the process-wide edit mutex.
    // Wait out only that contention. A provider failure or a missing
    // account must be visible to the assertion on the very first pass.
    fn pass(writer: &mut Writer, volume: &Path) -> Report {
        let start = std::time::Instant::now();
        loop {
            let report = writer.reconcile(volume);
            if !report.busy {
                return report;
            }
            assert!(start.elapsed() < Duration::from_secs(30), "the edit mutex stayed busy");
        }
    }

    #[test]
    fn supersedes_busy_accounts_keeps_local_state_and_applies_to_new_names() {
        let root = tempfile::tempdir().unwrap();
        let volume = root.path();
        let dir = volume.join(".luna/accounts/openai/work");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.toml");
        let old = "[projects.mine]\ntrust_level='trusted'\n[hooks.state.mine]\ntrusted=true\n[mcp_servers.local]\ncommand='local'\n";
        fs::write(&file, old).unwrap();
        let mut writer = Writer::default();
        let set = |model| Templates {
            codex: Some(json!({"model":model})),
            claude: Some(json!({"model":model, "plansDirectory":"@luna/accounts/anthropic/work"})),
        };
        writer.replace(1, set("first"));
        let busy = crate::account_use::running_on(dir.to_str().unwrap());
        assert_eq!(pass(&mut writer, volume).pending, ["codex/work"]);
        writer.replace(2, set("second"));
        assert_eq!(pass(&mut writer, volume).pending, ["codex/work"]);
        assert_eq!(writer.receipts["codex/work"].desired, 2);
        assert!(writer.receipts["codex/work"].applied.is_none());
        assert_eq!(fs::read_to_string(&file).unwrap(), old);
        drop(busy);
        let claude = volume.join(".luna/accounts/anthropic/work");
        fs::create_dir_all(&claude).unwrap();
        let report = pass(&mut writer, volume);
        assert!(report.pending.is_empty() && !report.failed);
        assert_eq!(writer.receipts["codex/work"].applied.unwrap().0, 2);
        let doc = parse(Provider::Codex, &fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(doc["model"], "second");
        assert_eq!(doc["projects"]["mine"]["trust_level"], "trusted");
        assert_eq!(doc["hooks"]["state"]["mine"]["trusted"], true);
        assert_eq!(doc["mcp_servers"]["local"]["command"], "local");
        let settings = claude.join("settings.json");
        let doc: Value = serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
        assert_eq!(doc["plansDirectory"], claude.to_str().unwrap());
        // Unrelated changes do not rewrite the account or need a hold.
        let busy = crate::account_use::running_on(dir.to_str().unwrap());
        writer.replace(3, set("second"));
        assert!(pass(&mut writer, volume).pending.is_empty());
        assert_eq!(writer.receipts["codex/work"].applied.unwrap().0, 3);
        writer.replace(4, set("canceled"));
        assert_eq!(pass(&mut writer, volume).pending, ["codex/work"]);
        writer.replace(5, Templates::default());
        drop(busy);
        assert!(pass(&mut writer, volume).pending.is_empty());
        assert!(fs::read_to_string(&file).unwrap().contains("second"));
        writer.replace(6, set("last"));
        assert!(pass(&mut writer, volume).pending.is_empty());
        fs::remove_file(&settings).unwrap();
        assert!(!pass(&mut writer, volume).failed);
        assert!(settings.exists());
        fs::remove_file(settings).unwrap();
        let renamed = claude.with_file_name("renamed");
        fs::rename(&claude, &renamed).unwrap();
        assert!(pass(&mut writer, volume).pending.is_empty());
        assert!(renamed.join("settings.json").exists());
        assert!(!writer.receipts.contains_key("claude/work"));
        assert_eq!(writer.receipts["claude/renamed"].applied.unwrap().0, 6);
    }

    #[test]
    fn sweeps_only_own_stale_temps_and_refuses_a_linked_receipt() {
        let root = tempfile::tempdir().unwrap();
        let dir = Dir::open_itself(root.path()).unwrap();
        let temp = root.path().join(format!("settings.json.{}.tmp", "a".repeat(32)));
        let other = root.path().join("settings.json.user.tmp");
        for file in [&temp, &other] {
            fs::File::create(file).unwrap().set_modified(std::time::SystemTime::UNIX_EPOCH).unwrap();
        }
        write(&dir, Provider::Claude, &json!({"model":"one"})).unwrap();
        assert!(!temp.exists() && other.exists());
        fs::hard_link(root.path().join(RECEIPT), root.path().join("alias")).unwrap();
        assert!(write(&dir, Provider::Claude, &json!({"model":"two"})).is_err());
        assert!(fs::read_to_string(root.path().join("settings.json")).unwrap().contains("one"));
    }

    #[test]
    fn refuses_linked_or_invalid_child_without_erasing_it() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("settings.json");
        let dir = Dir::open_itself(root.path()).unwrap();
        fs::write(&path, "{").unwrap();
        assert!(write(&dir, Provider::Claude, &json!({})).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{");
        fs::write(&path, "{}").unwrap();
        fs::hard_link(&path, root.path().join("two")).unwrap();
        assert!(write(&dir, Provider::Claude, &json!({"model":"new"})).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{}");
    }

    #[test]
    fn skipped_is_not_deleted_and_only_owned_entries_retire_across_restarts() {
        let root = tempfile::tempdir().unwrap();
        let dir = Dir::open_itself(root.path()).unwrap();
        let path = root.path().join("settings.json");
        let local = json!({"permissions":{"deny":["Read(.secret)","Read(local)"],"additionalDirectories":["local"]},
            "plansDirectory":"mine","statusLine":{"command":"local"},
            "hooks":{"Stop":[{"matcher":"m","hooks":[{"type":"command","command":"keep"}]}]}});
        fs::write(&path, local.to_string()).unwrap();
        let read = || parse(Provider::Claude, &fs::read_to_string(&path).unwrap()).unwrap();
        write(&dir, Provider::Claude, &json!({})).unwrap();
        assert_eq!(read(), local);
        let mut template = json!({"model":"new","plansDirectory":null,"permissions":{"deny":["Read(.secret)","Read(template)"],"additionalDirectories":[null,"extra"]},
            "hooks":{"Stop":[{"matcher":"m","hooks":[null,{"type":"command","command":"incoming"}]}]}});
        write(&dir, Provider::Claude, &template).unwrap();
        assert_eq!(read()["permissions"]["deny"], json!(["Read(.secret)", "Read(local)", "Read(template)"]));
        assert_eq!(read()["permissions"]["additionalDirectories"], json!(["local", "extra"]));
        assert_eq!(read()["hooks"]["Stop"].as_array().unwrap().len(), 2);
        template["model"] = Value::Null;
        template["permissions"]["additionalDirectories"][1] = json!({"skip":super::super::digest(&json!("extra"))});
        write(&dir, Provider::Claude, &template).unwrap();
        assert_eq!(read()["model"], "new");
        assert_eq!(read()["permissions"]["additionalDirectories"], json!(["local", "extra"]));
        write(&dir, Provider::Claude, &json!({})).unwrap();
        assert_eq!(read(), local);
    }

    #[test]
    fn granular_approval_and_guest_writable_roots_survive_projection() {
        let root = tempfile::tempdir().unwrap();
        let dir = Dir::open_itself(root.path()).unwrap();
        let path = root.path().join("config.toml");
        fs::write(&path, "[sandbox_workspace_write]\nwritable_roots=['/srv']\n[hooks.state.mine]\ntrusted=true\n").unwrap();
        let policy = json!({"granular":{"rules":true,"sandbox_approval":false,"mcp_elicitations":true}});
        let template = json!({"approval_policy":policy,"sandbox_workspace_write":{"writable_roots":["shared"]}});
        assert!(Templates { claude: None, codex: Some(template.clone()) }.valid());
        let read = || parse(Provider::Codex, &fs::read_to_string(&path).unwrap()).unwrap();
        write(&dir, Provider::Codex, &template).unwrap();
        assert_eq!(read()["approval_policy"], policy);
        assert_eq!(read()["sandbox_workspace_write"]["writable_roots"], json!(["/srv", "shared"]));
        write(&dir, Provider::Codex, &json!({"approval_policy":null})).unwrap();
        assert_eq!(read()["approval_policy"], policy);
        assert_eq!(read()["sandbox_workspace_write"]["writable_roots"], json!(["/srv"]));
        assert_eq!(read()["hooks"]["state"]["mine"]["trusted"], true);
    }

    #[test]
    fn uncommitted_or_locally_edited_scalars_never_become_owned() {
        for step in 1..=3 {
            let root = tempfile::tempdir().unwrap();
            let dir = Dir::open_itself(root.path()).unwrap();
            let file = root.path().join("settings.json");
            fs::write(&file, r#"{"model":"mine"}"#).unwrap();
            let mut left = step;
            assert!(commit(&dir, Provider::Claude, &json!({"model":"parent","effortLevel":"high"}), || {
                left -= 1;
                (left != 0).then_some(()).ok_or(())
            })
            .is_err());
            if step == 1 {
                // Even a later local value identical to the uncommitted
                // proposal must not be retired.
                fs::write(&file, r#"{"model":"mine","effortLevel":"high","other":true}"#).unwrap();
            }
            write(&dir, Provider::Claude, &json!({})).unwrap();
            let doc = parse(Provider::Claude, &fs::read_to_string(&file).unwrap()).unwrap();
            assert_eq!(doc["model"], "mine");
            assert_eq!(doc.get("effortLevel").is_some(), step == 1);
            write(&dir, Provider::Claude, &json!({"plansDirectory":"shared"})).unwrap();
            fs::write(&file, r#"{"plansDirectory":"edited"}"#).unwrap();
            for template in [json!({"plansDirectory":"new"}), json!({})] {
                write(&dir, Provider::Claude, &template).unwrap();
                assert_eq!(parse(Provider::Claude, &fs::read_to_string(&file).unwrap()).unwrap()["plansDirectory"], "edited");
            }
        }
    }

    #[test]
    fn interrupted_ownership_changes_retire_old_and_new_allows() {
        for step in 1..=3 {
            for retry in [false, true] {
                let root = tempfile::tempdir().unwrap();
                let dir = Dir::open_itself(root.path()).unwrap();
                let path = root.path().join("settings.json");
                let local = json!({"permissions":{"allow":["local"]}});
                fs::write(&path, local.to_string()).unwrap();
                let old = json!({"permissions":{"allow":["local","old"]}});
                let new = json!({"permissions":{"allow":["local","new"]}});
                write(&dir, Provider::Claude, &old).unwrap();
                let mut left = step;
                assert!(commit(&dir, Provider::Claude, &new, || {
                    left -= 1;
                    if left == 0 {
                        Err(())
                    } else {
                        Ok(())
                    }
                })
                .is_err());
                if retry {
                    write(&dir, Provider::Claude, &new).unwrap();
                }
                write(&dir, Provider::Claude, &json!({})).unwrap();
                assert_eq!(parse(Provider::Claude, &fs::read_to_string(&path).unwrap()).unwrap(), local);
            }
        }
    }

    #[test]
    fn skips_do_not_shift_ownership_between_rules_groups_handlers_or_folders() {
        use super::super::{project, Paths, Skips};
        let root = tempfile::tempdir().unwrap();
        let dir = Dir::open_itself(root.path()).unwrap();
        let path = root.path().join("settings.json");
        let a = json!({"type":"command","command":"echo a"});
        let b = json!({"type":"command","command":"echo b"});
        let mut first = json!({"permissions":{"allow":["A","B"],"additionalDirectories":["relative","D:/root/x"]},
            "hooks":{"Stop":[{"matcher":"one","hooks":[a]},{"matcher":"two","hooks":[a,b]}]}});
        project(Provider::Claude, &mut first, &Paths { key: b"test", accounts: "D:/root", library: None }, &mut Skips::new()).unwrap();
        expand(Provider::Claude, &mut first, root.path()).unwrap();
        write(&dir, Provider::Claude, &first).unwrap();
        let mut changed = json!({"permissions":{"allow":["Edit(//e/f)"],"additionalDirectories":["D:/root/x"]},
            "hooks":{"Stop":[{"matcher":"two","hooks":[b]}]}});
        let paths = Paths { key: b"test", accounts: "E:/root", library: None };
        project(Provider::Claude, &mut changed, &paths, &mut Skips::new()).unwrap();
        changed["hooks"]["Stop"][0]["hooks"][0] = paths.skipped(&json!(["two", b]));
        assert_eq!(changed["permissions"]["additionalDirectories"][0]["skip"], paths.source(&json!("D:/root/x")));
        assert!(Templates { claude: Some(changed.clone()), codex: None }.valid());
        write(&dir, Provider::Claude, &changed).unwrap();
        let doc = parse(Provider::Claude, &fs::read_to_string(&path).unwrap()).unwrap();
        assert!(doc["permissions"]["allow"].is_null());
        assert_eq!(doc["permissions"]["additionalDirectories"], json!([root.path().join("accounts/x")]));
        assert_eq!(doc["hooks"]["Stop"], json!([{"matcher":"two","hooks":[b]}]));
    }

    #[test]
    fn corrupt_receipt_rebuild_is_conservative_and_visible_on_the_next_poll() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(".luna/accounts/anthropic/a");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        let oversize = " ".repeat(crate::boundary::SETTINGS_MAX as usize + 1);
        for bad in ["{", r#"{"permissions":{"allow":[3]}}"#, &oversize] {
            fs::write(dir.join(RECEIPT), bad).unwrap();
            fs::write(&file, r#"{"permissions":{"allow":["mine"]}}"#).unwrap();
            let mut writer = Writer::default();
            writer.replace(1, Templates { claude: Some(json!({"model":"new"})), codex: None });
            for _ in 0..2 {
                let r = pass(&mut writer, root.path());
                assert!(r.rebuilt && !r.failed);
            }
            writer.replace(2, Templates { claude: Some(json!({"model":"clean"})), codex: None });
            let r = pass(&mut writer, root.path());
            assert!(!r.rebuilt && !r.failed);
            let doc = parse(Provider::Claude, &fs::read_to_string(&file).unwrap()).unwrap();
            assert_eq!(doc["model"], "clean");
            assert_eq!(doc["permissions"]["allow"], json!(["mine"]));
        }
    }

    #[test]
    fn previous_jobs_hold_only_affected_accounts_and_block_their_resumes() {
        let root = tempfile::tempdir().unwrap();
        let accounts = root.path().join(".luna/accounts/anthropic");
        for name in ["held", "ready"] {
            fs::create_dir_all(accounts.join(name)).unwrap();
        }
        let held = accounts.join("held");
        let mut w = Writer { recovery: serde_json::from_value(json!({"pending":[{"account":held}]})).unwrap(), ..Default::default() };
        w.replace(1, Templates { claude: Some(json!({"model":"new"})), codex: None });
        let r = pass(&mut w, root.path());
        assert!(r.previous_job && !r.waiting() && r.pending == ["claude/held"]);
        assert!(w.blocked.contains(Provider::Claude, held.to_str().unwrap()));
        assert!(!held.join("settings.json").exists());
        assert!(accounts.join("ready/settings.json").exists());
        w.recovery = Default::default();
        assert!(!pass(&mut w, root.path()).waiting());
        assert!(held.join("settings.json").exists());
    }

    #[test]
    fn a_bad_account_blocks_only_its_own_resumes() {
        let root = tempfile::tempdir().unwrap();
        let accounts = root.path().join(".luna/accounts/anthropic");
        for name in ["bad", "good"] {
            fs::create_dir_all(accounts.join(name)).unwrap();
        }
        fs::write(accounts.join("bad/settings.json"), "{").unwrap();
        let mut w = Writer::default();
        w.replace(1, Templates { claude: Some(json!({"model":"new"})), codex: None });
        let r = pass(&mut w, root.path());
        assert!(r.failed && r.failures == ["claude/bad"]);
        assert!(w.blocked.contains(Provider::Claude, accounts.join("bad").to_str().unwrap()));
        assert!(!w.blocked.contains(Provider::Claude, accounts.join("good").to_str().unwrap()));
        assert!(fs::read_to_string(accounts.join("good/settings.json")).unwrap().contains("new"));
    }
}

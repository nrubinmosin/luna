//! MCP access is always to the calling core's Library. No request names
//! a source path, an environment, a submitting session, or a decision.
use super::*;
use crate::settings::RunsOn;
use serde_json::{json, Value};

type Diagnostics = BTreeMap<String, &'static str>;

pub(super) fn read_source(dirs: &Dirs) -> Result<(Option<Dir>, Manifest, Diagnostics)> {
    let Some(root) = verified_root(dirs)? else { return Ok((None, absent(dirs), BTreeMap::new())) };
    let (manifest, reasons) = inventory(&root, incarnation(dirs, &root)?)?;
    #[cfg(target_os = "linux")]
    let (manifest, reasons) = if crate::core_volume::root().is_some() {
        let (mut manifest, mut reasons) = (manifest, reasons);
        guest::unexclude_deleted(dirs, &root, &mut manifest)?;
        reasons.retain(|key, _| manifest.skipped.contains(key));
        (manifest, reasons)
    } else {
        (manifest, reasons)
    };
    if !root.same_directory(&dirs.open_root()?) {
        return Err(CHANGED.into());
    }
    Ok((Some(root), manifest, reasons))
}

pub(crate) fn list() -> std::result::Result<Value, String> {
    // Never read, they do not say where the library is or who gets what of it.
    crate::settings::known()?;
    let _guard = super::super::lock_to_read();
    list_at(&Dirs::current()).map_err(|e| e.to_string())
}

fn list_at(dirs: &Dirs) -> Result<Value> {
    let (_, current, excluded) = read_source(dirs)?;
    let settings = crate::settings::get().library;
    let guest = crate::core_volume::root().is_some();
    #[cfg(target_os = "linux")]
    let pending = if guest { guest::pending_keys(dirs, &current)? } else { host::pending_keys(dirs)? };
    #[cfg(not(target_os = "linux"))]
    let pending = host::pending_keys(dirs)?;
    let mut keys: BTreeSet<_> = current.hashes.keys().chain(excluded.keys()).collect();
    if !guest {
        keys.extend(&pending);
    }
    let rows = keys
        .into_iter()
        .map(|key| {
            let (kind, name) = match key.split_once('/') {
                Some(("skills", name)) => ("skill", name),
                Some(("instructions", name)) => ("instructions", name.strip_suffix(".md").unwrap_or(name)),
                Some(("system", name)) => ("system", name),
                _ => ("", key.as_str()),
            };
            let roles = match kind {
                "skill" => super::super::skill_audience(&settings, name).roles(),
                "instructions" => super::super::instructions_audience(&settings, name).roles(),
                "system" => match name {
                    system::ENVIRONMENT => crate::settings::Role::ALL.to_vec(),
                    system::ROLE_LEAD => vec![crate::settings::Role::Lead],
                    system::ROLE_HELPER => vec![crate::settings::Role::Helper],
                    _ => vec![crate::settings::Role::Lead, crate::settings::Role::Helper],
                },
                _ => vec![],
            };
            let (shown_key, shown_name) =
                if item(key).is_ok() { (key.to_string(), name.to_string()) } else { (host::escaped(key), host::escaped(name)) };
            let mut row = json!({
                "key":shown_key, "kind":kind, "name":shown_name,
                "roles":roles, "version":current.hashes.get(key), "pending":pending.contains(key)
            });
            let runs_on = match kind {
                "skill" => settings.runs_on.skill_on(name),
                "instructions" => settings.runs_on.instructions_on(name),
                _ if name == system::ENVIRONMENT => RunsOn::Environments,
                _ => RunsOn::Both,
            };
            if runs_on != RunsOn::Both {
                row["runsOn"] = json!(runs_on);
            }
            if let Some(reason) = excluded.get(key) {
                row["excluded"] = json!(reason);
            }
            row
        })
        .collect::<Vec<_>>();
    Ok(json!({"items":rows}))
}

fn file_name(key: &str, path: Option<&str>) -> Result<String> {
    let (kind, name) = item(key)?;
    let default = match kind {
        Kind::Skill => "SKILL.md",
        Kind::System => "TEXT.md",
        Kind::Instructions => name,
    };
    match (kind, path) {
        (Kind::Skill, path) => {
            let path = path.unwrap_or(default);
            Names::default().check(path)?;
            Ok(path.into())
        }
        (_, Some(path)) if path != default => Err("path does not name this item's file".into()),
        _ => Ok(String::new()),
    }
}

fn display_path<'a>(key: &'a str, path: &'a str) -> &'a str {
    if !path.is_empty() {
        path
    } else if key.starts_with("system/") {
        "TEXT.md"
    } else {
        key.split_once('/').map_or(key, |(_, name)| name)
    }
}

pub(crate) fn get(key: &str, path: Option<&str>) -> std::result::Result<Value, String> {
    let _guard = super::super::lock_to_read();
    get_at(&Dirs::current(), key, path).map_err(|e| e.to_string())
}

/// An item and one file's text. A system text here is one the person has a
/// text of their own for: where it says something else than Luna's, or cannot
/// be given, Luna's own comes with it, so that a newer Luna's words are not
/// lost to whoever rewrites it.
fn get_at(dirs: &Dirs, key: &str, path: Option<&str>) -> Result<Value> {
    let mut found = item_at(dirs, key, path)?;
    if let Some(name) = key.strip_prefix("system/") {
        let same = match found["text"].as_str() {
            Some(text) => system::says_lunas(name, text)?,
            None => false,
        };
        if !same {
            found["luna"] = json!(system::luna_text(name)?);
        }
    }
    Ok(found)
}

fn item_at(dirs: &Dirs, key: &str, path: Option<&str>) -> Result<Value> {
    let path = file_name(key, path)?;
    let (root, current, reasons) = read_source(dirs)?;
    let path_name = display_path(key, &path);
    if let Some(reason) = reasons.get(key) {
        let files = file_sizes(root.as_ref().ok_or(INVALID)?, key).unwrap_or_default();
        return Ok(json!({
            "key":key, "version":null, "excluded":reason,
            "files":files.iter().map(|(p, n)| json!({"path":display_path(key,p), "size":n})).collect::<Vec<_>>()
        }));
    }
    let content = current.items.get(key).ok_or("Library item was not found. Use luna_library_list.")?;
    let mut files = Vec::new();
    let mut read = None;
    for (name, encoded) in &content.0 {
        let bytes = STANDARD.decode(encoded)?;
        files.push(json!({"path":display_path(key,name), "size":bytes.len()}));
        // One too long for an answer goes to a file as it is answered (mcp/size.rs).
        if *name == path {
            read = host::decode(&bytes);
        }
    }
    if !content.0.contains_key(&path) {
        return Err("path was not found in this Library item".into());
    }
    let mut result = json!({"key":key, "version":current.hashes[key], "files":files, "path":path_name});
    if let Some(text) = read {
        result["text"] = json!(text);
    }
    Ok(result)
}

pub(super) struct Change {
    key: String,
    base: String,
    // None deletes the item. A null value deletes just that file.
    files: Option<BTreeMap<String, Option<String>>>,
}

impl Change {
    pub(super) fn parse(args: &Value) -> Result<Self> {
        let key = args["key"].as_str().ok_or("key is required")?;
        item(key)?;
        let base = args["base"].as_str().unwrap_or_default();
        if args["base"].as_str().is_some() && !hex(base, 64) {
            return Err("`base` takes the version from luna_library_get; omit it for a new item".into());
        }
        let files = match args["action"].as_str() {
            Some("delete") if args["files"].is_null() => None,
            Some("delete") => return Err("`files` is only for write; leave it out".into()),
            Some("write") => {
                let edits = args["files"].as_array().ok_or("files is required for write")?;
                if edits.is_empty() || edits.len() > MAX_FILES {
                    return Err("`files` takes between 1 and 4,096 changes".into());
                }
                let mut files = BTreeMap::new();
                for entry in edits {
                    let obj = entry.as_object().ok_or("`files` takes a list of objects with path and text")?;
                    if obj.keys().any(|k| k != "path" && k != "text") {
                        return Err("a file change takes only `path` and `text`".into());
                    }
                    let path = entry["path"].as_str().ok_or("path is required for each file change")?;
                    let path = file_name(key, Some(path))?;
                    let text = match obj.get("text") {
                        Some(Value::Null) => None,
                        Some(Value::String(text)) if text.len() <= MAX_FILE => Some(STANDARD.encode(text)),
                        Some(Value::String(_)) => return Err("`text` exceeds the 1 MiB Library file limit".into()),
                        _ => return Err("`text` is required for each file change; use null to remove a file".into()),
                    };
                    if files.insert(path, text).is_some() {
                        return Err("`files` names the same path more than once".into());
                    }
                }
                Some(files)
            }
            _ => return Err("`action` takes write or delete".into()),
        };
        Ok(Self { key: key.into(), base: base.into(), files })
    }

    pub(super) fn edit(self, current: &Manifest, proposal: Proposal) -> Result<Return> {
        let Self { key, base, files } = self;
        if current.excluded(&key) {
            return Err("This Library item is excluded. Read luna_library_list for the reason.".into());
        }
        if current.hashes.get(&key).map_or("", String::as_str) != base || current.other_spelling(&key).is_some() {
            let version = current.hashes.get(&key).or_else(|| current.other_spelling(&key).map(|(_, v)| v));
            let name = current.other_spelling(&key).map_or(key.as_str(), |(name, _)| name);
            return Err(format!(
                "Library base is no longer current. Current version for {name} is {}. Read it again before proposing.",
                version.map_or("none (item absent)", String::as_str)
            )
            .into());
        }
        let old = current.items.get(&key);
        let bytes = files.map(|files| {
            let mut part = old.cloned().unwrap_or_default();
            for (path, text) in files {
                if let Some(text) = text {
                    part.0.insert(path, text);
                } else {
                    part.0.remove(&path);
                }
            }
            part
        });
        let mut expected = current.items.clone();
        if let Some(bytes) = &bytes {
            bytes.checked(&key)?;
            if let Some(why) = brings(old, Some(bytes))?.refused_to_session() {
                return Err(why.into());
            }
            expected.insert(key.clone(), bytes.clone());
        } else {
            expected.remove(&key);
        }
        let expected = Manifest::from_items(current.source.clone(), expected);
        expected.validate()?;
        let wire = expected.items.iter().try_fold(0, |total, (key, part)| -> Result<_> { Ok(total + item_wire_size(key, part)?) })?;
        if wire > MAX_INVENTORY_WIRE {
            return Err("The proposal would exceed the Library snapshot limit.".into());
        }
        let op = Operation {
            id: crate::secret::random_hex(16),
            source: current.source.clone(),
            submitted: digest(bytes.as_ref()),
            key,
            from: None,
            base,
            proposal: Some(proposal),
            attribution: None,
        };
        op.validate(bytes.as_ref())?;
        Ok(Return { op, bytes })
    }
}

/// What a proposal asks of its arguments alone, before the Library is read: a
/// failure here is the caller's own mistake.
pub(crate) fn proposal_fits(args: &Value) -> std::result::Result<(), String> {
    proposed(args).map(drop)
}

fn proposed(args: &Value) -> std::result::Result<(Change, &str), String> {
    let change = Change::parse(args).map_err(|e| e.to_string())?;
    let why = args["why"].as_str().ok_or("why is required")?;
    if why.chars().count() > 500 {
        return Err("`why` takes at most 500 characters".into());
    }
    Ok((change, why))
}

pub(crate) fn propose(caller: &str, args: &Value) -> std::result::Result<Value, String> {
    let (change, why) = proposed(args)?;
    let proposal = Proposal { session: caller.into(), label: crate::agents::shown(caller).chars().take(120).collect(), why: why.into() };
    #[cfg(target_os = "linux")]
    if crate::core_volume::root().is_some() {
        let result = {
            let _guard = super::super::lock()?;
            guest::propose(&Dirs::current(), change, proposal).map_err(|e| e.to_string())
        };
        save_point();
        let (preserved, reverted) = result?;
        let mut status = if reverted {
            "The item returned to its exchange base in this environment. The pending edit will be withdrawn. Nothing changed on This PC."
                .to_owned()
        } else {
            "The change took effect in this environment and awaits the operator's Library Review. Nothing changed on This PC.".to_owned()
        };
        if preserved {
            status.push_str(" Only Library files were removed. Local files such as .git and folders were left in place.");
        }
        return Ok(json!({"status":status}));
    }
    let id = host::propose(change, proposal).map_err(|e| e.to_string())?;
    Ok(match id {
        Some(id) => json!({"id":id,"status":"This proposal awaits the operator's Library Review. Nothing changed on This PC."}),
        None => json!({"status":"The pending edit was withdrawn. Nothing changed on This PC."}),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::testkit::{link_dir, unlink_dir, Fixture};
    use std::fs;

    #[test]
    fn mcp_library_paths_and_patches_are_checked_as_exchange_items() {
        let current = Manifest::empty();
        let author = Proposal { session: "one".into(), label: "One".into(), why: "test".into() };
        let args = |key, path| json!({"key":key,"action":"write","files":[{"path":path,"text":"hello"}]});
        for key in
            ["../secret", "skills/../secret", "skills/NUL.txt", "instructions/a.md:stream", "C:/file", "system/arbitrary", "hooks/guard"]
        {
            assert!(Change::parse(&args(key, "SKILL.md")).is_err(), "{key}");
        }
        for path in ["../secret", "/top", "C:/file", "\\server\\path", "data/a:stream", "a/.git/x", "a/COM¹.txt"] {
            assert!(Change::parse(&args("skills/demo", path)).is_err(), "{path}");
            assert!(file_name("skills/demo", Some(path)).is_err(), "{path}");
        }
        // A hook would run without asking: no session proposes one.
        for (action, files) in [("write", args("hooks/guard", "guard.sh")["files"].clone()), ("delete", Value::Null)] {
            let hook = json!({"key":"hooks/guard","action":action,"files":files,"why":"test"});
            assert!(propose("test", &hook).is_err(), "{action}");
        }
        let collision = json!({"key":"skills/demo","action":"write","files":[
            {"path":"SKILL.md","text":"hello"},{"path":"a/one","text":"one"},{"path":"A/two","text":"two"}
        ]});
        assert!(Change::parse(&collision).unwrap().edit(&current, author.clone()).is_err());
        assert!(Change::parse(&args("skills/demo", "notes.md")).unwrap().edit(&current, author).is_err());
        assert!(Change::parse(&json!({"key":"skills/demo","action":"write","files":[{"path":"SKILL.md"}]})).is_err());
        let too_long = json!({"key":"skills/demo","action":"write","files":[{"path":"SKILL.md","text":"ok"}],"why":"é".repeat(501)});
        assert_eq!(propose("test", &too_long).unwrap_err(), "`why` takes at most 500 characters");
    }

    #[test]
    fn mcp_library_reads_binary_and_large_sizes_and_never_follows_a_link() {
        let f = Fixture::new("tools-read");
        fs::create_dir(&f.dirs.data).unwrap();
        f.skill("demo", "Read me");
        let demo = f.dirs.skills().join("demo");
        fs::write(demo.join("image"), [0, 255]).unwrap();
        fs::write(demo.join("large"), vec![b'a'; MAX_FILE]).unwrap();
        let found = get_at(&f.dirs, "skills/demo", None).unwrap();
        assert!(found["text"].as_str().unwrap().contains("Read me"));
        assert_eq!(found["version"], source(&f.dirs).unwrap().1.hashes["skills/demo"]);
        for (path, text) in [("image", None), ("large", Some(MAX_FILE))] {
            let found = get_at(&f.dirs, "skills/demo", Some(path)).unwrap();
            assert_eq!(found["text"].as_str().map(str::len), text, "any text whole, and nothing of a binary file");
            assert!(found["files"].as_array().unwrap().iter().any(|file| file["path"] == path && file["size"].as_u64().unwrap() > 0));
        }
        fs::write(demo.join("large"), vec![b'a'; MAX_FILE + 1]).unwrap();
        let excluded = get_at(&f.dirs, "skills/demo", Some("large")).unwrap();
        assert!(excluded["version"].is_null());
        assert!(excluded.get("text").is_none());
        assert!(excluded["files"].as_array().unwrap().iter().any(|file| file["path"] == "large" && file["size"] == MAX_FILE + 1));
        let outside = f.base.join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("SKILL.md"), "private").unwrap();
        let link = f.dirs.skills().join("linked");
        link_dir(&link, &outside);
        let rows = list_at(&f.dirs).unwrap();
        assert!(rows["items"].as_array().unwrap().iter().any(|row| row["key"] == "skills/linked" && row["excluded"].is_string()));
        let refused = get_at(&f.dirs, "skills/linked", None).unwrap();
        assert!(refused["files"].as_array().unwrap().is_empty());
        assert!(refused.get("text").is_none());
        unlink_dir(&link);
    }

    #[test]
    fn a_changed_system_text_is_read_beside_lunas_own() {
        let f = Fixture::new("tools-system");
        fs::create_dir(&f.dirs.data).unwrap();
        let own = system::luna_text(system::ROLE_LEAD).unwrap();
        assert!(get_at(&f.dirs, "system/role-lead", None).is_err(), "nothing of it is in the Library");
        let changed = f.dirs.root.join("system/role-lead");
        fs::create_dir_all(&changed).unwrap();
        fs::write(changed.join("TEXT.md"), "Lead as I say.").unwrap();
        let found = get_at(&f.dirs, "system/role-lead", None).unwrap();
        assert_eq!((&found["text"], &found["luna"]), (&json!("Lead as I say."), &json!(own)));
        // Saved back to Luna's words, by an editor with line ends of its own too.
        for same in [own.to_owned(), own.replace("\r\n", "\n").replace('\n', "\r\n")] {
            fs::write(changed.join("TEXT.md"), &same).unwrap();
            let found = get_at(&f.dirs, "system/role-lead", None).unwrap();
            assert!(found["text"] == json!(same) && found.get("luna").is_none(), "{found}");
        }
        // One that will not do is not served, and Luna's own is what is.
        fs::write(changed.join("TEXT.md"), [0xff, 0xfe]).unwrap();
        let found = get_at(&f.dirs, "system/role-lead", None).unwrap();
        assert!(found.get("text").is_none() && found["luna"] == json!(own), "{found}");
        f.skill("demo", "Read me");
        assert!(get_at(&f.dirs, "skills/demo", None).unwrap().get("luna").is_none());
    }
}

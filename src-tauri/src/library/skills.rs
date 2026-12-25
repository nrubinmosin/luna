//! The library's skills and instructions files as it holds them: read, checked
//! fit to lay out (a skill only by what copying it takes), and named.

use super::*;
use crate::held::{Dir, EntryKind};
use std::io::Read;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SkillInfo {
    pub name: String,
    pub description: String,
    /// Why it is laid out nowhere: its folder will not read, holds no
    /// SKILL.md, or is named what no folder can be.
    pub problem: Option<String>,
    /// The accounts it goes into, wherever no folder says otherwise.
    pub accounts: Reach,
    /// Whose sessions it is for (audience.rs).
    pub audience: Audience,
    /// Where it runs (runs_on.rs).
    pub runs_on: RunsOn,
    /// What it does beyond its text (skill_runs.rs).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<luna_window::dto::SkillRun>,
}

/// A name both CLIs take for a skill, and the only kind Luna makes a folder
/// of; instructions are named the same way, for one rule in the window.
pub(super) fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 64 {
        return Err("A name is 1 to 64 characters".into());
    }
    if !name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') || name.starts_with('-') {
        return Err("A name is lowercase letters, digits and hyphens".into());
    }
    Ok(())
}

/// A name Luna can make a folder of, on any platform the library may be read
/// on: what a skill's folder is called, and all Luna asks of it. Whether the
/// CLIs take the name is theirs to say.
pub(super) fn check_skill_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.trim() != name {
        return Err("A name is not empty and has no space at either end".into());
    }
    if name.len() > 255 {
        return Err("A name is 255 bytes at most".into());
    }
    // A leading dot is a folder the library does not list (`read_skills`).
    if name.starts_with('.') || name.ends_with('.') {
        return Err("A name neither starts nor ends with a dot".into());
    }
    if name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')) {
        return Err("A name has none of / \\ : * ? \" < > | in it".into());
    }
    let stem = name.split('.').next().unwrap_or_default().to_ascii_lowercase();
    let reserved = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.ends_with(|c: char| c.is_ascii_digit()));
    if reserved {
        return Err(format!("{name} is a name Windows keeps for itself"));
    }
    Ok(())
}

/// `name` and `description` from SKILL.md's front matter — what both CLIs
/// need of it — as plain strings: quoted, folded (`>`) and literal (`|`)
/// values and indented continuation lines all read.
pub(super) fn front_matter(text: &str) -> Result<(Option<String>, Option<String>), String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return Err("SKILL.md does not open with front matter (a --- line)".into());
    }
    let mut keys: BTreeMap<&str, (String, bool)> = BTreeMap::new();
    let mut current: Option<&str> = None;
    for line in lines {
        if line.trim_end() == "---" {
            let get = |k: &str| {
                keys.get(k).map(|(v, _)| {
                    let v = v.trim();
                    let unquoted = (v.len() >= 2
                        && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\''))))
                    .then(|| &v[1..v.len() - 1]);
                    unquoted.unwrap_or(v).to_string()
                })
            };
            return Ok((get("name"), get("description")));
        }
        if line.starts_with([' ', '\t']) || line.trim().is_empty() {
            if let Some((value, literal)) = current.and_then(|k| keys.get_mut(k)) {
                if !line.trim().is_empty() {
                    if !value.is_empty() {
                        value.push(if *literal { '\n' } else { ' ' });
                    }
                    value.push_str(line.trim());
                }
            }
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            current = None;
            continue;
        };
        let value = value.trim();
        let (value, literal) = match value {
            ">" | ">-" | ">+" => ("", false),
            "|" | "|-" | "|+" => ("", true),
            v => (v, false),
        };
        current = Some(key.trim());
        keys.insert(key.trim(), (value.to_string(), literal));
    }
    Err("SKILL.md's front matter is never closed (a second --- line)".into())
}

/// The `description` in SKILL.md's front matter, to show beside the skill's
/// name, as plain text. Best effort and display only: a file with no front
/// matter, or none that closes, shows no description and is laid out all the
/// same.
fn description(text: &str) -> String {
    front_matter(text).ok().and_then(|(_, d)| d).unwrap_or_default()
}

/// SKILL.md's text with its front matter's `name` made `to`, where it said
/// `from` (quoted, folded or literal): every `name:` key of the front matter
/// becomes one plain line, the lines its value went on over dropped, and
/// what comes of it is read again and must say `to`. Ok(None) where the
/// front matter says another name or does not read: the folder alone is
/// renamed then, and the check says what the file says. Err where it says
/// `from` and could not be made to say `to`: nothing is renamed then.
pub(super) fn renamed(text: &str, from: &str, to: &str) -> Result<Option<String>, String> {
    if front_matter(text).ok().and_then(|(n, _)| n).as_deref() != Some(from) {
        return Ok(None);
    }
    let mut out = String::with_capacity(text.len() + to.len());
    // Inside the front matter; in a `name:` value that goes on over lines.
    let (mut inside, mut in_name) = (false, false);
    for (i, line) in text.split_inclusive('\n').enumerate() {
        let bare = line.trim_end_matches(['\r', '\n']);
        if i == 0 {
            inside = true;
        } else if inside && bare.trim_end() == "---" {
            inside = false;
            in_name = false;
        } else if inside && in_name && (line.starts_with([' ', '\t']) || bare.trim().is_empty()) {
            continue;
        } else if inside {
            in_name = !line.starts_with([' ', '\t']) && line.split_once(':').is_some_and(|(k, _)| k.trim() == "name");
            if in_name {
                out.push_str(&format!("name: {to}{}", &line[bare.len()..]));
                continue;
            }
        }
        out.push_str(line);
    }
    match front_matter(&out) {
        Ok((Some(n), _)) if n == to => Ok(Some(out)),
        _ => Err(format!("SKILL.md's name could not be made {to}; nothing was renamed")),
    }
}

/// Every skill in the library, by name, with its files when its folder can be
/// laid out: a name that makes a folder, a folder that reads, a SKILL.md in
/// it. What SKILL.md says is the CLI's to judge. A `skills/` that will not
/// list is an error, not an empty one: a skill missed reads as taken out of
/// the library, and its copies with it.
#[cfg(test)]
pub(super) fn read_skills(dirs: &Dirs, required: bool) -> Result<Skills, String> {
    let root = dirs.open_root().map_err(|e| e.to_string())?;
    read_skills_in(dirs, &root, required)
}

pub(super) fn inventory_dir(root: &Dir, name: &str, path: &Path, required: bool) -> Result<Option<Dir>, String> {
    let dir = root.read_child(name).map_err(|e| format!("{}: {e}", path.display()))?;
    if dir.is_none() && required {
        return Err(missing_folder(path));
    }
    Ok(dir)
}

pub(super) fn read_skills_in(dirs: &Dirs, root: &Dir, required: bool) -> Result<Skills, String> {
    let mut out = BTreeMap::new();
    let path = dirs.skills();
    let Some(skills) = inventory_dir(root, "skills", &path, required)? else { return Ok(out) };
    for (name, kind) in skills.entries().map_err(|e| format!("{}: {e}", path.display()))? {
        if name.starts_with('.') || kind != EntryKind::Directory {
            continue;
        }
        let files = read_skill(&skills, &path, &name);
        let (description, problem) = match &files {
            Ok(f) => (description(&String::from_utf8_lossy(&f[SKILL_FILE])), None),
            Err(e) => (String::new(), Some(e.clone())),
        };
        let runs = files.as_ref().map(|f| skill_runs::Runs::of(f).told()).unwrap_or_default();
        out.insert(
            name.clone(),
            (SkillInfo { name, description, problem, accounts: Vec::new(), audience: Audience::EVERY, runs_on: RunsOn::Both, runs }, files),
        );
    }
    Ok(out)
}

pub(super) fn read_file(dir: &Dir, name: &str) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    dir.open_file(name)?.ok_or(std::io::ErrorKind::NotFound)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub(super) fn read_skill(skills: &Dir, path: &Path, name: &str) -> Result<Files, String> {
    fn walk(dir: &Dir, path: &Path, prefix: &str, files: &mut Files) -> Result<(), String> {
        for (name, kind) in dir.entries().map_err(|e| format!("{}: {e}", path.display()))? {
            let entry = path.join(&name);
            let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            match kind {
                EntryKind::Directory => {
                    let child = inventory_dir(dir, &name, &entry, true)?.expect("required child");
                    walk(&child, &entry, &rel, files)?;
                }
                EntryKind::File if !name.ends_with(TMP_SUFFIX) => {
                    let bytes = read_file(dir, &name).map_err(|e| format!("{}: {e}", entry.display()))?;
                    files.insert(rel, bytes);
                }
                EntryKind::Link if link_is_news(&entry) => {
                    crate::log::info("library", &format!("{} is a link — Luna leaves it alone and reads past it", entry.display()));
                }
                _ => {}
            }
        }
        Ok(())
    }

    check_skill_name(name)?;
    let path = path.join(name);
    let skill = inventory_dir(skills, name, &path, true)?.expect("required skill");
    let mut files = Files::new();
    walk(&skill, &path, "", &mut files)?;
    if files.contains_key(SKILL_FILE) {
        Ok(files)
    } else {
        Err("There is no SKILL.md".into())
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct InstructionsInfo {
    pub name: String,
    /// Its first heading, to tell it by (`instructions_title`); empty without one.
    pub description: String,
    /// Why it is laid out nowhere, while it is not fit to be; or, given per
    /// session, why some Codex session could not be given it at all
    /// (role.rs `codex_overflows`).
    pub problem: Option<String>,
    /// The accounts its reach takes in; each gets it unless a closer reach
    /// gives it other instructions.
    pub accounts: Reach,
    /// Whose sessions it is for (audience.rs).
    pub audience: Audience,
    /// Where it runs (runs_on.rs).
    pub runs_on: RunsOn,
    /// For some roles only: given to each of their sessions as Luna starts
    /// it, never laid into an account, so its accounts do not compete with
    /// other instructions for one (audience.rs `laid_into_accounts`).
    pub per_session: bool,
}

/// Every instructions file in the library, by name. A folder that will not
/// list is an error, as `skills/` is; so is the old `instructions.md` not
/// moved into it yet: read as no instructions, either would take their
/// copies out.
#[cfg(test)]
pub(super) fn read_instructions(dirs: &Dirs, required: bool) -> Result<Instructions, String> {
    let root = dirs.open_root().map_err(|e| e.to_string())?;
    read_instructions_in(dirs, &root, required)
}

pub(super) fn read_instructions_in(dirs: &Dirs, root: &Dir, required: bool) -> Result<Instructions, String> {
    let old = dirs.root.join(OLD_INSTRUCTIONS);
    let path = dirs.instructions();
    let dir = inventory_dir(root, INSTRUCTIONS_DIR, &path, false)?;
    let old_exists = root.open_file(OLD_INSTRUCTIONS).map_err(|e| format!("{}: {e}", old.display()))?.is_some();
    let entries = dir.as_ref().map(|dir| dir.entries()).transpose().map_err(|e| format!("{}: {e}", path.display()))?;
    let main = format!("{}.md", crate::settings::FIRST_INSTRUCTIONS);
    let main_exists = old_exists
        && dir
            .as_ref()
            .map(|dir| dir.open_file(&main))
            .transpose()
            .map_err(|e| format!("{}: {e}", path.join(&main).display()))?
            .flatten()
            .is_some();
    if old_exists && !main_exists {
        return Err(format!("{} is yet to move into {}", old.display(), dirs.instructions().display()));
    }
    let mut out = BTreeMap::new();
    let Some((dir, entries)) = dir.zip(entries) else {
        return if required { Err(missing_folder(&path)) } else { Ok(out) };
    };
    let main_is_alias = main_exists && !entries.iter().any(|(name, _)| name == &main);
    for (file, kind) in entries {
        let canonical = if main_is_alias && file.eq_ignore_ascii_case(&main) { main.as_str() } else { &file };
        let Some(name) = canonical.strip_suffix(".md") else { continue };
        if name.starts_with('.') || kind == EntryKind::Directory {
            continue;
        }
        let text = check_name(name).and_then(|()| read_file(&dir, &file).map_err(|e| format!("{}: {e}", path.join(&file).display())));
        out.insert(name.to_string(), text.map(|t| (!String::from_utf8_lossy(&t).trim().is_empty()).then_some(t)));
    }
    Ok(out)
}

/// An absent, unused subfolder has no entries. A dangling link is an
/// unreadable source even when there are no copies of that kind yet.
pub(super) fn list_source(path: &Path, required: bool) -> Result<Option<std::fs::ReadDir>, String> {
    use std::io::ErrorKind::NotFound;
    match std::fs::read_dir(path) {
        Ok(entries) => Ok(Some(entries)),
        Err(e) if e.kind() == NotFound => match std::fs::symlink_metadata(path) {
            Err(e) if e.kind() == NotFound && !required => Ok(None),
            Err(e) if e.kind() != NotFound => Err(format!("{}: {e}", path.display())),
            _ => Err(missing_folder(path)),
        },
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// What tells instructions apart in the window: their first `#` heading, or
/// the first `##` where they have none — the names their author gave them.
/// Without either, nothing: a line of prose cut off mid-sentence, or one
/// section's heading, would claim to say what the whole file is about.
/// Lines in a fenced block are code, so a shell comment there is no heading.
fn instructions_title(text: &str) -> String {
    let mut fenced = false;
    let mut second = None;
    for line in text.lines().map(str::trim) {
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        let level = line.chars().take_while(|&c| c == '#').count();
        let rest = &line[level..];
        // `#tag` and `###` are not what the file is called.
        if fenced || !(1..=2).contains(&level) || !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
            continue;
        }
        let title = rest.trim();
        if title.is_empty() {
            continue;
        }
        if level == 1 {
            return title.to_string();
        }
        second.get_or_insert_with(|| title.to_string());
    }
    second.unwrap_or_default()
}

/// The window's line for instructions: what tells them apart, or what is
/// wrong with them.
pub(super) fn instructions_info(name: &str, text: &Result<Option<Vec<u8>>, String>, lib: &LibrarySettings) -> InstructionsInfo {
    let (description, problem) = match text {
        Ok(Some(t)) => (instructions_title(&String::from_utf8_lossy(t)), None),
        Ok(None) => (String::new(), Some("Blank: laid out nowhere until it has something in it".to_string())),
        Err(e) => (String::new(), Some(e.clone())),
    };
    InstructionsInfo {
        name: name.to_string(),
        description,
        problem,
        accounts: lib.instructions.get(name).map_or_else(Vec::new, |r| {
            if laid_into_accounts(lib, name) {
                account_instruction_reach(r).unwrap_or_default().to_vec()
            } else {
                r.clone()
            }
        }),
        audience: instructions_audience(lib, name),
        runs_on: lib.runs_on.instructions_on(name),
        per_session: !laid_into_accounts(lib, name),
    }
}

/// Moves the one instructions file of old, `instructions.md`, to
/// `instructions/main.md`, the name settings already read its reach under.
/// Once moved there is nothing left to move. With both there — one put back
/// by hand, a library shared with an older Luna — neither is touched; the
/// old one stays, and the window says so.
pub(super) fn migrate_instructions(dirs: &Dirs, root: &Dir, required: bool) -> Result<(), String> {
    let old = dirs.root.join(OLD_INSTRUCTIONS);
    let new = dirs.instructions_file(crate::settings::FIRST_INSTRUCTIONS);
    if root.open_file(OLD_INSTRUCTIONS).map_err(|e| format!("{}: {e}", old.display()))?.is_none() {
        return Ok(());
    }
    let path = dirs.instructions();
    let Some(target) = root.child_dir(INSTRUCTIONS_DIR, !required).map_err(|e| format!("{}: {e}", path.display()))? else {
        return Err(missing_folder(&path));
    };
    let main = format!("{}.md", crate::settings::FIRST_INSTRUCTIONS);
    if target.open_file(&main).map_err(|e| format!("{}: {e}", new.display()))?.is_some() {
        return Ok(());
    }
    match root.move_file(OLD_INSTRUCTIONS, &target, &main) {
        Ok(()) => crate::log::info("library", &format!("moved {} to {}", old.display(), new.display())),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("Could not move {} to {} ({e}). Layout is paused.", old.display(), new.display())),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::FIRST_INSTRUCTIONS;

    #[test]
    fn the_description_is_read_the_ways_yaml_writes_a_line_and_never_judged() {
        assert_eq!(description("---\nname: review\ndescription: Reviews code.\n---\nbody"), "Reviews code.");
        assert_eq!(description("---\nname: \"review\"\ndescription: 'Quoted: yes'\n---\n"), "Quoted: yes");
        assert_eq!(description("---\nname: review\ndescription: >\n  Folded\n  over lines\nother: x\n---\n"), "Folded over lines");
        assert_eq!(description("---\nname: review\ndescription: Plain\n  continued\n---\n"), "Plain continued");
        // Whatever else the file is, it shows what it can and no more.
        assert_eq!(description("no front matter"), "");
        assert_eq!(description("---\nname: review\ndescription: x\n"), "");
        assert_eq!(description("---\nname: other\n---\n"), "");
    }

    #[test]
    fn a_skill_name_is_only_a_name_a_folder_can_have() {
        for ok in ["review", "Code Review", "ünï-cödé", "v1.2", "a_b", "console"] {
            assert!(check_skill_name(ok).is_ok(), "{ok}");
        }
        for bad in [
            "", " review", "review ", ".hidden", "dots.", "a/b", "a\\b", "a:b", "a*b", "a\"b", "a|b", "a\nb", "NUL", "con.txt", "Com1",
            "lpt9",
        ] {
            assert!(check_skill_name(bad).is_err(), "{bad:?}");
        }
        assert!(check_skill_name(&"x".repeat(256)).is_err());
    }

    #[test]
    fn a_skill_is_laid_out_as_it_is_whatever_its_skill_md_says() {
        let f = Fixture::new("as-is");
        let long = "d".repeat(2000);
        let put = |name: &str, text: &str| write_file(&f.dirs.skills().join(name).join(SKILL_FILE), text.as_bytes()).unwrap();
        put("long", &format!("# No front matter\n\ndescription: {long}\n"));
        put("Mixed Case", &format!("---\nname: something-else\ndescription: {long}\n---\n"));
        put("empty", "");
        let found = read_skills(&f.dirs, false).unwrap();
        for name in ["long", "Mixed Case", "empty"] {
            let (info, files) = &found[name];
            assert!(info.problem.is_none(), "{name}: {:?}", info.problem);
            assert!(files.as_ref().is_ok_and(|f| f.contains_key(SKILL_FILE)), "{name}");
        }
        assert_eq!(found["Mixed Case"].0.description.len(), 2000, "shown as written, not cut");

        let lib = LibrarySettings { skills: skills(&["long", "Mixed Case"]), ..Default::default() };
        let p = f.run(&lib, &mut Ledger::default(), true);
        assert!(p.places.iter().all(|p| p.problem.is_none()), "{:?}", p.places);
        // Claude Code's accounts and Codex's get the same copy.
        for account in 0..3 {
            for name in ["long", "Mixed Case"] {
                let copy = f.account(account).join("skills").join(name).join(SKILL_FILE);
                assert!(std::fs::read_to_string(copy).unwrap().contains(&long), "account {account}: {name}");
            }
        }
    }

    #[test]
    fn a_folder_without_skill_md_is_the_one_thing_a_skill_lacks() {
        let f = Fixture::new("bare-folder");
        std::fs::create_dir_all(f.dirs.skills().join("bare")).unwrap();
        std::fs::write(f.dirs.skills().join("bare/notes.md"), "x").unwrap();
        let found = read_skills(&f.dirs, false).unwrap();
        assert_eq!(found["bare"].0.problem.as_deref(), Some("There is no SKILL.md"));
        assert!(found["bare"].1.is_err());
    }

    #[test]
    fn a_rename_rewrites_the_front_matters_name_and_nothing_else() {
        let text = "---\r\nname: \"review\"\r\ndescription: name: review\r\n---\r\nname: review\r\n";
        let got = renamed(text, "review", "audit").unwrap().unwrap();
        assert_eq!(got, "---\r\nname: audit\r\ndescription: name: review\r\n---\r\nname: review\r\n");
        assert_eq!(front_matter(&got).unwrap(), (Some("audit".to_string()), Some("name: review".to_string())));
        // Folded or literal: the lines the value went on over go with it.
        for text in ["---\nname: >\n  review\ndescription: x\n---\n", "---\nname: |-\n  review\n\ndescription: x\n---\n"] {
            let got = renamed(text, "review", "audit").unwrap().unwrap();
            assert_eq!(got, "---\nname: audit\ndescription: x\n---\n", "{text:?}");
        }
        // A file that names another skill, or none, is left to the check.
        assert_eq!(renamed("---\nname: other\ndescription: x\n---\n", "review", "audit"), Ok(None));
        assert_eq!(renamed("no front matter", "review", "audit"), Ok(None));
    }

    #[test]
    fn instructions_are_told_by_their_first_heading() {
        assert_eq!(instructions_title("# Talking to the operator\n\n## Language\n"), "Talking to the operator");
        assert_eq!(instructions_title("Some prose first.\n\n## Language\n\n# Late title\n"), "Late title");
        assert_eq!(instructions_title("Some prose first.\n\n## Language\n## Reports\n"), "Language");
        assert_eq!(instructions_title("```sh\n# a comment\n```\n## Real\n"), "Real");
        assert_eq!(instructions_title("#tag\n### Deep\n#\n"), "");
        assert_eq!(instructions_title("Only prose, cut off somewhere.\n"), "");
    }

    #[test]
    fn blank_instructions_lay_nothing_out() {
        let f = Fixture::new("blank");
        f.instructions("main", " \n");
        let lib = LibrarySettings { instructions: first(all()), ..Default::default() };
        let p = f.run(&lib, &mut Ledger::default(), true);
        assert!(p.places.is_empty());
        assert!(!f.account(0).join("CLAUDE.md").exists());
    }

    #[test]
    fn the_one_instructions_file_of_old_moves_to_main_once() {
        let f = Fixture::new("migrate");
        let old = f.dirs.root.join(OLD_INSTRUCTIONS);
        let main = f.dirs.instructions_file(FIRST_INSTRUCTIONS);
        std::fs::write(&old, "Be brief.\n").unwrap();
        assert!(read_instructions(&f.dirs, false).is_err(), "not moved yet: no instructions is not what the library has");

        let root = Dir::open_followed(&f.dirs.root).unwrap();
        migrate_instructions(&f.dirs, &root, false).unwrap();
        assert!(!old.exists());
        assert_eq!(std::fs::read_to_string(&main).unwrap(), "Be brief.\n");
        let found = read_instructions(&f.dirs, false).unwrap();
        assert_eq!(found[FIRST_INSTRUCTIONS], Ok(Some(b"Be brief.\n".to_vec())));
        migrate_instructions(&f.dirs, &root, false).unwrap();
        assert_eq!(std::fs::read_to_string(&main).unwrap(), "Be brief.\n", "a second run moves nothing");

        // Both there: neither is touched, and the folder's is the one read.
        std::fs::write(&old, "Older.\n").unwrap();
        migrate_instructions(&f.dirs, &root, false).unwrap();
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "Older.\n");
        assert_eq!(std::fs::read_to_string(&main).unwrap(), "Be brief.\n");
        assert_eq!(read_instructions(&f.dirs, false).unwrap()[FIRST_INSTRUCTIONS], Ok(Some(b"Be brief.\n".to_vec())));
    }

    #[test]
    fn settings_of_one_instructions_read_as_mains() {
        let read = |json: &str| serde_json::from_str::<LibrarySettings>(json).unwrap();
        assert_eq!(read(r#"{"instructions": ["claude", "codex/home"]}"#).instructions, first(reach(&["claude", "codex/home"])));
        assert_eq!(read(r#"{"instructions": true}"#).instructions, first(all()));
        assert!(read(r#"{"instructions": []}"#).instructions.is_empty());
        assert!(read(r#"{"instructions": false}"#).instructions.is_empty());
        let now = read(r#"{"instructions": {"main": ["all"], "work": ["claude/work"]}, "noInstructions": ["codex/home"]}"#);
        assert_eq!(now.instructions["work"], reach(&["claude/work"]));
        assert_eq!(now.no_instructions, reach(&["codex/home"]));
        let back = read(&serde_json::to_string(&now).unwrap());
        assert_eq!((back.instructions, back.no_instructions), (now.instructions, now.no_instructions));
    }
}

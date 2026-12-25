//! docs/architecture/capability-map.md lists every command of the core and of
//! the window, and every field of settings.json, with how a person and an
//! agent reach each. Its tables and lists are checked here, so that a new
//! command or field fails until it has a row. The page is compiled into the
//! tests alone, never into the core (fingerprint.rs `INPUTS`).

use crate::account_blocks::{Observation, Reason, RecordedHealth};
use crate::settings::{Audience, Audiences, CopyOnSelect, LibraryFolder, LibrarySettings, RunPlaces, RunsOn, Settings, SettingsParents};
use luna_window::dto::WaitingTexts;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The fields settings.json holds at `path`, by their paths: a struct adds its
/// members', anything else `path` itself. Each type the file holds says which
/// it is, so a field of a new type does not compile until it does. Read off
/// the types and not off a written file, where an empty field may be left out.
pub(crate) trait Fields {
    fn fields(path: &str, fields: &mut BTreeSet<String>);
}

/// `Fields` for a struct: its members as serde's `camelCase` writes them,
/// `flattened` ones at the struct's own path, `unwritten` ones in no file.
/// A member not listed here does not compile.
macro_rules! members {
    ($ty:ident { $($field:ident),* } $(, flattened { $($flat:ident),* })? $(, unwritten { $($none:ident),* })?) => {
        impl $crate::capability_map::Fields for $ty {
            fn fields(path: &str, fields: &mut std::collections::BTreeSet<String>) {
                let _ = |whole: &$ty| {
                    // An error here: a member is missing from `members!` for this struct. rustc calls it an
                    // inaccessible field. Name it there, not `..` here, and the test asks for its row.
                    let $ty { $($field: _,)* $($($flat: _,)*)? $($($none: _,)*)? } = whole;
                };
                $($crate::capability_map::under::<$ty, _>(
                    |whole| &whole.$field,
                    &$crate::capability_map::join(path, stringify!($field)),
                    fields,
                );)*
                $($($crate::capability_map::under::<$ty, _>(|whole| &whole.$flat, path, fields);)*)?
            }
        }
    };
}
pub(crate) use members;

/// `Fields` of a member's type, named by what reads the member.
pub(crate) fn under<S, T: Fields>(_member: fn(&S) -> &T, path: &str, fields: &mut BTreeSet<String>) {
    T::fields(path, fields);
}

pub(crate) fn join(path: &str, field: &str) -> String {
    let mut name = String::from(path);
    if !name.is_empty() {
        name.push('.');
    }
    let mut upper = false;
    for c in field.chars() {
        match c {
            '_' => upper = true,
            _ => name.push(if std::mem::take(&mut upper) { c.to_ascii_uppercase() } else { c }),
        }
    }
    name
}

/// A value with no members of its own.
macro_rules! values {
    ($($ty:ty),*) => {$(
        impl Fields for $ty {
            fn fields(path: &str, fields: &mut BTreeSet<String>) {
                fields.insert(path.into());
            }
        }
    )*};
}
values!(bool, u32, u64, String, Option<String>, Option<Reason>, Vec<String>, CopyOnSelect);
members!(WaitingTexts { on, texts });
values!(BTreeMap<String, Vec<String>>, BTreeMap<String, Audience>, BTreeMap<String, RunsOn>);

impl Fields for Vec<LibraryFolder> {
    fn fields(path: &str, fields: &mut BTreeSet<String>) {
        LibraryFolder::fields(&format!("{path}[]"), fields);
    }
}

impl Fields for HashMap<String, RecordedHealth> {
    fn fields(path: &str, fields: &mut BTreeSet<String>) {
        RecordedHealth::fields(&format!("{path}[]"), fields);
    }
}

members!(Settings {
    accounts_root,
    keep_awake,
    quiet_window_s,
    power_action,
    agent_blocked_accounts,
    provider_account_health,
    max_helpers,
    delegate_auto_compact_tokens,
    agent_settings,
    settings_parents,
    settings_sync_on_start,
    codex_trusted_roots,
    trust_codex_hooks,
    copy_on_select,
    waiting_texts,
    library
});
members!(SettingsParents { claude, codex });
members!(
    LibrarySettings { source, instructions, no_instructions, skills, folders, audience, runs_on },
    unwritten { removed_folder_instructions }
);
members!(LibraryFolder { path, skills, slug });
members!(Audiences { instructions, skills });
members!(RunPlaces { instructions, skills });
members!(Observation { at, blocked });
// `RecordedHealth`'s is in account_blocks.rs, which alone sees all of it.

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = include_str!("../../docs/architecture/capability-map.md");
    const CORE: &str = "Core commands";
    const WINDOW: &str = "Window-only commands";
    const SETTINGS: &str = "Settings fields";

    fn section(heading: &str) -> &'static str {
        let section = PAGE.split_once(&format!("\n## {heading}")).map_or("", |(_, rest)| rest);
        section.split("\n## ").next().unwrap_or_default()
    }

    /// The name in backticks that `text` opens with.
    fn named(text: &str) -> Option<&str> {
        Some(text.strip_prefix('`')?.split_once('`')?.0)
    }

    /// A row under `## <heading>`: the name in its first cell, and the cells
    /// after it.
    fn rows(heading: &str) -> Vec<(&'static str, Vec<&'static str>)> {
        section(heading)
            .lines()
            .filter_map(|line| {
                let mut cells = line.trim().strip_prefix('|')?.strip_suffix('|')?.split('|').map(str::trim);
                let name = named(cells.next()?)?;
                Some((name, cells.collect()))
            })
            .collect()
    }

    /// What is wrong with the cells after a row's name.
    fn cell_faults(cells: &[&str]) -> Vec<String> {
        let [what, window, mcp, place] = cells[..] else {
            return vec!["five cells are needed: name, what, in the window, MCP tool, where (and no `|` inside one)".into()];
        };
        let mut faults = Vec::new();
        if what.is_empty() || cells.iter().any(|cell| cell.contains("TODO") || cell.contains("TBD")) {
            faults.push("say what it does, and leave nothing to do".into());
        }
        if !(window.starts_with("gap") || window.starts_with("none: ") || window.contains("**")) {
            faults.push("name its control in **bold**, or write gap or `none: <reason> (<source>)`".into());
        }
        if !["gap", "none: ", "`luna_"].iter().any(|start| mcp.starts_with(start)) {
            faults.push("the MCP cell starts with a `luna_*` tool, gap or `none: <reason> (<source>)`".into());
        }
        let tools = crate::mcp::tool_names();
        for tool in mcp.split('`').filter(|word| word.starts_with("luna_")) {
            if !tools.iter().any(|t| t == tool) {
                faults.push(format!("`{tool}` is not one of Luna's tools (mcp/tools.rs)"));
            }
        }
        if !["This PC", "environments", "both"].iter().any(|start| place.starts_with(start)) {
            faults.push("the last cell starts with This PC, environments or both".into());
        }
        faults
    }

    /// What is wrong with the table under `## <heading>`, which is to have a
    /// row for each of `names`.
    fn faults(heading: &str, names: &BTreeSet<String>) -> Vec<String> {
        let rows = rows(heading);
        let mut faults = Vec::new();
        for name in names.iter().filter(|name| !rows.iter().any(|(row, _)| row == name)) {
            faults.push(format!(
                "`{name}` has no row. Add one to the table under \"## {heading}\" in docs/architecture/capability-map.md:\n    \
                 | `{name}` | what it does | its **control**, by the names a person sees | its `luna_*` tool | This PC, environments or both |\n    \
                 Where nothing reaches it, write gap; where it is left out on purpose, `none: <reason> (<source>)`."
            ));
        }
        let mut seen = BTreeSet::new();
        for (name, cells) in &rows {
            let mut wrong = cell_faults(cells);
            if !seen.insert(*name) {
                wrong.push("a second row for the name; keep one".into());
            }
            if !names.contains(*name) {
                wrong.push("there is no such name any more; remove the row".into());
            }
            faults.extend(wrong.into_iter().map(|what| format!("\"## {heading}\", the row for `{name}`: {what}")));
        }
        faults
    }

    /// The list under `## <heading>` names exactly the rows whose window cell
    /// `marked` picks out.
    fn list_faults(heading: &str, marked: fn(&str) -> bool) -> Vec<String> {
        let listed: BTreeSet<&str> = section(heading).lines().filter_map(|line| named(line.strip_prefix("- ")?)).collect();
        let rows: BTreeSet<&str> = [CORE, WINDOW, SETTINGS]
            .into_iter()
            .flat_map(rows)
            .filter(|(_, cells)| cells.get(1).is_some_and(|window| marked(window)))
            .map(|(name, _)| name)
            .collect();
        let missing = rows.difference(&listed).map(|name| format!("\"## {heading}\" is to list `{name}`, as its row says"));
        let stale = listed.difference(&rows).map(|name| format!("\"## {heading}\" lists `{name}`, whose row no longer says so"));
        missing.chain(stale).collect()
    }

    /// The core's commands: those compiled in, and every one its table spells
    /// out, so that one behind a `cfg` this run does not set has its row too.
    fn core_commands() -> BTreeSet<String> {
        let source = include_str!("corecmd.rs");
        let table = source.split_once("pub const COMMANDS").and_then(|(_, rest)| rest.split_once("\n];")).unwrap().0;
        let spelled = table.lines().filter_map(|line| line.trim().strip_prefix("(\"")?.split('"').next());
        crate::corecmd::COMMANDS.iter().map(|(cmd, _)| *cmd).chain(spelled).map(String::from).collect()
    }

    /// The window's own commands: those in its tables (native.rs), and any the
    /// window crate names that no core takes, should a new table be missed.
    fn window_commands() -> BTreeSet<String> {
        let named = luna_window::cmd::ALL
            .iter()
            .chain(luna_window::cmd::SENT)
            .chain(luna_window::desktop::cmd::CALLED)
            .chain(luna_window::desktop::cmd::SENT)
            .chain(luna_window::status::cmd::CALLED)
            .chain(luna_window::panels::cmd::CALLED)
            .chain(luna_window::panels::cmd::SENT)
            .chain(luna_window::dialogs::cmd::CALLED)
            .copied()
            .filter(|cmd| crate::corecmd::lane(cmd).is_none());
        crate::native::own_commands().into_iter().chain(named).map(String::from).collect()
    }

    fn settings_fields() -> BTreeSet<String> {
        let mut fields = BTreeSet::new();
        Settings::fields("", &mut fields);
        fields
    }

    #[test]
    fn every_command_and_setting_has_its_row() {
        let mut wrong = faults(CORE, &core_commands());
        wrong.extend(faults(WINDOW, &window_commands()));
        wrong.extend(faults(SETTINGS, &settings_fields()));
        wrong.extend(list_faults("Gaps in the window", |window| window.starts_with("gap") || window.contains("gap:")));
        wrong.extend(list_faults("To be removed", |window| window.contains("to be removed")));
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    #[test]
    fn a_missing_row_and_a_stale_one_say_what_to_do() {
        let wrong = faults(SETTINGS, &["notInThePage".to_string()].into()).join("\n");
        assert!(wrong.contains("| `notInThePage` |"), "{wrong}");
        assert!(wrong.contains("the row for `accountsRoot`: there is no such name"), "{wrong}");
    }

    #[test]
    fn a_cell_left_to_do_is_refused() {
        let good = ["Does it", "**Menu**", "gap", "both"];
        assert_eq!(cell_faults(&good), Vec::<String>::new());
        for (at, bad) in [(0, ""), (0, "TODO"), (1, "TODO"), (1, "somewhere"), (2, "later"), (3, "here")] {
            let mut cells = good;
            cells[at] = bad;
            assert!(!cell_faults(&cells).is_empty(), "{cells:?}");
        }
    }
}

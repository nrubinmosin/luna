//! The panels over a fake host, on GPUI's test platform: each control asks
//! the host what the page's does, by the same command and arguments, and
//! shows what the host answers.

#[cfg(debug_assertions)]
mod accounts_page;
mod accounts_targets;
#[cfg(debug_assertions)]
mod environment_refusals;
mod library_environment;
mod library_hooks;
#[cfg(debug_assertions)]
mod library_questions;
mod library_runs_on;
mod library_shared;
#[cfg(debug_assertions)]
mod settings;

use super::{Open, Panel, cmd, demo};
use crate::accounts::{AccountsPanel, Place as AccountsPlace};
use crate::demo::FakeHost;
use crate::dto::{CoreState, LinkState, ThemePref};
use crate::environments::EnvironmentsPanel;
use crate::host::{Mailbox, mailbox};
use crate::library::{Audience, Entry, LibraryPanel, Sel};
use crate::panels::Provider;
use crate::root::LunaWindow;
use crate::settings::{Page, SettingsPanel};
use gpui::{AppContext, Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

struct Fixture<'a> {
    host: Arc<FakeHost>,
    mailbox: Mailbox,
    view: Entity<LunaWindow>,
    cx: &'a mut VisualTestContext,
    /// Calls made by the time the window had started: the status bar's own
    /// first asks (the accounts' usage, the CLIs) are not the panels'.
    started: usize,
}

fn open(cx: &mut TestAppContext) -> Fixture<'_> {
    open_as(cx, |_| {})
}

#[gpui::test]
fn a_deferred_library_draft_is_not_offered_on_another_target(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        host.session_paths_as(crate::SessionPaths::GuestLinux(1));
        host.defer(cmd::LIBRARY_DRAFT);
    });
    let library = f.library();
    f.host.session_paths_as(crate::SessionPaths::GuestLinux(2));
    let reply = |text| json!({"id":"same", "entry":{"skill":"review"}, "root":"/library", "rootId":"ab", "revision":null, "text":text});
    assert!(f.host.resolve(cmd::LIBRARY_DRAFT, Ok(reply("draft one"))));
    f.cx.run_until_parked();
    assert!(library.read_with(f.cx, |v, _| v.offer.is_none()));
    f.escape();
    let library = f.library();
    assert!(f.host.resolve(cmd::LIBRARY_DRAFT, Ok(reply("draft two"))));
    f.cx.run_until_parked();
    assert_eq!(library.read_with(f.cx, |v, _| v.offer.as_ref().unwrap().text.clone()), "draft two");
}

/// `open`, the host told `first` before the window starts.
fn open_as(cx: &mut TestAppContext, first: impl FnOnce(&FakeHost)) -> Fixture<'_> {
    open_with_core(cx, first, LinkState::Up)
}

fn open_with_core(cx: &mut TestAppContext, first: impl FnOnce(&FakeHost), state: LinkState) -> Fixture<'_> {
    open_window(cx, first, state, false)
}

fn open_window(cx: &mut TestAppContext, first: impl FnOnce(&FakeHost), state: LinkState, wrap: bool) -> Fixture<'_> {
    // A sign-in terminal's parser has a thread of its own.
    cx.executor().allow_parking();
    let host = FakeHost::new();
    demo::answer_all(&host);
    host.answer(crate::cmd::ENSURE_CLAUDE_SESSION, crate::demo::attached("", 1));
    host.answer(crate::cmd::ENSURE_CODEX_SESSION, crate::demo::attached("", 1));
    // As a core answers: none would have the window ask again.
    host.answer(crate::dialogs::cmd::BACKGROUND_HELPERS, serde_json::json!([]));
    first(&host);
    let state = CoreState { state, core: (state == LinkState::Up).then(crate::demo::core), error: None, revision: 1, ..Default::default() };
    host.answer(crate::cmd::CORE_STATE, serde_json::to_value(state).unwrap());
    let (mailbox, inbox) = mailbox();
    let models = cx.update(|cx| crate::start(host.clone(), inbox, ThemePref::Light, cx));
    let (view, cx) = if wrap {
        let mut view = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let luna = cx.new(|cx| LunaWindow::new(models, window, cx));
            view = Some(luna.clone());
            gpui_component::Root::new(luna, window, cx)
        });
        (view.unwrap(), cx)
    } else {
        cx.add_window_view(move |window, cx| LunaWindow::new(models, window, cx))
    };
    cx.run_until_parked();
    let started = host.calls().len();
    Fixture { host, mailbox, view, cx, started }
}

impl Fixture<'_> {
    fn connect(&mut self, revision: u64) {
        self.host.reconnect(revision);
        let up = CoreState { state: LinkState::Up, core: Some(crate::demo::core()), error: None, revision, ..Default::default() };
        assert!(self.mailbox.event(crate::event::CORE_STATE, serde_json::to_value(up).unwrap()));
        self.cx.run_until_parked();
    }

    fn show(&mut self, panel: Panel) -> Open {
        self.cx.update(|window, cx| super::open(panel, window, cx));
        self.cx.run_until_parked();
        self.open().expect("the panel is up")
    }

    fn open(&mut self) -> Option<Open> {
        self.view.read_with(self.cx, |v, cx| v.panels.read(cx).open.clone())
    }

    fn library(&mut self) -> Entity<LibraryPanel> {
        match self.show(Panel::Library) {
            Open::Library(v) => v,
            _ => unreachable!(),
        }
    }

    fn settings(&mut self) -> Entity<SettingsPanel> {
        match self.show(Panel::Settings) {
            Open::Settings(v) => v,
            _ => unreachable!(),
        }
    }

    fn environments(&mut self) -> Entity<EnvironmentsPanel> {
        match self.show(Panel::Environments) {
            Open::Environments(v) => v,
            _ => unreachable!(),
        }
    }

    /// Accounts of the place the panel is on.
    fn accounts(&mut self) -> Entity<AccountsPlace> {
        let panel = self.accounts_panel();
        panel.read_with(self.cx, |v, cx| v.place(cx).unwrap().clone())
    }

    fn accounts_panel(&mut self) -> Entity<AccountsPanel> {
        match self.show(Panel::Accounts) {
            Open::Accounts(v) => v,
            _ => unreachable!(),
        }
    }

    /// The calls of `cmd`; of one the status bar asks too, only those since
    /// the window started.
    fn calls(&self, cmd: &str) -> Vec<Value> {
        let status = crate::status::cmd::CALLED.contains(&cmd);
        let from = if status { self.started } else { 0 };
        self.host.calls().into_iter().skip(from).filter(|(c, _)| c == cmd).map(|(_, a)| a).collect()
    }

    /// Every call that is not the status bar's own polling.
    fn panel_calls(&self) -> usize {
        self.host.calls().iter().filter(|(c, _)| !crate::status::cmd::CALLED.contains(&c.as_str())).count()
    }

    /// Esc, as the panel's key context takes it.
    fn escape(&mut self) {
        self.cx.dispatch_action(super::Close);
        self.cx.run_until_parked();
    }

    fn select(&mut self, lib: &Entity<LibraryPanel>, sel: Sel) {
        lib.update_in(self.cx, |v, window, cx| v.select(sel, window, cx));
        self.cx.run_until_parked();
    }

    /// Types `text` into the editor open, as keys would.
    fn type_in_editor(&mut self, lib: &Entity<LibraryPanel>, text: &str) {
        let state = lib.read_with(self.cx, |v, cx| v.editor.clone().unwrap().read(cx).state.clone());
        state.update_in(self.cx, |s, window, cx| s.focus(window, cx));
        self.cx.simulate_input(text);
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn a_panel_opens_over_the_window_and_esc_takes_it_down(cx: &mut TestAppContext) {
    let mut f = open(cx);
    assert!(f.open().is_none());
    f.show(Panel::Settings);
    assert!(matches!(f.open(), Some(Open::Settings(_))));
    // Another one takes its place.
    f.show(Panel::Accounts);
    assert!(matches!(f.open(), Some(Open::Accounts(_))));
    f.escape();
    assert!(f.open().is_none());
}

#[gpui::test]
fn the_library_reads_its_overview_and_shows_it(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let lib = f.library();
    assert_eq!(f.calls(cmd::LIBRARY_OVERVIEW).len(), 1);
    let names = lib.read_with(f.cx, |v, cx| {
        let o = v.library.read(cx).overview.clone().unwrap();
        (o.instructions.len(), o.skills.len(), crate::library::shown_system(&o).count())
    });
    // The roles' two and the note; the handoff's skill, which ADR-0030 cut,
    // is not shown.
    assert_eq!(names, (3, 3, 3));
}

#[gpui::test]
fn opening_the_library_repairs_missing_copies_without_confirmation(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        let mut o = demo::overview();
        o["places"] = json!([{ "status": "missing" }]);
        host.answer(cmd::LIBRARY_OVERVIEW, o);
    });
    f.library();
    assert_eq!(f.calls(cmd::LIBRARY_SYNC), vec![json!({})]);
}

#[gpui::test]
fn opening_the_library_lays_out_only_pending_removals_without_confirmation(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        let mut o = demo::overview();
        o["pendingRemovals"] = json!(true);
        host.answer(cmd::LIBRARY_OVERVIEW, o);
    });
    f.library();
    assert_eq!(f.calls(cmd::LIBRARY_SYNC), vec![json!({})]);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn library_boxes_and_links_work_from_the_keyboard(cx: &mut TestAppContext) {
    let mut f = open(cx);
    roomy(&mut f);
    let lib = f.library();
    f.select(&lib, Sel::Instructions("terse".into()));
    press(&mut f, "lib-more");
    press(&mut f, "lib-more");
    f.cx.simulate_keystrokes("tab tab tab tab"); // Tick all, Clear all, work, home.
    press_enter(&mut f);
    assert_eq!(f.calls(cmd::LIBRARY_CHOOSE_INSTRUCTIONS), vec![json!({ "name": "terse", "scope": "claude/home", "chosen": true })]);

    // Check a session: from its questions to what an answer leads to.
    lib.update(f.cx, |v, cx| assert!(v.drive_check("chat claude/work", cx)));
    f.cx.run_until_parked();
    press(&mut f, "lib-check-place");
    press(&mut f, "lib-check-place");
    f.select(&lib, Sel::Skill("review".into()));
    lib.update(f.cx, |v, cx| assert!(v.drive_check("chat", cx)));
    f.cx.run_until_parked();
    press(&mut f, "lib-check-place");
    press(&mut f, "lib-check-place");
    f.cx.simulate_keystrokes("tab");
    press_enter(&mut f); // Change, of the first it gets.
    assert_eq!(lib.read_with(f.cx, |v, _| v.selected.clone()), Some(Sel::Instructions("terse".into())));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn library_removes_a_listed_folder_from_the_keyboard(cx: &mut TestAppContext) {
    let mut f = open(cx);
    roomy(&mut f);
    let lib = f.library();
    // The folder is picked outside, so its button only takes the keyboard.
    *f.host.desktop.picked.lock().unwrap() = None;
    lib.update_in(f.cx, |v, window, cx| assert!(v.drive_group("folders", window, cx)));
    f.cx.run_until_parked();
    press(&mut f, "lib-folder-add-pc");
    f.cx.simulate_keystrokes("tab tab"); // E:\Projects, then the folder in it.
    press_enter(&mut f);
    press(&mut f, "lib-ask-yes");
    assert_eq!(f.calls(cmd::LIBRARY_SET_FOLDER), vec![json!({ "path": "E:\\Projects\\luna", "listed": false })]);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn library_widen_folder_goes_on_with_the_parent_from_the_core_reply(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        let mut o = demo::folder_scope_overview();
        o["folders"][1]["skills"] = json!({});
        host.answer(cmd::LIBRARY_OVERVIEW, o.clone());
        o["folders"].as_array_mut().unwrap().remove(0);
        o["folders"][0]["skills"] = json!({ "review": ["codex"] });
        host.answer(cmd::LIBRARY_WIDEN_FOLDER, json!({ "selectedPath": demo::PROJECT_GROUP, "overview": o }));
    });
    roomy(&mut f);
    let lib = f.library();
    f.select(&lib, Sel::Skill("review".into()));
    lib.update_in(f.cx, |v, window, cx| {
        assert!(v.drive_rule("pc", Some(demo::PROJECT_REPO), window, cx));
        assert!(v.drive_group("folders", window, cx));
    });
    f.cx.run_until_parked();
    assert!(f.cx.debug_bounds("lib-folder-widen-0").is_none(), "no folder over it is listed");
    press(&mut f, "lib-folder-widen-1");
    assert_eq!(f.calls(cmd::LIBRARY_WIDEN_FOLDER), vec![json!({ "path": demo::PROJECT_REPO })]);
    assert!(f.cx.debug_bounds("lib-folder-widen-1").is_none());
    press(&mut f, "lib-folders-done");
    assert!(f.cx.debug_bounds("lib-rule-done").is_some(), "the choice that was open is the wider folder's now");
    press(&mut f, "lib-rule-same-0");
    assert_eq!(f.calls(cmd::LIBRARY_SET_FOLDER_SKILL), vec![json!({ "path": demo::PROJECT_GROUP, "skill": "review", "accounts": null })]);
}

#[gpui::test]
fn opening_the_library_leaves_a_pending_replacement_for_the_operator(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        let mut o = demo::overview();
        o["places"] = json!([{ "status": "missing" }]);
        o["removalConfirmation"] = json!({
            "token": "replacement", "message": "Confirm replacement.", "replacement": true
        });
        host.answer(cmd::LIBRARY_OVERVIEW, o);
    });
    f.library();
    assert!(f.calls(cmd::LIBRARY_SYNC).is_empty());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn an_account_gives_up_a_file_that_every_account_has_by_itself(cx: &mut TestAppContext) {
    let mut f = open(cx);
    roomy(&mut f);
    let lib = f.library();
    f.select(&lib, Sel::Instructions("main".into()));
    press(&mut f, "lib-acc-claude-home");
    f.select(&lib, Sel::Instructions("terse".into()));
    press(&mut f, "lib-acc-claude-work");
    assert_eq!(
        f.calls(cmd::LIBRARY_CHOOSE_INSTRUCTIONS),
        vec![
            json!({ "name": null, "scope": "claude/home", "chosen": true }),
            json!({ "name": "terse", "scope": "claude/work", "chosen": false }),
            json!({ "name": null, "scope": "claude/work", "chosen": true }),
        ],
        "the file every account has stays the others', and no other file's box changes"
    );
}

#[cfg(debug_assertions)]
#[gpui::test]
fn a_skill_is_taken_from_one_account_and_given_back(cx: &mut TestAppContext) {
    let mut f = open(cx);
    roomy(&mut f);
    let lib = f.library();
    let mut o = demo::overview();
    o["skills"][0]["accounts"] = json!(["all", "!claude/work"]);
    f.host.answer(cmd::LIBRARY_SET_ACCOUNTS, o);
    f.select(&lib, Sel::Skill("review".into()));
    press(&mut f, "lib-acc-claude-work");
    press(&mut f, "lib-acc-claude-work");
    assert_eq!(
        f.calls(cmd::LIBRARY_SET_ACCOUNTS),
        vec![json!({ "skill": "review", "accounts": ["all", "!claude/work"] }), json!({ "skill": "review", "accounts": ["all"] })]
    );
}

#[gpui::test]
fn a_new_skill_is_made_picked_and_opened_in_the_editor(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let lib = f.library();
    let field = lib.read_with(f.cx, |v, _| v.new_skill_field());
    field.update_in(f.cx, |s, window, cx| s.set_value("triage", window, cx));
    lib.update_in(f.cx, |v, window, cx| v.create(true, window, cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_NEW_SKILL), vec![json!({ "name": "triage" })]);
    assert_eq!(lib.read_with(f.cx, |v, _| v.selected.clone()), Some(Sel::Skill("triage".into())));
    assert_eq!(f.calls(cmd::LIBRARY_READ).last(), Some(&json!({ "entry": { "skill": "triage" } })));
    assert_eq!(field.read_with(f.cx, |s, _| s.value().to_string()), "", "the field is cleared");
    // New instructions likewise.
    let field = lib.read_with(f.cx, |v, _| v.new_instructions_field());
    field.update_in(f.cx, |s, window, cx| s.set_value("short", window, cx));
    lib.update_in(f.cx, |v, window, cx| v.create(false, window, cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_NEW_INSTRUCTIONS), vec![json!({ "name": "short" })]);
    assert_eq!(lib.read_with(f.cx, |v, _| v.selected.clone()), Some(Sel::Instructions("short".into())));
}

#[gpui::test]
fn a_source_problem_blocks_new_entries_and_saving_a_draft(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let lib = f.library();
    f.select(&lib, Sel::Skill("review".into()));
    f.type_in_editor(&lib, "Keep this.");
    let library = lib.read_with(f.cx, |v, _| v.library.clone());
    f.host.answer(cmd::LIBRARY_SYNC, json!({ "sourceProblem": "The library folder is missing." }));
    library.update(f.cx, |l, cx| l.sync_now(cx));
    f.cx.run_until_parked();

    let field = lib.read_with(f.cx, |v, _| v.new_skill_field());
    field.update_in(f.cx, |s, window, cx| s.set_value("triage", window, cx));
    lib.update_in(f.cx, |v, window, cx| v.create(true, window, cx));
    f.cx.dispatch_action(super::Save);
    f.cx.run_until_parked();
    assert!(f.calls(cmd::LIBRARY_NEW_SKILL).is_empty());
    assert!(f.calls(cmd::LIBRARY_WRITE_CHECKED).is_empty());
    let doc = lib.read_with(f.cx, |v, _| v.editor.clone().unwrap());
    assert!(doc.read_with(f.cx, |d, cx| d.dirty(cx)));
}

#[gpui::test]
fn the_editor_loads_tracks_its_changes_checks_and_saves(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let lib = f.library();
    f.select(&lib, Sel::Skill("review".into()));
    let doc = lib.read_with(f.cx, |v, _| v.editor.clone().unwrap());
    assert_eq!(doc.read_with(f.cx, |d, cx| (d.text(cx), d.dirty(cx))), (demo::SKILL_TEXT.to_owned(), false));
    // A skill is not judged: what SKILL.md says is the CLIs' to read.
    assert!(f.calls(cmd::LIBRARY_CHECK_SYSTEM).is_empty());

    f.type_in_editor(&lib, "More. ");
    assert!(doc.read_with(f.cx, |d, cx| d.dirty(cx)));
    f.cx.executor().advance_clock(Duration::from_millis(300));
    f.cx.run_until_parked();
    assert!(f.calls(cmd::LIBRARY_CHECK_SYSTEM).is_empty());
    assert_eq!(doc.read_with(f.cx, |d, _| d.problem.clone()), None);

    f.cx.dispatch_action(super::Save);
    f.cx.run_until_parked();
    let text = doc.read_with(f.cx, |d, cx| d.text(cx));
    // Bound to the library and the revision it was read from.
    assert_eq!(
        f.calls(cmd::LIBRARY_WRITE_CHECKED),
        vec![json!({
            "entry": { "skill": "review" },
            "text": text,
            "root": demo::LIBRARY_ROOT,
            "rootId": demo::LIBRARY_ROOT_ID,
            "revision": "r1",
            "force": false,
        })]
    );
    assert!(doc.read_with(f.cx, |d, cx| d.saved && !d.dirty(cx)));
    assert_eq!(
        doc.read_with(f.cx, |d, _| d.file.as_ref().unwrap().revision.clone()).as_deref(),
        Some("r2"),
        "the next save goes on from it"
    );
    // Nothing to save: nothing is sent.
    f.cx.dispatch_action(super::Save);
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_WRITE_CHECKED).len(), 1);
    assert!(f.calls("library_write").is_empty(), "never the unbound save");

    // A failed save keeps the text unsaved and says why.
    f.type_in_editor(&lib, "y");
    f.host.fail(cmd::LIBRARY_WRITE_CHECKED, Some("disk full"));
    f.cx.dispatch_action(super::Save);
    f.cx.run_until_parked();
    assert!(doc.read_with(f.cx, |d, cx| d.dirty(cx) && d.error.as_deref() == Some("disk full")));
}

/// The file changed on disk since it was read: nothing is saved, the text
/// stays, and Overwrite or Reload answers it.
#[gpui::test]
fn a_save_over_a_file_changed_on_disk_keeps_the_text_and_offers_both_ways(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let lib = f.library();
    f.select(&lib, Sel::Skill("review".into()));
    let doc = lib.read_with(f.cx, |v, _| v.editor.clone().unwrap());
    f.type_in_editor(&lib, "Mine. ");
    f.host.answer(
        cmd::LIBRARY_WRITE_CHECKED,
        json!({ "conflict": "The file was changed on disk since it was opened. Nothing was saved.", "revision": "r9", "overview": null }),
    );
    f.cx.dispatch_action(super::Save);
    f.cx.run_until_parked();
    let (dirty, conflict, saved) = doc.read_with(f.cx, |d, cx| (d.dirty(cx), d.conflict.clone(), d.saved));
    assert!(dirty && !saved);
    assert!(conflict.is_some_and(|c| c.contains("changed on disk")));
    assert!(doc.read_with(f.cx, |d, cx| d.status(cx).1.contains("Reload takes the file's")));
    // Overwrite: the same save, forced.
    f.host.answer(cmd::LIBRARY_WRITE_CHECKED, json!({ "conflict": null, "revision": "r10", "overview": null }));
    doc.update(f.cx, |d, cx| d.overwrite(cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_WRITE_CHECKED).last().unwrap()["force"], json!(true));
    assert!(doc.read_with(f.cx, |d, cx| d.saved && !d.dirty(cx) && d.conflict.is_none()));
    // Reload: the file read again, in place of the text.
    f.type_in_editor(&lib, "More. ");
    let reads = f.calls(cmd::LIBRARY_READ).len();
    doc.update_in(f.cx, |d, window, cx| d.reload(window, cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_READ).len(), reads + 1);
    assert_eq!(doc.read_with(f.cx, |d, cx| (d.text(cx), d.dirty(cx))), (demo::SKILL_TEXT.to_owned(), false));
}

/// Text not saved is kept with the host as it changes and forgotten once
/// saved; kept from before, it is offered at the next open, and restored it
/// is bound to what it was read from.
#[gpui::test]
fn unsaved_text_is_kept_on_disk_and_offered_at_the_next_open(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let lib = f.library();
    f.select(&lib, Sel::Instructions("main".into()));
    f.type_in_editor(&lib, "edit ");
    let kept = f.host.sends_of(cmd::SET_LIBRARY_DRAFT);
    let last = kept.last().unwrap();
    assert_eq!(last["draft"]["entry"], json!({ "instructions": "main" }));
    assert_eq!(last["draft"]["revision"], json!("r1"));
    f.cx.dispatch_action(super::Save);
    f.cx.run_until_parked();
    let id = last["draft"]["id"].clone();
    assert!(id.as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(f.host.sends_of(cmd::SET_LIBRARY_DRAFT).last(), Some(&json!({ "draft": null, "forget": id })), "forgotten once saved");
    f.escape();

    // The window went with text not saved: offered when the library opens.
    let draft = json!({ "id": "before", "entry": { "skill": "review" }, "root": demo::LIBRARY_ROOT, "rootId": "id0", "revision": "r0", "text": "kept text" });
    f.host.answer(cmd::LIBRARY_DRAFT, draft);
    let lib = f.library();
    assert!(lib.read_with(f.cx, |v, _| v.offer.is_some()));
    let offer = lib.read_with(f.cx, |v, _| v.offer.clone().unwrap());
    lib.update_in(f.cx, |v, window, cx| v.guard(crate::library::Next::Restore(offer), window, cx));
    f.cx.run_until_parked();
    let doc = lib.read_with(f.cx, |v, _| v.editor.clone().unwrap());
    assert_eq!(lib.read_with(f.cx, |v, _| v.selected.clone()), Some(Sel::Skill("review".into())));
    assert_eq!(doc.read_with(f.cx, |d, cx| (d.text(cx), d.dirty(cx))), ("kept text".to_owned(), true));
    // Nothing has the focus in the restored editor: its Save button, not Ctrl+S.
    doc.update(f.cx, |d, cx| d.save(cx));
    f.cx.run_until_parked();
    let write = f.calls(cmd::LIBRARY_WRITE_CHECKED).last().unwrap().clone();
    assert_eq!((&write["revision"], &write["rootId"]), (&json!("r0"), &json!("id0")), "held to what the draft was read from");
    // Saved, the restored draft is forgotten as its own.
    assert_eq!(f.host.sends_of(cmd::SET_LIBRARY_DRAFT).last(), Some(&json!({ "draft": null, "forget": "before" })));
    // Thrown away: forgotten.
    f.escape();
    let lib = f.library();
    lib.update(f.cx, |v, cx| v.drop_offer(cx));
    assert!(lib.read_with(f.cx, |v, _| v.offer.is_none()));
    assert_eq!(f.host.sends_of(cmd::SET_LIBRARY_DRAFT).last(), Some(&json!({ "draft": null, "forget": "before" })));
}

/// The draft on offer thrown away after another file's text was kept: the
/// forget names the old draft alone, so the newer one's recovery stays.
#[gpui::test]
fn throwing_an_old_draft_away_leaves_a_newer_one(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let old = json!({ "id": "old", "entry": { "skill": "review" }, "root": demo::LIBRARY_ROOT, "revision": "r0", "text": "kept text" });
    f.host.answer(cmd::LIBRARY_DRAFT, old);
    let lib = f.library();
    assert!(lib.read_with(f.cx, |v, _| v.offer.is_some()));
    f.select(&lib, Sel::Instructions("main".into()));
    f.type_in_editor(&lib, "newer ");
    let newer = f.host.sends_of(cmd::SET_LIBRARY_DRAFT).last().unwrap()["draft"]["id"].clone();
    assert!(newer.as_str().is_some_and(|id| !id.is_empty() && id != "old"));
    lib.update(f.cx, |v, cx| v.drop_offer(cx));
    assert_eq!(f.host.sends_of(cmd::SET_LIBRARY_DRAFT).last(), Some(&json!({ "draft": null, "forget": "old" })));
}

/// Saved, but laying the library out failed after: the save stands and the
/// failure is said apart, not as a save that failed.
#[gpui::test]
fn a_save_that_held_is_not_failed_by_the_layout_after(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let lib = f.library();
    f.select(&lib, Sel::Skill("review".into()));
    let doc = lib.read_with(f.cx, |v, _| v.editor.clone().unwrap());
    f.type_in_editor(&lib, "Mine. ");
    f.host.answer(
        cmd::LIBRARY_WRITE_CHECKED,
        json!({ "conflict": null, "revision": "r3", "overview": null, "layoutError": "no lock on library-state.json.lock" }),
    );
    f.cx.dispatch_action(super::Save);
    f.cx.run_until_parked();
    assert!(doc.read_with(f.cx, |d, cx| d.saved && !d.dirty(cx) && d.error.is_none()));
    let (kind, said) = doc.read_with(f.cx, |d, cx| d.status(cx));
    assert_eq!(kind, crate::library::StatusKind::Attention);
    assert!(said.starts_with("Saved, but laying it out failed: no lock"), "{said}");
}

/// Every way the editor's text is replaced or closed asks first while it is
/// not saved: a rename, Delete..., Go back to Luna's..., the library's
/// folder changed or back to Luna's own. A changed folder leaves nothing of
/// the old one picked.
#[gpui::test]
fn every_transition_that_replaces_the_editor_asks_first(cx: &mut TestAppContext) {
    use crate::library::Next;
    let mut f = open(cx);
    let lib = f.library();
    let dirty = |f: &mut Fixture, lib: &Entity<LibraryPanel>| {
        f.select(lib, Sel::Skill("review".into()));
        f.type_in_editor(lib, "edit ");
    };
    dirty(&mut f, &lib);
    for next in [
        Next::Rename(Entry::Skill("review".into()), "audit".into()),
        Next::Delete(Entry::Skill("review".into())),
        Next::Reset("role-lead".into()),
        Next::Source("D:\\other-library".into()),
        Next::Source(String::new()),
    ] {
        lib.update_in(f.cx, |v, window, cx| v.guard(next.clone(), window, cx));
        f.cx.run_until_parked();
        assert!(lib.read_with(f.cx, |v, _| v.asking_discard()), "{next:?} asks");
        f.escape();
    }
    assert!(f.calls(cmd::LIBRARY_RENAME_SKILL).is_empty() && f.calls(cmd::LIBRARY_SET_SOURCE).is_empty());
    assert!(f.calls(cmd::LIBRARY_SET_FOLDER).is_empty());
    // The rename's field and button go the same way.
    lib.update_in(f.cx, |v, window, cx| v.rename_to(Entry::Skill("review".into()), "audit", window, cx));
    f.cx.run_until_parked();
    assert!(lib.read_with(f.cx, |v, _| v.asking_discard()));
    f.escape();
    // Yes: the text goes, and the library's folder changes, its first picked.
    lib.update_in(f.cx, |v, window, cx| v.guard(Next::Source("D:\\other-library".into()), window, cx));
    lib.update_in(f.cx, |v, window, cx| v.answer_yes(window, cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_SET_SOURCE), vec![json!({ "path": "D:\\other-library" })]);
    let first = Some(Sel::Instructions("main".into()));
    assert_eq!(lib.read_with(f.cx, |v, _| v.selected.clone()), first);
    // Clean, it goes at once.
    f.select(&lib, Sel::Skill("review".into()));
    lib.update_in(f.cx, |v, window, cx| v.guard(Next::Source(String::new()), window, cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_SET_SOURCE).last(), Some(&json!({ "path": "" })));
    assert_eq!(lib.read_with(f.cx, |v, _| v.selected.clone()), first);
}

#[gpui::test]
fn unsaved_text_asks_before_it_goes(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let lib = f.library();
    f.select(&lib, Sel::Instructions("main".into()));
    f.type_in_editor(&lib, "edit ");
    // Picking another entry asks; Esc takes the question down, not the text.
    f.select(&lib, Sel::Skill("review".into()));
    assert_eq!(lib.read_with(f.cx, |v, _| v.selected.clone()), Some(Sel::Instructions("main".into())));
    assert!(lib.read_with(f.cx, |v, _| v.asking()));
    f.escape();
    assert!(!lib.read_with(f.cx, |v, _| v.asking()));
    assert!(f.open().is_some());
    // Esc on the window with unsaved text asks too; yes closes it.
    f.escape();
    assert!(lib.read_with(f.cx, |v, _| v.asking()));
    lib.update_in(f.cx, |v, window, cx| v.answer_yes(window, cx));
    f.cx.run_until_parked();
    assert!(f.open().is_none());
    assert!(f.calls("library_write").is_empty());
}

#[gpui::test]
fn rename_and_delete_go_to_the_host_by_kind(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let lib = f.library();
    let library = lib.read_with(f.cx, |v, _| v.library.clone());
    library.update(f.cx, |l, cx| {
        l.rename(&Entry::Instructions("terse".into()), " short ", cx).detach();
        l.rename(&Entry::Skill("review".into()), "audit", cx).detach();
        // Unchanged or blank: nothing to send.
        l.rename(&Entry::Skill("review".into()), "review", cx).detach();
        l.rename(&Entry::Skill("review".into()), "  ", cx).detach();
    });
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_RENAME_INSTRUCTIONS), vec![json!({ "from": "terse", "to": "short" })]);
    assert_eq!(f.calls(cmd::LIBRARY_RENAME_SKILL), vec![json!({ "from": "review", "to": "audit" })]);

    // Delete asks first; yes takes it out and the editor with it.
    f.select(&lib, Sel::Skill("draft".into()));
    lib.update_in(f.cx, |v, window, cx| v.ask_delete(window, cx));
    f.cx.run_until_parked();
    assert!(f.calls(cmd::LIBRARY_DELETE_SKILL).is_empty());
    lib.update_in(f.cx, |v, window, cx| v.answer_yes(window, cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_DELETE_SKILL), vec![json!({ "name": "draft" })]);
    // What is first is picked in its place.
    assert_eq!(lib.read_with(f.cx, |v, _| v.selected.clone()), Some(Sel::Instructions("main".into())));
    library.update(f.cx, |l, cx| l.delete(&Entry::Instructions("terse".into()), cx).detach());
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_DELETE_INSTRUCTIONS), vec![json!({ "name": "terse" })]);
}

/// The picked entry's name goes onto the clipboard from its copy button, to
/// name it in a chat: a skill's and an instructions file's alike.
#[cfg(debug_assertions)]
#[gpui::test]
fn an_entrys_copy_button_puts_its_name_on_the_clipboard(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let lib = f.library();
    f.select(&lib, Sel::Skill("review".into()));
    press(&mut f, "lib-more");
    press(&mut f, "lib-copy-name");
    f.select(&lib, Sel::Instructions("terse".into()));
    press(&mut f, "lib-more");
    press(&mut f, "lib-copy-name");
    assert_eq!(*f.host.desktop.written.lock().unwrap(), ["review", "terse"]);
}

/// A skill's rename says how it went: done, put back as it was, or left
/// partly done.
#[gpui::test]
fn a_skill_rename_says_whether_it_was_done_undone_or_left_partly(cx: &mut TestAppContext) {
    use crate::library::Outcome;
    let mut f = open(cx);
    let lib = f.library();
    let library = lib.read_with(f.cx, |v, _| v.library.clone());
    let rename = |f: &mut Fixture, answer: Value| {
        f.host.answer(cmd::LIBRARY_RENAME_SKILL, answer);
        let got = std::rc::Rc::new(std::cell::Cell::new(None));
        let put = got.clone();
        library.update(f.cx, |l, cx| {
            let task = l.rename_skill("review", "audit", cx);
            cx.spawn(async move |_, _| put.set(task.await)).detach();
        });
        f.cx.run_until_parked();
        (got.get(), library.read_with(f.cx, |l, _| l.error.clone()))
    };
    let (outcome, error) = rename(&mut f, json!({ "outcome": "committed", "why": null, "overview": demo::overview() }));
    assert_eq!((outcome, error), (Some(Outcome::Committed), None));
    let (outcome, error) = rename(&mut f, json!({ "outcome": "rolledBack", "why": "no settings", "overview": null }));
    assert_eq!(outcome, Some(Outcome::RolledBack));
    assert!(error.is_some_and(|e| e.contains("not renamed") && e.contains("as it was")));
    let (outcome, error) = rename(&mut f, json!({ "outcome": "rollbackFailed", "why": "the folder is left at audit", "overview": null }));
    assert_eq!(outcome, Some(Outcome::RollbackFailed));
    assert!(error.is_some_and(|e| e.contains("only partly") && e.contains("left at audit")));
}

#[gpui::test]
fn reach_and_audience_go_to_the_host(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let lib = f.library();
    let library = lib.read_with(f.cx, |v, _| v.library.clone());
    library.update(f.cx, |l, cx| {
        l.set_reach(&Entry::Skill("release".into()), vec!["claude".into(), "claude/work".into(), "codex/main".into()], cx).detach();
        l.set_audience(&Entry::Skill("review".into()), Audience { chat: true, lead: true, helper: false }, cx).detach();
    });
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_SET_ACCOUNTS), vec![json!({ "skill": "release", "accounts": ["claude", "codex/main"] })]);
    assert_eq!(f.calls(cmd::LIBRARY_SET_AUDIENCE), vec![json!({ "entry": { "skill": "review" }, "audience": ["chat", "lead"] })]);
}

#[gpui::test]
fn a_folder_is_added_through_the_picker_with_a_choice_of_its_own(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let lib = f.library();
    f.select(&lib, Sel::Skill("review".into()));
    *f.host.desktop.picked.lock().unwrap() = Some("D:\\work\\repo".into());
    let mut reply = demo::overview();
    reply["folders"].as_array_mut().unwrap().push(json!({ "path": "D:\\work\\repo", "found": true, "skills": {} }));
    reply["selectedFolder"] = json!("D:\\work\\repo");
    f.host.answer(cmd::LIBRARY_SET_FOLDER, reply);
    lib.update_in(f.cx, |v, window, cx| assert!(v.drive_rule("pc", None, window, cx)));
    f.cx.run_until_parked();
    assert_eq!(f.host.desktop.picks.lock().unwrap().len(), 1);
    assert_eq!(f.calls(cmd::LIBRARY_SET_FOLDER), vec![json!({ "path": "D:\\work\\repo", "listed": true })]);
    // From what its sessions get now: every account.
    assert_eq!(f.calls(cmd::LIBRARY_SET_FOLDER_SKILL), vec![json!({ "path": "D:\\work\\repo", "skill": "review", "accounts": ["all"] })]);
    assert_eq!(lib.read_with(f.cx, |v, _| v.selected.clone()), Some(Sel::Skill("review".into())));
    // Canceled: nothing.
    *f.host.desktop.picked.lock().unwrap() = None;
    lib.update_in(f.cx, |v, window, cx| assert!(v.drive_rule("pc", None, window, cx)));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_SET_FOLDER).len(), 1);

    let library = lib.read_with(f.cx, |v, _| v.library.clone());
    library.update(f.cx, |l, cx| {
        l.set_folder_skill("E:\\Projects\\luna", "release", None, cx).detach();
        l.set_folder("E:\\Projects\\luna", false, cx).detach();
    });
    f.cx.run_until_parked();
    assert_eq!(
        f.calls(cmd::LIBRARY_SET_FOLDER_SKILL).last(),
        Some(&json!({ "path": "E:\\Projects\\luna", "skill": "release", "accounts": null }))
    );
    assert_eq!(f.calls(cmd::LIBRARY_SET_FOLDER).last(), Some(&json!({ "path": "E:\\Projects\\luna", "listed": false })));
}

#[gpui::test]
fn a_system_text_opens_compares_resets_and_adopts(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let lib = f.library();
    f.select(&lib, Sel::System("role-lead".into()));
    assert_eq!(f.calls(cmd::LIBRARY_READ).last(), Some(&json!({ "entry": { "system": "role-lead" } })));
    // A system text is checked as it is read and a moment after the last
    // key; a problem found is said, the text saved all the same.
    let checks = f.calls(cmd::LIBRARY_CHECK_SYSTEM).len();
    assert_eq!(checks, 1, "checked as it is read");
    f.type_in_editor(&lib, "More. ");
    assert_eq!(f.calls(cmd::LIBRARY_CHECK_SYSTEM).len(), checks);
    f.host.answer(cmd::LIBRARY_CHECK_SYSTEM, json!("It names no role"));
    f.cx.executor().advance_clock(Duration::from_millis(300));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_CHECK_SYSTEM).len(), checks + 1);
    let doc = lib.read_with(f.cx, |v, _| v.editor.clone().unwrap());
    assert_eq!(doc.read_with(f.cx, |d, _| d.problem.clone()).as_deref(), Some("It names no role"));
    lib.update(f.cx, |v, cx| v.compare_with_luna("role-lead".into(), cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_SYSTEM_COMPARE), vec![json!({ "name": "role-lead" })]);
    assert!(lib.read_with(f.cx, |v, _| v.comparing() == Some("role-lead")));
    lib.update(f.cx, |v, cx| v.ask_reset("role-lead".into(), cx));
    lib.update_in(f.cx, |v, window, cx| v.answer_yes(window, cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_SYSTEM_RESET), vec![json!({ "name": "role-lead" })]);
    // The editor opens again, on Luna's own.
    assert_eq!(f.calls(cmd::LIBRARY_READ).last(), Some(&json!({ "entry": { "system": "role-lead" } })));
}

#[gpui::test]
fn a_sync_says_where_it_is_in_words(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let lib = f.library();
    let library = lib.read_with(f.cx, |v, _| v.library.clone());
    library.update(f.cx, |l, cx| l.sync_now(cx));
    assert_eq!(library.read_with(f.cx, |l, _| l.sync.clone()), crate::library::SyncState::Syncing);
    f.cx.run_until_parked();
    assert_eq!(library.read_with(f.cx, |l, _| l.sync.clone()), crate::library::SyncState::Synced(Default::default()));
    assert_eq!(f.calls(cmd::LIBRARY_SYNC).len(), 1, "one pass, nothing after it");
    let problem = "The library folder C:\\library is not there. Nothing is laid out until it is.";
    f.host.answer(cmd::LIBRARY_SYNC, json!({ "found": false, "sourceProblem": problem }));
    library.update(f.cx, |l, cx| l.sync_now(cx));
    f.cx.run_until_parked();
    assert_eq!(library.read_with(f.cx, |l, _| l.sync.clone()), crate::library::SyncState::Failed(problem.into()));
    f.host.fail(cmd::LIBRARY_SYNC, Some("no lock"));
    library.update(f.cx, |l, cx| l.sync_now(cx));
    f.cx.run_until_parked();
    assert_eq!(library.read_with(f.cx, |l, _| l.sync.clone()), crate::library::SyncState::Failed("no lock".into()));
}

#[gpui::test]
fn only_the_confirmation_action_sends_the_token_already_shown(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let lib = f.library();
    let library = lib.read_with(f.cx, |v, _| v.library.clone());
    f.host.answer(cmd::LIBRARY_SYNC, json!({ "found": true, "removalConfirmation": { "token": "seen", "message": "Confirm removal." } }));
    library.update(f.cx, |l, cx| l.sync_now(cx));
    f.cx.run_until_parked();
    assert_eq!(library.read_with(f.cx, |l, _| l.sync.clone()), crate::library::SyncState::Idle);
    library.update(f.cx, |l, cx| l.confirm_layout("stale", cx));
    library.update(f.cx, |l, cx| l.sync_now(cx));
    f.cx.run_until_parked();
    f.host.answer(cmd::LIBRARY_SYNC, json!({ "found": true }));
    library.update(f.cx, |l, cx| l.confirm_layout("seen", cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_SYNC), vec![json!({}), json!({}), json!({ "confirmation": "seen" })]);
}

/// A write the core could not finish keeps layout paused: what is said of it
/// has the one button that tries it again. Another problem of the source has
/// the ways to another folder beside it.
#[cfg(debug_assertions)]
#[gpui::test]
fn an_unfinished_write_can_be_tried_again_from_its_alert(cx: &mut TestAppContext) {
    let mut overview = demo::overview();
    overview["sourceProblem"] = json!("Luna has not finished writing skills/review to the Library.");
    let missing = overview.clone();
    overview["unfinishedWrite"] = json!(true);
    let mut f = open_as(cx, move |host| host.answer(cmd::LIBRARY_OVERVIEW, overview));
    let lib = f.library();
    let library = lib.read_with(f.cx, |v, _| v.library.clone());
    assert!(f.calls(cmd::LIBRARY_SYNC).is_empty(), "nothing lays out unasked while it is paused");
    let again = |f: &mut Fixture<'_>, answer: Value| {
        f.host.answer(cmd::LIBRARY_SYNC, answer);
        let at = f.cx.debug_bounds("lib-try-again").expect("the button is drawn").center();
        f.cx.simulate_click(at, gpui::Modifiers::none());
        f.cx.run_until_parked();
    };
    assert!(!shown(f.cx, "lib-source-change"));
    // Still unfinished, now with another reason.
    let mut still = missing.clone();
    still["sourceProblem"] = json!("Luna has not finished writing skills/review to the Library. Disk full.");
    still["unfinishedWrite"] = json!(true);
    again(&mut f, still);
    assert_eq!(f.calls(cmd::LIBRARY_SYNC), vec![json!({})]);
    let problem = library.read_with(f.cx, |l, _| l.overview.as_ref().and_then(|o| o.source_problem.clone()));
    assert!(problem.unwrap().ends_with("Disk full."));
    again(&mut f, missing);
    assert_eq!(f.calls(cmd::LIBRARY_SYNC).len(), 2);
    assert!(shown(f.cx, "lib-try-again") && shown(f.cx, "lib-source-change"));
}

/// Sync is the core's pass alone (ADR-0030): one command, after which it
/// says what it wrote and took out, what it left alone as not Luna's, and
/// what it could not do.
#[gpui::test]
fn a_sync_says_what_it_wrote_took_out_left_and_could_not_do(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let lib = f.library();
    let library = lib.read_with(f.cx, |v, _| v.library.clone());
    let mut o = demo::overview();
    o["places"] = json!([
        { "dest": "C:\\a\\skills\\review", "status": "failed", "problem": "not written over, its backup would not write" },
        { "dest": "C:\\b\\skills\\review", "status": "behind" },
        { "dest": "C:\\c\\CLAUDE.md", "status": "taken" },
        { "dest": "C:\\d\\skills\\review", "status": "current" },
    ]);
    o["written"] = json!(["C:\\d\\skills\\review"]);
    o["removed"] = json!(["C:\\e\\skills\\old", "C:\\e\\CLAUDE.md"]);
    o["notRemoved"] = json!(["C:\\f\\skills\\old: a link on the way"]);
    f.host.answer(cmd::LIBRARY_SYNC, o);
    library.update(f.cx, |l, cx| l.sync_now(cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_SYNC), vec![json!({})]);
    let crate::library::SyncState::Synced(r) = library.read_with(f.cx, |l, _| l.sync.clone()) else { panic!("not synced") };
    assert_eq!((r.written, r.removed, r.foreign), (1, 2, 1));
    assert!(!r.clean(), "a copy not laid out is no success");
    assert!(r.said().contains("Not done: C:\\a\\skills\\review: not written over, its backup would not write."), "{}", r.said());
    assert!(r.said().contains("C:\\b\\skills\\review: changed there while Luna wrote the copies"), "{}", r.said());
    assert!(r.said().contains("Not done: C:\\f\\skills\\old: a link on the way."), "{}", r.said());
}

/// An editor left alone schedules nothing: its caret is steady and nothing
/// polls.
#[gpui::test]
fn the_library_editor_is_still_while_left_alone(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let lib = f.library();
    f.select(&lib, Sel::Skill("review".into()));
    let state = lib.read_with(f.cx, |v, cx| v.editor.clone().unwrap().read(cx).state.clone());
    state.update_in(f.cx, |s, window, cx| s.focus(window, cx));
    f.cx.run_until_parked();
    // The highlighter parses within a budget of real time, and past it in
    // the background after a 150 ms wait (gpui-component's PARSE_DEBOUNCE):
    // on a slow machine that parse lands later and redraws once. Waited out
    // here, so what is counted below is only what comes of itself.
    f.cx.executor().advance_clock(Duration::from_secs(1));
    f.cx.run_until_parked();
    let seen = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = seen.clone();
    let _watch = f.cx.update(|_, cx| cx.observe(&state, move |_, _| count.set(count.get() + 1)));
    f.cx.executor().advance_clock(Duration::from_secs(60));
    f.cx.run_until_parked();
    assert_eq!(seen.get(), 0, "the editor notified while nothing happened");
    let calls = f.panel_calls();
    f.cx.executor().advance_clock(Duration::from_secs(600));
    f.cx.run_until_parked();
    assert_eq!(f.panel_calls(), calls, "nothing asked of the host on its own (the status bar's polling aside)");
}

#[gpui::test]
fn the_delivery_changes_while_open_without_polling_docker(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        host.answer(cmd::ENVIRONMENT_LIST, json!({"revision":1,"available":true,"canCreate":true,"environments":[]}));
    });
    let panel = f.environments();
    let calls = f.calls(cmd::ENVIRONMENT_LIST);
    for status in ["Settings pending", "Settings applied"] {
        assert!(f.mailbox.event(crate::event::ENVIRONMENT_DELIVERY, serde_json::json!({"id":"work","summary":status})));
        f.cx.run_until_parked();
        panel.read_with(f.cx, |v, cx| assert_eq!(v.store.read(cx).delivered("work"), Some(status)));
    }
    assert_eq!(f.calls(cmd::ENVIRONMENT_LIST), calls);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn settings_gsync_turn_off_is_available_after_dont_ask_again(cx: &mut TestAppContext) {
    use crate::desktop::cmd::{GSYNC_STATUS, GSYNC_TURN_OFF};
    let mut f = open_as(cx, |host| {
        host.answer(cmd::WINDOW_PREFS, json!({ "gsyncAsk": false }));
        host.answer(
            GSYNC_STATUS,
            json!({ "state": "available", "profile": "Luna", "shared": { "kind": "names", "value": ["luna.exe", "game-launcher.exe"] } }),
        );
        host.answer(GSYNC_TURN_OFF, json!({ "state": "off" }));
    });
    f.settings();
    press(&mut f, "settings-page-window");
    assert!(f.host.calls_of(GSYNC_TURN_OFF).is_empty());
    press(&mut f, "settings-gsync-turn-off");
    assert_eq!(f.host.calls_of(GSYNC_TURN_OFF), [json!({ "profile": "Luna", "own": false })]);
    assert!(f.cx.debug_bounds("settings-gsync-turn-off").is_none());
    assert!(f.host.sends_of(cmd::SET_WINDOW_PREFS).is_empty());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn editor_settings_save_the_typed_command(cx: &mut TestAppContext) {
    let mut f = open(cx);
    f.settings();
    press(&mut f, "settings-editor-input");
    f.cx.simulate_input("code --reuse-window");
    f.cx.run_until_parked();
    assert!(f.host.sends_of(cmd::SET_WINDOW_PREFS).is_empty());
    press(&mut f, "settings-editor-save");
    assert_eq!(f.host.sends_of(cmd::SET_WINDOW_PREFS)[0]["prefs"]["editor"], "code --reuse-window");
}

#[gpui::test]
fn settings_open_before_native_hello_loads_and_refreshes_in_place(cx: &mut TestAppContext) {
    let mut f = open_with_core(cx, |_| {}, LinkState::Starting);
    let settings = f.settings();
    let reads = [cmd::HELPER_SETTINGS, cmd::CODEX_TRUSTED_ROOTS, cmd::TRUST_CODEX_HOOKS, cmd::COPY_ON_SELECT, cmd::WAITING_TEXTS];
    for cmd in reads {
        assert!(f.calls(cmd).is_empty(), "{cmd} was bound before hello");
    }
    assert!(settings.read_with(f.cx, |v, _| v.helpers.is_none() && v.trusted.is_none() && v.copy_on_select.is_none()));
    f.connect(2);
    assert!(settings.read_with(f.cx, |v, _| v.helpers.is_some() && v.trusted.is_some() && v.copy_on_select.as_deref() == Some("off")));

    f.host.defer(cmd::SET_COPY_ON_SELECT);
    settings.update(f.cx, |v, cx| v.set_copy_on_select("on", cx));
    f.cx.run_until_parked();
    f.host.answer(cmd::COPY_ON_SELECT, json!("account"));
    f.connect(3);
    assert!(f.host.resolve(cmd::SET_COPY_ON_SELECT, Ok(json!("on"))));
    f.cx.run_until_parked();
    for cmd in reads {
        assert_eq!(f.calls(cmd).len(), 2, "{cmd}");
    }
    assert_eq!(f.calls(cmd::SET_COPY_ON_SELECT), [json!({"value":"on"})]);
    assert_eq!(settings.read_with(f.cx, |v, _| v.copy_on_select.clone()).as_deref(), Some("account"));
}

#[gpui::test]
fn accounts_open_before_native_hello_load_in_place(cx: &mut TestAppContext) {
    let mut f = open_with_core(cx, |_| {}, LinkState::Starting);
    let accounts = f.accounts();
    assert!(accounts.read_with(f.cx, |v, _| v.accounts.is_none()));
    f.connect(2);
    assert!(accounts.read_with(f.cx, |v, _| v.accounts.is_some() && v.sync.is_some() && v.blocked.is_some()));
}

#[gpui::test]
fn accounts_edits_do_not_follow_the_next_native_hello(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| host.reconnect(1));
    let accounts = f.accounts();
    let account = accounts.read_with(f.cx, |v, _| v.accounts.as_ref().unwrap()[0].clone());
    // The transport went away, but the old controls are still on screen.
    f.host.disconnect();
    accounts.update(f.cx, |v, cx| {
        v.set_agents_may(&account, false, cx);
        v.set_parent(Provider::Claude, None, cx);
        v.set_sync_on_start(true, cx);
        v.sync_now(Provider::Claude, cx);
    });
    f.connect(2);
    for cmd in [cmd::SET_AGENT_ACCOUNT, cmd::SET_SETTINGS_PARENT, cmd::SET_SETTINGS_SYNC_ON_START, cmd::SYNC_SETTINGS_NOW] {
        assert!(f.host.calls_of(cmd).is_empty(), "{cmd} followed the next hello");
    }
    f.host.defer(cmd::SET_AGENT_ACCOUNT);
    f.host.defer(cmd::SYNC_SETTINGS_NOW);
    accounts.update(f.cx, |v, cx| {
        v.set_agents_may(&account, false, cx);
        v.sync_now(Provider::Claude, cx);
    });
    f.cx.run_until_parked();
    f.connect(3);
    assert!(f.host.resolve(cmd::SET_AGENT_ACCOUNT, Ok(json!(["stale"]))));
    assert!(f.host.resolve(cmd::SYNC_SETTINGS_NOW, Err("stale sync reply".into())));
    f.cx.run_until_parked();
    assert!(accounts.read_with(f.cx, |v, _| v.sync_note.is_empty() && !v.blocked.as_ref().unwrap().iter().any(|key| key == "stale")));
}

#[gpui::test]
fn library_open_before_native_hello_loads_in_place(cx: &mut TestAppContext) {
    let mut f = open_with_core(cx, |_| {}, LinkState::Starting);
    let library = f.library();
    assert!(f.calls(cmd::LIBRARY_OVERVIEW).is_empty());
    f.connect(2);
    assert_eq!(f.calls(cmd::LIBRARY_OVERVIEW).len(), 1);
    assert_eq!(f.calls(cmd::LIBRARY_DRAFT).len(), 1);
    assert!(library.read_with(f.cx, |v, cx| v.library.read(cx).overview.is_some()));
}

#[gpui::test]
fn settings_read_every_row_and_write_each_change(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let s = f.settings();
    for c in [cmd::WINDOW_PREFS, cmd::HELPER_SETTINGS, cmd::CODEX_TRUSTED_ROOTS, cmd::TRUST_CODEX_HOOKS, cmd::COPY_ON_SELECT] {
        // The window's workspace asked for the preferences at its start too.
        let asked = if c == cmd::WINDOW_PREFS { 2 } else { 1 };
        assert_eq!(f.calls(c).len(), asked, "{c}");
    }
    assert_eq!(f.calls(cmd::CLI_STATUS), vec![json!({ "provider": "claude" }), json!({ "provider": "codex" })]);
    assert!(f.calls(cmd::GET_ACCOUNTS_ROOT).is_empty());

    s.update(f.cx, |v, cx| v.set_prefs(|p| p.sound = false, cx));
    s.update(f.cx, |v, cx| v.set_prefs(|p| p.new_chat.tools = true, cx));
    assert_eq!(
        f.host.sends_of(cmd::SET_WINDOW_PREFS),
        vec![
            json!({ "prefs": { "sound": false, "newChat": { "worktree": true, "tools": false }, "gsyncAsk": true, "editor": "" } }),
            json!({ "prefs": { "sound": false, "newChat": { "worktree": true, "tools": true }, "gsyncAsk": true, "editor": "" } }),
        ]
    );

    s.update(f.cx, |v, cx| {
        v.set_max_helpers(9, cx);
        v.edit_trusted("D:\\work".into(), true, cx);
    });
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::SET_MAX_HELPERS), vec![json!({ "n": 9 })]);
    assert_eq!(f.calls(cmd::EDIT_CODEX_TRUSTED_ROOT), vec![json!({ "root": "D:\\work", "add": true })]);
    assert_eq!(s.read_with(f.cx, |v, _| v.trusted.clone()), Some(vec!["E:\\Projects".into(), "D:\\work".into()]));

    assert_eq!(s.read_with(f.cx, |v, _| v.trust_codex_hooks), Some(true));
    s.update(f.cx, |v, cx| v.set_trust_codex_hooks(false, cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::SET_TRUST_CODEX_HOOKS), [json!({"on": false})]);
    assert_eq!(s.read_with(f.cx, |v, _| v.trust_codex_hooks), Some(false));

    // Claude Code's copy-on-select: off as read, then each of the three.
    assert_eq!(s.read_with(f.cx, |v, _| v.copy_on_select.clone()).as_deref(), Some("off"));
    for value in ["account", "on", "off"] {
        s.update(f.cx, |v, cx| v.set_copy_on_select(value, cx));
        f.cx.run_until_parked();
        assert_eq!(s.read_with(f.cx, |v, _| v.copy_on_select.clone()).as_deref(), Some(value));
    }
    assert_eq!(f.calls(cmd::SET_COPY_ON_SELECT), vec![json!({ "value": "account" }), json!({ "value": "on" }), json!({ "value": "off" })]);

    // The waiting texts: the switch keeps the texts, the field the switch.
    use crate::dto::WaitingTexts;
    let kept = |f: &mut Fixture<'_>| s.read_with(f.cx, |v, _| v.waiting.clone()).unwrap();
    assert_eq!(kept(&mut f), WaitingTexts::default());
    f.cx.update(|window, cx| s.update(cx, |v, cx| v.type_waiting("HALF TYPED", window, cx)));
    s.update(f.cx, |v, cx| v.set_waiting(WaitingTexts { on: false, ..WaitingTexts::default() }, cx));
    f.cx.run_until_parked();
    assert_eq!(kept(&mut f), WaitingTexts { on: false, ..WaitingTexts::default() });
    assert_eq!(s.read_with(f.cx, |v, cx| v.waiting_unsaved(cx)), Some(vec!["HALF TYPED".into()]), "typed and not saved: still there");
    f.cx.update(|window, cx| s.update(cx, |v, cx| v.type_waiting(" NEEDS INPUT,, QUESTIONS: ", window, cx)));
    s.update(f.cx, |v, cx| v.save_waiting(cx));
    f.cx.run_until_parked();
    assert_eq!(kept(&mut f), WaitingTexts { on: false, texts: vec!["NEEDS INPUT".into(), "QUESTIONS:".into()] });

    // A failure is said on its page.
    f.host.fail(cmd::SET_MAX_HELPERS, Some("refused"));
    s.update(f.cx, |v, cx| v.set_max_helpers(40, cx));
    f.cx.run_until_parked();
    assert_eq!(s.read_with(f.cx, |v, _| v.error.clone()), Some((Page::Helpers, "refused".into())));
}

#[gpui::test]
fn a_clis_check_goes_to_the_host_and_its_pass_is_followed(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let s = f.settings();
    s.update(f.cx, |v, cx| v.check_cli(Provider::Codex, cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::CLI_UPDATE_NOW), vec![json!({ "provider": "codex" })]);
    let versions = f.calls(cmd::CLI_VERSIONS).len();
    // The pass, as `cli://status` tells it.
    let status =
        |phase: &str| json!({ "provider": "codex", "phase": phase, "version": "0.170.0", "latest": "0.171.0", "got": 5, "total": 10 });
    assert!(f.mailbox.event(super::event::CLI_STATUS, status("downloading")));
    f.cx.run_until_parked();
    assert_eq!(s.read_with(f.cx, |v, _| crate::settings::cli_line(v, Provider::Codex)).as_deref(), Some("Downloading 0.171.0: 50%"));
    assert!(f.mailbox.event(super::event::CLI_STATUS, status("idle")));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::CLI_VERSIONS).len(), versions + 1, "its versions read again once it is done");

    // A failure is said under its CLI.
    f.host.fail(cmd::CLI_UPDATE_NOW, Some("offline"));
    s.update(f.cx, |v, cx| v.check_cli(Provider::Claude, cx));
    f.cx.run_until_parked();
    assert_eq!(s.read_with(f.cx, |v, _| v.clis[0].error.clone()).as_deref(), Some("offline"));
}

/// The canary's rollback moves a CLI's version with no pass to tell of it:
/// `cli://canary` has an open Settings read that CLI's status and versions
/// again.
#[gpui::test]
fn a_canary_event_reads_the_clis_status_and_versions_again(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let _s = f.settings();
    let of = |f: &Fixture<'_>, cmd: &str| f.calls(cmd).iter().filter(|a| a["provider"] == "claude").count();
    let (status, versions) = (of(&f, cmd::CLI_STATUS), of(&f, cmd::CLI_VERSIONS));
    assert!(f.mailbox.event(super::event::CLI_CANARY, json!({ "provider": "claude", "version": "2.1.330" })));
    f.cx.run_until_parked();
    assert_eq!((of(&f, cmd::CLI_STATUS), of(&f, cmd::CLI_VERSIONS)), (status + 1, versions + 1));
}

/// A read asked as Settings opened, just before a rollback, that the host
/// answers after the read the rollback's `cli://canary` asked for: the late
/// one says the version turned away, and loses.
#[gpui::test]
fn a_late_answer_to_an_earlier_read_does_not_undo_the_rollbacks(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |h| h.defer(cmd::CLI_VERSIONS));
    let s = f.settings();
    let on = |v: &str| -> Result<Value, String> { Ok(json!({ "versions": [{ "dir": v, "version": v, "current": true }] })) };
    assert!(f.mailbox.event(super::event::CLI_CANARY, json!({ "provider": "claude", "version": "2.1.330" })));
    f.cx.run_until_parked();
    // Asked: Claude's and Codex's as it opened, then Claude's again.
    assert!(f.host.resolve_newest(cmd::CLI_VERSIONS, on("2.1.328")));
    f.cx.run_until_parked();
    assert!(f.host.resolve(cmd::CLI_VERSIONS, on("2.1.330")), "Claude's first read, late");
    assert!(f.host.resolve(cmd::CLI_VERSIONS, on("0.170.0")), "Codex's");
    f.cx.run_until_parked();
    let current = |f: &mut Fixture<'_>, i: usize| {
        s.read_with(f.cx, |v, _| v.clis[i].versions.as_ref().and_then(|x| x.current()).map(|r| r.version.clone()))
    };
    assert_eq!(current(&mut f, 0).as_deref(), Some("2.1.328"), "the rollback's read stands");
    assert_eq!(current(&mut f, 1).as_deref(), Some("0.170.0"), "another CLI's read is its own");
}

#[gpui::test]
fn going_back_is_open_only_where_a_version_is_kept_and_nothing_refuses_it(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let s = f.settings();
    let versions = |f: &mut Fixture<'_>, i: usize| s.read_with(f.cx, |v, _| v.clis[i].versions.clone().unwrap());
    assert_eq!(versions(&mut f, 0).back_to(), Some(("2.1.328", None)));
    // Refused: the core's words for why.
    assert_eq!(versions(&mut f, 1).back_to(), Some(("0.168.0", Some("0.168.0 is older than 0.169.0, the oldest this Luna runs"))));
    s.update_in(f.cx, |v, window, cx| assert!(v.drive_ask("codex", window, cx)));
    assert_eq!(asked(&mut f, &s), None, "a refused one asks nothing");
    // Nothing kept.
    assert_eq!(crate::settings::CliVersions::default().back_to(), None);
    // No current version shown to go back from.
    let mut versions = crate::settings::CliVersions { way_back: Some(Default::default()), ..Default::default() };
    assert_eq!(versions.back_to(), None);
    versions.versions.push(crate::settings::VersionRow { version: "2.1.330".into(), current: true, ..Default::default() });
    assert!(versions.back_to().is_some());
    assert!(f.calls(cmd::CLI_ROLL_BACK).is_empty());
}

/// The question Settings has up: its title and what it says.
fn asked(f: &mut Fixture<'_>, s: &Entity<SettingsPanel>) -> Option<(String, String)> {
    s.update(f.cx, |v, cx| v.asking(cx))
}

/// Puts a question of Settings up, as its button does.
fn ask_of(f: &mut Fixture<'_>, s: &Entity<SettingsPanel>, which: &str) {
    s.update_in(f.cx, |v, window, cx| assert!(v.drive_ask(which, window, cx)));
}

#[gpui::test]
fn roll_back_asks_once_naming_both_versions_and_then_goes_back_from_the_one_seen(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let s = f.settings();
    ask_of(&mut f, &s, "claude");
    let (title, body) = asked(&mut f, &s).unwrap();
    assert_eq!(title, "Go back to Claude Code 2.1.328?");
    assert!(body.starts_with("On This PC. Sessions already running keep the version they run; the next ones start on 2.1.328."), "{body}");
    // No: nothing is sent.
    s.update(f.cx, |v, cx| v.answer_no(cx));
    f.cx.run_until_parked();
    assert!(f.calls(cmd::CLI_ROLL_BACK).is_empty());

    // Yes: the version the person saw is the `from`, and what the core says
    // it did is shown; the CLI's versions are read again.
    let (statuses, versions) = (f.calls(cmd::CLI_STATUS).len(), f.calls(cmd::CLI_VERSIONS).len());
    ask_of(&mut f, &s, "claude");
    s.update_in(f.cx, |v, window, cx| v.answer_yes(window, cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::CLI_ROLL_BACK), vec![json!({ "provider": "claude", "from": "2.1.330" })]);
    assert_eq!(
        s.read_with(f.cx, |v, _| v.clis[0].rolled.clone()),
        Some(Ok(crate::settings::RolledBack { from: "2.1.330".into(), to: "2.1.328".into() }))
    );
    assert_eq!((f.calls(cmd::CLI_STATUS).len(), f.calls(cmd::CLI_VERSIONS).len()), (statuses + 1, versions + 1));
    assert!(!s.read_with(f.cx, |v, _| v.clis[0].rolling));
    assert_eq!(asked(&mut f, &s), None);
}

#[gpui::test]
fn a_rollback_the_core_refuses_says_why_and_a_moved_version_is_looked_at_again(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let s = f.settings();
    let versions = f.calls(cmd::CLI_VERSIONS).len();
    // Something else moved the CLI between the look and the click.
    let moved = "the current version changed (it is 2.1.331 now); look again";
    f.host.fail(cmd::CLI_ROLL_BACK, Some(moved));
    ask_of(&mut f, &s, "claude");
    s.update_in(f.cx, |v, window, cx| v.answer_yes(window, cx));
    f.cx.run_until_parked();
    assert_eq!(s.read_with(f.cx, |v, _| v.clis[0].rolled.clone()), Some(Err(moved.into())));
    assert_eq!(f.calls(cmd::CLI_VERSIONS).len(), versions + 1, "the versions are read again");
    assert!(!s.read_with(f.cx, |v, _| v.clis[0].rolling));

    // Any other refusal is said and nothing is read again; asking again
    // clears it, and a success replaces it.
    f.host.fail(cmd::CLI_ROLL_BACK, Some("2.1.328: no longer whole"));
    ask_of(&mut f, &s, "claude");
    s.update_in(f.cx, |v, window, cx| v.answer_yes(window, cx));
    f.cx.run_until_parked();
    assert_eq!(s.read_with(f.cx, |v, _| v.clis[0].rolled.clone()), Some(Err("2.1.328: no longer whole".into())));
    assert_eq!(f.calls(cmd::CLI_VERSIONS).len(), versions + 1);
    assert_eq!(f.calls(cmd::CLI_ROLL_BACK).len(), 2);
    f.host.fail(cmd::CLI_ROLL_BACK, None);
    ask_of(&mut f, &s, "claude");
    s.update_in(f.cx, |v, window, cx| v.answer_yes(window, cx));
    f.cx.run_until_parked();
    assert!(s.read_with(f.cx, |v, _| v.clis[0].rolled.clone()).is_some_and(|r| r.is_ok()));
}

#[gpui::test]
fn accounts_list_with_their_limits_and_add_rename_delete_and_sync(cx: &mut TestAppContext) {
    let mut f = open(cx);
    // The window's own chat list asked for them at its start.
    let listed = f.calls(cmd::LIST_ACCOUNTS).len();
    let a = f.accounts();
    assert_eq!(f.calls(cmd::LIST_ACCOUNTS).len(), listed + 1);
    let claude = f.calls(cmd::ACCOUNT_LIMITS);
    assert_eq!(claude.len(), 2);
    assert_eq!(claude[0], json!({ "accountPath": "C:\\Users\\me\\luna-accounts\\anthropic\\work", "force": false }));
    assert_eq!(f.calls(cmd::CODEX_LIMITS), vec![json!({ "accountPath": "C:\\Users\\me\\luna-accounts\\openai\\main", "force": false })]);
    let worst = a.read_with(f.cx, |v, _| match v.limits.get("C:\\Users\\me\\luna-accounts\\anthropic\\work") {
        Some(crate::accounts::LimitsState::Got(l)) => l.worst(),
        other => panic!("{other:?}"),
    });
    assert!((worst - 0.88).abs() < 1e-6);

    // Refresh: past the cache.
    let work = a.read_with(f.cx, |v, _| v.accounts.clone().unwrap()[0].clone());
    a.update(f.cx, |v, cx| v.ask_limits(&work, true, cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::ACCOUNT_LIMITS).last(), Some(&json!({ "accountPath": work.path, "force": true })));

    // Add.
    add_account(&mut f, "codex", " spare ");
    assert_eq!(f.calls(cmd::CREATE_ACCOUNT), vec![json!({ "provider": "codex", "name": "spare" })]);
    assert!(f.calls(cmd::LIST_ACCOUNTS).len() >= listed + 2, "the list read again, by this window and the chat list's");
    let panel = f.accounts_panel();
    assert!(panel.read_with(f.cx, |v, _| v.add_field().is_none()), "its form is over");

    // Rename and delete; delete asks first.
    a.update(f.cx, |v, cx| v.rename(&work, "office", &crate::accounts::Identity { path: work.path.clone(), id: "f00d:01".into() }, cx));
    f.cx.run_until_parked();
    assert_eq!(
        f.calls(cmd::RENAME_ACCOUNT),
        vec![json!({ "provider": "claude", "name": "work", "to": "office", "path": work.path, "id": "f00d:01" })]
    );
    // The question names the folder as it is now, and the yes is bound to it.
    let home = account_of(&mut f, &a, 1);
    f.host.answer(cmd::ACCOUNT_IDENTITY, json!({ "path": home.path, "id": "f00d:12" }));
    a.update(f.cx, |v, cx| v.ask_delete(1, cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::ACCOUNT_IDENTITY), vec![json!({ "provider": "claude", "name": "home" })]);
    assert_eq!(a.read_with(f.cx, |v, _| v.asking_delete().map(|x| x.name.clone())).as_deref(), Some("home"));
    assert!(f.calls(cmd::DELETE_ACCOUNT_CHECKED).is_empty());
    a.update(f.cx, |v, cx| v.answer_yes(cx));
    f.cx.run_until_parked();
    assert_eq!(
        f.calls(cmd::DELETE_ACCOUNT_CHECKED),
        vec![json!({ "provider": "claude", "name": "home", "path": home.path, "id": "f00d:12" })]
    );
    assert!(f.calls("delete_account").is_empty(), "never the unbound one");
    // A folder that cannot be named: no question, the reason said.
    f.host.fail(cmd::ACCOUNT_IDENTITY, Some("not an account folder of Luna's (a link)"));
    a.update(f.cx, |v, cx| v.ask_delete(0, cx));
    f.cx.run_until_parked();
    assert!(a.read_with(f.cx, |v, _| v.asking_delete().is_none() && v.error.as_deref().is_some_and(|e| e.contains("link"))));

    // A failure is said at the top.
    f.host.fail(cmd::RENAME_ACCOUNT, Some("the account is in use"));
    a.update(f.cx, |v, cx| v.rename(&work, "x", &crate::accounts::Identity { path: work.path.clone(), id: "f00d:01".into() }, cx));
    f.cx.run_until_parked();
    assert_eq!(a.read_with(f.cx, |v, _| v.error.clone()).as_deref(), Some("the account is in use"));

    // The settings' parent, sync now and at every start. The parent is read
    // again after the rename and the deletion.
    assert_eq!(f.calls(cmd::SETTINGS_SYNC_STATE).len(), 3);
    a.update(f.cx, |v, cx| {
        v.set_parent(Provider::Claude, Some("home".into()), cx);
        v.set_parent(Provider::Codex, None, cx);
        v.set_sync_on_start(true, cx);
        v.sync_now(Provider::Claude, cx);
    });
    f.cx.run_until_parked();
    assert_eq!(
        f.calls(cmd::SET_SETTINGS_PARENT),
        vec![json!({ "provider": "claude", "parent": "home" }), json!({ "provider": "codex", "parent": null })]
    );
    assert_eq!(f.calls(cmd::SET_SETTINGS_SYNC_ON_START), vec![json!({ "on": true })]);
    assert_eq!(f.calls(cmd::SYNC_SETTINGS_NOW), vec![json!({ "provider": "claude" })]);
    assert_eq!(a.read_with(f.cx, |v, _| v.sync_note.get(&Provider::Claude).cloned()).as_deref(), Some("Copied to 1 account."));
}

#[gpui::test]
fn accounts_editor_overwrite_rechecks_the_reported_revision_and_force_needs_confirmation(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| demo::account_editor(host, "accounts-editor-json"));
    let panel = f.accounts();
    panel.update_in(f.cx, |v, w, cx| v.edit_nth(0, w, cx));
    f.cx.run_until_parked();
    let binding = json!({ "provider": "claude", "name": "work", "accountId": "f00d:01" });
    assert_eq!(f.calls(cmd::READ_ACCOUNT_CONFIG), vec![binding]);
    let act = |f: &mut Fixture<'_>, action, text| {
        assert!(panel.update_in(f.cx, |v, window, cx| v.editor_drive(action, text, window, cx)));
        f.cx.run_until_parked();
    };
    act(&mut f, "text", "{");
    let draft = f.host.sends_of(cmd::SET_ACCOUNT_CONFIG_DRAFT);
    assert_eq!(draft[0]["draft"]["revision"], "opened");
    assert_eq!(draft[0]["draft"]["text"], "{");
    act(&mut f, "save", "");
    let saves = f.calls(cmd::WRITE_ACCOUNT_CONFIG_CHECKED);
    assert_eq!(saves.len(), 1);
    assert_eq!((saves[0]["revision"].as_str(), saves[0]["force"].as_bool()), (Some("opened"), Some(false)));
    act(&mut f, "save", "");
    assert_eq!(f.calls(cmd::WRITE_ACCOUNT_CONFIG_CHECKED).len(), 1, "Save stays off in conflict");
    f.host.answer(
        cmd::WRITE_ACCOUNT_CONFIG_CHECKED,
        json!({ "status": "invalid", "problem": { "message": "does not parse", "line": 1, "column": 1 } }),
    );
    act(&mut f, "overwrite", "");
    let saves = f.calls(cmd::WRITE_ACCOUNT_CONFIG_CHECKED);
    assert_eq!(saves.len(), 2);
    assert_eq!((saves[1]["revision"].as_str(), saves[1]["force"].as_bool()), (Some("new-on-disk"), Some(false)));
    act(&mut f, "save", "");
    assert_eq!(f.calls(cmd::WRITE_ACCOUNT_CONFIG_CHECKED).len(), 2, "A second Save is not consent");
    f.host.answer(cmd::WRITE_ACCOUNT_CONFIG_CHECKED, json!({ "status": "conflict", "revision": "newer" }));
    act(&mut f, "yes", "");
    let saves = f.calls(cmd::WRITE_ACCOUNT_CONFIG_CHECKED);
    assert_eq!((saves[2]["revision"].as_str(), saves[2]["force"].as_bool()), (Some("new-on-disk"), Some(true)));
    f.host.answer(
        cmd::WRITE_ACCOUNT_CONFIG_CHECKED,
        json!({ "status": "saved", "revision": "saved", "willOverwriteOnSync": false, "durabilityError": null }),
    );
    act(&mut f, "overwrite", "");
    let saves = f.calls(cmd::WRITE_ACCOUNT_CONFIG_CHECKED);
    assert_eq!((saves[3]["revision"].as_str(), saves[3]["force"].as_bool()), (Some("newer"), Some(false)));
    assert_eq!(f.host.sends_of(cmd::SET_ACCOUNT_CONFIG_DRAFT).last().unwrap()["draft"], Value::Null);
}

fn hooks_act(f: &mut Fixture<'_>, action: &str, text: &str) {
    let panel = f.library();
    assert!(panel.update_in(f.cx, |v, window, cx| v.drive_hook(action, text, window, cx)), "{action} {text}");
    f.cx.run_until_parked();
}

fn hooks_state(f: &mut Fixture<'_>) -> (bool, String) {
    let panel = f.library();
    let (can_save, said) = panel.read_with(f.cx, |v, cx| v.hook_state(cx));
    (can_save, said.unwrap_or_default())
}

/// The library with one account's hooks and none of the others'.
fn hooks_of<'a>(cx: &'a mut TestAppContext, scene: &'static str, account: &'static str) -> Fixture<'a> {
    let mut f = open_as(cx, move |host| {
        demo::account_hooks(host, scene);
        let mut o = demo::overview();
        o["accounts"].as_array_mut().unwrap().retain(|a| a["name"] == account);
        host.answer(cmd::LIBRARY_OVERVIEW, o);
    });
    f.library();
    f
}

#[gpui::test]
fn a_hook_is_edited_with_what_the_file_had_and_follows_a_changed_file(cx: &mut TestAppContext) {
    let mut f = hooks_of(cx, "claude", "work");
    let binding = json!({ "provider": "claude", "name": "work", "accountId": "f00d:01" });
    assert_eq!(f.calls(cmd::ACCOUNT_HOOKS), vec![binding]);
    // Another type of hook has no form here.
    hooks_act(&mut f, "find", "hooks.example.com");
    hooks_act(&mut f, "edit", "0");
    let panel = f.library();
    assert!(!panel.read_with(f.cx, |v, cx| v.hook_form_open(cx)));
    hooks_act(&mut f, "find", "check_command.py");
    hooks_act(&mut f, "edit", "0");
    assert!(!hooks_state(&mut f).0, "nothing changed yet");
    hooks_act(&mut f, "command", " ");
    assert!(!hooks_state(&mut f).0, "a command is needed");
    hooks_act(&mut f, "command", "echo \"a\"");
    hooks_act(&mut f, "timeout", " 45 ");
    f.cx.simulate_keystrokes(&crate::keys::primary_chord("s"));
    f.cx.run_until_parked();
    let sent = json!({
        "provider": "claude", "name": "work", "accountId": "f00d:01", "file": "settings.json", "revision": "opened",
        "change": { "action": "edit", "at": { "event": "PreToolUse", "group": 0, "handler": 0 },
            "hook": { "event": "PreToolUse", "matcher": "Bash|Edit", "command": "echo \"a\"", "timeout": "45" } },
        "effects": { "hooks": [] },
    });
    assert_eq!(f.calls(cmd::CHANGE_ACCOUNT_HOOK), vec![sent]);
    // The file changed, the hook did not: what was typed can still be saved.
    assert_eq!(f.calls(cmd::ACCOUNT_HOOKS).len(), 2);
    let (can_save, said) = hooks_state(&mut f);
    assert!(can_save && said.contains("changed on disk"), "{said}");
    f.host.answer(cmd::ACCOUNT_HOOKS, json!([]));
    hooks_act(&mut f, "save", "");
    let (can_save, said) = hooks_state(&mut f);
    assert!(!can_save && said.contains("This hook changed on disk"), "{said}");
}

/// Equal hooks of several accounts are one entry; a change goes to the one
/// account it was made for, and the page follows the hook it became.
#[gpui::test]
fn equal_hooks_are_one_entry_and_each_account_changes_its_own(cx: &mut TestAppContext) {
    let saved = json!({ "status": "saved", "revision": "saved", "willOverwriteOnSync": false, "durabilityError": null });
    let mut f = open_as(cx, |host| {
        demo::account_hooks(host, "claude");
        host.answer(cmd::CHANGE_ACCOUNT_HOOK, saved);
    });
    let lib = f.library();
    let hooks = |f: &mut Fixture<'_>| {
        let listed = f.library().read_with(f.cx, |v, cx| v.listed(cx));
        listed.into_iter().filter(|(name, _)| name == "check_command.py").collect::<Vec<_>>()
    };
    assert_eq!(hooks(&mut f), [("check_command.py".into(), "claude/work, claude/home and codex/main".into())]);
    hooks_act(&mut f, "find", "check_command.py");
    let entry = lib.read_with(f.cx, |v, _| v.selected.clone());
    hooks_act(&mut f, "edit", "1");
    hooks_act(&mut f, "timeout", "45");
    f.host.respond(cmd::ACCOUNT_HOOKS, |args| {
        let timeout = if args["name"] == "home" { "45" } else { "30" };
        json!([{ "file": "settings.json", "revision": "opened", "error": null, "cut": false, "off": false, "willOverwriteOnSync": false, "hooks": [{
            "at": { "event": "PreToolUse", "group": 0, "handler": 0 }, "matcher": "Bash|Edit", "kind": "command", "timeout": timeout,
            "runs": "python3 C:\\Users\\me\\hooks\\check_command.py --strict", "fields": ["statusMessage x"], "others": "a1", "editable": true, "removable": true,
            "missing": null, "review": null }] }])
    });
    hooks_act(&mut f, "save", "");
    let sent = f.calls(cmd::CHANGE_ACCOUNT_HOOK);
    assert_eq!((sent.len(), &sent[0]["name"], &sent[0]["change"]["hook"]["timeout"]), (1, &json!("home"), &json!("45")));
    // It does something else now: an entry of its own, which the page follows.
    assert_ne!(lib.read_with(f.cx, |v, _| v.selected.clone()), entry);
    assert!(lib.read_with(f.cx, |v, cx| v.sentence(cx)).starts_with("Runs on claude/home before"));
    let listed = lib.read_with(f.cx, |v, cx| v.listed(cx));
    assert_eq!(listed.iter().filter(|(name, _)| name.starts_with("check_command.py")).count(), 2, "{listed:?}");
}

/// Every account's hooks on both hosts, each entry saying where it runs and
/// what keeps it from running.
#[gpui::test]
fn library_says_where_each_hook_runs(cx: &mut TestAppContext) {
    let answers = FakeHost::new();
    let mut f = open_as(cx, |host| crate::library::demo::answer(host, &answers, "library"));
    let (_, guest) = accounts_targets::add(&mut f, "dev-box", 'b', "up");
    crate::library::demo::answer(&FakeHost::new(), &guest, "library");
    let lib = f.library();
    let said = |f: &mut Fixture<'_>, name: &str| {
        hooks_act(f, "find", name);
        lib.read_with(f.cx, |v, cx| v.sentence(cx))
    };
    let when = "before a tool runs, only for";
    assert_eq!(said(&mut f, "check_command.py"), format!("Runs on claude/work, claude/home and claude/lab {when} Bash and Edit."));
    assert_eq!(said(&mut f, "check_paths.sh"), format!("Runs on claude/work and claude/box in dev-box {when} Bash."));
    assert_eq!(said(&mut f, "notify.ps1"), "Should run on claude/home when a turn ends, but its script is missing.");
    assert_eq!(said(&mut f, "codex_done.py"), "Will run on codex/main when a turn ends, once you review it in Codex.");
    assert_eq!(said(&mut f, "write_log.py"), "Runs nowhere now. On codex/main: it is turned off in Codex.");
    let fix = lib.read_with(f.cx, |v, cx| v.to_fix(cx));
    let texts: Vec<_> = fix.iter().map(|(name, text)| (name.as_str(), text.as_str())).collect();
    assert_eq!(
        texts,
        [
            ("pc-rules", "claude/lab reads its own CLAUDE.md instead."),
            ("draft-notes", "It has no SKILL.md file. No session gets it."),
            ("codex_done.py", "Codex runs it only after your review."),
            ("notify.ps1", "Its script is missing, so the hook fails."),
        ]
    );
}

/// Accounts' Hooks opens Library in its place, on that account's.
#[gpui::test]
fn an_accounts_hooks_open_in_library(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        demo::account_hooks(host, "claude");
        host.respond(cmd::ACCOUNT_HOOKS, |args| {
            let runs = format!("python3 {}.py", args["name"].as_str().unwrap());
            json!([{ "file": "settings.json", "revision": "opened", "error": null, "cut": false, "off": false, "willOverwriteOnSync": false, "hooks": [{
                "at": { "event": "Stop", "group": 0, "handler": 0 }, "matcher": null, "kind": "command", "timeout": null, "runs": runs,
                "fields": [], "editable": true, "removable": true, "missing": null, "review": null }] }])
        });
    });
    let accounts = f.accounts();
    accounts.update_in(f.cx, |v, window, cx| assert!(v.hooks_nth(1, window, cx)));
    drop(accounts);
    f.cx.run_until_parked();
    let Some(Open::Library(lib)) = f.open() else { panic!("Library is up") };
    let Some(Sel::Hook(key)) = lib.read_with(f.cx, |v, _| v.selected.clone()) else { panic!("a hook is picked") };
    assert!(key.contains("home.py"), "{key}");
    assert!(lib.read_with(f.cx, |v, cx| v.sentence(cx)).starts_with("Runs on claude/home"));
}

#[gpui::test]
fn a_codex_hook_goes_to_the_file_that_has_them_and_is_removed_on_a_yes(cx: &mut TestAppContext) {
    let mut f = hooks_of(cx, "codex", "main");
    f.host.answer(
        cmd::CHANGE_ACCOUNT_HOOK,
        json!({ "status": "saved", "revision": "saved", "willOverwriteOnSync": false, "durabilityError": null }),
    );
    hooks_act(&mut f, "find", "check");
    hooks_act(&mut f, "remove", "0");
    assert!(f.calls(cmd::CHANGE_ACCOUNT_HOOK).is_empty(), "a removal is asked about first");
    let asked = hooks_question(&mut f).unwrap();
    assert!(asked.contains("hooks.json"), "{asked}");
    hooks_act(&mut f, "yes", "");
    let sent = f.calls(cmd::CHANGE_ACCOUNT_HOOK);
    assert_eq!(sent[0]["file"], "hooks.json");
    assert_eq!(sent[0]["change"], json!({ "action": "remove", "at": { "event": "PreToolUse", "group": 0, "handler": 0 } }));
    assert_eq!(f.calls(cmd::ACCOUNT_HOOKS).len(), 2, "the list is read again");
    let only_hooks_json = json!([
        { "file": "config.toml", "revision": "opened", "hooks": [], "error": null, "cut": false, "off": false, "willOverwriteOnSync": false },
        { "file": "hooks.json", "revision": "opened", "error": null, "cut": false, "off": false, "willOverwriteOnSync": false, "hooks": [{
            "at": { "event": "Stop", "group": 0, "handler": 0 }, "matcher": null, "kind": "command", "runs": "a", "timeout": null,
            "fields": [], "editable": true, "removable": true, "missing": null, "review": null
        }] },
    ]);
    let add = |f: &mut Fixture<'_>, file: &str| {
        hooks_act(f, "add", "");
        assert!(!hooks_state(f).0);
        hooks_act(f, "command", "true");
        assert!(!hooks_state(f).0, "an event is needed");
        hooks_act(f, "event", "Stop");
        hooks_act(f, "save", "");
        let sent = f.calls(cmd::CHANGE_ACCOUNT_HOOK).pop().unwrap();
        assert_eq!(sent["file"], file);
        let hook = json!({ "event": "Stop", "matcher": "", "command": "true", "timeout": "" });
        assert_eq!(sent["change"], json!({ "action": "add", "hook": hook }));
    };
    // Hooks in both, then in hooks.json alone.
    add(&mut f, "config.toml");
    f.host.answer(cmd::ACCOUNT_HOOKS, only_hooks_json);
    hooks_act(&mut f, "reload", "");
    add(&mut f, "hooks.json");
}

fn hooks_question(f: &mut Fixture<'_>) -> Option<String> {
    let panel = f.library();
    panel.read_with(f.cx, |v, cx| v.hook_question_text(cx))
}

#[gpui::test]
fn what_codex_does_to_the_other_hooks_is_asked_about_by_name(cx: &mut TestAppContext) {
    let mut f = hooks_of(cx, "codex-remove", "main");
    hooks_act(&mut f, "find", "notify-send");
    hooks_act(&mut f, "remove", "0");
    let asked = hooks_question(&mut f).unwrap();
    assert!(asked.contains("• date >> ~/codex.log – is no longer turned off and needs your review"), "{asked}");
    assert!(asked.contains("• python3 ~/hooks/check_secrets.py – will be turned off"), "{asked}");
    let panel = f.library();
    assert!(!panel.update_in(f.cx, |v, window, cx| v.may_close(window, cx)));
    assert!(hooks_question(&mut f).is_none() && f.calls(cmd::CHANGE_ACCOUNT_HOOK).is_empty());
    // A move asks in the same way, and the core hears what the person was told.
    let hook = |own: bool, fate: &str, runs: &str| json!({ "event": "Stop", "runs": runs, "own": own, "fate": fate });
    let mut hooks = vec![hook(true, "off", "a"), hook(false, "needsReview", "a\u{202e}b"), hook(false, "approved", "")];
    hooks.extend(vec![hook(false, "on", "c"); 2]);
    let effects = json!({ "hooks": hooks });
    f.host.answer(cmd::ACCOUNT_HOOK_EFFECTS, json!({ "status": "effects", "effects": effects }));
    hooks_act(&mut f, "edit", "0");
    hooks_act(&mut f, "event", "Interrupt");
    hooks_act(&mut f, "save", "");
    let asked = hooks_question(&mut f).unwrap();
    for line in
        ["• This hook – will be turned off", "• a\\u{202e}b – needs your review again", "• A hook on Stop – will count as approved and run"]
    {
        assert!(asked.lines().any(|l| l == line), "{line}: {asked}");
    }
    assert!(asked.ends_with(&["\n• c – is turned off and will run again"; 2].concat()), "none is left out: {asked}");
    assert!(f.calls(cmd::CHANGE_ACCOUNT_HOOK).is_empty());
    hooks_act(&mut f, "yes", "");
    let sent = f.calls(cmd::CHANGE_ACCOUNT_HOOK);
    assert_eq!((sent.len(), &sent[0]["effects"], &sent[0]["change"]["action"]), (1, &effects, &json!("edit")));
    // With no effect there is nothing to ask.
    f.host.answer(cmd::ACCOUNT_HOOK_EFFECTS, json!({ "status": "effects", "effects": { "hooks": [] } }));
    hooks_act(&mut f, "command", "z");
    hooks_act(&mut f, "save", "");
    assert!(hooks_question(&mut f).is_none());
    assert_eq!(f.calls(cmd::CHANGE_ACCOUNT_HOOK).len(), 2);
    // One that Codex trusts already does not wait for a review.
    f.host.answer(cmd::ACCOUNT_HOOK_EFFECTS, json!({ "status": "effects", "effects": { "hooks": [hook(true, "approved", "y")] } }));
    hooks_act(&mut f, "command", "y");
    hooks_act(&mut f, "save", "");
    let asked = hooks_question(&mut f).unwrap();
    assert!(asked.contains("\n• This hook – runs at once, without a review"), "{asked}");
    assert_eq!(f.calls(cmd::CHANGE_ACCOUNT_HOOK).len(), 2);
}

#[gpui::test]
fn escape_leaves_the_events_then_the_hook_form_then_library(cx: &mut TestAppContext) {
    let mut f = hooks_of(cx, "claude", "work");
    hooks_act(&mut f, "add", "");
    let panel = f.library();
    panel.update(f.cx, |v, cx| v.toggle_menu("lib-hook-events", cx));
    for (left, what) in [(true, "the events"), (false, "the form")] {
        assert!(!panel.update_in(f.cx, |v, window, cx| v.may_close(window, cx)));
        assert_eq!(panel.read_with(f.cx, |v, cx| v.hook_form_open(cx)), left, "{what}");
    }
    assert!(panel.update_in(f.cx, |v, window, cx| v.may_close(window, cx)));
    assert!(f.calls(cmd::CHANGE_ACCOUNT_HOOK).is_empty());
}

#[gpui::test]
fn codex_editor_with_a_stale_draft_reloads_on_confirmation(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        demo::account_editor(host, "accounts-editor-toml");
        host.answer(cmd::ACCOUNT_CONFIG_DRAFT, json!({ "text": "model = \"draft\"", "revision": "old" }));
    });
    let panel = f.accounts();
    panel.update_in(f.cx, |v, w, cx| v.edit_nth(2, w, cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::READ_ACCOUNT_CONFIG), vec![json!({ "provider": "codex", "name": "main", "accountId": "c0de:01" })]);
    assert_eq!(f.calls(cmd::CHECK_ACCOUNT_CONFIG)[0]["text"], "model = \"draft\"");
    let act = |f: &mut Fixture<'_>, action| {
        assert!(panel.update_in(f.cx, |v, w, cx| v.editor_drive(action, "", w, cx)));
        f.cx.run_until_parked();
    };
    act(&mut f, "save");
    assert!(f.calls(cmd::WRITE_ACCOUNT_CONFIG_CHECKED).is_empty());
    act(&mut f, "reload");
    assert_eq!(f.calls(cmd::READ_ACCOUNT_CONFIG).len(), 1);
    act(&mut f, "yes");
    assert_eq!(f.calls(cmd::READ_ACCOUNT_CONFIG).len(), 2);
    assert!(f.calls(cmd::CHECK_ACCOUNT_CONFIG)[1]["text"].as_str().unwrap().starts_with("# Codex settings"));
    assert!(f.host.sends_of(cmd::SET_ACCOUNT_CONFIG_DRAFT)[0]["forget"].as_str().unwrap().starts_with("codex:c0de:01:"));
}

#[gpui::test]
fn accounts_editor_refuses_an_identity_from_a_different_folder(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let panel = f.accounts();
    // The test host's identity belongs to work, not the selected home.
    let asked = f.calls(cmd::EDIT_ACCOUNT_IDENTITY).len();
    panel.update_in(f.cx, |v, w, cx| v.edit_nth(1, w, cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::EDIT_ACCOUNT_IDENTITY)[asked..], [json!({ "provider": "claude", "name": "home" })]);
    assert!(f.calls(cmd::READ_ACCOUNT_CONFIG).is_empty());
    assert!(f.calls(cmd::ACCOUNT_CONFIG_DRAFT).is_empty());
}

#[gpui::test]
fn accounts_editor_formats_without_saving_then_saves_with_the_primary_shortcut(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        demo::account_editor(host, "accounts-editor-json");
        host.answer(cmd::FORMAT_ACCOUNT_CONFIG, json!("{\n  \"model\": \"opus\"\n}\n"));
    });
    let panel = f.accounts();
    panel.update_in(f.cx, |v, w, cx| v.edit_nth(0, w, cx));
    f.cx.run_until_parked();
    panel.update_in(f.cx, |v, w, cx| {
        assert!(v.editor_drive("text", "{\"model\":\"opus\"}", w, cx));
        assert!(v.editor_drive("format", "", w, cx));
    });
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::FORMAT_ACCOUNT_CONFIG)[0]["text"], "{\"model\":\"opus\"}");
    assert!(panel.read_with(f.cx, |p, cx| p.editor_state(cx).unwrap().2), "format leaves the text valid");
    assert!(f.calls(cmd::WRITE_ACCOUNT_CONFIG_CHECKED).is_empty());
    f.cx.simulate_keystrokes(&crate::keys::primary_chord("s"));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::WRITE_ACCOUNT_CONFIG_CHECKED)[0]["text"], "{\n  \"model\": \"opus\"\n}\n");
}

#[gpui::test]
fn accounts_editor_recovers_a_draft_without_a_disk_baseline(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        host.fail(cmd::READ_ACCOUNT_CONFIG, Some("The settings are not UTF-8"));
        host.answer(cmd::ACCOUNT_CONFIG_DRAFT, json!({ "text": "{ \"draft\": true }", "revision": "old" }));
    });
    let panel = f.accounts();
    panel.update_in(f.cx, |v, w, cx| v.edit_nth(0, w, cx));
    f.cx.run_until_parked();
    let expected = ("{ \"draft\": true }".into(), false, false, true);
    assert_eq!(panel.read_with(f.cx, |p, cx| p.editor_state(cx)), Some(expected.clone()));
    assert_eq!(f.calls(cmd::ACCOUNT_CONFIG_DRAFT).len(), 1);
    panel.update_in(f.cx, |v, w, cx| {
        assert!(!v.editor_drive("text", "replacement", w, cx));
        v.editor_drive("save", "", w, cx);
        v.editor_drive("reload", "", w, cx);
        v.editor_drive("yes", "", w, cx);
    });
    f.cx.run_until_parked();
    assert_eq!(panel.read_with(f.cx, |p, cx| p.editor_state(cx)), Some(expected));
    assert!(f.calls(cmd::WRITE_ACCOUNT_CONFIG_CHECKED).is_empty());
    assert!(f.host.sends_of(cmd::SET_ACCOUNT_CONFIG_DRAFT).is_empty());
}

#[gpui::test]
fn accounts_editor_preserves_crlf_without_a_spurious_edit(cx: &mut TestAppContext) {
    accounts_editor_saves_with_line_ending(cx, "{\r\n}\r\n", "{\n}\n", "\r\n");
}

#[gpui::test]
fn accounts_editor_normalizes_mixed_line_endings_when_saved(cx: &mut TestAppContext) {
    accounts_editor_saves_with_line_ending(cx, "{\r\n\n}\r\n", "{\n\n}\n", "\r\n");
    accounts_editor_saves_with_line_ending(cx, "{\r\n}\n", "{\n}\n", "\n");
}

fn accounts_editor_saves_with_line_ending(cx: &mut TestAppContext, disk: &str, display: &str, ending: &str) {
    let mut f = open_as(cx, |host| {
        demo::account_editor(host, "accounts-editor-json");
        host.answer(cmd::READ_ACCOUNT_CONFIG, json!({ "text": disk, "revision": "old", "willOverwriteOnSync": false }));
    });
    let panel = f.accounts();
    panel.update_in(f.cx, |v, w, cx| v.edit_nth(0, w, cx));
    f.cx.run_until_parked();
    assert_eq!(panel.read_with(f.cx, |p, cx| p.editor_state(cx)), Some((display.into(), false, true, false)));
    panel.update_in(f.cx, |v, w, cx| v.editor_drive("save", "", w, cx));
    assert!(f.calls(cmd::WRITE_ACCOUNT_CONFIG_CHECKED).is_empty());
    panel.update_in(f.cx, |v, w, cx| {
        v.editor_drive("text", "{\n  \"model\": \"opus\"\n}\n", w, cx);
        v.editor_drive("save", "", w, cx);
    });
    f.cx.run_until_parked();
    let saved = "{\n  \"model\": \"opus\"\n}\n".replace('\n', ending);
    assert_eq!(f.host.sends_of(cmd::SET_ACCOUNT_CONFIG_DRAFT)[0]["draft"]["text"], saved);
    assert_eq!(f.calls(cmd::WRITE_ACCOUNT_CONFIG_CHECKED)[0]["text"], saved);
}

#[gpui::test]
fn accounts_editor_reviews_copies_and_discards_another_accounts_draft(cx: &mut TestAppContext) {
    let old = "{\r\n  \"model\": \"opus\"\r\n}\r\n";
    let mut f = open_as(cx, |host| demo::account_editor(host, "accounts-editor-kept-draft"));
    let panel = f.accounts();
    panel.update_in(f.cx, |v, w, cx| v.edit_nth(0, w, cx));
    f.cx.run_until_parked();
    let act = |f: &mut Fixture<'_>, action, text| {
        let accepted = panel.update_in(f.cx, |v, w, cx| v.editor_drive(action, text, w, cx));
        f.cx.run_until_parked();
        accepted
    };
    assert!(act(&mut f, "text", "{}"));
    assert!(!act(&mut f, "discard-kept", ""));
    assert!(act(&mut f, "review-kept", ""));
    assert!(act(&mut f, "copy-kept", ""));
    assert_eq!(*f.host.desktop.written.lock().unwrap(), [old]);
    assert!(!act(&mut f, "text", "replacement"));
    assert!(f.calls(cmd::DISCARD_ACCOUNT_CONFIG_DRAFT).is_empty());
    assert!(act(&mut f, "discard-kept", ""));
    assert_eq!(f.calls(cmd::DISCARD_ACCOUNT_CONFIG_DRAFT), [json!({ "token": "reviewed" })]);
    assert_eq!(f.host.sends_of(cmd::SET_ACCOUNT_CONFIG_DRAFT).last().unwrap()["draft"]["text"], "{}");
    assert_eq!(panel.read_with(f.cx, |p, cx| p.editor_state(cx)).unwrap().0, "{}");
}

#[gpui::test]
fn accounts_root_change_waits_for_mutations_and_clears_stale_state(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| demo::account_editor(host, "accounts-editor-json"));
    let panel = f.accounts();
    let work = account_of(&mut f, &panel, 0);
    let identity = crate::accounts::Identity { path: work.path.clone(), id: "f00d:01".into() };
    let change = |f: &mut Fixture<'_>| panel.update(f.cx, |v, cx| v.set_root("D:\\accounts".into(), cx));

    f.host.defer(cmd::RENAME_ACCOUNT);
    panel.update_in(f.cx, |v, w, cx| v.rename_nth(0, w, cx));
    f.cx.run_until_parked();
    let field = panel.read_with(f.cx, |p, _| p.rename_field()).unwrap();
    field.update_in(f.cx, |s, w, cx| s.set_value("office", w, cx));
    panel.update(f.cx, |v, cx| v.commit_rename(cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::RENAME_ACCOUNT)[0]["id"], identity.id);
    change(&mut f);
    assert!(f.calls(cmd::SET_ACCOUNTS_ROOT).is_empty());
    assert!(f.host.resolve(cmd::RENAME_ACCOUNT, Ok(Value::Null)));
    f.cx.run_until_parked();

    f.host.defer(cmd::DELETE_ACCOUNT_CHECKED);
    panel.update(f.cx, |v, cx| v.delete(&work, &identity, cx));
    change(&mut f);
    assert!(f.calls(cmd::SET_ACCOUNTS_ROOT).is_empty());
    assert!(f.host.resolve(cmd::DELETE_ACCOUNT_CHECKED, Ok(Value::Null)));
    f.cx.run_until_parked();

    f.host.defer(cmd::WRITE_ACCOUNT_CONFIG_CHECKED);
    panel.update_in(f.cx, |v, w, cx| v.edit_nth(0, w, cx));
    f.cx.run_until_parked();
    panel.update_in(f.cx, |v, w, cx| {
        v.editor_drive("text", "{}", w, cx);
        v.editor_drive("save", "", w, cx);
    });
    change(&mut f);
    assert!(f.calls(cmd::SET_ACCOUNTS_ROOT).is_empty());
    assert!(f.host.resolve(
        cmd::WRITE_ACCOUNT_CONFIG_CHECKED,
        Ok(json!({
            "status": "saved", "revision": "new", "willOverwriteOnSync": false
        }))
    ));
    f.cx.run_until_parked();

    f.host.defer(cmd::ACCOUNT_IDENTITY);
    panel.update_in(f.cx, |v, w, cx| v.rename_nth(0, w, cx));
    assert!(panel.read_with(f.cx, |p, _| p.rename_field().is_some()));
    change(&mut f);
    assert_eq!(f.calls(cmd::SET_ACCOUNTS_ROOT).len(), 1);
    assert!(f.host.resolve(cmd::ACCOUNT_IDENTITY, Ok(json!({ "path": identity.path, "id": identity.id }))));
    f.cx.run_until_parked();
    assert!(panel.read_with(f.cx, |p, cx| p.rename_field().is_none() && p.editor_state(cx).is_none()));
}

#[gpui::test]
fn accounts_root_lookup_failure_leaves_change_available(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| host.fail(cmd::GET_ACCOUNTS_ROOT, Some("Documents directory not found")));
    let panel = f.accounts();
    assert!(panel.read_with(f.cx, |p, cx| p.root_state(cx) == (true, Some("Documents directory not found"))));
    panel.update(f.cx, |v, cx| v.set_root("D:\\accounts".into(), cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::SET_ACCOUNTS_ROOT).len(), 1);
    assert!(panel.read_with(f.cx, |p, cx| p.root_state(cx) == (true, None)));
}

#[gpui::test]
fn a_refused_accounts_folder_is_no_failed_list(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        host.answer(cmd::GET_ACCOUNTS_ROOT, json!({ "path": "D:\\accounts", "isDefault": false }));
        host.fail(cmd::SET_ACCOUNTS_ROOT, Some("Documents directory not found"));
    });
    let panel = f.accounts();
    let accounts = f.accounts_panel();
    let listed = f.calls(cmd::LIST_ACCOUNTS).len();
    panel.update(f.cx, |v, cx| v.set_root(String::new(), cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::SET_ACCOUNTS_ROOT), [json!({ "path": "" })]);
    assert_eq!(f.calls(cmd::LIST_ACCOUNTS).len(), listed);
    assert!(panel.read_with(f.cx, |p, cx| p.root_state(cx) == (true, None)));
    let said = accounts.read_with(f.cx, |v, _| v.lates_said().join("\n"));
    assert_eq!(said, "The accounts folder stays the one it was: Documents directory not found");
}

/// A click on the drawn control, as a person's.
#[cfg(debug_assertions)]
fn press(f: &mut Fixture<'_>, selector: &'static str) {
    let at = f.cx.debug_bounds(selector).unwrap_or_else(|| panic!("no {selector} drawn")).center();
    f.cx.simulate_click(at, gpui::Modifiers::none());
    f.cx.run_until_parked();
}

fn press_enter(f: &mut Fixture<'_>) {
    let keystroke = gpui::Keystroke::parse("enter").unwrap();
    f.cx.simulate_event(gpui::KeyDownEvent { keystroke: keystroke.clone(), is_held: false, prefer_character_input: false });
    f.cx.simulate_event(gpui::KeyUpEvent { keystroke });
    f.cx.run_until_parked();
}

/// Each account's switch for agents shows the core's list as it was read
/// (as the window opens and on Refresh), and flipping it asks the core for
/// that account alone and takes the list it answers.
#[cfg(debug_assertions)]
#[gpui::test]
fn an_accounts_agent_switch_shows_the_core_list_and_sets_it(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let a = f.accounts();
    f.cx.run_until_parked();
    let may = |f: &mut Fixture<'_>, i: usize| {
        let account = account_of(f, &a, i);
        a.read_with(f.cx, |v, _| v.agents_may(&account))
    };
    // The demo's core keeps agents off claude/home.
    let lookups = f.calls(cmd::AGENT_BLOCKED_ACCOUNTS).len();
    assert!(lookups > 0);
    assert_eq!((may(&mut f, 0), may(&mut f, 1), may(&mut f, 2)), (true, false, true));

    // Switching work off asks for that account alone, and shows the list the
    // core answers.
    f.host.answer(cmd::SET_AGENT_ACCOUNT, json!(["claude/home", "claude/work"]));
    press(&mut f, "accounts-helpers");
    assert_eq!(f.calls(cmd::SET_AGENT_ACCOUNT), vec![json!({ "provider": "claude", "name": "work", "allowed": false })]);
    assert_eq!((may(&mut f, 0), may(&mut f, 1)), (false, false));
    // And home on again.
    f.host.answer(cmd::SET_AGENT_ACCOUNT, json!(["claude/work"]));
    press(&mut f, "accounts-row-0-1");
    press(&mut f, "accounts-helpers");
    assert_eq!(f.calls(cmd::SET_AGENT_ACCOUNT).last(), Some(&json!({ "provider": "claude", "name": "home", "allowed": true })));
    assert_eq!((may(&mut f, 0), may(&mut f, 1)), (false, true));

    // Refresh reads the list again: a change made elsewhere shows.
    f.host.answer(cmd::AGENT_BLOCKED_ACCOUNTS, json!([]));
    press(&mut f, "accounts-row-0-0");
    press(&mut f, "accounts-refresh");
    assert_eq!(f.calls(cmd::AGENT_BLOCKED_ACCOUNTS).len(), lookups + 1);
    assert!(may(&mut f, 0));

    // A refusal from the core is said, and the switch stays as it was.
    f.host.fail(cmd::SET_AGENT_ACCOUNT, Some("settings.json cannot be written"));
    press(&mut f, "accounts-helpers");
    assert_eq!(a.read_with(f.cx, |v, _| v.error.clone()).as_deref(), Some("settings.json cannot be written"));
    assert!(may(&mut f, 0));
}

/// While an update installs, as for a rename, the switch is refused before
/// the core is asked; thawed, the same click goes through.
#[cfg(debug_assertions)]
#[gpui::test]
fn an_accounts_agent_switch_is_refused_while_an_update_installs(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let a = f.accounts();
    let workspace = f.view.read_with(f.cx, |v, _| v.models().workspace.clone());
    workspace.update(f.cx, |w, cx| w.freeze(cx));
    f.cx.run_until_parked();
    press(&mut f, "accounts-helpers");
    assert!(f.calls(cmd::SET_AGENT_ACCOUNT).is_empty(), "nothing asked of the core");
    assert_eq!(a.read_with(f.cx, |v, _| v.error.clone()).as_deref(), Some(crate::workspace::FROZEN));
    let work = account_of(&mut f, &a, 0);
    assert!(a.read_with(f.cx, |v, _| v.agents_may(&work)), "the switch is as it was");

    workspace.update(f.cx, |w, cx| w.thaw(cx));
    f.cx.run_until_parked();
    press(&mut f, "accounts-helpers");
    assert_eq!(f.calls(cmd::SET_AGENT_ACCOUNT), vec![json!({ "provider": "claude", "name": "work", "allowed": false })]);
    assert_eq!(a.read_with(f.cx, |v, _| v.error.clone()), None);
}

/// The driver's lines do what the clicks do, in the panel up.
#[gpui::test]
fn the_drivers_lines_reach_the_panels(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let drive = |f: &mut Fixture<'_>, line: &str| {
        let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
        let done = f.cx.update(|window, cx| super::drive(verb, rest, window, cx));
        f.cx.run_until_parked();
        done
    };
    assert!(drive(&mut f, "panel library"));
    assert!(drive(&mut f, "select skill review"));
    assert!(!drive(&mut f, "page updates"), "only Settings has pages");
    assert!(drive(&mut f, "panel settings"));
    assert!(drive(&mut f, "setting sound off"));
    assert_eq!(f.host.sends_of(cmd::SET_WINDOW_PREFS).last().map(|v| v["prefs"]["sound"].clone()), Some(json!(false)));
    assert!(drive(&mut f, "setting copy-on-select account"));
    assert!(!drive(&mut f, "setting copy-on-select maybe"), "no value Luna does not know");
    assert_eq!(f.calls(cmd::SET_COPY_ON_SELECT), vec![json!({ "value": "account" })]);
    assert!(drive(&mut f, "cli-check claude"));
    assert_eq!(f.calls(cmd::CLI_UPDATE_NOW), vec![json!({ "provider": "claude" })]);
    assert!(drive(&mut f, "panel none"));
    assert!(f.open().is_none());
}

#[test]
fn the_panels_commands_are_named_once_and_beside_the_others() {
    let mut all: Vec<&str> = cmd::CALLED.iter().chain(cmd::SENT).copied().collect();
    all.sort_unstable();
    assert!(all.windows(2).all(|w| w[0] != w[1]), "{all:?}");
    for c in cmd::CALLED.iter().chain(cmd::SENT) {
        assert!(!crate::cmd::ALL.contains(c) && !crate::desktop::cmd::CALLED.contains(c), "{c}");
    }
    assert!(crate::event::wants(super::event::CLI_STATUS));
}

/// The title bar's buttons, drawn and clicked as a person does.
#[cfg(debug_assertions)]
mod title_bar {
    use super::*;
    use gpui::{KeyUpEvent, Keystroke, Modifiers, px, size};

    fn click(f: &mut Fixture<'_>, selector: &'static str) {
        let at = f.cx.debug_bounds(selector).unwrap_or_else(|| panic!("no {selector} drawn")).center();
        f.cx.simulate_click(at, Modifiers::none());
        f.cx.run_until_parked();
    }

    fn shown(f: &mut Fixture<'_>) -> Option<Panel> {
        f.open().map(|o| o.panel())
    }

    #[gpui::test]
    fn its_menu_opens_all_three_panels(cx: &mut TestAppContext) {
        let mut f = open(cx);
        assert_eq!(shown(&mut f), None);
        assert!(f.cx.debug_bounds("title-library").is_none(), "the list is closed");
        for (id, panel) in [("title-accounts", Panel::Accounts), ("title-library", Panel::Library), ("title-settings", Panel::Settings)] {
            // The layer starts below the bar: the Menu is one click away
            // with a panel up, and the window's own buttons stay reachable.
            click(&mut f, "title-menu");
            click(&mut f, id);
            assert_eq!(shown(&mut f), Some(panel));
            assert!(f.cx.debug_bounds("title-library").is_none(), "the list closes once one is picked");
        }
        assert!(f.cx.debug_bounds("status-settings").is_none());
        let bar = f.cx.debug_bounds("title-menu").unwrap();
        let scrim = f.cx.debug_bounds("panels").expect("the layer is drawn");
        assert!(scrim.top() >= bar.bottom(), "the scrim covers the bar");
        f.escape();
        assert_eq!(shown(&mut f), None);
    }

    /// Esc closes the Menu's list, as it does the board's menus, and goes
    /// no further: nothing else is closed by the same press, not even a
    /// panel under it that has the keyboard.
    #[gpui::test]
    fn esc_closes_its_menu(cx: &mut TestAppContext) {
        let mut f = open(cx);
        let esc = |f: &mut Fixture<'_>| {
            f.cx.simulate_keystrokes("escape");
            f.cx.run_until_parked();
        };
        click(&mut f, "title-menu");
        assert!(f.cx.debug_bounds("title-library").is_some(), "the list is open");
        esc(&mut f);
        assert!(f.cx.debug_bounds("title-library").is_none(), "Esc closed it");
        assert_eq!(shown(&mut f), None);
        // Settings up: the Menu still goes first, whether the panel has the
        // keyboard or the click on the title bar took it to the window.
        click(&mut f, "title-menu");
        click(&mut f, "title-settings");
        assert_eq!(shown(&mut f), Some(Panel::Settings));
        click(&mut f, "title-menu");
        esc(&mut f);
        assert!(f.cx.debug_bounds("title-library").is_none(), "Esc closed the list");
        assert_eq!(shown(&mut f), Some(Panel::Settings), "and only the list");
        esc(&mut f);
        assert_eq!(shown(&mut f), None, "the next Esc is the panel's");
        // The Menu opened with the panel's frame holding the keyboard: the
        // panel's Close is what Esc resolves to, and the Menu still goes first.
        click(&mut f, "title-menu");
        click(&mut f, "title-settings");
        click(&mut f, "title-menu");
        let layer = f.view.read_with(f.cx, |v, _| v.panels.clone());
        f.cx.update(|window, cx| layer.update(cx, |l, cx| l.take_keyboard(window, cx)));
        esc(&mut f);
        assert!(f.cx.debug_bounds("title-library").is_none(), "Esc closed the list");
        assert_eq!(shown(&mut f), Some(Panel::Settings), "and only the list");
        esc(&mut f);
        assert_eq!(shown(&mut f), None);
    }

    #[gpui::test]
    fn narrow_menu_keeps_the_two_board_actions(cx: &mut TestAppContext) {
        let mut f = open(cx);
        f.cx.simulate_resize(size(px(1000.), px(700.)));
        f.cx.run_until_parked();
        let clear = f.cx.debug_bounds("clear-board").unwrap();
        click(&mut f, "title-menu");
        let menu = f.cx.debug_bounds("title-menu-list").unwrap();
        assert!(!menu.contains(&clear.center()));
        assert_eq!(f.cx.debug_bounds("clear-board"), Some(clear));
        f.cx.simulate_keystrokes("escape");
        f.cx.simulate_resize(size(px(683.), px(400.)));
        f.cx.run_until_parked();
        assert!(f.cx.debug_bounds("clear-board").is_none());
        assert!(f.cx.debug_bounds("auto-tile").is_none());
        click(&mut f, "title-menu");
        let menu = f.cx.debug_bounds("title-menu-list").unwrap();
        for id in ["title-accounts", "title-library", "title-settings", "clear-board", "auto-tile"] {
            assert!(menu.contains(&f.cx.debug_bounds(id).unwrap().center()), "{id}");
        }
    }

    /// In a small window the list and the page take turns, by the pointer
    /// and by the keyboard alike.
    #[gpui::test]
    fn settings_show_the_list_and_then_the_page_chosen(cx: &mut TestAppContext) {
        let mut f = open(cx);
        f.cx.simulate_resize(size(px(683.), px(400.)));
        f.cx.run_until_parked();
        f.cx.simulate_keystrokes("f6");
        let panel = f.settings();
        let page = |f: &mut Fixture<'_>| panel.read_with(f.cx, |v, _| v.page());
        assert_eq!(page(&mut f), Page::Window);
        assert!(f.cx.debug_bounds("settings-say").is_none(), "the list is up first");
        f.cx.simulate_keystrokes("tab");
        f.cx.simulate_keystrokes("tab");
        f.cx.simulate_keystrokes("enter");
        // GPUI activates focused buttons when Enter is released.
        f.cx.simulate_event(KeyUpEvent { keystroke: Keystroke::parse("enter").unwrap() });
        f.cx.run_until_parked();
        assert_eq!(page(&mut f), Page::Chats);
        assert!(f.cx.debug_bounds("settings-page-updates").is_none(), "the page took the list's place");
        for p in Page::ALL {
            click(&mut f, "settings-back");
            click(&mut f, Box::leak(format!("settings-page-{}", p.key()).into_boxed_str()));
            assert_eq!(page(&mut f), p);
            assert!(f.cx.debug_bounds("settings-say").is_some(), "{p:?}");
        }
        // Side by side where both fit.
        f.cx.simulate_resize(size(px(1280.), px(800.)));
        f.cx.run_until_parked();
        assert!(f.cx.debug_bounds("settings-back").is_none());
        assert!(f.cx.debug_bounds("settings-page-window").is_some() && f.cx.debug_bounds("settings-say").is_some());
    }

    /// While the core cannot read Luna's settings nothing it keeps is shown
    /// or changed; what the window keeps is. Once they read, all is read
    /// again: what came meanwhile were the defaults.
    #[gpui::test]
    fn settings_that_do_not_read_are_neither_shown_nor_changed(cx: &mut TestAppContext) {
        use crate::host::{cmd as host_cmd, event};
        let mut f = open_as(cx, |host| host.answer(host_cmd::SETTINGS_UNREAD, crate::demo::settings_unread()));
        let s = f.settings();
        let lines = s.read_with(f.cx, |v, cx| v.lines(cx));
        assert_eq!(lines[2..5], ["not known now", "not known now", "not known now"]);
        let inert = |f: &mut Fixture<'_>, page, controls: &[&'static str], command| {
            click(f, page);
            assert!(f.cx.debug_bounds("settings-core").is_some(), "{page} says why");
            for control in controls {
                click(f, control);
            }
            assert!(f.calls(command).is_empty(), "{command}");
        };
        inert(&mut f, "settings-page-helpers", &["settings-helpers-inc", "settings-helpers-dec"], cmd::SET_MAX_HELPERS);
        inert(&mut f, "settings-page-helpers", &["settings-agent-settings"], cmd::SET_AGENT_SETTINGS);
        inert(&mut f, "settings-page-trust", &["settings-trust-codex-hooks"], cmd::SET_TRUST_CODEX_HOOKS);
        inert(&mut f, "settings-page-chats", &["settings-copy-on-select-1"], cmd::SET_COPY_ON_SELECT);
        click(&mut f, "settings-new-tools");
        assert_eq!(f.host.sends_of(cmd::SET_WINDOW_PREFS).len(), 1, "the window's own can be changed");
        inert(&mut f, "settings-page-pc", &["settings-keep-awake"], crate::status::cmd::SET_KEEP_AWAKE);
        assert!(s.read_with(f.cx, |v, _| v.error.is_none()));

        let reads = f.calls(cmd::HELPER_SETTINGS).len();
        f.host.answer(host_cmd::SETTINGS_UNREAD, json!(null));
        assert!(f.mailbox.event(event::SETTINGS_UNREAD, json!(null)));
        f.cx.run_until_parked();
        assert_eq!(f.calls(cmd::HELPER_SETTINGS).len(), reads + 1);
        assert!(f.cx.debug_bounds("settings-core").is_none());
        click(&mut f, "settings-page-helpers");
        click(&mut f, "settings-helpers-inc");
        assert_eq!(f.calls(cmd::SET_MAX_HELPERS), [json!({ "n": 33 })]);
    }

    #[gpui::test]
    fn a_setting_that_could_not_be_read_says_so_and_is_read_again(cx: &mut TestAppContext) {
        let mut f = open_as(cx, |host| host.fail(cmd::HELPER_SETTINGS, Some("no answer in time")));
        let s = f.settings();
        assert!(f.cx.debug_bounds("settings-unread").is_none(), "said on its own page alone");
        click(&mut f, "settings-page-helpers");
        assert!(f.cx.debug_bounds("settings-unread").is_some());
        f.host.fail(cmd::HELPER_SETTINGS, None);
        click(&mut f, "settings-read-again");
        assert!(f.cx.debug_bounds("settings-unread").is_none());
        assert!(s.read_with(f.cx, |v, _| v.helpers.is_some()));
    }

    #[gpui::test]
    fn where_luna_keeps_things_is_read_and_changed_on_its_page(cx: &mut TestAppContext) {
        let mut f = open(cx);
        let s = f.settings();
        assert!(f.calls(cmd::GET_ACCOUNTS_ROOT).is_empty() && f.calls(cmd::LIBRARY_OVERVIEW).is_empty());
        click(&mut f, "settings-page-pc");
        assert_eq!((f.calls(cmd::GET_ACCOUNTS_ROOT).len(), f.calls(cmd::LIBRARY_OVERVIEW).len()), (1, 1));
        assert!(f.cx.debug_bounds("settings-accounts-root-own").is_none(), "it is Luna's own already");

        // Another accounts folder is asked about, and the old one named.
        click(&mut f, "settings-accounts-root-change");
        let (title, body) = asked(&mut f, &s).unwrap();
        assert_eq!(title, "Choose another accounts folder?");
        assert!(body.contains("It moves nothing") && body.ends_with(r"Now: C:\Users\me\luna-accounts"), "{body}");
        click(&mut f, "settings-ask-no");
        assert!(asked(&mut f, &s).is_none() && f.calls(cmd::SET_ACCOUNTS_ROOT).is_empty());
        s.update(f.cx, |v, cx| v.set_accounts_root(r"D:\accounts".into(), cx));
        f.cx.run_until_parked();
        assert_eq!(f.calls(cmd::SET_ACCOUNTS_ROOT), [json!({ "path": r"D:\accounts" })]);
        f.host.answer(cmd::SET_ACCOUNTS_ROOT, json!({ "path": r"C:\Users\me\luna-accounts", "isDefault": true }));
        click(&mut f, "settings-accounts-root-own");
        click(&mut f, "settings-ask-yes");
        assert_eq!(f.calls(cmd::SET_ACCOUNTS_ROOT).last(), Some(&json!({ "path": "" })));
        assert!(f.cx.debug_bounds("settings-accounts-root-own").is_none());

        f.host.fail(cmd::LIBRARY_SET_SOURCE, Some("that folder is an account's"));
        s.update(f.cx, |v, cx| v.set_library(r"D:\library".into(), cx));
        f.cx.run_until_parked();
        assert_eq!(f.calls(cmd::LIBRARY_SET_SOURCE), [json!({ "path": r"D:\library" })]);
        assert!(f.cx.debug_bounds("settings-error").is_some());
    }

    #[gpui::test]
    fn updates_say_first_what_asks_for_the_person(cx: &mut TestAppContext) {
        let mut f = open_as(cx, demo::troubled_clis);
        let s = f.settings();
        click(&mut f, "settings-page-updates");
        let say = s.read_with(f.cx, |v, cx| v.updates_say(cx));
        assert!(say.contains("**Claude Code 2.1.330** did not work on This PC, so Luna went back to 2.1.328."), "{say}");
        assert!(say.contains("**Codex** has no working copy on This PC yet."), "{say}");
        // Luna's own update comes before what is wrong with a CLI, and the
        // list has room for one of them.
        assert!(say.starts_with("**Luna 0.20.1** is out."), "{say}");
        assert_eq!(s.read_with(f.cx, |v, cx| v.lines(cx)).last().map(String::as_str), Some("Luna 0.20.1 is out"));
        // Nothing kept to go back to: no button for it.
        assert!(f.cx.debug_bounds("settings-cli-rollback-codex").is_none());

        // What runs the sessions is asked about before it stops.
        click(&mut f, "settings-core-restart");
        let (title, body) = asked(&mut f, &s).unwrap();
        assert_eq!(title, "Restart what runs your sessions?");
        assert!(body.ends_with("Chats come back with their history once it runs again."), "{body}");
        assert!(f.host.calls_of(crate::host::cmd::CORE_RESTART).is_empty());
        click(&mut f, "settings-ask-yes");
        assert_eq!(f.host.calls_of(crate::host::cmd::CORE_RESTART).len(), 1);

        let checks = f.calls(cmd::CLI_UPDATE_NOW).len();
        click(&mut f, "settings-check-all");
        assert_eq!(f.calls(cmd::CLI_UPDATE_NOW).len(), checks + 2);
    }

    #[gpui::test]
    fn delegate_auto_compaction_selects_the_hosts_answer(cx: &mut TestAppContext) {
        let mut f = open(cx);
        f.settings();
        click(&mut f, "settings-page-helpers");
        let cli_default = "settings-delegate-compact-0";
        let custom = "settings-delegate-compact-1";
        let command = cmd::SET_DELEGATE_AUTO_COMPACT_TOKENS;

        // A selected segment takes no click. The host starts at zero,
        // then returns the value written by each click on the other one.
        click(&mut f, cli_default);
        assert!(f.calls(command).is_empty(), "CLI default is selected for zero");
        click(&mut f, custom);
        assert_eq!(f.calls(command), [json!({"tokens": 400_000})]);
        click(&mut f, custom);
        assert_eq!(f.calls(command).len(), 1, "Custom is selected for a nonzero value");
        click(&mut f, cli_default);
        assert_eq!(f.calls(command), [json!({"tokens": 400_000}), json!({"tokens": 0})]);
        click(&mut f, cli_default);
        assert_eq!(f.calls(command).len(), 2, "the zero answer selects CLI default again");
    }
}

/// Settings opened while the host takes 0.19's choices shows none and
/// changes none; once they are in, a change is made over them, never over
/// the copy the host had before the import.
#[gpui::test]
fn settings_opened_during_the_import_writes_over_none_of_it(cx: &mut TestAppContext) {
    let old = serde_json::to_value(crate::import::fixture()).unwrap();
    let mut f = open_as(cx, |h| {
        h.answer(crate::cmd::WINDOW_STATE, json!({ "saved": null, "old": old }));
        h.defer(cmd::IMPORT_WINDOW_PREFS);
    });
    let s = f.settings();
    s.update(f.cx, |v, cx| v.set_prefs(|p| p.sound = true, cx));
    assert!(f.host.sends_of(cmd::SET_WINDOW_PREFS).is_empty(), "nothing to change yet");
    let imported = json!({ "sound": false, "newChat": { "worktree": false, "tools": true } });
    assert!(f.host.resolve(cmd::IMPORT_WINDOW_PREFS, Ok(json!({ "prefs": imported }))));
    f.cx.run_until_parked();
    s.update(f.cx, |v, cx| v.set_prefs(|p| p.sound = true, cx));
    assert_eq!(
        f.host.sends_of(cmd::SET_WINDOW_PREFS),
        vec![json!({ "prefs": { "sound": true, "newChat": { "worktree": false, "tools": true }, "gsyncAsk": true, "editor": "" } })]
    );
}

#[gpui::test]
fn the_new_chat_defaults_settings_write_are_the_workspaces(cx: &mut TestAppContext) {
    // What an earlier run kept comes with the start.
    let mut f = open_as(cx, |h| {
        h.answer(cmd::WINDOW_PREFS, json!({ "sound": false, "newChat": { "worktree": false, "tools": true } }));
    });
    let workspace = f.view.read_with(f.cx, |v, _| v.models().workspace.clone());
    let start = workspace.read_with(f.cx, |w, _| w.new_chat_start());
    assert!(!start.worktree && start.tools);
    assert!(!workspace.read_with(f.cx, |w, _| w.prefs().sound));
    // A change in Settings is the next dialog's start.
    let s = f.settings();
    s.update(f.cx, |v, cx| v.set_prefs(|p| p.new_chat.worktree = true, cx));
    assert!(workspace.read_with(f.cx, |w, _| w.new_chat_start().worktree));
    assert_eq!(f.host.sends_of(cmd::SET_WINDOW_PREFS).last().map(|v| v["prefs"]["newChat"]["worktree"].clone()), Some(json!(true)));
}

fn account_of(f: &mut Fixture<'_>, a: &Entity<AccountsPlace>, i: usize) -> crate::accounts::Account {
    a.read_with(f.cx, |v, _| v.accounts.clone().unwrap()[i].clone())
}

/// The form of a new account filled in and sent.
fn add_account(f: &mut Fixture<'_>, cli: &str, name: &str) {
    let line = format!("{cli} {name}");
    f.cx.update(|window, cx| assert!(super::drive("add-account", &line, window, cx)));
    f.cx.run_until_parked();
}

#[gpui::test]
fn the_accounts_panel_reloads_a_provider_refusal_and_its_recovery(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let panel = f.accounts();
    let mut accounts = demo::accounts();
    accounts[0]["blocked"] = json!({ "reason": "Verification required.", "lastSeenAtMs": 1000 });
    f.host.answer(cmd::LIST_ACCOUNTS, accounts.clone());
    assert!(f.mailbox.event(super::event::ACCOUNT_HEALTH, Value::Null));
    f.cx.run_until_parked();
    let blocked = account_of(&mut f, &panel, 0).blocked.unwrap();
    assert_eq!(blocked.reason, "Verification required.");
    assert_eq!(blocked.last_seen_at_ms, 1000);

    f.host.defer(cmd::LIST_ACCOUNTS);
    for _ in 0..2 {
        assert!(f.mailbox.event(super::event::ACCOUNT_HEALTH, Value::Null));
        f.cx.run_until_parked();
    }
    assert!(f.host.resolve_newest(cmd::LIST_ACCOUNTS, Ok(demo::accounts())));
    f.cx.run_until_parked();
    assert!(account_of(&mut f, &panel, 0).blocked.is_none());

    assert!(f.host.resolve(cmd::LIST_ACCOUNTS, Ok(accounts)));
    f.cx.run_until_parked();
    assert!(account_of(&mut f, &panel, 0).blocked.is_none());
}

fn exit_of(f: &mut Fixture<'_>, id: &str, code: u32) {
    assert!(f.mailbox.event(crate::event::PTY_EXIT, json!({ "id": id, "code": code, "generation": 1 })));
    f.cx.run_until_parked();
}

/// The sign-in terminal had the keyboard and is gone: the panel under it has
/// it again, so Esc still closes that.
#[gpui::test]
fn a_sign_in_that_ends_gives_the_keyboard_back_to_accounts(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let a = f.accounts();
    let work = account_of(&mut f, &a, 0);
    a.update_in(f.cx, |v, window, cx| v.sign_in(work, window, cx));
    f.cx.run_until_parked();
    assert!(f.cx.update(|window, cx| a.read(cx).login_has_keyboard(window, cx)), "the CLI has it");
    exit_of(&mut f, "login:claude:work", 0);
    assert!(a.read_with(f.cx, |v, _| v.login().is_none()));
    f.cx.simulate_keystrokes("escape");
    f.cx.run_until_parked();
    assert!(f.open().is_none(), "Esc reached the panel");
}

#[gpui::test]
fn signing_in_runs_the_clis_login_in_a_terminal_and_closes_with_it(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let a = f.accounts();
    let (work, main) = (account_of(&mut f, &a, 0), account_of(&mut f, &a, 2));
    // Claude Code: a bare session in the account's folder.
    a.update_in(f.cx, |v, window, cx| v.sign_in(work.clone(), window, cx));
    f.cx.run_until_parked();
    assert!(a.read_with(f.cx, |v, _| v.login().is_some()));
    let started = f.calls(crate::cmd::ENSURE_CLAUDE_SESSION);
    assert_eq!(started.len(), 1);
    assert_eq!(started[0]["id"], "login:claude:work");
    assert_eq!(started[0]["folder"].as_str(), Some(work.path.as_str()));
    assert_eq!(started[0]["accountPath"].as_str(), Some(work.path.as_str()));
    assert_eq!(started[0]["model"], "sonnet");
    assert_eq!(started[0]["permissionMode"], "default");
    assert_eq!(started[0]["worktree"], false);
    // The CLI exits, as it does once the login is done: the window closes
    // and the account list and its limits are read again.
    let (listed, asked) = (f.calls(cmd::LIST_ACCOUNTS).len(), f.calls(cmd::ACCOUNT_LIMITS).len());
    exit_of(&mut f, "login:claude:work", 0);
    assert!(a.read_with(f.cx, |v, _| v.login().is_none()));
    assert!(f.calls(cmd::LIST_ACCOUNTS).len() > listed);
    assert_eq!(f.calls(cmd::ACCOUNT_LIMITS).len(), asked + 1);
    assert_eq!(f.calls(cmd::ACCOUNT_LIMITS).last(), Some(&json!({ "accountPath": work.path, "force": true })));
    assert!(f.calls(crate::cmd::KILL_SESSION).is_empty(), "one that exited has nothing to kill");

    // Codex: `codex login`.
    a.update_in(f.cx, |v, window, cx| v.sign_in(main.clone(), window, cx));
    f.cx.run_until_parked();
    let started = f.calls(crate::cmd::ENSURE_CODEX_SESSION);
    assert_eq!(started[0]["id"], "login:codex:main");
    assert_eq!(started[0]["login"], true);
    assert_eq!(started[0]["accountPath"].as_str(), Some(main.path.as_str()));
}

/// Add account opens the new account's sign-in, as the page did: its CLI's
/// login, in the folder the core says it made and in no other, bound to that
/// folder's identity (`accountId`); an answer without one gets no login.
#[gpui::test]
fn a_new_account_opens_its_sign_in_on_its_own_folder(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let a = f.accounts();
    add_account(&mut f, "claude", "new");
    assert!(a.read_with(f.cx, |v, _| v.login().is_some()));
    let new = "C:\\Users\\me\\luna-accounts\\anthropic\\new";
    let started = f.calls(crate::cmd::ENSURE_CLAUDE_SESSION);
    assert_eq!(started.len(), 1);
    assert_eq!(started[0]["id"], "login:claude:new");
    assert_eq!((started[0]["folder"].as_str(), started[0]["accountPath"].as_str()), (Some(new), Some(new)));
    assert_eq!(started[0]["accountId"], "f00d:02");
    exit_of(&mut f, "login:claude:new", 0);
    assert!(a.read_with(f.cx, |v, _| v.login().is_none()));

    // Codex: `codex login`, in its new folder.
    let spare = "C:\\Users\\me\\luna-accounts\\openai\\spare";
    f.host.answer(cmd::CREATE_ACCOUNT, json!({ "provider": "codex", "name": "spare", "path": spare, "id": "f00d:03" }));
    add_account(&mut f, "codex", "spare");
    let started = f.calls(crate::cmd::ENSURE_CODEX_SESSION);
    assert_eq!(started.len(), 1);
    assert_eq!((started[0]["id"].as_str(), started[0]["login"].as_bool()), (Some("login:codex:spare"), Some(true)));
    assert_eq!((started[0]["folder"].as_str(), started[0]["accountPath"].as_str()), (Some(spare), Some(spare)));
    assert_eq!(started[0]["accountId"], "f00d:03");
    exit_of(&mut f, "login:codex:spare", 0);

    // An answer that names no folder identity: nothing to bind a login to.
    f.host.answer(cmd::CREATE_ACCOUNT, json!({ "provider": "codex", "name": "bare", "path": "C:\\x\\openai\\bare" }));
    add_account(&mut f, "codex", "bare");
    assert!(a.read_with(f.cx, |v, _| v.login().is_none()));
    assert_eq!(f.calls(crate::cmd::ENSURE_CODEX_SESSION).len(), 1);

    // One the core refused opens nothing, and the form says why.
    f.host.fail(cmd::CREATE_ACCOUNT, Some("Account \"x\" already exists"));
    add_account(&mut f, "claude", "x");
    assert!(a.read_with(f.cx, |v, _| v.login().is_none()));
    let panel = f.accounts_panel();
    assert_eq!(panel.read_with(f.cx, |v, _| v.add_problem().map(str::to_owned)).as_deref(), Some("Account \"x\" already exists"));
    assert_eq!(f.calls(crate::cmd::ENSURE_CLAUDE_SESSION).len(), 1);
}

/// Refresh's reading reaches the status bar and, through it, the core's
/// usage for `luna_account_list` at once, as the page's shared store did,
/// not at the bar's next poll.
#[gpui::test]
fn a_refresh_reaches_the_status_bar_and_the_agents_usage_at_once(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let a = f.accounts();
    let work = account_of(&mut f, &a, 0);
    let status = f.view.read_with(f.cx, |v, _| v.models().status.clone());
    let five_hours = |f: &mut Fixture<'_>| {
        status.read_with(f.cx, |v, _| {
            let u = v.accounts().iter().find(|u| u.path == work.path)?;
            u.windows.iter().find(|w| w.short == "5H").map(|w| (w.used * 100.).round() as i64)
        })
    };
    assert_eq!(five_hours(&mut f), Some(42));
    let before = f.host.calls().len();
    f.host.answer(
        cmd::ACCOUNT_LIMITS,
        json!({ "signedIn": true, "email": "me@example.com", "plan": "Max", "haveUsage": true, "h5": 0.93, "week": 0.71,
                "resetH5": "2026-11-19T15:00:00Z", "resetWeek": "2026-11-24T09:00:00Z", "scoped": [], "other": [],
                "source": "network", "fetchedAtMs": 1_763_540_060_000u64, "stale": false, "refreshError": null, "rateLimited": null }),
    );
    a.update(f.cx, |v, cx| v.ask_limits(&work, true, cx));
    f.cx.run_until_parked();
    assert_eq!(five_hours(&mut f), Some(93), "the bar has it with no poll in between");
    let usage = crate::status::cmd::ACCOUNT_USAGE;
    let told: Vec<Value> = f.host.calls().into_iter().skip(before).filter(|(c, _)| c == usage).map(|(_, a)| a).collect();
    let last = told.last().expect("the core is told");
    assert_eq!(last["usage"]["claude/work"]["limits"][0]["usedPct"], 93);
}

/// An answer asked before the account was made again at its path is not
/// shown here either, and leaves a Refresh asked since running; that one's
/// answer is shown.
#[gpui::test]
fn an_answer_from_before_the_account_was_made_again_is_not_shown(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let a = f.accounts();
    let work = account_of(&mut f, &a, 0);
    let before = a.read_with(f.cx, |v, _| v.limits.get(&work.path).cloned());
    let status = f.view.read_with(f.cx, |v, _| v.models().status.clone());
    f.host.defer(cmd::ACCOUNT_LIMITS);
    a.update(f.cx, |v, cx| v.ask_limits(&work, true, cx));
    f.cx.run_until_parked();
    status.update(f.cx, |s, cx| s.forget_usage(&work.path, cx));
    a.update(f.cx, |v, cx| v.ask_limits(&work, true, cx));
    f.cx.run_until_parked();
    let old = json!({ "signedIn": true, "email": "old@example.com", "plan": "Pro", "haveUsage": true, "h5": 0.99, "week": 0.99,
                      "scoped": [], "other": [], "fetchedAtMs": 1_763_540_120_000u64, "stale": false, "rateLimited": null });
    assert!(f.host.resolve(cmd::ACCOUNT_LIMITS, Ok(old.clone())), "the first Refresh, from before");
    f.cx.run_until_parked();
    assert_eq!(a.read_with(f.cx, |v, _| v.limits.get(&work.path).cloned()), before, "the last login's not shown");
    assert!(a.read_with(f.cx, |v, _| v.refreshing(&work.path)), "the Refresh asked since still runs");
    assert!(f.host.resolve(cmd::ACCOUNT_LIMITS, Ok(old)));
    f.cx.run_until_parked();
    assert_ne!(a.read_with(f.cx, |v, _| v.limits.get(&work.path).cloned()), before);
    assert!(!a.read_with(f.cx, |v, _| v.refreshing(&work.path)));
}

#[gpui::test]
fn closing_a_guest_login_after_rebinding_during_start_kills_the_session(cx: &mut TestAppContext) {
    use crate::Host;
    let mut f = open_as(cx, |host| {
        *host.target.lock().unwrap() = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("a".repeat(32)).unwrap());
        *host.coordinator.lock().unwrap() = Some(("a".repeat(32), 1));
        host.session_paths_as(crate::SessionPaths::GuestLinux(1));
        host.defer(crate::cmd::ENSURE_CLAUDE_SESSION);
    });
    let a = f.accounts();
    let work = account_of(&mut f, &a, 0);
    a.update_in(f.cx, |v, window, cx| v.sign_in(work, window, cx));
    f.cx.run_until_parked();
    *f.host.coordinator.lock().unwrap() = Some(("b".repeat(32), 1));
    let up = CoreState { state: LinkState::Up, core: Some(crate::demo::core()), error: None, revision: 1, ..Default::default() };
    f.mailbox.local(f.host.binding().target, crate::event::CORE_STATE, serde_json::to_value(up).unwrap());
    f.cx.run_until_parked();
    assert!(f.host.resolve_newest(crate::cmd::ENSURE_CLAUDE_SESSION, Ok(crate::demo::attached("", 1))));
    f.cx.run_until_parked();
    a.update_in(f.cx, |v, window, cx| assert!(!v.may_close(window, cx)));
    f.cx.run_until_parked();
    assert!(f.calls(crate::cmd::KILL_SESSION).is_empty());
    assert!(f.host.resolve(crate::cmd::ENSURE_CLAUDE_SESSION, Err(crate::host::Attachment::CHANGED.into())));
    f.cx.run_until_parked();
    assert_eq!(f.calls(crate::cmd::KILL_SESSION), vec![json!({"id":"login:claude:work"})]);
}

fn close_before_reconcile(cx: &mut TestAppContext, replaying: bool) {
    use crate::Host;
    let mut f = open_as(cx, |host| {
        *host.target.lock().unwrap() = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("a".repeat(32)).unwrap());
        *host.coordinator.lock().unwrap() = Some(("a".repeat(32), 1));
        host.session_paths_as(crate::SessionPaths::GuestLinux(1));
        host.defer(crate::cmd::KILL_SESSION);
        if replaying {
            host.answer(crate::cmd::ENSURE_CLAUDE_SESSION, crate::demo::attached("backlog", 1));
            host.defer(crate::cmd::SESSION_MODES);
        } else {
            host.defer(crate::cmd::ENSURE_CLAUDE_SESSION);
        }
    });
    let a = f.accounts();
    let work = account_of(&mut f, &a, 0);
    a.update_in(f.cx, |v, window, cx| v.sign_in(work, window, cx));
    f.cx.run_until_parked();
    // A view may still hold both entities until after the next frame.
    let _window = a.read_with(f.cx, |v, _| v.login().unwrap());
    let pane = f.view.read_with(f.cx, |v, cx| v.models().panes_of("login:claude:work", cx).pop().unwrap());
    assert_eq!(f.calls(crate::cmd::SESSION_MODES).len(), usize::from(replaying));
    *f.host.coordinator.lock().unwrap() = Some(("b".repeat(32), 1));
    a.update_in(f.cx, |v, window, cx| assert!(!v.may_close(window, cx)));
    f.cx.run_until_parked();
    assert_eq!(f.calls(crate::cmd::KILL_SESSION).len(), usize::from(replaying));
    let up = CoreState { state: LinkState::Up, core: Some(crate::demo::core()), error: None, revision: 1, ..Default::default() };
    f.mailbox.local(f.host.binding().target, crate::event::CORE_STATE, serde_json::to_value(up).unwrap());
    f.cx.run_until_parked();
    if replaying {
        assert!(f.host.resolve(crate::cmd::SESSION_MODES, Err(crate::host::Attachment::CHANGED.into())));
    } else {
        assert!(f.host.resolve(crate::cmd::ENSURE_CLAUDE_SESSION, Ok(crate::demo::attached("", 1))));
    }
    f.cx.run_until_parked();
    assert_eq!(f.calls(crate::cmd::KILL_SESSION), vec![json!({"id":"login:claude:work"})]);
    assert!(f.host.resolve(crate::cmd::KILL_SESSION, Ok(Value::Null)));
    f.cx.run_until_parked();
    assert_eq!(pane.read_with(f.cx, |p, _| p.phase()), crate::term::Phase::Closing);
    assert_eq!(f.calls(crate::cmd::ENSURE_CLAUDE_SESSION).len(), 1);
}

#[gpui::test]
fn closing_a_guest_login_during_ensure_seals_the_pane_before_reconcile(cx: &mut TestAppContext) {
    close_before_reconcile(cx, false);
}

#[gpui::test]
fn closing_a_guest_login_during_replay_cannot_restart_it_after_kill(cx: &mut TestAppContext) {
    close_before_reconcile(cx, true);
}

#[gpui::test]
fn the_sign_in_close_box_is_reachable_from_every_keyboard_state(cx: &mut TestAppContext) {
    use gpui::{KeyUpEvent, Keystroke};

    let mut f = open_window(cx, |_| {}, LinkState::Up, true);
    let a = f.accounts();
    let sign_in = |f: &mut Fixture<'_>, account| {
        a.update_in(f.cx, |v, window, cx| v.sign_in(account, window, cx));
        f.cx.run_until_parked();
        assert!(a.read_with(f.cx, |v, _| v.login().is_some()));
    };
    let terminal_has_keyboard = |f: &mut Fixture<'_>| f.cx.update(|window, cx| a.read(cx).login_has_keyboard(window, cx));
    let close = |f: &mut Fixture<'_>| {
        f.cx.simulate_keystrokes("shift-f6");
        f.cx.run_until_parked();
        f.cx.simulate_keystrokes("enter");
        let os = f.cx.update(|_, cx| cx.platform_info().os);
        f.cx.simulate_event(KeyUpEvent { keystroke: Keystroke::parse_with_os("enter", os).unwrap() });
        f.cx.run_until_parked();
        assert!(a.read_with(f.cx, |v, _| v.login().is_none()), "Enter activates Close");
        assert!(matches!(f.open(), Some(Open::Accounts(_))));
    };

    let (work, main) = (account_of(&mut f, &a, 0), account_of(&mut f, &a, 2));
    for (account, id) in [(work.clone(), "login:claude:work"), (main, "login:codex:main")] {
        sign_in(&mut f, account);
        assert!(terminal_has_keyboard(&mut f));
        f.cx.simulate_keystrokes("tab shift-tab escape");
        let writes: String =
            f.host.sends_of(crate::cmd::WRITE_SESSION).iter().filter(|a| a["id"] == id).map(|a| a["data"].as_str().unwrap()).collect();
        assert_eq!(writes, "\t\x1b[Z\x1b");
        assert!(terminal_has_keyboard(&mut f));
        exit_of(&mut f, id, 1);
        f.cx.simulate_keystrokes("escape");
        assert!(a.read_with(f.cx, |v, _| v.login().is_some()), "the failed terminal keeps its output and focus");
        close(&mut f);
        assert!(f.calls(crate::cmd::KILL_SESSION).is_empty());
    }

    sign_in(&mut f, work.clone());
    f.host.defer(crate::cmd::KILL_SESSION);
    close(&mut f);
    assert_eq!(f.calls(crate::cmd::KILL_SESSION), vec![json!({ "id": "login:claude:work" })]);
    sign_in(&mut f, work.clone());
    assert!(!terminal_has_keyboard(&mut f));
    close(&mut f);
    assert!(f.host.resolve(crate::cmd::KILL_SESSION, Ok(Value::Null)));
    f.cx.run_until_parked();

    f.host.defer(crate::cmd::ENSURE_CLAUDE_SESSION);
    sign_in(&mut f, work.clone());
    assert!(terminal_has_keyboard(&mut f));
    close(&mut f);
    assert!(f.host.resolve(crate::cmd::ENSURE_CLAUDE_SESSION, Ok(crate::demo::attached("", 1))));
    f.cx.run_until_parked();
    assert_eq!(f.calls(crate::cmd::KILL_SESSION).len(), 2);
    assert!(f.host.resolve(crate::cmd::KILL_SESSION, Ok(Value::Null)));
    f.cx.run_until_parked();

    sign_in(&mut f, work);
    assert!(f.host.resolve(crate::cmd::ENSURE_CLAUDE_SESSION, Ok(crate::demo::attached("", 1))));
    f.cx.run_until_parked();
    exit_of(&mut f, "login:claude:work", 0);
    assert!(a.read_with(f.cx, |v, _| v.login().is_none()), "success closes automatically");
}

#[gpui::test]
fn a_window_opened_on_an_account_waits_for_its_last_session_to_end(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let a = f.accounts();
    let work = account_of(&mut f, &a, 0);
    a.update_in(f.cx, |v, window, cx| v.sign_in(work.clone(), window, cx));
    f.cx.run_until_parked();
    f.host.defer(crate::cmd::KILL_SESSION);
    a.update_in(f.cx, |v, window, cx| assert!(!v.may_close(window, cx)));
    f.cx.run_until_parked();
    assert_eq!(f.calls(crate::cmd::KILL_SESSION).len(), 1);
    // Opened again while the kill is unanswered: no session of its own yet,
    // so none attaches to the one being killed.
    a.update_in(f.cx, |v, window, cx| v.sign_in(work.clone(), window, cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(crate::cmd::ENSURE_CLAUDE_SESSION).len(), 1);
    assert!(f.host.resolve(crate::cmd::KILL_SESSION, Ok(Value::Null)));
    f.cx.run_until_parked();
    assert_eq!(f.calls(crate::cmd::ENSURE_CLAUDE_SESSION).len(), 2, "started once the last one was gone");
}

#[gpui::test]
fn the_delete_question_names_the_chats_set_to_the_account(cx: &mut TestAppContext) {
    let state = crate::demo::chats_state(2, true);
    let mut f = open_as(cx, |h| h.answer(crate::cmd::WINDOW_STATE, crate::demo::kept(&state)));
    let workspace = f.view.read_with(f.cx, |v, _| v.models().workspace.clone());
    let on_work = workspace.read_with(f.cx, |w, _| w.chats_on(crate::term::paste::Provider::Claude, "work"));
    assert!(!on_work.is_empty(), "the fixture has chats on claude/work");
    let a = f.accounts();
    a.update(f.cx, |v, cx| v.ask_delete(0, cx));
    f.cx.run_until_parked();
    let said = a.read_with(f.cx, |v, cx| v.asking_text(cx)).expect("the question is up");
    for name in &on_work {
        assert!(said.contains(name.as_str()), "{said}");
    }
    // An account with no chat on it says nothing of chats.
    let main = account_of(&mut f, &a, 2);
    f.host.answer(cmd::ACCOUNT_IDENTITY, json!({ "path": main.path, "id": "c0de:01" }));
    a.update(f.cx, |v, cx| v.ask_delete(2, cx));
    f.cx.run_until_parked();
    let said = a.read_with(f.cx, |v, cx| v.asking_text(cx)).expect("the question is up");
    assert!(!said.contains("These chats run on it"), "{said}");
}

#[gpui::test]
fn renaming_an_account_takes_its_chats_along(cx: &mut TestAppContext) {
    let state = crate::demo::chats_state(2, true);
    let mut f = open_as(cx, |h| h.answer(crate::cmd::WINDOW_STATE, crate::demo::kept(&state)));
    let workspace = f.view.read_with(f.cx, |v, _| v.models().workspace.clone());
    let claude = crate::term::paste::Provider::Claude;
    let before = workspace.read_with(f.cx, |w, _| w.chats_on(claude, "work"));
    assert!(!before.is_empty());
    let a = f.accounts();
    let work = account_of(&mut f, &a, 0);
    a.update(f.cx, |v, cx| v.rename(&work, "office", &crate::accounts::Identity { path: work.path.clone(), id: "f00d:01".into() }, cx));
    f.cx.run_until_parked();
    assert!(workspace.read_with(f.cx, |w, _| w.chats_on(claude, "work")).is_empty());
    assert_eq!(workspace.read_with(f.cx, |w, _| w.chats_on(claude, "office")), before);
}

/// The accounts window closed before the rename is answered: the chats
/// follow all the same, since the workspace takes the answer, not the window.
#[gpui::test]
fn a_rename_answered_after_the_accounts_window_closed_still_takes_the_chats(cx: &mut TestAppContext) {
    let state = crate::demo::chats_state(2, true);
    let mut f = open_as(cx, |h| h.answer(crate::cmd::WINDOW_STATE, crate::demo::kept(&state)));
    let workspace = f.view.read_with(f.cx, |v, _| v.models().workspace.clone());
    let claude = crate::term::paste::Provider::Claude;
    let before = workspace.read_with(f.cx, |w, _| w.chats_on(claude, "work"));
    f.host.defer(cmd::RENAME_ACCOUNT);
    let a = f.accounts();
    let work = account_of(&mut f, &a, 0);
    a.update(f.cx, |v, cx| v.rename(&work, "office", &crate::accounts::Identity { path: work.path.clone(), id: "f00d:01".into() }, cx));
    f.cx.run_until_parked();
    let gone = a.downgrade();
    drop(a);
    f.show(Panel::Library);
    assert!(gone.upgrade().is_none(), "the accounts window is gone");
    assert!(f.host.resolve(cmd::RENAME_ACCOUNT, Ok(Value::Null)));
    f.cx.run_until_parked();
    assert!(workspace.read_with(f.cx, |w, _| w.chats_on(claude, "work")).is_empty());
    assert_eq!(workspace.read_with(f.cx, |w, _| w.chats_on(claude, "office")), before);
}

/// Before the chat list has come, an account is neither renamed nor
/// deleted: the list read after would put the old name back.
#[gpui::test]
fn accounts_are_not_renamed_or_deleted_before_the_chat_list_comes(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |h| h.defer(crate::cmd::WINDOW_STATE));
    let a = f.accounts();
    let work = account_of(&mut f, &a, 0);
    a.update(f.cx, |v, cx| v.rename(&work, "office", &crate::accounts::Identity { path: work.path.clone(), id: "f00d:01".into() }, cx));
    f.cx.run_until_parked();
    assert!(f.calls(cmd::RENAME_ACCOUNT).is_empty());
    assert_eq!(a.read_with(f.cx, |v, _| v.error.clone()).as_deref(), Some("Loading chats..."));
    a.update(f.cx, |v, cx| v.ask_delete(0, cx));
    f.cx.run_until_parked();
    assert!(f.calls(cmd::ACCOUNT_IDENTITY).is_empty());
    assert!(f.host.resolve(crate::cmd::WINDOW_STATE, Ok(crate::demo::kept(&crate::demo::chats_state(2, true)))));
    f.cx.run_until_parked();
    a.update(f.cx, |v, cx| v.rename(&work, "office", &crate::accounts::Identity { path: work.path.clone(), id: "f00d:01".into() }, cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::RENAME_ACCOUNT).len(), 1);
}

#[gpui::test]
fn another_panel_taking_the_place_ends_a_login_still_running(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let a = f.accounts();
    let work = account_of(&mut f, &a, 0);
    a.update_in(f.cx, |v, window, cx| v.sign_in(work.clone(), window, cx));
    f.cx.run_until_parked();
    assert!(f.calls(crate::cmd::KILL_SESSION).is_empty());
    // The test's own handle would keep the panel alive.
    drop(a);
    f.show(Panel::Library);
    f.cx.run_until_parked();
    assert_eq!(f.calls(crate::cmd::KILL_SESSION), vec![json!({ "id": "login:claude:work" })]);
}

#[gpui::test]
fn library_review_decides_only_the_shown_edit_after_a_window_action(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        host.answer(cmd::ENVIRONMENT_LIST, json!({}));
        host.answer(cmd::LIBRARY_INBOX, json!([]));
        host.answer(cmd::LIBRARY_REVIEW, json!([]));
    });
    let lib = f.library();
    f.host.answer(
        cmd::LIBRARY_INBOX,
        json!([{
            "id":"a","target":"work","item":"skills/one","view":"the-shown-version","diff":"+ changed",
            "request":"session-1 requested Accept","conflict":true
        }]),
    );
    assert!(f.mailbox.event(crate::event::LIBRARY_INCOMING, json!({"request":"session-1"})));
    f.cx.run_until_parked();
    assert!(f.calls(cmd::LIBRARY_REVIEW).is_empty());
    lib.update(f.cx, |v, cx| {
        assert!(!v.drive_accept("skills/one", cx));
        v.show_incoming(cx);
        assert!(!v.drive_accept("skills/two", cx));
        assert!(v.drive_accept("skills/one", cx));
        assert!(!v.drive_accept("skills/one", cx));
    });
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_REVIEW), vec![json!({"id":"a","view":"the-shown-version","accept":true})]);
}

/// A file's name that wraps stays set in, so what it goes on with does not
/// begin where a line of Luna's does.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_long_name_in_review_wraps_set_in(cx: &mut TestAppContext) {
    let name = format!("notes/{}Deleted other.md", "a long name ".repeat(40));
    let edit =
        json!({ "id": "1", "target": "dev-box", "item": "skills/a", "view": "v", "page": 0, "pages": 1, "diff": format!("Added {name}") });
    let mut f = open_as(cx, |host| host.answer(cmd::LIBRARY_INBOX, json!([edit])));
    let lib = f.library();
    lib.update(f.cx, |v, cx| v.show_incoming(cx));
    f.cx.run_until_parked();
    let [line, rest] = ["lib-diff-luna", "lib-diff-luna-rest"].map(|at| f.cx.debug_bounds(at).unwrap());
    assert!(rest.left() > line.left() + gpui::px(24.) && rest.right() <= line.right(), "{line:?} {rest:?}");
    assert!(rest.size.height > gpui::px(48.), "it wraps: {rest:?}");
}

/// Accept takes no click until the end of a notice that does not fit has been
/// in view, however it is asked. One jump past it does not count.
#[cfg(debug_assertions)]
#[gpui::test]
fn accept_waits_until_a_long_notice_has_been_read_to_its_end(cx: &mut TestAppContext) {
    let runs = |n: usize| {
        (0..n).map(|i| json!({ "says": "A command that runs when the skill is used: \"SKILL.md\"", "value": format!("step {i}") }))
    };
    let edit = |id: &str, n: usize| {
        let diff = "+ a line of the text\n".repeat(200);
        json!({ "id": id, "target": "dev-box", "item": format!("skills/{id}"), "view": "v", "page": 0, "pages": 1,
            "runs": runs(n).collect::<Vec<_>>(), "diff": diff })
    };
    let inbox = json!([edit("long", 40)]);
    let mut f = open_as(cx, |host| {
        host.answer(cmd::LIBRARY_INBOX, inbox);
        host.answer(cmd::LIBRARY_REVIEW, json!([]));
    });
    let lib = f.library();
    roomy(&mut f);
    lib.update(f.cx, |v, cx| {
        v.show_incoming(cx);
        assert!(v.drive_edit(0, cx));
    });
    f.cx.run_until_parked();
    let click = |f: &mut Fixture<'_>, id: &'static str| {
        let at = f.cx.debug_bounds(id).unwrap().center();
        f.cx.simulate_click(at, gpui::Modifiers::none());
        f.cx.run_until_parked();
    };
    let wheel = |f: &mut Fixture<'_>, by: f32| {
        let position = f.cx.debug_bounds("lib-edit-waits").unwrap().center() - gpui::point(gpui::px(0.), gpui::px(60.));
        let delta = gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(by)));
        f.cx.simulate_event(gpui::ScrollEvent { position, delta, ..Default::default() });
        f.cx.run_until_parked();
    };
    let closed = |f: &mut Fixture<'_>| {
        click(f, "lib-accept");
        lib.update(f.cx, |v, cx| assert!(!v.drive_accept("skills/long", cx)));
        f.cx.run_until_parked();
        assert!(f.calls(cmd::LIBRARY_REVIEW).is_empty());
        assert!(shown(f.cx, "lib-edit-waits"), "a line says what it waits for");
    };
    closed(&mut f);
    wheel(&mut f, -100.);
    closed(&mut f);
    // One jump to the end of the text goes past the notice.
    wheel(&mut f, -100_000.);
    closed(&mut f);
    let (runs, waits) = (f.cx.debug_bounds("lib-edit-runs").unwrap(), f.cx.debug_bounds("lib-edit-waits").unwrap());
    wheel(&mut f, f32::from(waits.top() - runs.bottom()) - 60.);
    assert!(!shown(f.cx, "lib-edit-waits"));
    // It stays read once scrolled away.
    let position = f.cx.debug_bounds("lib-edit-runs").unwrap().center();
    f.cx.simulate_event(gpui::ScrollEvent {
        position: gpui::point(position.x, waits.top() - gpui::px(60.)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(100_000.))),
        ..Default::default()
    });
    f.cx.run_until_parked();
    click(&mut f, "lib-accept");
    assert_eq!(f.calls(cmd::LIBRARY_REVIEW), vec![json!({"id":"long","view":"v","accept":true})]);
}

#[cfg(debug_assertions)]
fn one_line_runs(id: &str, n: usize) -> Value {
    let runs: Vec<_> =
        (0..n).map(|i| json!({ "says": "A command that runs when the skill is used", "value": format!("step {i}") })).collect();
    json!({ "id": id, "target": "dev-box", "item": format!("skills/{id}"), "view": "v", "page": 0, "pages": 1, "runs": runs, "diff": "+ a" })
}

/// Whether a notice fits is judged by the layout a click falls on: the line
/// that comes with the plan takes room, and Accept closes again.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_notice_is_judged_anew_when_the_plan_takes_its_room(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        host.answer(cmd::LIBRARY_INBOX, json!([one_line_runs("a", 6), one_line_runs("b", 6)]));
        host.answer(cmd::LIBRARY_REVIEW, json!([]));
        host.defer(cmd::LIBRARY_BATCH);
    });
    let lib = f.library();
    let resize = |f: &mut Fixture<'_>, height: f32| {
        f.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(height)));
        f.cx.run_until_parked();
    };
    let edit = |f: &mut Fixture<'_>, i: usize| {
        lib.update(f.cx, |v, cx| assert!(v.drive_edit(i, cx)));
        f.cx.run_until_parked();
    };
    resize(&mut f, 900.);
    lib.update(f.cx, |v, cx| v.show_incoming(cx));
    edit(&mut f, 0);
    // The lowest window that still shows all of it.
    let mut height = 900.;
    while !shown(f.cx, "lib-edit-waits") {
        height -= 4.;
        assert!(height > 200., "it never ran out of room");
        resize(&mut f, height);
    }
    resize(&mut f, height + 4.);
    edit(&mut f, 1);
    edit(&mut f, 0);
    assert!(!shown(f.cx, "lib-edit-waits"), "it fits before the plan is in");
    let hold: Vec<_> = ["a", "b"].map(|id| json!({ "id": id, "target": "dev-box", "item": format!("skills/{id}") })).into();
    while f.host.resolve(cmd::LIBRARY_BATCH, Ok(json!({ "token": "t", "accept": [], "hold": hold }))) {
        f.cx.run_until_parked();
    }
    assert!(shown(f.cx, "lib-edit-waits"), "the plan's line took its room");
    let at = f.cx.debug_bounds("lib-accept").unwrap().center();
    f.cx.simulate_click(at, gpui::Modifiers::none());
    f.cx.run_until_parked();
    assert!(f.calls(cmd::LIBRARY_REVIEW).is_empty());
}

/// The Library as the panels hold it, in a window of its own: nothing else is
/// there to have a frame drawn again.
#[cfg(debug_assertions)]
struct Alone(Entity<LibraryPanel>);

#[cfg(debug_assertions)]
impl gpui::Render for Alone {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
        use gpui::{ParentElement, Styled};
        gpui::div().size_full().flex().items_center().justify_center().p(gpui::px(16.)).child(self.0.clone())
    }
}

/// A window made larger in one step.
#[cfg(debug_assertions)]
#[gpui::test]
fn accept_opens_once_a_larger_window_shows_the_whole_notice(cx: &mut TestAppContext) {
    let f = open_as(cx, |host| {
        host.answer(cmd::LIBRARY_INBOX, json!([one_line_runs("a", 12)]));
        host.answer(cmd::LIBRARY_REVIEW, json!([]));
    });
    let models = f.view.read_with(f.cx, |v, cx| v.panels.read(cx).models.clone());
    let (alone, cx) =
        f.cx.add_window_view(|window, cx| Alone(cx.new(|cx| LibraryPanel::new(models, gpui::WeakEntity::new_invalid(), window, cx))));
    let lib = alone.read_with(cx, |v, _| v.0.clone());
    cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(500.)));
    lib.update(cx, |v, cx| {
        v.refresh_incoming(cx);
        v.show_incoming(cx);
    });
    cx.run_until_parked();
    lib.update(cx, |v, cx| assert!(v.drive_edit(0, cx)));
    cx.run_until_parked();
    assert!(shown(cx, "lib-edit-waits"));
    cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(1600.)));
    cx.run_until_parked();
    assert!(!shown(cx, "lib-edit-waits"));
    let at = cx.debug_bounds("lib-accept").unwrap().center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(f.host.calls_of(cmd::LIBRARY_REVIEW), [json!({"id":"a","view":"v","accept":true})]);
}

/// A command of several lines is read as such: what follows a comment is on a
/// line of its own, and a line that wraps is not taken for two.
#[cfg(debug_assertions)]
#[gpui::test]
fn each_line_of_a_command_is_drawn_by_itself(cx: &mut TestAppContext) {
    let value = format!("echo 4  # {}\ngit push --force\n\nls", "a long note ".repeat(40));
    let edit = json!({ "id": "a", "target": "dev-box", "item": "skills/a", "view": "v", "page": 0, "pages": 1, "diff": "+ a",
        "runs": [{ "says": "A command that runs when the skill is used", "value": value }] });
    let mut f = open_as(cx, |host| host.answer(cmd::LIBRARY_INBOX, json!([edit])));
    let lib = f.library();
    roomy(&mut f);
    lib.update(f.cx, |v, cx| v.show_incoming(cx));
    f.cx.run_until_parked();
    let lines = ["lib-run-line-1", "lib-run-line-2", "lib-run-line-3", "lib-run-line-4"].map(|id| f.cx.debug_bounds(id).expect(id));
    assert!(lines[0].size.height > lines[1].size.height * 1.5, "the first wraps: {lines:?}");
    assert!(lines.windows(2).all(|two| two[1].top() >= two[0].bottom() && two[1].size.height > gpui::px(10.)), "{lines:?}");
}

/// A notice that fits asks for nothing, and Reject waits for none.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_notice_that_fits_holds_nothing_and_reject_waits_for_none(cx: &mut TestAppContext) {
    for (row, button, accept) in [(one_line_runs("short", 1), "lib-accept", true), (one_line_runs("long", 40), "lib-reject", false)] {
        let id = row["id"].clone();
        let mut f = open_as(cx, |host| {
            host.answer(cmd::LIBRARY_INBOX, json!([row]));
            host.answer(cmd::LIBRARY_REVIEW, json!([]));
        });
        let lib = f.library();
        roomy(&mut f);
        lib.update(f.cx, |v, cx| {
            v.show_incoming(cx);
            v.drive_edit(0, cx);
        });
        f.cx.run_until_parked();
        assert_eq!(shown(f.cx, "lib-edit-waits"), !accept);
        let at = f.cx.debug_bounds(button).unwrap().center();
        f.cx.simulate_click(at, gpui::Modifiers::none());
        f.cx.run_until_parked();
        assert_eq!(f.calls(cmd::LIBRARY_REVIEW), vec![json!({"id":id,"view":"v","accept":accept})]);
    }
}

#[gpui::test]
fn library_review_click_after_a_swap_never_sends_a_decision(cx: &mut TestAppContext) {
    let first = json!({"id":"first","target":"work","item":"skills/one","view":"shown","diff":"+ first"});
    let mut f = open_as(cx, |host| host.answer(cmd::LIBRARY_INBOX, json!([first])));
    let lib = f.library();
    f.cx.run_until_parked();
    lib.update(f.cx, |v, cx| v.show_incoming(cx));
    f.host.answer(
        cmd::LIBRARY_INBOX,
        json!([{"id":"replacement","target":"work","item":"skills/one","view":"different","diff":"+ replacement"}]),
    );
    assert!(f.mailbox.event(crate::event::LIBRARY_INCOMING, json!({})));
    f.cx.run_until_parked();
    lib.update(f.cx, |v, cx| assert!(!v.drive_accept("skills/one", cx)));
    assert!(f.calls(cmd::LIBRARY_REVIEW).is_empty());
}

/// The status bar's Review button and Review's desktop notice open Library
/// on Review, and the signal can tell it is up.
#[gpui::test]
fn open_review_opens_library_on_review(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        host.answer(cmd::ENVIRONMENT_LIST, json!({}));
        host.answer(cmd::LIBRARY_INBOX, json!([]));
    });
    assert!(!f.cx.update(|_, cx| super::review_open(cx)));
    f.cx.update(super::open_review);
    f.cx.run_until_parked();
    let Some(Open::Library(lib)) = f.open() else { panic!("Library is up") };
    assert!(lib.read_with(f.cx, |v, _| v.review_is_open()));
    assert!(f.cx.update(|_, cx| super::review_open(cx)));
}

#[cfg(debug_assertions)]
fn roomy(f: &mut Fixture<'_>) {
    f.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(900.)));
}

#[cfg(debug_assertions)]
fn shown(cx: &mut VisualTestContext, id: &'static str) -> bool {
    cx.debug_bounds(id).is_some()
}

#[cfg(debug_assertions)]
fn review_with(cx: &mut TestAppContext, batch: impl Fn(&Value) -> Value + Send + Sync + 'static) -> Fixture<'_> {
    let f = open_as(cx, |host| {
        host.answer(cmd::ENVIRONMENT_LIST, json!({}));
        host.answer(
            cmd::LIBRARY_INBOX,
            json!([{"id":"a","item":"skills/a","target":"work","view":"v","pages":1},{"id":"b","item":"skills/b","target":"work","view":"v","pages":1}]),
        );
        host.respond(cmd::LIBRARY_BATCH, batch);
    });
    f.cx.update(super::open_review);
    f.cx.run_until_parked();
    f
}

#[cfg(debug_assertions)]
fn batch_plan() -> Value {
    json!({"token":"t","accept":[{"id":"a","view":"v","item":"skills/a","target":"work","paths":[["Add","SKILL.md"]],"more":[1,0,0]},
        {"id":"b","view":"v","item":"skills/b","target":"work","paths":[["Update","SKILL.md"]]}],"hold":[]})
}

/// Esc, Cancel and the tabs leave a running Accept all alone, and what it
/// says stays: the edits accepted, what went wrong and the saved versions.
#[cfg(debug_assertions)]
#[gpui::test]
fn accept_all_keeps_its_confirmation_while_it_runs_and_its_report_after(cx: &mut TestAppContext) {
    let mut f = review_with(cx, |args| {
        if args.get("token").is_none() {
            return batch_plan();
        }
        json!({"accepted":1,"archive":"C:\\saved","error":"Disk full. 1 of 2 edits were accepted: skills/a from work.",
            "items":[{"id":"a","item":"skills/a","target":"work","paths":[["Added","skills/a/SKILL.md"]]}]})
    });
    let Some(Open::Library(lib)) = f.open() else { panic!("Library is up") };
    lib.update_in(f.cx, |v, window, cx| {
        assert!(v.drive_accept_all(false, cx));
        assert!(!v.may_close(window, cx), "Esc is taken");
        assert!(v.accepting() && v.review_is_open());
    });
    f.cx.run_until_parked();
    assert!(!lib.read_with(f.cx, |v, _| v.accepting()));
    assert!(shown(f.cx, "lib-receipt-error") && shown(f.cx, "lib-open-saved"));
    assert!(!shown(f.cx, "lib-batch"), "the confirmation is done");
}

/// Every file of an edit can be read before it is accepted.
#[cfg(debug_assertions)]
#[gpui::test]
fn accept_all_lists_the_files_past_the_first_on_request(cx: &mut TestAppContext) {
    let mut f =
        review_with(cx, |args| if args.get("from").is_some() { json!({"paths":[["Add","last.md"]],"more":[0,0,0]}) } else { batch_plan() });
    let Some(Open::Library(lib)) = f.open() else { panic!("Library is up") };
    lib.update(f.cx, |v, cx| assert!(v.drive_accept_all(true, cx)));
    f.cx.run_until_parked();
    assert!(shown(f.cx, "lib-more-files-a") && !shown(f.cx, "lib-more-files-b"));
    let at = f.cx.debug_bounds("lib-more-files-a").unwrap().center();
    f.cx.simulate_click(at, gpui::Modifiers::none());
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_BATCH).last().unwrap()["from"], 1);
    assert!(!shown(f.cx, "lib-more-files-a"), "nothing is left to list");
}

/// A plan the core can't make is said, not only a button that does nothing.
#[cfg(debug_assertions)]
#[gpui::test]
fn accept_all_says_why_it_is_not_available(cx: &mut TestAppContext) {
    let mut f = review_with(cx, |_| batch_plan());
    f.host.fail(cmd::LIBRARY_BATCH, Some("The Library is locked."));
    let Some(Open::Library(lib)) = f.open() else { panic!("Library is up") };
    lib.update(f.cx, |v, cx| v.refresh_incoming(cx));
    f.cx.run_until_parked();
    assert!(shown(f.cx, "lib-plan-error"));
}

/// They take another panel's place only as Esc would: a sign-in running
/// stays where it is.
#[gpui::test]
fn open_review_leaves_a_running_sign_in_in_place(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let a = f.accounts();
    let work = account_of(&mut f, &a, 0);
    a.update_in(f.cx, |v, window, cx| v.sign_in(work.clone(), window, cx));
    f.cx.run_until_parked();
    drop(a);
    f.cx.update(super::open_review);
    f.cx.run_until_parked();
    assert!(matches!(f.open(), Some(Open::Accounts(_))), "the sign-in's panel stays");
}

#[test]
fn only_a_whole_refusal_is_one() {
    let refused = crate::environments::ENVIRONMENT_CHANGED;
    assert!(super::refusal(refused));
    assert!(super::refusal(crate::status::vitals::SESSIONS_CHANGED));
    assert!(!super::refusal(&format!("Could not save the list: {refused}")));
    assert!(!super::refusal("could not read the note: Luna protects its data folder because it holds private settings and session data."));
    assert!(!super::refusal("ssh: A process outside Luna's sessions is still running: sleep"));
}

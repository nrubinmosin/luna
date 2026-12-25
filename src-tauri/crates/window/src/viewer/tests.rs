use super::*;
use crate::demo::FakeHost;
use crate::dto::ThemePref;
use crate::host::mailbox;
use crate::root::LunaWindow;
#[cfg(debug_assertions)]
use gpui::Modifiers;
use gpui::{Focusable, TestAppContext};

fn file(name: &str) -> String {
    let root = if cfg!(windows) { r"C:\work" } else { "/work" };
    Path::new(root).join(name).into_os_string().into_string().unwrap()
}

#[cfg(debug_assertions)]
#[gpui::test]
fn editor_button_defaults_on_windows_and_dispatches_only_on_click(cx: &mut TestAppContext) {
    let scene = crate::demo::scenes().into_iter().find(|s| s.name == "viewer-markdown").unwrap();
    let (host, _, inbox) = scene.host();
    host.fail(cmd::OPEN_TEXT_FILE_EDITOR, Some("Editor not found."));
    let models = cx.update(|cx| crate::start(host.clone(), inbox, ThemePref::Light, cx));
    let viewer = models.viewer.clone();
    let workspace = models.workspace.clone();
    let (_, cx) = cx.add_window_view(move |window, cx| LunaWindow::new(models, window, cx));
    let path = file("README.md");
    cx.update(|window, cx| viewer.update(cx, |v, cx| v.open(path.clone(), None, window, cx)));
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("viewer-open-editor").is_some(), cfg!(windows));
    cx.update(|_, cx| {
        workspace.update(cx, |w, cx| {
            w.take_prefs(crate::panels::Prefs { editor: "code".into(), ..w.prefs().clone() }, cx);
        })
    });
    cx.run_until_parked();
    let button = cx.debug_bounds("viewer-open-editor").unwrap();
    assert!(host.calls_of(cmd::OPEN_TEXT_FILE_EDITOR).is_empty());
    cx.simulate_click(button.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(host.calls_of(cmd::OPEN_TEXT_FILE_EDITOR), vec![json!({ "path": path })]);
    viewer.read_with(cx, |v, _| {
        assert_eq!(v.view.as_ref().unwrap().notice.as_deref(), Some("Could not open in editor. Editor not found."));
    });
    cx.update(|_, cx| {
        workspace.update(cx, |w, cx| {
            w.take_prefs(crate::panels::Prefs { editor: String::new(), ..w.prefs().clone() }, cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("viewer-open-editor").is_some(), cfg!(windows));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn editor_opens_binary_from_both_actions_and_reports_host_refusal(cx: &mut TestAppContext) {
    let scene = crate::demo::scenes().into_iter().find(|s| s.name == "viewer-binary-editor").unwrap();
    let (host, _, inbox) = scene.host();
    host.answer(cmd::OPEN_TEXT_FILE_EDITOR, serde_json::Value::Null);
    let models = cx.update(|cx| crate::start(host.clone(), inbox, ThemePref::Light, cx));
    let viewer = models.viewer.clone();
    let (_, cx) = cx.add_window_view(move |window, cx| LunaWindow::new(models, window, cx));
    let path = file("logo.png");
    cx.update(|window, cx| viewer.update(cx, |v, cx| v.open(path.clone(), None, window, cx)));
    cx.run_until_parked();
    assert!(host.calls_of(cmd::OPEN_TEXT_FILE_EDITOR).is_empty());
    for action in ["viewer-open-editor", "viewer-error-editor"] {
        let at = cx.debug_bounds(action).unwrap().center();
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    }
    assert_eq!(host.calls_of(cmd::OPEN_TEXT_FILE_EDITOR), vec![json!({ "path": path }); 2]);
    viewer.read_with(cx, |v, _| assert!(v.view.as_ref().unwrap().notice.is_none()));

    host.fail(cmd::READ_TEXT_FILE, Some("file does not exist"));
    host.fail(cmd::OPEN_TEXT_FILE_EDITOR, Some("file does not exist"));
    let missing = file("missing.md");
    cx.update(|window, cx| viewer.update(cx, |v, cx| v.open(missing.clone(), None, window, cx)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("viewer-error-editor").is_none());
    let at = cx.debug_bounds("viewer-open-editor").unwrap().center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(host.calls_of(cmd::OPEN_TEXT_FILE_EDITOR).last(), Some(&json!({ "path": missing })));
    viewer.read_with(cx, |v, _| {
        assert_eq!(v.view.as_ref().unwrap().notice.as_deref(), Some("Could not open in editor. file does not exist"));
    });
}

#[gpui::test]
fn viewer_links_only_use_the_local_reader_and_show_rejections(cx: &mut TestAppContext) {
    let host = FakeHost::new();
    host.answer(cmd::READ_TEXT_FILE, json!({ "text": "# Read me" }));
    let (_, inbox) = mailbox();
    let models = cx.update(|cx| crate::start(host.clone(), inbox, ThemePref::Light, cx));
    let viewer = models.viewer.clone();
    let (_, cx) = cx.add_window_view(move |window, cx| LunaWindow::new(models, window, cx));
    cx.update(|window, cx| viewer.update(cx, |v, cx| v.open(file("README.md"), None, window, cx)));
    cx.run_until_parked();

    for url in [
        "http://example.test/notes.txt",
        "mailto:docs@example.test",
        "javascript:alert(1)",
        "data:text/plain,notes",
        "//server/share/notes.txt",
        "file://server/share/notes.txt",
        "notes.txt?query",
        "../../notes.txt",
        "%2e%2e/%2e%2e/notes.txt",
        "docs%2Fnotes.txt",
        "docs/%5Cnotes.txt",
        "notes.txt%00",
    ] {
        cx.update(|window, cx| viewer.update(cx, |v, cx| v.follow(url, window, cx)));
        assert_eq!(host.calls_of(cmd::READ_TEXT_FILE), vec![json!({ "path": file("README.md") })], "{url}");
        viewer.read_with(cx, |v, _| assert!(v.view.as_ref().unwrap().notice.is_some(), "{url}"));
    }

    let current = file("README.md");
    let parent = Path::new(&current).parent().unwrap().parent().unwrap().join("notes.txt");
    assert_eq!(markdown_target("../notes.txt#title", &current, cfg!(windows)).unwrap(), parent.to_str().unwrap());
    assert_eq!(markdown_target("#notes", &current, cfg!(windows)).unwrap(), current);
    assert_eq!(markdown_target("./a/%2e%2e/notes.txt", &current, cfg!(windows)).unwrap(), file("notes.txt"));
    let uri = if cfg!(windows) { "file:///C:/work/docs/../notes.txt#title" } else { "file:///work/docs/../notes.txt#title" };
    assert_eq!(markdown_target(uri, &current, cfg!(windows)).unwrap(), file("notes.txt"));
    host.fail(cmd::READ_TEXT_FILE, Some("not a text file"));
    cx.update(|window, cx| viewer.update(cx, |v, cx| v.follow("./notes%20here.txt", window, cx)));
    cx.run_until_parked();
    let path = file("notes here.txt");
    viewer.read_with(cx, |v, _| assert_eq!(v.opened(), Some((path.as_str(), None, Some("not a text file")))));
    assert_eq!(host.calls_of(cmd::READ_TEXT_FILE)[1], json!({ "path": path }));
}

fn guest_viewer(cx: &mut TestAppContext) -> (Arc<FakeHost>, Entity<Viewer>, &mut gpui::VisualTestContext) {
    let host = FakeHost::new();
    host.session_paths_as(crate::SessionPaths::GuestLinux(1));
    let (_, inbox) = mailbox();
    let models = cx.update(|cx| crate::start(host.clone(), inbox, ThemePref::Light, cx));
    let viewer = models.viewer.clone();
    let workspace = models.workspace.clone();
    let (_, cx) = cx.add_window_view(move |window, cx| LunaWindow::new(models, window, cx));
    // The editor of This PC is set, and still not offered.
    cx.update(|_, cx| {
        workspace.update(cx, |w, cx| {
            w.take_prefs(crate::panels::Prefs { editor: "code".into(), ..w.prefs().clone() }, cx);
        })
    });
    (host, viewer, cx)
}

#[gpui::test]
fn a_guest_files_links_and_actions_stay_in_the_guest(cx: &mut TestAppContext) {
    let (host, viewer, cx) = guest_viewer(cx);
    host.answer(cmd::READ_GUEST_TEXT_FILE, json!({ "text": "# Read me" }));
    let readme = "/home/agent/projects/site/README.md";
    cx.update(|window, cx| viewer.update(cx, |v, cx| v.open(readme.into(), None, window, cx)));
    cx.run_until_parked();

    for (link, path) in [
        ("docs/a.md", "/home/agent/projects/site/docs/a.md"),
        ("../../../notes.txt", "/home/agent/notes.txt"),
        ("/etc/hosts", "/etc/hosts"),
        ("file:///C:/Windows/win.ini", "/C:/Windows/win.ini"),
    ] {
        cx.update(|window, cx| viewer.update(cx, |v, cx| v.follow(link, window, cx)));
        cx.run_until_parked();
        assert_eq!(host.calls_of(cmd::READ_GUEST_TEXT_FILE).last(), Some(&json!({ "path": path })), "{link}");
    }
    let reads = host.calls_of(cmd::READ_GUEST_TEXT_FILE).len();
    for link in ["C:/Windows/win.ini", "//server/share/a.txt", "https://example.test/a.txt"] {
        cx.update(|window, cx| viewer.update(cx, |v, cx| v.follow(link, window, cx)));
        viewer.read_with(cx, |v, _| assert!(v.view.as_ref().unwrap().notice.is_some(), "{link}"));
    }
    assert_eq!(host.calls_of(cmd::READ_GUEST_TEXT_FILE).len(), reads);

    // The actions behind the buttons it does not show send nothing either.
    host.fail(cmd::READ_GUEST_TEXT_FILE, Some("not a text file"));
    cx.update(|window, cx| viewer.update(cx, |v, cx| v.open("/home/agent/logo.png".into(), None, window, cx)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        viewer.update(cx, |v, cx| {
            v.open_folder(cx);
            v.open_editor(cx);
            v.open_elsewhere(cmd::OPEN_TEXT_FILE_EDITOR, "", cx);
        })
    });
    cx.run_until_parked();
    for local in [cmd::READ_TEXT_FILE, cmd::OPEN_TEXT_FILE_FOLDER, cmd::OPEN_TEXT_FILE_EDITOR] {
        assert!(host.calls_of(local).is_empty(), "{local}");
    }
    host.fail(cmd::READ_GUEST_TEXT_FILE, Some(&"long ".repeat(4096)));
    cx.update(|window, cx| viewer.update(cx, |v, cx| v.open("/home/agent/a.txt".into(), None, window, cx)));
    cx.run_until_parked();
    viewer.read_with(cx, |v, _| assert_eq!(v.opened().unwrap().2.unwrap().len(), GUEST_ERROR_MAX));
}

fn stale(viewer: &Entity<Viewer>, cx: &gpui::VisualTestContext) -> Option<Stale> {
    viewer.read_with(cx, |v, _| v.view.as_ref().unwrap().stale)
}

/// The text shown, and what the viewer says under it.
fn shown(viewer: &Entity<Viewer>, cx: &gpui::VisualTestContext) -> (Option<String>, Option<String>) {
    viewer.read_with(cx, |v, _| {
        let view = v.view.as_ref().unwrap();
        let text = view.read.as_ref().and_then(|read| read.as_ref().ok()).map(|doc| doc.file.text.to_string());
        (text, view.notice.as_ref().map(ToString::to_string))
    })
}

fn after_a_check(cx: &mut gpui::VisualTestContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(CHANGE_CHECK);
    cx.run_until_parked();
}

/// The link of an environment comes and goes, and This PC's with its core.
/// What is shown stays, the viewer says it no longer looks, and Reload and
/// links go over the link there is now.
#[gpui::test]
fn a_file_outlives_the_link_it_was_read_on(cx: &mut TestAppContext) {
    for paths in [crate::SessionPaths::GuestLinux(1), crate::SessionPaths::ThisPc] {
        let host = FakeHost::new();
        host.session_paths_as(paths);
        host.reconnect(1);
        let read = if paths.is_guest() { cmd::READ_GUEST_TEXT_FILE } else { cmd::READ_TEXT_FILE };
        let (_, inbox) = mailbox();
        let models = cx.update(|cx| crate::start(host.clone(), inbox, ThemePref::Light, cx));
        let viewer = models.viewer.clone();
        let (_, cx) = cx.add_window_view(move |window, cx| LunaWindow::new(models, window, cx));
        let (name, other) =
            if paths.is_guest() { ("/work/README.md".into(), "/work/other.md".into()) } else { (file("README.md"), file("other.md")) };
        host.answer(read, json!({ "text": "before", "modified": "old" }));
        host.answer("test_file_modified", json!("old"));
        cx.update(|window, cx| viewer.update(cx, |v, cx| v.open(name.clone(), None, window, cx)));
        after_a_check(cx);
        assert_eq!(stale(&viewer, cx), None);

        host.disconnect();
        after_a_check(cx);
        assert_eq!(stale(&viewer, cx), Some(Stale::Unchecked));
        let reload = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| viewer.update(cx, |v, cx| v.reload(window, cx)));
            cx.run_until_parked();
        };
        host.fail(read, Some("not there yet"));
        reload(cx);
        let notice = Some("Could not reload the file. not there yet".into());
        assert_eq!(shown(&viewer, cx), (Some("before".into()), notice), "a failed Reload takes nothing away");
        assert_eq!(stale(&viewer, cx), Some(Stale::Unchecked), "and is offered again");

        host.reconnect(2);
        host.fail(read, None);
        host.answer(read, json!({ "text": "after", "modified": "new" }));
        host.answer("test_file_modified", json!("new"));
        reload(cx);
        assert_eq!(shown(&viewer, cx), (Some("after".into()), None));
        after_a_check(cx);
        assert_eq!(stale(&viewer, cx), None, "it is watched again");

        // A link and the path's copy, clicked right after another reconnect.
        host.reconnect(3);
        cx.update(|_, cx| viewer.update(cx, |v, cx| v.copy_path(cx)));
        cx.run_until_parked();
        assert_eq!(shown(&viewer, cx).1.as_deref(), Some("Path copied."));
        cx.update(|window, cx| viewer.update(cx, |v, cx| v.follow("other.md", window, cx)));
        cx.run_until_parked();
        viewer.read_with(cx, |v, _| assert_eq!(v.opened(), Some((other.as_str(), None, None))));

        // Another machine under the same window is not the file's.
        let reads = host.calls_of(read).len();
        host.session_paths_as(crate::SessionPaths::GuestLinux(9));
        reload(cx);
        assert_eq!((host.calls_of(read).len(), shown(&viewer, cx).0.as_deref()), (reads, Some("after")));
        host.session_paths_as(paths);
    }
}

/// A core held up by a filesystem is asked less and less often.
#[gpui::test]
fn a_guest_check_that_fails_is_asked_again_ever_later(cx: &mut TestAppContext) {
    let (host, viewer, cx) = guest_viewer(cx);
    host.answer(cmd::READ_GUEST_TEXT_FILE, json!({ "text": "notes", "modified": "old" }));
    host.fail("test_file_modified", Some("The environment did not answer in time."));
    cx.update(|window, cx| viewer.update(cx, |v, cx| v.open("/home/agent/notes.txt".into(), None, window, cx)));
    let mut asked = Vec::new();
    for tick in 1..=127 {
        let before = host.calls_of("test_file_modified").len();
        after_a_check(cx);
        if host.calls_of("test_file_modified").len() > before {
            asked.push(tick);
        }
    }
    assert_eq!(asked, [1, 3, 7, 15, 31, 63, 95, 127], "twice as long each time, a minute at most");
    // One answer brings the usual pace back.
    host.fail("test_file_modified", None);
    host.answer("test_file_modified", json!("old"));
    for _ in 0..32 {
        after_a_check(cx);
    }
    let before = host.calls_of("test_file_modified").len();
    after_a_check(cx);
    assert_eq!(host.calls_of("test_file_modified").len(), before + 1);
    assert_eq!(stale(&viewer, cx), None);
}

/// Only Windows parts the folders of This PC at a backslash.
#[test]
fn a_file_is_named_by_the_rules_of_its_machine() {
    let here = crate::SessionPaths::ThisPc;
    assert_eq!(file_name(here, r"/work/a\b.md"), if cfg!(windows) { "b.md" } else { r"a\b.md" });
    assert_eq!(file_name(crate::SessionPaths::GuestLinux(1), r"/work/a\b.md"), r"a\b.md");
    assert_eq!(extension(here, "/work/.profile"), None);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn a_guest_file_shows_no_button_of_this_pc(cx: &mut TestAppContext) {
    let (host, viewer, cx) = guest_viewer(cx);
    host.answer(cmd::READ_GUEST_TEXT_FILE, json!({ "text": "# Read me" }));
    for (path, copy) in [("/home/agent/README.md", "viewer-copy-path"), ("/home/agent/logo.png", "viewer-error-copy")] {
        cx.update(|window, cx| viewer.update(cx, |v, cx| v.open(path.into(), None, window, cx)));
        cx.run_until_parked();
        for id in ["viewer-folder", "viewer-open-editor", "viewer-error-folder", "viewer-error-editor"] {
            assert!(cx.debug_bounds(id).is_none(), "{id} for {path}");
        }
        assert!(cx.debug_bounds(copy).is_some(), "{copy} for {path}");
        host.fail(cmd::READ_GUEST_TEXT_FILE, Some("not a text file"));
    }
}

#[gpui::test]
fn a_guest_file_reads_as_changed_by_its_answer_and_not_by_a_failed_check(cx: &mut TestAppContext) {
    let (host, viewer, cx) = guest_viewer(cx);
    let time = json!("2026-01-02T03:04:05Z");
    host.answer(cmd::READ_GUEST_TEXT_FILE, json!({ "text": "notes", "modified": time }));
    cx.update(|window, cx| viewer.update(cx, |v, cx| v.open("/home/agent/notes.txt".into(), None, window, cx)));
    host.answer("test_file_modified", time);
    after_a_check(cx);
    assert_eq!(stale(&viewer, cx), None);
    host.fail("test_file_modified", Some("The environment is still reading other files."));
    after_a_check(cx);
    assert_eq!(stale(&viewer, cx), None);
    host.fail("test_file_modified", None);
    host.answer("test_file_modified", serde_json::Value::Null);
    after_a_check(cx);
    after_a_check(cx);
    assert_eq!(stale(&viewer, cx), Some(Stale::Changed), "a file that went away");
}

#[gpui::test]
fn viewer_opening_keeps_focus_and_escape_and_close_restore_it(cx: &mut TestAppContext) {
    let scene = crate::demo::scenes().into_iter().find(|s| s.name == "viewer-source").unwrap();
    let (host, _, inbox) = scene.host();
    let models = cx.update(|cx| crate::start(host, inbox, ThemePref::Light, cx));
    let viewer = models.viewer.clone();
    let (root, cx) = cx.add_window_view(move |window, cx| LunaWindow::new(models, window, cx));
    cx.run_until_parked();
    let pane = root.read_with(cx, |root, cx| root.board.read(cx).terminal_in(0, cx).unwrap());
    let act = scene.window_act.unwrap();
    let previous = cx.update(|window, cx| {
        pane.update(cx, |pane, cx| pane.focus(window, cx));
        let previous = window.focused(cx).unwrap();
        root.update(cx, |root, cx| act(root, window, cx));
        assert!(previous.is_focused(window));
        previous
    });
    cx.run_until_parked();
    assert!(cx.update(|window, _| previous.is_focused(window)));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(viewer.read_with(cx, |v, _| v.opened().is_none()));
    assert!(cx.update(|window, _| previous.is_focused(window)));

    #[cfg(debug_assertions)]
    {
        cx.update(|window, cx| root.update(cx, |root, cx| act(root, window, cx)));
        cx.run_until_parked();
        let body = cx.debug_bounds("viewer-source").unwrap().center();
        cx.simulate_click(body, Modifiers::none());
        cx.run_until_parked();
        assert!(cx.update(|window, cx| viewer.read(cx).focus.contains_focused(window, cx)));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(viewer.read_with(cx, |v, _| v.opened().is_none()));
        assert!(cx.update(|window, _| previous.is_focused(window)));

        cx.update(|window, cx| root.update(cx, |root, cx| act(root, window, cx)));
        cx.run_until_parked();
        cx.simulate_click(body, Modifiers::none());
        cx.run_until_parked();
        let (home, workspace) = root.read_with(cx, |root, _| (root.models().home.clone(), root.models().workspace.clone()));
        workspace.update(cx, |state, cx| state.set_board(1, cx));
        cx.run_until_parked();
        assert!(cx.update(|window, _| !home.contains(&previous, window)));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.update(|window, _| home.is_focused(window)));
        cx.update(|window, cx| {
            workspace.update(cx, |state, cx| state.set_board(0, cx));
            pane.update(cx, |pane, cx| pane.focus(window, cx));
        });
        cx.run_until_parked();
    }

    cx.update(|window, cx| root.update(cx, |root, cx| act(root, window, cx)));
    cx.run_until_parked();
    #[cfg(debug_assertions)]
    {
        let close = cx.debug_bounds("viewer-close").unwrap().center();
        cx.simulate_click(close, Modifiers::none());
    }
    #[cfg(not(debug_assertions))]
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(viewer.read_with(cx, |v, _| v.opened().is_none()));
    assert!(cx.update(|window, _| previous.is_focused(window)));
}

#[gpui::test]
fn viewer_read_only_source_supports_select_copy_and_find(cx: &mut TestAppContext) {
    let host = FakeHost::new();
    let text = "first\n".repeat(79) + "repeat repeat\nlast";
    host.answer(cmd::READ_TEXT_FILE, json!({ "text": text }));
    let (_, inbox) = mailbox();
    let models = cx.update(|cx| crate::start(host, inbox, ThemePref::Light, cx));
    let viewer = models.viewer.clone();
    let (_, cx) = cx.add_window_view(move |window, cx| LunaWindow::new(models, window, cx));
    cx.update(|window, cx| viewer.update(cx, |v, cx| v.open(file("notes.md"), Some(80), window, cx)));
    cx.run_until_parked();
    cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
    let editor = viewer.read_with(cx, |v, _| v.view.as_ref().unwrap().read.as_ref().unwrap().as_ref().unwrap().editor.clone());
    editor.read_with(cx, |editor, _| {
        assert_eq!(editor.cursor_position().line, 79);
        assert!(editor.visible_row_range().is_some_and(|rows| rows.contains(&79)));
    });
    cx.update(|window, cx| editor.read(cx).focus_handle(cx).focus(window, cx));
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.dispatch_action(Box::new(gpui_component::input::SelectAll), cx);
        window.dispatch_action(Box::new(gpui_component::input::Copy), cx);
    });
    assert_eq!(cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text())).as_deref(), Some(text.as_str()));
    cx.simulate_input("blocked");
    assert_eq!(editor.read_with(cx, |editor, _| editor.value().to_string()), text);

    cx.update(|window, cx| {
        viewer.update(cx, |viewer, cx| {
            viewer.view.as_mut().unwrap().source = false;
            window.focus(&viewer.focus, cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes(&crate::keys::primary_chord("f"));
    cx.run_until_parked();
    assert!(editor.read_with(cx, |editor, _| editor.search_session().open));
    editor.update(cx, |editor, cx| {
        editor.set_search_query("repeat", true, cx);
        assert_eq!(editor.search_session().matcher.len(), 2);
        let first = editor.next_search_match(cx);
        let second = editor.next_search_match(cx);
        assert_ne!(first, second);
        assert_eq!(editor.previous_search_match(cx), first);
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn viewer_escape_restores_terminal_focus_after_each_body_switch(cx: &mut TestAppContext) {
    let scene = crate::demo::scenes().into_iter().find(|s| s.name == "viewer-markdown").unwrap();
    let (host, _, inbox) = scene.host();
    let models = cx.update(|cx| crate::start(host, inbox, ThemePref::Light, cx));
    let viewer = models.viewer.clone();
    let (root, cx) = cx.add_window_view(move |window, cx| LunaWindow::new(models, window, cx));
    cx.run_until_parked();
    let pane = root.read_with(cx, |root, cx| root.board.read(cx).terminal_in(0, cx).unwrap());
    for (line, body, choice) in [(None, "viewer-rendered", "viewer-mode-1"), (Some(1), "viewer-source", "viewer-mode-0")] {
        let terminal = cx.update(|window, cx| {
            pane.update(cx, |pane, cx| pane.focus(window, cx));
            let terminal = window.focused(cx).unwrap();
            viewer.update(cx, |v, cx| v.open(file("notes.md"), line, window, cx));
            terminal
        });
        cx.run_until_parked();
        let body = cx.debug_bounds(body).unwrap().center();
        cx.simulate_click(body, Modifiers::none());
        cx.run_until_parked();
        assert!(cx.update(|window, cx| viewer.read(cx).has_focus(window, cx)));
        let choice = cx.debug_bounds(choice).unwrap().center();
        cx.simulate_click(choice, Modifiers::none());
        cx.run_until_parked();
        assert!(cx.update(|window, cx| viewer.read(cx).focus.is_focused(window)));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(viewer.read_with(cx, |viewer, _| viewer.opened().is_none()));
        assert!(cx.update(|window, _| terminal.is_focused(window)));
    }
}

#[gpui::test]
fn viewer_find_leaves_terminal_and_frontmost_panel_shortcuts_alone(cx: &mut TestAppContext) {
    let scene = crate::demo::scenes().into_iter().find(|s| s.name == "viewer-markdown").unwrap();
    let (host, _, inbox) = scene.host();
    let models = cx.update(|cx| crate::start(host.clone(), inbox, ThemePref::Light, cx));
    let viewer = models.viewer.clone();
    let (root, cx) = cx.add_window_view(move |window, cx| LunaWindow::new(models, window, cx));
    cx.run_until_parked();
    let (pane, panels, dialogs) =
        root.read_with(cx, |root, cx| (root.board.read(cx).terminal_in(0, cx).unwrap(), root.panels.clone(), root.dialogs.clone()));
    cx.update(|window, cx| {
        pane.update(cx, |pane, cx| pane.focus(window, cx));
        viewer.update(cx, |v, cx| v.open(file("notes.md"), None, window, cx));
    });
    cx.run_until_parked();
    let chord = crate::keys::primary_chord("f");
    let writes = host.sends_of(cmd::WRITE_SESSION).len();
    cx.simulate_keystrokes(&chord);
    cx.run_until_parked();
    assert!(!viewer.read_with(cx, |viewer, _| viewer.view.as_ref().unwrap().source));
    if !cfg!(target_os = "macos") {
        assert_eq!(host.sends_of(cmd::WRITE_SESSION)[writes]["data"], "\x06");
    }
    cx.update(|window, cx| {
        panels.update(cx, |panels, cx| panels.open(crate::panels::Panel::Settings, window, cx));
        window.focus(&viewer.read(cx).focus.clone(), cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes(&chord);
    cx.run_until_parked();
    assert!(!viewer.read_with(cx, |viewer, _| viewer.view.as_ref().unwrap().source));
    let editor = viewer.read_with(cx, |viewer, _| viewer.view.as_ref().unwrap().read.as_ref().unwrap().as_ref().unwrap().editor.clone());
    cx.update(|window, cx| viewer.update(cx, |viewer, cx| viewer.set_source(true, window, cx)));
    cx.run_until_parked();
    cx.update(|window, cx| editor.read(cx).focus_handle(cx).focus(window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes(&chord);
    cx.run_until_parked();
    assert!(!editor.read_with(cx, |editor, _| editor.search_session().open));

    cx.update(|window, cx| {
        panels.update(cx, |panels, cx| panels.close(cx));
        dialogs.update(cx, |dialogs, cx| dialogs.open_new_chat(None, window, cx));
        editor.read(cx).focus_handle(cx).focus(window, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes(&chord);
    cx.run_until_parked();
    assert!(!editor.read_with(cx, |editor, _| editor.search_session().open));
}

#[gpui::test]
fn viewer_retains_the_snapshot_until_reload(cx: &mut TestAppContext) {
    let host = FakeHost::new();
    host.answer(cmd::READ_TEXT_FILE, json!({ "text": "before", "modified": "old" }));
    host.answer("test_file_modified", json!("new"));
    let (_, inbox) = mailbox();
    let models = cx.update(|cx| crate::start(host.clone(), inbox, ThemePref::Light, cx));
    let viewer = models.viewer.clone();
    let (_, cx) = cx.add_window_view(move |window, cx| LunaWindow::new(models, window, cx));
    cx.update(|window, cx| viewer.update(cx, |v, cx| v.open(file("notes.txt"), None, window, cx)));
    cx.run_until_parked();
    cx.executor().advance_clock(CHANGE_CHECK);
    cx.run_until_parked();
    assert_eq!(stale(&viewer, cx), Some(Stale::Changed));
    assert_eq!(host.calls_of("test_file_modified"), vec![serde_json::Value::Null]);
    assert_eq!(host.calls_of(cmd::READ_TEXT_FILE).len(), 1);
    host.answer(cmd::READ_TEXT_FILE, json!({ "text": "after", "modified": "new" }));
    cx.update(|window, cx| viewer.update(cx, |v, cx| v.reload(window, cx)));
    cx.run_until_parked();
    assert_eq!(stale(&viewer, cx), None);
    assert_eq!(host.calls_of(cmd::READ_TEXT_FILE).len(), 2);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn rendered_links_only_dispatch_left_clicks_and_rendering_fetches_no_images(cx: &mut TestAppContext) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let requests = Arc::new(AtomicUsize::new(0));
    let spy = requests.clone();
    cx.update(|cx| {
        cx.set_http_client(gpui::http_client::FakeHttpClient::create(move |_| {
            spy.fetch_add(1, Ordering::Relaxed);
            async { Ok(gpui::http_client::Response::builder().status(404).body(Default::default()).unwrap()) }
        }))
    });
    let host = FakeHost::new();
    let markdown = |link| {
        json!({ "text": format!(
            "[Link]({link})\n\nInline ![one](https://img.example/inline.png) image.\n\n![two](https://img.example/block.png)\n\n[![three](https://img.example/linked.png)](https://dest.example/)"),
        })
    };
    host.answer(cmd::READ_TEXT_FILE, markdown("https://example.test/no"));
    let (_, inbox) = mailbox();
    let models = cx.update(|cx| crate::start(host.clone(), inbox, ThemePref::Light, cx));
    let viewer = models.viewer.clone();
    let (_, cx) = cx.add_window_view(move |window, cx| LunaWindow::new(models, window, cx));
    cx.simulate_resize(gpui::size(gpui::px(640.), gpui::px(480.)));
    let home = viewer.read_with(cx, |viewer, _| viewer.home.clone());
    cx.update(|window, cx| window.focus(&home, cx));
    SUPPRESSED_IMAGES.with(|images| images.borrow_mut().clear());
    cx.update(|window, cx| viewer.update(cx, |v, cx| v.open(file("notes.md"), None, window, cx)));
    cx.run_until_parked();
    assert_eq!(host.calls_of(cmd::READ_TEXT_FILE).len(), 1);
    assert_eq!(requests.load(Ordering::Relaxed), 0);
    SUPPRESSED_IMAGES.with(|images| {
        for suffix in ["/inline.png", "/block.png", "/linked.png"] {
            assert!(images.borrow().iter().any(|url| url.ends_with(suffix)), "resolver missed {suffix}");
        }
    });
    let bounds = cx.debug_bounds("viewer-rendered").unwrap();
    let link = bounds.origin + gpui::point(u(26.), u(22.));
    cx.simulate_mouse_up(link, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(viewer.read_with(cx, |v, _| v.view.as_ref().unwrap().notice.is_none()));
    cx.simulate_click(link, Modifiers::none());
    cx.run_until_parked();
    assert!(viewer.read_with(cx, |v, _| v.view.as_ref().unwrap().notice.is_some()), "the rendered link showed its refusal");
    assert_eq!(cx.opened_url(), None);
    assert!(host.calls_of(cmd::OPEN_TEXT_FILE_FOLDER).is_empty());
    assert_eq!(host.calls_of(cmd::READ_TEXT_FILE).len(), 1);

    host.answer(cmd::READ_TEXT_FILE, markdown("./next.txt#ignored"));
    cx.update(|window, cx| viewer.update(cx, |v, cx| v.reload(window, cx)));
    cx.run_until_parked();
    cx.simulate_mouse_up(link, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(host.calls_of(cmd::READ_TEXT_FILE).len(), 2);
    cx.simulate_mouse_down(link, MouseButton::Middle, Modifiers::none());
    cx.simulate_mouse_up(link, MouseButton::Middle, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(host.calls_of(cmd::READ_TEXT_FILE).len(), 2);
    cx.simulate_mouse_down(link + gpui::point(u(100.), u(0.)), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(link, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(host.calls_of(cmd::READ_TEXT_FILE).len(), 2);
    host.answer(cmd::READ_TEXT_FILE, json!({ "text": "next" }));
    cx.simulate_click(link, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(host.calls_of(cmd::READ_TEXT_FILE).len(), 3);
    assert_eq!(host.calls_of(cmd::READ_TEXT_FILE)[2], json!({ "path": file("next.txt") }));
    assert_eq!(requests.load(Ordering::Relaxed), 0);
    assert_eq!(cx.opened_url(), None);
    assert!(cx.update(|window, cx| viewer.read(cx).focus.is_focused(window)));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(viewer.read_with(cx, |viewer, _| viewer.opened().is_none()));
    assert!(cx.update(|window, _| home.is_focused(window)));
}

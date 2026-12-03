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
fn editor_button_only_shows_when_configured_and_dispatches_only_on_click(cx: &mut TestAppContext) {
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
    assert!(cx.debug_bounds("viewer-open-editor").is_none());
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
    assert!(cx.debug_bounds("viewer-open-editor").is_none());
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
    assert_eq!(markdown_target("../notes.txt#title", &current).unwrap(), parent.to_str().unwrap());
    assert_eq!(markdown_target("#notes", &current).unwrap(), current);
    assert_eq!(markdown_target("./a/%2e%2e/notes.txt", &current).unwrap(), file("notes.txt"));
    let uri = if cfg!(windows) { "file:///C:/work/docs/../notes.txt#title" } else { "file:///work/docs/../notes.txt#title" };
    assert_eq!(markdown_target(uri, &current).unwrap(), file("notes.txt"));
    host.fail(cmd::READ_TEXT_FILE, Some("not a text file"));
    cx.update(|window, cx| viewer.update(cx, |v, cx| v.follow("./notes%20here.txt", window, cx)));
    cx.run_until_parked();
    let path = file("notes here.txt");
    viewer.read_with(cx, |v, _| assert_eq!(v.opened(), Some((path.as_str(), None, Some("not a text file")))));
    assert_eq!(host.calls_of(cmd::READ_TEXT_FILE)[1], json!({ "path": path }));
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
            workspace.update(cx, |state, cx| {
                state.set_board(0, cx);
                pane.update(cx, |pane, cx| pane.focus(window, cx));
            })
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
    assert!(viewer.read_with(cx, |v, _| v.view.as_ref().unwrap().changed));
    assert_eq!(host.calls_of("test_file_modified"), vec![serde_json::Value::Null]);
    assert_eq!(host.calls_of(cmd::READ_TEXT_FILE).len(), 1);
    host.answer(cmd::READ_TEXT_FILE, json!({ "text": "after", "modified": "new" }));
    cx.update(|window, cx| viewer.update(cx, |v, cx| v.reload(window, cx)));
    cx.run_until_parked();
    assert!(!viewer.read_with(cx, |v, _| v.view.as_ref().unwrap().changed));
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

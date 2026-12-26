//! Luna's native window, on GPUI: the page of the WebView window, in Rust.
//!
//! It knows the app only through its host (host.rs): the commands it calls and
//! the events it hears are the page's own, by name and shape. The host is
//! luna_lib (src/native.rs), which answers them from the same functions the
//! Tauri commands are; a fake one answers in the tests and the screenshots
//! (demo.rs). The state the host reports lives in GPUI entities (models.rs),
//! updated by one task that drains the inbox; views observe them, and frames
//! are drawn on demand, so an idle window draws nothing.

pub mod account_copy;
pub mod account_hooks;
mod accounts;
mod banner;
mod board;
mod carry;
mod chat_ids;
#[cfg(any(test, feature = "shots"))]
pub mod demo;
pub mod desktop;
pub mod diagnostics;
pub mod dialogs;
#[cfg(luna_test)]
mod drive;
pub mod dto;
mod environments;
mod font;
mod glow;
pub mod guest_attachment;
mod guest_folders;
pub mod guest_wire;
mod host;
pub mod identity;
mod import;
mod keys;
mod kit;
mod library;
pub mod line_diff;
mod models;
mod motion;
mod offscreen;
pub mod panels;
mod rename;
mod root;
mod scale;
mod selector;
mod settings;
pub mod settings_paste;
pub mod shared_hooks;
pub use settings::{DELEGATE_COMPACT_MAX, DELEGATE_COMPACT_MIN, DELEGATE_COMPACT_STEP, starts};
#[cfg(feature = "shots")]
mod shots;
mod sidebar;
pub mod state;
pub mod status;
mod term;
mod theme;
mod title_bar;
mod viewer;
pub mod workspace;

#[cfg(test)]
mod board_tests;
#[cfg(test)]
mod fit_tests;
#[cfg(test)]
mod tests;

pub use desktop::{Desktop, Request};
pub use dialogs::approval::approval_words;
pub use dto::ThemePref;
pub use environments::{ENVIRONMENT_CHANGED, held_by_work};
pub use host::{
    Answer, FILE_MAX, FileRead, Host, Inbox, Mailbox, OutputBudget, OutputCharge, OutputSink, SessionPaths, cmd, event, mailbox,
};
pub use import::{chat_list_size, import_lost, reads_old_prefs_again};
pub use kit::text::unsafe_text;
#[cfg(feature = "shots")]
pub use shots::{bench, load, run as shots};
pub use term::SessionSpec;
pub use term::paste::Provider;

use gpui::{
    App, AppContext, DisplayId, Entity, Size, Task, TitlebarOptions, Window, WindowBounds, WindowHandle, WindowOptions, point, px, size,
};
use gpui_component::Root;
use models::Models;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// How the window opens.
pub struct Options {
    /// Its title, for the taskbar and Alt+Tab.
    pub title: String,
    /// The theme the person chose last time.
    pub theme: ThemePref,
    /// Off every display, never activated, off the taskbar: the test build
    /// run in the background, out of the way of the person at the screen.
    pub background: bool,
    /// A file of lines the window acts on (drive.rs): the test build's
    /// `LUNA_TEST_DRIVE`, for a smoke run that may use no global input.
    #[cfg(luna_test)]
    pub drive_file: Option<std::path::PathBuf>,
    /// Called once the window is open, on its thread: what needs the window
    /// there starts here, so that a window that cannot open leaves nothing
    /// started behind it.
    pub on_open: Box<dyn FnOnce() + 'static>,
    /// Called once as the app quits after the window opened, on the window's
    /// thread, before the process goes: on macOS `run` never returns.
    pub on_quit: Box<dyn FnOnce() + 'static>,
}

/// The window's size the first time it opens.
const SIZE: Size<gpui::Pixels> = size(px(1280.), px(800.));
// 0.19's WebView window's minimum, so the window fits the screens it did.
const MIN_SIZE: Size<gpui::Pixels> = size(px(900.), px(600.));

/// Opens the window and runs it until it closes, which quits the app. Returns
/// once it has (on Windows and Linux; macOS ends the process instead), with
/// why when the window could not open at all: no usable GPU device, shaders
/// that do not compile. Neither `on_open` nor `on_quit` has run then.
pub fn run(host: Arc<dyn Host>, inbox: Inbox, options: Options) -> Result<(), String> {
    #[cfg(windows)]
    if options.background {
        gpui_platform_windows::set_unattended_windows(true);
    }
    let failed = Rc::new(RefCell::new(None));
    let failure = failed.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        diagnostics::start_ui();
        cx.set_reduce_motion(host.reduce_motion());
        let Options {
            title,
            theme,
            background,
            #[cfg(luna_test)]
            drive_file,
            on_open,
            on_quit,
        } = options;
        let opened = Rc::new(Cell::new(false));
        let (is_open, mut on_quit) = (opened.clone(), Some(on_quit));
        cx.on_app_quit(move |cx| {
            // The window's last place and state reach the host before its
            // quit waits for what it was given.
            workspace::flush(cx);
            desktop::flush_all(cx);
            if is_open.get()
                && let Some(f) = on_quit.take()
            {
                f();
            }
            async {}
        })
        .detach();
        // The window's close hides it to the tray (desktop.rs `on_close`);
        // without a tray it closes, which quits the app. The core runs on.
        cx.default_global::<desktop::Shown>().background = background;
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        // The models, without a word to the host yet: a window that cannot
        // open leaves nothing (the chat list's read and 0.19's import, the
        // update check) begun.
        let models = prepare(host, inbox, theme, cx);
        let (bounds, display) = if background {
            (WindowBounds::Windowed(offscreen::bounds(SIZE, cx)), None)
        } else {
            desktop::initial(&*models.host, SIZE, MIN_SIZE, cx)
        };
        let opening = open(&models, &title, bounds, display, background, cx);
        cx.spawn(async move |cx| {
            let made = opening.await;
            cx.update(|cx| match made {
                Ok((_window, _view)) => {
                    #[cfg(windows)]
                    watch_digits(&models, cx);
                    #[cfg(luna_test)]
                    if let Some(file) = drive_file {
                        drive::start(file, _window.into(), _view, cx);
                    }
                    opened.set(true);
                    begin(&models, cx);
                    on_open();
                }
                Err(e) => {
                    *failure.borrow_mut() = Some(format!("{e:#}"));
                    cx.quit();
                }
            });
        })
        .detach();
    });
    failed.take().map_or(Ok(()), Err)
}

/// Everything but the window, with what the models ask of the host begun at
/// once (`prepare`, then `begin`): for the tests, which have no window to
/// wait for.
#[cfg(test)]
pub(crate) fn start(host: Arc<dyn Host>, inbox: Inbox, theme: ThemePref, cx: &mut App) -> Models {
    let models = prepare(host, inbox, theme, cx);
    begin(&models, cx);
    models
}

/// Everything but the window: the font, gpui-component, the models and the
/// theme kept on them, and the inbox's pump. Nothing is asked of the host
/// yet (`begin`).
pub(crate) fn prepare(host: Arc<dyn Host>, inbox: Inbox, theme: ThemePref, cx: &mut App) -> Models {
    if let Err(e) = font::register(cx) {
        log::error!("the window's font did not load, text falls back to the system's: {e}");
    }
    gpui_component::init(cx);
    term::bind_keys(cx);
    keys::bind(cx);
    panels::bind_keys(cx);
    dialogs::bind_keys(cx);
    let models = Models::new(host, theme, root::is_dark(cx.window_appearance()), cx);
    let mut dark = models.shell.read(cx).dark();
    theme::apply_to_components(&models.shell.read(cx).palette(), cx);
    cx.observe(&models.shell, move |shell, cx| {
        // Only a change of light and dark: gpui-component's own refresh of
        // every window redraws the cached views too.
        let now = shell.read(cx).dark();
        if now != dark {
            dark = now;
            theme::apply_to_components(&shell.read(cx).palette(), cx);
        }
    })
    .detach();
    pump(models.clone(), inbox, cx);
    models
}

/// What the models ask of the host, once the window is open: the first look
/// at the core, the chat list (and 0.19's import), the accounts, the CLIs
/// and the update check.
pub(crate) fn begin(models: &Models, cx: &mut App) {
    models.ask_core_state(cx);
    models.workspace.update(cx, |w, cx| w.load(cx));
    models.status.update(cx, |s, cx| s.start(cx));
}

/// The most messages the window's thread takes from the inbox in one turn.
const BATCH: usize = 64;

/// The one task that drains the inbox, on the window's thread, until the
/// host's mailboxes are all gone: what is there in batches of `BATCH` at most,
/// each in one update, and after a full one it lets the rest of the thread's
/// work (input, frames) run before it takes the next.
fn pump(models: Models, mut inbox: Inbox, cx: &mut App) {
    cx.set_global(Targets(vec![("This PC".into(), models.clone())]));
    watch_target(&models, cx);
    cx.spawn(async move |cx| {
        while let Some(batch) = inbox.next_batch(BATCH).await {
            let full = batch.len() >= BATCH;
            cx.update(|cx| {
                for message in batch {
                    use diagnostics::Activity;
                    let activity = match &message {
                        host::Message::Event { name, .. } | host::Message::Scoped { name, .. } | host::Message::Local(_, name, _)
                            if name == event::CORE_STATE =>
                        {
                            Activity::CoreStateEvent
                        }
                        host::Message::Event { name, .. } | host::Message::Scoped { name, .. }
                            if matches!(name.as_str(), status::event::POWER_STATE | status::event::CLI_STATUS) =>
                        {
                            Activity::StatusEvent
                        }
                        host::Message::Request(_) => Activity::DesktopAction,
                        _ => Activity::HostEvent,
                    };
                    let _activity = diagnostics::doing(activity);
                    match message {
                        host::Message::Attachment(position, name, host) => {
                            if !host.attachment_current() || target_models(&host.binding().target, cx).is_some() {
                                continue;
                            }
                            if let identity::Target::Docker(id) = host.binding().target
                                && cx.try_global::<Registry>().is_some()
                            {
                                let ids = &mut cx.global_mut::<Registry>().0;
                                if !ids.contains(&id) {
                                    ids.push(id);
                                }
                            }
                            let guest = Models::with_shell(host, models.shell.clone(), models.home.clone(), cx);
                            let targets = &mut cx.global_mut::<Targets>().0;
                            targets.insert(position.clamp(1, targets.len()), (name, guest.clone()));
                            watch_target(&guest, cx);
                            dialogs::bind_guest(&guest, cx);
                            models.shell.update(cx, |_, cx| cx.notify());
                            begin(&guest, cx);
                        }
                        host::Message::Registry(ids) => {
                            cx.set_global(Registry(ids));
                            sync_boards(cx);
                        }
                        host::Message::Removed(target) => {
                            if let identity::Target::Docker(id) = &target
                                && cx.try_global::<Registry>().is_some()
                            {
                                cx.global_mut::<Registry>().0.retain(|env| env != id);
                            }
                            cx.global_mut::<Targets>().0.retain(|(_, m)| m.host.binding().target != target);
                            diagnostic_counts(cx);
                            models.shell.update(cx, |_, cx| cx.notify());
                            models.workspace.update(cx, |w, cx| {
                                if w.pending_open.as_ref().is_some_and(|place| place.target() == target) {
                                    w.pending_open = None;
                                }
                                if w.state.forget_target(&target) {
                                    w.changed(cx);
                                }
                                cx.notify();
                            });
                        }
                        host::Message::Local(target, name, payload) => {
                            if let Some(m) = target_models(&target, cx) {
                                models::on_event(&m, &name, payload, cx);
                                if name == event::CORE_STATE {
                                    panels::reconcile_accounts(&m, cx);
                                    m.status.update(cx, |status, cx| status.reconcile(cx));
                                    for pane in m.all_panes() {
                                        pane.update(cx, |p, cx| p.reconcile(cx));
                                    }
                                }
                            }
                        }
                        host::Message::Scoped { origin: Some(ref origin), .. } => {
                            if let Some(m) = target_models(&origin.target, cx) {
                                models::deliver(&m, message, cx);
                            }
                        }
                        _ => models::deliver(&models, message, cx),
                    }
                }
            });
            if full {
                YieldNow(false).await;
            }
        }
    })
    .detach();
}

/// Every board needs the other links' status and chat names, including
/// changes to This PC while an environment is in view.
pub(crate) struct TargetsChanged;
impl gpui::EventEmitter<TargetsChanged> for models::Shell {}

fn watch_target(models: &Models, cx: &mut App) {
    let shell = models.shell.clone();
    cx.observe(&models.core, move |_, cx| {
        diagnostic_counts(cx);
        shell.update(cx, |_, cx| cx.emit(TargetsChanged));
    })
    .detach();
    let shell = models.shell.clone();
    let mut loaded = false;
    cx.observe(&models.workspace, move |ws, cx| {
        diagnostic_counts(cx);
        if !loaded && ws.read(cx).loaded_yet() {
            loaded = true;
            sync_boards(cx);
        }
        shell.update(cx, |_, cx| cx.emit(TargetsChanged));
    })
    .detach();
}

fn diagnostic_counts(cx: &App) {
    let Some(targets) = cx.try_global::<Targets>() else { return };
    let (mut chats, mut working, mut environments) = (0, 0, 0);
    for (index, (_, models)) in targets.0.iter().enumerate() {
        let up = models.core.read(cx).link().state == dto::LinkState::Up;
        environments += usize::from(index != 0 && up);
        let workspace = models.workspace.read(cx);
        for chat in workspace.state.chats() {
            chats += 1;
            working += usize::from(up && workspace.shown_status(chat, cx) == state::Status::Working);
        }
    }
    diagnostics::counts(chats, working, environments);
}

/// Only a complete, authoritative registry can invalidate saved places
/// before the corresponding catalog has even had a chance to load.
struct Registry(Vec<identity::EnvironmentId>);
impl gpui::Global for Registry {}

fn sync_boards(cx: &mut App) {
    let targets = cx.global::<Targets>().0.clone();
    let Some(((_, native), guests)) = targets.split_first() else { return };
    let pending = native.workspace.update(cx, |w, cx| {
        if !w.loaded_yet() || w.frozen() {
            return None;
        }
        let mut changed = false;
        if let Some(registry) = cx.try_global::<Registry>() {
            changed |= w.state.retain_registered(&registry.0);
        }
        for (_, models) in guests {
            let identity::Target::Docker(id) = models.host.binding().target else { continue };
            if !models.host.attachment_current() || cx.try_global::<Registry>().is_some_and(|r| !r.0.contains(&id)) {
                continue;
            }
            let guest = models.workspace.read(cx);
            if guest.loaded_yet() {
                changed |= w.state.merge(&id, &guest.state);
            }
        }
        if changed {
            w.changed(cx);
        }
        w.pending_open.take()
    });
    // The catalog may still be loading. Its next read replays the same
    // place unless a newer click on any target has superseded it.
    if let Some(place) = pending
        && let Some(owner) = target_models(&place.target(), cx)
        && owner.host.attachment_current()
    {
        owner.workspace.update(cx, |ws, cx| ws.open_chat(place.id(), cx));
    }
}

/// One inbox and a common shell. Model entities, polls, output sinks and
/// outstanding calls stay with their own host on a mixed board.
pub(crate) struct Targets(pub Vec<(String, Models)>);
impl gpui::Global for Targets {}

/// Missing models for a saved place are a pending attachment, never
/// permission to launch a chat on the desktop.
pub(crate) fn focused_models(cx: &App) -> Option<Models> {
    let (_, native) = cx.try_global::<Targets>()?.0.first()?;
    match native.workspace.read(cx).state.focus_target() {
        None | Some(identity::Target::ThisPc) => Some(native.clone()),
        Some(target) => target_models(&target, cx),
    }
}

pub(crate) fn target_models(target: &identity::Target, cx: &App) -> Option<Models> {
    cx.try_global::<Targets>()?.0.iter().find(|(_, m)| m.host.binding().target == *target).map(|(_, m)| m.clone())
}

pub(crate) fn target_name<'a>(target: &identity::Target, cx: &'a App) -> Option<&'a str> {
    cx.try_global::<Targets>()?.0.iter().find(|(_, m)| m.host.binding().target == *target).map(|(name, _)| name.as_str())
}

pub(crate) fn target_text(target: &identity::Target, text: String, cx: &App) -> String {
    if cx.global::<Targets>().0.len() > 1 { format!("{} · {text}", target_name(target, cx).unwrap_or("Unavailable")) } else { text }
}

pub(crate) fn link_label(models: &Models, cx: &App) -> &'static str {
    match models.core.read(cx).link().state {
        dto::LinkState::Starting => "Connecting…",
        dto::LinkState::Up => "Connected",
        dto::LinkState::Stopped => "Stopped",
        dto::LinkState::Mismatch => "Core mismatch",
        _ => "Unavailable",
    }
}

/// A target header focuses a pane already on this board or an empty
/// pane for its first chat. Selecting a row opens the actual chat.
pub(crate) fn focus_target(models: Models, chat: Option<&str>, window: &mut Window, cx: &mut App) {
    if !models.host.attachment_current() {
        return;
    }
    if let Some(id) = chat {
        models.workspace.update(cx, |w, cx| w.open_chat(id, cx));
        return;
    }
    let target = models.host.binding().target;
    let owner = workspace::preferences(&models.workspace, cx);
    owner.update(cx, |w, cx| w.focus_target(target, cx));
    if !dialogs::showing(cx) {
        window.focus(&models.home, cx);
    }
}

#[cfg(windows)]
struct DigitWatch {
    _watch: gpui::Subscription,
}

#[cfg(windows)]
impl gpui::Global for DigitWatch {}

#[cfg(windows)]
fn watch_digits(models: &Models, cx: &mut App) {
    let watch = keys::digit_row(models.clone(), keys::key_is_down, keys::key_names, cx);
    cx.set_global(DigitWatch { _watch: watch });
}

/// Pending once, woken at once: the task goes to the back of the thread's
/// queue, behind what came in meanwhile.
pub(crate) struct YieldNow(pub(crate) bool);

impl Future for YieldNow {
    type Output = ();

    fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        if self.0 {
            return std::task::Poll::Ready(());
        }
        self.0 = true;
        cx.waker().wake_by_ref();
        std::task::Poll::Pending
    }
}

fn open(
    models: &Models,
    title: &str,
    bounds: WindowBounds,
    display: Option<DisplayId>,
    background: bool,
    cx: &mut App,
) -> Task<gpui::Result<(WindowHandle<Root>, Entity<root::LunaWindow>)>> {
    let options = WindowOptions {
        window_bounds: Some(bounds),
        // The display whose pixels `bounds` are in (desktop.rs `initial`).
        display_id: display,
        // The window draws its own title bar (title_bar.rs).
        titlebar: Some(TitlebarOptions {
            title: Some(title.to_owned().into()),
            appears_transparent: true,
            traffic_light_position: kit::native_controls().then(|| point(px(9.), px(7.))),
        }),
        app_owns_titlebar_drag: true,
        focus: !background,
        show: true,
        // gpui caps a window that is not active at 30 frames a second; one in
        // the background never is, and frames come on demand anyway.
        inactive_frame_interval: None,
        window_min_size: Some(MIN_SIZE),
        ..Default::default()
    };
    let models = models.clone();
    let root = Rc::new(RefCell::new(None));
    let made = root.clone();
    let window = cx.open_window(options, move |window: &mut Window, cx| {
        models.host.watch_motion(window);
        // The title bar shares its placement keeper with the native close
        // handler. A background window has no placement to keep.
        let keeper = (!background).then(|| desktop::Keeper::watch(models.host.clone(), window, cx));
        let view = cx.new(|cx| root::LunaWindow::new(models, window, cx));
        let bar = view.read(cx).title_bar.clone();
        bar.update(cx, |bar, _| bar.keeper = keeper);
        let weak = view.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            weak.upgrade().map(|view| view.read(cx).title_bar.clone()).is_none_or(|bar| bar.update(cx, |bar, cx| bar.close(window, cx)))
        });
        *made.borrow_mut() = Some(view.clone());
        cx.new(|cx| Root::new(view, window, cx))
    });
    cx.spawn(async move |_| {
        let window = window.await?;
        Ok((window, root.take().expect("the window's view was made")))
    })
}

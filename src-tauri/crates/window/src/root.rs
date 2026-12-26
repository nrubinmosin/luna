//! The window's root view: the title bar, the core banner, the notices
//! about the chat list's file and the import, the sidebar beside the
//! board, and the orphan line and the status bar at its foot, inside a
//! black 1 px frame, in
//! the one font. The title bar, the sidebar, the board and the status bar are cached views:
//! a frame drawn for one of them reuses the others as they were. The
//! window's own keys (keys.rs) are handled here, in its key context, and
//! its scale (scale.rs) is applied from here as it changes.

use crate::banner::Banner;
use crate::board::Board;
use crate::carry::{self, Carry};
use crate::dialogs::DialogLayer;
use crate::font::FAMILY;
use crate::identity::Target;
use crate::keys::{self, CONTEXT};
use crate::kit::face;
use crate::models::Models;
use crate::panels::PanelLayer;
use crate::scale::{self, u};
use crate::selector::Selector;
use crate::sidebar::Sidebar;
use crate::status::{self, OrphanLine, StatusBar};
use crate::title_bar::{self, TitleBar};
use crate::workspace::StateNotice;
use gpui::prelude::FluentBuilder;
use gpui::{
    AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, StyleRefinement, Styled, Subscription, Window, WindowAppearance, div, px,
};

pub struct LunaWindow {
    models: Models,
    primary: Models,
    pub(crate) title_bar: Entity<TitleBar>,
    pub(crate) banner: Entity<Banner>,
    pub(crate) sidebar: Entity<Sidebar>,
    pub(crate) board: Entity<Board>,
    /// A chat on its way to a pane under the mouse.
    pub(crate) carry: Entity<Carry>,
    pub(crate) orphans: Entity<OrphanLine>,
    pub(crate) status_bar: Entity<StatusBar>,
    /// The library, settings and accounts windows, over all of it.
    pub(crate) panels: Entity<PanelLayer>,
    /// The new-chat, delete, helpers and crash dialogs, over the panels.
    pub(crate) dialogs: Entity<DialogLayer>,
    _attachment: Vec<Subscription>,
    reported_notices: Vec<(usize, &'static str)>,
    /// A page of the kit's parts over all of it, for the `kit` shots.
    #[cfg(feature = "shots")]
    pub(crate) gallery: Option<crate::kit::gallery::Page>,
}

/// Dark, as GPUI names the system's appearances.
pub fn is_dark(appearance: WindowAppearance) -> bool {
    matches!(appearance, WindowAppearance::Dark | WindowAppearance::VibrantDark)
}

impl LunaWindow {
    pub fn new(models: Models, window: &mut Window, cx: &mut Context<Self>) -> LunaWindow {
        let dialogs = cx.new(|cx| DialogLayer::new(models.clone(), window, cx));
        let mut attachment = vec![
            cx.observe(&models.shell, |_, _, cx| cx.notify()),
            cx.subscribe(&models.shell, |this, _, _: &crate::TargetsChanged, cx| this.follow_focus(cx)),
            cx.observe(&models.workspace, |this, _, cx| this.follow_focus(cx)),
        ];
        if dialogs.read(cx).shown().is_none() {
            window.focus(&models.home, cx);
        }
        // "system" follows the window's appearance, which follows the
        // system's light or dark mode.
        let shell = models.shell.clone();
        shell.update(cx, |s, cx| s.set_system_dark(is_dark(window.appearance()), cx));
        attachment.push(cx.observe_window_appearance(window, move |_, window, cx| {
            let dark = is_dark(window.appearance());
            shell.update(cx, |s, cx| s.set_system_dark(dark, cx));
        }));
        // The scale follows the choice, the window's size (`scale::fitted`),
        // and the system's text size, read again as the window is activated:
        // the moment a change made in the system's settings has most likely
        // just happened.
        scale::read_system();
        attachment.push(
            cx.observe_in(&crate::workspace::preferences(&models.workspace, cx), window, |this, _, window, cx| this.rescale(window, cx)),
        );
        attachment.push(cx.observe_window_bounds(window, |this, window, cx| this.rescale(window, cx)));
        let shell = models.shell.clone();
        attachment.push(cx.observe_window_activation(window, move |this, window, cx| {
            let active = window.is_window_active();
            shell.update(cx, |s, cx| s.set_active(active, cx));
            if active {
                scale::read_system();
                this.rescale(window, cx);
            } else {
                crate::diagnostics::keys::unfocused();
                crate::library::signal::backgrounded(cx);
                // The button may come up where the window does not hear of it.
                this.carry.update(cx, |c, cx| c.call_off(window, cx));
            }
        }));
        let carry = cx.new(|_| Carry::default());
        let mut this = LunaWindow {
            primary: models.clone(),
            title_bar: cx.new(|cx| TitleBar::new(models.clone(), cx)),
            banner: cx.new(|cx| Banner::new(models.clone(), cx)),
            sidebar: cx.new(|cx| Sidebar::new(models.clone(), carry.clone(), cx)),
            board: cx.new(|cx| Board::new(models.clone(), carry.clone(), window, cx)),
            carry,
            orphans: cx.new(|cx| OrphanLine::new(models.clone(), cx)),
            status_bar: cx.new(|cx| StatusBar::new(models.clone(), cx)),
            panels: cx.new(|cx| PanelLayer::new(models.clone(), cx)),
            dialogs,
            models,
            _attachment: attachment,
            reported_notices: Vec::new(),
            #[cfg(feature = "shots")]
            gallery: None,
        };
        this._attachment.push(cx.on_focus_lost(window, Self::keyboard_lost));
        crate::library::signal::watch(&this.models, cx);
        this.follow_focus(cx);
        this.rescale(window, cx);
        this
    }

    /// `chat` on its way over pane `pane`, as the mouse takes it there.
    #[cfg(any(test, feature = "shots"))]
    pub(crate) fn demo_carry(&self, chat: &str, pane: usize, _: &mut Window, cx: &mut Context<Self>) {
        let state = &self.primary.workspace.read(cx).state;
        let on = (state.board, state.layout());
        self.carry.update(cx, |c, cx| c.demo(chat.into(), pane, on, cx));
    }

    #[cfg(any(test, luna_test))]
    pub(crate) fn target(&self) -> Target {
        self.models.host.binding().target
    }

    /// Only the surrounding controls follow the focused pane. The board,
    /// its terminals, open dialogs and panels retain their own models.
    fn follow_focus(&mut self, cx: &mut Context<Self>) {
        let Some(models) = crate::focused_models(cx) else {
            cx.notify();
            return;
        };
        if models.workspace != self.models.workspace {
            self.dialogs.update(cx, |layer, cx| layer.focus_target(models.clone(), cx));
            self.panels.update(cx, |layer, _| layer.focus_target(models.clone()));
            self.banner = cx.new(|cx| Banner::new(models.clone(), cx));
            self.orphans = cx.new(|cx| OrphanLine::new(models.clone(), cx));
            self.status_bar = cx.new(|cx| StatusBar::new(models.clone(), cx));
            self.models = models;
        }
        cx.notify();
    }

    /// What had the keyboard is no longer drawn: a panel closed, whichever way,
    /// or a window inside one (the sign-in terminal, a folder picker). gpui
    /// would send every key from the window's root, above its key context,
    /// and none of its keys would work. It goes to what is up, else to the
    /// terminal of the board's active pane, as a dialog's close sends it. Once
    /// the frame that lost it is drawn: gpui tells of it from inside that
    /// draw, where a `notify` is dropped and the board would not hear.
    fn keyboard_lost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lost = window.focused(cx);
        cx.defer_in(window, move |this, window, cx| {
            if window.focused(cx) != lost {
                return;
            }
            let up = this.dialogs.read(cx).keyboard().or_else(|| crate::panels::keyboard(None, window, cx));
            if let Some(up) = up {
                window.focus(&up, cx);
                return;
            }
            window.focus(&this.models.home, cx);
            this.models.workspace.update(cx, |w, cx| {
                w.focus_home(cx);
                cx.notify();
            });
        });
    }

    /// The window at the scale chosen times the system's text size, as far
    /// as its size has room for (`scale::fitted`).
    fn rescale(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pct = crate::workspace::preferences(&self.models.workspace, cx).read(cx).state.ui_scale;
        let size = window.viewport_size();
        let wanted = scale::of(pct, scale::system());
        scale::apply(scale::fitted(wanted, (f32::from(size.width), f32::from(size.height))), window, cx);
    }

    /// Ctrl+= / Ctrl+- (a step, `Some(up)`) and Ctrl+0 (`None`, 100%).
    fn zoom(&mut self, step: Option<bool>, cx: &mut Context<Self>) {
        crate::workspace::preferences(&self.models.workspace, cx).update(cx, |w, cx| {
            let pct = match step {
                Some(up) => scale::step(w.state.ui_scale, up),
                None => scale::DEFAULT,
            };
            w.set_ui_scale(pct, cx);
        });
    }

    /// Alt+digit: a key that means nothing here goes on to the terminal.
    fn peek(&mut self, n: usize, cx: &mut Context<Self>) {
        if !self.primary.workspace.update(cx, |w, cx| w.peek_pane(n, cx)) {
            cx.propagate();
        }
    }

    #[cfg(any(test, luna_test))]
    pub(crate) fn models(&self) -> &Models {
        &self.models
    }

    #[cfg(any(test, feature = "shots"))]
    pub(crate) fn demo_file(&self, path: String, line: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        self.models.viewer.update(cx, |viewer, cx| viewer.open(path, line, window, cx));
    }

    #[cfg(any(test, feature = "shots"))]
    pub(crate) fn demo_viewer_changed(&self, link_lost: bool, cx: &mut Context<Self>) {
        self.models.viewer.update(cx, |viewer, cx| viewer.demo_changed(link_lost, cx));
    }

    fn layout(&mut self, n: usize, cx: &mut Context<Self>) {
        self.primary.workspace.update(cx, |w, cx| w.set_layout(n, cx));
    }

    /// Ctrl+digit: a key that means nothing here goes on to the terminal.
    fn digit(&mut self, n: usize, cx: &mut Context<Self>) {
        if !self.primary.workspace.update(cx, |w, cx| w.digit(n, cx)) {
            cx.propagate();
        }
    }

    /// Esc: a menu, then a name being edited, then what is up over the
    /// board while its terminal has not been given the keyboard (a click or
    /// a key typed in it, board.rs); otherwise the terminal has it: Esc is
    /// how a CLI is interrupted or a prompt turned down. `force` is
    /// Shift+Esc, which closes the peek whoever has the keyboard.
    fn escape(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.status_bar.update(cx, |s, cx| s.close_panel(cx))
            || self.board.update(cx, |b, cx| b.escape(window, cx))
            || self.sidebar.update(cx, |s, cx| s.cancel_rename(window, cx))
        {
            return;
        }
        // A panel up while the window has the keyboard (a click on the title
        // bar takes it there): Esc is still the panel's.
        if self.panels.read(cx).shown().is_some() {
            self.panels.update(cx, |l, cx| l.ask_close(window, cx));
            return;
        }
        if self.models.viewer.update(cx, |v, cx| v.close(window, cx)) {
            return;
        }
        let terminal = self.board.read(cx).terminal_has_keyboard(window, cx);
        if (force || !terminal) && self.primary.workspace.update(cx, |w, cx| w.close_peek(cx)) {
            return;
        }
        cx.propagate();
    }

    /// Esc, before whatever has the keyboard takes it (a panel's or a
    /// dialog's Close, the window's own): close an open menu first.
    fn menu_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.title_bar.update(cx, |t, cx| t.close_menu(cx)) || self.sidebar.update(cx, |s, cx| s.close_menu(window, cx)) {
            cx.stop_propagation();
        }
    }

    fn overlay_open(&self, cx: &gpui::App) -> bool {
        overlaid(&self.panels, &self.dialogs, cx)
    }

    fn seam(&mut self, quick: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(models) = crate::focused_models(cx) else { return };
        let seams = models.workspace.read(cx).seams.clone();
        match if quick { seams.quick_chat } else { seams.new_chat } {
            Some(seam) => seam(window, cx),
            None if quick => log::warn!("quick chat: not in this build yet"),
            None => log::warn!("new chat: the new-chat dialog is not in this build yet"),
        }
    }
}

/// Whether a panel or a dialog is up, over all of the board.
fn overlaid(panels: &Entity<PanelLayer>, dialogs: &Entity<DialogLayer>, cx: &gpui::App) -> bool {
    panels.read(cx).shown().is_some() || dialogs.read(cx).open.is_some()
}

impl Render for LunaWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(feature = "shots")]
        crate::term::bench::frames::frame();
        let _activity = crate::diagnostics::doing(crate::diagnostics::Activity::RenderWindow);
        let p = self.models.shell.read(cx).palette();
        let ws = self.models.workspace.read(cx);
        let targets = &cx.global::<crate::Targets>().0;
        let side = self.sidebar.read(cx).reserved_width(ws.boards(cx).sidebar.pinned);
        // Laid out at these sizes rather than measured: a cached view needs
        // a definite size.
        let bar = StyleRefinement::default().w_full().h(title_bar::height()).flex_none();
        let sidebar = StyleRefinement::default().w(u(side)).h_full().flex_none();
        let board = StyleRefinement::default().h_full().flex_1().min_w_0();
        let status = StyleRefinement::default().w_full().h(status::height()).flex_none();
        let controls = &self.title_bar.read(cx).controls;
        let mut notices = Vec::new();
        let mut reported = Vec::new();
        for (index, (_, models)) in targets.iter().enumerate() {
            for mut n in models.workspace.read(cx).notices() {
                if matches!(n.key, "quit" | "read" | "save" | "kept" | "aside" | "gpu" | "selectors") {
                    if !self.reported_notices.contains(&(index, n.key)) {
                        crate::diagnostics::report("error-notice", n.key, 1);
                    }
                    reported.push((index, n.key));
                }
                n.text = crate::target_text(&models.host.binding().target, n.text, cx);
                notices.push(notice(&p, models, n, crate::kit::tips_on(window)));
            }
        }
        self.reported_notices = reported;
        let unavailable = crate::focused_models(cx).is_none();
        let checking_target = unavailable
            && self.primary.host.offers_environments()
            && self.primary.workspace.read(cx).state.focus_target().is_some_and(|target| {
                matches!(target, Target::Docker(id) if cx.try_global::<crate::Registry>().is_none_or(|registry| registry.0.contains(&id)))
            });
        // The board's shade falls on the orphan line, or on the status bar
        // where there is none.
        let shaded = self.models.status.read(cx).orphans().is_empty();
        // GPUI paints a div's border after its children. Finish the frame
        // together with the main content, then paint overlays above both.
        let body = div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(p.ground)
            .border(title_bar::FRAME)
            .border_color(p.raise)
            .child(self.title_bar.clone().cached(bar))
            // Uncached: the bar's control areas, in every frame (title_bar.rs).
            .child(title_bar::ControlAreas(controls.clone()))
            .child(self.banner.clone())
            .when(unavailable, |body| {
                body.child(
                    div()
                        .id("target-unavailable")
                        .selector(|| "target-unavailable".into())
                        .px(u(6.))
                        .py(u(3.))
                        .bg(crate::kit::bar(if checking_target { p.info } else { p.attention }))
                        .text_color(p.on_status)
                        .child(if checking_target {
                            "Checking the focused environment…"
                        } else {
                            "Focused environment unavailable. Select a connected pane to use New chat or Accounts."
                        }),
                )
            })
            .children(notices)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    // Paint the sidebar above the board while keeping it on the left.
                    .flex_row_reverse()
                    .child(
                        div()
                            .relative()
                            .flex()
                            .h_full()
                            .flex_1()
                            .min_w_0()
                            .child(self.board.clone().cached(board))
                            .child(self.models.viewer.clone()),
                    )
                    .child(self.sidebar.clone().cached(sidebar)),
            )
            .child(div().relative().w_full().flex_none().child(self.orphans.clone()).child(crate::kit::board_shade(&p, side)))
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex_none()
                    .bg(crate::kit::head(&p))
                    .children(shaded.then(|| crate::kit::board_shade(&p, side)))
                    .child(self.status_bar.clone().cached(status)),
            );
        let overlays =
            div().absolute().top(px(1.)).left(px(1.)).right(px(1.)).bottom(px(1.)).child(self.panels.clone()).child(self.dialogs.clone());
        #[cfg(feature = "shots")]
        let overlays = overlays.children(self.gallery.map(|page| crate::kit::gallery::gallery(&p, page, window, cx)));
        let (panels, dialogs) = (self.panels.clone(), self.dialogs.clone());
        let blocked = move |cx: &gpui::App| overlaid(&panels, &dialogs, cx);
        let follow = carry::follow(&self.carry, &self.primary, blocked, window, cx);
        div()
            .id("luna-window")
            .key_context(CONTEXT)
            .track_focus(&self.models.home)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if this.models.home.is_focused(window) {
                    crate::kit::tab_controls(event, window, cx);
                }
            }))
            .on_modifiers_changed(cx.listener(|_, _, window, cx| {
                let panes = cx.global::<crate::Targets>().0.iter().flat_map(|(_, m)| m.all_panes()).collect::<Vec<_>>();
                for pane in panes {
                    pane.update(cx, |pane, cx| pane.link_pointer_changed(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &keys::NewChat, window, cx| this.seam(false, window, cx)))
            .on_action(cx.listener(|this, _: &keys::QuickChat, window, cx| this.seam(true, window, cx)))
            .on_action(cx.listener(|this, _: &keys::Layout1, _, cx| this.layout(1, cx)))
            .on_action(cx.listener(|this, _: &keys::Layout2, _, cx| this.layout(2, cx)))
            .on_action(cx.listener(|this, _: &keys::Layout3, _, cx| this.layout(3, cx)))
            .on_action(cx.listener(|this, _: &keys::Layout4, _, cx| this.layout(4, cx)))
            .on_action(cx.listener(|this, _: &keys::Pane1, _, cx| this.digit(1, cx)))
            .on_action(cx.listener(|this, _: &keys::Pane2, _, cx| this.digit(2, cx)))
            .on_action(cx.listener(|this, _: &keys::Pane3, _, cx| this.digit(3, cx)))
            .on_action(cx.listener(|this, _: &keys::Pane4, _, cx| this.digit(4, cx)))
            .on_action(cx.listener(|this, _: &keys::Peek1, _, cx| this.peek(1, cx)))
            .on_action(cx.listener(|this, _: &keys::Peek2, _, cx| this.peek(2, cx)))
            .on_action(cx.listener(|this, _: &keys::Peek3, _, cx| this.peek(3, cx)))
            .on_action(cx.listener(|this, _: &keys::Peek4, _, cx| this.peek(4, cx)))
            .on_action(cx.listener(|this, _: &keys::ZoomIn, _, cx| this.zoom(Some(true), cx)))
            .on_action(cx.listener(|this, _: &keys::ZoomOut, _, cx| this.zoom(Some(false), cx)))
            .on_action(cx.listener(|this, _: &keys::ZoomReset, _, cx| this.zoom(None, cx)))
            .on_action(cx.listener(|this, _: &keys::NextWaiting, _, cx| this.models.workspace.update(cx, |w, cx| w.next_waiting(cx))))
            .on_action(cx.listener(|this, _: &keys::NextBoard, _, cx| this.primary.workspace.update(cx, |w, cx| w.next_board(cx))))
            .on_action(cx.listener(|this, _: &keys::FocusPaneControls, window, cx| {
                if this.panels.read(cx).shown().is_none() && this.dialogs.read(cx).shown().is_none() {
                    window.focus_next(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &keys::FocusChatList, window, cx| {
                if this.overlay_open(cx) {
                    cx.propagate();
                    return;
                }
                this.sidebar.update(cx, |s, cx| s.focus_list(window, cx));
            }))
            .capture_action(cx.listener(|this, _: &keys::ClosePeek, window, cx| this.menu_first(window, cx)))
            .capture_action(cx.listener(|this, _: &crate::panels::Close, window, cx| this.menu_first(window, cx)))
            .capture_action(cx.listener(|this, _: &crate::dialogs::Close, window, cx| this.menu_first(window, cx)))
            .capture_action(cx.listener(|this, _: &gpui_component::input::Search, window, cx| {
                if this.overlay_open(cx) && this.models.viewer.read(cx).has_focus(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &keys::ClosePeek, window, cx| this.escape(false, window, cx)))
            .on_action(cx.listener(|this, _: &keys::ForceClosePeek, window, cx| this.escape(true, window, cx)))
            .on_action(cx.listener(|this, _: &keys::FindFile, window, cx| {
                if this.overlay_open(cx) || !this.models.viewer.update(cx, |viewer, cx| viewer.find(window, cx)) {
                    cx.propagate();
                }
            }))
            .size_full()
            .relative()
            .font_family(FAMILY)
            .text_size(scale::text())
            .text_color(p.text)
            .child(body)
            .child(overlays)
            // Last: the last asked of a move or a release (carry.rs).
            .child(follow)
    }
}

/// One notice's line: its words, and Retry, OK, Quit anyway and its own
/// choices where it offers them.
fn notice(p: &crate::theme::Palette, models: &Models, n: StateNotice, tips: bool) -> gpui::Stateful<gpui::Div> {
    use crate::kit::Tipped;
    let paths = models.host.session_paths();
    let shown = paths.display_message(&n.text).into_owned();
    let key = n.key;
    let id = match models.host.binding().target {
        Target::ThisPc => format!("{key}-notice"),
        Target::Docker(id) => format!("{}-{key}-notice", id.as_str()),
    };
    let action = |what: &'static str, label: &'static str| {
        let ws = models.workspace.clone();
        let button = format!("{id}-{what}");
        div()
            .id(SharedString::from(button.clone()))
            .selector(move || button.clone())
            .on_click(move |_, _, cx| {
                ws.update(cx, |w, cx| match what {
                    "retry" => w.retry(key, cx),
                    "quit" => w.quit_anyway(cx),
                    "ok" => w.dismiss(key, cx),
                    choice => w.choose(key, choice, cx),
                });
            })
            .child(face(p, label))
    };
    div()
        .id(SharedString::from(id.clone()))
        .selector({
            let id = id.clone();
            move || id.clone()
        })
        .flex()
        .flex_none()
        .items_center()
        .gap(u(8.))
        .px(u(6.))
        .py(u(3.))
        .bg(crate::kit::bar(p.attention))
        .text_color(p.on_status)
        .tip(tips && shown != n.text, p, vec![paths.full_display(&n.text).into_owned().into()])
        .child(div().flex_1().min_w_0().font_weight(FontWeight::BOLD).child(shown))
        .children(n.retry.then(|| action("retry", "Retry")))
        .children(n.ok.then(|| action("ok", "OK")))
        .children(n.quit_anyway.then(|| action("quit", "Quit anyway")))
        .children(n.choices.iter().map(|&(what, label)| action(what, label)))
}

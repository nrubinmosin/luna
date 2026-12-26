//! The board: the panes of the board on screen in its layout, each with its
//! chat's title bar and terminal, and the peek, a chat held up full size over
//! the board (src/features/panes/PaneGrid.tsx and Pane.tsx).
//!
//! - Layouts: one pane; two side by side; one left and two stacked right;
//!   two columns of two. Each divider drags (`Held`, `follow`), and is drawn
//!   held to a share that leaves either pane room; where it is let go is
//!   kept per layout of the board (state.rs `Splits`). While one is dragged
//!   the panes follow it, their PTYs are told their size at most every
//!   `HELD_GAP` (term/io.rs), and the state is written once, as it is let
//!   go. Another board or layout under a drag ends it, keeping nothing.
//! - A pane's title bar: the chat's state, name, helpers and metadata pills.
//!   Its menu holds the details that do not fit, the session ID and chat actions.
//!   Carried onto another pane with the mouse, the two swap (carry.rs).
//! - The peek: a chat not on the board comes up over it, with To board, Put
//!   in pane N and Close; a pane of the board held up says Back. It opens
//!   with the keyboard on its frame, where Esc closes it (root.rs); a click
//!   in its terminal, or a key typed, gives the terminal the keyboard, and
//!   Esc is the CLI's from then on. Shift+Esc closes it always.
//! - Each chat's terminal (term/) is made the first time it is shown and
//!   kept while it is, and for the `WARM` chats shown last, so going back to
//!   one reattaches nothing. One whose session ended starts it anew when
//!   shown again, and takes the keyboard where the old one had it. In a new
//!   core only the shown ones start again: the warm ones are let go, as the
//!   page's were. A chat whose account is not known yet says why it waits.

pub(crate) mod header;

use crate::carry::Carry;
use crate::kit::{R_CARD, card_shadow, face, tips_on};
use crate::models::{Models, NewEpoch};
use crate::rename::Renaming;
use crate::scale::u;
use crate::selector::Selector;
use crate::state::{Peek, SPLIT_MAX, SPLIT_MIN, Split, Splits, WindowState};
use crate::term::TermPane;
use crate::theme::Palette;
use crate::workspace::Workspace;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Bounds, Context, CursorStyle, DispatchPhase, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point,
    Render, ScrollHandle, SharedString, Size, StatefulInteractiveElement, Styled, Window, canvas, div, px, relative,
};
use header::{FolderKey, Lookup};

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

pub(crate) const PEEK_FRAME_CONTEXT: &str = "LunaPeekFrame";

/// How many terminals stay alive with no pane showing them.
const WARM: usize = 3;

/// The window's width from which the peek's strip has room for its hint.
const HINT_FROM: f32 = 900.;

/// The divider between panes, as thick as the gap it stands in.
const DIVIDER: f32 = 4.;

/// The least a divider leaves the pane on either side of it, where the row
/// or column has room for two: the title bar's controls across, the bar and
/// a few lines down. Held to as the board is laid out, so a window made
/// smaller narrows the wider pane first; the share kept stays as it was.
const MIN_PANE_W: f32 = 160.;
const MIN_PANE_H: f32 = 120.;

/// The span a divider splits (the board's inner width for `Split::Col`, its
/// height for the others: every column is as high as the board) and the
/// least either side keeps of it.
fn span_of(split: Split, inner: Size<Pixels>) -> (Pixels, f32) {
    if split == Split::Col { (inner.width, MIN_PANE_W) } else { (inner.height, MIN_PANE_H) }
}

/// `share` held so that either side keeps `least` of `span` less the
/// divider, where there is room for both; else even at most.
fn held_to(share: f32, span: Pixels, least: f32) -> f32 {
    let room = span - u(DIVIDER);
    if room <= px(0.) {
        return share;
    }
    let floor = (u(least) / room).min(0.5);
    share.clamp(floor, 1. - floor)
}

/// A divider held down: the board, layout and divider it was pressed on,
/// where the pointer was then and the share drawn then, and the share it
/// gives now. Not gpui's drag, which starts only in the bubble phase of the
/// move that crosses its threshold, so a press, one move and the release
/// would move nothing: the window's own listeners (`follow`) take every
/// move and the release from the press on, wherever the pointer is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Held {
    board: usize,
    layout: usize,
    split: Split,
    from: Point<Pixels>,
    from_share: f32,
    share: f32,
    moved: bool,
}

/// Where a pane's menu is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAt {
    Pane(usize),
    /// The chat up over the board with no pane.
    Peek,
}

use crate::state::Place;

pub struct Board {
    models: Models,
    carry: Entity<Carry>,
    /// Each chat's terminal, by chat id.
    terms: HashMap<Place, Entity<TermPane>>,
    /// Chats shown, the latest last.
    recent: Vec<Place>,
    shown_last: HashSet<Place>,
    pub(crate) menu: Option<MenuAt>,
    menu_return: Option<FocusHandle>,
    menu_first: FocusHandle,
    menu_scroll: ScrollHandle,
    pub(crate) renaming: Option<Renaming>,
    pub(crate) renders: usize,
    /// The peek's frame, where the keyboard is while the peek is up and its
    /// terminal has not been given it.
    pub(crate) peek_focus: FocusHandle,
    /// The peek as last seen: one that is new takes the keyboard.
    peek_seen: Option<Peek>,
    /// The divider being dragged; the state takes its share as it is let go.
    pub(crate) held: Option<Held>,
    /// The board's panes' area as last laid out (`span_of`), what a drag
    /// moves through and the least a pane keeps is held to.
    inner: Rc<Cell<Option<Size<Pixels>>>>,
    /// Whether this draw offers tooltips (kit `tips_on`).
    tips: bool,
    repositories: HashMap<FolderKey, Lookup>,
    /// Where the bar whose menu is open was last laid out, in the window,
    /// and the window's height then: the menu opens above it where it does
    /// not fit below and there is more room above.
    menu_bar: Rc<Cell<Option<(Bounds<Pixels>, Pixels)>>>,
}

impl Board {
    pub fn new(models: Models, carry: Entity<Carry>, window: &mut Window, cx: &mut Context<Self>) -> Board {
        cx.observe(&carry, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&models.shell, |_, _, _: &crate::TargetsChanged, cx| {
            if cx.global::<crate::Targets>().0.len() > 1 {
                cx.notify();
            }
        })
        .detach();
        cx.observe(&models.shell, |_, _, cx| cx.notify()).detach();
        cx.observe_in(&models.workspace, window, |this: &mut Board, ws, window, cx| {
            // The terminals first: one made anew (its session ended) is the
            // one the keyboard goes to.
            let state = ws.read(cx).state.clone();
            let dropped = this.sync(&state, cx);
            this.drop_stale_hold(state.board, state.layout());
            let request = ws.update(cx, |w, _| w.focus_request.take());
            // A late catalog can move the same peek to another pane.
            // Keep its keyboard, including a CLI already taking input.
            let peek = state.peeked_chat().cloned().map(Peek::Chat).or_else(|| state.peek.clone());
            let opened = peek.is_some() && peek != this.peek_seen;
            this.peek_seen = peek;
            if crate::dialogs::showing(cx) {
                cx.notify();
                return;
            }
            if opened {
                window.focus(&this.peek_focus, cx);
            } else if let Some(id) = request.filter(|id| state.home_chat() == Some(id)) {
                this.focus_chat(&id, window, cx);
            }
            this.keep_keyboard(&dropped, window, cx);
            cx.notify();
        })
        .detach();
        cx.subscribe(&models.core, |this: &mut Board, _, _: &NewEpoch, cx| this.drop_hidden(cx)).detach();
        // The peek's hint says who has Esc: drawn again as that changes.
        let peek_focus = cx.focus_handle();
        cx.on_focus(&peek_focus, window, |_, _, cx| cx.notify()).detach();
        cx.on_blur(&peek_focus, window, |_, _, cx| cx.notify()).detach();
        Board {
            peek_focus,
            models,
            carry,
            terms: HashMap::new(),
            recent: Vec::new(),
            shown_last: HashSet::new(),
            menu: None,
            menu_return: None,
            menu_first: cx.focus_handle().tab_stop(true),
            menu_scroll: ScrollHandle::new(),
            renaming: None,
            renders: 0,
            peek_seen: None,
            held: None,
            inner: Rc::default(),
            tips: true,
            repositories: HashMap::new(),
            menu_bar: Rc::default(),
        }
    }

    fn owner(&self, place: &Place, cx: &App) -> Option<Models> {
        match place {
            Place::Local(_) => Some(self.models.clone()),
            Place::Guest { .. } => crate::target_models(&place.target(), cx),
        }
    }

    /// A new core: the terminals not shown are let go, not started again
    /// there (term/ `TermPane::on_core`); showing one again makes it anew.
    fn drop_hidden(&mut self, cx: &mut Context<Self>) {
        let shown = self.workspace().read(cx).state.shown();
        self.terms.retain(|id, _| id.local().is_none() || shown.contains(id));
        self.recent.retain(|id| id.local().is_none() || shown.contains(id));
    }

    /// A terminal has the keyboard: Esc is its CLI's (root.rs).
    pub(crate) fn terminal_has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.terms.values().any(|t| t.read(cx).focus_handle(cx).is_focused(window))
    }

    fn workspace(&self) -> &Entity<Workspace> {
        &self.models.workspace
    }

    /// The terminal of chat `id`, made if it has none; why there is none
    /// yet otherwise.
    fn terminal(&mut self, id: &Place, window: &mut Window, cx: &mut Context<Self>) -> Result<Entity<TermPane>, String> {
        if let Some(t) = self.terms.get(id) {
            return Ok(t.clone());
        }
        let models = self.owner(id, cx).ok_or("No connection. Input is blocked until the environment is available.")?;
        if models.host.session_paths().is_guest() && models.core.read(cx).link().state != crate::dto::LinkState::Up {
            return Err(format!("No connection. {}. Input is blocked until Luna reconnects.", crate::link_label(&models, cx)));
        }
        let spec = models.workspace.read(cx).spec_of(id.id(), cx)?;
        let term = cx.new(|cx| TermPane::new(models, spec, window, cx));
        self.terms.insert(id.to_owned(), term.clone());
        Ok(term)
    }

    /// The terminal in pane `pane` of the board on screen, if one is made.
    #[cfg(any(test, luna_test))]
    pub(crate) fn terminal_in(&self, pane: usize, cx: &App) -> Option<Entity<TermPane>> {
        let state = &self.workspace().read(cx).state;
        state.seat(pane).and_then(|id| self.terms.get(id).cloned())
    }

    /// The terminal of chat `id`, if one is made.
    #[cfg(any(test, feature = "shots"))]
    pub(crate) fn terminal_of(&self, id: &str) -> Option<Entity<TermPane>> {
        self.terms.get(&Place::from(id)).cloned()
    }

    /// Every terminal made, by chat id.
    #[cfg(test)]
    pub(crate) fn terms_for_tests(&self) -> Vec<(String, Entity<TermPane>)> {
        self.terms.iter().map(|(id, t)| (id.id().to_owned(), t.clone())).collect()
    }

    /// The keyboard into chat `id`'s terminal.
    pub fn focus_chat(&mut self, id: impl Into<Place>, window: &mut Window, cx: &mut Context<Self>) {
        if let Ok(term) = self.terminal(&id.into(), window, cx) {
            term.update(cx, |t, cx| t.focus(window, cx));
        } else {
            window.focus(&self.models.home, cx);
        }
    }

    /// The keyboard in any terminal except the active place, one `sync` just
    /// let go of (`dropped`) included, or nowhere, goes back to the window's
    /// own focus, so the window's keys still reach it. Left in a terminal
    /// that is gone, gpui would send every key from the window's root, above
    /// the window's key context, and none of its keys would work.
    fn keep_keyboard(&mut self, dropped: &[Entity<TermPane>], window: &mut Window, cx: &mut Context<Self>) {
        let state = &self.workspace().read(cx).state;
        let active = state.home_chat();
        let misplaced = self.terms.iter().any(|(id, t)| active != Some(id) && t.read(cx).focus_handle(cx).is_focused(window))
            || dropped.iter().any(|t| t.read(cx).focus_handle(cx).is_focused(window));
        // A peek closed, or one of a pane left empty, holds nothing up.
        let peek_gone = state.peek.is_none() && self.peek_focus.is_focused(window);
        if misplaced || peek_gone || window.focused(cx).is_none() {
            window.focus(&self.models.home, cx);
        }
    }

    /// Esc: an open menu closes, then a name being edited is let go, the
    /// keyboard back where it belongs. False when there was neither.
    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.menu.take().is_some() {
            if let Some(opener) = self.menu_return.take() {
                window.focus(&opener, cx);
            }
            cx.notify();
            return true;
        }
        if let Some(r) = self.renaming.take() {
            r.give_back(window, cx);
            cx.notify();
            return true;
        }
        false
    }

    /// The terminals kept to what is shown and the warm few; a chat shown
    /// again after its session ended gets a new one. Returns the terminals
    /// let go of, for the caller to see whether one had the keyboard.
    fn sync(&mut self, state: &WindowState, cx: &mut Context<Self>) -> Vec<Entity<TermPane>> {
        let shown = state.shown();
        let mut dropped = Vec::new();
        for id in &shown {
            if !self.shown_last.contains(id) && self.owner(id, cx).is_some_and(|m| m.workspace.update(cx, |w, _| w.take_ended(id.id()))) {
                dropped.extend(self.terms.remove(id));
            }
            self.recent.retain(|r| r != id);
            self.recent.push(id.clone());
        }
        self.recent.retain(|p| match p {
            Place::Local(id) => state.find(id).is_some(),
            Place::Guest { chat, .. } => {
                crate::target_models(&p.target(), cx).is_some_and(|m| m.workspace.read(cx).state.find(chat).is_some())
            }
        });
        let warm: Vec<&Place> = self.recent.iter().rev().filter(|id| !shown.contains(id)).take(WARM).collect();
        let keep: HashSet<Place> = shown.iter().cloned().chain(warm.into_iter().cloned()).collect();
        let gone: Vec<Place> = self.terms.keys().filter(|id| !keep.contains(*id)).cloned().collect();
        for id in gone {
            if let Some(term) = self.terms.remove(&id) {
                term.update(cx, |term, cx| term.set_shown(false, cx));
                dropped.push(term);
            }
        }
        for (id, term) in &self.terms {
            let on = shown.contains(id);
            if term.read(cx).shown != on {
                term.update(cx, |t, cx| t.set_shown(on, cx));
            }
        }
        self.shown_last = shown.into_iter().collect();
        dropped
    }

    pub(crate) fn start_rename(&mut self, place: impl Into<Place>, window: &mut Window, cx: &mut Context<Self>) {
        let place = place.into();
        let Some(owner) = self.owner(&place, cx) else { return };
        let id = place.id();
        let Some(name) = owner.workspace.read(cx).state.find(id).map(|c| c.name.clone()) else { return };
        self.menu = None;
        let (ws, home) = (owner.workspace, self.models.home.clone());
        self.renaming = Some(Renaming::start(id, &name, ws, home, |b: &mut Board| &mut b.renaming, window, cx));
        cx.notify();
    }

    /// The delete dialog's question for chat `id`, the one gate a Delete
    /// goes through: nothing goes before it is answered.
    fn ask_delete(&self, id: &Place, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace().read(cx).state.peeked_chat() == Some(id) {
            window.focus(&self.peek_focus, cx);
        }
        if let Some(owner) = self.owner(id, cx)
            && let Some(delete) = owner.workspace.read(cx).seams.delete_chat.clone()
        {
            delete(id.id().to_owned(), window, cx);
        }
    }

    /// A terminal's place: the terminal, or why there is none yet.
    fn body(&mut self, p: &Palette, id: &Place, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.terminal(id, window, cx) {
            // Not a cached view of its own: one reused from an earlier frame
            // under a board laid out anew lost its place on the keyboard's
            // path. The board is cached; the terminal redraws with it.
            Ok(term) => div()
                .flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .p(u(2.))
                .rounded(u(6.))
                .bg(p.well)
                .shadow(crate::kit::sunk_deep(p))
                .child(term)
                .into_any_element(),
            Err(why) => div().flex_1().min_h_0().p(u(8.)).bg(p.well).text_color(p.text).child(why).into_any_element(),
        }
    }

    /// The board's dividers as drawn: where they were left, the one being
    /// dragged on it where it is now, each held to the least a pane keeps
    /// in the area as last laid out.
    fn splits(&self, state: &WindowState) -> Splits {
        let mut splits = state.current().splits();
        if let Some(h) = self.held.filter(|h| (h.board, h.layout) == (state.board, state.layout())) {
            splits = splits.with(h.split, h.share);
        }
        if let Some(inner) = self.inner.get() {
            for split in [Split::Col, Split::RowL, Split::RowR] {
                let (span, least) = span_of(split, inner);
                splits = splits.with(split, held_to(splits.get(split), span, least));
            }
        }
        splits
    }

    /// A drag lasts only while what it was pressed on is on screen: another
    /// board or layout (a key, auto-tile) ends it, and nothing is kept.
    fn drop_stale_hold(&mut self, board: usize, layout: usize) {
        if self.held.is_some_and(|h| (h.board, h.layout) != (board, layout)) {
            self.held = None;
        }
    }

    /// The held divider followed to the pointer at `at`. A move with the
    /// button up is a release the window did not see (let go outside it, or
    /// the mouse's capture taken away): the divider stays where it was.
    fn held_moved(&mut self, at: Point<Pixels>, pressed: bool, cx: &mut Context<Self>) {
        let on = {
            let s = &self.workspace().read(cx).state;
            (s.board, s.layout())
        };
        self.drop_stale_hold(on.0, on.1);
        let (Some(h), Some(inner)) = (self.held, self.inner.get()) else {
            self.held = None;
            cx.notify();
            return;
        };
        if !pressed {
            self.let_go(cx);
            return;
        }
        let (span, least) = span_of(h.split, inner);
        let moved = if h.split == Split::Col { at.x - h.from.x } else { at.y - h.from.y };
        let room = span - u(DIVIDER);
        if room <= px(0.) {
            return;
        }
        let share = held_to((h.from_share + moved / room).clamp(SPLIT_MIN, SPLIT_MAX), span, least);
        if share != h.share {
            self.held = Some(Held { share, moved: true, ..h });
            cx.notify();
        }
    }

    /// The button let go: the state keeps where a moved divider is.
    fn let_go(&mut self, cx: &mut Context<Self>) {
        let Some(h) = self.held.take() else { return };
        if h.moved {
            self.workspace().clone().update(cx, |w, cx| w.set_split(h.board, h.layout, h.split, h.share, cx));
        }
        cx.notify();
    }

    /// The divider `split` of the board on screen, at `share` as drawn.
    fn divider(&self, p: &Palette, state: &WindowState, split: Split, share: f32, cx: &mut Context<Self>) -> AnyElement {
        let (board, layout) = (state.board, state.layout());
        let hi = p.hi;
        let key = split.key();
        div()
            .id(SharedString::from(format!("split-{key}")))
            .selector(move || format!("split-{key}"))
            .flex_none()
            .map(|d| {
                if split == Split::Col {
                    d.w(u(DIVIDER)).h_full().cursor_col_resize()
                } else {
                    d.h(u(DIVIDER)).w_full().cursor_row_resize()
                }
            })
            .when(self.held.is_some_and(|h| h.split == split), |d| d.bg(hi))
            .hover(move |s| s.bg(hi))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    let from = e.position;
                    this.held = Some(Held { board, layout, split, from, from_share: share, share, moved: false });
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// `a` and `b` side by side (`Split::Col`) or one over the other, `a`
    /// taking `share` of the room the divider between them leaves.
    #[allow(clippy::too_many_arguments)]
    fn split_box(
        &self,
        p: &Palette,
        state: &WindowState,
        split: Split,
        share: f32,
        a: AnyElement,
        b: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let slot = |share: f32, el: AnyElement| div().flex().flex_basis(relative(0.)).flex_grow(share).min_w_0().min_h_0().child(el);
        div()
            .flex()
            .when(split != Split::Col, |d| d.flex_col())
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(slot(share, a))
            .child(self.divider(p, state, split, share, cx))
            .child(slot(1. - share, b))
            .into_any_element()
    }

    /// Over the panes' area, drawing nothing: it notes the area's size as
    /// laid out (drawing the board again where that changes the least a
    /// pane keeps), and while a divider is held takes every move and the
    /// release wherever the pointer is, before anything under it does.
    fn follow(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (inner, board) = (self.inner.clone(), cx.entity().downgrade());
        let cursor = self.held.map(|h| if h.split == Split::Col { CursorStyle::ResizeLeftRight } else { CursorStyle::ResizeUpDown });
        canvas(
            move |bounds, _, cx| {
                if inner.replace(Some(bounds.size)) != Some(bounds.size) {
                    let board = board.clone();
                    cx.defer(move |cx| {
                        let _ = board.update(cx, |_, cx| cx.notify());
                    });
                }
                board
            },
            move |_, board, window, _| {
                if let Some(cursor) = cursor {
                    window.set_window_cursor_style(cursor);
                }
                let held = |board: &gpui::WeakEntity<Board>, cx: &App| board.upgrade().filter(|b| b.read(cx).held.is_some());
                let moves = board.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    if let Some(b) = held(&moves, cx) {
                        b.update(cx, |b, cx| b.held_moved(e.position, e.pressed_button == Some(MouseButton::Left), cx));
                        cx.stop_propagation();
                    }
                });
                window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture || e.button != MouseButton::Left {
                        return;
                    }
                    if let Some(b) = held(&board, cx) {
                        b.update(cx, |b, cx| {
                            b.held_moved(e.position, true, cx);
                            b.let_go(cx);
                        });
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .top(u(4.))
        .left(u(4.))
        .right(u(4.))
        .bottom(u(4.))
    }

    fn pane(
        &mut self,
        p: &Palette,
        state: &WindowState,
        splits: Splits,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ws = self.workspace().clone();
        let frame = div()
            .id(SharedString::from(format!("pane-{}", i + 1)))
            .selector(move || format!("pane-{}", i + 1))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            // A card: rounded, lifted off the board, its terminal ending a
            // little above its lower edge so the rounded corners show (gpui
            // clips to rectangles only, and the terminal fills its own).
            .rounded(u(R_CARD))
            .p(u(4.))
            .bg(p.surface)
            .shadow(card_shadow(p))
            .relative()
            .child(self.carry.read(cx).area(i))
            .capture_any_mouse_down(move |_, _, cx| ws.update(cx, |w, cx| w.set_active_pane(i, cx)));
        // Where the chat under the pointer would land, over all of the pane.
        let landing = (self.carry.read(cx).over() == Some(i)).then(|| {
            let mark = p.accent();
            div()
                .selector(|| "landing".into())
                .absolute()
                .inset_0()
                .rounded(u(R_CARD))
                .border(u(2.))
                .border_color(mark)
                .bg(mark.opacity(0.14))
        });
        let Some(id) = state.seat(i).cloned() else {
            // The hint wraps within its pane: a narrow pane would otherwise
            // push it out over its neighbors.
            let hint = format!("Pane {} of {}: empty. Drag a chat's row here, or pick this pane in the row's menu.", i + 1, state.layout());
            return frame
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p(u(8.))
                        .text_color(p.text_dim)
                        .child(div().w_full().text_center().child(hint)),
                )
                .children(landing)
                .into_any_element();
        };
        let width = self.pane_width(state, splits, Some(i), window) - 8.;
        let bar = self.title_bar(p, state, MenuAt::Pane(i), &id, header::BarLook { width, peek: false }, cx);
        let body = if state.peek == Some(Peek::Pane(i)) {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .bg(p.well)
                .text_color(p.text_dim)
                .child("Held up over the board: Esc puts it back.")
                .into_any_element()
        } else {
            self.body(p, &id, window, cx)
        };
        frame.child(bar).child(body).children(landing).into_any_element()
    }

    /// The sheet over the board.
    fn peek(&mut self, p: &Palette, state: &WindowState, peek: Peek, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ws = self.workspace().clone();
        let (id, at) = match &peek {
            Peek::Vacant(target) => {
                let name = cx
                    .global::<crate::Targets>()
                    .0
                    .iter()
                    .find(|(_, m)| &m.host.binding().target == target)
                    .map_or("This PC", |(name, _)| name);
                return div()
                    .id("empty-target")
                    .selector(|| "empty-target".into())
                    .occlude()
                    .track_focus(&self.peek_focus)
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .bg(p.surface)
                    .text_color(p.text)
                    .p(u(10.))
                    .gap(u(8.))
                    .child(div().font_weight(FontWeight::BOLD).child(name.to_owned()))
                    .child("Choose New chat or Accounts for this target.")
                    .child(
                        div()
                            .id("close-empty-target")
                            .selector(|| "close-empty-target".into())
                            .cursor_pointer()
                            .on_click(move |_, _, cx| {
                                ws.update(cx, |w, cx| w.close_peek(cx));
                            })
                            .child(crate::kit::Button::new("", "Back to board  Esc").face(p)),
                    )
                    .into_any_element();
            }
            Peek::Chat(id) => (id.clone(), MenuAt::Peek),
            Peek::Pane(i) => match state.seat(*i) {
                Some(id) => (id.to_owned(), MenuAt::Pane(*i)),
                None => return div().into_any_element(),
            },
        };
        let close = {
            let ws = ws.clone();
            div().id("peek-close").selector(|| "peek-close".into()).on_click(move |_, _, cx| {
                ws.update(cx, |w, cx| w.close_peek(cx));
            })
        };
        // Who has Esc, said where the person looks for it.
        let hint = if self.terms.get(&id).is_some_and(|t| t.read(cx).focus_handle(cx).is_focused(window)) {
            "Esc goes to the CLI; Shift+Esc closes"
        } else {
            "Esc closes; click or type in it to give it the keyboard"
        };
        // The hint is the first to go: it takes what the strip's words and
        // buttons leave, and where that is little (a window under the
        // minimum) it is left out rather than squeezed to nothing.
        let hint = (window.viewport_size().width >= u(HINT_FROM)).then(|| {
            div()
                .id("peek-hint")
                .selector(|| "peek-hint".into())
                .flex_shrink(1.)
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(hint)
        });
        // What the strip says first, cut short with an ellipsis before its
        // buttons leave the window.
        let lead = |text: String| {
            div()
                .flex_shrink(1.)
                .min_w(u(40.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .font_weight(FontWeight::BOLD)
                .child(SharedString::from(text))
        };
        let strip = match &peek {
            Peek::Vacant(_) => unreachable!(),
            Peek::Chat(_) => {
                let to_board = {
                    let (ws, id) = (ws.clone(), id.clone());
                    div()
                        .id("peek-to-board")
                        .selector(|| "peek-to-board".into())
                        .on_click(move |_, _, cx| ws.update(cx, |w, cx| w.to_board(&id, cx)))
                        .child(face(p, "To board"))
                };
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(4.))
                    .px(u(4.))
                    .h(u(26.))
                    .bg(p.info)
                    .text_color(p.on_status)
                    .child(lead("Peek: this chat is not on the board.".to_owned()))
                    .children(hint.map(|hint| div().flex_1().min_w_0().child(hint)))
                    .child(to_board)
                    .child(close.child(face(p, "Close")))
            }
            Peek::Pane(i) => div()
                .flex()
                .flex_none()
                .items_center()
                .gap(u(4.))
                .px(u(4.))
                .h(u(26.))
                .bg(p.info)
                .text_color(p.on_status)
                .child(lead(format!("Pane {} held up over the board.", i + 1)))
                .children(hint.map(|hint| div().flex_1().min_w_0().child(hint)))
                .child(close.child(face(p, "Back"))),
        };
        let width = self.pane_width(state, state.current().splits(), None, window);
        let bar = self.title_bar(p, state, at, &id, header::BarLook { width, peek: true }, cx);
        let body = self.body(p, &id, window, cx);
        let typed_to = id.clone();
        div()
            .id("peek")
            .selector(|| "peek".into())
            .track_focus(&self.peek_focus)
            .when(self.peek_focus.is_focused(window) && self.terms.contains_key(&id), |d| d.key_context(PEEK_FRAME_CONTEXT))
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                // Only what reaches the frame itself: a key its terminal
                // left alone bubbles here too. Esc is root.rs's.
                if !this.peek_focus.is_focused(window) || ev.keystroke.key == "escape" {
                    return;
                }
                if let Some(term) = this.terms.get(&typed_to).cloned() {
                    cx.stop_propagation();
                    term.update(cx, |t, cx| t.forward_key(ev, window, cx));
                    cx.notify();
                }
            }))
            .absolute()
            .top(u(0.))
            .left(u(0.))
            .right(u(0.))
            .bottom(u(0.))
            .flex()
            .flex_col()
            .bg(p.surface)
            .border_2()
            // The lit edge, which the dark board does not swallow.
            .border_color(p.hi)
            .occlude()
            .child(strip)
            .child(bar)
            .child(body)
            .into_any_element()
    }
}

impl Render for Board {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _activity = crate::diagnostics::doing(crate::diagnostics::Activity::RenderBoard);
        self.renders += 1;
        self.tips = tips_on(window);
        // The helpers badges this render draws are the ones there.
        crate::dialogs::openers_of(crate::dialogs::BOARD, cx);
        let p = self.models.shell.read(cx).palette();
        let state = self.workspace().read(cx).state.clone();
        // A terminal let go of here with the keyboard in it hands it back to
        // the window (`keep_keyboard`), once this frame is drawn.
        let dropped = self.sync(&state, cx);
        if dropped.iter().any(|t| t.read(cx).focus_handle(cx).is_focused(window)) {
            let home = self.models.home.clone();
            window.defer(cx, move |window, cx| window.focus(&home, cx));
        }
        self.drop_stale_hold(state.board, state.layout());
        self.carry.read(cx).forget_panes();
        self.look_up_repositories(&state, cx);
        let splits = self.splits(&state);
        // Let go, the PTYs are told the size their panes settled at.
        for term in self.terms.values() {
            term.read(cx).hold_size(self.held.is_some());
        }
        let layout = state.layout();
        let mut panes: Vec<AnyElement> = (0..layout).map(|i| self.pane(&p, &state, splits, i, window, cx)).collect();
        let mut take = |i: usize| std::mem::replace(&mut panes[i], div().into_any_element());
        let grid = match layout {
            1 => div().flex().flex_1().min_w_0().min_h_0().child(take(0)).into_any_element(),
            2 => {
                let (a, b) = (take(0), take(1));
                self.split_box(&p, &state, Split::Col, splits.col, a, b, cx)
            }
            3 => {
                let (a, b, c) = (take(0), take(1), take(2));
                let right = self.split_box(&p, &state, Split::RowR, splits.row_r, b, c, cx);
                self.split_box(&p, &state, Split::Col, splits.col, a, right, cx)
            }
            _ => {
                let (a, b, c, d) = (take(0), take(1), take(2), take(3));
                let left = self.split_box(&p, &state, Split::RowL, splits.row_l, a, c, cx);
                let right = self.split_box(&p, &state, Split::RowR, splits.row_r, b, d, cx);
                self.split_box(&p, &state, Split::Col, splits.col, left, right, cx)
            }
        };
        let peek = state.peek.clone().map(|peek| self.peek(&p, &state, peek, window, cx));
        div().id("board").relative().size_full().flex().p(u(4.)).bg(p.board).child(grid).children(peek).child(self.follow(cx))
    }
}

//! The dialog under the keyboard. Tab and Shift+Tab go round its controls
//! and never out of it; Up and Down go through an open list and the rows of
//! the two lists; what the keyboard comes to is scrolled into view. Enter is
//! the control's while the keyboard is on one, and starts the chat after a
//! click with the mouse, whatever that click was on.

use super::NewChat;
use gpui::{
    App, Bounds, Context, Div, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Pixels, ScrollHandle, Stateful,
    Styled, Window, canvas,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// More controls than the window has at once: where a search for the next
/// one inside the dialog gives up.
const MANY: usize = 1000;

pub(super) struct Keys {
    /// The controls' own handles, by the control's id.
    controls: RefCell<HashMap<String, FocusHandle>>,
    /// The parts of the page the controls stand in, never stops themselves.
    spots: RefCell<HashMap<&'static str, FocusHandle>>,
    /// Where each part was last laid out.
    places: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    /// The keyboard was used since the last press of the mouse: what it is
    /// on is what the person means.
    pub by_key: bool,
    /// The open list, its first line and how far it is scrolled.
    pub menu: FocusHandle,
    pub menu_first: FocusHandle,
    pub menu_scroll: ScrollHandle,
    /// The folder browser of an environment, over the dialog.
    pub browser: FocusHandle,
}

impl Keys {
    pub fn new(cx: &App) -> Keys {
        Keys {
            controls: RefCell::default(),
            spots: RefCell::default(),
            places: Rc::default(),
            by_key: false,
            menu: cx.focus_handle(),
            menu_first: cx.focus_handle().tab_stop(true),
            menu_scroll: ScrollHandle::new(),
            browser: cx.focus_handle(),
        }
    }

    pub fn control(&self, id: &str, cx: &App) -> FocusHandle {
        self.controls.borrow_mut().entry(id.to_owned()).or_insert_with(|| cx.focus_handle().tab_stop(true)).clone()
    }

    fn spot(&self, name: &'static str, cx: &App) -> FocusHandle {
        self.spots.borrow_mut().entry(name).or_insert_with(|| cx.focus_handle()).clone()
    }

    fn is_spot(&self, focus: &FocusHandle) -> bool {
        self.spots.borrow().values().any(|spot| spot == focus)
    }

    /// The row of `list` the keyboard is on, or on whose ✕ it is.
    fn row(&self, list: &str, rows: usize, window: &Window) -> Option<usize> {
        let controls = self.controls.borrow();
        let on = |id: &str| controls.get(id).is_some_and(|focus| focus.is_focused(window));
        (0..rows).find(|i| on(&format!("{list}-{i}")) || on(&format!("{list}-{i}-x")))
    }

    /// The one row of `list` Tab comes to: where the keyboard is, else the
    /// chosen one, else the first.
    pub fn stop_row(&self, list: &str, rows: usize, chosen: Option<usize>, window: &Window) -> usize {
        self.row(list, rows, window).or(chosen).unwrap_or(0)
    }
}

/// Goes on to the next control inside `scope`, round past its last one.
fn step(scope: &FocusHandle, forward: bool, window: &mut Window, cx: &mut App) {
    for _ in 0..MANY {
        if forward {
            window.focus_next(cx);
        } else {
            window.focus_prev(cx);
        }
        if scope.contains_focused(window, cx) && !scope.is_focused(window) {
            return;
        }
    }
    scope.focus(window, cx);
}

impl NewChat {
    /// `control` as a stop of the keyboard's, under its id.
    pub(super) fn stop(&self, id: &str, control: Stateful<Div>, cx: &App) -> Stateful<Div> {
        control.track_focus(&self.keys.control(id, cx))
    }

    /// A part of the page, noted where it is laid out so that a control in
    /// it can be scrolled into view. No tab group of its own: gpui puts what
    /// is in a group inside another after all that is not, so Tab would leave
    /// the order the page is drawn in.
    pub(super) fn spot(&self, name: &'static str, part: Div, cx: &Context<Self>) -> Div {
        let (places, this) = (self.keys.places.clone(), cx.weak_entity());
        let note = move |bounds: Bounds<Pixels>, _: &mut Window, cx: &mut App| {
            let before = places.borrow_mut().insert(name, bounds);
            // The list's scrolling goes by its height in the frame before.
            if name == super::view::FOLDER && before.is_none_or(|before| before.size.height != bounds.size.height) {
                let this = this.clone();
                cx.defer(move |cx| _ = this.update(cx, |_, cx| cx.notify()));
            }
        };
        let note = canvas(note, |_, _, _, _| {});
        part.relative().track_focus(&self.keys.spot(name, cx)).child(note.absolute().inset_0().into_any_element())
    }

    /// Where the part `name` was last laid out.
    pub(super) fn place_of(&self, name: &str) -> Option<Bounds<Pixels>> {
        self.keys.places.borrow().get(name).copied()
    }

    /// A press of the mouse anywhere in the dialog.
    pub(in crate::dialogs) fn mouse_used(&mut self) {
        self.keys.by_key = false;
    }

    /// A key before any control has it. `home` is the dialog's own focus,
    /// which holds the keyboard while no control does.
    pub(in crate::dialogs) fn key_down(&mut self, home: &FocusHandle, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = &e.keystroke.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return;
        }
        let (tab, forward) = match e.keystroke.key.as_str() {
            "tab" => (true, !m.shift),
            "down" => (false, true),
            "up" => (false, false),
            _ => return,
        };
        let done = if self.menu.is_some() {
            let menu = self.keys.menu.clone();
            if menu.contains_focused(window, cx) {
                step(&menu, forward, window, cx);
            } else {
                self.keys.menu_first.focus(window, cx);
            }
            true
        } else if tab {
            let scope = if self.browser.is_some() { self.keys.browser.clone() } else { home.clone() };
            step(&scope, forward, window, cx);
            true
        } else {
            self.browser.is_none() && self.step_row(forward, window, cx)
        };
        if done {
            self.keys.by_key = true;
            self.reveal(window, cx);
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Up and Down in the list the keyboard is in.
    fn step_row(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let accounts = self.models.workspace.read(cx).accounts().map_or(0, <[_]>::len);
        for (list, rows, scroll) in
            [("newchat-folder", self.folder_rows(cx).len(), &self.folder_scroll), ("newchat-account", accounts, &self.account_scroll)]
        {
            let Some(at) = self.keys.row(list, rows, window) else { continue };
            let next = if forward { (at + 1).min(rows - 1) } else { at.saturating_sub(1) };
            scroll.scroll_to_item(next);
            self.keys.control(&format!("{list}-{next}"), cx).focus(window, cx);
            return true;
        }
        false
    }

    /// Scrolls the page until the part the keyboard is in shows.
    fn reveal(&self, window: &Window, cx: &App) {
        let spots = self.keys.spots.borrow();
        if let Some((name, _)) = spots.iter().find(|(_, spot)| spot.contains_focused(window, cx)) {
            self.scroll_to_part(name);
        }
    }

    /// Scrolls the page until the part `name` shows.
    pub(in crate::dialogs) fn scroll_to_part(&self, name: &str) {
        let Some(place) = self.place_of(name) else { return };
        let view = self.body_scroll.bounds();
        let mut offset = self.body_scroll.offset();
        if place.top() < view.top() || place.size.height > view.size.height {
            offset.y += view.top() - place.top();
        } else if place.bottom() > view.bottom() {
            offset.y -= place.bottom() - view.bottom();
        } else {
            return;
        }
        self.body_scroll.set_offset(offset);
    }

    /// The control the keyboard was on is gone, or its list closed: on to the
    /// first control of the part it was in.
    pub(super) fn back_to(&self, spot: &'static str, window: &mut Window, cx: &mut App) {
        if self.keys.by_key {
            self.keys.spot(spot, cx).focus(window, cx);
            window.focus_next(cx);
        }
    }

    /// The page is a fresh one under the keyboard, not drawn yet: it is on
    /// the place chosen, as it was on the page before.
    pub(super) fn keep_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keys.by_key = true;
        let control = self.place_control(cx);
        self.keys.control(&control, cx).focus(window, cx);
    }

    /// The keyboard is on a control, which Enter is then for.
    pub(super) fn on_control(&self, home: &FocusHandle, window: &Window, cx: &App) -> bool {
        self.keys.by_key
            && window.focused(cx).is_some_and(|focus| focus != *home && !self.keys.is_spot(&focus) && focus != self.keys.browser)
    }

    /// The control the keyboard is on: its id where it has a handle of the
    /// dialog's, else the part of the page it is in.
    #[cfg(test)]
    pub(in crate::dialogs) fn focused(&self, window: &Window, cx: &App) -> Option<String> {
        let controls = self.keys.controls.borrow();
        controls.iter().find(|(_, focus)| focus.is_focused(window)).map(|(id, _)| id.clone()).or_else(|| {
            let spots = self.keys.spots.borrow();
            spots.iter().find(|(_, spot)| spot.contains_focused(window, cx)).map(|(name, _)| (*name).to_owned())
        })
    }
}

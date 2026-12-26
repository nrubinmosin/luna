//! A chat carried to a pane with the mouse: a row of the sidebar, or a
//! pane's title bar, pressed, moved past `THRESHOLD` and let go over a pane
//! of the board on screen, which then seats it by the rules the row's menu
//! goes by (state.rs `send`).
//!
//! Not gpui's own drag, as for the board's dividers (board.rs `Held`): that
//! one starts only in the bubble phase of the move past its threshold, and
//! it leaves every move to the terminal under the pointer, which reports
//! motion to a CLI that asks for it. Here `Follow`, drawn by root.rs after
//! everything else in every frame, takes the moves and the release in the
//! capture phase from the press on, wherever the pointer is. Being the last
//! drawn it is the last asked in that phase, so what was pressed has let go
//! of its press by then, and stopping there leaves out its click alone.
//!
//! - A press that does not move stays what it was: a row's click, a button.
//!   A button in the way of a carry (`apart`) never starts one.
//! - Where a pane is, is a question of what the pointer would reach there
//!   (its hitbox): a sidebar open over the board, the peek, a panel or a
//!   dialog stands before the pane under it.
//! - Esc, another board or layout, the chat gone from the list: the carry is
//!   called off, the keyboard back where it was, and the button's release
//!   after it is nothing's click.
//! - So do the window left for another and a panel or a dialog coming up, for
//!   a press that has not moved yet as well. Whether one is up is asked at
//!   each move and at the release, not of the last frame: a key opens one
//!   before the next is drawn. The keyboard is then the panel's or dialog's.

use crate::models::Models;
use crate::scale::u;
use crate::state::{Place, WindowState};
use gpui::{
    App, Bounds, Context, CursorStyle, DispatchPhase, Entity, FocusHandle, Hitbox, HitboxBehavior, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Styled, Subscription, Window, canvas,
};
use std::cell::RefCell;
use std::rc::Rc;

/// How far the pointer goes with the button down before a press is a carry.
const THRESHOLD: f32 = 4.;

/// How faint what is being carried is where it was taken from.
pub(crate) const TAKEN: f32 = 0.45;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Pressed,
    Moving,
    /// Called off with the button still down.
    Off,
}

struct Held {
    chat: Place,
    /// The pane whose title bar was pressed; None for a row.
    from: Option<usize>,
    /// The board and layout it was pressed on.
    on: (usize, usize),
    at: Point<Pixels>,
    stage: Stage,
    /// What had the keyboard before the press.
    keyboard: Option<FocusHandle>,
    /// Esc while it moves, before any binding.
    keys: Option<Subscription>,
}

#[derive(Default)]
pub(crate) struct Carry {
    held: Option<Held>,
    /// The pane it would land in.
    over: Option<usize>,
    /// The press now under way is a button's.
    apart: bool,
    /// The panes as last laid out, by the board (`area`).
    panes: Rc<RefCell<Vec<(usize, Hitbox)>>>,
}

impl Carry {
    /// The left button down on `chat`'s row, or on the title bar of pane
    /// `from`; `on` the board and layout on screen.
    pub(crate) fn press(
        &mut self,
        chat: &Place,
        from: Option<usize>,
        on: (usize, usize),
        at: Point<Pixels>,
        keyboard: Option<FocusHandle>,
    ) {
        if std::mem::take(&mut self.apart) {
            return;
        }
        self.held = Some(Held { chat: chat.clone(), from, on, at, stage: Stage::Pressed, keyboard, keys: None });
    }

    #[cfg(any(test, feature = "shots"))]
    pub(crate) fn demo(&mut self, chat: Place, over: usize, on: (usize, usize), cx: &mut Context<Self>) {
        self.held = Some(Held { chat, from: None, on, at: Point::default(), stage: Stage::Moving, keyboard: None, keys: None });
        self.over = Some(over);
        cx.notify();
    }

    /// The chat on its way.
    pub(crate) fn carried(&self) -> Option<&Place> {
        self.held.as_ref().filter(|h| h.stage == Stage::Moving).map(|h| &h.chat)
    }

    pub(crate) fn over(&self) -> Option<usize> {
        self.over
    }

    /// The board is being drawn again: its panes note themselves anew.
    pub(crate) fn forget_panes(&self) {
        self.panes.borrow_mut().clear();
    }

    /// Notes pane `i`'s place; a child of the pane, which must be `relative`.
    pub(crate) fn area(&self, i: usize) -> impl IntoElement + use<> {
        let panes = self.panes.clone();
        canvas(
            move |bounds: Bounds<Pixels>, window, _| {
                panes.borrow_mut().push((i, window.insert_hitbox(bounds, HitboxBehavior::Normal)));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    /// The middle of pane `i` as last laid out, for the driver (drive.rs).
    #[cfg(luna_test)]
    pub(crate) fn middle_of(&self, i: usize) -> Option<Point<Pixels>> {
        self.panes.borrow().iter().find(|(pane, _)| *pane == i).map(|(_, area)| area.bounds.center())
    }

    /// The pane at `at` that a drop there would change: not the one the chat
    /// stands in.
    fn pane_at(&self, at: Point<Pixels>, state: &WindowState, window: &Window) -> Option<usize> {
        let chat = &self.held.as_ref()?.chat;
        let pane = self.panes.borrow().iter().find(|(_, area)| area.is_hovered_at(at, window)).map(|(i, _)| *i)?;
        (state.pane_of(chat) != Some(pane)).then_some(pane)
    }

    /// Whether what was pressed is still there to be carried.
    fn stands(&self, state: &WindowState, cx: &App) -> bool {
        self.held.as_ref().is_some_and(|h| {
            h.on == (state.board, state.layout())
                && h.from.is_none_or(|i| state.seat(i) == Some(&h.chat))
                && crate::target_models(&h.chat.target(), cx).is_some_and(|m| m.workspace.read(cx).state.find(h.chat.id()).is_some())
        })
    }

    /// Nothing moves: the keyboard goes back, and what is left of the press
    /// is let pass.
    pub(crate) fn call_off(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.over = None;
        if let Some(h) = &mut self.held
            && h.stage != Stage::Off
        {
            if h.stage == Stage::Moving
                && let Some(keyboard) = h.keyboard.take()
            {
                window.focus(&keyboard, cx);
            }
            h.stage = Stage::Off;
            cx.notify();
        }
    }

    /// Called off for a panel or a dialog, which has the keyboard now.
    fn give_way(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(h) = &mut self.held {
            h.keyboard = None;
        }
        self.call_off(window, cx);
    }

    /// `blocked`: a panel or a dialog is up now.
    fn moved(&mut self, at: Point<Pixels>, models: &Models, blocked: bool, window: &mut Window, cx: &mut Context<Self>) {
        if blocked {
            return self.give_way(window, cx);
        }
        let Some(h) = &mut self.held else { return };
        if h.stage == Stage::Pressed {
            let (x, y) = (f32::from(at.x - h.at.x), f32::from(at.y - h.at.y));
            if x.hypot(y) < f32::from(u(THRESHOLD)) {
                return;
            }
            h.stage = Stage::Moving;
            let carry = cx.entity().downgrade();
            h.keys = Some(cx.intercept_keystrokes(move |event, window, cx| {
                if event.keystroke.key == "escape"
                    && let Some(carry) = carry.upgrade()
                    && carry.read(cx).carried().is_some()
                {
                    carry.update(cx, |c, cx| c.call_off(window, cx));
                    cx.stop_propagation();
                }
            }));
            cx.notify();
        }
        if self.carried().is_none() {
            return;
        }
        let over = {
            let state = &models.workspace.read(cx).state;
            if !self.stands(state, cx) {
                return self.call_off(window, cx);
            }
            self.pane_at(at, state, window)
        };
        if std::mem::replace(&mut self.over, over) != over {
            cx.notify();
        }
    }

    /// The button up at `at`: whether the release is the carry's own.
    fn let_go(&mut self, at: Point<Pixels>, models: &Models, blocked: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // A release further on than the last move heard of.
        self.moved(at, models, blocked, window, cx);
        let over = self.over;
        if self.carried().is_some() {
            if let (Some(pane), Some(h)) = (over, &self.held) {
                let chat = h.chat.clone();
                models.workspace.update(cx, |w, cx| w.send(pane, chat, cx));
            } else {
                self.call_off(window, cx);
            }
            cx.notify();
        }
        self.over = None;
        self.held.take().is_some_and(|h| h.stage != Stage::Pressed)
    }
}

/// A part with a use of its own inside what can be carried: a press on it
/// carries nothing.
pub(crate) fn apart<E: InteractiveElement>(part: E, carry: &Entity<Carry>) -> E {
    let carry = carry.clone();
    part.on_mouse_down(MouseButton::Left, move |_, _, cx| carry.update(cx, |c, _| c.apart = true))
}

/// The window's own listeners for a carry, drawn last in every frame;
/// `blocked` says whether a panel or a dialog is up.
pub(crate) fn follow<B: Fn(&App) -> bool + Clone + 'static>(
    carry: &Entity<Carry>,
    models: &Models,
    blocked: B,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<B> {
    {
        let c = carry.read(cx);
        let state = &models.workspace.read(cx).state;
        if c.held.as_ref().is_some_and(|h| h.stage != Stage::Off) && blocked(cx) {
            let carry = carry.clone();
            window.defer(cx, move |window, cx| carry.update(cx, |c, cx| c.give_way(window, cx)));
        } else if c.carried().is_some() && !c.stands(state, cx) {
            let carry = carry.clone();
            window.defer(cx, move |window, cx| carry.update(cx, |c, cx| c.call_off(window, cx)));
        }
    }
    let (carry, models) = (carry.clone(), models.clone());
    canvas(
        |_, _, _| {},
        move |_, (), window, cx| {
            let c = carry.read(cx);
            if c.carried().is_some() {
                let on_a_pane = c.over.is_some();
                window.set_window_cursor_style(if on_a_pane { CursorStyle::PointingHand } else { CursorStyle::OperationNotAllowed });
            }
            let pressed = carry.clone();
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                pressed.update(cx, |c, cx| {
                    c.apart = false;
                    // Another button, with the left one still down.
                    if e.button == MouseButton::Left { c.held = None } else { c.call_off(window, cx) }
                });
            });
            let (moved, at, up) = (carry.clone(), models.clone(), blocked.clone());
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || moved.read(cx).held.is_none() {
                    return;
                }
                // With the button up it was let go where the window did not
                // hear of it.
                let down = e.pressed_button == Some(MouseButton::Left);
                let up = up(cx);
                moved.update(cx, |c, cx| {
                    if down {
                        c.moved(e.position, &at, up, window, cx);
                    } else {
                        c.call_off(window, cx);
                        c.held = None;
                    }
                });
                if down {
                    cx.stop_propagation();
                }
            });
            window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || e.button != MouseButton::Left {
                    return;
                }
                let up = blocked(cx);
                if carry.update(cx, |c, cx| c.let_go(e.position, &models, up, window, cx)) {
                    cx.stop_propagation();
                }
            });
        },
    )
    .absolute()
    .size_0()
}

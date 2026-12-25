//! A question whose yes gives something, under the keyboard: Tab and
//! Shift+Tab go round its buttons, Enter and Space press the one the keyboard
//! is on, and the arrows, Page Up, Page Down, Home and End scroll what it asks
//! about.
//!
//! A request can come up under the hands of someone who types for a chat, so
//! the keyboard sleeps until they have stopped:
//! - it is asleep when a request comes up, each with a `Keys` of its own, and
//!   wakes once no key has gone down for `QUIET` since. Asleep, every key but
//!   Esc does nothing and starts that time again;
//! - awake, it starts on no button. Tab comes to the no first, from either
//!   side, and passes the yes while that is closed;
//! - the yes takes a press only when no key at all, Tab and the scroll keys
//!   too, went down in the `QUIET` before it. A press is one key gone down
//!   afresh and let go of on the same button: a held one is none;
//! - a key that is none of the dialog's, one that a binding of the window's takes
//!   included, takes the keyboard off the buttons and puts it to sleep, and so
//!   does the repeat of a key that did not go down while it was awake, and a
//!   window that was left.
//!
//! So only the wheel, the scroll bar and keys pressed awake bring a list to its
//! end. On Windows the times are those of the presses, not of their handling
//! (`message_age`): a window that hung is no pause. What is left is someone who
//! types for a chat, not looking, with a pause of `QUIET` before the first and
//! the last of the very keys that allow. Elsewhere GPUI tells no time of a key,
//! so a window that hung for `QUIET` counts as such a pause. X11 does not tell a
//! repeat from a press: there a key held since before can count as pressed when
//! its first repeat comes later than `QUIET` after the request.

use crate::kit;
use gpui::{App, FocusHandle, KeyDownEvent, KeyUpEvent, Keystroke, ScrollHandle, Window};
use std::time::{Duration, Instant};

/// How long no key goes down before the keyboard wakes, and before a press of
/// the yes.
pub(super) const QUIET: Duration = Duration::from_millis(500);

/// The buttons, in Tab's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stop {
    Deny,
    Allow,
    Close,
}

pub(super) struct Keys {
    pub deny: FocusHandle,
    pub allow: FocusHandle,
    pub close: FocusHandle,
    /// The button Tab brought the keyboard to. A click brings it to none.
    at: Option<Stop>,
    awake: bool,
    /// The dialog has been on screen.
    shown: bool,
    /// When a key last went down, or the dialog came up.
    last: Instant,
    /// The key now handled came `QUIET` after that.
    rested: bool,
    /// The key that went down last while awake, till it is let go of: only its
    /// repeats count.
    held: Option<String>,
    /// The key that went down on the button `at`.
    down: Option<String>,
}

impl Keys {
    pub fn new(cx: &App) -> Keys {
        let stop = || cx.focus_handle();
        let last = cx.background_executor().now();
        Keys {
            deny: stop(),
            allow: stop(),
            close: stop(),
            at: None,
            awake: false,
            shown: false,
            last,
            rested: false,
            held: None,
            down: None,
        }
    }

    fn handle(&self, stop: Stop) -> &FocusHandle {
        match stop {
            Stop::Deny => &self.deny,
            Stop::Allow => &self.allow,
            Stop::Close => &self.close,
        }
    }

    /// The button the keyboard is on.
    pub fn on(&self, window: &Window) -> Option<Stop> {
        self.at.filter(|stop| self.handle(*stop).is_focused(window))
    }

    /// The dialog is drawn: nobody saw it before the first time.
    pub fn drawn(&mut self, cx: &App) {
        if !self.shown {
            (self.shown, self.last) = (true, cx.background_executor().now());
        }
    }

    /// Any key gone down in the window `age` ago, before a binding or a control
    /// has it.
    pub fn heard(&mut self, key: &Keystroke, age: Duration, home: &FocusHandle, window: &mut Window, cx: &mut App) {
        let now = cx.background_executor().now();
        let pressed = now.checked_sub(age).unwrap_or(now);
        self.rested = pressed.saturating_duration_since(self.last) >= QUIET;
        self.last = self.last.max(pressed);
        self.awake |= self.rested;
        // A binding of the window's may take it: `down` then never has it.
        if !ours(key) {
            self.sleep(home, window, cx);
        }
    }

    /// A key gone down, `heard` already, before any control has it. `home` is
    /// the dialog's own focus, `open` whether the yes takes a click. True: it
    /// was the dialog's, which has done with it.
    pub fn down(
        &mut self,
        e: &KeyDownEvent,
        home: &FocusHandle,
        scroll: &ScrollHandle,
        open: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        self.down = None;
        let (ours, key) = (ours(&e.keystroke), e.keystroke.key.as_str());
        let goes_on = self.held.as_deref() == Some(key);
        if !self.awake || !ours || e.is_held && !goes_on {
            self.sleep(home, window, cx);
            return ours;
        }
        let at = self.on(window);
        if key == "tab" {
            let next = step(at, !e.keystroke.modifiers.shift, open);
            self.at = Some(next);
            self.handle(next).clone().focus(window, cx);
        } else if kit::is_scroll_key(key) {
            kit::scroll_key(scroll, key);
        } else if !goes_on && at.is_some_and(|at| at != Stop::Allow || open && self.rested) {
            self.down = Some(key.to_owned());
        }
        self.held = Some(key.to_owned());
        true
    }

    /// A key let go of: the button it pressed.
    pub fn up(&mut self, e: &KeyUpEvent, window: &Window) -> Option<Stop> {
        let key = &e.keystroke.key;
        self.held.take_if(|held| held == key);
        let down = self.down.take()?;
        (down == *key && !e.keystroke.modifiers.modified()).then(|| self.on(window)).flatten()
    }

    /// The mouse was used: what is pressed next is not for the button the
    /// keyboard was on. The focus goes with it, or the ring would stay there.
    pub fn let_go(&mut self, home: &FocusHandle, window: &mut Window, cx: &mut App) {
        (self.at, self.down, self.held) = (None, None, None);
        if !home.is_focused(window) {
            home.focus(window, cx);
        }
    }

    /// As when the request came up, but for the time.
    fn sleep(&mut self, home: &FocusHandle, window: &mut Window, cx: &mut App) {
        self.awake = false;
        self.let_go(home, window, cx);
    }

    /// The window was left or come back to: the request comes up anew.
    pub fn window_left(&mut self, home: &FocusHandle, window: &mut Window, cx: &mut App) {
        self.last = cx.background_executor().now();
        self.sleep(home, window, cx);
    }
}

/// Whether the dialog has a use for `key`: Tab and Shift+Tab, and Enter, Space
/// and the scroll keys with no modifier.
fn ours(key: &Keystroke) -> bool {
    let (m, name) = (&key.modifiers, key.key.as_str());
    match name {
        "tab" => !(m.control || m.alt || m.platform || m.function),
        "enter" | "space" => !m.modified(),
        _ => !m.modified() && kit::is_scroll_key(name),
    }
}

/// The button after `at`, round past the last. From none it is the no, on
/// Shift+Tab too: a person switches a chat's mode with that.
fn step(at: Option<Stop>, forward: bool, open: bool) -> Stop {
    match (at, forward) {
        (None, _) => Stop::Deny,
        (Some(Stop::Deny), true) | (Some(Stop::Close), false) if open => Stop::Allow,
        (Some(Stop::Deny), _) => Stop::Close,
        (Some(Stop::Allow), true) => Stop::Close,
        (Some(Stop::Allow | Stop::Close), _) => Stop::Deny,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_goes_round_the_buttons_and_passes_a_closed_yes() {
        let round = |forward, open| {
            let mut at = None;
            (0..4)
                .map(|_| {
                    at = Some(step(at, forward, open));
                    at.unwrap()
                })
                .collect::<Vec<_>>()
        };
        use Stop::*;
        assert_eq!(round(true, true), [Deny, Allow, Close, Deny]);
        assert_eq!(round(false, true), [Deny, Close, Allow, Deny]);
        assert_eq!(round(true, false), [Deny, Close, Deny, Close]);
        assert_eq!(round(false, false), [Deny, Close, Deny, Close]);
    }
}

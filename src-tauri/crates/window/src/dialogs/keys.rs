//! A question whose yes gives something, under the keyboard: Tab and
//! Shift+Tab go round its buttons, Enter and Space press the one the keyboard
//! is on, and the arrows, Page Up, Page Down, Home and End scroll what it asks
//! about. Every such question that can come up under somebody's hands, or that
//! has to be read first, goes by it: a helper's request and a chat's changes
//! (approval.rs), a Docker request (held.rs), and the version of a shared hook
//! (library/view/shared.rs). It has a `Keys`, tells that how it stands with each
//! frame (`Keys::drawn`), and puts the element that holds its keyboard `under`
//! it.
//!
//! A request can come up under the hands of someone who types for a chat, so
//! the keyboard sleeps until they have stopped:
//! - it is asleep when a request comes up, each with a `Keys` of its own, and
//!   wakes once no key has gone down for `QUIET` since. Asleep, every key but
//!   Esc does nothing and starts that time again;
//! - awake, it starts on no button. Tab comes to the no first, from either
//!   side, and passes the yes while that is closed;
//! - a yes takes a press only when no key at all, Tab and the scroll keys
//!   too, went down in the `QUIET` before it. A press is one key gone down
//!   afresh and let go of on the same button: a held one is none;
//! - a key that is none of the dialog's, one that a binding of the window's takes
//!   included, takes the keyboard off the buttons and puts it to sleep, and so
//!   does the repeat of a key that did not go down while it was awake, a key
//!   that goes to something else, as a dialog over this one, and a window that
//!   was left.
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
use gpui::{
    App, AppContext, Context, Entity, FocusHandle, InteractiveElement, KeyDownEvent, KeyUpEvent, Keystroke, ScrollHandle, Subscription,
    Window,
};
use std::time::{Duration, Instant};

/// How long no key goes down before the keyboard wakes, and before a press of
/// the yes.
const QUIET: Duration = Duration::from_millis(500);

/// The buttons, in Tab's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    Deny,
    Allow,
    /// A second yes, which gives more.
    Remember,
    Close,
}

impl Stop {
    /// The no and the close box, with the `yes` between them that take a click.
    pub fn with(yes: impl IntoIterator<Item = Stop>) -> Vec<Stop> {
        [Stop::Deny].into_iter().chain(yes).chain([Stop::Close]).collect()
    }

    /// It is a yes.
    pub fn gives(self) -> bool {
        matches!(self, Stop::Allow | Stop::Remember)
    }
}

pub(crate) struct Keys {
    /// The dialog's own focus, which has the keyboard while no button does.
    pub home: FocusHandle,
    /// What it asks about.
    pub scroll: ScrollHandle,
    pub deny: FocusHandle,
    pub allow: FocusHandle,
    pub remember: FocusHandle,
    pub close: FocusHandle,
    /// The buttons there are to press, as last drawn.
    stops: Vec<Stop>,
    /// The button Tab brought the keyboard to. A click brings it to none.
    at: Option<Stop>,
    awake: bool,
    /// Set as the dialog is first drawn: every key gone down in its window, and
    /// that window left or come back to.
    hears: Option<[Subscription; 2]>,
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
    /// For the dialog whose context this is: it is drawn again at each key.
    pub fn new<V: 'static>(home: FocusHandle, scroll: ScrollHandle, cx: &mut Context<V>) -> Entity<Keys> {
        let keys = cx.new(|cx| Keys {
            home,
            scroll,
            deny: cx.focus_handle(),
            allow: cx.focus_handle(),
            remember: cx.focus_handle(),
            close: cx.focus_handle(),
            stops: Vec::new(),
            at: None,
            awake: false,
            hears: None,
            last: cx.background_executor().now(),
            rested: false,
            held: None,
            down: None,
        });
        cx.observe(&keys, |_, _, cx| cx.notify()).detach();
        keys
    }

    fn handle(&self, stop: Stop) -> &FocusHandle {
        match stop {
            Stop::Deny => &self.deny,
            Stop::Allow => &self.allow,
            Stop::Remember => &self.remember,
            Stop::Close => &self.close,
        }
    }

    /// The button the keyboard is on.
    pub fn on(&self, window: &Window) -> Option<Stop> {
        self.at.filter(|stop| self.handle(*stop).is_focused(window))
    }

    /// Whether the focus, and so the ring, is on a button.
    pub fn ringed(&self, window: &Window) -> bool {
        [&self.deny, &self.allow, &self.remember, &self.close].iter().any(|stop| stop.is_focused(window))
    }

    /// The dialog is drawn: nobody saw it before the first time. `stops`: its
    /// buttons that take a click now, in Tab's order.
    pub fn drawn(&mut self, stops: impl IntoIterator<Item = Stop>, window: &mut Window, cx: &mut Context<Self>) {
        self.stops = stops.into_iter().collect();
        if self.hears.is_none() {
            self.last = cx.background_executor().now();
            let (this, own) = (cx.weak_entity(), window.window_handle());
            // A key that a binding takes is no less typed for something else.
            let keys = cx.intercept_keystrokes(move |e, window, cx| {
                if window.window_handle() == own {
                    let age = crate::diagnostics::keys::message_age();
                    let _ = this.update(cx, |k, cx| k.heard(&e.keystroke, age, window, cx));
                }
            });
            // The end of a key pressed here may go to another window, and that
            // of one pressed there come here.
            let left = cx.observe_window_activation(window, |k, window, cx| k.window_left(window, cx));
            self.hears = Some([keys, left]);
        }
        // A dialog that was over this one gave the focus back to the button it
        // took it from.
        if self.at.is_none() && self.ringed(window) {
            let home = self.home.clone();
            window.defer(cx, move |window, cx| home.focus(window, cx));
        }
    }

    /// Any key gone down in the window `age` ago, before a binding or a control
    /// has it.
    fn heard(&mut self, key: &Keystroke, age: Duration, window: &mut Window, cx: &mut App) {
        let now = cx.background_executor().now();
        let pressed = now.checked_sub(age).unwrap_or(now);
        self.rested = pressed.saturating_duration_since(self.last) >= QUIET;
        self.last = self.last.max(pressed);
        self.awake |= self.rested;
        // A binding of the window's may take it: `down` then never has it.
        if !ours(key) || !self.home.contains_focused(window, cx) {
            self.sleep(window, cx);
        }
    }

    /// A key gone down, `heard` already, before any control has it. True: it
    /// was the dialog's, which has done with it.
    fn down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // The ring, and what was scrolled.
        cx.notify();
        self.down = None;
        let (ours, key) = (ours(&e.keystroke), e.keystroke.key.as_str());
        let goes_on = self.held.as_deref() == Some(key);
        if !self.awake || !ours || e.is_held && !goes_on {
            self.sleep(window, cx);
            return ours;
        }
        let at = self.on(window);
        if key == "tab" {
            self.at = step(&self.stops, at, !e.keystroke.modifiers.shift);
            self.at.map_or(&self.home, |next| self.handle(next)).clone().focus(window, cx);
        } else if kit::is_scroll_key(key) {
            kit::scroll_key(&self.scroll, key);
        } else if !goes_on && at.is_some_and(|at| self.stops.contains(&at) && (!at.gives() || self.rested)) {
            self.down = Some(key.to_owned());
        }
        self.held = Some(key.to_owned());
        true
    }

    /// A key let go of: the button it pressed. One that is pressed may close,
    /// so the focus does not stay there.
    fn up(&mut self, e: &KeyUpEvent, window: &mut Window, cx: &mut App) -> Option<Stop> {
        let key = &e.keystroke.key;
        self.held.take_if(|held| held == key);
        let down = self.down.take()?;
        let on = self.on(window).filter(|on| self.stops.contains(on));
        let pressed = on.filter(|_| down == *key && !e.keystroke.modifiers.modified())?;
        self.let_go(window, cx);
        Some(pressed)
    }

    /// The keyboard is on no button any more. The focus goes with it, or the
    /// ring would stay there; what else has it, as a dialog over this one, keeps
    /// it.
    fn let_go(&mut self, window: &mut Window, cx: &mut App) {
        (self.at, self.down, self.held) = (None, None, None);
        if self.ringed(window) {
            self.home.focus(window, cx);
        }
    }

    /// The mouse was used: what is pressed next is not for the button the
    /// keyboard was on.
    fn mouse_used(&mut self, window: &mut Window, cx: &mut App) {
        self.let_go(window, cx);
        self.home.focus(window, cx);
        // Else the button under the pointer takes the focus, and shows the ring
        // at the next key.
        window.prevent_default();
    }

    /// As when the request came up, but for the time.
    fn sleep(&mut self, window: &mut Window, cx: &mut App) {
        self.awake = false;
        self.let_go(window, cx);
    }

    /// The window was left or come back to: the request comes up anew.
    fn window_left(&mut self, window: &mut Window, cx: &mut App) {
        self.last = cx.background_executor().now();
        self.sleep(window, cx);
    }
}

/// `el`, the element that `Keys::home` is the focus of, with its keys; `press`
/// does what a click on the button does. Its key context has to hold
/// `ROUND_CONTEXT`, or the component root takes Tab first.
pub(crate) fn under<E: InteractiveElement>(el: E, keys: &Entity<Keys>, press: impl Fn(Stop, &mut Window, &mut App) + 'static) -> E {
    let (down, up, mouse) = (keys.clone(), keys.clone(), keys.clone());
    el.capture_key_down(move |e, window, cx| {
        if down.update(cx, |k, cx| k.down(e, window, cx)) {
            cx.stop_propagation();
        }
    })
    .capture_key_up(move |e, window, cx| {
        if let Some(stop) = up.update(cx, |k, cx| k.up(e, window, cx)) {
            cx.stop_propagation();
            press(stop, window, cx);
        }
    })
    .capture_any_mouse_down(move |_, window, cx| mouse.update(cx, |k, cx| k.mouse_used(window, cx)))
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

/// The button after `at`, round past the last. From none it is the first, the
/// no, on Shift+Tab too: a person switches a chat's mode with that.
fn step(stops: &[Stop], at: Option<Stop>, forward: bool) -> Option<Stop> {
    let Some(i) = stops.iter().position(|stop| Some(*stop) == at) else { return stops.first().copied() };
    Some(stops[(i + if forward { 1 } else { stops.len() - 1 }) % stops.len()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_goes_round_the_buttons_and_passes_a_closed_yes() {
        let round = |forward, stops: &[Stop]| {
            let mut at = None;
            (0..5)
                .map(|_| {
                    at = step(stops, at, forward);
                    at.unwrap()
                })
                .collect::<Vec<_>>()
        };
        use Stop::*;
        assert_eq!(round(true, &[Deny, Allow, Close]), [Deny, Allow, Close, Deny, Allow]);
        assert_eq!(round(false, &[Deny, Allow, Close]), [Deny, Close, Allow, Deny, Close]);
        assert_eq!(round(true, &[Deny, Allow, Remember, Close]), [Deny, Allow, Remember, Close, Deny]);
        assert_eq!(round(false, &[Deny, Allow, Remember, Close]), [Deny, Close, Remember, Allow, Deny]);
        for forward in [true, false] {
            assert_eq!(round(forward, &[Deny, Close]), [Deny, Close, Deny, Close, Deny]);
        }
        assert_eq!(step(&[Deny, Close], Some(Allow), true), Some(Deny), "one that closed under the keyboard");
        assert_eq!(step(&[], Some(Allow), true), None);
    }
}

//! Motion under ADR-0036: short animations an event starts and that end by
//! themselves, so an idle window still draws nothing. gpui renders them at
//! their end at once where `App::reduce_motion` is set (by the desktop
//! host in the app, and by the screenshot harness);
//! tests get still frames by default.

use crate::scale::u;
use gpui::{Animation, AnimationExt, AnyElement, App, ElementId, IntoElement, Styled, ease_out_quint};
use std::time::Duration;

/// The kit's curves (the mockups' "Motion" table): CSS's cubic-bezier, from
/// 0 to 1, as `y` of the `x` given.
#[derive(Clone, Copy, Debug)]
pub struct Curve(f32, f32, f32, f32);

/// Movement and fades: cubic-bezier(.2, .7, .2, 1).
pub const EASE_OUT: Curve = Curve(0.2, 0.7, 0.2, 1.);
/// Pops and swells, about 8% of overshoot: cubic-bezier(.34, 1.56, .64, 1).
pub const SPRING: Curve = Curve(0.34, 1.56, 0.64, 1.);
/// Presses and closings.
pub const EASE_IN: Curve = Curve(0.42, 0., 1., 1.);

impl Curve {
    /// The curve's value at time `t` (0 to 1), by Newton's method on `x(s)`.
    pub fn at(self, t: f32) -> f32 {
        let t = t.clamp(0., 1.);
        let Curve(x1, y1, x2, y2) = self;
        let bez = |a: f32, b: f32, s: f32| 3. * a * (1. - s).powi(2) * s + 3. * b * (1. - s) * s * s + s.powi(3);
        let dbez = |a: f32, b: f32, s: f32| 3. * a * (1. - s).powi(2) + 6. * (b - a) * (1. - s) * s + 3. * (1. - b) * s * s;
        let mut s = t;
        for _ in 0..8 {
            let err = bez(x1, x2, s) - t;
            let d = dbez(x1, x2, s);
            if err.abs() < 1e-4 || d.abs() < 1e-5 {
                break;
            }
            s -= err / d;
        }
        bez(y1, y2, s.clamp(0., 1.))
    }
}

/// Whether motion is off: the person asked for it so (`App::reduce_motion`),
/// or the tests, which take frames as they stand.
pub fn still(cx: &App) -> bool {
    skip_in_tests() || cx.reduce_motion()
}

fn skip_in_tests() -> bool {
    #[cfg(test)]
    {
        !TEST_MOTION.get()
    }
    #[cfg(not(test))]
    false
}

#[cfg(test)]
thread_local! {
    static TEST_MOTION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) fn with_motion(f: impl FnOnce()) {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_MOTION.set(self.0);
        }
    }

    let _restore = Restore(TEST_MOTION.replace(true));
    f();
}

/// How long a dialog, a sheet or a panel takes to come in.
const COME_IN: Duration = Duration::from_millis(180);

/// How far it travels as it comes in, at 100%.
const TRAVEL: f32 = 10.;

/// `el` coming in once, as it first appears under `id`: fading in while it
/// settles into its place from `TRAVEL` above (`from_below`: below). By a
/// margin, which moves an element laid out in the flow and one placed
/// absolutely alike.
pub fn come_in<E: IntoElement + Styled + 'static>(id: impl Into<ElementId>, from_below: bool, el: E) -> AnyElement {
    if skip_in_tests() {
        return el.into_any_element();
    }
    el.with_animation(id, Animation::new(COME_IN).with_easing(ease_out_quint()), move |el, d| {
        let off = -u(TRAVEL * (1. - d));
        let el = el.opacity(d);
        if from_below { el.mb(off) } else { el.mt(off) }
    })
    .into_any_element()
}

/// `el` fading in once, as it first appears under `id`, where it is: for a
/// layer whose place is the whole window (a dialog over its scrim).
pub fn fade_in<E: IntoElement + Styled + 'static>(id: impl Into<ElementId>, el: E) -> AnyElement {
    if skip_in_tests() {
        return el.into_any_element();
    }
    el.with_animation(id, Animation::new(COME_IN).with_easing(ease_out_quint()), |el, d| el.opacity(d)).into_any_element()
}

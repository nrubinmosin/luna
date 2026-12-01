//! Motion under ADR-0036: short animations an event starts and that end by
//! themselves, so an idle window still draws nothing. gpui renders them at
//! their end at once where `App::reduce_motion` is set (the shots set it);
//! the tests, which take frames as they stand, get none at all.

use crate::scale::u;
use gpui::{Animation, AnimationExt, AnyElement, ElementId, IntoElement, Styled, ease_out_quint};
use std::time::Duration;

/// How long a dialog, a sheet or a panel takes to come in.
const COME_IN: Duration = Duration::from_millis(180);

/// How far it travels as it comes in, at 100%.
const TRAVEL: f32 = 10.;

/// `el` coming in once, as it first appears under `id`: fading in while it
/// settles into its place from `TRAVEL` above (`from_below`: below). By a
/// margin, which moves an element laid out in the flow and one placed
/// absolutely alike.
pub fn come_in<E: IntoElement + Styled + 'static>(id: impl Into<ElementId>, from_below: bool, el: E) -> AnyElement {
    if cfg!(test) {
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
    if cfg!(test) {
        return el.into_any_element();
    }
    el.with_animation(id, Animation::new(COME_IN).with_easing(ease_out_quint()), |el, d| el.opacity(d)).into_any_element()
}

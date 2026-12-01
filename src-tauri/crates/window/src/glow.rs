//! A glossy control's answer to the pointer (ADR-0036): under the pointer
//! its glass brightens, held down it darkens, each easing in and out over
//! `EASE` rather than switching, as an Aqua button did. gpui's own hover and
//! active styles switch at once and have no transitions, so this is an
//! element of its own, laid over the face as its last child.
//!
//! It asks for frames only while a change eases, and draws only on a change
//! of hover or press: an idle window still draws nothing. Where
//! `App::reduce_motion` is set, and in the tests, a change shows at once.
//! It handles no click itself; the control's own handlers stay where they
//! are, and its hitbox lets every event through. Its state is keyed by the
//! nearest element with an id above it: the `div().id(..)` a control is
//! put in for its click.

use gpui::{
    App, Bounds, DispatchPhase, Edges, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, IntoElement,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Position, Style, Window, fill, hsla, px,
};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How long a change of hover or press takes to show in full.
const EASE: Duration = Duration::from_millis(120);

/// The glow over a face of rounding `radius`: the face's last child, the
/// face `relative`.
pub fn glow(radius: Pixels) -> Glow {
    Glow { radius }
}

pub struct Glow {
    radius: Pixels,
}

impl IntoElement for Glow {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

/// Where a control's glow stands, kept from frame to frame.
#[derive(Default)]
struct State {
    /// How lit (0 to 1) and how darkened, as last drawn.
    lit: f32,
    held: f32,
    /// When they were last moved, so the next frame moves them by the time
    /// between; None once both stand where they are headed.
    at: Option<Instant>,
    /// Pressed on it and not yet let go, set by the listeners.
    pressed: Rc<Cell<bool>>,
}

/// `from` moved toward `to` by `step`, not past it.
fn toward(from: f32, to: f32, step: f32) -> f32 {
    if from < to { (from + step).min(to) } else { (from - step).max(to) }
}

impl Element for Glow {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some("glow".into())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            position: Position::Absolute,
            inset: Edges { top: px(0.).into(), right: px(0.).into(), bottom: px(0.).into(), left: px(0.).into() },
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Hitbox {
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(id) = id else { return };
        let hovered = hitbox.is_hovered(window);
        let at_once = cfg!(test) || cx.reduce_motion();
        let radius = self.radius;
        let pressed = window.with_element_state(id, |state: Option<State>, window| {
            let mut s = state.unwrap_or_default();
            let (to_lit, to_held) = (if hovered { 1. } else { 0. }, if s.pressed.get() { 1. } else { 0. });
            let now = Instant::now();
            let step = match (at_once, s.at) {
                (true, _) => 1.,
                (false, Some(at)) => (now - at).as_secs_f32() / EASE.as_secs_f32(),
                // A change starts here: it moves from the next frame on.
                (false, None) => 0.,
            };
            s.lit = toward(s.lit, to_lit, step);
            s.held = toward(s.held, to_held, step);
            let settled = s.lit == to_lit && s.held == to_held;
            s.at = (!settled).then_some(now);
            if !settled {
                window.request_animation_frame();
            }
            let mut wash = |c: Hsla| window.paint_quad(fill(bounds, c).corner_radii(radius));
            if s.lit > 0. {
                wash(hsla(0., 0., 1., 0.18 * s.lit));
            }
            if s.held > 0. {
                wash(hsla(0., 0., 0., 0.2 * s.held));
            }
            (s.pressed.clone(), s)
        });

        // A change of hover or press redraws the view the control is in,
        // which starts it easing.
        let view = window.current_view();
        let (over, was) = (hitbox.clone(), hovered);
        window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && over.is_hovered(window) != was {
                cx.notify(view);
            }
        });
        let (over, down) = (hitbox.clone(), pressed.clone());
        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture && e.button == MouseButton::Left && over.is_hovered(window) {
                down.set(true);
                cx.notify(view);
            }
        });
        window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && e.button == MouseButton::Left && pressed.get() {
                pressed.set(false);
                cx.notify(view);
            }
        });
    }
}

//! What a control does under the pointer, painted (ADR-0036): the Aqua gel
//! of a button, a pill, a list row's selection bar, a tonal step
//! under the pointer, a field's well, a checkbox, a radio, a toggle, a
//! caret, a status dot, a window control's glyph. gpui's own
//! hover and active styles switch at once and have no transitions, so this
//! is an element of its own, the face's first child: it paints the face and
//! eases it from hover to press and back over the mockups' durations and
//! curves (motion.rs: the kit's "Motion" table), and the label, a later
//! child, draws over it.
//!
//! It asks for frames only while a change eases, and draws only on a change
//! of hover or press: an idle window still draws nothing. Where
//! `App::reduce_motion` is set, and in the tests, a change shows at once.
//! It handles no click itself; the control's own handlers stay where they
//! are, and its hitbox lets every event through. Its state is keyed by the
//! nearest element with an id above it: the `div().id(..)` a control is
//! put in for its click.

use crate::kit::Control;
use crate::kit::paint::{Gel, bar_edges, mix, shadow, vgrad};
use crate::motion;
use crate::scale::u;
use crate::theme::gb;
use gpui::{
    App, Bounds, BoxShadow, ContentMask, Corners, DispatchPhase, Edges, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point, Position, Style,
    Window, fill, hsla, point, px, quad, size, transparent_black,
};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

/// How much of a face that takes no click is painted.
pub(crate) const OFF: f32 = 0.45;
/// How much of an empty box's line is left where it takes no click.
const OFF_LINE: f32 = 0.7;

/// What the face is.
#[derive(Clone, Debug)]
pub enum Look {
    /// An Aqua lozenge.
    Gel(Gel),
    /// A tonal step under the pointer, in `color`.
    Wash(Hsla),
    /// A source list's row: the selection bar when `selected` (in `top` and
    /// `bottom`: the gel's blues or the inactive window's grays), and under
    /// the pointer otherwise `hover`, a tonal step; `ring` inside its edge
    /// while the keyboard is on it (`Face::focus`).
    Bar {
        top: Hsla,
        bottom: Hsla,
        hover: Hsla,
        selected: bool,
        active: bool,
        ring: Hsla,
    },
    /// A sunken field: `glow` round it under the pointer, and the focus ring
    /// and its glow while what is typed goes there (`Face::focus`).
    Well {
        well: Hsla,
        sunk: Vec<BoxShadow>,
        glow: Hsla,
        ring: (Hsla, Hsla),
    },
    /// A checkbox or a radio: a sunken well, or the blue gel with a drawn
    /// mark when `on`; `dash`, a bar across the well while it is off.
    Mark {
        round: bool,
        on: bool,
        gel: Gel,
        well: Hsla,
        sunk: Vec<BoxShadow>,
        ring: Hsla,
        mark: Hsla,
        dash: Option<Hsla>,
    },
    /// A toggle: a sunken track and a knob that slides, the blue gel behind
    /// it when on.
    #[cfg_attr(not(feature = "shots"), allow(dead_code))]
    Switch {
        on: bool,
        gel: Gel,
        well: Hsla,
        sunk: Vec<BoxShadow>,
        ring: Hsla,
    },
    /// A caret that turns half round when `open`.
    Caret {
        open: bool,
        color: Hsla,
    },
    /// A status dot in its soft halo, `edge` a thin line round it on a gel;
    /// or a hollow ring.
    Dot {
        color: Hsla,
        edge: Option<Hsla>,
    },
    Hollow(Hsla),
    /// A window control: its glyph from `fg` to `lit` as its face comes in,
    /// in `back`, and in `held` while pressed.
    Control {
        which: Control,
        maximized: bool,
        fg: Hsla,
        lit: Hsla,
        back: Hsla,
        held: Hsla,
    },
}

/// Whether what a well is for has the keyboard.
pub type Focused = Rc<dyn Fn(&Window, &App) -> bool>;

/// A state a face is drawn in whatever the pointer does: the gallery's.
#[cfg(feature = "shots")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pose {
    Hover,
    Press,
    Focus,
}

#[cfg(feature = "shots")]
thread_local! {
    static POSE: Cell<Option<Pose>> = const { Cell::new(None) };
}

/// What `f` builds, its faces held in `pose`.
#[cfg(feature = "shots")]
pub fn posed<R>(pose: Pose, f: impl FnOnce() -> R) -> R {
    let before = POSE.replace(Some(pose));
    let built = f();
    POSE.set(before);
    built
}

#[cfg(feature = "shots")]
pub(crate) fn pose() -> Option<Pose> {
    POSE.get()
}

/// Whether what is being built is to look as under the pointer: never but in
/// the gallery. For the looks gpui's own hover style gives.
pub(crate) fn posed_lit() -> bool {
    #[cfg(feature = "shots")]
    return matches!(pose(), Some(Pose::Hover | Pose::Press));
    #[cfg(not(feature = "shots"))]
    false
}

/// The face, built by `gel`, `wash`, ... and put as the first child of a
/// `relative` element.
pub struct Face {
    look: Look,
    radius: Pixels,
    /// The gloss's top corners.
    hr: Pixels,
    /// The gloss's inset from each side, a fraction of the width.
    inset: f32,
    interactive: bool,
    /// How far past its edges it answers the pointer.
    reach: Edges<Pixels>,
    /// A pill's swell: how much bigger under the pointer, and
    /// how big held, as scales.
    swell: Option<(f32, f32)>,
    enabled: bool,
    /// The face has just been chosen: it pops (segments).
    pop: Option<bool>,
    focused: Option<Focused>,
    #[cfg(feature = "shots")]
    pose: Option<Pose>,
}

fn face(look: Look, radius: Pixels) -> Face {
    Face {
        look,
        radius,
        hr: u(4.),
        inset: 0.04,
        interactive: false,
        reach: Edges::default(),
        swell: None,
        enabled: true,
        pop: None,
        focused: None,
        #[cfg(feature = "shots")]
        pose: pose(),
    }
}

/// An Aqua lozenge of rounding `radius`.
pub fn gel(g: Gel, radius: Pixels) -> Face {
    face(Look::Gel(g), radius)
}

/// A tonal step in `color` while the pointer is over it.
pub fn wash(color: Hsla, radius: Pixels) -> Face {
    face(Look::Wash(color), radius).hover()
}

/// A source list's row (see `Look::Bar`).
pub fn bar(look: Look, radius: Pixels) -> Face {
    face(look, radius).hover()
}

/// A well, a checkbox, a radio, a toggle, a caret, a dot or a window
/// control's glyph.
pub fn drawn(look: Look, radius: Pixels) -> Face {
    face(look, radius)
}

impl Face {
    /// It answers the pointer: lit under it, held down while pressed.
    pub fn hover(mut self) -> Self {
        self.interactive = self.enabled;
        self
    }

    /// Lit by the pointer this far past its edges too, where the control's
    /// click is taken there.
    pub fn reach(mut self, reach: Edges<Pixels>) -> Self {
        self.reach = reach;
        self
    }

    /// A pill: it swells under the pointer instead of lifting.
    pub fn swell(mut self) -> Self {
        self.swell = Some((1.06, 0.95));
        self
    }

    /// Gray and inert where not.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        if !enabled {
            self.interactive = false;
        }
        self
    }

    /// The gloss's top corners, where they are not a button's.
    pub fn gloss_radius(mut self, hr: Pixels) -> Self {
        self.hr = hr;
        self
    }

    /// Ringed while `focused` says so (a well, a row).
    pub fn focus(mut self, focused: Focused) -> Self {
        self.focused = Some(focused);
        self
    }

    /// Pops when it turns from not chosen to `on` (a segment, a mark).
    pub fn pops(mut self, on: bool) -> Self {
        self.pop = Some(on);
        self
    }
}

/// Where a face stands, kept from frame to frame.
#[derive(Default)]
struct State {
    /// How lit (0 to 1) and how held, as last drawn.
    lit: f32,
    held: f32,
    /// How far in the focus ring is.
    focus: f32,
    /// How far a toggle's knob or a caret has turned toward on.
    pos: f32,
    /// How far a pop has come (1: none under way), and whether it was on.
    pop: f32,
    was_on: Option<bool>,
    /// When they were last moved, so the next frame moves them by the time
    /// between; None once all stand where they are headed.
    at: Option<Instant>,
    /// Pressed on it and not yet let go, set by the listeners.
    pressed: Rc<Cell<bool>>,
}

/// `from` moved toward `to` by `step`, not past it.
fn toward(from: f32, to: f32, step: f32) -> f32 {
    if from < to { (from + step).min(to) } else { (from - step).max(to) }
}

/// A duration's share of `dt`.
fn share(dt: f32, ms: f32) -> f32 {
    dt / (ms / 1000.)
}

/// How long a face takes to light and to dim: a gel 140 ms, a pill's swell
/// 160 and a row's step 100.
fn lit_ms(look: &Look, swell: bool) -> f32 {
    match look {
        Look::Gel(_) if swell => 160.,
        Look::Gel(_) => 140.,
        Look::Wash(_) => 100.,
        Look::Bar { .. } => 100.,
        _ => 120.,
    }
}

impl Element for Face {
    type RequestLayoutState = ();
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        // A segment changes from a wash to a gel in the same slot. Keep
        // the old selection state so that becoming chosen can pop.
        if self.pop.is_some() {
            return Some("segment-face".into());
        }
        Some(
            match &self.look {
                Look::Gel(_) if !self.interactive => return None,
                Look::Dot { .. } | Look::Hollow(_) => return None,
                Look::Gel(_) => "gel-face",
                Look::Wash(_) => "wash-face",
                Look::Bar { .. } => "row-face",
                Look::Well { .. } => "well-face",
                Look::Control { .. } => "control-face",
                Look::Mark { .. } => "mark-face",
                Look::Switch { .. } => "switch-face",
                Look::Caret { .. } => "caret-face",
            }
            .into(),
        )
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
    ) -> Option<Hitbox> {
        self.interactive.then(|| window.insert_hitbox(bounds.extend(self.reach), HitboxBehavior::Normal))
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Option<Hitbox>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let alpha = if self.enabled { 1. } else { OFF };
        #[cfg(feature = "shots")]
        if let Some(pose) = self.pose {
            let is = |p: Pose| if pose == p { 1. } else { 0. };
            let on = matches!(&self.look, Look::Mark { on: true, .. } | Look::Switch { on: true, .. } | Look::Caret { open: true, .. });
            // A press is made with the pointer on it.
            let lit = is(Pose::Hover) + is(Pose::Press);
            let e = Eased { lit, held: is(Pose::Press), focus: is(Pose::Focus), pos: if on { 1. } else { 0. }, pop: 1., raw_lit: lit };
            paint(window, bounds, &self.look, self.radius, self.hr, self.inset, self.swell, alpha, e);
            return;
        }
        let Some(id) = id else {
            let rest = Eased { lit: 0., held: 0., focus: 0., pos: 0., pop: 1., raw_lit: 0. };
            paint(window, bounds, &self.look, self.radius, self.hr, self.inset, self.swell, alpha, rest);
            return;
        };
        let hovered = hitbox.as_ref().is_some_and(|h| h.is_hovered(window));
        let at_once = motion::still(cx);
        let toggled = match &self.look {
            Look::Mark { on, .. } | Look::Switch { on, .. } | Look::Caret { open: on, .. } => Some(*on),
            _ => self.pop,
        };
        let focused = self.focused.as_ref().is_some_and(|f| f(window, cx));
        let swell = self.swell;
        let ms = lit_ms(&self.look, swell.is_some());
        let look = self.look.clone();
        let (radius, hr, inset) = (self.radius, self.hr, self.inset);
        let pressed = window.with_element_state(id, |state: Option<State>, window| {
            let mut s = state.unwrap_or_default();
            if s.pop == 0. && s.was_on.is_none() {
                s.pop = 1.;
            }
            let (to_lit, to_held) = (if hovered { 1. } else { 0. }, if s.pressed.get() { 1. } else { 0. });
            let to_focus = if focused { 1. } else { 0. };
            let to_pos = if toggled == Some(true) { 1. } else { 0. };
            // A face that turns on pops; one that first appears on does not.
            match (s.was_on, toggled) {
                (Some(false), Some(true)) if !at_once => s.pop = 0.,
                (None, Some(on)) => s.pos = if on { 1. } else { 0. },
                _ => {}
            }
            s.was_on = toggled.or(s.was_on);
            let now = Instant::now();
            let dt = match (at_once, s.at) {
                (true, _) => f32::INFINITY,
                (false, Some(at)) => (now - at).as_secs_f32(),
                // A change starts here: it moves from the next frame on.
                (false, None) => 0.,
            };
            let down = to_held > s.held;
            s.lit = toward(s.lit, to_lit, share(dt, ms));
            s.held = toward(s.held, to_held, share(dt, if down { 60. } else { 140. }));
            s.focus = toward(s.focus, to_focus, share(dt, 120.));
            s.pos = toward(s.pos, to_pos, share(dt, if matches!(look, Look::Caret { .. }) { 180. } else { 160. }));
            s.pop = toward(s.pop, 1., share(dt, 200.));
            let settled = s.lit == to_lit && s.held == to_held && s.focus == to_focus && s.pos == to_pos && s.pop == 1.;
            s.at = (!settled).then_some(now);
            if !settled {
                window.request_animation_frame();
            }
            let ease = Eased {
                lit: if swell.is_some() { motion::SPRING.at(s.lit) } else { motion::EASE_OUT.at(s.lit) },
                held: if down { motion::EASE_IN.at(s.held) } else { motion::EASE_OUT.at(s.held) },
                focus: motion::EASE_OUT.at(s.focus),
                pos: motion::SPRING.at(s.pos),
                pop: s.pop,
                raw_lit: s.lit,
            };
            paint(window, bounds, &look, radius, hr, inset, swell, alpha, ease);
            (s.pressed.clone(), s)
        });

        let Some(hitbox) = hitbox.as_ref() else { return };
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

/// The eased amounts a frame is painted with.
#[derive(Clone, Copy)]
struct Eased {
    /// Under the pointer, on the curve (a spring's may pass 1).
    lit: f32,
    /// Held down.
    held: f32,
    /// With the keyboard.
    focus: f32,
    /// A knob's or a caret's way toward on, on the spring.
    pos: f32,
    /// A pop's progress.
    pop: f32,
    /// `lit` before its curve.
    raw_lit: f32,
}

fn white(a: f32) -> Hsla {
    hsla(0., 0., 1., a)
}

fn black(a: f32) -> Hsla {
    hsla(0., 0., 0., a)
}

/// The drop shadows of `shadows` under `b`, rounded by `radius`, each one's
/// corners growing with its spread as CSS's do: gpui keeps the element's own
/// rounding, which squares the halo of a small round thing.
fn drop_shadows(window: &mut Window, b: Bounds<Pixels>, radius: Pixels, shadows: &[BoxShadow]) {
    for s in shadows.iter().filter(|s| !s.inset) {
        let r = if radius > px(0.) { (radius + s.spread_radius).max(px(0.)) } else { px(0.) };
        window.paint_drop_shadows(b.dilate(s.spread_radius), Corners::all(r), &[BoxShadow { spread_radius: px(0.), ..*s }]);
    }
}

/// A sunken face: its ring and lower lip, the well, the shade inside its top.
fn sunken(window: &mut Window, b: Bounds<Pixels>, radius: Pixels, well: Hsla, sunk: &[BoxShadow], alpha: f32) {
    let radii = Corners::all(radius);
    if alpha < 1. {
        // A drop shadow is painted under the whole face and would show
        // through a faint one: its shade inside is left, and its line is
        // drawn as a border, or an empty box could not be seen.
        let inside: Vec<_> = sunk.iter().filter(|s| s.inset).map(|s| BoxShadow { color: s.color.opacity(alpha), ..*s }).collect();
        window.paint_quad(fill(b, well.opacity(alpha)).corner_radii(radii));
        window.paint_inset_shadows(b, radii, &inside);
        if let Some(line) = sunk.iter().find(|s| !s.inset && s.blur_radius == px(0.) && s.spread_radius > px(0.)) {
            let edge = quad(b, radii, transparent_black(), line.spread_radius, line.color.opacity(OFF_LINE), Default::default());
            window.paint_quad(edge);
        }
        return;
    }
    drop_shadows(window, b, radius, sunk);
    window.paint_quad(fill(b, well).corner_radii(radii));
    window.paint_inset_shadows(b, radii, sunk);
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// A pop's scale (the "pop" keyframes: .86, 1.08 at 60%, 1).
fn pop_scale(t: f32) -> f32 {
    if t >= 1. {
        1.
    } else if t < 0.6 {
        lerp(0.86, 1.08, motion::EASE_OUT.at(t / 0.6))
    } else {
        lerp(1.08, 1., motion::EASE_OUT.at((t - 0.6) / 0.4))
    }
}

/// `b` scaled by `s` about its center and moved `dy` down.
fn transformed(b: Bounds<Pixels>, s: f32, dy: Pixels) -> Bounds<Pixels> {
    let c = b.center();
    let (w, h) = (b.size.width * s, b.size.height * s);
    Bounds::new(point(c.x - w / 2., c.y - h / 2. + dy), size(w, h))
}

#[allow(clippy::too_many_arguments)]
fn paint(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    look: &Look,
    radius: Pixels,
    hr: Pixels,
    inset: f32,
    swell: Option<(f32, f32)>,
    alpha: f32,
    e: Eased,
) {
    match look {
        Look::Gel(g) => {
            let (grow, press) = swell.unwrap_or((1., 0.97));
            let rest = 1. + (grow - 1.) * e.lit;
            let s = lerp(rest, if swell.is_some() { press } else { rest * press }, e.held) * pop_scale(e.pop);
            let dy = if swell.is_some() { px(0.) } else { u(1.) * (e.held - e.lit.min(1.) * (1. - e.held)) };
            gel_face(window, transformed(bounds, s, dy), radius, hr, inset, g, e, alpha, swell.is_some());
        }
        Look::Wash(color) => {
            if e.raw_lit > 0. {
                let b = transformed(bounds, 1. - 0.03 * e.held, px(0.));
                let color = mix(*color, black(1.), 0.08 * e.held);
                window.paint_quad(fill(b, color.opacity(e.raw_lit * alpha)).corner_radii(Corners::all(radius)));
            }
        }
        Look::Bar { top, bottom, hover, selected, active, ring } => {
            let radii = Corners::all(radius);
            if *selected {
                window.paint_quad(fill(bounds, vgrad(*top, 0., *bottom, 1.)).corner_radii(radii));
                window.paint_inset_shadows(bounds, radii, &bar_edges(*active));
            } else if e.raw_lit > 0. {
                window.paint_quad(fill(bounds, hover.opacity(e.raw_lit)).corner_radii(radii));
            }
            if e.focus > 0. {
                window.paint_inset_shadows(bounds, radii, &[shadow(0., 0., 0., 1.5, ring.opacity(e.focus), true)]);
            }
        }
        Look::Well { well, sunk, glow, ring } => {
            if e.focus > 0. {
                let soft = shadow(0., 0., 9., 3., ring.1.opacity(e.focus), false);
                drop_shadows(window, bounds, radius, &[soft, shadow(0., 0., 0., 2., ring.0.opacity(e.focus), false)]);
            } else if e.raw_lit > 0. {
                drop_shadows(window, bounds, radius, &[shadow(0., 0., 10., 0., glow.opacity(e.lit), false)]);
            }
            // The focus ring stands in for the well's own.
            let radii = Corners::all(radius);
            if e.focus < 1. {
                drop_shadows(window, bounds, radius, sunk);
            }
            window.paint_quad(fill(bounds, *well).corner_radii(radii));
            window.paint_inset_shadows(bounds, radii, sunk);
        }
        Look::Dot { color, edge } => {
            let r = bounds.size.height / 2.;
            drop_shadows(window, bounds, r, &[shadow(0., 0., 0., 2., black(0.12), false)]);
            window.paint_quad(quad(
                bounds,
                Corners::all(r),
                *color,
                Edges::all(if edge.is_some() { u(1.) } else { px(0.) }),
                edge.unwrap_or(*color),
                gpui::BorderStyle::Solid,
            ));
        }
        Look::Hollow(color) => {
            let r = Corners::all(bounds.size.height / 2.);
            window.paint_quad(quad(bounds, r, hsla(0., 0., 0., 0.), Edges::all(u(1.5)), *color, gpui::BorderStyle::Solid));
        }
        Look::Control { which, maximized, fg, lit, back, held } => {
            let back = mix(*back, *held, e.held);
            window.paint_quad(fill(bounds, back.opacity(e.raw_lit)).corner_radii(Corners::all(radius)));
            control_glyph(window, bounds.center(), *which, *maximized, mix(*fg, *lit, e.raw_lit));
        }
        Look::Mark { round, on, gel, well, sunk, ring, mark, dash } => {
            let s = pop_scale(e.pop) * (1. - 0.12 * e.held);
            let b = transformed(bounds, s, px(0.));
            let radius = if *round { b.size.height / 2. } else { radius };
            if e.raw_lit > 0. {
                drop_shadows(window, b, radius, &[shadow(0., 0., 0., 4., ring.opacity(e.raw_lit * alpha), false)]);
            }
            if e.pos < 0.5 || !*on {
                sunken(window, b, radius, *well, sunk, alpha);
            } else {
                gel_face(
                    window,
                    b,
                    radius,
                    if *round { b.size.height } else { hr },
                    0.08,
                    gel,
                    Eased { lit: 0., held: 0., ..e },
                    alpha,
                    false,
                );
            }
            let t = e.pos;
            if t > 0.01 {
                paint_mark(window, b, *round, mark.opacity(alpha), t);
            } else if let Some(color) = dash {
                let (c, w, h) = (b.center(), u(8.), u(2.));
                let bar = Bounds::new(point(c.x - w / 2., c.y - h / 2.), size(w, h));
                window.paint_quad(fill(bar, color.opacity(alpha)));
            }
        }
        Look::Switch { gel, well, sunk, ring, .. } => {
            let b = bounds;
            let radius = b.size.height / 2.;
            let t = e.pos.clamp(0., 1.);
            if e.raw_lit > 0. {
                drop_shadows(window, b, radius, &[shadow(0., 0., 0., 4., ring.opacity(e.raw_lit * alpha), false)]);
            }
            if t < 1. {
                sunken(window, b, radius, *well, sunk, alpha);
            }
            if t > 0.02 {
                gel_face(window, b, radius, radius, 0.08, gel, Eased { lit: 0., held: 0., ..e }, alpha * t, false);
            }
            // The knob: 12 across (16 while pressed), sliding 16 over.
            let (knob, grow) = (u(12.), u(4.) * e.held);
            let travel = u(16.) * e.pos;
            let left = b.left() + u(2.) + travel - grow * t.min(1.);
            let k = Bounds::new(point(left, b.top() + u(2.)), size(knob + grow, knob));
            let kr = Corners::all(knob / 2.);
            window.paint_drop_shadows(k, kr, &[shadow(0., 1., 2., 0., black(0.5 * alpha), false)]);
            let light = knob_color(gb::LIGHT0);
            // Its lower half lightens as it goes on.
            let dark = mix(knob_color(gb::LIGHT4), knob_color(gb::LIGHT2), t);
            window.paint_quad(fill(k, vgrad(light.opacity(alpha), 0., dark.opacity(alpha), 1.)).corner_radii(kr));
            window.paint_inset_shadows(k, kr, &[shadow(0., 1., 0., 0., white(0.7 * alpha), true)]);
        }
        Look::Caret { color, .. } => {
            let c = bounds.center();
            let turn = std::f32::consts::PI * e.pos;
            let (sin, cos) = turn.sin_cos();
            // A triangle pointing down, turned about its center.
            let at = |x: f32, y: f32| -> Point<Pixels> {
                let (x, y) = (u(x), u(y));
                point(c.x + x * cos - y * sin, c.y + x * sin + y * cos)
            };
            let mut p = PathBuilder::fill();
            p.move_to(at(-2.8, -2.));
            p.line_to(at(2.8, -2.));
            p.line_to(at(0., 2.5));
            p.close();
            if let Ok(path) = p.build() {
                window.paint_path(path, color.opacity(alpha));
            }
        }
    }
}

/// One of the knob's two colors, light above and a gray below.
fn knob_color(hex: u32) -> Hsla {
    gpui::rgb(hex).into()
}

/// A window control's glyph about `c`, in thin lines in a box of 10.
fn control_glyph(window: &mut Window, c: Point<Pixels>, which: Control, maximized: bool, color: Hsla) {
    // A straight line takes whole device pixels, so that all are as dark.
    let sf = window.scale_factor();
    let line = px((f32::from(u(1.3)) * sf).round().max(1.) / sf);
    let snap = |v: Pixels| px((f32::from(v - line / 2.) * sf).round() / sf) + line / 2.;
    let at = |x: f32, y: f32| point(c.x + u(x - 5.), c.y + u(y - 5.));
    let fine = |x: f32, y: f32| at(x, y).map(snap);
    let mut stroke = |points: &[Point<Pixels>]| {
        let mut p = PathBuilder::stroke(line);
        for (i, &at) in points.iter().enumerate() {
            if i == 0 { p.move_to(at) } else { p.line_to(at) }
        }
        if let Ok(path) = p.build() {
            window.paint_path(path, color);
        }
    };
    // The box's outline from corner to corner, its lines' middles there.
    let outline = |window: &mut Window, from: Point<Pixels>, to: Point<Pixels>, radius: Pixels| {
        let b = Bounds::from_corners(from, to).dilate(line / 2.);
        window.paint_quad(quad(b, Corners::all(radius), hsla(0., 0., 0., 0.), Edges::all(line), color, gpui::BorderStyle::Solid));
    };
    match (which, maximized) {
        (Control::Minimize, _) => {
            let from = point(at(0.4, 5.).x, fine(0., 5.).y - line / 2.);
            window.paint_quad(fill(Bounds::new(from, size(u(9.2), line)), color).corner_radii(Corners::all(line / 2.)));
        }
        (Control::Close, _) => {
            // The lines run half their width past their ends, for the round caps.
            stroke(&[at(1., 1.), at(9., 9.)]);
            stroke(&[at(9., 1.), at(1., 9.)]);
        }
        (Control::Maximize, false) => outline(window, fine(1.5, 1.5), fine(8.5, 8.5), u(1.) + line / 2.),
        (Control::Maximize, true) => {
            let (left, corner, right) = (fine(3., 1.5), fine(8.5, 1.5), fine(8.5, 7.));
            stroke(&[point(left.x - line / 2., left.y), corner, point(right.x, right.y + line / 2.)]);
            outline(window, fine(1.5, 3.), fine(7., 8.5), line / 2.);
        }
    }
}

/// A check mark, `t` of the way drawn in (it scales up from the middle).
fn paint_mark(window: &mut Window, b: Bounds<Pixels>, round: bool, color: Hsla, t: f32) {
    let c = b.center();
    let s = t;
    if round {
        let r = b.size.width / 2. - u(4.);
        let d = Bounds::new(point(c.x - r * s, c.y - r * s), size(r * 2. * s, r * 2. * s));
        window.paint_quad(fill(d, color).corner_radii(Corners::all(r * s)));
        return;
    }
    // In a 14 px box: down-left to the bottom of the tick, up-right to its tip.
    let at = |x: f32, y: f32| point(c.x + u(x) * s, c.y + u(y) * s);
    let mut p = PathBuilder::stroke(u(2.) * s.max(0.3));
    p.move_to(at(-4.7, -0.2));
    p.line_to(at(-1.9, 2.6));
    p.line_to(at(4.3, -3.5));
    if let Ok(path) = p.build() {
        window.paint_path(path, color);
    }
}

/// The Aqua lozenge itself (kit.css's `.btn`): shadows, the rim round it, the
/// body in two halves (a step at the middle), the caustic inside the bottom
/// and the gloss, lit under the pointer and shaded while held. `swells`: a
/// pill, which keeps its glow while it is held.
#[allow(clippy::too_many_arguments)]
fn gel_face(window: &mut Window, b: Bounds<Pixels>, radius: Pixels, hr: Pixels, inset: f32, g: &Gel, e: Eased, alpha: f32, swells: bool) {
    // Whole device pixels, so that the rim meets the body at every scale.
    let sf = window.scale_factor();
    let whole = |v: Pixels| px((f32::from(v) * sf).round() / sf);
    let b = Bounds::from_corners(b.origin.map(whole), b.bottom_right().map(whole));
    // The rim and the lines inside take whole pixels too, never one more
    // than the scale asks for: rounded up they would weigh on a small face.
    let one = px((f32::from(u(1.)) * sf).floor().max(1.) / sf);
    let radius = radius.min(b.size.width / 2.).min(b.size.height / 2.);
    let radii = Corners::all(radius);
    let (lit, held) = (e.lit.clamp(0., 1.2), e.held);
    // How far its shadows have gone in.
    let sunk = if swells { 0. } else { held };
    let a = |c: Hsla| c.opacity(alpha);
    let (up, down) = if swells { (0.08, 0.93) } else { (0.07, 0.92) };
    let g = &g.lit(lerp(if g.brightens { 1. + up * lit } else { 1. }, down, held));

    // The shadows: a tight one and one tinted with its own color at rest;
    // under the pointer a deeper one and a glow in its bright color; held, a
    // hairline.
    let blend = |rest: BoxShadow, hover: BoxShadow, press: BoxShadow| {
        let at = |x: Pixels, y: Pixels| lerp(f32::from(x), f32::from(y), lit);
        let (o, bl, sp) = (
            point(px(at(rest.offset.x, hover.offset.x)), px(at(rest.offset.y, hover.offset.y))),
            px(at(rest.blur_radius, hover.blur_radius)),
            px(at(rest.spread_radius, hover.spread_radius)),
        );
        let c = mix(rest.color, hover.color, lit.min(1.));
        let c = hsla(c.h, c.s, c.l, lerp(rest.color.a, hover.color.a, lit.min(1.)));
        let h = |x: f32, y: f32| lerp(x, y, sunk);
        BoxShadow {
            color: {
                let m = mix(c, press.color, sunk);
                hsla(m.h, m.s, m.l, h(c.a, press.color.a))
            },
            offset: point(px(h(f32::from(o.x), f32::from(press.offset.x))), px(h(f32::from(o.y), f32::from(press.offset.y)))),
            blur_radius: px(h(f32::from(bl), f32::from(press.blur_radius))),
            spread_radius: px(h(f32::from(sp), f32::from(press.spread_radius))),
            inset: false,
        }
    };
    let tight = blend(
        shadow(0., 2., 3., 0., black(0.25), false),
        shadow(0., 4., 9., 0., black(0.3), false),
        shadow(0., 0., 1., 0., black(0.65), false),
    );
    let tint_rest = if g.mark { shadow(0., 4., 8., -4., g.c2, false) } else { shadow(0., 5., 9., -3., g.c2.opacity(0.55), false) };
    let tint = blend(tint_rest, shadow(0., 0., 12., 0., g.c3.opacity(0.75), false), shadow(0., 0., 1., 0., g.c3.opacity(0.), false));
    let (tight, tint) = (BoxShadow { color: a(tight.color), ..tight }, BoxShadow { color: a(tint.color), ..tint });
    drop_shadows(window, b, radius, &[tint, tight]);

    // The rim: one opaque shade darker than the body, round the outside.
    window.paint_quad(quad(
        b.dilate(one),
        Corners::all(radius + one),
        hsla(0., 0., 0., 0.),
        Edges::all(one),
        a(g.rim),
        gpui::BorderStyle::Solid,
    ));

    // The body at 95%: deep at the top edge to the body at 48%, a step to a
    // deeper band at the half, held to 68%, lighter to the bottom; one
    // silhouette painted twice, each time under a mask of its half.
    let body = |c: Hsla| a(c.opacity(0.95));
    let half = whole(b.size.height / 2.);
    let top_half = Bounds::new(b.origin, size(b.size.width, half));
    let bottom_half = Bounds::new(point(b.origin.x, b.origin.y + half), size(b.size.width, b.size.height - half));
    window.with_content_mask(Some(ContentMask { bounds: top_half }), |window| {
        window.paint_quad(fill(b, vgrad(body(g.c1), 0., body(g.c2), 0.48)).corner_radii(radii));
    });
    window.with_content_mask(Some(ContentMask { bounds: bottom_half }), |window| {
        window.paint_quad(fill(b, vgrad(body(g.c2s), 0.68, body(g.c3), 1.)).corner_radii(radii));
    });

    // Inside it: a dark line along the top edge, the caustic along the
    // bottom (brighter under the pointer), a held face's shade.
    let gl = lerp(g.gl, g.gl_lit, lit.min(1.)) * (1. - sunk);
    let caustic =
        if g.mark { shadow(0., -4., 5., -3., white(gl * alpha), true) } else { shadow(0., -6., 8., -4., white(gl * alpha), true) };
    let inside = [caustic, shadow(0., 1., 0., 0., black(0.16 * alpha), true), shadow(0., 2., 5., 0., black(0.45 * sunk * alpha), true)];
    window.paint_inset_shadows(b, radii, &inside[..if sunk > 0. { 3 } else { 2 }]);

    // The gloss: a white capsule over the top half, inset from the sides,
    // its alpha running from `sp` at the top to `sp` x `gf` at its lower edge.
    let fade = (1. - 0.5 * sunk) * alpha;
    let gw = b.size.width * (1. - 2. * inset);
    let gh = b.size.height * g.gh;
    let gloss = Bounds::new(point(b.left() + b.size.width * inset, b.top() + one), size(gw, gh));
    let top_r = hr.min(gh).min(gw / 2.);
    let (top, low) = (white(g.sp * fade), white(g.sp * g.gf * fade));
    if top_r > gh / 2. {
        // gpui rounds a corner no further than half a face's height, so a
        // gloss rounder than that is the top of a taller one.
        let whole = Bounds::new(gloss.origin, size(gw, top_r * 2.));
        window.with_content_mask(Some(ContentMask { bounds: gloss }), |window| {
            window.paint_quad(fill(whole, vgrad(top, 0., low, gh / (top_r * 2.))).corner_radii(Corners::all(top_r)));
        });
    } else {
        let low_r = u(2.).min(gh - top_r);
        let radii = Corners { top_left: top_r, top_right: top_r, bottom_right: low_r, bottom_left: low_r };
        window.paint_quad(fill(gloss, vgrad(top, 0., low, 1.)).corner_radii(radii));
    }

    if !g.mark {
        pool(window, b, radius, one, (g.gl + 0.35) * alpha);
    }
}

/// The bright pool inside a gel's bottom edge: the mockups' radial gradient,
/// an ellipse centered under the edge and gone 72% of the way out, drawn as
/// columns that each fade upward, since gpui has no radial one.
fn pool(window: &mut Window, b: Bounds<Pixels>, radius: Pixels, one: Pixels, peak: f32) {
    const GONE: f32 = 0.72;
    let area = Bounds::new(
        point(b.left() + b.size.width * 0.08, b.bottom() - one - b.size.height * 0.3),
        size(b.size.width * 0.84, b.size.height * 0.3),
    );
    let columns = (f32::from(area.size.width) / 5.).clamp(6., 24.).round() as usize;
    let (step, sf) = (area.size.width / columns as f32, window.scale_factor());
    // Where the face's rounded corner reaches at the pool's lower edge.
    let corner = radius - px((f32::from(radius).powi(2) - f32::from(radius - one).max(0.).powi(2)).max(0.).sqrt());
    // How bright it is `x` of the width from the middle and `y` of the
    // height from the top.
    let at = |x: f32, y: f32| peak * (1. - (x / 0.75).hypot(1.25 - y) / GONE).max(0.);
    for i in 0..columns {
        let x = ((i as f32 + 0.5) / columns as f32 - 0.5).abs();
        if area.size.width * (0.5 - x) + b.size.width * 0.08 < corner {
            continue;
        }
        let low = at(x, 1.);
        // Where this column's light ends, going up.
        let top = 1.25 - (GONE * GONE - (x / 0.75).powi(2)).max(0.).sqrt();
        if low <= 0.004 || top >= 1. {
            continue;
        }
        // On whole pixels, so that no two share one.
        let edge = |i: usize| px((f32::from(area.left() + step * i as f32) * sf).round() / sf);
        let column = Bounds::new(point(edge(i), area.top()), size(edge(i + 1) - edge(i), area.size.height));
        window.paint_quad(fill(column, vgrad(white(0.), top, white(low), 1.)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::{H, H_PILL, H_SMALL, soft_text};
    use crate::theme::{Palette, contrast};

    #[test]
    fn a_badge_has_no_animation_state_under_its_row() {
        let p = Palette::light();
        let row = bar(Look::Bar { top: p.sel_bg, bottom: p.sel_bg, hover: p.raise, selected: false, active: true, ring: p.hi }, u(4.));
        let badge = gel(Gel::neutral(&p), u(4.));
        assert_eq!(badge.id(), None);
        assert_ne!(badge.hover().id(), row.id());
    }

    #[test]
    fn a_segment_keeps_its_animation_state_when_its_look_changes() {
        let p = Palette::light();
        let rest = wash(p.raise, u(4.)).pops(false);
        let chosen = gel(Gel::primary(&p), u(4.)).pops(true).hover();
        assert!(rest.id().is_some());
        assert_eq!(rest.id(), chosen.id());
    }

    /// What `gel_face` puts behind a word in the middle of a face `h` high on
    /// `ground`, `y` from its top: the body, its caustic, the gloss, the pool.
    fn behind(g: &Gel, ground: Hsla, h: f32, y: f32, lit: f32) -> Hsla {
        let g = &if g.brightens { g.lit(1. + 0.07 * lit) } else { *g };
        let t = y / h;
        let over = |under: Hsla, a: f32| mix(under, white(1.), a.clamp(0., 1.));
        let body = if t < 0.5 { mix(g.c1, g.c2, (t / 0.48).min(1.)) } else { mix(g.c2s, g.c3, ((t - 0.68) / 0.32).clamp(0., 1.)) };
        let body = mix(ground, body, 0.95);
        // The caustic is an inset shadow whose edge lies 2 above the face's,
        // blurred by 8. A logistic curve stands for the blur's, within 1%.
        let edge = 1. / (1. + (-1.702 * (y - (h - 2.)) / 4.).exp());
        let body = over(body, lerp(g.gl, g.gl_lit, lit) * edge);
        let gloss = (y - 1.) / (h * g.gh);
        let body = if (0. ..=1.).contains(&gloss) { over(body, g.sp * lerp(1., g.gf, gloss)) } else { body };
        let pool = (y - (h * 0.7 - 1.)) / (h * 0.3);
        if pool > 0. { over(body, (g.gl + 0.35) * (1. - (1.25 - pool) / 0.72)) } else { body }
    }

    /// The words on the kit's gray, blue and red buttons, on the chosen one of a
    /// row of choices and on a reading's capsule, from their capitals' tops to
    /// their feet (on a gray one, to most of the way down a "g"), at rest and
    /// under the pointer, where the face lifts by 1 and they do not.
    #[test]
    fn a_buttons_words_are_read_at_rest_and_under_the_pointer() {
        for p in [Palette::dark(), Palette::light()] {
            let reading = Gel { text: soft_text(&p), ..Gel::neutral(&p) };
            let faces = [
                ("gray", Gel::neutral(&p), H, 11, true),
                ("chosen", Gel::segment(&p), H - 2., 6, true),
                ("blue", Gel::primary(&p), H, 7, true),
                ("red", Gel::danger(&p), H, 7, true),
                ("small red", Gel::danger(&p), H_SMALL, 6, true),
                ("reading", reading, H_PILL, 6, false),
            ];
            for (name, g, h, low, hovered) in faces {
                for lit in [0., 1.].into_iter().take(if hovered { 2 } else { 1 }) {
                    for step in -9..=low {
                        let y = h / 2. + step as f32 / 2. + lit;
                        let ratio = contrast(g.text, behind(&g, p.surface, h, y, lit));
                        assert!(ratio >= 4.5, "{name} at {y} of {h}, lit={lit}, dark={}: {ratio:.2}:1", p.dark);
                    }
                }
            }
        }
    }
}

//! What a control does under the pointer, painted (ADR-0036): the Aqua gel
//! of a button, a pill, a list row's selection bar, a tonal step
//! under the pointer, a checkbox, a radio, a toggle, a caret. gpui's own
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

use crate::kit::paint::{Gel, mix, vgrad};
use crate::motion;
use crate::scale::u;
use gpui::{
    App, Bounds, BoxShadow, ContentMask, Corners, DispatchPhase, Edges, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point,
    Position, Style, Window, fill, hsla, point, px, quad, size,
};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

/// How much of a face that takes no click is painted.
pub(crate) const OFF: f32 = 0.45;

/// What the face is.
#[derive(Clone, Debug)]
pub enum Look {
    /// An Aqua lozenge.
    Gel(Gel),
    /// A tonal step under the pointer, in `color`.
    Wash(Hsla),
    /// A source list's row: the selection bar when `selected` (in `top` and
    /// `bottom`: the gel's blues or the inactive window's grays), and under
    /// the pointer otherwise `hover`, a tonal step.
    Bar { top: Hsla, bottom: Hsla, hover: Hsla, selected: bool },
    /// A checkbox or a radio: a sunken well, or the blue gel with a drawn
    /// mark when `on`.
    Mark { round: bool, on: bool, gel: Gel, well: Hsla, sunk: Vec<BoxShadow>, ring: Hsla, mark: Hsla },
    /// A toggle: a sunken track and a knob that slides, the blue gel behind
    /// it when on.
    #[cfg_attr(not(feature = "shots"), allow(dead_code))]
    Switch { on: bool, gel: Gel, well: Hsla, sunk: Vec<BoxShadow>, ring: Hsla },
    /// A caret that turns half round when `open`.
    Caret { open: bool, color: Hsla },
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
    /// A pill's swell: how much bigger under the pointer, and
    /// how big held, as scales.
    swell: Option<(f32, f32)>,
    enabled: bool,
    /// The face has just been chosen: it pops (segments).
    pop: Option<bool>,
}

fn face(look: Look, radius: Pixels) -> Face {
    Face { look, radius, hr: u(4.), inset: 0.04, interactive: false, swell: None, enabled: true, pop: None }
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

/// A checkbox, a radio, a toggle or a caret.
pub fn drawn(look: Look, radius: Pixels) -> Face {
    face(look, radius)
}

impl Face {
    /// It answers the pointer: lit under it, held down while pressed.
    pub fn hover(mut self) -> Self {
        self.interactive = self.enabled;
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

    /// Pops when it turns from not chosen to `on` (a segment, a mark).
    pub fn pops(mut self, on: bool) -> Self {
        self.pop = Some(on);
        self
    }
}

impl IntoElement for Face {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

/// Where a face stands, kept from frame to frame.
#[derive(Default)]
struct State {
    /// How lit (0 to 1) and how held, as last drawn.
    lit: f32,
    held: f32,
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
                Look::Gel(_) => "gel-face",
                Look::Wash(_) => "wash-face",
                Look::Bar { .. } => "row-face",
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
        self.interactive.then(|| window.insert_hitbox(bounds, HitboxBehavior::Normal))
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
        let Some(id) = id else {
            let rest = Eased { lit: 0., held: 0., pos: 0., pop: 1., raw_lit: 0. };
            paint(window, bounds, &self.look, self.radius, self.hr, self.inset, self.swell, alpha, rest);
            return;
        };
        let hovered = hitbox.as_ref().is_some_and(|h| h.is_hovered(window));
        let at_once = motion::still(cx);
        let toggled = match &self.look {
            Look::Mark { on, .. } | Look::Switch { on, .. } | Look::Caret { open: on, .. } => Some(*on),
            _ => self.pop,
        };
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
            s.pos = toward(s.pos, to_pos, share(dt, if matches!(look, Look::Caret { .. }) { 180. } else { 160. }));
            s.pop = toward(s.pop, 1., share(dt, 200.));
            let settled = s.lit == to_lit && s.held == to_held && s.pos == to_pos && s.pop == 1.;
            s.at = (!settled).then_some(now);
            if !settled {
                window.request_animation_frame();
            }
            let ease = Eased {
                lit: if swell.is_some() { motion::SPRING.at(s.lit) } else { motion::EASE_OUT.at(s.lit) },
                held: if down { motion::EASE_IN.at(s.held) } else { motion::EASE_OUT.at(s.held) },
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

fn shadow(x: f32, y: f32, blur: f32, spread: f32, color: Hsla, inset: bool) -> BoxShadow {
    BoxShadow { color, offset: point(u(x), u(y)), blur_radius: u(blur), spread_radius: u(spread), inset }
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
            gel_face(window, transformed(bounds, s, dy), radius, hr, inset, g, e, alpha);
        }
        Look::Wash(color) => {
            let b = bounds;
            window.paint_quad(fill(b, color.opacity(e.raw_lit * alpha)).corner_radii(Corners::all(radius)));
        }
        Look::Bar { top, bottom, hover, selected } => {
            let radii = Corners::all(radius);
            if *selected {
                selection_bar(window, bounds, radii, *top, *bottom);
            } else if e.raw_lit > 0. {
                window.paint_quad(fill(bounds, hover.opacity(e.raw_lit)).corner_radii(radii));
            }
        }
        Look::Mark { round, on, gel, well, sunk, ring, mark } => {
            let s = pop_scale(e.pop) * (1. - 0.12 * e.held);
            let b = transformed(bounds, s, px(0.));
            let radii = Corners::all(if *round { b.size.height / 2. } else { radius });
            let ringed = |window: &mut Window, color: Hsla| {
                window.paint_drop_shadows(b, radii, &[shadow(0., 0., 0., 4., color, false)]);
            };
            if e.pos < 0.5 || !*on {
                if e.raw_lit > 0. {
                    ringed(window, ring.opacity(e.raw_lit * alpha));
                }
                window.paint_drop_shadows(b, radii, sunk);
                window.paint_quad(fill(b, well.opacity(alpha)).corner_radii(radii));
                window.paint_inset_shadows(b, radii, sunk);
            } else {
                gel_face(window, b, if *round { b.size.height } else { radius }, hr, 0.08, gel, e, alpha);
                if e.raw_lit > 0. {
                    ringed(window, ring.opacity(e.raw_lit * alpha * 0.8));
                }
            }
            let t = e.pos;
            if t > 0.01 {
                paint_mark(window, b, *round, mark.opacity(alpha), t);
            }
        }
        Look::Switch { gel, well, sunk, ring, .. } => {
            let b = bounds;
            let radii = Corners::all(b.size.height / 2.);
            let t = e.pos.clamp(0., 1.);
            window.paint_drop_shadows(b, radii, sunk);
            window.paint_quad(fill(b, well.opacity(alpha)).corner_radii(radii));
            window.paint_inset_shadows(b, radii, sunk);
            if t > 0.02 {
                gel_face(window, b, b.size.height / 2., b.size.height / 2., 0.1, gel, Eased { lit: 0., held: 0., ..e }, alpha * t.min(1.));
            }
            if e.raw_lit > 0. {
                window.paint_drop_shadows(b, radii, &[shadow(0., 0., 0., 4., ring.opacity(e.raw_lit * alpha), false)]);
            }
            // The knob: 12 across (16 while pressed), sliding 16 over.
            let (knob, grow) = (u(12.), u(4.) * e.held);
            let travel = u(16.) * e.pos;
            let left = b.left() + u(2.) + travel - grow * t.min(1.);
            let k = Bounds::new(point(left, b.top() + u(2.)), size(knob + grow, knob));
            let kr = Corners::all(knob / 2.);
            window.paint_drop_shadows(k, kr, &[shadow(0., 1., 2., 0., black(0.5 * alpha), false)]);
            let (light, dark) = (knob_color(true), knob_color(false));
            // On, the knob's lower half is bg2's light cousin, as the mockup's.
            let dark = if t > 0.5 { mix(dark, light, 0.4) } else { dark };
            window.paint_quad(fill(k, vgrad(light.opacity(alpha), 0., dark.opacity(alpha), 1.)).corner_radii(kr));
            window.paint_inset_shadows(k, kr, &[shadow(0., 1., 0., 0., white(0.7 * alpha), true)]);
        }
        Look::Caret { color, .. } => {
            let c = bounds.center();
            let turn = std::f32::consts::PI * e.pos;
            let (sin, cos) = turn.sin_cos();
            // A chevron 8 wide, 4 high, pointing down; turned about its center.
            let at = |x: f32, y: f32| -> Point<Pixels> {
                let (x, y) = (u(x), u(y));
                point(c.x + x * cos - y * sin, c.y + x * sin + y * cos)
            };
            let mut p = PathBuilder::stroke(u(1.6));
            p.move_to(at(-3.6, -1.6));
            p.line_to(at(0., 2.));
            p.line_to(at(3.6, -1.6));
            if let Ok(path) = p.build() {
                window.paint_path(path, color.opacity(alpha));
            }
        }
    }
}

/// The knob's two colors: bg0 above, a gray below, as the mockup's.
fn knob_color(top: bool) -> Hsla {
    use crate::theme::gb;
    gpui::rgb(if top { gb::LIGHT0 } else { gb::LIGHT4 }).into()
}

/// The Snow Leopard selection bar, `fade` of the way in: the gradient, a
/// lighter line along its top, a soft shade inside.
fn selection_bar(window: &mut Window, b: Bounds<Pixels>, radii: Corners<Pixels>, top: Hsla, bottom: Hsla) {
    window.paint_quad(fill(b, vgrad(top, 0., bottom, 1.)).corner_radii(radii));
    window.paint_inset_shadows(
        b,
        radii,
        &[shadow(0., 1., 0., 0., white(0.38), true), shadow(0., -1., 2., 0., black(0.28), true), shadow(0., 2., 5., 0., black(0.1), true)],
    );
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
    p.move_to(at(-3.8, 0.1));
    p.line_to(at(-1.1, 2.8));
    p.line_to(at(4., -3.1));
    if let Ok(path) = p.build() {
        window.paint_path(path, color);
    }
}

/// The Aqua lozenge itself (kit.css's `.btn`): shadows, the body in two
/// halves (a step at the middle), the caustic inside the bottom, the gloss,
/// brightness and the inset shade of a press, and the rim round it.
#[allow(clippy::too_many_arguments)]
fn gel_face(window: &mut Window, b: Bounds<Pixels>, radius: Pixels, hr: Pixels, inset: f32, g: &Gel, e: Eased, alpha: f32) {
    let one = u(1.);
    let radius = radius.min(b.size.width / 2.).min(b.size.height / 2.);
    let radii = Corners::all(radius);
    let (lit, held) = (e.lit.clamp(0., 1.2), e.held);
    let a = |c: Hsla| c.opacity(alpha);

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
        let h = |x: f32, y: f32| lerp(x, y, held);
        BoxShadow {
            color: {
                let m = mix(c, press.color, held);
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
    let tint_rest = g.c2.opacity(0.55);
    let glow_hover = g.c3.opacity(0.75);
    let tint = blend(
        shadow(0., 5., 9., -3., tint_rest, false),
        shadow(0., 0., 12., 0., glow_hover, false),
        shadow(0., 0., 1., 0., g.c3.opacity(0.), false),
    );
    let (tight, tint) = (BoxShadow { color: a(tight.color), ..tight }, BoxShadow { color: a(tint.color), ..tint });
    window.paint_drop_shadows(b, radii, &[tint, tight]);

    // The body at 95%: deep at the top edge to the body at 48%, a step to a
    // deeper band at the half, held to 68%, lighter to the bottom; one
    // silhouette painted twice, each time under a mask of its half.
    let body = |c: Hsla| a(c.opacity(0.95));
    let half = b.size.height / 2.;
    let top_half = Bounds::new(b.origin, size(b.size.width, half));
    let bottom_half = Bounds::new(point(b.origin.x, b.origin.y + half), size(b.size.width, b.size.height - half));
    window.with_content_mask(Some(ContentMask { bounds: top_half }), |window| {
        window.paint_quad(fill(b, vgrad(body(g.c1), 0., body(g.c2), 0.96)).corner_radii(radii));
    });
    window.with_content_mask(Some(ContentMask { bounds: bottom_half }), |window| {
        window.paint_quad(fill(b, vgrad(body(g.c2s), 0.68, body(g.c3), 1.)).corner_radii(radii));
    });

    // Brightness: a hair lighter under the pointer, darker held.
    if lit > 0. {
        window.paint_quad(fill(b, a(white(0.07 * lit.min(1.)))).corner_radii(radii));
    }
    if held > 0. {
        window.paint_quad(fill(b, a(black(0.09 * held))).corner_radii(radii));
    }

    // Inside the rim: the dark line along the inner top edge, the caustic
    // pooled at the bottom (brighter under the pointer), a held face's shade.
    let inner = Bounds::new(b.origin + point(one, one), size(b.size.width - one * 2., b.size.height - one * 2.));
    let inner_r = Corners::all((radius - one).max(px(0.)));
    let gl = lerp(g.gl, 0.8, lit.min(1.));
    let inside = [
        shadow(0., 1., 0., 0., black(0.16 * alpha), true),
        shadow(0., -6., 8., -4., white(gl * alpha * (1. - 0.4 * held)), true),
        shadow(0., 2., 5., 0., black(0.45 * held * alpha), true),
    ];
    window.paint_inset_shadows(inner, inner_r, &inside[..if held > 0. { 3 } else { 2 }]);

    // The gloss: a white capsule over the top half, inset from the sides,
    // its alpha running from `sp` at the top to `sp` x `gf` at its lower edge.
    let fade = 1. - 0.5 * held;
    let gw = inner.size.width * (1. - 2. * inset);
    let gh = b.size.height * g.gh;
    let gloss = Bounds::new(point(inner.left() + inner.size.width * inset, inner.top() + one), size(gw, gh));
    let top_r = hr.min(gh / 2.).min(gw / 2.);
    let gloss_r = Corners { top_left: top_r, top_right: top_r, bottom_right: u(2.).min(gh / 2.), bottom_left: u(2.).min(gh / 2.) };
    window.paint_quad(fill(gloss, vgrad(white(g.sp * fade * alpha), 0., white(g.sp * g.gf * fade * alpha), 1.)).corner_radii(gloss_r));

    // A soft bright pool at the bottom edge.
    let ch = inner.size.height * 0.22;
    let cw = inner.size.width * 0.84;
    let pool = Bounds::new(point(inner.left() + inner.size.width * 0.08, inner.bottom() - one - ch), size(cw, ch));
    let peak = (gl + 0.1) * 0.5 * alpha * (1. - 0.4 * held);
    window.paint_quad(fill(pool, vgrad(white(0.), 0., white(peak), 1.)).corner_radii(Corners::all(ch / 2.)));

    // The rim: one opaque shade darker than the body, over the silhouette's edge.
    window.paint_quad(quad(b, radii, hsla(0., 0., 0., 0.), Edges::all(one), a(g.rim), gpui::BorderStyle::Solid));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Palette;

    #[test]
    fn a_badge_has_no_animation_state_under_its_row() {
        let p = Palette::light();
        let row = bar(Look::Bar { top: p.sel_bg, bottom: p.sel_bg, hover: p.raise, selected: false }, u(4.));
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
}

//! The Aqua scrollbar every scrolling area of the window has: a rounded,
//! inset well for a track, a gel capsule for the thumb, no arrows; thin
//! while idle, wider while the pointer is over the lane, the gel turning
//! selection blue while it is dragged (the mockups' kit.css, "Aqua
//! scrollbar"). The area scrolls as gpui's own does, by the wheel and by a
//! handle. The bar takes the pointer in a gutter to the right of the content.

use super::paint::{mix, shadow};
use crate::scale::u;
use crate::theme::{Palette, gb};
use gpui::{
    AnyElement, App, Bounds, ContentMask, Corners, DefiniteLength, DispatchPhase, Div, Element, ElementId, GlobalElementId, Hitbox,
    HitboxBehavior, Hsla, InspectorElementId, InteractiveElement, IntoElement, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, RenderOnce, ScrollHandle, StatefulInteractiveElement, Styled, Window, canvas, fill, hsla, linear_color_stop,
    linear_gradient, point, px, quad, rgb, size,
};
use std::cell::Cell;
use std::rc::Rc;

/// The lane's width at 100%, the track's margin in it while idle and while
/// hovered, and the shortest thumb.
const LANE: f32 = 14.;
const IDLE: f32 = 4.;
const WIDE: f32 = 2.;
const THUMB_MIN: f32 = 30.;

/// A scrolling area: `area` (its size and padding as the caller styles it)
/// scrolls vertically under the id `id`. Its right padding, in pixels or
/// rems, is measured from the scrollbar gutter.
pub fn scroll(id: impl Into<ElementId>, p: &Palette, area: Div) -> Scroll {
    Scroll {
        id: id.into(),
        p: *p,
        area,
        handle: None,
        gutter_on_overflow: false,
        #[cfg(feature = "shots")]
        pose: crate::glow::pose(),
    }
}

/// Whether `key` is one `scroll_key` moves by.
pub fn is_scroll_key(key: &str) -> bool {
    matches!(key, "down" | "up" | "pagedown" | "pageup" | "home" | "end")
}

/// Moves the area scrolled by `handle` as `key` does in one: the arrows by a
/// step, Page Up and Page Down by most of its height, Home and End to its
/// ends. False for any other key.
pub fn scroll_key(handle: &ScrollHandle, key: &str) -> bool {
    let (page, all, at) = (handle.bounds().size.height, handle.max_offset().y, -handle.offset().y);
    let to = match key {
        "down" => at + px(40.),
        "up" => at - px(40.),
        "pagedown" => at + page * 0.9,
        "pageup" => at - page * 0.9,
        "home" => px(0.),
        "end" => all,
        _ => return false,
    };
    handle.set_offset(point(handle.offset().x, -to.min(all).max(px(0.))));
    true
}

/// Where what has to be read ends, from the top of what scrolls, as last laid
/// out.
pub type End = Rc<Cell<Option<Pixels>>>;

/// Put after the last of it: notes where that is, as the area of `handle` lays
/// it out.
pub fn end_mark(end: &End, handle: &ScrollHandle) -> impl IntoElement {
    let (end, handle) = (end.clone(), handle.clone());
    // A frame more once it moved: whether it was in view is known after it.
    let seen = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
        let at = Some(bounds.bottom() - handle.offset().y);
        if end.replace(at) != at {
            window.request_animation_frame();
        }
    };
    canvas(seen, |_, _, _, _| {}).h(px(0.)).w_full()
}

/// Whether the end is in view, by the last frame's layout.
pub fn end_seen(end: &End, handle: &ScrollHandle) -> bool {
    let seen = handle.bounds();
    end.get().is_some_and(|end| seen.size.height > px(0.) && end + handle.offset().y <= seen.bottom() + px(4.))
}

/// Whether all down to the end shows at once while nothing is scrolled.
pub fn end_fits(end: &End, handle: &ScrollHandle) -> bool {
    let seen = handle.bounds();
    end.get().is_some_and(|end| seen.size.height > px(0.) && end <= seen.bottom() + px(4.))
}

/// Whether the end itself is in view: one passed in a single jump is not.
pub fn end_in_view(end: &End, handle: &ScrollHandle) -> bool {
    end_seen(end, handle) && end.get().is_some_and(|end| end + handle.offset().y >= handle.bounds().top())
}

#[derive(IntoElement)]
pub struct Scroll {
    id: ElementId,
    p: Palette,
    area: Div,
    handle: Option<ScrollHandle>,
    gutter_on_overflow: bool,
    #[cfg(feature = "shots")]
    pose: Option<crate::glow::Pose>,
}

impl Scroll {
    /// Scrolled by a handle the caller keeps (to read or move it).
    pub fn tracked(mut self, handle: &ScrollHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }

    /// Keep the full width of a list whose row heights are fixed when it fits.
    pub fn gutter_on_overflow(mut self) -> Self {
        self.gutter_on_overflow = true;
        self
    }
}

impl RenderOnce for Scroll {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        #[cfg(feature = "shots")]
        let pose = self.pose;
        let Scroll { id, p, mut area, handle, gutter_on_overflow, .. } = self;
        let handle =
            handle.unwrap_or_else(|| window.use_keyed_state((id.clone(), "scroll"), cx, |_, _| ScrollHandle::new()).read(cx).clone());
        let gutter = !gutter_on_overflow || shows_lane(handle.bounds(), &handle);
        if gutter {
            let right = match area.style().padding.right {
                Some(DefiniteLength::Absolute(right)) => right.to_pixels(window.rem_size()),
                _ => px(0.),
            };
            area = area.pr(right + u(LANE));
        }
        let inner = area.id(id.clone()).overflow_y_scroll().track_scroll(&handle);
        Lane {
            id,
            p,
            handle,
            child: inner.into_any_element(),
            gutter,
            gutter_on_overflow,
            #[cfg(feature = "shots")]
            pose,
        }
    }
}

/// The area and its bar: laid out as the area is, the bar painted last.
struct Lane {
    id: ElementId,
    p: Palette,
    handle: ScrollHandle,
    child: AnyElement,
    gutter: bool,
    gutter_on_overflow: bool,
    #[cfg(feature = "shots")]
    pose: Option<crate::glow::Pose>,
}

impl IntoElement for Lane {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

/// Where a bar's drag stands: the pointer's distance below the thumb's top.
#[derive(Default)]
struct Drag(Rc<Cell<Option<Pixels>>>);

impl Element for Lane {
    type RequestLayoutState = ();
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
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
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Hitbox> {
        self.child.prepaint(window, cx);
        let show = shows_lane(bounds, &self.handle);
        if self.gutter_on_overflow && self.gutter != show {
            // Only take mouse events once the next layout has made room.
            window.request_animation_frame();
        }
        (self.gutter && show).then(|| window.insert_hitbox(lane_of(bounds), HitboxBehavior::BlockMouseExceptScroll))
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
        self.child.paint(window, cx);
        let (Some(hitbox), Some(id)) = (hitbox.as_ref(), id) else { return };
        let drag = window.with_element_state(id, |d: Option<Drag>, _| {
            let d = d.unwrap_or_default();
            (d.0.clone(), d)
        });
        let dragging = drag.get().is_some();
        #[cfg(feature = "shots")]
        let dragging = dragging || self.pose == Some(crate::glow::Pose::Press);
        let hovered = hitbox.is_hovered(window) || dragging;
        #[cfg(feature = "shots")]
        let hovered = hovered || self.pose == Some(crate::glow::Pose::Hover);
        let geo = Geometry::of(bounds, &self.handle, if hovered { WIDE } else { IDLE });
        paint_bar(window, &self.p, &geo, dragging);

        let view = window.current_view();
        let (over, was) = (hitbox.clone(), hovered);
        window.on_mouse_event({
            let drag = drag.clone();
            let handle = self.handle.clone();
            move |e: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                if let Some(grab) = drag.get() {
                    handle.set_offset(point(handle.offset().x, -geo.offset_for(e.position.y - grab)));
                    cx.notify(view);
                } else if (over.is_hovered(window)) != was {
                    cx.notify(view);
                }
            }
        });
        let over = hitbox.clone();
        window.on_mouse_event({
            let drag = drag.clone();
            let handle = self.handle.clone();
            move |e: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || e.button != MouseButton::Left || !over.is_hovered(window) {
                    return;
                }
                let thumb = geo.thumb;
                let grab = if thumb.contains(&e.position) {
                    e.position.y - thumb.top()
                } else {
                    // A click on the track brings the thumb under the pointer.
                    let grab = thumb.size.height / 2.;
                    handle.set_offset(point(handle.offset().x, -geo.offset_for(e.position.y - grab)));
                    grab
                };
                drag.set(Some(grab));
                cx.notify(view);
            }
        });
        window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && e.button == MouseButton::Left && drag.get().is_some() {
                drag.set(None);
                cx.notify(view);
            }
        });
    }
}

fn shows_lane(bounds: Bounds<Pixels>, handle: &ScrollHandle) -> bool {
    handle.max_offset().y > px(0.) && bounds.size.height > u(THUMB_MIN + 2. * IDLE)
}

/// The lane: the area's right edge, `LANE` wide.
fn lane_of(b: Bounds<Pixels>) -> Bounds<Pixels> {
    let w = u(LANE);
    Bounds::new(point(b.right() - w, b.top()), size(w, b.size.height))
}

/// Where the track and the thumb are, for a scroll position.
#[derive(Clone, Copy)]
struct Geometry {
    track: Bounds<Pixels>,
    thumb: Bounds<Pixels>,
    /// How far the content scrolls in all.
    max: Pixels,
}

impl Geometry {
    fn of(area: Bounds<Pixels>, handle: &ScrollHandle, margin: f32) -> Geometry {
        let lane = lane_of(area);
        let m = u(margin);
        let track = Bounds::new(lane.origin + point(m, m), size(lane.size.width - m * 2., lane.size.height - m * 2.));
        let max = handle.max_offset().y.max(px(0.));
        let content = area.size.height + max;
        let len = (track.size.height * (area.size.height / content.max(px(1.)))).max(u(THUMB_MIN)).min(track.size.height);
        let t = if max > px(0.) { (-handle.offset().y / max).clamp(0., 1.) } else { 0. };
        let top = track.top() + (track.size.height - len) * t;
        Geometry { track, thumb: Bounds::new(point(track.left(), top), size(track.size.width, len)), max }
    }

    /// The scroll offset (positive) that puts the thumb's top `from` below the track's top.
    fn offset_for(&self, thumb_top: Pixels) -> Pixels {
        let room = (self.track.size.height - self.thumb.size.height).max(px(1.));
        self.max * ((thumb_top - self.track.top()) / room).clamp(0., 1.)
    }
}

fn paint_bar(window: &mut Window, p: &Palette, g: &Geometry, dragging: bool) {
    let (trk, tsh, wr) = if p.dark {
        (hsla(0., 0., 0., 0.30), hsla(0., 0., 0., 0.55), hsla(0., 0., 0., 0.))
    } else {
        let d = |hex: u32, a: f32| -> Hsla { Hsla::from(rgb(hex)).opacity(a) };
        (d(gb::DARK1, 0.12), d(gb::DARK1, 0.45), d(gb::DARK4, 0.45))
    };
    let radii = |b: Bounds<Pixels>| Corners::all(b.size.width / 2.);
    // The track: a rounded inset well.
    window.paint_quad(fill(g.track, trk).corner_radii(radii(g.track)));
    window.paint_inset_shadows(g.track, radii(g.track), &[shadow(0., 0., 0., 1., wr, true), shadow(0., 1., 3., 0., tsh, true)]);

    // The thumb: a gel capsule across its width (the gloss on the near half).
    let c = |hex: u32| -> Hsla { rgb(hex).into() };
    let (c1, c2, c3, rim, g1, g2, cl) = if dragging {
        (
            c(gb::FADED_BLUE),
            c(gb::NEUTRAL_BLUE),
            c(gb::BRIGHT_BLUE),
            mix(c(gb::FADED_BLUE), hsla(0., 0., 0., 1.), if p.dark { 0.27 } else { 0. }),
            0.55,
            0.14,
            0.6,
        )
    } else if p.dark {
        (c(gb::DARK2), c(gb::DARK3), c(gb::GRAY), c(gb::DARK0_S), 0.34, 0.10, 0.38)
    } else {
        (c(gb::LIGHT4), c(gb::LIGHT3), c(gb::LIGHT2), c(gb::DARK4), 0.80, 0.28, 0.70)
    };
    let c2s = mix(c2, hsla(0., 0., 0., 1.), 0.14);
    let (t, r) = (g.thumb, radii(g.thumb));
    let grad = |a: Hsla, pa: f32, b: Hsla, pb: f32| linear_gradient(90., linear_color_stop(a, pa), linear_color_stop(b, pb));
    let half = t.size.width / 2.;
    let near = Bounds::new(t.origin, size(half, t.size.height));
    let far = Bounds::new(point(t.left() + half, t.top()), size(t.size.width - half, t.size.height));
    window.with_content_mask(Some(ContentMask { bounds: near }), |window| {
        window.paint_quad(fill(t, grad(c1, 0., c2, 0.48)).corner_radii(r));
        window.paint_quad(fill(t, grad(hsla(0., 0., 1., g1), 0., hsla(0., 0., 1., g2), 0.5)).corner_radii(r));
    });
    window.with_content_mask(Some(ContentMask { bounds: far }), |window| {
        window.paint_quad(fill(t, grad(c2s, 0.5, c3, 1.)).corner_radii(r));
    });
    window.paint_inset_shadows(t, r, &[shadow(-2., 0., 3., -2., hsla(0., 0., 1., cl), true)]);
    window.paint_quad(quad(t, r, hsla(0., 0., 0., 0.), gpui::Edges::all(u(1.)), rim, gpui::BorderStyle::Solid));
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, Modifiers, ParentElement, Render, TestAppContext, div};

    #[gpui::test]
    fn the_scrollbar_lane_handles_track_clicks_and_drags_beside_row_actions(cx: &mut TestAppContext) {
        #[derive(Default)]
        struct List {
            handle: ScrollHandle,
            clicks: usize,
            long: bool,
        }

        impl Render for List {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let button = div().id("delete").w(u(40.)).h_full().on_click(cx.listener(|list, _, _, _| list.clicks += 1));
                let row = div().flex().justify_end().pr(u(4.)).h(u(24.)).flex_none().child(button);
                let area =
                    div().w(u(180.)).h(u(100.)).flex().flex_col().child(row).children(self.long.then(|| div().h(u(450.)).flex_none()));
                scroll("list", &Palette::light(), area).tracked(&self.handle).gutter_on_overflow()
            }
        }

        let (list, cx) = cx.add_window_view(|_, _| List::default());
        cx.run_until_parked();
        let pos = |x, y| point(u(x), u(y));
        let offset = |cx: &mut gpui::VisualTestContext| list.read_with(cx, |list, _| list.handle.offset().y);
        let clicks = |cx: &mut gpui::VisualTestContext| list.read_with(cx, |list, _| list.clicks);
        cx.simulate_click(pos(175., 12.), Modifiers::none());
        assert_eq!(clicks(cx), 1, "a list that fits uses the full width");
        list.update(cx, |list, cx| {
            list.long = true;
            cx.notify();
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
        assert!(list.read_with(cx, |list, _| list.handle.max_offset().y > u(300.)));

        // The last pixel of the row action is still clickable on an overflowing list.
        cx.simulate_click(pos(180. - LANE - 5., 12.), Modifiers::none());
        assert_eq!(clicks(cx), 2);
        assert_eq!(offset(cx), px(0.));

        let lane = 180. - LANE / 2.;
        cx.simulate_click(pos(lane, 60.), Modifiers::none());
        assert!(offset(cx) < px(0.));
        assert_eq!(clicks(cx), 2);

        list.update(cx, |list, cx| {
            list.handle.set_offset(point(px(0.), px(0.)));
            cx.notify();
        });
        cx.run_until_parked();
        cx.simulate_mouse_down(pos(lane, 15.), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(pos(lane - LANE, 96.), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(pos(lane - LANE, 96.), MouseButton::Left, Modifiers::none());
        assert_eq!(offset(cx), -list.read_with(cx, |list, _| list.handle.max_offset().y));
        cx.simulate_mouse_move(pos(lane, 8.), None, Modifiers::none());
        assert!(offset(cx) < u(-300.), "the released thumb stays where it was dropped");

        list.update(cx, |list, cx| {
            list.long = false;
            cx.notify();
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
        cx.simulate_click(pos(175., 12.), Modifiers::none());
        assert_eq!(clicks(cx), 3, "the gutter is returned to the content when it fits again");
    }
}

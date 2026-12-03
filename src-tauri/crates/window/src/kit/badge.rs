//! Capsules, badges and dots: a chat's status, a count, a draft, a pane's
//! number. Aqua lozenges in a status fill with dark text, or the plain
//! gray one; a capsule is round-ended, a badge a small rounded one, a dot a
//! flat bead with a soft ring.

use super::paint::{Gel, H, H_SMALL, R_SMALL, mix};
use crate::glow::gel;
use crate::scale::u;
use crate::state::Status;
use crate::theme::Palette;
use gpui::prelude::FluentBuilder;
use gpui::{BoxShadow, Div, FontWeight, Hsla, IntoElement, ParentElement, Styled, div, hsla, point, px};

/// A chat's status as a fill, saturated, with dark text on it: working,
/// waiting for the person, background; resting is the plain face, and a
/// chat the core is not up to tell of the well.
pub fn status_fill(p: &Palette, status: Status) -> (Hsla, Hsla) {
    match status {
        Status::Working => (p.ok, p.on_status),
        Status::Waiting => (p.attention, p.on_status),
        Status::Background => (p.info, p.on_status),
        Status::Resting => (p.surface, p.text_dim),
        Status::NoCore => (p.well, p.text_dim),
    }
}

/// A capsule: `fill` and its text, or the plain gel where None; `large`
/// is the status bar's, a control's height.
pub fn capsule(p: &Palette, fill: Option<(Hsla, Hsla)>, large: bool, content: impl IntoElement) -> Div {
    capsule_of(p, fill, large, false, content)
}

/// A capsule a click does something with: it swells under the pointer.
pub fn capsule_raised(p: &Palette, fill: Option<(Hsla, Hsla)>, large: bool, content: impl IntoElement) -> Div {
    capsule_of(p, fill, large, true, content)
}

/// The working and waiting helper lozenges used in the pane and status bar.
/// The callers supply the labels and attach the popover openers.
pub fn helper_pills(p: &Palette, working: impl IntoElement, waiting: Option<impl IntoElement>, large: bool) -> (Div, Option<Div>) {
    (
        capsule_raised(p, Some((p.info, p.on_status)), large, working),
        waiting.map(|label| capsule_raised(p, Some((p.attention, p.on_status)), large, label)),
    )
}

fn capsule_of(p: &Palette, fill: Option<(Hsla, Hsla)>, large: bool, raised: bool, content: impl IntoElement) -> Div {
    let (g, fg) = match fill {
        Some((f, text)) => {
            let g = Gel::of_fill(p, f);
            // A fill that is no gel's (the plain face's) keeps its own text.
            if g == Gel::neutral(p) { (g, text) } else { (g, g.text) }
        }
        None => (Gel::neutral(p), p.text_dim),
    };
    capsule_gel(p, g, fg, large, raised, content)
}

/// A capsule in the gel `g`, its text `fg`.
pub fn capsule_gel(_: &Palette, g: Gel, fg: Hsla, large: bool, raised: bool, content: impl IntoElement) -> Div {
    let h = u(if large { H - 3. } else { H_SMALL });
    div()
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .gap(u(5.))
        .h(h)
        .px(u(if large { 7. } else { 6. }))
        .rounded_full()
        .text_color(fg)
        .when(!large, |d| d.text_size(u(10.)))
        .font_weight(FontWeight::BOLD)
        .whitespace_nowrap()
        .child(if raised { gel(g, px(999.)).gloss_radius(px(999.)).swell().hover() } else { gel(g, px(999.)).gloss_radius(px(999.)) })
        .child(div().relative().flex().min_w_0().items_center().gap(u(5.)).child(content))
}

/// A chat's status as a capsule with its word.
pub fn status_chip(p: &Palette, status: Status) -> Div {
    capsule(p, Some(status_fill(p, status)), false, status.word().to_uppercase())
}

/// A small badge: a draft, a pane's number, a count.
pub fn badge(p: &Palette, fill: Option<Hsla>, label: impl IntoElement) -> Div {
    let g = fill.map_or_else(|| Gel::neutral(p), |f| Gel::of_fill(p, f));
    div()
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .px(u(6.))
        .h(u(H_SMALL))
        .rounded(u(R_SMALL))
        .text_color(g.text)
        .text_size(u(10.))
        .font_weight(FontWeight::BOLD)
        .child(gel(g, u(R_SMALL)).gloss_radius(u(R_SMALL)))
        .child(div().relative().child(label))
}

/// A round bead in `fill`, `size` across, in a soft ring of shade.
pub fn dot(p: &Palette, fill: Hsla, size: f32) -> Div {
    let _ = p;
    let side = u(size);
    let ring = BoxShadow {
        color: hsla(0., 0., 0., 0.12),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: u(1.5),
        inset: false,
    };
    let shine = BoxShadow {
        color: mix(fill, hsla(0., 0., 1., 1.), 0.5),
        offset: point(px(0.), px(1.)),
        blur_radius: px(0.),
        spread_radius: px(0.),
        inset: true,
    };
    div().flex_none().size(side).rounded_full().bg(fill).shadow(vec![ring, shine])
}

/// A chat's status as a dot, where a word does not fit.
pub fn status_dot(p: &Palette, status: Status) -> Div {
    dot(p, status_fill(p, status).0, 8.)
}

pub fn hollow_dot(color: Hsla, size: f32) -> Div {
    div().flex_none().size(u(size)).rounded_full().border_1().border_color(color)
}

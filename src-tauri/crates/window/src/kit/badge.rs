//! Capsules, badges, tags and dots: a chat's status, a count, a draft, a
//! pane's number. Aqua lozenges in a status fill with dark text, or the plain
//! gray one; a capsule is round-ended, a badge a small rounded one, a tag a
//! flat quiet capsule that only names a kind, a dot a flat bead in a soft
//! ring of shade, or a hollow one.

use super::paint::{Gel, H_BADGE, H_PILL, R, selected_text, sunk_tag, tint};
use crate::glow::{Look, drawn, gel};
use crate::scale::u;
use crate::state::Status;
use crate::theme::{Palette, gb};
use gpui::{Div, FontWeight, Hsla, IntoElement, ParentElement, Styled, div, px, rgb};

/// A chat's status as a fill: working, waiting for the person, background;
/// resting is the plain face, and a chat the core is not up to tell of the
/// well.
pub fn status_fill(p: &Palette, status: Status) -> Hsla {
    match status {
        Status::Working => p.ok,
        Status::Waiting => p.attention,
        Status::Background => p.info,
        Status::Resting => p.surface,
        Status::NoCore => p.well,
    }
}

/// A capsule in the gel of `fill`, or the plain gel where None.
pub fn capsule(p: &Palette, fill: Option<Hsla>, content: impl IntoElement) -> Div {
    capsule_gel(gel_for(p, fill), false, content)
}

/// A capsule a click does something with: it swells under the pointer.
pub fn capsule_raised(p: &Palette, fill: Option<Hsla>, content: impl IntoElement) -> Div {
    capsule_gel(gel_for(p, fill), true, content)
}

fn gel_for(p: &Palette, fill: Option<Hsla>) -> Gel {
    fill.map_or_else(|| Gel::neutral(p), |f| Gel::of_fill(p, f))
}

/// The working and waiting helper lozenges used in the pane and status bar.
/// The callers supply the labels and attach the popover openers.
pub fn helper_pills(p: &Palette, working: impl IntoElement, waiting: Option<impl IntoElement>) -> (Div, Option<Div>) {
    (capsule_raised(p, Some(p.info), working), waiting.map(|label| capsule_raised(p, Some(p.attention), label)))
}

/// A capsule in the gel `g`, `raised` where a click does something.
pub fn capsule_gel(g: Gel, raised: bool, content: impl IntoElement) -> Div {
    let face = gel(g, px(999.)).gloss_radius(px(999.));
    div()
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .h(u(H_PILL))
        .px(u(9.))
        .rounded_full()
        .text_color(g.text)
        .font_weight(FontWeight::BOLD)
        .whitespace_nowrap()
        .child(if raised { face.swell().hover() } else { face })
        .child(div().relative().flex().flex_1().min_w_0().items_center().gap(u(5.)).child(content))
}

/// A capsule for a reading rather than a status, its text a step quieter: how
/// full a context is, when a limit resets.
pub fn capsule_soft(p: &Palette, content: impl IntoElement) -> Div {
    capsule(p, None, content).font_weight(FontWeight::NORMAL).text_color(p.text_dim)
}

/// A chat's status as a capsule with its word.
pub fn status_chip(p: &Palette, status: Status) -> Div {
    capsule(p, Some(status_fill(p, status)), status.word().to_uppercase())
}

/// A small badge: a draft, a pane's number, a count.
pub fn badge(p: &Palette, fill: Option<Hsla>, label: impl IntoElement) -> Div {
    let g = gel_for(p, fill);
    div()
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .px(u(6.))
        .h(u(H_BADGE))
        .rounded(u(R))
        .text_color(g.text)
        .font_weight(FontWeight::BOLD)
        .whitespace_nowrap()
        .child(gel(g, u(R)))
        .child(div().relative().child(label))
}

/// A quiet capsule that names what something is or whom it is for: no gel,
/// so that a status beside it is the louder.
pub fn tag(p: &Palette, label: impl IntoElement) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .h(u(17.))
        .px(u(6.))
        .rounded_full()
        .bg(tint(p))
        .shadow(sunk_tag(p))
        .text_color(p.text_dim)
        .font_weight(FontWeight::NORMAL)
        .whitespace_nowrap()
        .child(label)
}

fn bead(look: Look, size: f32) -> Div {
    div().relative().flex_none().size(u(size)).child(drawn(look, px(999.)))
}

/// A round bead in `fill`, `size` across, in a soft ring of shade.
pub fn dot(fill: Hsla, size: f32) -> Div {
    bead(Look::Dot { color: fill, edge: None }, size)
}

/// A bead on a gel, a thin dark line round it to keep it off the body.
pub fn dot_on_gel(fill: Hsla, size: f32) -> Div {
    bead(Look::Dot { color: fill, edge: Some(Hsla::from(rgb(gb::DARK0_H)).opacity(0.8)) }, size)
}

/// A chat's status as a dot, where a word does not fit: a hollow ring while
/// the chat rests, a fainter one while the core is not up to tell.
pub fn status_dot(p: &Palette, status: Status) -> Div {
    match status {
        Status::Resting => hollow_dot(p.muted(), 8.),
        Status::NoCore => hollow_dot(rgb(if p.dark { gb::DARK3 } else { gb::LIGHT4 }).into(), 8.),
        _ => dot(status_fill(p, status), 8.),
    }
}

/// The same dot in a list's row: a hollow one on the selection bar is drawn
/// in the bar's text, since its own gray is lost on the blue.
pub fn row_dot(p: &Palette, status: Status, selected: bool) -> Div {
    match status {
        Status::Resting | Status::NoCore if selected => hollow_dot(selected_text(p), 8.),
        _ => status_dot(p, status),
    }
}

pub fn hollow_dot(color: Hsla, size: f32) -> Div {
    bead(Look::Hollow(color), size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::contrast;

    /// What a tag says is read as the body text is, on whatever it is put.
    #[test]
    fn a_tag_is_read_on_every_ground() {
        for p in [Palette::dark(), Palette::light()] {
            let tint = tint(&p);
            for ground in [p.surface, p.board, p.ground] {
                let over = crate::kit::mix(ground, tint.opacity(1. / tint.a), tint.a);
                let ratio = contrast(p.text_dim, over);
                assert!(ratio >= 7., "{ratio:.2}:1, dark={}", p.dark);
            }
        }
    }
}

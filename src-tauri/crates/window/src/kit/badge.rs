//! Capsules, badges, tags and dots: a chat's status, a count, a draft, a
//! pane's number. Aqua lozenges in a status fill with dark text, or the plain
//! gray one; a capsule is round-ended, a badge a small rounded one, a tag a
//! flat quiet capsule that only names a kind, a quoted name a box with a
//! line round it, a dot a flat bead in a soft ring of shade, or a hollow one.

use super::paint::{Gel, H_BADGE, H_PILL, R, dot_fill, selected_text, soft_text, sunk_tag, tint};
use crate::glow::{Look, drawn, gel};
use crate::scale::u;
use crate::state::Status;
use crate::theme::{Palette, gb};
use gpui::{Div, FontWeight, Hsla, IntoElement, ParentElement, Styled, div, px, rgb};

/// A chat's status as a fill: working, waiting for the person, background;
/// resting is the plain face, and a chat the core is not up to tell of the
/// well. The one place a status gets its color: the chat list, the status
/// bar, a pane's title bar and the helpers draw it through here.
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

/// A capsule's room at each end of what it says.
pub const PILL_PAD: f32 = 9.;

/// A capsule in the gel `g`, `raised` where a click does something.
pub fn capsule_gel(g: Gel, raised: bool, content: impl IntoElement) -> Div {
    let face = gel(g, px(999.)).gloss_radius(px(999.));
    div()
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .h(u(H_PILL))
        .px(u(PILL_PAD))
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
    capsule(p, None, content).font_weight(FontWeight::NORMAL).text_color(soft_text(p))
}

/// A chat's status as a capsule with its word.
pub fn status_chip(p: &Palette, status: Status) -> Div {
    #[cfg(test)]
    drawn_status::note("chip", status);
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

/// A name someone else chose, beside Luna's own words: a box with a line
/// round it, which nothing Luna says stands in.
pub fn quoted(p: &Palette, name: impl IntoElement) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .h(u(18.))
        .px(u(5.))
        .rounded(u(R))
        .border(u(1.))
        .border_color(p.muted())
        .bg(p.raise)
        .text_color(p.text)
        .font_weight(FontWeight::NORMAL)
        .whitespace_nowrap()
        .child(name)
}

fn bead(look: Look, size: f32) -> Div {
    div().relative().flex_none().size(u(size)).child(drawn(look, px(999.)))
}

/// A round bead for `fill`, `size` across, in a soft ring of shade, on a
/// ground of the window's (`dot_fill`).
pub fn dot(p: &Palette, fill: Hsla, size: f32) -> Div {
    bead(Look::Dot { color: dot_fill(p, fill), edge: None }, size)
}

/// A bead on a gel, a thin dark line round it to keep it off the body.
pub fn dot_on_gel(fill: Hsla, size: f32) -> Div {
    bead(Look::Dot { color: fill, edge: Some(Hsla::from(rgb(gb::DARK0_H)).opacity(0.8)) }, size)
}

/// A chat's status as a dot, where a word does not fit: a hollow ring while
/// the chat rests, a smaller one while the core is not up to tell.
pub fn status_dot(p: &Palette, status: Status) -> Div {
    #[cfg(test)]
    drawn_status::note("dot", status);
    match status {
        Status::Resting | Status::NoCore => ring_dot(status, p.muted()),
        _ => dot(p, status_fill(p, status), 8.),
    }
}

/// The dot before how many chats have a status: the status's own while any
/// does, a quiet gray bead for none.
pub fn count_dot(p: &Palette, status: Status, n: usize) -> Div {
    #[cfg(test)]
    drawn_status::note("count", status);
    match status {
        _ if n == 0 => dot(p, p.text_dim, COUNT_DOT),
        Status::Resting | Status::NoCore => hollow_dot(p.muted(), COUNT_DOT),
        _ => dot(p, status_fill(p, status), COUNT_DOT),
    }
}

/// How wide `count_dot` is.
pub const COUNT_DOT: f32 = 7.;

/// The same dot in a list's row: on the selection bar, whose blue and gray
/// its colors are lost on, it is drawn in a line of the bar's text.
pub fn row_dot(p: &Palette, status: Status, selected: bool) -> Div {
    #[cfg(test)]
    drawn_status::note("row", status);
    match status {
        _ if !selected => status_dot(p, status),
        Status::Resting | Status::NoCore => ring_dot(status, selected_text(p)),
        _ => bead(Look::Dot { color: status_fill(p, status), edge: Some(selected_text(p)) }, 8.),
    }
}

/// The hollow ring of a chat that rests or has no core, in the room of a dot.
fn ring_dot(status: Status, color: Hsla) -> Div {
    let size = if status == Status::NoCore { 6. } else { 8. };
    div().flex_none().flex().items_center().justify_center().size(u(8.)).child(hollow_dot(color, size))
}

pub fn hollow_dot(color: Hsla, size: f32) -> Div {
    bead(Look::Hollow(color), size)
}

/// What drew a status through this module, for the tests: no selector reads
/// a color, so one drawn elsewhere shows as a part missing here.
#[cfg(test)]
pub(crate) mod drawn_status {
    use super::Status;
    use std::cell::RefCell;

    thread_local! {
        static DRAWN: RefCell<Vec<(&'static str, Status)>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn note(part: &'static str, status: Status) {
        DRAWN.with(|d| d.borrow_mut().push((part, status)));
    }

    /// What was drawn since the last call.
    pub(crate) fn take() -> Vec<(&'static str, Status)> {
        DRAWN.with(RefCell::take)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::mix;
    use crate::kit::paint::selection;
    use crate::theme::contrast;

    /// What a tag says is read as the body text is, on whatever it is put.
    #[test]
    fn a_tag_is_read_on_every_ground() {
        for p in [Palette::dark(), Palette::light()] {
            let tint = tint(&p);
            for ground in [p.surface, p.board, p.ground] {
                let over = mix(ground, tint.opacity(1. / tint.a), tint.a);
                let ratio = contrast(p.text_dim, over);
                assert!(ratio >= 7., "{ratio:.2}:1, dark={}", p.dark);
            }
        }
    }

    /// A name an agent chose is set apart by the line round it, which is
    /// seen from the dialog and from the name's own ground alike.
    #[test]
    fn a_quoted_name_stands_apart_on_every_ground() {
        for p in [Palette::dark(), Palette::light()] {
            assert!(contrast(p.text, p.raise) >= 7., "the name, dark={}", p.dark);
            for ground in [p.surface, p.board, p.ground, p.raise] {
                let ratio = contrast(p.muted(), ground);
                assert!(ratio >= 3., "its line on {ground:?}, dark={}: {ratio:.2}:1", p.dark);
            }
        }
    }

    /// Every color a dot is drawn in, on every ground of the window's.
    #[test]
    fn every_dot_is_seen_wherever_it_stands() {
        for p in [Palette::dark(), Palette::light()] {
            let dots = [
                ("working", p.ok),
                ("waiting", p.attention),
                ("background", p.info),
                ("trouble", p.error),
                ("claude", Gel::claude(&p).c2),
                ("codex", Gel::codex(&p).c2),
                ("none", p.text_dim),
                ("resting", p.muted()),
            ];
            for (ground, fill) in [("a card", p.surface), ("a region", p.board), ("the ground", p.ground), ("a lit row", p.raise)] {
                for (dot, color) in dots {
                    let ratio = contrast(dot_fill(&p, color), fill);
                    // Trouble is never told on a lit row.
                    let never = dot == "trouble" && ground == "a lit row";
                    assert!(ratio >= 3. || never, "{dot} on {ground}, dark={}: {ratio:.2}:1", p.dark);
                }
            }
            // A chosen row's dot has a line of the bar's text round it.
            for active in [true, false] {
                let (top, bottom, text) = selection(&Palette { active, ..p });
                let ratio = contrast(text, mix(top, bottom, 0.5));
                assert!(ratio >= 3., "on the bar, active={active}, dark={}: {ratio:.2}:1", p.dark);
            }
        }
    }
}

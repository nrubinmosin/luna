//! Capsules, badges and dots: a chat's status, a count, a draft, a pane's
//! number. Glossy, in a status fill with dark text, or the plain face.

use super::paint::{H, H_SMALL, R_SMALL, Shape, Shine, glass, gloss, lifted};
use crate::scale::u;
use crate::state::Status;
use crate::theme::Palette;
use gpui::prelude::FluentBuilder;
use gpui::{Div, FontWeight, Hsla, IntoElement, ParentElement, Styled, div};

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

/// A capsule: `fill` and its text, or the plain face where None; `large`
/// is the status bar's, a control's height.
pub fn capsule(p: &Palette, fill: Option<(Hsla, Hsla)>, large: bool, content: impl IntoElement) -> Div {
    let (bg, fg) = fill.unwrap_or((p.surface, p.text_dim));
    let h = u(if large { H } else { H_SMALL });
    div()
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .gap(u(5.))
        .h(h)
        .px(u(if large { 7. } else { 6. }))
        .rounded_full()
        .border_1()
        .border_color(p.frame)
        .bg(gloss(bg))
        .when(large, |d| d.shadow(lifted()))
        .text_color(fg)
        .when(!large, |d| d.text_size(u(10.)))
        .font_weight(FontWeight::BOLD)
        .whitespace_nowrap()
        .child(glass(p, if fill.is_some() { Shine::Strong } else { Shine::Soft }, Shape::Capsule(h)))
        .child(div().relative().flex().items_center().gap(u(5.)).child(content))
}

/// A chat's status as a capsule with its word.
pub fn status_chip(p: &Palette, status: Status) -> Div {
    capsule(p, Some(status_fill(p, status)), false, status.word().to_uppercase())
}

/// A small badge: a draft, a pane's number, a count.
pub fn badge(p: &Palette, fill: Option<Hsla>, label: impl IntoElement) -> Div {
    let (bg, fg) = match fill {
        Some(fill) => (fill, p.on_status),
        None => (p.surface, p.text),
    };
    div()
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .px(u(4.))
        .h(u(H_SMALL))
        .rounded(u(R_SMALL))
        .border_1()
        .border_color(p.frame)
        .bg(gloss(bg))
        .text_color(fg)
        .text_size(u(10.))
        .font_weight(FontWeight::BOLD)
        .child(glass(p, if fill.is_some() { Shine::Strong } else { Shine::Soft }, Shape::rounded(u(R_SMALL))))
        .child(div().relative().child(label))
}

/// A round glossy dot in `fill`, `size` across.
pub fn dot(p: &Palette, fill: Hsla, size: f32) -> Div {
    let side = u(size);
    div().relative().flex_none().size(side).rounded_full().border_1().border_color(p.frame).bg(gloss(fill)).child(glass(
        p,
        Shine::Strong,
        Shape::Capsule(side),
    ))
}

/// A chat's status as a dot, where a word does not fit.
pub fn status_dot(p: &Palette, status: Status) -> Div {
    dot(p, status_fill(p, status).0, 10.)
}

//! A box to tick and a radio: sunken and empty when off, the gel with a
//! tick or a dot when on, the label beside.

use super::button::{OnClick, id_of};
use super::paint::{Shape, Shine, disabled_text, glass, gloss, lifted, sunk};
use crate::glow::glow;
use crate::scale::u;
use crate::selector::Selector;
use crate::theme::Palette;
use gpui::prelude::FluentBuilder;
use gpui::{
    ClickEvent, Div, FontWeight, InteractiveElement, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, div,
};

/// A box and its label: a tick in the gel when on.
pub fn checkbox(id: &str, p: &Palette, label: impl Into<SharedString>, on: bool, enabled: bool, on_click: OnClick) -> Stateful<Div> {
    mark(id, p, label.into(), on, enabled, false, on_click)
}

/// A radio: round, a dot in the gel when chosen.
pub fn radio(id: &str, p: &Palette, label: impl Into<SharedString>, on: bool, enabled: bool, on_click: OnClick) -> Stateful<Div> {
    mark(id, p, label.into(), on, enabled, true, on_click)
}

fn mark(id: &str, p: &Palette, label: SharedString, on: bool, enabled: bool, round: bool, on_click: OnClick) -> Stateful<Div> {
    let side = u(14.);
    let radius = if round { side / 2. } else { u(3.) };
    let fg = if enabled { p.text } else { disabled_text(p) };
    let lit = on && enabled;
    let inner = match (on, round) {
        (false, _) => div(),
        (true, false) => div()
            .relative()
            .text_size(u(11.))
            .line_height(u(12.))
            .font_weight(FontWeight::BOLD)
            .text_color(if lit { p.sel_fg } else { fg })
            .child("✓"),
        (true, true) => div().relative().size(u(6.)).rounded_full().bg(if lit { p.sel_fg } else { fg }),
    };
    let square = div()
        .relative()
        .flex_none()
        .size(side)
        .flex()
        .items_center()
        .justify_center()
        .rounded(radius)
        .border_1()
        .border_color(p.frame)
        .map(|d| {
            if lit {
                d.bg(gloss(p.sel_bg)).shadow(lifted()).child(glass(
                    p,
                    Shine::Strong,
                    if round { Shape::Capsule(side) } else { Shape::rounded(radius) },
                ))
            } else {
                d.bg(if enabled { p.well } else { p.surface }).shadow(sunk())
            }
        })
        .when(enabled, |d| d.child(glow(radius)))
        .child(inner);
    let selector = id.to_owned();
    div()
        .id(id_of(id))
        .selector(move || selector.clone())
        .flex()
        .flex_none()
        .items_center()
        .gap(u(6.))
        .min_h(u(18.))
        .text_color(fg)
        .child(square)
        .when(!label.is_empty(), |d| d.child(div().min_w_0().child(label)))
        .when(enabled, |d| {
            d.on_click(move |_: &ClickEvent, window, cx| {
                cx.stop_propagation();
                on_click(window, cx)
            })
        })
}

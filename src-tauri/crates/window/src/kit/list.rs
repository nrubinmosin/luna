//! A source list, as the sidebar, Settings' pages and the Library's lists
//! are: on the well, a group's heading in small dim capitals, rows that
//! step to a lighter tone under the pointer, the selected one Snow
//! Leopard's selection bar: a blue gradient the width of the list, inset a
//! little from its edges, gray while the window is not the active one.

use super::paint::{R, selected_text, selection};
use crate::glow::{Look, bar};
use crate::scale::u;
use crate::theme::Palette;
use gpui::prelude::FluentBuilder;
use gpui::{Div, FontWeight, IntoElement, ParentElement, SharedString, Styled, div};

/// A group's heading.
pub fn heading(p: &Palette, text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(u(4.))
        .px(u(12.))
        .pt(u(8.))
        .pb(u(2.))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_size(u(11.))
        .font_weight(FontWeight::BOLD)
        .text_color(p.text_dim)
        .child(text.into().to_uppercase())
}

/// A row's face: `selected` the selection bar; a tonal step under the
/// pointer otherwise. The caller gives it its id, click and children.
pub fn row(p: &Palette, selected: bool) -> Div {
    let (top, bottom, _) = selection(p);
    let look = Look::Bar { top, bottom, hover: p.raise, selected };
    let d = div().relative().flex().flex_none().items_center().gap(u(6.)).mx(u(2.)).px(u(10.)).h(u(24.)).whitespace_nowrap();
    let d = if selected { d.text_color(selected_text(p)) } else { d.text_color(p.text) };
    d.child(bar(look, u(R))).when(selected, |d| d.font_weight(FontWeight::BOLD))
}

/// A row with just a label in it.
pub fn label_row(p: &Palette, selected: bool, label: impl IntoElement) -> Div {
    row(p, selected).child(div().relative().flex_1().min_w_0().truncate().child(label))
}

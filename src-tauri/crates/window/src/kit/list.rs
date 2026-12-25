//! A source list, as the sidebar, Settings' pages and the Library's lists
//! are: on the well, a group's heading in small dim capitals, rows that
//! step to a lighter tone under the pointer, the selected one Snow
//! Leopard's selection bar: a blue gradient the width of the list, inset a
//! little from its edges, gray while the window is not the active one.

use super::paint::{R, ring, selected_text, selection};
use crate::glow::{Focused, Look, bar, posed_lit};
use crate::scale::u;
use crate::theme::Palette;
use gpui::prelude::FluentBuilder;
use gpui::{Div, FocusHandle, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, div};
use std::rc::Rc;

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
    row_faced(p, selected, None)
}

/// A row the keyboard can be on: ringed while `focus` has it.
pub fn row_for(p: &Palette, selected: bool, focus: &FocusHandle) -> Div {
    let focus = focus.clone();
    row_faced(p, selected, Some(Rc::new(move |window, _| focus.is_focused(window) && window.last_input_was_keyboard())))
}

fn row_faced(p: &Palette, selected: bool, focused: Option<Focused>) -> Div {
    let (top, bottom, _) = selection(p);
    // On the bar, whose blue the ring's would be lost on, the bar's text.
    let ring = if selected { selected_text(p) } else { ring(p).0 };
    let look = Look::Bar { top, bottom, hover: p.raise, selected, active: p.active, ring };
    let d = div().relative().flex().flex_none().items_center().gap(u(6.)).mx(u(2.)).px(u(10.)).h(u(24.)).whitespace_nowrap();
    let d = if selected { d.text_color(selected_text(p)) } else { d.text_color(p.text) };
    let face = bar(look, u(R)).when_some(focused, |face, focused| face.focus(focused));
    d.child(face).when(selected, |d| d.font_weight(FontWeight::BOLD))
}

/// What a row of two lines holds: a name, `beside` it a mark or a meter, and
/// under it how it stands.
pub fn two_lines(
    p: &Palette,
    selected: bool,
    name: impl Into<SharedString>,
    beside: Option<impl IntoElement>,
    line: impl Into<SharedString>,
) -> Div {
    let name = div().flex_1().min_w_0().truncate().font_weight(FontWeight::BOLD).child(name.into());
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(div().flex().items_center().gap(u(6.)).child(name).children(beside))
        .child(div().truncate().font_weight(FontWeight::NORMAL).when(!selected, |d| d.text_color(p.text_dim)).child(line.into()))
}

/// A page's row in a panel's side list: its name alone, bold, a step
/// quieter than the chosen one's.
pub fn label_row(p: &Palette, selected: bool, label: impl IntoElement) -> Div {
    let lit = p.text;
    let quiet = if posed_lit() { lit } else { p.text_dim };
    let row = row(p, selected).font_weight(FontWeight::BOLD).when(!selected, |d| d.text_color(quiet).hover(move |s| s.text_color(lit)));
    row.child(div().relative().flex_1().min_w_0().truncate().child(label))
}

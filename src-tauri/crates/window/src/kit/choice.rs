//! A box to tick, a radio, a toggle and a stepper, every one drawn (never a
//! font's glyph): a sunken well when off, the blue gel with a mark that
//! springs in when on, the label beside.

use super::button::{OnClick, id_of};
use super::paint::{Gel, H, R, Ringed, disabled_text, hover_glow, r, sunk, sunk_edged};
use crate::glow::{Look, drawn, gel};
use crate::scale::u;
use crate::selector::Selector;
use crate::theme::Palette;
use gpui::prelude::FluentBuilder;
use gpui::{
    ClickEvent, Div, FontWeight, InteractiveElement, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, div,
};

/// What a box shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tick {
    Off,
    On,
    /// A dash: chosen, but not in full, or not in effect.
    Part,
}

/// A box and its label: a tick in the gel when on.
pub fn check(id: &str, p: &Palette, label: impl Into<SharedString>, on: bool, enabled: bool, on_click: OnClick) -> Stateful<Div> {
    mark(id, p, label.into(), if on { Tick::On } else { Tick::Off }, enabled, false, on_click)
}

/// A box that has a third state, the dash.
pub fn check_part(id: &str, p: &Palette, label: impl Into<SharedString>, tick: Tick, enabled: bool, on_click: OnClick) -> Stateful<Div> {
    mark(id, p, label.into(), tick, enabled, false, on_click)
}

/// A radio: round, a dot in the gel when chosen.
#[cfg_attr(not(feature = "shots"), allow(dead_code))]
pub fn radio(id: &str, p: &Palette, label: impl Into<SharedString>, on: bool, enabled: bool, on_click: OnClick) -> Stateful<Div> {
    mark(id, p, label.into(), if on { Tick::On } else { Tick::Off }, enabled, true, on_click)
}

fn mark(id: &str, p: &Palette, label: SharedString, tick: Tick, enabled: bool, round: bool, on_click: OnClick) -> Stateful<Div> {
    let side = u(14.);
    let radius = if round { side / 2. } else { u(4.) };
    let fg = if enabled { p.text } else { disabled_text(p) };
    let look = Look::Mark {
        round,
        on: tick == Tick::On,
        gel: Gel::mark(p),
        well: p.well,
        sunk: sunk_edged(p),
        ring: hover_glow(p),
        mark: p.sel_fg,
        dash: (tick == Tick::Part).then_some(fg),
    };
    let square = div().relative().flex_none().size(side).rounded(radius).child(drawn(look, radius).enabled(enabled).hover());
    let selector = id.to_owned();
    div()
        .id(id_of(id))
        .selector(move || selector.clone())
        .flex()
        .flex_none()
        .items_center()
        .gap(u(6.))
        .map(|d| {
            if label.is_empty() {
                d.ring_round(p, if round { 7. } else { 4. })
            } else {
                // Room for the ring round both, which takes none of the row's.
                d.min_h(u(18.)).px(u(4.)).mx(u(-4.)).ring_inside(p, R)
            }
        })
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

/// A toggle: a sunken track and a knob that slides over, the blue gel
/// behind it when on.
#[cfg_attr(not(feature = "shots"), allow(dead_code))]
pub fn switch(id: &str, p: &Palette, on: bool, enabled: bool, on_click: OnClick) -> Stateful<Div> {
    let look = Look::Switch { on, gel: Gel::mark(p), well: p.well, sunk: sunk_edged(p), ring: hover_glow(p) };
    let selector = id.to_owned();
    div()
        .id(id_of(id))
        .selector(move || selector.clone())
        .relative()
        .flex_none()
        .w(u(32.))
        .h(u(16.))
        .ring_round(p, 8.)
        .child(drawn(look, u(8.)).enabled(enabled).hover())
        .when(enabled, |d| {
            d.on_click(move |_: &ClickEvent, window, cx| {
                cx.stop_propagation();
                on_click(window, cx)
            })
        })
}

/// A stepper: a number between a minus and a plus, in one well; `keyboard`,
/// each a stop of it while it takes a click.
pub fn stepper(
    id: &str,
    p: &Palette,
    value: impl Into<SharedString>,
    dec: Option<OnClick>,
    inc: Option<OnClick>,
    keyboard: bool,
) -> Stateful<Div> {
    let text = if dec.is_some() || inc.is_some() { p.text } else { disabled_text(p) };
    let part = |key: &str, label: &'static str, on_click: Option<OnClick>| {
        let enabled = on_click.is_some();
        let g = Gel::neutral(p);
        let sel = format!("{id}-{key}");
        let face = div()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .w(u(20.))
            .h(u(H - 4.))
            .rounded(r())
            .text_color(if enabled { g.text } else { disabled_text(p) })
            .font_weight(FontWeight::BOLD)
            .child(gel(g, r()).enabled(enabled).hover())
            .child(div().relative().child(label));
        div().id(id_of(&sel)).selector(move || sel.clone()).ring_round(p, R).child(face).when_some(on_click, |d, on_click| {
            d.when(keyboard, |d| d.focusable().tab_stop(true)).on_click(move |_: &ClickEvent, window, cx| {
                cx.stop_propagation();
                on_click(window, cx)
            })
        })
    };
    let selector = id.to_owned();
    div()
        .id(id_of(id))
        .selector(move || selector.clone())
        .flex()
        .flex_none()
        .items_center()
        .gap(u(2.))
        .p(u(2.))
        .rounded(u(7.))
        .bg(p.well)
        .shadow(sunk(p))
        .child(part("dec", "−", dec))
        .child(div().w(u(50.)).flex().justify_center().font_weight(FontWeight::BOLD).text_color(text).child(value.into()))
        .child(part("inc", "+", inc))
}

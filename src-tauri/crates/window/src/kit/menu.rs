//! Menus and the drop-down list: a rounded window casting a shadow, its
//! lines lit in the gel under the pointer, a tick before the one chosen,
//! headings and rules between groups. A drop-down's face is a raised
//! button with the choice and ▾, its list such a menu hung under it.

use super::button::{OnClick, id_of};
use super::paint::{H, R_FRAME, Shape, Shine, bar, cast, disabled_text, glass, gloss, lifted, r};
use crate::glow::glow;
use crate::scale::u;
use crate::selector::Selector;
use crate::theme::Palette;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, ClickEvent, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, Pixels, SharedString, Stateful,
    StatefulInteractiveElement, Styled, anchored, deferred, div,
};

/// One line of a menu.
pub enum Line {
    Item(MenuItem),
    /// A group's heading, dim.
    Heading(SharedString),
    /// A rule between groups.
    Rule,
}

pub struct MenuItem {
    pub id: String,
    pub label: SharedString,
    /// A tick before it: the one chosen, or a box ticked.
    pub ticked: bool,
    pub enabled: bool,
    /// Under a heading: set in.
    pub indent: bool,
    /// Its key, dim on the right.
    pub key: Option<SharedString>,
    pub on_click: OnClick,
}

impl MenuItem {
    pub fn new(id: impl Into<String>, label: impl Into<SharedString>, on_click: OnClick) -> MenuItem {
        MenuItem { id: id.into(), label: label.into(), ticked: false, enabled: true, indent: false, key: None, on_click }
    }

    pub fn ticked(mut self, ticked: bool) -> Self {
        self.ticked = ticked;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn indent(mut self, indent: bool) -> Self {
        self.indent = indent;
        self
    }

    pub fn key(mut self, key: impl Into<SharedString>) -> Self {
        self.key = Some(key.into());
        self
    }
}

/// A menu's window: its lines, at least `min_w` wide, its own id and
/// selector `id`. It takes the clicks under it (`occlude`).
pub fn menu(id: &str, p: &Palette, min_w: Pixels, lines: Vec<Line>) -> Stateful<Div> {
    let any_tick = lines.iter().any(|l| matches!(l, Line::Item(i) if i.ticked));
    let selector = id.to_owned();
    div()
        .id(id_of(id))
        .selector(move || selector.clone())
        .occlude()
        .flex()
        .flex_col()
        .min_w(min_w)
        .max_h(u(320.))
        .overflow_y_scroll()
        .py(u(4.))
        .bg(p.surface)
        .text_color(p.text)
        .rounded(u(R_FRAME - 1.))
        .border_1()
        .border_color(p.frame)
        .shadow(cast())
        .children(lines.into_iter().map(|l| line(p, any_tick, l)))
}

fn line(p: &Palette, any_tick: bool, l: Line) -> AnyElement {
    match l {
        Line::Rule => div().mx(u(8.)).my(u(3.)).h(u(1.)).bg(p.lo.opacity(0.5)).into_any_element(),
        Line::Heading(text) => div()
            .px(u(10.))
            .pt(u(4.))
            .h(u(H))
            .flex()
            .items_center()
            .text_size(u(11.))
            .font_weight(FontWeight::BOLD)
            .text_color(p.text_dim)
            .whitespace_nowrap()
            .child(text)
            .into_any_element(),
        Line::Item(item) => {
            let MenuItem { id, label, ticked, enabled, indent, key, on_click } = item;
            let fg = if enabled { p.text } else { disabled_text(p) };
            let sel = id.clone();
            let (hi_bg, hi_fg) = (bar(p.sel_bg), p.sel_fg);
            div()
                .id(id_of(&id))
                .selector(move || sel.clone())
                .flex()
                .items_center()
                .gap(u(6.))
                .mx(u(4.))
                .pl(u(if indent { 14. } else { 6. }))
                .pr(u(8.))
                .h(u(H + 2.))
                .rounded(u(4.))
                .text_color(fg)
                .whitespace_nowrap()
                .when(any_tick, |d| d.child(div().flex_none().w(u(12.)).font_weight(FontWeight::BOLD).children(ticked.then_some("✓"))))
                .child(div().flex_1().child(label))
                .children(key.map(|k| div().flex_none().pl(u(16.)).text_color(p.text_dim).child(k)))
                .when(enabled, |d| {
                    d.hover(move |s| s.bg(hi_bg).text_color(hi_fg)).on_click(move |_: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        on_click(window, cx)
                    })
                })
                .into_any_element()
        }
    }
}

/// A drop-down list: its face says what is chosen; open, the items hang
/// under it over whatever is there, until one is picked or a click lands
/// elsewhere (`on_close`); a list of boxes ticked one after another keeps
/// it open from its picks. Items of a group follow its
/// heading, indented, as the items are given in order.
pub struct Dropdown {
    pub id: String,
    pub face: SharedString,
    pub open: bool,
    pub enabled: bool,
    pub width: Pixels,
    pub items: Vec<DropItem>,
    pub on_toggle: OnClick,
    pub on_close: OnClick,
}

pub struct DropItem {
    pub label: SharedString,
    /// Chosen, or a box ticked: a tick before it.
    pub chosen: bool,
    pub enabled: bool,
    /// The heading it is listed under; None for the items before any.
    pub group: Option<SharedString>,
    pub pick: OnClick,
}

impl Dropdown {
    pub fn render(self, p: &Palette) -> Stateful<Div> {
        let Dropdown { id, face, open, enabled, width, items, on_toggle, on_close } = self;
        let fg = if enabled { p.text } else { disabled_text(p) };
        let inner = div()
            .relative()
            .flex()
            .items_center()
            .gap(u(4.))
            .w(width)
            .h(u(H))
            .pl(u(8.))
            .rounded(r())
            .border_1()
            .border_color(p.frame)
            .bg(gloss(p.surface))
            .when(enabled, |d| d.shadow(lifted()))
            .text_color(fg)
            .child(glass(p, Shine::Soft, Shape::rounded(r())))
            .when(enabled, |d| d.child(glow(r())))
            .child(div().relative().flex_1().min_w_0().truncate().child(face))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .h_full()
                    .flex()
                    .items_center()
                    .px(u(5.))
                    .border_l_1()
                    .border_color(p.frame.opacity(0.4))
                    .font_weight(FontWeight::BOLD)
                    .child("▾"),
            );
        let selector = id.clone();
        let toggle = on_toggle.clone();
        let mut root = div().id(id_of(&id)).selector(move || selector.clone()).flex_none().child(inner).when(enabled, |d| {
            d.on_click(move |_: &ClickEvent, window, cx| {
                cx.stop_propagation();
                toggle(window, cx)
            })
        });
        if open {
            let list =
                menu(&format!("{id}-list"), p, width, grouped(&id, items)).on_mouse_down_out(move |_, window, cx| on_close(window, cx));
            // Hung under the face: anchored where it is laid out, which a
            // box just below the face's top left puts there.
            let below = div()
                .absolute()
                .top(u(H + 2.))
                .left_0()
                .child(deferred(anchored().snap_to_window_with_margin(u(8.)).child(list)).with_priority(1));
            root = root.relative().child(below);
        }
        root
    }
}

/// The list's lines: each item, and a group's heading before its first.
/// Items keep their numbers (`{id}-{i}`) whatever the headings between them.
fn grouped(id: &str, items: Vec<DropItem>) -> Vec<Line> {
    let mut out = Vec::with_capacity(items.len());
    let mut under: Option<SharedString> = None;
    for (i, item) in items.into_iter().enumerate() {
        if let Some(g) = item.group.clone().filter(|_| item.group != under) {
            out.push(Line::Heading(g));
        }
        under.clone_from(&item.group);
        let DropItem { label, chosen, enabled, group, pick } = item;
        out.push(Line::Item(MenuItem::new(format!("{id}-{i}"), label, pick).ticked(chosen).enabled(enabled).indent(group.is_some())));
    }
    out
}

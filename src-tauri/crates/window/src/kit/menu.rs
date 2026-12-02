//! Menus and the drop-down list: a rounded window casting a shadow, its
//! lines in the selection bar under the pointer, a tick before the one
//! chosen, headings and fade lines between groups. A drop-down's face is a
//! sunken field with the choice and a caret that turns, its list such a
//! menu hung under it.

use super::button::{OnClick, id_of};
use super::paint::{
    H, R, R_MENU, R_WELL, disabled_text, fade, hovered, menu_danger_text, menu_ground, menu_highlight, menu_shadow, sunk, vgrad,
};
use super::scroll::scroll;
use super::tip::Tipped;
use crate::glow::{Look, drawn};
use crate::scale::u;
use crate::selector::Selector;
use crate::theme::Palette;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, ClickEvent, Div, FocusHandle, FontWeight, InteractiveElement, IntoElement, ParentElement, Pixels, SharedString, Stateful,
    StatefulInteractiveElement, Styled, anchored, deferred, div,
};

/// One line of a menu.
pub enum Line {
    Item(MenuItem),
    /// A group's heading, dim, with its selector where it has one.
    Heading(SharedString, Option<String>),
    /// A rule between groups.
    Rule,
}

pub struct MenuItem {
    pub id: String,
    pub label: SharedString,
    hint: Option<SharedString>,
    focus: Option<FocusHandle>,
    /// A tick before it: the one chosen, or a box ticked.
    pub ticked: bool,
    pub enabled: bool,
    /// Performs a destructive action.
    pub danger: bool,
    /// Under a heading: set in.
    pub indent: bool,
    pub on_click: OnClick,
}

impl MenuItem {
    pub fn new(id: impl Into<String>, label: impl Into<SharedString>, on_click: OnClick) -> MenuItem {
        MenuItem {
            id: id.into(),
            label: label.into(),
            hint: None,
            focus: None,
            ticked: false,
            enabled: true,
            danger: false,
            indent: false,
            on_click,
        }
    }

    pub fn hint(mut self, hint: Option<SharedString>) -> Self {
        self.hint = hint;
        self
    }

    pub fn with_focus(mut self, focus: Option<FocusHandle>) -> Self {
        self.focus = focus;
        self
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

    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }
}

/// A menu's window: its lines, at least `min_w` wide, its own id and
/// selector `id`. It takes the clicks under it (`occlude`).
pub fn menu(id: &str, p: &Palette, min_w: Pixels, lines: Vec<Line>) -> Stateful<Div> {
    menu_list(id, p, min_w, lines, None)
}

fn menu_list(id: &str, p: &Palette, min_w: Pixels, lines: Vec<Line>, tips: Option<bool>) -> Stateful<Div> {
    let any_tick = lines.iter().any(|l| matches!(l, Line::Item(i) if i.ticked));
    let selector = id.to_owned();
    div()
        .id(id_of(id))
        .selector(move || selector.clone())
        .occlude()
        .flex()
        .flex_col()
        .min_w(min_w)
        .when(tips.is_some(), |d| d.w(min_w))
        .max_h(u(320.))
        .bg(menu_ground(p))
        .text_color(p.text)
        .rounded(u(R_MENU))
        .shadow(menu_shadow(p))
        .child(scroll(
            id_of("menu-scroll"),
            p,
            div().flex().flex_col().min_h_0().p(u(4.)).children(lines.into_iter().map(|l| line(p, any_tick, l, tips))),
        ))
}

fn line(p: &Palette, any_tick: bool, l: Line, tips: Option<bool>) -> AnyElement {
    match l {
        Line::Rule => fade(p).into_any_element(),
        Line::Heading(text, selector) => div()
            .when_some(selector, |d, s| d.selector(move || s.clone()))
            .px(u(10.))
            .pt(u(4.))
            .h(u(H))
            .flex_none()
            .flex()
            .items_center()
            .text_size(u(11.))
            .font_weight(FontWeight::BOLD)
            .text_color(p.text_dim)
            .whitespace_nowrap()
            .child(text)
            .into_any_element(),
        Line::Item(item) => {
            let MenuItem { id, label, hint, focus, ticked, enabled, danger, indent, on_click } = item;
            let fg = if !enabled {
                disabled_text(p)
            } else if danger {
                menu_danger_text(p)
            } else {
                p.text
            };
            let sel = id.clone();
            let (top, bottom, hi_fg) = menu_highlight(p);
            let highlight = vgrad(top, 0., bottom, 1.);
            div()
                .id(id_of(&id))
                .selector(move || sel.clone())
                .flex()
                .flex_none()
                .items_center()
                .gap(u(6.))
                .relative()
                .pl(u(if indent { 18. } else { 8. }))
                .pr(u(8.))
                .h(u(H))
                .rounded(u(4.))
                .text_color(fg)
                .whitespace_nowrap()
                .when(any_tick, |d| {
                    d.child(div().relative().flex_none().w(u(12.)).font_weight(FontWeight::BOLD).children(ticked.then_some("✓")))
                })
                .child(div().relative().flex_1().when(tips.is_some(), |d| d.min_w_0().truncate()).child(label.clone()))
                .tip(tips.unwrap_or(false), p, vec![label])
                .children(hint.map(|hint| div().flex_none().opacity(0.75).child(hint)))
                .when_some(focus, |d, focus| d.track_focus(&focus).focus_visible(|s| s.bg(highlight).text_color(hi_fg)))
                .when(enabled, |d| {
                    d.when(tips.is_some(), |d| d.focusable().tab_stop(true).focus(move |s| s.bg(highlight).text_color(hi_fg)))
                        .hover(move |s| s.bg(highlight).text_color(hi_fg))
                        .on_click(move |_: &ClickEvent, window, cx| {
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

pub fn caret(open: bool, color: gpui::Hsla, enabled: bool) -> Div {
    div().relative().flex_none().size(u(12.)).child(drawn(Look::Caret { open, color }, u(R)).enabled(enabled))
}

impl Dropdown {
    pub fn render(self, p: &Palette) -> Stateful<Div> {
        self.render_menu(p, None)
    }

    /// Constrain long choices to the menu width and show their text on hover.
    pub fn render_tipped(self, p: &Palette, tips: bool) -> Stateful<Div> {
        self.render_menu(p, Some(tips))
    }

    fn render_menu(self, p: &Palette, tips: Option<bool>) -> Stateful<Div> {
        let Dropdown { id, face, open, enabled, width, items, on_toggle, on_close } = self;
        let fg = if enabled { p.text } else { disabled_text(p) };
        let (hover, shadows) = (hovered(p), sunk(p));
        let inner = div()
            .relative()
            .flex()
            .items_center()
            .justify_between()
            .gap(u(6.))
            .w(width)
            .h(u(H))
            .pl(u(8.))
            .pr(u(4.))
            .rounded(u(R_WELL))
            .bg(p.well)
            .shadow(shadows)
            .when(enabled, |d| d.hover(move |s| s.shadow(hover)))
            .text_color(fg)
            .font_weight(FontWeight::BOLD)
            .child(div().flex_1().min_w_0().truncate().child(face))
            .child(caret(open, p.text_dim, enabled));
        let selector = id.clone();
        let toggle = on_toggle.clone();
        let mut root = div().id(id_of(&id)).selector(move || selector.clone()).flex_none().child(inner).when(enabled, |d| {
            d.on_click(move |_: &ClickEvent, window, cx| {
                cx.stop_propagation();
                toggle(window, cx)
            })
        });
        if open {
            let menu_width = if tips.is_some() { width.max(u(245.)) } else { width };
            let list = menu_list(&format!("{id}-list"), p, menu_width, grouped(&id, items), tips)
                .on_mouse_down_out(move |_, window, cx| on_close(window, cx));
            // Hung under the face: anchored where it is laid out, which a
            // box just below the face's top left puts there.
            let below = div()
                .absolute()
                .top(u(H + 4.))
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
            out.push(Line::Heading(g, Some(format!("{id}-group-{i}"))));
        }
        under.clone_from(&item.group);
        let DropItem { label, chosen, enabled, group, pick } = item;
        out.push(Line::Item(MenuItem::new(format!("{id}-{i}"), label, pick).ticked(chosen).enabled(enabled).indent(group.is_some())));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, Modifiers, Render, TestAppContext, Window, point};
    use std::{cell::Cell, rc::Rc};

    #[gpui::test]
    fn a_long_menu_scrolls_to_its_last_action_with_the_aqua_track(cx: &mut TestAppContext) {
        struct LongMenu(Rc<Cell<Option<usize>>>);

        impl Render for LongMenu {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let lines = (0..16)
                    .map(|i| {
                        let chosen = self.0.clone();
                        Line::Item(MenuItem::new(format!("option-{i}"), format!("Option {i}"), Rc::new(move |_, _| chosen.set(Some(i)))))
                    })
                    .collect();
                menu("long-menu", &Palette::light(), u(180.), lines).w(u(180.)).max_h(u(100.))
            }
        }

        let chosen = Rc::new(Cell::new(None));
        let (_, cx) = cx.add_window_view(|_, _| LongMenu(chosen.clone()));
        cx.run_until_parked();
        cx.simulate_click(point(u(173.), u(96.)), Modifiers::none());
        assert_eq!(chosen.get(), None, "the gutter never picks a row");
        cx.simulate_click(point(u(20.), u(100. - 4. - H / 2.)), Modifiers::none());
        assert_eq!(chosen.get(), Some(15));
    }
}

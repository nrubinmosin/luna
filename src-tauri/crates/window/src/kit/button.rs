//! Buttons: a raised glossy face with its label; the gel for the main one
//! or one that is on, the red gel for what destroys; joined into a row of
//! segments for a choice of a few. Each lights under the pointer and sinks
//! while held (glow.rs).

use super::paint::{H, H_SMALL, Shape, Shine, disabled_text, glass, gloss, lifted, r, sunk};
use crate::glow::glow;
use crate::scale::u;
use crate::selector::Selector;
use crate::theme::Palette;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, Pixels, SharedString,
    Stateful, StatefulInteractiveElement, Styled, Window, div, px,
};
use std::rc::Rc;

/// A click's handler.
pub type OnClick = Rc<dyn Fn(&mut Window, &mut App)>;

pub(crate) fn id_of(id: &str) -> ElementId {
    ElementId::Name(SharedString::from(id.to_owned()))
}

/// What a button's face is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The plain face.
    Plain,
    /// The gel: the main action, or a choice that is on.
    Gel,
    /// The red gel: what deletes or closes for good.
    Danger,
}

/// A button: `Button::new(id, label)`, its look chosen by the calls after,
/// drawn by `render`. Its id is its debug selector too.
pub struct Button {
    id: String,
    label: AnyElement,
    kind: Kind,
    pressed: bool,
    enabled: bool,
    small: bool,
    capsule: bool,
    width: Option<Pixels>,
    on_click: Option<OnClick>,
}

impl Button {
    pub fn new(id: impl Into<String>, label: impl IntoElement) -> Button {
        Button {
            id: id.into(),
            label: label.into_any_element(),
            kind: Kind::Plain,
            pressed: false,
            enabled: true,
            small: false,
            capsule: false,
            width: None,
            on_click: None,
        }
    }

    pub fn gel(mut self) -> Self {
        self.kind = Kind::Gel;
        self
    }

    pub fn danger(mut self) -> Self {
        self.kind = Kind::Danger;
        self
    }

    pub fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }

    /// On, as a toggle: the gel, pressed in.
    pub fn on(mut self, on: bool) -> Self {
        if on {
            self.kind = Kind::Gel;
            self.pressed = true;
        }
        self
    }

    /// Grayed and inert when not.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    /// Round-ended, as the status bar's are.
    pub fn capsule(mut self) -> Self {
        self.capsule = true;
        self
    }

    pub fn w(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    /// What a click does, where it is enabled; the click goes no further.
    pub fn on_click(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }

    pub fn on_click_rc(mut self, f: OnClick) -> Self {
        self.on_click = Some(f);
        self
    }

    pub fn render(self, p: &Palette) -> Stateful<Div> {
        let (id, enabled) = (self.id.clone(), self.enabled);
        let on_click = self.on_click.clone();
        let face = self.face(p);
        let selector = id.clone();
        div().id(id_of(&id)).selector(move || selector.clone()).flex_none().child(face).when_some(on_click.filter(|_| enabled), |d, f| {
            d.on_click(move |_: &ClickEvent, window, cx| {
                cx.stop_propagation();
                f(window, cx)
            })
        })
    }

    /// The face alone, for a caller that puts it in an element of its own
    /// with its id and click (which its glow is keyed by).
    pub fn face(self, p: &Palette) -> Div {
        let Button { label, kind, pressed, enabled, small, capsule, width, .. } = self;
        let h = u(if small { H_SMALL } else { H });
        let (fill, fg) = face_colors(p, kind, enabled);
        let shape = if capsule { Shape::Capsule(h) } else { Shape::rounded(r()) };
        let shine = if kind == Kind::Plain || !enabled { Shine::Soft } else { Shine::Strong };
        div()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .px(u(if small { 6. } else { 9. }))
            .h(h)
            .when_some(width, |d, w| d.w(w).px_0())
            .map(|d| if capsule { d.rounded_full() } else { d.rounded(r()) })
            .border_1()
            .border_color(p.frame)
            .bg(gloss(fill))
            .shadow(if pressed {
                sunk()
            } else if enabled {
                lifted()
            } else {
                Vec::new()
            })
            .text_color(fg)
            .when(small, |d| d.text_size(u(11.)))
            .font_weight(FontWeight::BOLD)
            .whitespace_nowrap()
            .child(glass(p, shine, shape))
            .when(enabled, |d| d.child(glow(if capsule { h / 2. } else { r() })))
            .child(div().relative().flex().items_center().gap(u(4.)).child(label))
    }
}

/// A face's fill and text for its kind.
fn face_colors(p: &Palette, kind: Kind, enabled: bool) -> (Hsla, Hsla) {
    match (enabled, kind) {
        (false, _) => (p.surface, disabled_text(p)),
        (true, Kind::Plain) => (p.surface, p.text),
        (true, Kind::Gel) => (p.sel_bg, p.sel_fg),
        (true, Kind::Danger) => (p.error, p.sel_fg),
    }
}

/// A row of a few choices joined into one control: square where they meet,
/// rounded at the row's ends, the chosen one the gel pressed in.
pub struct Segmented {
    items: Vec<Segment>,
    enabled: bool,
}

pub struct Segment {
    pub id: String,
    pub label: SharedString,
    pub on: bool,
    pub tip: Option<Vec<SharedString>>,
    pub on_click: OnClick,
}

impl Segmented {
    pub fn new() -> Segmented {
        Segmented { items: Vec::new(), enabled: true }
    }

    pub fn item(
        mut self,
        id: impl Into<String>,
        label: impl Into<SharedString>,
        on: bool,
        f: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.items.push(Segment { id: id.into(), label: label.into(), on, tip: None, on_click: Rc::new(f) });
        self
    }

    pub fn segment(mut self, s: Segment) -> Self {
        self.items.push(s);
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// The row, each segment's tooltip shown where `tips` (`tips_on`).
    pub fn render(self, p: &Palette, tips: bool) -> Div {
        use super::tip::Tipped;
        let Segmented { items, enabled } = self;
        let last = items.len().saturating_sub(1);
        let h = u(H);
        div().flex().flex_none().flex_wrap().children(items.into_iter().enumerate().map(|(i, s)| {
            let (first, end) = (i == 0, i == last);
            let (fill, fg) = face_colors(p, if s.on { Kind::Gel } else { Kind::Plain }, enabled);
            let shine = if s.on && enabled { Shine::Strong } else { Shine::Soft };
            let face = div()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .min_w(u(26.))
                .px(u(8.))
                .h(h)
                .border_1()
                .border_color(p.frame)
                .when(!first, |d| d.border_l_0())
                .when(first, |d| d.rounded_l(r()))
                .when(end, |d| d.rounded_r(r()))
                .bg(gloss(fill))
                .when(s.on, |d| d.shadow(sunk()))
                .text_color(fg)
                .font_weight(FontWeight::BOLD)
                .whitespace_nowrap()
                .child(glass(p, shine, Shape::Rounded { radius: r(), left: first, right: end }))
                .when(enabled, |d| d.child(glow(if first || end { r() } else { px(0.) })))
                .child(div().relative().child(s.label));
            let sel = s.id.clone();
            let click = s.on_click;
            div()
                .id(id_of(&s.id))
                .selector(move || sel.clone())
                .child(face)
                .when_some(s.tip.filter(|_| tips), |d, lines| d.tip(true, p, lines))
                .when(enabled && !s.on, |d| {
                    d.on_click(move |_: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        click(window, cx)
                    })
                })
        }))
    }
}

impl Default for Segmented {
    fn default() -> Self {
        Segmented::new()
    }
}

/// A plain button's face, in an element of the caller's that has its id
/// and click.
pub fn face(p: &Palette, label: impl IntoElement) -> Div {
    Button::new("", label).face(p)
}

/// A toggle's face: the gel pressed in when on.
pub fn toggle(p: &Palette, on: bool, label: impl IntoElement) -> Div {
    Button::new("", label).on(on).face(p)
}

/// A button with its id and click: grayed and inert when not `enabled`.
pub fn button(id: &str, p: &Palette, label: impl Into<SharedString>, enabled: bool, on_click: OnClick) -> Stateful<Div> {
    Button::new(id, label.into()).enabled(enabled).on_click_rc(on_click).render(p)
}

/// The button a panel's main action is: the gel.
pub fn primary(id: &str, p: &Palette, label: impl Into<SharedString>, enabled: bool, on_click: OnClick) -> Stateful<Div> {
    Button::new(id, label.into()).gel().enabled(enabled).on_click_rc(on_click).render(p)
}

/// A few choices joined in one row, each `{id}-{i}`.
pub fn segmented(id: &str, p: &Palette, choices: Vec<(SharedString, bool, OnClick)>, enabled: bool) -> Div {
    segmented_tipped(id, p, choices.into_iter().map(|(label, on, f)| (label, on, f, None)).collect(), enabled, false)
}

/// The same, a choice with a hint showing it as its tooltip where `tips`.
pub fn segmented_tipped(
    id: &str,
    p: &Palette,
    choices: Vec<(SharedString, bool, OnClick, Option<SharedString>)>,
    enabled: bool,
    tips: bool,
) -> Div {
    let mut row = Segmented::new().enabled(enabled);
    for (i, (label, on, on_click, hint)) in choices.into_iter().enumerate() {
        row = row.segment(Segment { id: format!("{id}-{i}"), label, on, tip: hint.map(|h| vec![h]), on_click });
    }
    row.render(p, tips)
}

/// A frame's or a pane's close box: a small round button with ×.
pub fn close_box(id: impl Into<String>, p: &Palette, f: impl Fn(&mut Window, &mut App) + 'static) -> Stateful<Div> {
    Button::new(id, "×").small().w(u(H_SMALL + 4.)).on_click(f).render(p)
}

//! Buttons: an Aqua lozenge with its label; the blue gel for the main one
//! or one that is on, the red gel for what destroys, a flat one that only
//! lights under the pointer; a choice of a few as segments in a well, the
//! chosen one a gel that pops; a link in a line of text. Each lifts and
//! glows under the pointer and sinks while held (glow.rs). One that takes no
//! click is a faint gray, whatever it is for.

use super::paint::{Gel, H, H_SMALL, R, Ringed, link_shade, r, sunk};
use crate::glow::{gel, wash};
use crate::scale::u;
use crate::selector::Selector;
use crate::theme::{Palette, gb};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, FocusHandle, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, Pixels,
    SharedString, Stateful, StatefulInteractiveElement, Styled, UnderlineStyle, Window, div, rgb,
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
    /// No face until the pointer is over it: a close box, a quiet action.
    Flat,
}

/// A button: `Button::new(id, label)`, its look chosen by the calls after,
/// drawn by `render`. Its id is its debug selector too.
pub struct Button {
    id: String,
    label: AnyElement,
    kind: Kind,
    enabled: bool,
    small: bool,
    width: Option<Pixels>,
    on_click: Option<OnClick>,
}

impl Button {
    pub fn new(id: impl Into<String>, label: impl IntoElement) -> Button {
        Button {
            id: id.into(),
            label: label.into_any_element(),
            kind: Kind::Plain,
            enabled: true,
            small: false,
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

    /// On, as a toggle: the gel.
    pub fn on(mut self, on: bool) -> Self {
        if on {
            self.kind = Kind::Gel;
        }
        self
    }

    /// No face until the pointer is over it.
    pub fn flat(mut self) -> Self {
        self.kind = Kind::Flat;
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
        let (id, enabled, flat) = (self.id.clone(), self.enabled, self.kind == Kind::Flat);
        let on_click = self.on_click.clone();
        let face = self.face(p);
        let selector = id.clone();
        div()
            .id(id_of(&id))
            .selector(move || selector.clone())
            .flex_none()
            .map(|d| if flat { d.ring_inside(p, R) } else { d.ring_round(p, R) })
            .child(face)
            .when_some(on_click.filter(|_| enabled), |d, f| {
                d.on_click(move |_: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    f(window, cx)
                })
            })
    }

    /// The face alone, for a caller that puts it in an element of its own
    /// with its id and click (which its glow is keyed by).
    pub fn face(self, p: &Palette) -> Div {
        let Button { label, kind, enabled, small, width, .. } = self;
        let h = u(if small { H_SMALL } else { H });
        let g = gel_of(p, kind, enabled);
        let fg = match (enabled, kind) {
            (false, _) => off_text(p),
            (true, Kind::Flat) => p.text,
            (true, _) => g.text,
        };
        let back = match kind {
            Kind::Flat => wash(p.raise, r()).enabled(enabled),
            _ => gel(g, r()).enabled(enabled).hover(),
        };
        div()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .px(u(if small { 8. } else { 10. }))
            .h(h)
            .when_some(width, |d, w| d.w(w).px_0())
            .rounded(r())
            .text_color(fg)
            .font_weight(FontWeight::BOLD)
            .whitespace_nowrap()
            .child(back)
            .child(div().relative().flex().items_center().gap(u(5.)).child(label))
    }
}

/// The text of one that takes no click: read as easily as a label, on the
/// faint gray its face is then, and still no button's own.
fn off_text(p: &Palette) -> Hsla {
    rgb(if p.dark { gb::GRAY } else { gb::DARK3 }).into()
}

/// A button's gel for its kind. One that takes no click has none of its
/// kind's color: a faint blue still looks like one to press.
fn gel_of(p: &Palette, kind: Kind, enabled: bool) -> Gel {
    match kind {
        _ if !enabled => Gel::neutral(p),
        Kind::Plain | Kind::Flat => Gel::neutral(p),
        Kind::Gel => Gel::primary(p),
        Kind::Danger => Gel::danger(p),
    }
}

/// A row of a few choices in one well: flat while not chosen, the chosen
/// one a gel that pops as it is chosen.
pub struct Segmented {
    items: Vec<Segment>,
    enabled: bool,
    keyboard: bool,
    /// The segments' own focus handles, where the caller moves the keyboard
    /// between them.
    stops: Vec<FocusHandle>,
    /// The chosen segment takes its click too: choosing it again does
    /// something (a layout chosen again puts the board back in view).
    again: bool,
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
        Segmented { items: Vec::new(), enabled: true, keyboard: false, stops: Vec::new(), again: false }
    }

    pub fn segment(mut self, s: Segment) -> Self {
        self.items.push(s);
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn keyboard(mut self) -> Self {
        self.keyboard = true;
        self
    }

    /// `keyboard`, each segment by a handle of the caller's.
    pub fn tracked(mut self, stops: Vec<FocusHandle>) -> Self {
        self.stops = stops;
        self
    }

    pub fn again(mut self) -> Self {
        self.again = true;
        self
    }

    /// The row, each segment's tooltip shown where `tips` (`tips_on`).
    pub fn render(self, p: &Palette, tips: bool) -> Div {
        use super::tip::Tipped;
        let Segmented { items, enabled, again, keyboard, stops } = self;
        let (h, lit) = (u(H - 2.), p.text);
        let mut stops = stops.into_iter();
        div().flex().flex_none().flex_wrap().gap(u(2.)).p(u(2.)).rounded(u(7.)).bg(p.well).shadow(sunk(p)).children(items.into_iter().map(
            |s| {
                let g = if enabled { Gel::segment(p) } else { Gel::neutral(p) };
                let fg = match (enabled, s.on) {
                    (false, _) => off_text(p),
                    (true, true) => g.text,
                    (true, false) if crate::glow::posed_lit() => lit,
                    (true, false) => p.text_dim,
                };
                let back =
                    if s.on { gel(g, r()).pops(true).enabled(enabled).hover() } else { wash(p.raise, r()).pops(false).enabled(enabled) };
                let face = div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(u(10.))
                    .h(h)
                    .rounded(r())
                    .font_weight(FontWeight::BOLD)
                    .whitespace_nowrap()
                    .child(back)
                    .child(div().relative().child(s.label));
                let sel = s.id.clone();
                let click = s.on_click;
                let stop = stops.next();
                div()
                    .id(id_of(&s.id))
                    .selector(move || sel.clone())
                    .text_color(fg)
                    .when(enabled && !s.on, |d| d.hover(move |style| style.text_color(lit)))
                    .map(|d| if s.on { d.ring_round(p, R) } else { d.ring_inside(p, R) })
                    .child(face)
                    .when_some(s.tip.filter(|_| tips), |d, lines| d.tip(true, p, lines))
                    .when(enabled && (again || !s.on), |d| {
                        d.when(keyboard, |d| match stop {
                            Some(stop) => d.track_focus(&stop),
                            None => d.focusable().tab_stop(true),
                        })
                        .on_click(move |_: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            click(window, cx)
                        })
                    })
            },
        ))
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

/// A toggle's face: the gel when on.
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
    let mut row = Segmented::new().enabled(enabled);
    for (i, (label, on, on_click)) in choices.into_iter().enumerate() {
        row = row.segment(Segment { id: format!("{id}-{i}"), label, on, tip: None, on_click });
    }
    row.render(p, false)
}

/// Words to click in a line of text: bold, in the text's color, which body
/// text's 7:1 asks for, over a line in the accent. Under the pointer they get
/// a shade of their own and the line the text's color, which shows on a lit
/// row too. One that takes no click is plain, dim text.
pub fn link(id: impl Into<String>, p: &Palette, label: impl IntoElement, enabled: bool, on_click: OnClick) -> Stateful<Div> {
    let (selector, text, shade) = (id.into(), p.text, link_shade(p));
    let link = div()
        .id(id_of(&selector))
        .selector(move || selector.clone())
        .flex_none()
        .whitespace_nowrap()
        // Room for the shade and the ring, taken from round the words.
        .px(u(3.))
        .mx(u(-3.))
        .ring_inside(p, R_LINK);
    if !enabled {
        return link.text_color(p.text_dim).child(label);
    }
    lined(link, p.accent())
        .map(|d| if crate::glow::posed_lit() { lit(d, shade, text) } else { d })
        .text_color(text)
        .font_weight(FontWeight::BOLD)
        .cursor_pointer()
        .hover(move |s| lit(s, shade, text))
        .on_click(move |_: &ClickEvent, window, cx| {
            cx.stop_propagation();
            on_click(window, cx)
        })
        .child(label)
}

const R_LINK: f32 = 3.;

/// `d`'s text over a line in `color`.
fn lined<S: Styled>(mut d: S, color: Hsla) -> S {
    d.text_style().underline = Some(UnderlineStyle { thickness: u(2.), color: Some(color), wavy: false });
    d
}

/// A link under the pointer.
fn lit<S: Styled>(d: S, shade: Hsla, text: Hsla) -> S {
    lined(d.bg(shade).rounded(u(R_LINK)), text)
}

/// A frame's or a pane's close box: a square flat button, which lights as a
/// row does under the pointer.
pub fn close_box(id: impl Into<String>, p: &Palette, f: impl Fn(&mut Window, &mut App) + 'static) -> Stateful<Div> {
    Button::new(id, "✕").flat().w(u(H)).on_click(f).render(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glow::OFF;
    use crate::kit::mix;
    use crate::theme::contrast;

    /// A button that takes no click can be read, looks the same whatever it is
    /// for, and is not taken for one that does.
    #[test]
    fn a_button_that_is_off_is_read_and_looks_off() {
        for p in [Palette::dark(), Palette::light()] {
            for kind in [Kind::Gel, Kind::Danger, Kind::Plain] {
                let off = gel_of(&p, kind, false);
                assert_eq!(off, Gel::neutral(&p), "{kind:?}");
                // The label stands over the middle of the face, which is
                // painted faint over the dialog.
                let ground = |body: Hsla| mix(p.board, body, OFF);
                for body in [off.c2, off.c2s] {
                    let read = contrast(off_text(&p), ground(body));
                    assert!(read >= 3.0, "{read} dark {} {kind:?}", p.dark);
                    let on = contrast(p.text, body);
                    assert!(on > read * 1.4, "{on} against {read} dark {} {kind:?}", p.dark);
                }
            }
        }
    }
}

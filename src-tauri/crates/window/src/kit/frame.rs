//! A window inside the window and what goes in one: the frame with its
//! title bar and close box, a sheet asking a question over it, a section's
//! heading, a setting's row, a card in a list, a note, a line in a status
//! fill, a meter, a field to type in, a path that may not fit.

use super::button::{Button, OnClick, close_box, id_of};
use super::paint::{H, R_FRAME, Shape, Shine, bar, cast, glass, gloss, r, sunk};
use crate::scale::u;
use crate::selector::Selector;
use crate::theme::Palette;
use gpui::{Div, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, Pixels, SharedString, Stateful, Styled, div, relative};

/// A window inside the window: a title bar with its title and a close box,
/// over `body`, in a rounded frame casting a shadow. `width` fixed; as tall
/// as its body up to the window's height.
pub fn frame(
    p: &Palette,
    id: &str,
    title: impl Into<SharedString>,
    width: Pixels,
    close: OnClick,
    body: impl IntoElement,
) -> Stateful<Div> {
    let bar = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(6.))
        .h(u(26.))
        .pl(u(10.))
        .pr(u(5.))
        .bg(bar(p.title_bg))
        .rounded_t(u(R_FRAME - 1.))
        .text_color(p.title_fg)
        .border_b_1()
        .border_color(p.frame)
        .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::BOLD).child(title.into()))
        .child(close_box(format!("{id}-close"), p, move |window, cx| close(window, cx)));
    let selector = id.to_owned();
    div()
        .id(id_of(id))
        .selector(move || selector)
        .flex()
        .flex_col()
        .w(width)
        .max_w_full()
        .max_h_full()
        .bg(p.surface)
        .text_color(p.text)
        // Not clipped: a frame that cut its body would hide what scrolls
        // into its last pixels; its bar is rounded to match instead.
        .rounded(u(R_FRAME))
        .border_1()
        .border_color(p.frame)
        .shadow(cast())
        .child(bar)
        .child(body)
}

/// A question over a panel: what it asks, and its two answers.
pub struct Confirm {
    pub title: SharedString,
    pub body: SharedString,
    pub yes: SharedString,
    pub on_yes: OnClick,
    pub on_no: OnClick,
}

impl Confirm {
    /// Over the whole panel, which it keeps from being clicked: a sheet
    /// coming down from the top of it.
    pub fn render(self, p: &Palette, id: &str) -> Div {
        let Confirm { title, body, yes, on_yes, on_no } = self;
        let no = on_no.clone();
        let buttons = div()
            .flex()
            .justify_end()
            .gap(u(6.))
            .child(Button::new(format!("{id}-no"), "Cancel").on_click(move |w, cx| no(w, cx)).render(p))
            .child(Button::new(format!("{id}-yes"), yes).gel().on_click(move |w, cx| on_yes(w, cx)).render(p));
        let body = div().flex().flex_col().gap(u(10.)).p(u(10.)).child(div().child(body)).child(buttons);
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_start()
            .justify_center()
            .pt(u(24.))
            .bg(p.frame.opacity(0.35))
            .occlude()
            .child(crate::motion::come_in(SharedString::from(format!("{id}-sheet")), false, frame(p, id, title, u(440.), on_no, body)))
    }
}

/// A section's heading, ruled under.
pub fn section(p: &Palette, label: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(8.))
        .mt(u(12.))
        .mb(u(4.))
        .pb(u(3.))
        .border_b_1()
        .border_color(p.lo.opacity(0.6))
        .font_weight(FontWeight::BOLD)
        .child(label.into())
}

/// A card in a frame's list: one thing told in a few lines (a helper), on
/// the plain face, rounded a little less than the frame round it and
/// bordered. The caller gives it its id and lines.
pub fn card(p: &Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .flex_col()
        .gap(u(3.))
        .p(u(7.))
        .rounded(u(R_FRAME - 2.))
        .border_1()
        .border_color(p.frame)
        .bg(p.surface)
        .text_color(p.text)
}

/// A line of explanation, in the dim text.
pub fn note(p: &Palette, text: impl Into<SharedString>) -> Div {
    div().text_color(p.text_dim).child(text.into())
}

/// What a line in a status fill says: trouble, a question, or Luna at work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Trouble,
    Attention,
    Working,
    Done,
}

/// A line in a status fill, dark text on it, under the glass.
pub fn alert(p: &Palette, tone: Tone, text: impl Into<SharedString>) -> Div {
    let fill = match tone {
        Tone::Trouble => p.error,
        Tone::Attention => p.attention,
        Tone::Working => p.info,
        Tone::Done => p.ok,
    };
    div()
        .relative()
        .px(u(8.))
        .py(u(3.))
        .rounded(r())
        .bg(gloss(fill))
        .text_color(p.on_status)
        .border_1()
        .border_color(p.frame)
        .child(glass(p, Shine::Strong, Shape::rounded(r())))
        .child(div().relative().child(text.into()))
}

/// A setting's row: its name and what it does on the left, its control on
/// the right, and anything more under both.
pub fn row(p: &Palette, label: impl Into<SharedString>, desc: Option<SharedString>, control: impl IntoElement) -> Div {
    div()
        .flex()
        .items_start()
        .gap(u(12.))
        .py(u(4.))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::BOLD).child(label.into()))
                .children(desc.map(|d| div().text_color(p.text_dim).child(d))),
        )
        .child(div().flex_none().flex().items_center().gap(u(4.)).child(control))
}

/// A sunken track filled to `used` (0 to 1), in `fill`, glossy.
pub fn meter(p: &Palette, used: Option<f32>, fill: Hsla) -> Div {
    let h = u(10.);
    let track = div().relative().h(h).flex_1().rounded_full().overflow_hidden().border_1().border_color(p.frame).bg(p.well).shadow(sunk());
    match used {
        Some(f) => track.child(div().relative().h_full().w(relative(f.clamp(0., 1.))).rounded_full().bg(gloss(fill)).child(glass(
            p,
            Shine::Strong,
            Shape::Capsule(h),
        ))),
        None => track,
    }
}

/// A field to type in: a sunken, rounded well round `input`, which is
/// drawn without its own frame (gpui-component's `appearance(false)`).
pub fn field(p: &Palette, input: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .min_w_0()
        .h(u(H + 2.))
        .px(u(6.))
        .rounded(r())
        .border_1()
        .border_color(p.frame)
        .bg(p.well)
        .shadow(sunk())
        .child(div().flex_1().min_w_0().child(input))
}

/// A reading in a sunken, rounded well, a control's height: what the
/// status bar shows and no click changes.
pub fn well(p: &Palette, content: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(5.))
        .min_w_0()
        .h(u(H))
        .px(u(7.))
        .rounded(r())
        .border_1()
        .border_color(p.frame)
        .bg(p.surface)
        .shadow(sunk())
        .text_color(p.text_dim)
        .whitespace_nowrap()
        .child(content)
}

/// A larger sunken area on the well: an editor, a list to scroll.
pub fn inset(p: &Palette, content: impl IntoElement) -> Div {
    div().size_full().rounded(r()).border_1().border_color(p.frame).bg(p.well).shadow(sunk()).overflow_hidden().child(content)
}

/// A path that may not fit: its end kept in view, the whole of it on hover.
pub fn path_text(p: &Palette, path: impl Into<SharedString>) -> Div {
    div().min_w_0().text_color(p.text_dim).text_ellipsis_start().whitespace_nowrap().overflow_hidden().child(path.into())
}

/// A folder's last part, as its column or row is named.
pub fn base_name(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    trimmed.rsplit(['/', '\\']).next().filter(|s| !s.is_empty()).unwrap_or(path).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_named_by_its_last_part() {
        assert_eq!(base_name("C:\\work\\luna\\"), "luna");
        assert_eq!(base_name("/home/me/repo"), "repo");
        assert_eq!(base_name("/"), "/");
    }
}

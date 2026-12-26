//! A window inside the window and what goes in one: the frame with its
//! title bar and close box, a sheet asking a question over it, a section's
//! heading, a setting's row, a card in a list, a note, a line in a status
//! fill, a meter, a field to type in, a path that may not fit. Nothing is
//! ruled off: a tonal step, a soft shadow, an inset well or a fade line
//! says where one thing ends.

use super::badge::dot;
use super::button::{Button, OnClick, close_box, id_of};
use super::paint::{
    H, R_CARD, R_FRAME, R_WELL, alert_shadow, card_shadow, cast, fade, fade_line, fill_edge, head, hover_glow, meter_fill, ring, scrim,
    sunk, sunk_deep, sunk_edged, sunk_track, under_bar, vgrad,
};
use super::tip::Tipped;
use crate::SessionPaths;
use crate::glow::{Look, drawn, posed_lit};
use crate::scale::u;
use crate::selector::Selector;
use crate::theme::Palette;
use gpui::prelude::FluentBuilder;
use gpui::{
    Div, Entity, Focusable, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, Pixels, SharedString, Stateful,
    StatefulInteractiveElement, Styled, div, hsla, relative,
};
use gpui_component::input::{Input, InputState};
use std::borrow::Cow;
use std::rc::Rc;

impl SessionPaths {
    const HOME: &str = "/home/agent";
    pub(crate) const PROJECTS: &str = "/home/agent/projects";

    pub(crate) fn display(self, path: &str) -> Cow<'_, str> {
        match self.abbreviate(path) {
            Cow::Borrowed(path) => self.full_display(path),
            Cow::Owned(path) => self.full_display(&path).into_owned().into(),
        }
    }

    pub(crate) fn full_display(self, path: &str) -> Cow<'_, str> {
        if self.is_guest() { super::text::visible(path).into() } else { path.into() }
    }

    /// The editable spelling still resolves to the same folder when submitted.
    pub(crate) fn abbreviate(self, path: &str) -> Cow<'_, str> {
        if self.is_guest() {
            if path == Self::HOME {
                return "~".into();
            }
            if let Some(tail) = path.strip_prefix(Self::HOME).filter(|tail| tail.starts_with('/')) {
                return format!("~{tail}").into();
            }
        }
        path.into()
    }

    pub(crate) fn expand(self, path: &str) -> Cow<'_, str> {
        if self.is_guest() && (path == "~" || path.starts_with("~/")) {
            return format!("{}{}", Self::HOME, &path[1..]).into();
        }
        path.into()
    }

    pub(crate) fn valid_reported_cwd(self, path: &str) -> bool {
        !self.is_guest() || (path.starts_with('/') && !path.chars().any(char::is_control))
    }

    /// Shorten paths in an explanatory message without changing a larger path
    /// containing the same substring or a folder whose name just starts with HOME.
    pub(crate) fn display_message(self, message: &str) -> Cow<'_, str> {
        if !self.is_guest() {
            return message.into();
        }
        let delimiter =
            |c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '‘' | '’' | '“' | '”' | '(' | ')' | '[' | ']' | ':' | ',' | '=');
        let mut shown = String::new();
        let mut from = 0;
        for (start, _) in message.match_indices(Self::HOME) {
            let end = start + Self::HOME.len();
            if message[..start].chars().next_back().is_some_and(|c| !delimiter(c))
                || message[end..].chars().next().is_some_and(|c| c != '/' && !delimiter(c))
            {
                continue;
            }
            shown.push_str(&message[from..start]);
            shown.push('~');
            from = end;
        }
        if from == 0 {
            return self.full_display(message);
        }
        shown.push_str(&message[from..]);
        self.full_display(&shown).into_owned().into()
    }
}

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
    frame_title(p, id, div().truncate().font_weight(FontWeight::BOLD).child(title.into()), width, close, body)
}

/// A framed panel with controls beside its title.
pub fn frame_with_controls(
    p: &Palette,
    id: &str,
    title: impl Into<SharedString>,
    width: Pixels,
    close: OnClick,
    body: impl IntoElement,
    controls: impl IntoElement,
) -> Stateful<Div> {
    let title = div().min_w_0().truncate().font_weight(FontWeight::BOLD).child(title.into());
    let title = div().flex().min_w_0().items_center().gap(u(8.)).child(title).child(controls);
    frame_title(p, id, title, width, close, body)
}

/// A frame whose title bar carries more than the title.
pub fn frame_title(p: &Palette, id: &str, title: impl IntoElement, width: Pixels, close: OnClick, body: impl IntoElement) -> Stateful<Div> {
    let close = close_box(format!("{id}-close"), p, move |window, cx| close(window, cx));
    frame_parts(p, id, title, width, close, body)
}

/// A frame whose close box can take keyboard focus.
pub(crate) fn frame_with_close_focus(
    p: &Palette,
    id: &str,
    title: impl Into<SharedString>,
    width: Pixels,
    close: OnClick,
    body: impl IntoElement,
    focus: &gpui::FocusHandle,
) -> Stateful<Div> {
    let close = close_box(format!("{id}-close"), p, move |window, cx| close(window, cx)).track_focus(focus);
    frame_parts(p, id, div().truncate().font_weight(FontWeight::BOLD).child(title.into()), width, close, body)
}

fn frame_parts(
    p: &Palette,
    id: &str,
    title: impl IntoElement,
    width: Pixels,
    close: Stateful<Div>,
    body: impl IntoElement,
) -> Stateful<Div> {
    let bar = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(8.))
        .h(u(34.))
        .pl(u(14.))
        .pr(u(8.))
        .bg(head(p))
        .rounded_t(u(R_FRAME))
        .text_color(p.title_fg)
        .shadow(under_bar(p))
        .child(div().flex_1().min_w_0().child(title))
        .child(close);
    let selector = id.to_owned();
    div()
        .id(id_of(id))
        .selector(move || selector)
        .flex()
        .flex_col()
        .w(width)
        .max_w_full()
        .max_h_full()
        .bg(p.board)
        .text_color(p.text)
        // Not clipped: a frame that cut its body would hide what scrolls
        // into its last pixels; its bar is rounded to match instead.
        .rounded(u(R_FRAME))
        .shadow(cast(p))
        .child(bar)
        .child(body)
}

/// A question over a panel: what it asks, and its two answers.
pub struct Confirm {
    pub title: SharedString,
    pub body: SharedString,
    pub yes: SharedString,
    /// The yes destroys or stops something.
    pub danger: bool,
    /// None: there is nothing left to say yes to, and the body says why. One
    /// button closes it.
    pub on_yes: Option<OnClick>,
    pub on_no: OnClick,
}

impl Confirm {
    pub fn render(self, p: &Palette, id: &str) -> Div {
        let Confirm { title, body, yes, danger, on_yes, on_no } = self;
        let no = |label| Button::new(format!("{id}-no"), label).on_click_rc(on_no.clone());
        let buttons = match on_yes {
            Some(on_yes) => {
                let yes = Button::new(format!("{id}-yes"), yes).on_click_rc(on_yes);
                vec![no("Cancel"), if danger { yes.danger() } else { yes.gel() }]
            }
            None => vec![no("Close").gel()],
        };
        let buttons = buttons.into_iter().map(|button| button.render(p).focusable().tab_stop(true));
        let body = div().flex_none().child(body);
        sheet(p, id, title, u(440.), on_no, body, div().flex().justify_end().gap(u(6.)).children(buttons))
    }
}

/// A window over the whole panel, which it keeps from being clicked: it comes
/// down from the top of it, its buttons under what it holds.
pub fn sheet(p: &Palette, id: &str, title: impl Into<SharedString>, width: Pixels, close: OnClick, body: Div, buttons: Div) -> Div {
    let body = div().flex().flex_col().min_h_0().gap(u(10.)).p(u(10.)).child(body).child(buttons.flex_none());
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_start()
        .justify_center()
        .pt(u(24.))
        .bg(scrim(p))
        .occlude()
        .child(crate::motion::come_in(SharedString::from(format!("{id}-sheet")), false, frame(p, id, title, width, close, body)))
}

/// A section's heading, a fade line under it.
pub fn section(p: &Palette, label: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .mt(u(12.))
        .mb(u(4.))
        .child(div().flex().items_center().gap(u(8.)).pb(u(3.)).px(u(10.)).font_weight(FontWeight::BOLD).child(label.into()))
        .child(fade(p))
}

/// A card in a frame's list: one thing told in a few lines (a helper), a
/// step lighter than the frame, rounded, lifted off it. The caller gives it
/// its id and lines.
pub fn card(p: &Palette) -> Div {
    div().flex().flex_none().flex_col().gap(u(3.)).p(u(8.)).rounded(u(R_CARD)).bg(p.surface).shadow(card_shadow(p)).text_color(p.text)
}

/// A line of explanation, in the dim text.
pub fn note(p: &Palette, text: impl Into<SharedString>) -> Div {
    let text = text.into();
    let note = div().text_color(p.text_dim);
    #[cfg(test)]
    let note = note.child(crate::selector::clips::line(text.to_string()));
    note.child(text)
}

/// Words that say what is wrong, or wants a look: a dot in the tone's color
/// before them and the words in the text's, since neither red nor yellow
/// words can be read at 7:1.
pub fn marked(p: &Palette, tone: Tone, words: impl IntoElement) -> Div {
    let dot = dot(p, tone_fill(p, tone), 8.);
    // Level with the first line, where the words wrap.
    div().flex().items_start().min_w_0().gap(u(6.)).text_color(p.text).child(dot.mt(u(5.5))).child(div().min_w_0().child(words))
}

/// What a line in a status fill says: trouble, a question, or Luna at work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Trouble,
    Attention,
    Working,
    Done,
}

fn tone_fill(p: &Palette, tone: Tone) -> Hsla {
    match tone {
        Tone::Trouble => p.error,
        Tone::Attention => p.attention,
        Tone::Working => p.info,
        Tone::Done => p.ok,
    }
}

/// A line in a status fill, dark text on it, a white gloss over its top.
pub fn alert(p: &Palette, tone: Tone, text: impl Into<SharedString>) -> Div {
    let text: SharedString = text.into();
    alert_content(p, tone, text)
}

pub(crate) fn alert_content(p: &Palette, tone: Tone, content: impl IntoElement) -> Div {
    let fill = tone_fill(p, tone);
    let over = |ground| div().absolute().top_0().left_0().size_full().rounded(u(R_WELL)).bg(ground);
    let gloss = over(vgrad(hsla(0., 0., 1., 0.5), 0., hsla(0., 0., 1., 0.06), 0.55));
    let shade = over(vgrad(hsla(0., 0., 0., 0.), 0.55, hsla(0., 0., 0., 0.08), 1.));
    div()
        .relative()
        .px(u(10.))
        .py(u(6.))
        .rounded(u(R_WELL))
        .bg(fill)
        .text_color(p.on_status)
        .font_weight(FontWeight::BOLD)
        .shadow(alert_shadow(p))
        .child(gloss)
        .child(shade)
        .child(div().relative().min_w_0().child(content))
}

/// A setting's row: its name and what it does on the left, wrapping beside
/// its control on the right. A tonal step under the pointer. A label that
/// runs out of room has its full text on hover.
pub fn setting_row(
    id: &str,
    p: &Palette,
    tips: bool,
    label: impl Into<SharedString>,
    desc: impl IntoElement,
    control: impl IntoElement,
) -> Stateful<Div> {
    let label = label.into();
    let lit = p.text_dim;
    row_parts(
        p,
        div().truncate().font_weight(FontWeight::BOLD).child(label.clone()),
        // Muted, and a step clearer on the lit row, where the muted gray
        // would read badly.
        Some(div().text_color(if posed_lit() { lit } else { p.muted() }).group_hover(ROW, move |s| s.text_color(lit)).child(desc)),
        control,
    )
    .id(id_of(id))
    .tip(tips, p, vec![label])
}

/// A `setting_row` that follows another in its card, a fade line between
/// the two.
pub fn next_setting_row(
    id: &str,
    p: &Palette,
    tips: bool,
    label: impl Into<SharedString>,
    desc: impl IntoElement,
    control: impl IntoElement,
) -> Stateful<Div> {
    let line = fade_line(p).absolute().top_0().left(u(10.)).right(u(10.)).group_hover(ROW, |s| s.opacity(0.));
    setting_row(id, p, tips, label, desc, control).child(line)
}

/// The group a row's parts light with.
const ROW: &str = "kit-row";

fn row_parts(p: &Palette, label: Div, desc: Option<Div>, control: impl IntoElement) -> Div {
    let hover = p.raise;
    div()
        .group(ROW)
        .relative()
        .flex()
        .items_center()
        .gap(u(20.))
        .min_h(u(42.))
        .px(u(10.))
        .py(u(8.))
        .rounded(u(R_WELL))
        .when(posed_lit(), |d| d.bg(hover))
        .hover(move |s| s.bg(hover))
        .child(div().flex().flex_col().flex_1().min_w_0().gap(u(1.)).child(label).children(desc))
        .child(div().flex_none().flex().items_center().gap(u(6.)).child(control))
}

/// The account pill's track: dark in both themes, with the bright fills, so
/// that it reads on the gel of either provider.
pub fn account_meter(p: &Palette, used: f32, fill: Hsla) -> Div {
    track(p, Some(used), fill).bg(p.on_status).shadow(vec![super::paint::shadow(0., 1., 2., 0., hsla(0., 0., 0., 0.6), true)])
}

/// A sunken track filled to `used` (0 to 1), in the status color `fill`.
pub fn meter(p: &Palette, used: Option<f32>, fill: Hsla) -> Div {
    // The track is clearly sunken: bg0_h in the dark theme, bg2 in the light.
    track(p, used, meter_fill(p, fill)).bg(if p.dark { p.well } else { p.raise }).shadow(sunk_track(p))
}

fn track(p: &Palette, used: Option<f32>, fill: Hsla) -> Div {
    let h = u(8.);
    let track = div().relative().h(h).min_w(h).flex_1().rounded(h / 2.).overflow_hidden();
    track.children(used.filter(|&f| f > 0.).map(|f| {
        // GPUI clips children to a rectangle. A fill at least as wide as
        // its height rounds to the same radius as the track's end.
        let shine =
            div().absolute().top_0().left_0().size_full().rounded(h / 2.).bg(vgrad(hsla(0., 0., 1., 0.45), 0., hsla(0., 0., 1., 0.), 0.6));
        div().relative().h_full().w(relative(f.min(1.))).min_w(h).rounded(h / 2.).bg(fill).shadow(fill_edge(p)).child(shine)
    }))
}

/// A field to type in: a sunken, rounded well round the text of `input`,
/// lit under the pointer and ringed while it has the keyboard.
pub fn field(p: &Palette, input: &Entity<InputState>, enabled: bool) -> Div {
    let state = input.clone();
    let look = Look::Well { well: p.well, sunk: if enabled { sunk_edged(p) } else { sunk(p) }, glow: hover_glow(p), ring: ring(p) };
    let face = drawn(look, u(R_WELL)).focus(Rc::new(move |window, cx| state.focus_handle(cx).is_focused(window)));
    div()
        .relative()
        .flex()
        .items_center()
        .min_w_0()
        .h(u(H))
        .px(u(8.))
        .rounded(u(R_WELL))
        // Its face keeps where it stands under the field's own id.
        .child(div().id(("field", input.entity_id())).absolute().inset_0().child(face.when(enabled, |f| f.hover())))
        .child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .child(Input::new(input).appearance(false).disabled(!enabled).px_0().text_size(crate::scale::text())),
        )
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
        .px(u(8.))
        .rounded(u(R_WELL))
        .bg(p.well)
        .shadow(sunk(p))
        .text_color(p.text_dim)
        .whitespace_nowrap()
        .child(content)
}

/// A larger sunken area on the well: an editor, a list to scroll.
pub fn inset(p: &Palette, content: impl IntoElement) -> Div {
    div().size_full().rounded(u(R_WELL)).bg(p.well).shadow(sunk_deep(p)).overflow_hidden().child(content)
}

/// A path that may not fit, with its end kept in view.
pub fn path_text(p: &Palette, path: impl Into<SharedString>) -> Div {
    div().min_w_0().text_color(p.text_dim).text_ellipsis_start().whitespace_nowrap().overflow_hidden().child(path.into())
}

pub(crate) fn target_path(p: &Palette, paths: SessionPaths, path: &str) -> Div {
    path_text(p, paths.display(path).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, Render, TestAppContext, Window};

    struct Meter {
        width: f32,
        used: f32,
    }

    impl Render for Meter {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let p = Palette::light();
            div().w(u(self.width)).flex().child(meter(&p, Some(self.used), p.ok))
        }
    }

    #[gpui::test]
    fn a_meters_fill_and_shine_stay_inside_its_track(cx: &mut TestAppContext) {
        check_meter_paint(cx, 1.);
        check_meter_paint(cx, 2.);
    }

    fn check_meter_paint(cx: &mut TestAppContext, scale: f32) {
        for width in [30., 160.] {
            for used in [0., 0.01, 0.05, 0.5, 1.] {
                let (_, cx) = cx.add_window_view(|_, _| Meter { width, used });
                cx.simulate_scale_factor_change(scale);
                cx.run_until_parked();
                let quads = cx.update(|window, _| window.painted_quads());
                // gpui paints a rounded quad in pieces: its inside, with square
                // corners, and the strips round it, each with the whole's bounds.
                let mut faces: Vec<gpui::Quad> = Vec::new();
                for q in quads.into_iter().filter(|q| !q.background.is_transparent()) {
                    match faces.iter_mut().find(|f| f.bounds == q.bounds && f.background == q.background) {
                        Some(face) if q.corner_radii.top_left > face.corner_radii.top_left => *face = q,
                        Some(_) => {}
                        None => faces.push(q),
                    }
                }
                if used == 0. {
                    assert_eq!(faces.len(), 1, "an empty meter paints only the track");
                    continue;
                }
                let [track, fill, shine] = faces.as_slice() else {
                    panic!("expected track, fill, and shine at width {width}, usage {used}, scale {scale}");
                };
                assert_eq!(track.bounds.size.width.0, width * scale);
                assert_eq!(fill.bounds.left().0, track.bounds.left().0);
                assert_eq!(fill.bounds.top().0, track.bounds.top().0);
                assert_eq!(fill.bounds.size.height.0, 8. * scale);
                assert_eq!(fill.bounds.size.width.0, ((width * used).max(8.) * scale).round());
                assert_eq!(fill.corner_radii.top_left.0, track.corner_radii.top_left.0);
                assert_eq!(shine.bounds, fill.bounds);
                assert_eq!(shine.corner_radii.top_left.0, fill.corner_radii.top_left.0);
            }
        }
    }

    #[test]
    fn a_folder_is_named_by_its_last_part() {
        use crate::SessionPaths::{GuestLinux, ThisPc};
        assert_eq!(ThisPc.leaf("C:\\work\\luna\\"), "luna");
        assert_eq!(ThisPc.leaf("/home/me/repo"), "repo");
        assert_eq!(ThisPc.leaf("/"), "/");
        assert_eq!(GuestLinux(1).leaf(r"/work/a\b"), r"a\b");
    }

    #[test]
    fn only_a_guests_own_home_is_abbreviated_or_expanded() {
        use crate::SessionPaths::{GuestLinux, ThisPc};
        let paths = GuestLinux(1);
        assert_eq!(paths.display("/home/agent"), "~");
        assert_eq!(paths.display("/home/agent/projects/site"), "~/projects/site");
        assert_eq!(paths.display("/home/agent2/projects/site"), "/home/agent2/projects/site");
        assert_eq!(paths.display("/home/agent/projects/é\u{202e}\u{a0}\u{fe0f}"), r"~/projects/é\u{202e}\u{a0}\u{fe0f}");
        assert_eq!(paths.full_display("/home/agent/projects/a\nb"), r"/home/agent/projects/a\u{a}b");
        assert_eq!(paths.expand("~/projects/site"), "/home/agent/projects/site");
        assert_eq!(paths.expand("~"), "/home/agent");
        assert_eq!(paths.expand("~other/x"), "~other/x");
        assert_eq!(ThisPc.display("/home/agent/projects/site"), "/home/agent/projects/site");
        assert_eq!(ThisPc.expand("~/projects/site"), "~/projects/site");
        assert_eq!(
            paths.display_message(
                "Cannot open '/home/agent/projects/site' under /home/agent: /tmp/home/agent and /home/agent2 are different"
            ),
            "Cannot open '~/projects/site' under ~: /tmp/home/agent and /home/agent2 are different",
        );
    }
}

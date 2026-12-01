//! Every part of the kit on one page, for the shots (the `kit` scene): what
//! the window is built of, seen at once in either theme.

use super::*;
use crate::scale::u;
use crate::state::Status;
use crate::theme::Palette;
use gpui::{Div, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled, div};
use std::rc::Rc;

fn none() -> OnClick {
    Rc::new(|_, _| {})
}

fn line(label: &'static str) -> Div {
    div().flex().flex_wrap().items_center().gap(u(8.)).child(div().w(u(90.)).flex_none().font_weight(FontWeight::BOLD).child(label))
}

pub fn gallery(p: &Palette) -> impl IntoElement {
    let buttons = line("Buttons")
        .child(Button::new("k-plain", "Plain").render(p))
        .child(Button::new("k-gel", "+ New chat").gel().render(p))
        .child(Button::new("k-danger", "Delete").danger().render(p))
        .child(Button::new("k-on", "Auto-tile: on").on(true).render(p))
        .child(Button::new("k-off", "Default").enabled(false).render(p))
        .child(Button::new("k-small", "Rename").small().render(p))
        .child(Button::new("k-cap", "Settings").capsule().render(p))
        .child(close_box("k-close", p, |_, _| {}));
    let segments = line("Segmented")
        .child(
            Segmented::new()
                .item("k-b1", "I", true, |_, _| {})
                .item("k-b2", "II", false, |_, _| {})
                .item("k-b3", "III", false, |_, _| {})
                .render(p, false),
        )
        .child(
            Segmented::new()
                .item("k-s1", "80%", false, |_, _| {})
                .item("k-s2", "100%", true, |_, _| {})
                .item("k-s3", "150%", false, |_, _| {})
                .render(p, false),
        );
    let choices = line("Choices")
        .child(checkbox("k-c1", p, "Play a sound", true, true, none()))
        .child(checkbox("k-c2", p, "Ask first", false, true, none()))
        .child(radio("k-r1", p, "Light", true, true, none()))
        .child(radio("k-r2", p, "Dark", false, true, none()))
        .child(checkbox("k-c3", p, "Off", true, false, none()));
    let drop = Dropdown {
        id: "k-drop".into(),
        face: "Opus · medium".into(),
        open: false,
        enabled: true,
        width: u(180.),
        items: Vec::new(),
        on_toggle: none(),
        on_close: none(),
    };
    let fields =
        line("Fields").child(drop.render(p)).child(div().w(u(200.)).child(field(p, div().text_color(p.text_dim).child("new-skill-name"))));
    let badges = line("Badges")
        .child(status_chip(p, Status::Working))
        .child(status_chip(p, Status::Waiting))
        .child(status_chip(p, Status::Background))
        .child(badge(p, Some(p.attention), "draft"))
        .child(badge(p, Some(p.info), "2"))
        .child(badge(p, None, "1"))
        .child(status_dot(p, Status::Working))
        .child(status_dot(p, Status::Waiting))
        .child(status_dot(p, Status::Resting))
        .child(capsule(p, Some((p.ok, p.on_status)), true, "2 working"))
        .child(capsule(p, None, true, "0 background"))
        .child(capsule(p, Some((p.ok, p.on_status)), true, "awake · 2"));
    let meters = line("Meters")
        .child(div().w(u(160.)).flex().child(meter(p, Some(0.1), p.ok)))
        .child(div().w(u(160.)).flex().child(meter(p, Some(0.93), p.error)));
    let alerts = line("Alerts")
        .child(alert(p, Tone::Trouble, "The core is not up"))
        .child(alert(p, Tone::Attention, "Restart to update"))
        .child(alert(p, Tone::Done, "Saved"));
    let source = div()
        .w(u(220.))
        .flex_none()
        .flex()
        .flex_col()
        .bg(p.well)
        .rounded(u(R_FRAME))
        .border_1()
        .border_color(p.frame)
        .pb(u(6.))
        .child(list::heading(p, "Chats"))
        .child(list::label_row(p, true, "chat 1"))
        .child(list::label_row(p, false, "codex-review-memory"))
        .child(list::heading(p, "Helpers"))
        .child(list::label_row(p, false, "S4 #8498 fixes"));
    let menu = menu(
        "k-menu",
        p,
        u(180.),
        vec![
            Line::Item(MenuItem::new("k-m1", "Library", none())),
            Line::Item(MenuItem::new("k-m2", "Accounts", none()).key("Ctrl+,")),
            Line::Rule,
            Line::Heading("Theme".into()),
            Line::Item(MenuItem::new("k-m3", "System", none()).ticked(true).indent(true)),
            Line::Item(MenuItem::new("k-m4", "Dark", none()).indent(true)),
            Line::Item(MenuItem::new("k-m5", "Off", none()).enabled(false).indent(true)),
        ],
    );
    let body = div()
        .flex()
        .flex_col()
        .gap(u(10.))
        .p(u(10.))
        .child(buttons)
        .child(segments)
        .child(choices)
        .child(fields)
        .child(badges)
        .child(meters)
        .child(alerts)
        .child(section(p, "Lists and menus"))
        .child(div().flex().gap(u(16.)).items_start().child(source).child(menu));
    div().absolute().top_0().left_0().size_full().p(u(16.)).bg(p.board).text_color(p.text).occlude().child(frame(
        p,
        "kit",
        "Luna kit",
        u(860.),
        none(),
        body,
    ))
}

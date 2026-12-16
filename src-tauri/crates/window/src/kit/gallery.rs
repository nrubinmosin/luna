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
        .child(Button::new("k-flat", "Flat").flat().render(p))
        .child(close_box("k-close", p, |_, _| {}));
    let segments = line("Segmented")
        .child(segmented("k-b", p, vec![("I".into(), true, none()), ("II".into(), false, none()), ("III".into(), false, none())], true))
        .child(segmented(
            "k-s",
            p,
            vec![("80%".into(), false, none()), ("100%".into(), true, none()), ("150%".into(), false, none())],
            true,
        ));
    let choices = line("Choices")
        .child(check("k-c1", p, "Play a sound", true, true, none()))
        .child(check("k-c2", p, "Ask first", false, true, none()))
        .child(radio("k-r1", p, "Light", true, true, none()))
        .child(radio("k-r2", p, "Dark", false, true, none()))
        .child(check("k-c3", p, "Off", true, false, none()))
        .child(switch("k-t1", p, true, true, none()))
        .child(switch("k-t2", p, false, true, none()))
        .child(stepper("k-step", p, "12", Some(none()), Some(none())));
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
    let tipped = Dropdown {
        id: "k-tipped".into(),
        face: "A project folder with a longer name".into(),
        open: false,
        enabled: true,
        width: u(165.),
        items: Vec::new(),
        on_toggle: none(),
        on_close: none(),
    };
    let fields = line("Fields")
        .child(drop.render(p))
        .child(tipped.render_tipped(p, true, &[]))
        .child(div().w(u(200.)).child(field(p, div().text_color(p.text_dim).child("new-skill-name"))));
    let badges = line("Badges")
        .child(status_chip(p, Status::Working))
        .child(status_chip(p, Status::Waiting))
        .child(status_chip(p, Status::Background))
        .child(capsule_gel(p, Gel::error(p), p.sel_fg, false, false, "ERROR"))
        .child(capsule_gel(p, Gel::claude(p), p.on_status, false, false, "CLAUDE CODE"))
        .child(capsule_gel(p, Gel::codex(p), p.on_status, false, false, "CODEX"))
        .child(badge(p, Some(p.attention), "draft"))
        .child(badge(p, Some(p.info), "2"))
        .child(badge(p, None, "1"))
        .child(status_dot(p, Status::Working))
        .child(status_dot(p, Status::Waiting))
        .child(status_dot(p, Status::Resting))
        .child(capsule(p, Some((p.ok, p.on_status)), true, "2 working"))
        .child(capsule_raised(p, Some((p.attention, p.on_status)), true, "1 waiting"))
        .child(capsule(p, None, true, "0 background"))
        .child(hollow_dot(p.text_dim, 7.));
    let meters = line("Meters")
        .child(div().w(u(160.)).flex().child(account_meter(p, 0.1, p.ok)))
        .child(div().w(u(160.)).flex().child(meter(p, Some(0.6), p.attention)))
        .child(div().w(u(160.)).flex().child(meter(p, Some(0.93), p.error)));
    let alerts = line("Alerts")
        .child(alert(p, Tone::Trouble, "The core is not up"))
        .child(alert(p, Tone::Attention, "Restart to update"))
        .child(alert(p, Tone::Done, "Saved"));
    let window_buttons = line("Window").child(
        div()
            .flex()
            .items_center()
            .h(u(32.))
            .px(u(6.))
            .rounded(u(R_WELL))
            .bg(head(p))
            .child(control("k-w1", p, Control::Minimize, false))
            .child(control("k-w2", p, Control::Maximize, false))
            .child(control("k-w3", p, Control::Maximize, true))
            .child(control("k-w4", p, Control::Close, false)),
    );
    let source = div()
        .w(u(220.))
        .flex_none()
        .flex()
        .flex_col()
        .bg(p.ground)
        .rounded(u(R_CARD))
        .shadow(sunk_deep(p))
        .py(u(6.))
        .child(list::heading(p, "Chats"))
        .child(list::label_row(p, true, "chat 1").id("k-row-0"))
        .child(list::label_row(p, false, "codex-review-memory").id("k-row-1"))
        .child(list::heading(p, "Helpers"))
        .child(list::label_row(p, false, "S4 #8498 fixes").id("k-row-2"));
    let menu = menu(
        "k-menu",
        p,
        u(180.),
        vec![
            Line::Item(MenuItem::new("k-m1", "Accounts", none())),
            Line::Item(MenuItem::new("k-m2", "Library", none())),
            Line::Item(MenuItem::new("k-m-settings", "Settings", none())),
        ],
    );
    let lines: Vec<Div> = (1..=14).map(|i| div().child(format!("A line of a scrolling area, number {i}"))).collect();
    let scrolled =
        scroll("k-scroll", p, div().w(u(260.)).h(u(110.)).p(u(6.)).rounded(u(R_WELL)).bg(p.well).shadow(sunk_deep(p)).children(lines));
    let cards = div()
        .flex()
        .gap(u(10.))
        .child(
            card(p)
                .w(u(220.))
                .child(div().font_weight(FontWeight::BOLD).child("A card"))
                .child(note(p, "Rounded, a tonal step off its region, lifted by a soft shadow."))
                .child(fade(p))
                .child(row(p, "A setting", Some("its row steps to bg2 under the pointer".into()), switch("k-t3", p, true, true, none()))),
        )
        .child(scrolled);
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
        .child(window_buttons)
        .child(section(p, "Cards, lists and menus"))
        .child(cards)
        .child(setting_row("k-setting-row", p, true, "Window scale", "The window and terminal size.", face(p, "100%")))
        .child(div().flex().gap(u(16.)).items_start().child(source).child(menu));
    div().absolute().top_0().left_0().size_full().p(u(16.)).bg(p.ground).text_color(p.text).occlude().child(frame_with_controls(
        p,
        "kit",
        "Luna kit",
        u(860.),
        none(),
        body,
        segmented("k-frame-tabs", p, vec![("Controls".into(), true, none()), ("Examples".into(), false, none())], true),
    ))
}

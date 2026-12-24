//! Every part of the kit in every state, for the shots (the `kit` scenes):
//! what the window is built of, seen at once in either theme. The states the
//! pointer and the keyboard give are held by `glow::posed`.

use super::button::id_of;
use super::*;
use crate::glow::{Pose, posed};
use crate::scale::u;
use crate::state::Status;
use crate::theme::Palette;
use gpui::{AnyElement, App, Div, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, Window, div};
use gpui_component::input::InputState;
use std::rc::Rc;

/// What fits the harness's window at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// The controls at rest.
    Controls,
    /// Each control under the pointer, held, with the keyboard and off.
    States,
    /// Frames, cards, lists, menus and what scrolls.
    Surfaces,
}

fn none() -> OnClick {
    Rc::new(|_, _| {})
}

fn line(label: &'static str) -> Div {
    div().flex().flex_wrap().items_center().gap(u(8.)).child(div().w(u(90.)).flex_none().font_weight(FontWeight::BOLD).child(label))
}

fn input(key: &'static str, text: &'static str, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    window.use_keyed_state(key, cx, |window, cx| InputState::new(window, cx).default_value(text))
}

pub fn gallery(p: &Palette, page: Page, window: &mut Window, cx: &mut App) -> Div {
    let body = match page {
        Page::Controls => controls(p, window, cx),
        Page::States => states(p, window, cx),
        Page::Surfaces => surfaces(p, window, cx),
    };
    div().absolute().top_0().left_0().size_full().p(u(8.)).bg(p.ground).text_color(p.text).occlude().child(body)
}

fn dropdown(id: &str, p: &Palette, face: &'static str, enabled: bool) -> AnyElement {
    Dropdown {
        id: id.into(),
        face: face.into(),
        open: false,
        enabled,
        width: u(130.),
        items: Vec::new(),
        on_toggle: none(),
        on_close: none(),
    }
    .render(p)
    .into_any_element()
}

fn segments(id: &str, p: &Palette, enabled: bool) -> AnyElement {
    let labels = ["80%", "100%", "150%"];
    segmented(id, p, labels.iter().enumerate().map(|(i, l)| (SharedString::from(*l), i == 1, none())).collect(), enabled).into_any_element()
}

fn controls(p: &Palette, window: &mut Window, cx: &mut App) -> Div {
    let buttons = line("Buttons")
        .child(Button::new("k-plain", "Plain").render(p))
        .child(Button::new("k-gel", "+ New chat").gel().render(p))
        .child(Button::new("k-danger", "Delete").danger().render(p))
        .child(Button::new("k-on", "Auto-tile: on").on(true).render(p))
        .child(Button::new("k-off", "Default").enabled(false).render(p))
        .child(Button::new("k-small", "Rename").small().render(p))
        .child(Button::new("k-flat", "Flat").flat().render(p))
        .child(close_box("k-close", p, |_, _| {}));
    let links = line("Links, tags")
        .child(link("k-link", p, "Show source", true, none()))
        .child(link("k-link-roles", p, "Chats, leads", true, none()))
        .child(link("k-link-off", p, "Open", false, none()))
        .child(tag(p, "Every account"))
        .child(tag(p, "Role text"))
        .child(tag(p, "This PC"));
    let choices = line("Choices")
        .child(check("k-c1", p, "Play a sound", true, true, none()))
        .child(check("k-c2", p, "Ask first", false, true, none()))
        .child(check_part("k-c4", p, "Kept out", Tick::Part, true, none()))
        .child(radio("k-r1", p, "Light", true, true, none()))
        .child(radio("k-r2", p, "Dark", false, true, none()))
        .child(check("k-c3", p, "Off", true, false, none()))
        .child(switch("k-t1", p, true, true, none()))
        .child(switch("k-t2", p, false, true, none()))
        .child(stepper("k-step", p, "12", Some(none()), Some(none()), false));
    let text = input("k-input", "new-skill-name", window, cx);
    let fields = line("Fields")
        .child(segments("k-seg", p, true))
        .child(dropdown("k-drop", p, "Opus · medium", true))
        .child(dropdown("k-long", p, "A project folder with a longer name", true))
        .child(div().w(u(160.)).child(field(p, &text, true)))
        .child(well(p, "a reading"));
    let capsules = line("Capsules")
        .child(status_chip(p, Status::Working))
        .child(status_chip(p, Status::Waiting))
        .child(status_chip(p, Status::Background))
        .child(status_chip(p, Status::Resting))
        .child(capsule_gel(Gel::error(p), false, "ERROR"))
        .child(capsule_gel(Gel::claude(p), false, "Claude Code"))
        .child(capsule_gel(Gel::codex(p), false, "Codex"))
        .child(capsule_gel(Gel::primary(p), false, "+2"))
        .child(capsule(p, None, "luna"))
        .child(capsule_soft(p, "ctx 64%"));
    let badges = line("Badges, dots")
        .child(badge(p, Some(p.attention), "draft"))
        .child(badge(p, Some(p.info), "2"))
        .child(badge(p, None, "1"))
        .child(badge(p, Some(p.ok), "Linked"))
        .child(badge(p, Some(p.error), "Turned away"))
        .children(
            [Status::Working, Status::Waiting, Status::Background, Status::Resting, Status::NoCore].map(|status| status_dot(p, status)),
        )
        .child(dot(p, p.error, 8.))
        .child(dot(p, p.text_dim, 7.));
    let account = |gel: Gel, mark: Div, name: &'static str, used: f32, fill| {
        capsule_gel(gel, true, mark)
            .child(div().relative().ml(u(5.)).child(name))
            .child(div().relative().mx(u(5.)).w(u(38.)).flex().child(account_meter(p, used, fill)))
            .child(div().relative().child("71%"))
            .child(div().relative().ml(u(5.)).font_weight(FontWeight::NORMAL).child("2h 10m"))
    };
    let accounts = line("Accounts")
        .child(account(Gel::claude(p), dot_on_gel(p.ok, 7.), "work", 0.3, p.ok))
        .child(account(Gel::codex(p), dot_on_gel(p.error, 7.), "team", 0.71, p.attention))
        .child(account(Gel::claude(p).muted(), hollow_dot(p.on_status, 7.), "old", 0.95, p.error));
    let meters = line("Meters")
        .child(div().w(u(140.)).flex().child(meter(p, None, p.ok)))
        .child(div().w(u(140.)).flex().child(meter(p, Some(0.3), p.ok)))
        .child(div().w(u(140.)).flex().child(meter(p, Some(0.6), p.attention)))
        .child(div().w(u(140.)).flex().child(meter(p, Some(0.93), p.error)));
    let alerts = line("Alerts")
        .child(alert(p, Tone::Trouble, "The core is not up"))
        .child(alert(p, Tone::Attention, "Restart to update"))
        .child(alert(p, Tone::Working, "Laying out"))
        .child(alert(p, Tone::Done, "Saved"));
    card(p).gap(u(12.)).p(u(12.)).children([buttons, links, choices, fields, capsules, badges, accounts, meters, alerts])
}

/// One control in the states a column each.
type Drawn<'a> = Box<dyn Fn(&str, bool) -> AnyElement + 'a>;

fn states(p: &Palette, window: &mut Window, cx: &mut App) -> Div {
    let columns: [(&str, Option<Pose>, bool); 5] = [
        ("rest", None, true),
        ("hover", Some(Pose::Hover), true),
        ("held", Some(Pose::Press), true),
        ("focus", Some(Pose::Focus), true),
        ("off", None, false),
    ];
    let inputs = columns.map(|(state, ..)| input(state, "work", window, cx));
    let of = |id: &str| columns.iter().position(|(state, ..)| id.ends_with(state)).unwrap_or(0);
    let marks = |id: &str, on: bool| {
        let id = id.to_owned();
        div()
            .flex()
            .gap(u(10.))
            .items_center()
            .child(check(&format!("{id}-c1"), p, "", false, on, none()))
            .child(check(&format!("{id}-c2"), p, "", true, on, none()))
            .child(check_part(&format!("{id}-c3"), p, "", Tick::Part, on, none()))
            .child(radio(&format!("{id}-r1"), p, "", false, on, none()))
            .child(radio(&format!("{id}-r2"), p, "", true, on, none()))
    };
    let rows: Vec<(&str, Drawn)> = vec![
        ("Button", Box::new(|id, on| Button::new(id, "Check").enabled(on).render(p).into_any_element())),
        ("Main", Box::new(|id, on| Button::new(id, "Save").gel().enabled(on).render(p).into_any_element())),
        ("Danger", Box::new(|id, on| Button::new(id, "Delete").danger().enabled(on).render(p).into_any_element())),
        ("Small", Box::new(|id, on| Button::new(id, "Rename").small().enabled(on).render(p).into_any_element())),
        ("Flat", Box::new(|id, on| Button::new(id, "Flat").flat().enabled(on).render(p).into_any_element())),
        (
            "Pane box",
            Box::new(|id, _| {
                let target = |key: &str| div().id(id_of(&format!("{id}-{key}")));
                let flat = |key, label| flat_key_target(target(key), p, R).child(Button::new("", label).flat().w(u(H)).face(p));
                let menu = key_target(target("menu"), p, R).child(Button::new("", "…").w(u(H)).face(p));
                div().flex().gap(u(10.)).child(menu).child(flat("minimize", "–")).child(flat("close", "✕")).into_any_element()
            }),
        ),
        ("Link", Box::new(|id, on| link(id, p, "Show source", on, none()).into_any_element())),
        ("Capsule", Box::new(|id, _| capsule_raised(p, None, "luna").id(id_of(id)).ring_round(p, H_PILL / 2.).into_any_element())),
        (
            "Account",
            Box::new(|id, _| capsule_gel(Gel::claude(p), true, "work").id(id_of(id)).ring_round(p, H_PILL / 2.).into_any_element()),
        ),
        ("Marks", Box::new(move |id, on| marks(id, on).into_any_element())),
        ("Labeled", Box::new(|id, on| check(id, p, "Ask first", true, on, none()).into_any_element())),
        (
            "Toggle",
            Box::new(|id, on| {
                div()
                    .flex()
                    .gap(u(10.))
                    .child(switch(&format!("{id}-t1"), p, false, on, none()))
                    .child(switch(&format!("{id}-t2"), p, true, on, none()))
                    .into_any_element()
            }),
        ),
        ("Segments", Box::new(|id, on| segments(id, p, on))),
        ("Stepper", Box::new(|id, on| stepper(id, p, "12", on.then(none), on.then(none), false).into_any_element())),
        ("Field", Box::new(|id, on| div().w(u(130.)).child(field(p, &inputs[of(id)], on)).into_any_element())),
        ("Drop-down", Box::new(|id, on| dropdown(id, p, "main", on))),
        ("Row", Box::new(|id, _| div().w(u(130.)).child(list::label_row(p, false, "codex").id(id_of(id))).into_any_element())),
        (
            "Window",
            Box::new(|id, _| {
                let part =
                    |key: &'static str, which, maximized| div().id(id_of(&format!("{id}-{key}"))).child(control(key, p, which, maximized));
                div()
                    .flex()
                    .h(u(24.))
                    .items_center()
                    .child(part("w1", Control::Minimize, false).h_full())
                    .child(part("w2", Control::Maximize, false).h_full())
                    .child(part("w3", Control::Maximize, true).h_full())
                    .child(part("w4", Control::Close, false).h_full())
                    .into_any_element()
            }),
        ),
    ];
    let cell = |child: AnyElement| div().w(u(174.)).flex_none().flex().items_center().child(child);
    let head = div()
        .flex()
        .text_color(p.text_dim)
        .child(div().w(u(84.)).flex_none())
        .children(columns.map(|(state, ..)| cell(state.into_any_element())));
    card(p).gap(u(9.)).p(u(12.)).child(head).children(rows.iter().enumerate().map(|(i, (label, drawn))| {
        div().flex().items_center().min_h(u(22.)).child(div().w(u(84.)).flex_none().font_weight(FontWeight::BOLD).child(*label)).children(
            columns.map(|(state, pose, enabled)| {
                let id = format!("k-{i}-{state}");
                cell(match pose {
                    Some(pose) => posed(pose, || drawn(&id, enabled)),
                    None => drawn(&id, enabled),
                })
            }),
        )
    }))
}

fn surfaces(p: &Palette, window: &mut Window, cx: &mut App) -> Div {
    let source = |id: &'static str, active: bool| {
        let p = &Palette { active, ..*p };
        div()
            .w(u(176.))
            .flex_none()
            .flex()
            .flex_col()
            .bg(p.ground)
            .rounded(u(R_CARD))
            .shadow(sunk_deep(p))
            .py(u(6.))
            .child(list::heading(p, if active { "Chats" } else { "Not the active window" }))
            .child(list::label_row(p, true, "chat 1").id(id_of(&format!("{id}-0"))))
            .child(posed(Pose::Hover, || list::label_row(p, false, "under the pointer").id(id_of(&format!("{id}-1")))))
            .child(posed(Pose::Focus, || list::label_row(p, false, "with the keyboard").id(id_of(&format!("{id}-2")))))
            .child(list::label_row(p, false, "codex-review-memory").id(id_of(&format!("{id}-3"))))
    };
    let item = |id: &str, label: &'static str| MenuItem::new(id, label, none());
    let menu_rest = menu(
        "k-menu",
        p,
        u(180.),
        vec![
            Line::Heading("Panels".into(), None),
            Line::Item(item("k-m1", "Accounts").ticked(true)),
            Line::Item(item("k-m2", "Library").hint(Some("Ctrl+L".into()))),
            Line::Item(item("k-m3", "Not now").enabled(false)),
            Line::Rule,
            Line::Item(item("k-m4", "Delete…").danger(true)),
        ],
    );
    let menu_lit = posed(Pose::Hover, || {
        menu("k-menu-lit", p, u(120.), vec![Line::Item(item("k-m5", "Lit")), Line::Item(item("k-m6", "Delete…").danger(true))])
    });
    let lane = |id: &'static str, pose: Option<Pose>| {
        let lines: Vec<Div> = (1..=14).map(|i| div().flex_none().child(format!("Line {i}"))).collect();
        let area = div().w(u(90.)).h(u(110.)).p(u(6.)).rounded(u(R_WELL)).bg(p.well).shadow(sunk_deep(p)).flex().flex_col().children(lines);
        match pose {
            Some(pose) => posed(pose, || scroll(id, p, area)),
            None => scroll(id, p, area),
        }
    };
    let rows = card(p)
        .w(u(470.))
        .p(u(4.))
        .gap(u(0.))
        .child(setting_row("k-s1", p, false, "Window scale", "The window and terminal size.", segments("k-s1-steps", p, true)))
        .child(next_setting_row(
            "k-s2",
            p,
            false,
            "New chats get Luna tools",
            "Starting helpers and the rest.",
            switch("k-s2-t", p, true, true, none()),
        ))
        .child(posed(Pose::Hover, || next_setting_row("k-s3", p, false, "Under the pointer", "Its description steps clearer.", div())))
        .child(row(p, "A row", Some("Its text is the plain dim one.".into()), Button::new("k-s4", "Check").render(p)));
    let tooltip = tip::tip(p, vec!["A tooltip".into(), "a line per entry".into()])(window, cx);
    let body = div()
        .flex()
        .flex_col()
        .gap(u(10.))
        .p(u(10.))
        .child(section(p, "A section"))
        .child(note(p, "A line of explanation, in the dim text."))
        .child(
            div().flex().items_start().gap(u(12.)).child(rows).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(8.))
                    .child(fade(p).w(u(160.)))
                    .child(div().w(u(160.)).h(u(50.)).child(inset(p, div().p(u(6.)).child("an inset area"))))
                    .child(path_text(p, "E:\\Projects\\Personal\\luna\\docs").w(u(160.))),
            ),
        )
        .child(
            div()
                .flex()
                .items_start()
                .gap(u(14.))
                .child(menu_rest)
                .child(menu_lit)
                .child(tooltip)
                .child(lane("k-lane-1", None))
                .child(lane("k-lane-2", Some(Pose::Hover)))
                .child(lane("k-lane-3", Some(Pose::Press))),
        );
    let framed = frame_with_controls(p, "kit", "A dialog", u(780.), none(), body, segments("k-frame-tabs", p, true));
    div()
        .flex()
        .items_start()
        .gap(u(12.))
        .child(framed)
        .child(div().flex().flex_col().gap(u(12.)).child(source("k-list", true)).child(source("k-list-inactive", false)))
}

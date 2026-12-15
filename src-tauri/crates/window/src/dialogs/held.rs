//! Only the native link can supply a held request. Keep its binding even
//! when the user changes boards while the request is queued.
use super::{Dialog, DialogLayer, Layer, cmd};
use crate::{
    host::Attachment,
    identity::{EnvironmentId, Target},
    kit::{self as ui, OnClick},
    scale::u,
};
use gpui::{App, AppContext, Context, IntoElement, ParentElement, Render, Styled, WeakEntity, Window, div};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Question {
    pub id: String,
    pub environment: EnvironmentId,
    fields: Vec<String>,
    target: String,
    image: String,
    entrypoint: Vec<String>,
    command: Vec<String>,
}

impl Question {
    pub fn valid(&self) -> bool {
        self.id.len() == 32
            && self.id.bytes().all(|c| c.is_ascii_hexdigit())
            && !self.fields.is_empty()
            && serde_json::to_vec(self).is_ok_and(|v| v.len() <= 16384)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    id: String,
    name: Option<String>,
    question: Option<Question>,
}

pub(super) struct Pending {
    scope: Attachment,
    name: String,
    q: Question,
    at: Instant,
}

impl Pending {
    fn current(&self) -> bool {
        self.at.elapsed() < Duration::from_secs(55) && self.scope.ensure_current().is_ok()
    }
}

pub(crate) struct View {
    models: crate::models::Models,
    layer: WeakEntity<DialogLayer>,
    ask: Pending,
    sent: bool,
}

impl View {
    pub(super) fn answer(&mut self, allow: bool, cx: &mut Context<Self>) {
        if self.sent || !self.ask.current() {
            return;
        }
        self.sent = true;
        let q = &self.ask.q;
        let result = self.ask.scope.call(cmd::HELD_ANSWER, json!({"environment":q.environment,"id":q.id,"allow":allow}));
        cx.spawn(async move |_, _| {
            let _ = result.await;
        })
        .detach();
    }
}

impl DialogLayer {
    pub(super) fn decide_held(&mut self, allow: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Dialog::Held(v)) = &self.open {
            v.update(cx, |v, cx| v.answer(allow, cx));
            self.close(window, cx);
        }
    }

    pub(super) fn next_held(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        while let Some(ask) = self.held.pop_front() {
            if ask.current() {
                let layer = cx.weak_entity();
                let models = self.models.clone();
                let view = cx.new(|_| View { models, layer, ask, sent: false });
                self.show(Dialog::Held(view), window, cx);
                return true;
            }
        }
        false
    }
}

pub(crate) fn event(payload: Value, scope: Attachment, cx: &mut App) {
    if scope.target() != &Target::ThisPc || scope.ensure_current().is_err() {
        return;
    }
    let Ok(Event { id, name, question }) = serde_json::from_value(payload) else { return };
    let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) else { return };
    let handle = layer.read(cx).window;
    let _ = handle.update(cx, |_, window, cx| {
        layer.update(cx, |l, cx| {
            l.held.retain(|p| p.current());
            let Some(q) = question else {
                l.held.retain(|p| p.q.id != id || !p.scope.same(&scope));
                if let Some(Dialog::Held(v)) = &l.open {
                    let p = &v.read(cx).ask;
                    if p.q.id == id && p.scope.same(&scope) {
                        v.update(cx, |v, _| v.sent = true);
                        l.close(window, cx);
                    }
                }
                return;
            };
            let Some(name) = name.filter(|n| !n.is_empty() && n.len() <= 64) else { return };
            if !q.valid() || id != q.id {
                return;
            }
            // Only one question per environment can be current. A new
            // attachment can arrive before the disconnect timer fires.
            l.held.retain(|p| p.q.environment != q.environment);
            if let Some(Dialog::Held(v)) = &l.open
                && v.read(cx).ask.q.environment == q.environment
            {
                v.update(cx, |v, _| v.sent = true);
                l.close(window, cx);
            }
            if l.held.len() >= 16 {
                return;
            }
            l.held.push_back(Pending { scope, name, q, at: Instant::now() });
            l.next_docker_ask(window, cx);
            // The proxy normally sends a cancellation first. Also dismiss on
            // a native disconnect, when that final event cannot be delivered.
            cx.spawn(async move |layer, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let watching = handle
                        .update(cx, |_, window, cx| {
                            layer
                                .update(cx, |l, cx| {
                                    if let Some(Dialog::Held(v)) = &l.open
                                        && v.read(cx).ask.q.id == id
                                    {
                                        if v.read(cx).ask.current() {
                                            return true;
                                        }
                                        l.close(window, cx);
                                    }
                                    l.held.iter().any(|p| p.q.id == id && p.current())
                                })
                                .unwrap_or(false)
                        })
                        .unwrap_or(false);
                    if !watching {
                        break;
                    }
                }
            })
            .detach();
        })
    });
}

fn show(s: &str) -> String {
    s.chars().flat_map(|c| if c.is_ascii_graphic() && c != '\\' || c == ' ' { vec![c] } else { c.escape_default().collect() }).collect()
}

impl Render for View {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.models.shell.read(cx).palette();
        let action = |allow| {
            let layer = self.layer.clone();
            let id = cx.entity().entity_id();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let _ = layer.update(cx, |l, cx| {
                    if matches!(&l.open,Some(Dialog::Held(v)) if v.entity_id()==id) {
                        l.decide_held(allow, window, cx)
                    }
                });
            }) as OnClick
        };
        let q = &self.ask.q;
        let mut body = div()
            .flex()
            .flex_col()
            .gap(u(8.))
            .p(u(14.))
            .child(div().font_weight(gpui::FontWeight::BOLD).child(format!("Environment   {}", show(&self.ask.name))))
            .child(format!("ID   {}", q.environment.as_str()));
        for field in &q.fields {
            body = body.child(div().font_weight(gpui::FontWeight::BOLD).child(show(field)));
        }
        for (label, value) in [("Image", &q.image), ("Target", &q.target)] {
            if !value.is_empty() {
                body = body.child(format!("{label}   {}", show(value)));
            }
        }
        for (label, values) in [("Entrypoint", &q.entrypoint), ("Command", &q.command)] {
            if !values.is_empty() {
                body = body.child(format!("{label}   {}", show(&json!(values).to_string())));
            }
        }
        let body = body.child("Allow sends this request once. Docker waits up to 55 seconds. Closing this dialog denies the request.");
        let buttons = div()
            .flex()
            .flex_none()
            .justify_end()
            .gap(u(8.))
            .p(u(10.))
            .child(ui::button("held-deny", &p, "Deny", true, action(false)))
            .child(ui::primary("held-allow", &p, "Allow once", true, action(true)));
        let scroll = ui::scroll("held-scroll", &p, div().flex_1().min_h_0().child(body));
        ui::frame(
            &p,
            "docker-held",
            "Review held Docker request",
            u(600.),
            action(false),
            div().flex().flex_col().flex_1().min_h_0().child(scroll).child(ui::fade(&p)).child(buttons),
        )
    }
}

#[cfg(any(test, feature = "shots", luna_test))]
pub(super) fn sample() -> Value {
    let id = "c".repeat(32);
    json!({"id":id,"name":"integration","question":{"environment":"a".repeat(32),"id":id,
        "image":"postgres:17","target":"test-db","command":["postgres","-c","log_statement=all"],"entrypoint":[],
        "fields":["Mount Windows folder C:\\Users\\dev\\fixtures read-write at /data. The engine follows symlinks."]}})
}

#[cfg(any(test, feature = "shots", luna_test))]
pub(super) fn example(scope: Attachment) -> Pending {
    let event: Event = serde_json::from_value(sample()).unwrap();
    Pending { scope, name: event.name.unwrap(), q: event.question.unwrap(), at: Instant::now() }
}

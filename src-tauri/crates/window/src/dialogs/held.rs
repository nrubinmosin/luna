//! Only the native link can supply a held request. Keep its binding even
//! when the user changes boards while the request is queued. A yes takes a
//! click or a key only once the request has been up for `ARM` and in view to
//! its end; the keyboard goes by the rule of every such question (keys.rs).
use super::{
    Dialog, DialogLayer, Layer,
    approval::{ANSWERS, ARM, UNANSWERED},
    cmd,
    keys::Keys,
    keys::Stop,
};
use crate::{
    environments::EnvironmentGrantsChanged,
    host::Attachment,
    identity::{EnvironmentId, MAX_ENVIRONMENT_NAME, Target},
    kit::{self as ui, OnClick, Tipped},
    scale::u,
    selector::Selector,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, ScrollHandle, Styled,
    WeakEntity, Window, div,
};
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
    #[serde(default)]
    age: u64,
    #[serde(default)]
    pub waiting: bool,
    fields: Vec<String>,
    target: String,
    image: String,
    entrypoint: Vec<String>,
    command: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remember_folders: Vec<String>,
    #[serde(default)]
    pub joins_network: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub networks: Vec<NetworkJoin>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkJoin {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<(String, String)>,
    #[serde(default)]
    pub omitted: usize,
}

impl Question {
    pub fn valid(&self) -> bool {
        self.id.len() == 32
            && self.id.bytes().all(|c| c.is_ascii_hexdigit())
            && self.age < 600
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
        self.age() < 600 && self.scope.ensure_current().is_ok()
    }
    fn age(&self) -> u64 {
        self.at.elapsed().as_secs().saturating_add(self.q.age)
    }
    fn update(&mut self, scope: &Attachment, q: &Question) {
        if self.scope.same(scope) && self.q.id == q.id && self.q.environment == q.environment {
            self.q.waiting = q.waiting;
        }
    }
}

pub(crate) struct View {
    models: crate::models::Models,
    layer: WeakEntity<DialogLayer>,
    ask: Pending,
    scroll: ScrollHandle,
    /// Where the request ends.
    end: ui::End,
    /// It has been up for `ARM`: no click meant for what was there before.
    armed: bool,
    /// The request's end has been in view, so that all of it could be read.
    read: bool,
    sent: bool,
    remembering: bool,
    error: Option<String>,
    pub(super) keys: Entity<Keys>,
}

impl View {
    /// `home`: the layer's own focus.
    fn new(models: crate::models::Models, layer: WeakEntity<DialogLayer>, home: FocusHandle, ask: Pending, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ARM).await;
            let _ = this.update(cx, |v, cx| {
                v.armed = true;
                cx.notify();
            });
        })
        .detach();
        let scroll = ScrollHandle::new();
        let (keys, end) = (Keys::new(home, scroll.clone(), cx), ui::End::default());
        Self { models, layer, ask, scroll, end, armed: false, read: false, sent: false, remembering: false, error: None, keys }
    }

    #[cfg(all(test, debug_assertions))]
    pub(super) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// A yes that Luna keeps is on its way: nothing takes the dialog down
    /// before it is known whether that worked.
    pub(super) fn saving(&self) -> bool {
        self.remembering
    }

    /// The question is over, and with it the dialog, unless it has yet to say
    /// how the save went.
    fn over(&self) -> bool {
        !self.saving() && self.error.is_none()
    }

    /// Whether a yes takes a click.
    fn open(&self) -> bool {
        !self.sent && self.armed && self.read
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(super) fn arm(&mut self) {
        (self.armed, self.read) = (true, true);
    }

    fn send(&mut self, allow: bool, remember: bool) -> Option<crate::host::Answer> {
        if self.sent || !self.ask.current() {
            return None;
        }
        self.sent = true;
        let q = &self.ask.q;
        let mut args = json!({"environment":q.environment,"id":q.id,"allow":allow});
        if remember {
            args["remember"] = json!(true);
        }
        Some(self.ask.scope.call(cmd::HELD_ANSWER, args))
    }

    pub(super) fn answer(&mut self, allow: bool, cx: &mut Context<Self>) {
        if let Some(result) = self.send(allow, false) {
            cx.spawn(async move |_, _| {
                let _ = result.await;
            })
            .detach();
        }
    }

    pub(super) fn remember(&mut self, folders: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.read |= ui::end_seen(&self.end, &self.scroll);
        if !self.open() || !self.ask.q.joins_network && (self.ask.q.remember_folders.is_empty() || !folders) {
            return;
        }
        let Some(result) = self.send(true, folders) else { return };
        self.remembering = true;
        // Its core can hang, and the wait here has no other end.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ANSWERS).await;
            let _ = this.update(cx, |v, cx| {
                if std::mem::take(&mut v.remembering) {
                    v.error = Some(format!("{UNANSWERED} Check in Environments."));
                    cx.notify();
                }
            });
        })
        .detach();
        let layer = self.layer.clone();
        let core = self.models.core.clone();
        let id = cx.entity().entity_id();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| match result.await {
            Ok(_) => {
                let _ = this.update(cx, |v, _| v.remembering = false);
                core.update(cx, |_, cx| cx.emit(EnvironmentGrantsChanged));
                let _ = cx.update(|window, cx| {
                    let _ = layer.update(cx, |l, cx| {
                        if matches!(&l.open, Some(Dialog::Held(v)) if v.entity_id() == id) {
                            l.close(window, cx);
                        }
                    });
                });
            }
            Err(why) => {
                let _ = this.update(cx, |v, cx| {
                    v.remembering = false;
                    v.error = Some(why);
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

impl DialogLayer {
    pub(super) fn decide_held(&mut self, allow: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Dialog::Held(v)) = &self.open {
            if self.settling(cx) {
                return;
            }
            if allow {
                let joins = v.update(cx, |v, cx| {
                    if v.ask.q.joins_network {
                        v.remember(false, window, cx);
                    }
                    v.read |= ui::end_seen(&v.end, &v.scroll);
                    v.ask.q.joins_network
                });
                if joins || !v.read(cx).open() {
                    return;
                }
            }
            v.update(cx, |v, cx| v.answer(allow, cx));
            self.close(window, cx);
        }
    }

    pub(super) fn next_held(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(ask) = self.held.pop_front() {
            if ask.current() {
                let layer = cx.weak_entity();
                let models = self.models.clone();
                let home = self.focus.clone();
                let view = cx.new(|cx| View::new(models, layer, home, ask, cx));
                self.show(Dialog::Held(view), window, cx);
                return;
            }
        }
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
                    let view = v.read(cx);
                    let p = &view.ask;
                    if p.q.id == id && p.scope.same(&scope) && view.over() {
                        v.update(cx, |v, _| v.sent = true);
                        l.close(window, cx);
                    }
                }
                return;
            };
            if !q.valid() || id != q.id {
                return;
            }
            if name.is_none() {
                for pending in &mut l.held {
                    pending.update(&scope, &q)
                }
                if let Some(Dialog::Held(v)) = &l.open {
                    v.update(cx, |v, cx| {
                        v.ask.update(&scope, &q);
                        cx.notify();
                    });
                }
                return;
            }
            let Some(name) = name.filter(|n| !n.is_empty() && n.len() <= MAX_ENVIRONMENT_NAME) else { return };
            // Only one question per environment can be current. A new
            // attachment can arrive before the disconnect timer fires.
            l.held.retain(|p| p.q.environment != q.environment);
            if let Some(Dialog::Held(v)) = &l.open
                && v.read(cx).ask.q.environment == q.environment
                && v.read(cx).over()
            {
                v.update(cx, |v, _| v.sent = true);
                l.close(window, cx);
            }
            if l.held.len() >= 16 {
                return;
            }
            l.held.push_back(Pending { scope, name, q, at: Instant::now() });
            l.next_question(window, cx);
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
                                        if v.read(cx).ask.current() || !v.read(cx).over() {
                                            v.update(cx, |_, cx| cx.notify());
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
    if s.starts_with("Windows path ") {
        return show_path(s);
    }
    s.chars().flat_map(|c| if c.is_ascii_graphic() && c != '\\' || c == ' ' { vec![c] } else { c.escape_default().collect() }).collect()
}

fn show_path(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            if c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
                c.escape_default().collect()
            } else {
                vec![c]
            }
        })
        .collect()
}

#[cfg(test)]
#[test]
fn host_read_remembered_paths_escape_control_and_bidi_characters() {
    let path = "E:\\Fólder\\file\n\u{202e}";
    let description = format!("Windows path {path} mounted at /fixture (read-only)");
    assert_eq!(show_path(path), r"E:\Fólder\file\n\u{202e}");
    assert!(show(&description).contains(&show_path(path)));
}

impl Render for View {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.read |= ui::end_seen(&self.end, &self.scroll);
        let (open, folders) = (self.open(), !self.ask.q.remember_folders.is_empty());
        let yes = [(Stop::Allow, open), (Stop::Remember, open && folders)].into_iter().filter(|(_, open)| *open).map(|(stop, _)| stop);
        let stops = Stop::with(yes).into_iter().filter(|_| !self.saving());
        self.keys.update(cx, |k, cx| k.drawn(stops, window, cx));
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
        let keys = self.keys.read(cx);
        if let Some(error) = &self.error {
            return ui::frame_with_close_focus(
                &p,
                "docker-held",
                if q.joins_network { "Could not save Docker access" } else { "Could not remember host-read access" },
                u(600.),
                action(false),
                div()
                    .flex()
                    .flex_col()
                    .p(u(14.))
                    .gap(u(8.))
                    .child(error.clone())
                    .child(ui::button("held-deny", &p, "Dismiss", true, action(false)).track_focus(&keys.deny)),
                &keys.close,
            );
        }
        let name = show(&self.ask.name);
        let mut body = div()
            .flex()
            .flex_col()
            .gap(u(8.))
            .p(u(14.))
            .child(
                div()
                    .id("held-environment")
                    .min_w_0()
                    .truncate()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(format!("Environment   {name}"))
                    .tip(ui::tips_on(window), &p, vec![name.into()]),
            )
            .child(format!("ID   {}", q.environment.as_str()));
        for field in &q.fields {
            body = body.child(div().font_weight(gpui::FontWeight::BOLD).child(show(field)));
        }
        if q.joins_network {
            body = body
                .child("The joined container and every container on these networks can reach each other's services, including unpublished services.")
                .child("Allow and save network access approves any other held risks in this request once.")
                .child("You can take the network back in Environments.");
            for network in &q.networks {
                body = body
                    .child(div().font_weight(gpui::FontWeight::BOLD).child(show(&network.name)))
                    .children(network.members.iter().map(|(name, image)| format!("{} · {}", show(name), show(image))));
                body = match network.omitted {
                    0 if network.members.is_empty() => body.child("No containers reported."),
                    0 => body,
                    1 => body.child("1 container omitted from this preview."),
                    count => body.child(format!("{count} containers omitted from this preview.")),
                };
            }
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
        let age = self.ask.age();
        let body = body.child(div().font_weight(gpui::FontWeight::BOLD).child(format!("Open for {}:{:02} of 10:00",age/60,age%60)))
            .child(if q.waiting{
                "The command is waiting. Allow sends this request once. If the command disconnects first, approval covers one identical retry within 10 minutes."
            }else{
                "The command is no longer waiting. Allow covers one identical retry by the same user in this environment within 10 minutes."
            }).child("Closing this dialog denies the request.");
        let body = body.when(!q.remember_folders.is_empty(), |body| {
            body.child("Remembering allows this request once and grants future read-only access to these folders for this environment.")
                .children(q.remember_folders.iter().map(|folder| show_path(folder)))
        });
        let body = body.child(ui::end_mark(&self.end, &self.scroll));
        let remember: OnClick = Rc::new({
            let view = cx.weak_entity();
            move |window, cx| {
                let _ = view.update(cx, |v, cx| v.remember(true, window, cx));
            }
        });
        let buttons = div()
            .flex()
            .flex_none()
            .justify_end()
            .gap(u(8.))
            .p(u(10.))
            .child(ui::button("held-deny", &p, "Deny", !self.sent, action(false)).track_focus(&keys.deny))
            // The keyboard is on a yes only while it takes a click.
            .child(
                ui::primary(
                    "held-allow",
                    &p,
                    if q.joins_network {
                        if self.remembering { "Saving..." } else { "Allow and save network access" }
                    } else {
                        "Allow once"
                    },
                    open,
                    action(true),
                )
                .when(open, |b| b.track_focus(&keys.allow)),
            )
            .when(folders, |buttons| {
                buttons.child(
                    ui::button(
                        "held-remember",
                        &p,
                        if self.remembering {
                            "Saving..."
                        } else if q.joins_network {
                            "Also remember folders"
                        } else {
                            "Remember for this environment"
                        },
                        open,
                        remember,
                    )
                    .when(open, |b| b.track_focus(&keys.remember)),
                )
            });
        let more = (self.armed && !self.read && !self.sent).then(|| {
            let says = "There is more of the request below. Scroll to its end to be able to allow it.";
            div().selector(|| "held-more".into()).flex_none().px(u(14.)).pt(u(4.)).child(says)
        });
        let scroll = ui::scroll("held-scroll", &p, div().flex_1().min_h_0().child(body)).tracked(&self.scroll);
        ui::frame_with_close_focus(
            &p,
            "docker-held",
            "Review held Docker request",
            u(600.),
            action(false),
            div().flex().flex_col().flex_1().min_h_0().child(scroll).child(ui::fade(&p)).children(more).child(buttons),
            &keys.close,
        )
    }
}

#[cfg(any(test, feature = "shots", luna_test))]
pub(super) fn sample() -> Value {
    let id = "c".repeat(32);
    json!({"id":id,"name":"integration","question":{"environment":"a".repeat(32),"id":id,
        "image":"postgres:17","target":"test-db","command":["postgres","-c","log_statement=all"],"entrypoint":[],
        "fields":[r"Windows path E:\Projects\Work\fixtures mounted at /data (read-only)"], "remember_folders":[r"E:\Projects\Work\fixtures"]}})
}

#[cfg(any(test, feature = "shots", luna_test))]
pub(super) fn example(scope: Attachment) -> Pending {
    let event: Event = serde_json::from_value(sample()).unwrap();
    Pending { scope, name: event.name.unwrap(), q: event.question.unwrap(), at: Instant::now() }
}

#[cfg(any(test, feature = "shots", luna_test))]
pub(super) fn network_example(scope: Attachment) -> Pending {
    let mut ask = example(scope);
    ask.q.fields = vec!["Join a This PC network".into()];
    ask.q.remember_folders.clear();
    ask.q.joins_network = true;
    ask.q.networks = vec![NetworkJoin {
        id: "d".repeat(64),
        name: "dev-dependencies".into(),
        omitted: 1,
        members: vec![("dev-db-1".into(), "postgres:17".into()), ("dev-cache-1".into(), "redis:7".into())],
    }];
    ask
}

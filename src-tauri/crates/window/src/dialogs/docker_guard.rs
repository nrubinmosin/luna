use super::{DialogLayer, cmd};
use crate::host::Attachment;
use crate::kit::{self as ui, OnClick, Tone};
use crate::models::Models;
use crate::panels::ask;
use crate::scale::u;
use gpui::{Context, IntoElement, ParentElement, Render, Styled, WeakEntity, Window, div};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::rc::Rc;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Ask {
    nonce: String,
    environment: String,
    session: String,
    launch: String,
    cwd: String,
    command: String,
    reason: String,
    #[serde(default, rename = "relayRevision", skip_serializing_if = "Option::is_none")]
    relay_revision: Option<u64>,
}

impl Ask {
    pub(super) fn bounded(&self) -> bool {
        let hex_id = |s: &str| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit());
        [&self.nonce, &self.environment, &self.launch].iter().all(|id| hex_id(id))
            && self.session.len() <= 256
            && self.cwd.len() <= 4096
            && self.command.len() <= 8192
            && self.reason.len() <= 256
    }

    pub(super) fn valid_wire(&self) -> bool {
        self.relay_revision.is_none() && self.bounded()
    }

    fn reply(&self, allow: bool) -> Value {
        let mut reply = serde_json::json!({
            "nonce": self.nonce, "environment": self.environment, "session": self.session,
            "launch": self.launch, "cwd": self.cwd, "command": self.command, "allow": allow,
        });
        if let Some(revision) = self.relay_revision {
            reply["expectedRelayRevision"] = revision.into();
        }
        reply
    }
}

pub(crate) struct View {
    models: Models,
    scope: Attachment,
    layer: WeakEntity<DialogLayer>,
    ask: Ask,
    answered: bool,
    outcome: Option<(Tone, String)>,
}

impl View {
    pub(super) fn new(models: Models, layer: WeakEntity<DialogLayer>, ask: Ask, scope: Attachment) -> Self {
        Self { models, scope, layer, ask, answered: false, outcome: None }
    }

    pub(super) fn target(&self, cx: &gpui::App) -> String {
        crate::target_name(self.scope.target(), cx).unwrap_or("Disconnected environment").to_owned()
    }

    #[cfg(any(test, luna_test))]
    pub(super) fn deny_probe(&mut self, session: &str, cx: &mut Context<Self>) {
        if self.ask.session == session {
            self.decide(false, cx);
        }
    }

    #[cfg(luna_test)]
    pub(super) fn settled(&self) -> bool {
        matches!(self.outcome, Some((Tone::Done, _)))
    }

    fn decide(&mut self, allow: bool, cx: &mut Context<Self>) {
        if self.answered {
            return;
        }
        self.answered = true;
        let asked = ask::<Value>(&self.scope, cmd::DOCKER_GUARD_ANSWER, self.ask.reply(allow));
        cx.spawn(async move |this, cx| {
            let result = asked.await;
            let _ = this.update(cx, |v, cx| {
                v.outcome = Some(match result {
                    Ok(_) if allow => (Tone::Done, "Allowed once. Retry the exact command in the same session.".into()),
                    Ok(_) => (Tone::Done, "The command remains blocked.".into()),
                    Err(_) => (Tone::Trouble, "Luna could not confirm the approval. Check the current session before retrying.".into()),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

/// Show the whole input, with invisible characters made visible.
fn show(s: &str) -> String {
    s.chars().flat_map(|c| if (c.is_ascii_graphic() && c != '\\') || c == ' ' { vec![c] } else { c.escape_default().collect() }).collect()
}

#[cfg(any(test, feature = "shots", luna_test))]
pub(super) fn sample() -> Ask {
    Ask {
        nonce: "a".repeat(32),
        environment: "b".repeat(32),
        launch: "c".repeat(32),
        session: "c-parser".into(),
        cwd: "/var/lib/docker/volumes/test-luna/_data/work".into(),
        command: "docker stop shared-db".into(),
        reason: "A Docker target does not belong to this environment.".into(),
        relay_revision: None,
    }
}

impl Render for View {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.models.shell.read(cx).palette();
        let layer = self.layer.clone();
        let close: OnClick = Rc::new(move |window, cx| {
            let _ = layer.update(cx, |l, cx| l.close(window, cx));
        });
        let action = |allow| {
            let view = cx.weak_entity();
            Rc::new(move |_: &mut Window, cx: &mut gpui::App| {
                let _ = view.update(cx, |v, cx| v.decide(allow, cx));
            }) as OnClick
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(u(8.))
            .p(u(12.))
            .child(div().font_weight(gpui::FontWeight::BOLD).child(format!("Target   {}", self.target(cx))))
            .child(show(&self.ask.reason))
            .child(format!("Environment {}", show(&self.ask.environment)))
            .child(format!("Session {}", show(&self.ask.session)))
            .child(format!("Working directory {}", show(&self.ask.cwd)))
            .child(div().child(show(&self.ask.command)));
        let body = if let Some((tone, outcome)) = &self.outcome { body.child(ui::alert(&p, *tone, outcome.clone())) } else { body };
        let buttons = div()
            .flex()
            .flex_none()
            .justify_end()
            .gap(u(6.))
            .p(u(8.))
            .child(ui::button("docker-guard-dismiss", &p, "Close", true, close.clone()))
            .child(ui::button("docker-guard-deny", &p, "Deny", !self.answered, action(false)))
            .child(ui::primary("docker-guard-allow", &p, "Allow once", !self.answered, action(true)));
        let scroll = ui::scroll("docker-guard-scroll", &p, div().flex_1().min_h_0().child(body));
        ui::frame(
            &p,
            "docker-guard",
            "Confirm Docker command",
            u(620.),
            close,
            div().flex().flex_col().flex_1().min_h_0().child(scroll).child(ui::fade(&p)).child(buttons),
        )
    }
}

//! The delete-chat dialog (src/features/chats/DeleteChatDialog.tsx): the one
//! gate every Delete goes through, the sidebar row's, a pane's menu's and its
//! title bar's ×. It says what goes (the session, its scrollback, the
//! attachments; the transcript is kept), owns "stop or keep its helpers", and
//! then deletes: the helpers it was told to, the chat's session and the row.
//! Luna removes no worktree (ADR-0030): one the CLI made stays on disk.
//! Passing a helper to another chat is cut too: a helper left alone answers
//! to no chat and deletes itself once idle.

use super::rows::{self, AtStake, Choices, Helper, Line};
use super::{DialogLayer, cmd};
use crate::host::Attachment;
use crate::kit::{self as ui, OnClick, Tipped, Tone};
use crate::models::Models;
use crate::panels::ask;
use crate::scale::u;
use crate::state::Chat;
use gpui::{Context, InteractiveElement, IntoElement, ParentElement, Render, Styled, Task, WeakEntity, Window, div};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::rc::Rc;

pub struct DeleteChat {
    models: Models,
    scope: Attachment,
    layer: WeakEntity<DialogLayer>,
    chat: Chat,
    /// The helpers its agent runs, once listed, and what each has at stake as
    /// the core sees it now (the rows alone until it answers).
    helpers: Vec<Helper>,
    stake: HashMap<String, AtStake>,
    pub choices: Choices,
    pub error: Option<String>,
    _looking: Option<Task<()>>,
}

/// What the dialog says while the core is not up: nothing it deletes could
/// be done, the session's delete among it, and the core's list of helpers a
/// row may still be one of is not there to go by.
pub const NO_CORE: &str = "Luna's core is not running, so nothing can be deleted now. Delete again once it is back.";

impl DeleteChat {
    pub fn new(models: Models, layer: WeakEntity<DialogLayer>, chat: Chat, cx: &mut Context<Self>) -> DeleteChat {
        // Redrawn as the core comes and goes: `NO_CORE` says so while it is
        // away, and goes once it is back.
        cx.observe(&models.core, |v: &mut DeleteChat, _, cx| {
            if v.core_up(cx) && v.error.as_deref() == Some(NO_CORE) {
                v.error = None;
            }
            cx.notify();
        })
        .detach();
        let scope = Attachment::capture(&models.host);
        let mut dialog = DeleteChat {
            models,
            scope,
            layer,
            chat,
            helpers: Vec::new(),
            stake: HashMap::new(),
            choices: Choices::default(),
            error: None,
            _looking: None,
        };
        dialog.look(cx);
        dialog
    }

    fn core_up(&self, cx: &gpui::App) -> bool {
        self.models.core.read(cx).link().state == crate::dto::LinkState::Up
    }

    /// The chat's helpers, then what each has at stake.
    fn look(&mut self, cx: &mut Context<Self>) {
        let all = ask::<Vec<Helper>>(&self.scope, cmd::BACKGROUND_HELPERS, json!({}));
        let host = self.scope.clone();
        let chat = self.chat.id.clone();
        self._looking = Some(cx.spawn(async move |this, cx| {
            let mine = all.await.map(|all| rows::helpers_under(&all, &chat)).unwrap_or_default();
            let ids: Vec<String> = mine.iter().map(|h| h.id.clone()).collect();
            let _ = this.update(cx, |v, cx| {
                v.helpers = mine;
                v.stake.clear();
                cx.notify();
            });
            let stake = if ids.is_empty() {
                Vec::new()
            } else {
                ask::<Vec<AtStake>>(&host, cmd::BACKGROUND_AT_STAKE, json!({ "ids": ids })).await.unwrap_or_default()
            };
            let _ = this.update(cx, |v, cx| {
                v.stake = stake.into_iter().map(|r| (r.id.clone(), r)).collect();
                cx.notify();
            });
        }));
    }

    fn lines(&self) -> Vec<Line> {
        rows::lines(&self.helpers, &self.stake)
    }

    /// True once the chat is off the list and the core has been asked to
    /// delete its session and any helpers the person chose.
    pub fn confirm(&mut self, cx: &mut Context<Self>) -> bool {
        match self.start_delete(cx) {
            Ok(()) => true,
            Err(why) => {
                self.error = Some(why);
                cx.notify();
                false
            }
        }
    }

    fn start_delete(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        // Nothing is stopped or deleted that the list could not then drop.
        self.models.workspace.read(cx).unfrozen()?;
        if !self.core_up(cx) {
            return Err(NO_CORE.into());
        }
        // Until the core has listed its helpers, a row of an opening a window
        // gone left (shown from the saved list at start) looks like any chat.
        if !self.models.workspace.read(cx).helpers_known() {
            return Err("Waiting for the core's list of helpers: try again in a moment.".into());
        }
        // A helper's row still being opened as this chat: the session's delete
        // would leave the helper with neither a row nor its registry.
        if self.models.workspace.read(cx).held_by_opening(&self.chat.id) {
            return Err(
                "This chat is still being opened from a helper. It can be deleted once it has opened, or once the helper is back with its agent."
                    .into(),
            );
        }
        self.scope.ensure_current()?;
        let chat = self.chat.id.clone();
        self.models.workspace.update(cx, |w, cx| w.begin_delete(&self.scope, &chat, cx))?;
        let lines = self.lines();
        let shown: Vec<String> = lines.iter().map(|l| l.id.clone()).collect();
        let host = self.scope.clone();
        let deletions = rows::deletions(&lines, self.choices, &shown);
        let helpers: Vec<_> = deletions
            .into_iter()
            .map(|d| {
                let call =
                    ask::<Value>(&host, cmd::BACKGROUND_DELETE, json!({ "id": d.id, "stopWorking": d.stop_working, "ofChat": chat }));
                (d.id, call)
            })
            .collect();
        cx.spawn(async move |_, _| {
            for (id, call) in helpers {
                if let Err(e) = call.await {
                    log::warn!("deleting helper {id} failed: {e}");
                }
            }
        })
        .detach();
        Ok(())
    }

    fn act(&self, cx: &Context<Self>, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> OnClick {
        let this = cx.weak_entity();
        Rc::new(move |window, cx| {
            let _ = this.update(cx, |v, cx| f(v, window, cx));
        })
    }
}

fn list(names: impl Iterator<Item = String>) -> String {
    names.collect::<Vec<_>>().join(", ")
}

impl Render for DeleteChat {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.models.shell.read(cx).palette();
        let close = self.act(cx, |v, window, cx| {
            let _ = v.layer.update(cx, |l, cx| l.close(window, cx));
        });
        let layer = self.layer.clone();
        let confirm = Rc::new(move |window: &mut Window, cx: &mut gpui::App| {
            let _ = layer.update(cx, |l, cx| l.confirm(window, cx));
        });
        let name = if self.chat.name.chars().count() > 38 {
            format!("{}...", self.chat.name.chars().take(38).collect::<String>())
        } else {
            self.chat.name.clone()
        };
        let lines = self.lines();
        let c = self.choices;
        let working: Vec<&Line> = lines.iter().filter(|l| l.working.is_some()).collect();

        let mut text = String::from(
            "The session is stopped and its scrollback is lost. The transcript is kept, so the session can still be resumed from the CLI.",
        );
        if self.chat.worktree {
            text.push_str(" The git worktree its CLI made stays on disk: Luna removes no worktree.");
        }
        let mut body = div().flex().flex_col().gap(u(8.)).p(u(10.)).child(div().child(text));
        if let (true, Some(path)) = (self.chat.worktree, &self.chat.worktree_path) {
            let paths = self.scope.session_paths();
            body = body.child(ui::target_path(&p, paths, path).px(u(4.)).py(u(2.)).bg(p.well).id("delete-worktree-path").tip(
                paths.is_guest() && ui::tips_on(window),
                &p,
                vec![paths.full_display(path).into_owned().into()],
            ));
        }
        if !lines.is_empty() {
            let mut stakes = div().id("delete-helpers").flex().flex_col().gap(u(2.));
            for l in &lines {
                stakes = stakes.child(div().child(format!("- {}: {}", l.name, l.working.as_deref().unwrap_or("done"))));
            }
            body = body.child(stakes);
        }
        match &self.error {
            Some(e) => body = body.child(ui::alert(&p, Tone::Trouble, e.clone())),
            None if !self.core_up(cx) => body = body.child(ui::alert(&p, Tone::Trouble, NO_CORE)),
            None => {}
        }
        let flip = |f: fn(&mut Choices)| {
            self.act(cx, move |v, _, cx| {
                f(&mut v.choices);
                cx.notify();
            })
        };
        if !lines.is_empty() {
            let n = lines.len();
            body = body.child(ui::check(
                "delete-helpers-too",
                &p,
                format!(
                    "Also delete the {n} helper{} its agent runs. Left alone, the chat's own helpers answer to no chat from then on, and each deletes itself half an hour after it is done.",
                    if n > 1 { "s" } else { "" }
                ),
                c.with_helpers,
                true,
                flip(|c| c.with_helpers = !c.with_helpers),
            ));
        }
        if c.with_helpers && !working.is_empty() {
            body = body.child(ui::check(
                "delete-stop-working",
                &p,
                format!(
                    "Also stop and delete the {} still working ({}). Left unticked, {} first.",
                    if working.len() == 1 { "one".to_owned() } else { working.len().to_string() },
                    list(working.iter().map(|l| l.name.clone())),
                    if working.len() == 1 { "it finishes" } else { "they finish" }
                ),
                c.stop_working,
                true,
                flip(|c| c.stop_working = !c.stop_working),
            ));
        }
        // The buttons stay in reach on a short screen: the body scrolls under them.
        let foot = div()
            .flex()
            .flex_none()
            .justify_end()
            .gap(u(6.))
            .p(u(8.))
            .child(ui::button("delete-cancel", &p, "Cancel", true, close.clone()))
            .child(ui::Button::new("delete-yes", "Delete").danger().on_click_rc(confirm).render(&p));
        let scroll = ui::scroll("delete-scroll", &p, div().flex_1().min_h_0().child(body));
        ui::frame(
            &p,
            "delete",
            format!("Delete \"{name}\"?"),
            u(520.),
            close,
            div().flex().flex_col().flex_1().min_h_0().child(scroll).child(ui::fade(&p)).child(foot),
        )
    }
}

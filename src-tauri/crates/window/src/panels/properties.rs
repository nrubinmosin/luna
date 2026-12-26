//! A read-only session snapshot, from the core and the window's saved chat.

use super::{Panel, PanelLayer, ask, local_reset, local_time};
use crate::dto::{
    AppliedGroup, LibraryReceiptEntry, LibraryReceiptKind, RelatedSession, SessionProperties, custom_property_value, property_identifier,
    property_text,
};
use crate::host::Attachment;
use crate::kit::{self as ui, Button, Tipped};
use crate::library::Sel;
use crate::models::Models;
use crate::scale::u;
use crate::selector::Selector;
use crate::state::{Chat, Status};
use crate::theme::Palette;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, Render, RenderOnce, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, Task, WeakEntity, Window, canvas, div,
};
use gpui_component::Sizable;
use gpui_component::input::{Textarea, TextareaState};
use serde_json::json;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

const SECTIONS: [&str; 5] = ["Identity", "Launch", "State", "MCP", "Library"];

pub(crate) struct PropertiesPanel {
    id: String,
    models: Models,
    scope: Attachment,
    layer: WeakEntity<PanelLayer>,
    chat: Option<Chat>,
    folder: Option<String>,
    data: SessionProperties,
    reading: bool,
    notice: Option<&'static str>,
    scroll: ScrollHandle,
    section: usize,
    command_open: bool,
    constraints_open: bool,
    children_open: bool,
    copied: Option<String>,
    copy_task: Option<Task<()>>,
    tips: bool,
}

impl PropertiesPanel {
    pub fn new(id: &str, models: Models, layer: WeakEntity<PanelLayer>, cx: &mut Context<Self>) -> Self {
        let workspace = models.workspace.read(cx);
        let chat = workspace.state.find(id).cloned();
        let folder = workspace.state.folder_of(id).map(|f| f.path.clone());
        let scope = Attachment::capture(&models.host);
        let answer = ask::<Option<SessionProperties>>(&scope, crate::cmd::SESSION_PROPERTIES, json!({ "id": id }));
        cx.spawn(async move |panel, cx| {
            let result = answer.await;
            let _ = panel.update(cx, |panel, cx| {
                panel.reading = false;
                match result {
                    Ok(Some(data)) => panel.data = data,
                    Ok(None) => {}
                    Err(_) => panel.notice = Some("The core could not provide session details."),
                }
                cx.notify();
            });
        })
        .detach();
        Self {
            id: id.into(),
            models,
            scope,
            layer,
            chat,
            folder,
            data: SessionProperties::default(),
            reading: true,
            notice: None,
            scroll: ScrollHandle::new(),
            section: 0,
            command_open: false,
            constraints_open: false,
            children_open: false,
            copied: None,
            copy_task: None,
            tips: true,
        }
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(super) fn jump(&mut self, section: &str, cx: &mut Context<Self>) -> bool {
        let Some(index) = SECTIONS.iter().position(|name| name.eq_ignore_ascii_case(section)) else { return false };
        self.go_to(index, cx);
        true
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(super) fn expand_command(&mut self, cx: &mut Context<Self>) {
        self.command_open = true;
        self.go_to(1, cx);
    }

    fn go_to(&mut self, index: usize, cx: &mut Context<Self>) {
        self.scroll.scroll_to_top_of_item(index);
        self.section = index;
        cx.notify();
    }

    fn copy(&mut self, id: String, text: String, cx: &mut Context<Self>) {
        let answer = self.scope.write_clipboard_text(text);
        self.copy_task = Some(cx.spawn(async move |panel, cx| {
            let result = answer.await;
            let _ = panel.update(cx, |panel, cx| {
                if result.is_ok() {
                    panel.copied = Some(id.clone());
                } else {
                    panel.notice = Some("The clipboard could not be written.");
                }
                cx.notify();
            });
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let _ = panel.update(cx, |panel, cx| {
                if panel.copied.as_deref() == Some(&id) {
                    panel.copied = None;
                    cx.notify();
                }
            });
        }));
    }

    fn reveal_folder(&self, path: String, cx: &mut Context<Self>) {
        let answer = self.scope.call(crate::cmd::OPEN_SESSION_FOLDER, json!({ "path": path }));
        cx.spawn(async move |panel, cx| {
            if answer.await.is_err() {
                let _ = panel.update(cx, |panel, cx| {
                    panel.notice = Some("The folder is missing or could not be opened.");
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn open_transcript(&self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.layer.update(cx, |layer, cx| layer.close(cx));
        window.focus(&self.models.home, cx);
        self.models.viewer.update(cx, |viewer, cx| viewer.open_on(self.scope.clone(), path, None, window, cx));
    }

    fn title(&self) -> &str {
        self.chat
            .as_ref()
            .map(|chat| property_text(&chat.name, 1024))
            .or(self.data.title.as_deref())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| property_identifier(&self.id))
    }

    fn identity(&self, view: &Rows<'_>, p: &Palette, cx: &mut Context<Self>) -> Div {
        let data = &self.data;
        let chat = self.chat.as_ref();
        let provider = data.provider.or_else(|| chat.map(|c| c.provider));
        let provider_name = provider.map(|provider| match provider {
            crate::Provider::Claude => "Claude Code",
            crate::Provider::Codex => "Codex",
        });
        let account = data.account.as_deref().or_else(|| chat.map(|c| c.account.as_str())).map(property_identifier);
        let conversation = data.conversation.as_deref().or_else(|| chat.and_then(|c| c.session_id.as_deref())).map(property_identifier);
        let role = data.role.as_deref().or(chat.map(|_| "chat"));
        let launch_model =
            data.launch_model.clone().or_else(|| chat.and_then(|c| c.model.as_deref()).map(|value| custom_property_value("model", value)));
        let launch_effort = data
            .launch_effort
            .clone()
            .or_else(|| chat.map(|c| c.effort.as_str()).filter(|s| !s.is_empty()).map(|value| custom_property_value("effort", value)));
        let comparable = |value: &str| property_identifier(value) != "[redacted]";
        let differs = |(first, last): (&str, &str)| comparable(first) && comparable(last) && first != last;
        let model_pair = launch_model.as_deref().zip(data.answered_model.as_deref()).filter(|(_, last)| comparable(last));
        let effort_pair = launch_effort.as_deref().zip(data.answered_effort.as_deref());
        let changed = data.launch_model_comparable && (model_pair.is_some_and(differs) || effort_pair.is_some_and(differs));
        let shared_model = data.launch_model_comparable && model_pair.is_some_and(|(first, last)| first == last);
        let effort_unavailable = if provider == Some(crate::Provider::Claude) {
            "effort unavailable — Claude Code does not report it with the answer"
        } else {
            "effort unavailable — no reading for this answer"
        };
        let launch = match (launch_model.as_deref(), launch_effort.as_deref()) {
            (Some(model), effort) if !data.launch_model_comparable && comparable(model) => {
                Some(format!("{model} · resolved model unavailable{}", effort.map_or_else(String::new, |effort| format!("\n{effort}")),))
            }
            (Some(model), effort) if shared_model && effort != data.answered_effort.as_deref() => Some(format!(
                "{model}\nLaunch: {}\nLast answer: {}",
                effort.unwrap_or("effort unavailable — the CLI chose its own defaults"),
                data.answered_effort.as_deref().unwrap_or(effort_unavailable),
            )),
            (Some(model), Some(effort)) => Some(format!("{model} · {effort}")),
            (Some(model), None) if shared_model => Some(format!("{model} · {effort_unavailable}")),
            _ => launch_model.or(launch_effort),
        };
        let answered = data
            .answered_model
            .as_ref()
            .map(|model| format!("{model} · {}", data.answered_effort.as_deref().unwrap_or(effort_unavailable)));
        let model_badge = || changed.then(|| ui::badge(p, Some(p.attention), "Changed").into_any_element());
        let parent = data.parent.as_ref().map(|target| self.related("parent", target, view, p));
        let mut children = div().flex().flex_col().items_start().gap(u(2.)).min_w_0();
        let limit = if self.children_open { data.children.len() } else { 3 };
        for (index, child) in data.children.iter().take(limit).enumerate() {
            children = children.child(self.related(&format!("child-{index}"), child, view, p));
        }
        if data.children.len() > 3 {
            let label =
                if self.children_open { "Show fewer".into() } else { format!("{} more…", data.child_count.max(data.children.len()) - 3) };
            children = children.child(ui::link(
                "props-children",
                p,
                label,
                true,
                action(cx, |panel, _, _| panel.children_open = !panel.children_open),
            ));
        }
        if self.children_open && data.child_count > data.children.len() {
            children = children.child(format!("{} total · showing {}", data.child_count, data.children.len()));
        }
        let constraints = Button::new(
            "props-constraints",
            format!("{} Constraints from above ({})", if self.constraints_open { "▾" } else { "▸" }, data.constraints.len()),
        )
        .flat()
        .small()
        .on_click_rc(action(cx, |panel, _, _| panel.constraints_open = !panel.constraints_open))
        .render(p);
        let id = property_identifier(&self.id);
        let provider_gel = match provider {
            Some(crate::Provider::Claude) => ui::Gel::claude(p),
            Some(crate::Provider::Codex) => ui::Gel::codex(p),
            None => ui::Gel::neutral(p),
        };
        let provider_color = provider.map(|_| provider_gel.c2);
        let provider_dot = provider_color.map(|color| ui::dot(p, color, 8.).into_any_element());
        card(p, "Identity")
            .child(view.row("title", "Title", self.title(), None))
            .child(view.row("luna-id", "Luna ID", id, Some(self.copy_button("luna-id", id, p, cx))))
            .child(view.row(
                "conversation",
                "Conversation ID",
                unavailable(conversation, "the CLI has not reported its conversation ID"),
                conversation.map(|id| self.copy_button("conversation", id, p, cx)),
            ))
            .child(
                view.row_element(
                    "Provider",
                    div().flex().items_center().gap(u(5.)).children(provider_dot).child(
                        div().min_w_0().flex_1().child(view.value("provider", &unavailable(provider_name, "the session is unknown"))),
                    ),
                    None,
                ),
            )
            .child(view.row_element(
                "Account",
                match account {
                    Some(account) => view.pill("account", account, provider_gel),
                    None => div().child(view.value("account", "Unavailable — the session is unknown")),
                },
                account.map(|account| self.copy_button("account", account, p, cx)),
            ))
            .child(view.row(
                "model",
                if shared_model { "Model · both" } else { "Model at launch" },
                unavailable(launch.as_deref(), "the CLI chose its own defaults"),
                if shared_model { model_badge() } else { None },
            ))
            .when(!shared_model, |card| {
                card.child(view.row(
                    "answered",
                    "Last answered model",
                    unavailable(answered.as_deref(), "the transcript has no model reading"),
                    model_badge(),
                ))
            })
            .when_some(data.rerouted_model.as_deref(), |card, model| {
                card.child(view.row("rerouted", "Current turn", format!("Rerouted to {model}"), None))
            })
            .child(view.row_element(
                "Role",
                match role {
                    Some(role) => div().flex().child(ui::tag(p, role.to_owned())),
                    None => div().child(view.value("role", "Unavailable — the session is unknown")),
                },
                None,
            ))
            .child(match parent {
                Some(parent) => view.row_element("Parent", parent, None),
                None if role == Some("chat") => view.row("parent", "Parent", "None · started by you", None),
                None if role.is_some() => view.row("parent", "Parent", "None", None),
                None => view.row("parent", "Parent", "Unavailable — the session is unknown", None),
            })
            .child(if data.children.is_empty() {
                view.row(
                    "children",
                    "Children",
                    if data.role.is_some() { "None" } else { "Unavailable — the core has no lineage reading" },
                    None,
                )
            } else {
                view.row_element("Children", children, None)
            })
            .child(div().flex().child(constraints))
            .when(self.constraints_open, |card| {
                let content = div()
                    .w_full()
                    .children(data.constraints.iter().enumerate().map(|(i, value)| view.value(&format!("constraint-{i}"), value)));
                card.child(ui::well(p, content).h_auto())
            })
    }

    fn related(&self, key: &str, target: &RelatedSession, view: &Rows<'_>, p: &Palette) -> AnyElement {
        let id = target.id.clone();
        let owner = self.models.clone();
        let title = format!("{} · {id}", target.title);
        div()
            .flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(u(4.))
            .child(div().min_w_0().flex_1().child(view.value(key, &title)))
            .children(target.status.as_deref().map(|status| {
                let fill = ui::status_fill(p, Status::of(Some(status)));
                view.pill(&format!("{key}-status"), status, ui::Gel::of_fill(p, fill))
            }))
            .child(
                ui::link(
                    format!("props-{key}"),
                    p,
                    "Open",
                    id != "[redacted]",
                    Rc::new(move |window, cx| super::properties_from_pane(owner.clone(), &id, window, cx)),
                )
                .tip(self.tips, p, vec![format!("Properties for {}", target.title).into()]),
            )
            .into_any_element()
    }

    fn launch(&self, view: &Rows<'_>, p: &Palette, cx: &mut Context<Self>) -> Div {
        let data = &self.data;
        let folder = data.folder.as_deref().or(self.folder.as_deref()).map(|path| property_text(path, 4096));
        let checkout = data.checkout.as_ref();
        let branch = checkout.and_then(|c| c.branch.as_deref());
        let repo = checkout.map(|c| c.repository.as_str());
        let record = data.launch.as_ref();
        let version = record.and_then(|r| r.version.as_deref());
        let folder_buttons = folder.map(|path| {
            let path_for_open = path.to_owned();
            div()
                .flex()
                .gap(u(4.))
                .child(
                    Button::new("props-open-folder", "Open")
                        .small()
                        .enabled(path != "[redacted]")
                        .on_click_rc(action(cx, move |panel, _, cx| panel.reveal_folder(path_for_open.clone(), cx)))
                        .render(p),
                )
                .child(self.copy_button("folder", path, p, cx))
                .into_any_element()
        });
        let mut section = card(p, "Launch")
            .child(view.path_row("folder", "Folder", &unavailable(folder, "Luna has no folder for this ID"), folder_buttons))
            .child(view.path_row(
                "repository",
                "Repository",
                &unavailable(repo, "no Git checkout was verified"),
                checkout.filter(|checkout| checkout.linked).map(|_| ui::badge(p, Some(p.ok), "Linked worktree").into_any_element()),
            ))
            .child(view.row(
                "branch",
                "Branch",
                unavailable(branch, "Git HEAD could not be read"),
                branch.map(|branch| self.copy_button("branch", branch, p, cx)),
            ))
            .child(view.row("cli-version", "CLI version", unavailable(version, "this core has no launch record"), None))
            .child(view.row(
                "permission",
                "Permissions",
                unavailable(data.permission.as_deref(), "the CLI did not report its effective mode"),
                None,
            ));
        if let Some(record) = record {
            section = section.child(
                div().flex().child(
                    Button::new("props-command", if self.command_open { "▾ Command line (redacted)" } else { "▸ Command line (redacted)" })
                        .flat()
                        .small()
                        .on_click_rc(action(cx, |panel, _, _| panel.command_open = !panel.command_open))
                        .render(p),
                ),
            );
            if self.command_open {
                let command = view.row("command", "Command", &record.command, Some(self.copy_button("command", &record.command, p, cx)));
                section = section.child(ui::well(p, command.w_full()).h_auto());
            }
            section = section.child(ui::section(p, "What Luna applied")).child(
                div()
                    .flex()
                    .px(u(4.))
                    .text_color(p.text_dim)
                    .font_weight(FontWeight::BOLD)
                    .children(["Key", "Value", "Why"].map(|label| div().flex_1().child(label))),
            );
            for (group, heading) in [
                (AppliedGroup::Runtime, "Flags and environment"),
                (AppliedGroup::Mcp, "Hooks and MCP"),
                (AppliedGroup::Library, "Library"),
                (AppliedGroup::Workaround, "Workarounds"),
            ] {
                let mut entries = record.applied.iter().enumerate().filter(|(_, s)| s.group == group).peekable();
                if entries.peek().is_none() {
                    continue;
                }
                section = section.child(div().px(u(8.)).text_color(p.text_dim).font_weight(FontWeight::BOLD).child(heading));
                for (i, setting) in entries {
                    section = section.child(view.ledger(i, &setting.key, &setting.value, &setting.why));
                }
            }
        } else {
            section = section
                .child(view.row("command", "Command line", "Unavailable — this core has no launch record", None))
                .child(view.row("applied", "What Luna applied", "Unavailable — this core has no launch record", None));
        }
        section
    }

    fn state(&self, view: &Rows<'_>, p: &Palette, cx: &mut Context<Self>) -> Div {
        let data = &self.data;
        let last = data
            .turn_started_at
            .as_deref()
            .and_then(local_reset)
            .map(|time| format!("Current turn started at {time}"))
            .or_else(|| data.last_activity.as_deref().and_then(local_reset));
        let started = data.started_ms.and_then(|ms| i64::try_from(ms).ok()).and_then(local_time);
        let turns = data.turns.map(|count| count.to_string());
        let pid = data.pid.map(|pid| pid.to_string());
        let context = data.context.as_ref().map(|c| format!("{}% · {} of {} tokens · {}", c.pct, c.tokens, c.window, c.basis));
        let meter = data.context.as_ref().map(|c| {
            let fill = if c.pct >= 90 {
                p.error
            } else if c.pct >= 70 {
                p.attention
            } else {
                p.ok
            };
            div().w(u(75.)).flex().child(ui::meter(p, Some(c.pct as f32 / 100.), fill)).into_any_element()
        });
        let status = data.status.as_deref();
        let chip = status.map(|raw| {
            let status = if raw == "question" { Status::Waiting } else { Status::of(Some(raw)) };
            ui::status_chip(p, status).into_any_element()
        });
        let transcript_actions = data.transcript.as_deref().map(|path| {
            let open = Path::new(path).is_absolute().then(|| {
                let path = path.to_owned();
                ui::link(
                    "props-open-transcript",
                    p,
                    "Open in viewer",
                    true,
                    action(cx, move |panel, window, cx| panel.open_transcript(path.clone(), window, cx)),
                )
            });
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(u(2.))
                .children(open)
                .child(self.copy_button("transcript", path, p, cx))
                .into_any_element()
        });
        card(p, "State")
            .child(view.row("status", "Status", unavailable(status, "the core has no session reading"), chip))
            .child(view.row("started", "Started", unavailable(started.as_deref(), "the start time was not recorded"), None))
            .child(view.row("last-turn", "Last activity", unavailable(last.as_deref(), "the CLI has no activity reading"), None))
            .child(view.row("turns", "Turns ended", unavailable(turns.as_deref(), "Luna has no turn record"), None))
            .child(view.row(
                "pid",
                "PID",
                unavailable(pid.as_deref(), "the core has no live process for this session"),
                pid.as_ref().map(|pid| self.copy_button("pid", pid, p, cx)),
            ))
            .child(view.row("context", "Context use", unavailable(context.as_deref(), "the CLI has no token sample"), meter))
            .child(view.path_row(
                "transcript",
                "Transcript",
                &unavailable(data.transcript.as_deref(), "the CLI has not provided a transcript path"),
                transcript_actions,
            ))
    }

    fn mcp(&self, view: &Rows<'_>, p: &Palette, cx: &mut Context<Self>) -> Div {
        let tools = self.data.tools.or_else(|| self.chat.as_ref().map(|chat| chat.tools));
        let last = self.data.tools_seen_ms.and_then(|ms| i64::try_from(ms).ok()).and_then(local_time);
        let status = match (tools, last.as_deref()) {
            (Some(true), Some(time)) => format!("Last authenticated request at {time}"),
            (Some(true), None) => "Configured · no request seen yet".into(),
            (Some(false), _) => "Off".into(),
            _ => "Unavailable — Luna has no configuration for this session".into(),
        };
        let dot = tools.map(|configured| {
            ui::dot(
                p,
                if last.is_some() {
                    p.ok
                } else if configured {
                    p.attention
                } else {
                    p.text_dim
                },
                8.,
            )
        });
        let row =
            div().flex().gap(u(5.)).items_center().children(dot).child(div().min_w_0().flex_1().child(view.value("luna-tools", &status)));
        let mut section = card(p, "MCP").child(view.row_element("Luna tools", row, None));
        match self.data.servers.as_deref() {
            Some([]) => section.child(view.row("other-servers", "Other servers", "The CLI reported no other servers at startup", None)),
            Some(servers) => {
                section = section.child(ui::section(p, "Other reported servers"));
                for (i, server) in servers.iter().enumerate() {
                    let count = server.tool_count.map_or_else(|| "tool count unavailable".into(), |count| format!("{count} tools"));
                    let fill = match server.status.as_str() {
                        "Connected" => p.ok,
                        "Failed" => p.error,
                        "Needs sign-in" => p.attention,
                        _ => p.surface,
                    };
                    let content = div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .child(if fill == p.surface {
                            div().w_full().child(view.value(&format!("server-status-{i}"), &server.status))
                        } else {
                            view.pill(&format!("server-status-{i}"), &server.status, ui::Gel::of_fill(p, fill))
                        })
                        .child(div().w_full().child(view.value(&format!("server-count-{i}"), &count)))
                        .children(
                            server.reason.as_ref().map(|reason| div().w_full().child(view.value(&format!("server-reason-{i}"), reason))),
                        );
                    section = section.child(view.row_element(&server.name, content, None));
                }
                section
            }
            None if self.chat.is_some() => {
                let codex = self.data.provider.or_else(|| self.chat.as_ref().map(|c| c.provider)) == Some(crate::Provider::Codex);
                let command = if codex { "/mcp verbose" } else { "/mcp" };
                section.child(view.row(
                    "other-servers",
                    "Other servers",
                    format!("Use {command} in the chat to see the CLI’s servers"),
                    Some(self.copy_button("mcp", command, p, cx)),
                ))
            }
            None => {
                section.child(view.row("other-servers", "Other servers", "Unavailable — this core has no provider startup report", None))
            }
        }
    }

    fn library(&self, view: &Rows<'_>, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut section = card(p, "Library");
        if let Some(launch) = &self.data.launch {
            if !launch.library.iter().any(|entry| entry.kind == LibraryReceiptKind::Account) {
                section = section.child(view.row(
                    "account-file",
                    "Account file",
                    "Unavailable — no Library source was verified. Hand-edited files have no Library entry.",
                    None,
                ));
            }
            for (i, item) in launch.library.iter().enumerate() {
                use LibraryReceiptKind::*;
                let label = match item.kind {
                    Account => "Account file",
                    Role => "Role text",
                    Addition => "Role addition",
                    Constraints => "Constraints",
                    Skill => "Skill received",
                    HiddenSkill => "Skill hidden",
                };
                let selection = item.entry.clone().map(|entry| match entry {
                    LibraryReceiptEntry::Instructions(name) => Sel::Instructions(name),
                    LibraryReceiptEntry::System(name) => Sel::System(name),
                    LibraryReceiptEntry::Skill(name) => Sel::Skill(name),
                });
                let mut value = item.name.clone();
                if let Some(reason) = &item.reason {
                    value.push('\n');
                    value.push_str(reason);
                }
                let action_id = format!("props-library-entry-{i}");
                let button = if item.kind == Constraints {
                    Some(
                        ui::link(
                            action_id,
                            p,
                            "Show",
                            true,
                            action(cx, |panel, _, cx| {
                                panel.constraints_open = true;
                                panel.go_to(0, cx);
                            }),
                        )
                        .into_any_element(),
                    )
                } else if self.scope.session_paths().is_guest() {
                    // A guest receipt cannot address the Library on This PC.
                    None
                } else {
                    selection.map(|sel| {
                        let scope = self.scope.clone();
                        let open: ui::OnClick = Rc::new(move |window, cx| {
                            if scope.ensure_current().is_ok() {
                                super::select_library_entry(sel.clone(), window, cx);
                            }
                        });
                        ui::link(action_id, p, "Open", true, open).into_any_element()
                    })
                };
                section = section.child(view.row(&format!("library-{i}"), label, value, button));
            }
        } else {
            section = section.child(view.row("library", "Launch receipt", "Unavailable — this core has no launch record", None));
        }
        section.child(
            div().flex().child(
                Button::new("props-open-library", "Open Library")
                    .small()
                    .on_click(|window, cx| super::open(Panel::Library, window, cx))
                    .render(p),
            ),
        )
    }

    fn copy_button(&self, id: &str, value: &str, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let copied = self.copied.as_deref() == Some(id);
        let key = id.to_owned();
        let text = value.to_owned();
        Button::new(
            format!("props-copy-{id}"),
            div().text_color(if copied { p.ok } else { p.text_dim }).child(if copied { "✓" } else { "⧉" }),
        )
        .small()
        .flat()
        .w(u(23.))
        .on_click_rc(action(cx, move |panel, _, cx| panel.copy(key.clone(), text.clone(), cx)))
        .render(p)
        .tip(self.tips, p, vec![if copied { "Copied".into() } else { "Copy value".into() }])
        .into_any_element()
    }
}

impl Render for PropertiesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.models.shell.read(cx).palette();
        self.tips = ui::tips_on(window);
        let title: SharedString = format!("Properties · {}", self.title()).into();
        let heading = div().id("props-title").truncate().font_weight(FontWeight::BOLD).tip(self.tips, &p, vec![title.clone()]).child(title);
        let layer = self.layer.clone();
        let close = Rc::new(move |_: &mut Window, cx: &mut App| {
            let _ = layer.update(cx, |layer, cx| layer.close(cx));
        });
        let nav = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(u(128.))
            .py(u(4.))
            .bg(p.ground)
            .rounded(u(ui::R_CARD))
            .shadow(ui::sunk_deep(&p))
            .child(div().px(u(9.)).py(u(4.)).text_color(p.text_dim).child("Jump to"))
            .children(SECTIONS.iter().enumerate().map(|(i, section)| {
                let id = format!("props-nav-{i}");
                ui::list::label_row(&p, self.section == i, *section)
                    .id(SharedString::from(id.clone()))
                    .selector(move || id.clone())
                    .on_click(cx.listener(move |panel, _, _, cx| panel.go_to(i, cx)))
            }));
        let rows =
            Rows { p: &p, namespace: format!("{}-{}", cx.entity_id(), self.reading), tips: self.tips, paths: self.scope.session_paths() };
        let sections = [
            self.identity(&rows, &p, cx),
            self.launch(&rows, &p, cx),
            self.state(&rows, &p, cx),
            self.mcp(&rows, &p, cx),
            self.library(&rows, &p, cx),
        ];
        let scroll = self.scroll.clone();
        let panel = cx.weak_entity();
        let shown = self.section;
        let track = canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                let top = (0..SECTIONS.len())
                    .rfind(|&index| {
                        scroll.bounds_for_item(index).is_some_and(|b| b.top() + scroll.offset().y <= scroll.bounds().top() + u(14.))
                    })
                    .unwrap_or(0);
                let end = scroll.max_offset().y > u(0.) && scroll.offset().y.abs() >= scroll.max_offset().y - u(1.);
                let section = if end { SECTIONS.len() - 1 } else { top };
                if section != shown {
                    let panel = panel.clone();
                    window.defer(cx, move |_, cx| {
                        let _ = panel.update(cx, |panel, cx| {
                            panel.section = section;
                            cx.notify();
                        });
                    });
                }
            },
        )
        .absolute()
        .size_0();
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children(self.notice.map(|notice| ui::note(&p, notice).px(u(8.))))
            .children(self.reading.then(|| ui::note(&p, "Reading session details…").px(u(8.))))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(u(10.))
                    .p(u(8.))
                    .child(nav)
                    .child(
                        ui::scroll(
                            "props-scroll",
                            &p,
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .p(u(4.))
                                .gap(u(8.))
                                .children(sections)
                                .child(div().flex_none().h(u(380.))),
                        )
                        .tracked(&self.scroll),
                    )
                    .child(track),
            );
        ui::frame_title(&p, "session-properties", heading, u(1000.), close, body).h(u(720.))
    }
}

fn action(
    cx: &Context<PropertiesPanel>,
    run: impl Fn(&mut PropertiesPanel, &mut Window, &mut Context<PropertiesPanel>) + 'static,
) -> ui::OnClick {
    let panel = cx.weak_entity();
    Rc::new(move |window, cx| {
        let _ = panel.update(cx, |panel, cx| {
            run(panel, window, cx);
            cx.notify();
        });
    })
}

fn card(p: &Palette, section: &str) -> Div {
    ui::card(p).gap(u(1.)).min_w_0().child(div().px(u(8.)).font_weight(FontWeight::BOLD).text_size(u(15.)).child(section.to_owned()))
}

fn unavailable(value: Option<&str>, why: &str) -> String {
    value.filter(|value| !value.is_empty()).map_or_else(|| format!("Unavailable — {why}"), str::to_owned)
}

struct Rows<'a> {
    p: &'a Palette,
    namespace: String,
    tips: bool,
    paths: crate::SessionPaths,
}

impl Rows<'_> {
    fn path_row(&self, key: &str, label: &str, path: &str, action: Option<AnyElement>) -> Div {
        if self.paths.is_guest() && path.starts_with('/') {
            let value = div()
                .text_sm()
                .child(self.paths.display(path).into_owned())
                .id(SharedString::from(format!("props-path-{key}")))
                .tip(self.tips, self.p, vec![self.paths.full_display(path).into_owned().into()]);
            self.row_element(label, value, action)
        } else {
            self.row(key, label, path, action)
        }
    }

    fn row(&self, key: &str, label: &str, value: impl AsRef<str>, action: Option<AnyElement>) -> Div {
        self.row_element(label, self.reading(key, value.as_ref()), action)
    }

    fn row_element(&self, label: &str, value: impl IntoElement, action: Option<AnyElement>) -> Div {
        let (p, raise, lit) = (self.p, self.p.raise, self.p.text_dim);
        div().flex().flex_col().child(ui::fade(p)).child(
            div()
                .flex()
                .items_start()
                .gap(u(6.))
                .px(u(4.))
                .py(u(1.))
                .min_w_0()
                .group("props-row")
                .hover(move |d| d.bg(raise))
                .child(
                    div()
                        .id(SharedString::from(format!("props-label-{label}")))
                        .group_hover("props-row", move |s| s.text_color(lit))
                        .w(u(139.))
                        .flex_none()
                        .text_color(p.muted())
                        .truncate()
                        .tip(self.tips, p, vec![label.to_owned().into()])
                        .child(label.to_owned()),
                )
                .child(div().flex_1().min_w_0().child(value))
                .children(action),
        )
    }

    fn ledger(&self, index: usize, key: &str, value: &str, why: &str) -> Div {
        let columns = [("key", key), ("value", value), ("why", why)];
        div().flex().flex_col().child(ui::fade(self.p)).child(div().flex().min_w_0().children(
            columns.map(|(column, value)| div().flex_1().min_w_0().child(self.reading(&format!("applied-{index}-{column}"), value))),
        ))
    }

    fn value(&self, key: &str, value: &str) -> PropertyValue {
        PropertyValue { key: format!("props-value-{}-{key}", self.namespace).into(), value: value.to_owned() }
    }

    fn reading(&self, key: &str, value: &str) -> AnyElement {
        let shown = self.paths.display_message(value);
        let reading = self.value(key, &shown);
        if shown == value {
            reading.into_any_element()
        } else {
            div()
                .child(reading)
                .id(SharedString::from(format!("props-reading-{key}")))
                .tip(self.tips, self.p, vec![self.paths.full_display(value).into_owned().into()])
                .into_any_element()
        }
    }

    fn pill(&self, key: &str, value: &str, gel: ui::Gel) -> Div {
        let (id, value) = (format!("props-pill-{key}"), ui::text::visible(value));
        let words = div().min_w_0().truncate().child(value.clone());
        let pill = ui::capsule_gel(gel, false, words)
            .flex_shrink(1.)
            .min_w_0()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id)
            .tip(self.tips, self.p, vec![value.into()]);
        div().flex().min_w_0().child(pill)
    }
}

#[derive(IntoElement)]
struct PropertyValue {
    key: SharedString,
    value: String,
}

impl RenderOnce for PropertyValue {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // A read-only, wrapping input makes even paths and untrusted provider
        // text selectable. It paints text and never interprets it as markup.
        let state = window.use_keyed_state(self.key, cx, |window, cx| {
            TextareaState::new(window, cx).soft_wrap(true).auto_grow(1, 200).default_value(self.value)
        });
        // A field takes the theme's text color unless it is given one; a value
        // keeps the color of what it stands in.
        let color = window.text_style().color;
        Textarea::new(&state)
            .readonly(true)
            .appearance(false)
            .bordered(false)
            .xsmall()
            .w_full()
            .text_color(color)
            .text_size(u(12.))
            .line_height(u(16.))
    }
}

#[cfg(test)]
mod tests {
    use super::unavailable;

    #[test]
    fn an_unreported_value_explains_why_and_an_observed_value_wins() {
        assert_eq!(unavailable(None, "there is no token sample"), "Unavailable — there is no token sample");
        assert_eq!(unavailable(Some("0%"), "there is no token sample"), "0%");
    }
}

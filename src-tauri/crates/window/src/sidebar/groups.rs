//! A group always owns the same catalog, including while its link is down.
use super::*;
use crate::{
    host::Attachment,
    panels::{ask, cmd},
    settings::Environments,
};
use serde_json::json;

pub(super) const OFFLINE: &str = "This action needs a connection to this target.";

pub(super) fn connected(models: &Models, cx: &App) -> bool {
    models.host.attachment_current() && models.core.read(cx).link().state == LinkState::Up
}

pub(super) fn key(target: &Target, suffix: String) -> String {
    match target {
        Target::ThisPc => suffix,
        Target::Docker(id) => format!("env-{}-{suffix}", id.as_str()),
    }
}

pub(super) struct Group {
    pub name: String,
    pub target: Target,
    pub models: Models,
    pub folders: Vec<(Folder, Vec<Chat>)>,
    pub numbers: Vec<String>,
    pub folded: bool,
    focused: bool,
}

impl Group {
    pub(super) fn all(board: usize, cx: &App) -> Vec<Self> {
        let focused = crate::focused_models(cx);
        cx.global::<crate::Targets>()
            .0
            .iter()
            .map(|(name, models)| {
                let state = &models.workspace.read(cx).state;
                let focused = focused.as_ref().is_some_and(|m| m.workspace == models.workspace);
                Group {
                    name: name.clone(),
                    target: models.host.binding().target,
                    models: models.clone(),
                    folders: state
                        .folders_of_board(board)
                        .into_iter()
                        .map(|(f, chats)| (f.clone(), chats.into_iter().cloned().collect()))
                        .collect(),
                    numbers: if focused { state.numbered(board) } else { Vec::new() },
                    folded: state.sidebar.folded,
                    focused,
                }
            })
            .collect()
    }
}

pub(super) enum Start {
    Pending,
    Failed(String),
}

impl Sidebar {
    /// Ask This PC for a fresh fingerprint, with the same status, revision
    /// and workspace write fence as Settings. No implicit start on focus.
    fn start(&mut self, guest: Models, cx: &mut Context<Self>) {
        let target = guest.host.binding().target;
        let Target::Docker(id) = target.clone() else { return };
        if !guest.host.attachment_current()
            || guest.core.read(cx).link().state != LinkState::Stopped
            || guest.workspace.read(cx).frozen()
            || self.workspace().read(cx).frozen()
            || matches!(self.starts.get(&target), Some(Start::Pending))
        {
            return;
        }
        let coordinator = Attachment::capture(&self.models.host);
        if coordinator.target() != &Target::ThisPc {
            return;
        }
        self.starts.insert(target.clone(), Start::Pending);
        cx.notify();
        let (ready, saved) = futures::channel::oneshot::channel();
        guest.workspace.update(cx, |w, cx| {
            w.save_for_maintenance(
                move |result, _| {
                    let _ = ready.send(result);
                },
                cx,
            )
        });
        cx.spawn(async move |this, cx| {
            let result: Result<(), String> = async {
                saved.await.map_err(|_| "The workspace closed.")??;
                let rows = ask::<Environments>(&coordinator, cmd::ENVIRONMENT_LIST, json!({"checkStatus":true})).await?;
                if let Some(why) = rows.registry_error {
                    return Err(why);
                }
                let args = rows
                    .environments
                    .iter()
                    .find(|r| r.id == id.as_str())
                    .and_then(|row| row.lifecycle(rows.revision, cmd::ENVIRONMENT_START))
                    .filter(|_| guest.host.attachment_current() && rows.available)
                    .ok_or("The environment changed. Check Settings.")?;
                ask::<Environments>(&coordinator, cmd::ENVIRONMENT_START, args).await?;
                Ok(())
            }
            .await;
            if guest.host.attachment_current() {
                guest.workspace.update(cx, |w, cx| w.thaw(cx));
            }
            let _ = this.update(cx, |s, cx| {
                s.starts.remove(&target);
                if let Err(why) = result {
                    s.starts.insert(target, Start::Failed(why));
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn group_header(&self, p: &Palette, group: &Group, cx: &mut Context<Self>) -> AnyElement {
        let target = &group.target;
        let models = &group.models;
        let link = models.core.read(cx).link();
        let pending = matches!(self.starts.get(target), Some(Start::Pending));
        let status = if pending { "Starting…" } else { crate::link_label(models, cx) };
        let reason = match self.starts.get(target) {
            Some(Start::Failed(why)) => Some(format!("Start failed. {why}")),
            _ if !pending && !matches!(link.state, LinkState::Up | LinkState::Stopped | LinkState::Starting) => link.error.clone(),
            _ => None,
        };
        let warning = if connected(models, cx) { models.status.read(cx).limit_warning() } else { None };
        let ws = models.workspace.clone();
        let fold = key(target, "group-fold".into());
        let title = key(target, "group-title".into());
        let owner = models.clone();
        let can_start = connected(&self.models, cx) && !ws.read(cx).frozen() && !self.workspace().read(cx).frozen();
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(4.))
            .h(u(26.))
            .px(u(4.))
            .bg(if group.focused { p.raise } else { p.well })
            .rounded(u(4.))
            .child(
                div()
                    .id(SharedString::from(fold.clone()))
                    .selector(move || fold)
                    .cursor_pointer()
                    .flex_none()
                    .px(u(4.))
                    .child(if group.folded { "▸" } else { "▾" })
                    .on_click(move |_, _, cx| {
                        ws.update(cx, |w, cx| {
                            if !w.frozen() && w.loaded_yet() {
                                w.state.sidebar.folded = !w.state.sidebar.folded;
                                w.changed(cx);
                            }
                        })
                    }),
            )
            .child(
                div()
                    .id(SharedString::from(title.clone()))
                    .selector(move || title)
                    .cursor_pointer()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::BOLD)
                    .tip(self.tips, p, vec![group.name.clone().into()])
                    .on_click(move |_, window, cx| crate::focus_target(owner.clone(), None, window, cx))
                    .child(group.name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(u(11.))
                    .text_color(if connected(models, cx) { p.text_dim } else { p.text })
                    .child(if link.state == LinkState::Mismatch { "Refresh required" } else { status }),
            )
            .when(!pending && link.state == LinkState::Stopped && matches!(target, Target::Docker(_)), |d| {
                let owner = models.clone();
                let id = key(target, "group-start".into());
                let sidebar = cx.weak_entity();
                d.child(
                    Button::new(id, "Start")
                        .small()
                        .enabled(can_start)
                        .on_click(move |_, cx| {
                            let _ = sidebar.update(cx, |s, cx| s.start(owner.clone(), cx));
                        })
                        .render(p)
                        .tip(
                            self.tips,
                            p,
                            vec![if can_start { "Start this environment" } else { "Wait for This PC and maintenance to finish." }.into()],
                        ),
                )
            });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .mx(u(2.))
            // The scroll extent starts at the first child's bounds. Keep
            // the header gap inside those bounds so the last row fits.
            .pt(u(4.))
            .child(head)
            .children(warning.map(|text| div().px(u(5.)).py(u(2.)).text_size(u(12.)).bg(p.attention).text_color(p.on_status).child(text)))
            .children(reason.map(|text| div().px(u(5.)).py(u(2.)).text_size(u(12.)).text_color(p.text_dim).child(text)))
            .into_any_element()
    }
}

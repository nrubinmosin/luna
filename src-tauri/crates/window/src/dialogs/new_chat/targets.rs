//! A target change replaces the entire draft, including subscriptions,
//! pickers and async reply destinations. A round trip A → B → A still
//! creates three different entities.
use super::*;
use crate::dialogs::Dialog;
use crate::kit::Tipped;
use crate::workspace::EnvironmentStart;
use crate::{dto::LinkState, identity::Target};
use gpui::App;

pub(crate) fn initial_target(explicit_folder: bool, cx: &App) -> Option<Models> {
    let native = crate::target_models(&Target::ThisPc, cx)?;
    let state = &native.workspace.read(cx).state;
    // A group header can explicitly focus a vacant pane for its first chat.
    if explicit_folder || state.focus_target().is_some() {
        return crate::focused_models(cx);
    }
    let last = state.new_chat.last_environment.clone().map(Target::Docker);
    Some(last.and_then(|t| crate::target_models(&t, cx)).unwrap_or(native))
}

#[derive(PartialEq, Debug)]
pub(super) enum Stage {
    Offline,
    Ready,
    Retired,
}

impl Stage {
    pub(super) fn of(models: &Models, cx: &App) -> Self {
        if models.host.attachment_current()
            && models.core.read(cx).link().state == LinkState::Up
            && models.core.read(cx).expected_shutdown.is_none()
            && !models.workspace.read(cx).environment_start.pending()
        {
            Self::Ready
        } else {
            Self::Offline
        }
    }
}

impl NewChat {
    pub(super) fn connected(&self, cx: &App) -> bool {
        crate::target_models(self.origin.target(), cx)
            .is_some_and(|m| m.workspace == self.models.workspace && Stage::of(&m, cx) == Stage::Ready)
    }

    // Only the open dialog, or the one a helper's request is over, can hand
    // over to a fresh draft. This also keeps
    // delayed callbacks from reopening a closed dialog or replacing a newer one.
    fn replace(&mut self, models: Models, cx: &mut Context<Self>) -> Option<Entity<Self>> {
        let old = cx.entity_id();
        let also = if models.workspace == self.models.workspace { self.reconnect_folder() } else { None };
        let layer = self.layer.clone();
        let next = layer
            .update(cx, |l, cx| {
                let mut fresh = None;
                let next = |cx: &mut Context<DialogLayer>| {
                    let next = cx.new(|cx| Self::new(models, layer.clone(), also, cx));
                    Dialog::NewChat(fresh.insert(next).clone())
                };
                l.hand_over(old, next, cx);
                fresh
            })
            .ok()
            .flatten()?;
        self.stage = Stage::Retired;
        self.browser = None;
        self._subs.clear();
        Some(next)
    }

    pub(super) fn target_changed(&mut self, cx: &mut Context<Self>) {
        if !self.creating && self.stage != Stage::Retired {
            if crate::target_name(self.origin.target(), cx).is_none() {
                self.stage = Stage::Offline;
                cx.notify();
                return;
            }
            let ready = self.connected(cx);
            if (self.stage == Stage::Ready) != ready || (ready && self.origin.ensure_current().is_err()) {
                self.replace(self.models.clone(), cx);
            }
        }
        cx.notify();
    }

    pub(in crate::dialogs) fn choose_target(&mut self, models: Models, window: &mut Window, cx: &mut Context<Self>) {
        let same = self.models.workspace == models.workspace;
        if self.creating
            || self.stage == Stage::Retired
            || (same
                && (models.workspace.read(cx).environment_start.pending()
                    || (self.stage == Stage::Ready && self.origin.ensure_current().is_ok())))
        {
            return;
        }
        let stopped = models.core.read(cx).link().state == LinkState::Stopped && matches!(models.host.binding().target, Target::Docker(_));
        let Some(next) = self.replace(models.clone(), cx) else { return };
        if let Some(layer) = self.layer.upgrade() {
            let focus = layer.read(cx).focus.clone();
            focus.focus(window, cx);
        }
        if !stopped || models.workspace.read(cx).environment_start.pending() {
            return;
        }
        let owner = self.layer.clone();
        let new = next.downgrade();
        let wanted = move |cx: &App| owner.upgrade().zip(new.upgrade()).is_some_and(|(l, new)| l.read(cx).keeps(new.entity_id()));
        crate::settings::start_environment(models, cx, wanted);
    }

    pub(super) fn targets(&self, p: &Palette, tips: bool, cx: &Context<Self>) -> Option<Div> {
        let targets = &cx.global::<crate::Targets>().0;
        if targets.len() == 1 && self.origin.target() == &Target::ThisPc {
            return None;
        }
        let mut row =
            div().flex().flex_none().flex_wrap().items_center().gap(u(6.)).child(div().font_weight(gpui::FontWeight::BOLD).child("Target"));
        for (i, (name, models)) in targets.iter().enumerate() {
            let selected = models.workspace == self.models.workspace;
            let pending = models.workspace.read(cx).environment_start.pending();
            let core = models.core.read(cx);
            let link = core.link().state;
            let enabled = !self.creating && !(selected && pending);
            // A button that is off is gray as it is.
            let dim = link != LinkState::Up && enabled;
            let label = div()
                .flex()
                .items_center()
                .gap(u(6.))
                .child(div().max_w(u(260.)).truncate().opacity(if dim { 0.6 } else { 1. }).child(name.clone()))
                .children(if let Some(status) = core.expected_shutdown {
                    Some(status)
                } else if pending {
                    Some("Starting…")
                } else if link == LinkState::Stopped {
                    Some("Start")
                } else if link != LinkState::Up {
                    Some(crate::link_label(models, cx))
                } else {
                    None
                });
            let pick = models.clone();
            row = row.child(
                ui::Button::new(format!("newchat-target-{i}"), label)
                    .on(selected)
                    .enabled(enabled)
                    .on_click_rc(self.act(cx, move |v, window, cx| {
                        // A button shown for a live target never doubles as Start.
                        if pick.core.read(cx).link().state == link {
                            v.choose_target(pick.clone(), window, cx);
                        }
                    }))
                    .render(p)
                    .tip(tips, p, vec![name.clone().into()]),
            );
        }
        Some(row)
    }

    pub(super) fn progress(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let Some(name) = crate::target_name(self.origin.target(), cx) else {
            return ui::alert(p, Tone::Trouble, "This environment was removed. Choose another target.");
        };
        let core = self.models.core.read(cx);
        let link = core.link();
        if let Some(status) = core.expected_shutdown {
            return ui::note(p, format!("{name} · {status}"));
        }
        let status = match &self.models.workspace.read(cx).environment_start {
            EnvironmentStart::Starting => format!("Starting {name}…"),
            EnvironmentStart::Attaching { .. } => format!("Connecting to {name}…"),
            EnvironmentStart::Failed(why) if link.state != LinkState::Starting => {
                return ui::alert(
                    p,
                    Tone::Trouble,
                    format!("Could not open {name}. {why} No chat was created. Choose a target to try again."),
                );
            }
            _ if link.state == LinkState::Stopped => return ui::note(p, format!("{name} is stopped. Choose Start to connect.")),
            _ => return ui::note(p, self.connection_hint(name, cx)),
        };
        ui::alert(p, Tone::Working, format!("{status} Cancel to leave without creating a chat. The environment may finish starting."))
    }

    pub(in crate::dialogs) fn connection_hint(&self, name: &str, cx: &App) -> String {
        let link = self.models.core.read(cx).link();
        let status = crate::link_label(&self.models, cx);
        if let Some(error) = &link.error {
            return format!("{name} · {status} — {error}");
        }
        if cx.global::<crate::Targets>().0.len() == 1 {
            return format!("Waiting for {name} to connect…");
        }
        format!("{name} · {status} — wait for a connection or choose another target.")
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(in crate::dialogs) fn target_description(&self, cx: &App) -> String {
        let name = crate::target_name(self.origin.target(), cx).unwrap_or("Removed");
        match &self.models.workspace.read(cx).environment_start {
            EnvironmentStart::Starting => format!("{name} Starting"),
            EnvironmentStart::Attaching { .. } => format!("{name} Attaching"),
            EnvironmentStart::Failed(why) => format!("{name} Failed {why}"),
            EnvironmentStart::Idle => format!("{name} {:?}", self.stage),
        }
    }
}

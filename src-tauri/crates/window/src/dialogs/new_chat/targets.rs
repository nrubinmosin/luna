//! A target change replaces the entire draft, including subscriptions,
//! pickers and async reply destinations. A round trip A → B → A still
//! creates three different entities.
use super::*;
use crate::dialogs::Dialog;
#[cfg(any(test, luna_test, feature = "shots"))]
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

    // Only the open dialog, one a helper's request is over or a panel is up
    // in the place of, can hand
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

    /// Another place. One that is stopped stays so: its page offers Start
    /// (`start_place`).
    pub(in crate::dialogs) fn choose_target(&mut self, models: Models, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            cx.notify();
        }
        let same = self.models.workspace == models.workspace;
        if self.creating
            || self.stage == Stage::Retired
            || (same
                && (models.workspace.read(cx).environment_start.pending()
                    || (self.stage == Stage::Ready && self.origin.ensure_current().is_ok())))
        {
            return;
        }
        let by_key = self.keys.by_key;
        let Some(next) = self.replace(models, cx) else { return };
        if let Some(layer) = self.layer.upgrade() {
            let focus = layer.read(cx).focus.clone();
            focus.focus(window, cx);
        }
        // The keyboard stays with the places, which the fresh page draws anew.
        if by_key {
            next.update(cx, |v, cx| v.keep_keyboard(window, cx));
        }
    }

    /// Start: the stopped environment this page is for.
    pub(in crate::dialogs) fn start_place(&mut self, cx: &mut Context<Self>) {
        if self.creating || self.stage == Stage::Retired {
            return;
        }
        let (owner, me) = (self.layer.clone(), cx.weak_entity());
        let wanted = move |cx: &App| owner.upgrade().zip(me.upgrade()).is_some_and(|(l, me)| l.read(cx).keeps(me.entity_id()));
        crate::environments::start_environment(self.models.clone(), cx, wanted);
        cx.notify();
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
        format!("{name} · {status} — wait for a connection or choose another place.")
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

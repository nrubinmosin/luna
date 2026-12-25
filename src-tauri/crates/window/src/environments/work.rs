//! The host workspace observes accepted work even when no panel is up.
use super::{CREATE, CoordinatorWork, Doing, EnvironmentSettled, EnvironmentWork, held_by_work};
use crate::{
    host::Attachment,
    models::{CoreLink, Models, NewEpoch},
    panels::{self, ask, cmd},
    workspace::Workspace,
};
use gpui::{App, WeakEntity};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

#[derive(Default)]
pub(crate) struct EnvironmentOutcomes {
    incarnation: Option<String>,
    seen: HashMap<String, (u64, Option<u64>)>,
    /// The making that failed and was taken off the list.
    pub(super) dropped: Option<u64>,
    /// The name last asked for, once an environment has had it: whatever
    /// became of the making, there was something of it.
    pub(super) had_row: Option<String>,
    /// By ID, those refused something as work ran (`held_by_work`) whose
    /// sessions were seen since, and those whose refusal is over.
    refused_with_sessions: HashSet<String>,
    refusal_over: HashSet<String>,
}

impl EnvironmentOutcomes {
    /// Something else is asked of it, or came of it.
    pub(super) fn begin(&mut self, id: &str) {
        self.refused_with_sessions.remove(id);
        self.refusal_over.remove(id);
    }
}

impl CoreLink {
    /// Lets go of a making that failed, where it was of `name`: its
    /// environment is gone, or nothing of it was ever there.
    pub(super) fn let_go_of_making(&mut self, name: &str) {
        let failed = matches!(self.environment_work.get(CREATE), Some(EnvironmentWork::Failed { name: failed, .. }) if failed == name);
        if failed {
            self.environment_work.remove(CREATE);
        }
        // The core's record of a failure this window was told of may still
        // be on its way.
        let recorded = self.coordinator_work.iter().flatten().find(|entry| entry.key() == CREATE && entry.name == name);
        if let Some(entry) = recorded.filter(|entry| failed || matches!(entry.result, Some(Err(_)))) {
            self.environment_outcomes.dropped = Some(entry.serial);
        }
    }

    pub(crate) fn environment_pending(&self, id: &str, name: Option<&str>) -> Option<Doing> {
        let progress = self.coordinator_work.as_deref().unwrap_or_default();
        if let Some(entry) = progress
            .iter()
            .find(|entry| entry.result.is_none() && (entry.key() == id || (entry.key() == CREATE && name == Some(entry.name.as_str()))))
        {
            return Some(entry.doing());
        }
        if let Some(EnvironmentWork::Creating(active)) = self.environment_work.get(CREATE)
            && name == Some(active.as_str())
        {
            return Some(Doing::Making);
        }
        self.environment_work.get(id).and_then(EnvironmentWork::pending)
    }

    /// The last thing asked of it that failed: why, and the command, unless
    /// only the core's own record tells of it. A refusal that is over is none.
    pub(super) fn environment_failure(&self, id: &str) -> Option<(&str, Option<&'static str>)> {
        let failed = match self.environment_work.get(id) {
            Some(EnvironmentWork::Failed { reason, command, .. }) => (reason.as_str(), Some(*command)),
            Some(_) => return None,
            None => {
                let recorded = self.coordinator_work.as_ref()?.iter().find(|entry| entry.key() == id)?;
                (recorded.result.as_ref()?.as_ref().err()?.as_str(), None)
            }
        };
        (!held_by_work(failed.0) || !self.environment_outcomes.refusal_over.contains(id)).then_some(failed)
    }

    /// Takes down a refusal as work ran in it once that no longer holds, for
    /// good: work begun later did not refuse it. `idle`: nothing can run in
    /// it, or it cannot be told. `running`: its sessions, where they are
    /// known. A sign-in or a process of its own that held it is on no board,
    /// so without sessions seen their number says nothing.
    pub(super) fn weigh_refusal(&mut self, id: &str, idle: bool, running: Option<usize>) -> bool {
        if !self.environment_failure(id).is_some_and(|(why, _)| held_by_work(why)) {
            return false;
        }
        let outcomes = &mut self.environment_outcomes;
        if running.is_some_and(|running| running > 0) {
            outcomes.refused_with_sessions.insert(id.to_owned());
        }
        let over = idle || running == Some(0) && outcomes.refused_with_sessions.contains(id);
        if over {
            outcomes.refusal_over.insert(id.to_owned());
        }
        over
    }
}

pub(super) fn report_environment_work(
    core: &mut CoreLink,
    workspace: &WeakEntity<Workspace>,
    scope: &Attachment,
    entry: &CoordinatorWork,
    cx: &mut App,
) -> bool {
    let Some(result) = &entry.result else { return false };
    let EnvironmentOutcomes { incarnation, seen, .. } = &mut core.environment_outcomes;
    if *incarnation != scope.binding().incarnation {
        incarnation.clone_from(&scope.binding().incarnation);
        seen.clear();
    }
    let revision = scope.binding().revision;
    let already_seen = if let Some((serial, reporting_on)) = seen.get(entry.key()) {
        if *serial > entry.serial || (*serial == entry.serial && *reporting_on == revision) {
            return false;
        }
        *serial == entry.serial
    } else {
        false
    };
    seen.insert(entry.key().to_owned(), (entry.serial, revision));
    if !already_seen {
        core.environment_outcomes.begin(entry.key());
    }
    if !entry.reported {
        if !already_seen && !entry.canceled_download && (!panels::environments_open(cx) || result.is_err()) {
            let body = result.as_ref().err().cloned().unwrap_or_else(|| entry.finished_label().into());
            let _ = workspace.update(cx, |w, cx| w.on_notice(entry.name.clone(), body, None, cx));
        }
        let answer = scope.call(cmd::ENVIRONMENT_WORK, json!({"reportedSerial":entry.serial}));
        cx.spawn(async move |_| {
            let _ = answer.await;
        })
        .detach();
    }
    !already_seen
}

pub(crate) fn watch_environment_work(models: &Models, cx: &mut App) {
    let workspace = models.workspace.downgrade();
    let host = models.host.clone();
    cx.subscribe(&models.core, move |core, _: &NewEpoch, cx| {
        let scope = Attachment::capture(&host);
        let workspace = workspace.clone();
        core.update(cx, |link, cx| {
            link.environment_watch = Some(cx.spawn(async move |core, cx| {
                loop {
                    let result = ask::<Vec<CoordinatorWork>>(&scope, cmd::ENVIRONMENT_WORK, json!({})).await;
                    if scope.ensure_current().is_err() {
                        break;
                    }
                    let delay = core.update(cx, |core, cx| {
                        if let Ok(next) = result
                            && core.coordinator_work.as_ref() != Some(&next)
                        {
                            for entry in &next {
                                if report_environment_work(core, &workspace, &scope, entry, cx) {
                                    cx.emit(EnvironmentSettled { id: entry.key().to_owned(), rows: None });
                                }
                            }
                            core.coordinator_work = Some(next);
                            cx.notify();
                        }
                        let active = core.coordinator_work.as_ref().is_none_or(|entries| entries.iter().any(|e| e.result.is_none()))
                            || core.environment_work.values().any(|work| work.pending().is_some());
                        if active { Duration::from_millis(350) } else { Duration::from_secs(2) }
                    });
                    let Ok(delay) = delay else { break };
                    cx.background_executor().timer(delay).await;
                }
            }));
        });
    })
    .detach();
}

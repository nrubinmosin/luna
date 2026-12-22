//! The host workspace observes accepted work even when Settings is closed.
use super::{CREATE, CoordinatorWork, EnvironmentSettled, EnvironmentWork};
use crate::{
    host::Attachment,
    models::{CoreLink, Models, NewEpoch},
    panels::{self, ask, cmd},
    workspace::Workspace,
};
use gpui::{App, WeakEntity};
use serde_json::json;
use std::collections::HashMap;
use std::time::Duration;

#[derive(Default)]
pub(crate) struct EnvironmentOutcomes {
    incarnation: Option<String>,
    seen: HashMap<String, (u64, Option<u64>)>,
}

impl CoreLink {
    pub(crate) fn environment_pending(&self, id: &str, name: Option<&str>) -> Option<&'static str> {
        let progress = self.coordinator_work.as_deref().unwrap_or_default();
        if let Some(entry) = progress
            .iter()
            .find(|entry| entry.result.is_none() && (entry.key() == id || (entry.key() == CREATE && name == Some(entry.name.as_str()))))
        {
            return Some(entry.phase.label());
        }
        if let Some(EnvironmentWork::Creating(active)) = self.environment_work.get(CREATE)
            && name == Some(active.as_str())
        {
            return Some("Preparing creation…");
        }
        self.environment_work.get(id).and_then(EnvironmentWork::pending)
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
    let EnvironmentOutcomes { incarnation, seen } = &mut core.environment_outcomes;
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
    if !entry.reported {
        if !already_seen && !entry.canceled_download && (!panels::settings_open(cx) || result.is_err()) {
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

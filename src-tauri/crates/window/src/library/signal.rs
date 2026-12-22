//! Library Review's signal outside the Library: how many rows wait in Review
//! on This PC, for the status bar's Review button, and one desktop notice for
//! each stretch in which some wait. Agents save often, so the notice is not
//! one per edit: it goes out once, `NOTICE_AFTER` into the stretch, while
//! Luna is in the background and Review has not been opened since the
//! stretch began. Review up when the stretch begins or the notice comes due
//! counts as opened. Closing Review does not arm it again; only a stretch
//! with nothing waiting does.

use crate::models::{Models, NewEpoch};
use gpui::{App, AppContext, Context, Entity, Subscription, Task};
use serde_json::json;
use std::time::{Duration, Instant};

/// How long rows wait before the desktop notice.
pub(crate) const NOTICE_AFTER: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct Signal {
    count: usize,
    /// When the stretch began: some row has waited since.
    since: Option<Instant>,
    /// Review was opened during the stretch.
    opened: bool,
    /// The stretch's notice went out.
    noticed: bool,
    timer: Option<Task<()>>,
    _epochs: Option<Subscription>,
}

struct Global(Entity<Signal>);

impl gpui::Global for Global {}

/// The app's one signal, made on first use.
pub(crate) fn entity(cx: &mut App) -> Entity<Signal> {
    if let Some(global) = cx.try_global::<Global>() {
        return global.0.clone();
    }
    let signal = cx.new(|_| Signal::default());
    cx.set_global(Global(signal.clone()));
    signal
}

/// The rows waiting in Review on This PC.
pub(crate) fn count(cx: &App) -> usize {
    cx.try_global::<Global>().map_or(0, |g| g.0.read(cx).count)
}

/// Asks This PC's core for the count as each of its epochs begins, and now.
pub(crate) fn watch(models: &Models, cx: &mut App) {
    if models.host.binding().target != crate::identity::Target::ThisPc || models.host.session_paths().is_guest() {
        return;
    }
    let signal = entity(cx);
    let models = models.clone();
    signal.update(cx, |s, cx| {
        s._epochs = Some(cx.subscribe(&models.core, {
            let models = models.clone();
            move |_, _, _: &NewEpoch, cx| fetch(&models, cx)
        }));
        if models.core.read(cx).link().state == crate::dto::LinkState::Up {
            fetch(&models, cx);
        }
    });
}

fn fetch(models: &Models, cx: &mut Context<Signal>) {
    let read = crate::panels::ask::<serde_json::Value>(&models.host, crate::panels::cmd::LIBRARY_PENDING, json!({}));
    cx.spawn(async move |this, cx| {
        if let Ok(answer) = read.await
            && let Some(n) = answer["pending"].as_u64()
        {
            let _ = this.update(cx, |s, cx| s.set(n as usize, cx));
        }
    })
    .detach();
}

/// The count as the core or Review last told it.
pub(crate) fn set(count: usize, cx: &mut App) {
    entity(cx).update(cx, |s, cx| s.set(count, cx));
}

/// Review was opened: no notice for this stretch.
pub(crate) fn opened(cx: &mut App) {
    entity(cx).update(cx, |s, cx| {
        if s.count > 0 {
            s.opened = true;
            s.timer = None;
            cx.notify();
        }
    });
}

/// The window went to the background: a notice that came due while it was
/// in front goes out now.
pub(crate) fn backgrounded(cx: &mut App) {
    if let Some(global) = cx.try_global::<Global>() {
        global.0.clone().update(cx, |s, cx| s.due(cx));
    }
}

impl Signal {
    fn set(&mut self, count: usize, cx: &mut Context<Self>) {
        if count == self.count {
            return;
        }
        let was = self.count;
        self.count = count;
        if count == 0 {
            self.since = None;
            self.opened = false;
            self.noticed = false;
            self.timer = None;
        } else if was == 0 {
            self.since = Some(cx.background_executor().now());
            // Looked at once this update is over: the count can come from
            // Review's own panel while it is being updated.
            self.timer = Some(cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |s, cx| s.opened |= crate::panels::review_open(cx));
                cx.background_executor().timer(NOTICE_AFTER).await;
                let _ = this.update(cx, |s, cx| s.due(cx));
            }));
        }
        cx.notify();
    }

    /// Whether the stretch's notice is due now.
    fn ready(&self, now: Instant, background: bool) -> bool {
        self.count > 0
            && !self.opened
            && !self.noticed
            && background
            && self.since.is_some_and(|since| now.saturating_duration_since(since) >= NOTICE_AFTER)
    }

    fn due(&mut self, cx: &mut Context<Self>) {
        let Some((_, native)) = cx.global::<crate::Targets>().0.first().map(|(n, m)| (n.clone(), m.clone())) else { return };
        if native.host.binding().target != crate::identity::Target::ThisPc {
            return;
        }
        if crate::panels::review_open(cx) {
            self.opened = true;
        }
        let background = !native.shell.read(cx).palette().active;
        if !self.ready(cx.background_executor().now(), background) {
            return;
        }
        self.noticed = true;
        let notice = crate::desktop::Notice {
            origin: native.host.binding(),
            title: "Library review".into(),
            body: notice_body(self.count),
            chat_id: None,
            sound: native.workspace.read(cx).prefs().sound,
            review: true,
        };
        if let Err(e) = native.host.notify(notice) {
            log::warn!("notify: {e}");
        }
    }
}

fn notice_body(count: usize) -> String {
    format!("{count} item{} waiting in Luna.", if count == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notice_waits_for_the_stretch_the_background_and_an_unopened_review() {
        let start = Instant::now();
        let later = start + NOTICE_AFTER;
        let mut s = Signal { count: 2, since: Some(start), ..Default::default() };
        assert!(!s.ready(start + NOTICE_AFTER / 2, true), "too soon");
        assert!(!s.ready(later, false), "in front");
        assert!(s.ready(later, true));
        s.opened = true;
        assert!(!s.ready(later, true), "Review was opened");
        s.opened = false;
        s.noticed = true;
        assert!(!s.ready(later, true), "one notice a stretch");
        s.count = 0;
        s.noticed = false;
        assert!(!s.ready(later, true), "nothing waits");
        assert_eq!(notice_body(1), "1 item waiting in Luna.");
        assert_eq!(notice_body(3), "3 items waiting in Luna.");
    }
}

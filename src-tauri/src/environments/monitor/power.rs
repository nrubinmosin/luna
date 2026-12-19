//! Cache for the quiet window. The final decision must obtain a fresh
//! closure on each of the very same control pipes before asking the OS.
use super::*;
use crate::{
    activity::Summary,
    power::{epoch, hold, Pulse},
};

impl Observation {
    fn sample(&self, rule: u64) -> Result<Option<&Pulse>, &'static str> {
        if let Some(reason) = self.reason {
            return Err(reason);
        }
        if !self.connected {
            return if self.fresh_idle() { Ok(None) } else { Err("Waiting for guest inspection") };
        }
        if self.incompatible {
            return Err("Guest power protocol unavailable. Update or Refresh required.");
        }
        if self.mismatch {
            return Err("Guest build differs. Update or Refresh required.");
        }
        let (seen, p) = self.pulse.as_ref().ok_or("Guest activity unavailable")?;
        if seen.elapsed() >= FRESH {
            return Err("Guest activity is stale");
        }
        if p.epoch != rule && p.quiet() || p.closing {
            return Err("Waiting for power rule acknowledgment");
        }
        if !self.delivery.settled() {
            return Err("Settings delivery pending");
        }
        Ok(Some(p))
    }
}

impl Fleet {
    // Defer replacement to the build that owns this registry. Power
    // needs positive evidence about every target, even on an older core.
    fn power_issue(&self) -> Option<&'static str> {
        if self.newer {
            Some("a newer Luna manages environments")
        } else if self.checked.is_none_or(|t| t.elapsed() >= FRESH) {
            Some("Environment registry unavailable")
        } else {
            None
        }
    }
}

pub(crate) fn add_activity(summary: &mut Summary) {
    if super::super::coordinator::operations() {
        hold(summary, "This PC", "Docker maintenance or start pending");
    }
    let lock = FLEET.lock().unwrap_or_else(|e| e.into_inner());
    let Some(fleet) = lock.as_ref() else { return };
    if let Some(reason) = fleet.power_issue() {
        hold(summary, "This PC", reason);
    }
    for t in fleet.targets.values() {
        if t.worker.as_ref().is_none_or(|w| w.thread.is_finished()) {
            hold(summary, &t.name, FAILED);
            continue;
        }
        match t.report().sample(epoch()) {
            Ok(None) => {}
            Ok(Some(p)) => p.add(&t.name, summary),
            Err(reason) => hold(summary, &t.name, reason),
        }
    }
}

pub(crate) fn wake_links() {
    if let Some(f) = FLEET.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        for target in f.targets.values() {
            if target.report().connected {
                let _ = target.send(Command::Wake);
            }
        }
    }
}

pub(super) struct Closed {
    pub(super) live: Link,
    pub(super) proof: Pulse,
    pub(super) sent: Instant,
}

pub(super) fn accepts(before: &Pulse, now: &Pulse, rule: u64, until: Instant) -> bool {
    before.incarnation == now.incarnation
        && before.epoch == rule
        && now.epoch == rule
        && now.closing
        && now.number > before.number
        && before.quiet()
        && now.quiet()
        && before.stamp == now.stamp
        && Instant::now() < until
}

type Members = HashMap<EnvironmentId, Vec<u8>>;
fn members() -> Option<Members> {
    let fleet = FLEET.lock().unwrap_or_else(|e| e.into_inner());
    match fleet.as_ref() {
        None => Some(Members::new()),
        Some(f) if f.power_issue().is_none() => Some(f.targets.iter().map(|(id, t)| (id.clone(), t.receipt.clone())).collect()),
        _ => None,
    }
}

pub(crate) struct Barrier {
    rule: u64,
    since: Instant,
    members: Members,
    until: Instant,
    guests: Vec<Closed>,
    _work: super::super::coordinator::Ticket<'static>,
}

fn all_held<T>(guests: &[T], intact: impl Fn(&T) -> bool) -> Result<(), &'static str> {
    if guests.iter().all(intact) {
        Ok(())
    } else {
        Err("A guest released its closing lease or disconnected.")
    }
}

impl Barrier {
    pub fn take(rule: u64) -> Option<Self> {
        let since = Instant::now();
        let work = super::super::coordinator::freeze_membership().ok()?;
        refresh();
        let membership = members()?;
        let until = Instant::now() + Duration::from_secs(15);
        let mut idle = Vec::new();
        let mut live = Vec::new();
        {
            let lock = FLEET.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(f) = lock.as_ref() {
                for t in f.targets.values() {
                    let tx = t.worker.as_ref()?.commands.clone();
                    match t.report().sample(rule).ok()? {
                        None => idle.push(tx),
                        Some(p) if p.quiet() => live.push((tx, p.clone())),
                        _ => return None,
                    }
                }
            }
        }
        // Slow inspections first. No start can enter while these run.
        decide(Checks { inactive: idle, live: Vec::new() }).ok()?;
        let mut replies = Vec::new();
        for (worker, p) in live {
            let (tx, rx) = mpsc::channel();
            worker.send(Command::Closing(rule, p, until, tx)).ok()?;
            replies.push(rx);
        }
        let mut guests = Vec::new();
        for rx in replies {
            guests.push(rx.recv_timeout(until.saturating_duration_since(Instant::now())).ok()?);
        }
        let barrier = Self { rule, since, members: membership, until, guests, _work: work };
        barrier.check().ok()?;
        Some(barrier)
    }

    // Check *all* the pipes again after the slowest reply, then at the
    // OS boundary. A guest drops its pipe to veto a decision on input.
    pub fn check(&self) -> Result<(), &'static str> {
        if epoch() != self.rule {
            return Err("The power rule changed.");
        }
        if members().as_ref() != Some(&self.members) {
            return Err("Environment membership changed or is unknown.");
        }
        if Instant::now() >= self.until || self.guests.iter().any(|g| g.sent.elapsed() >= Duration::from_secs(12)) {
            return Err("Guest power confirmation timed out.");
        }
        if crate::activity::last_activity() > self.since || crate::starts::pending() != 0 {
            return Err("Local activity changed.");
        }
        all_held(&self.guests, |g| g.live.intact())
    }

    /// The OS preflight (including RunOnce) may itself have taken time.
    /// A broken, replaced or quiet-but-changed pipe cannot pass this read.
    pub fn verify(&mut self) -> Result<(), &'static str> {
        self.check()?;
        let (rule, until) = (self.rule, self.until);
        let good = std::thread::scope(|scope| {
            let mut jobs = Vec::new();
            for guest in &mut self.guests {
                let Ok(job) = std::thread::Builder::new().spawn_scoped(scope, move || {
                    guest.live.activity(rule, true).ok().flatten().is_some_and(|p| accepts(&guest.proof, &p, rule, until))
                }) else {
                    return false;
                };
                jobs.push(job);
            }
            jobs.into_iter().all(|job| job.join().unwrap_or(false))
        });
        if !good {
            return Err("A guest did not confirm unchanged, idle activity.");
        }
        self.check()
    }

    // First step after OS consent. A guest acknowledges under the same
    // lock as pane input. Keep all committed pipes through wind-down.
    pub fn commit_power(&mut self) -> Result<(), &'static str> {
        let rule = self.rule;
        let committed = std::thread::scope(|scope| {
            let jobs: Vec<_> = self
                .guests
                .iter_mut()
                .map(|g| std::thread::Builder::new().spawn_scoped(scope, move || g.live.commit_power(rule)))
                .collect();
            jobs.into_iter().map(|job| job.is_ok_and(|j| j.join().unwrap_or(false))).fold(true, |all, ok| all & ok)
        });
        if !committed {
            return Err("A guest did not confirm the power commitment.");
        }
        self.check()
    }

    pub fn consented(&mut self) {
        let rule = self.rule;
        let mut replies = Vec::new();
        for mut guest in self.guests.drain(..) {
            let (tx, rx) = mpsc::channel();
            let _ = std::thread::Builder::new().spawn(move || {
                let _ = tx.send(guest.live.end_sessions(rule, false).is_ok());
            });
            replies.push(rx);
        }
        let until = Instant::now() + Duration::from_secs(15);
        for rx in replies {
            if rx.recv_timeout(until.saturating_duration_since(Instant::now())) != Ok(true) {
                crate::log::warn("power", "Guest session wind-down was not confirmed before local shutdown.");
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum QuitResult {
    Ended,
    Inactive,
    Unknown,
}

// Serialized on the observer, behind any discovery already in flight.
// A missing pipe needs a fresh attach-only observation, never a start.
pub(super) fn quit_target<L, E>(
    until: Instant,
    link: Option<L>,
    observe: impl FnOnce() -> Result<Option<L>, E>,
    end: impl FnOnce(L) -> bool,
) -> QuitResult {
    if Instant::now() >= until {
        return QuitResult::Unknown;
    }
    let current = match link {
        Some(live) => Some(live),
        None => match observe() {
            Ok(found) => found,
            Err(_) => return QuitResult::Unknown,
        },
    };
    if Instant::now() >= until {
        return QuitResult::Unknown;
    }
    match current {
        None => QuitResult::Inactive,
        Some(live) => {
            if end(live) {
                QuitResult::Ended
            } else {
                QuitResult::Unknown
            }
        }
    }
}

fn collect(replies: Vec<(String, mpsc::Receiver<QuitResult>, bool)>, until: Instant) -> Vec<String> {
    replies
        .into_iter()
        .map(|(name, rx, ui)| {
            let result = match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(QuitResult::Ended) => "sessions ended",
                Ok(QuitResult::Inactive) if !ui => "stopped or coreless",
                _ if ui => "UI link up, control wind-down not confirmed",
                _ => "control wind-down not confirmed",
            };
            format!("{name}: {result}")
        })
        .collect()
}

pub(crate) fn quit_all(ui: &[EnvironmentId]) -> Vec<String> {
    refresh();
    let until = Instant::now() + Duration::from_secs(16);
    let mut replies = Vec::new();
    let mut lines = Vec::new();
    let mut unmatched: std::collections::HashSet<_> = ui.iter().collect();
    {
        let lock = FLEET.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(f) = lock.as_ref() {
            if let Some(reason) = f.power_issue() {
                lines.push(format!("{reason}, not confirmed"));
            }
            for (id, t) in &f.targets {
                unmatched.remove(id);
                let (tx, rx) = mpsc::channel();
                // The worker may have a new link that has not been
                // published yet, even if its last report was idle.
                let _ = t.send(Command::Quit(until, tx));
                replies.push((t.name.clone(), rx, ui.contains(id)));
            }
        }
    }
    for id in unmatched {
        lines.push(format!("{}: UI link up, control wind-down not confirmed", id.as_str()));
    }
    lines.extend(collect(replies, until));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_missing_incompatible_and_lost_activity_hold_until_an_idle_inspection() {
        let now = Instant::now();
        let mut o = Observation { connected: true, ..Default::default() };
        o.delivery.state = DeliveryState::Applied;
        assert!(o.sample(2).is_err());
        let p = Pulse { number: 1, epoch: 2, ..Default::default() };
        o.pulse = Some((now - FRESH, p.clone()));
        assert!(o.sample(2).is_err());
        o.pulse = Some((now, p));
        assert!(o.sample(2).unwrap().is_some());
        assert!(o.sample(4).is_err());
        o.incompatible = true;
        assert!(o.sample(2).is_err());
        o.incompatible = false;
        o.mismatch = true;
        assert!(o.sample(2).is_err());
        o.mismatch = false;
        for reason in [LOST, "Docker Desktop is unavailable.", "Guest control needs Update or Refresh."] {
            o.reason = Some(reason);
            assert_eq!(o.sample(2).unwrap_err(), reason);
        }
        o.reason = None;
        o.disconnected();
        assert!(o.sample(2).is_err());
        o.connected = false;
        o.idle_until = Some(now + FRESH);
        assert!(o.sample(2).unwrap().is_none());
    }

    #[test]
    fn a_fresh_quiet_lease_is_required_even_without_drain() {
        let before = Pulse { epoch: 2, number: 8, stamp: 43, ..Default::default() };
        let now = Pulse { number: 9, closing: true, ..before.clone() };
        let until = Instant::now() + FRESH;
        assert!(accepts(&before, &now, 2, until));
        for change in [
            Pulse { incarnation: "another".into(), ..now.clone() },
            Pulse { closing: false, ..now.clone() },
            Pulse { epoch: 3, ..now.clone() },
            Pulse { number: 8, ..now.clone() },
            Pulse { stamp: 44, ..now.clone() },
            Pulse { active: 1, ..now.clone() },
            Pulse { pending: 1, ..now.clone() },
            Pulse { admitted: 1, ..now.clone() },
        ] {
            assert!(!accepts(&before, &change, 2, until), "{change:?}");
        }
        assert!(!accepts(&before, &now, 4, until));
        assert!(!accepts(&before, &now, 2, Instant::now()));
    }

    #[test]
    fn losing_the_first_lease_while_waiting_for_the_second_cancels_the_decision() {
        use crate::environments::control::intact;
        let (first, a) = std::io::pipe().unwrap();
        let (second, _b) = std::io::pipe().unwrap();
        let pipes = [first, second];
        assert!(all_held(&pipes, intact).is_ok());
        // A acknowledged. B cannot finish until A has disconnected.
        let second_ack = std::thread::scope(|s| {
            let (ack, wait) = mpsc::channel();
            let b = s.spawn(move || wait.recv().unwrap());
            drop(a);
            ack.send(true).unwrap();
            b.join().unwrap()
        });
        assert!(second_ack && intact(&pipes[1]));
        assert!(all_held(&pipes, intact).is_err());
    }

    #[test]
    fn a_newer_registry_allows_core_replacement_but_never_a_power_decision() {
        let mut fleet = Fleet::default();
        fleet.registry(Ok(None));
        assert!(!fleet.holds());
        assert_eq!(fleet.power_issue(), Some("a newer Luna manages environments"));
        fleet.registry(Ok(Some(Vec::new())));
        assert_eq!(fleet.power_issue(), None);
    }

    #[test]
    fn quit_uses_an_unpublished_connection_or_inspects_without_starting() {
        let until = Instant::now() + Duration::from_secs(2);
        let mut stopped = Vec::new();
        let mut stop = |n| {
            stopped.push(n);
            true
        };
        assert_eq!(quit_target(until, Some(1), || -> Result<_, ()> { panic!() }, &mut stop), QuitResult::Ended);
        assert_eq!(quit_target(until, None, || Ok::<_, ()>(Some(2)), &mut stop), QuitResult::Ended);
        assert_eq!(quit_target(until, None, || Ok::<_, ()>(None), &mut stop), QuitResult::Inactive);
        assert_eq!(quit_target(Instant::now(), None, || Ok::<_, ()>(Some(3)), &mut stop), QuitResult::Unknown);
        assert_eq!(stopped, [1, 2]);
    }

    #[test]
    fn quit_has_one_deadline_and_reports_every_target_even_after_timeout() {
        let (_hung, late) = mpsc::channel();
        let (done, ok) = mpsc::channel();
        done.send(QuitResult::Ended).unwrap();
        let (down, missing) = mpsc::channel();
        drop(down);
        let lines = collect(vec![("a".into(), late, true), ("b".into(), ok, false), ("c".into(), missing, false)], Instant::now());
        assert!(lines[0].contains("UI link up") && lines[0].contains("not confirmed"));
        assert!(lines[1].contains("b: sessions ended"));
        assert!(lines[2].contains("c: control wind-down not confirmed"));
    }
}

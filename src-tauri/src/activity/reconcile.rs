//! What the disk and the jobs say of each terminal session, read every few
//! seconds and folded into its record: Claude Code's registry (its status, and
//! the background shells it names), Codex's rollout and its subagents'
//! rollouts, and what each session's job holds besides its CLI. Then the board
//! — these records with every helper's (`background::lives`) — goes to power/.
//!
//! A read is no measurement: it settles what a hook missed (Claude Code's
//! registry), and it is the word on a Codex turn's end (its rollout). The one
//! look at a screen is Codex's approval dialog, while its rollout says a turn
//! runs, taken only where its status hooks do not deliver.

use super::*;

/// How often the disk and the jobs are read.
pub const READ_EVERY: std::time::Duration = std::time::Duration::from_secs(5);
/// The wall clock and the monotonic one may drift apart between two reads by
/// this much before the machine is taken to have slept (Linux's monotonic
/// clock stops in a suspend) or its clock to have been set: either way the
/// quiet window starts over.
const CLOCK_SLACK_MS: i64 = 30_000;

/// A Codex session as its rollouts are read.
pub(super) fn codex_live(p: &crate::pty::ActivityProbe) -> crate::codex::session::Live<'_> {
    crate::codex::session::Live {
        chat_id: &p.id,
        cwd: &p.cwd,
        spawned_at_ms: p.spawned_at_ms,
        resume: p.resume.as_deref(),
        account_path: &p.account_path,
    }
}

/// The CLIs' words for a turn, folded the way the chat rows fold them.
pub fn turn_of(raw: &str) -> Turn {
    match raw {
        "busy" | "working" => Turn::Busy,
        s if ["wait", "input", "block", "attention", "permission"].iter().any(|w| s.contains(w)) => Turn::Waiting,
        _ => Turn::Idle,
    }
}

/// What one read found of one session, taken with no lock held.
#[derive(Default)]
struct Read {
    work: crate::procs::Work,
    /// Claude Code's registry: its turn word, when it last set it, and the
    /// background shells it names. None where no entry is its own for sure.
    registry: Option<(Turn, Option<u64>, u32)>,
    /// The API error the transcript's last line is, looked for only while the
    /// registry says a dialog is up.
    api_error: Option<&'static str>,
    rollout: Option<RolloutRead>,
    /// Codex's subagents at work, by their own rollouts.
    agents: Option<Vec<String>>,
    /// What its job holds besides its CLI; None when it would not list.
    job: Option<Vec<(crate::procs::ProcRead, String)>>,
    /// Codex: an approval dialog on its screen while its rollout says a turn runs.
    dialog: bool,
}

impl Read {
    fn read_job(
        &mut self,
        p: &crate::pty::ActivityProbe,
        desktop: &crate::procs::Desktop,
        furniture: &std::collections::HashSet<crate::procs::ProcRead>,
        first: Option<u64>,
        turned: bool,
    ) {
        let first = first.or_else(|| self.rollout.as_ref()?.first_started_ms);
        let turning = turned || self.sees_turn();
        // Before the first turn collect the CLI's furniture unfiltered. It
        // must never become an application root for a later turn's commands.
        self.job = self.work.read(desktop, p.job.as_deref(), p.pid, |proc| {
            turning && !furniture.contains(proc) && first.is_none_or(|at| proc.started_ms >= at)
        });
    }

    fn sees_turn(&self) -> bool {
        self.rollout.as_ref().is_some_and(|r| r.working || r.completed > 0 || r.first_started_ms.is_some())
            || matches!(self.registry, Some((Turn::Busy | Turn::Waiting, _, _)))
    }
}

fn read_on(p: &crate::pty::ActivityProbe, desktop: &crate::procs::Desktop) -> Read {
    let mut r = match p.provider {
        Provider::Claude => {
            if let Some(health) = crate::claude::session::account_health(p) {
                crate::account_blocks::observe(&p.account_path, p.account_dir.as_deref(), health);
                crate::cli::session_account_observed(&p.id, health);
            }
            let registry = crate::claude::session::status(p.pid, p.resume.as_deref(), &p.cwd, p.spawned_at_ms, &p.account_path)
                .map(|(word, at, shells)| (turn_of(&word), at, shells));
            let api_error = registry
                .filter(|(turn, _, _)| *turn == Turn::Waiting)
                .and_then(|_| crate::claude::session::last_api_error(p.pid, p.resume.as_deref(), &p.cwd, p.spawned_at_ms, &p.account_path));
            Read { registry, api_error, ..Default::default() }
        }
        Provider::Codex => {
            let live = codex_live(p);
            let rollout = crate::codex::session::rollout_read(&live);
            let working = rollout.as_ref().is_some_and(|r| r.working && !r.unreadable);
            let dialog = working && crate::pty::manager().screen(&p.id).is_some_and(|s| crate::codex::session::approval_on(&s));
            Read { rollout, agents: crate::codex::session::children_at_work(&live), dialog, ..Default::default() }
        }
    };
    let st = state().lock().unwrap_or_else(|e| e.into_inner());
    let t = st.tracks.get(&p.id);
    let same = t.filter(|t| t.spawned_at_ms == 0 || t.spawned_at_ms == p.spawned_at_ms);
    let furniture = t.filter(|t| t.spawned_at_ms == p.spawned_at_ms || t.furnished_for == p.spawned_at_ms);
    let work = same.map(|t| t.work.clone()).unwrap_or_default();
    let furniture = furniture.map(|t| t.furniture.clone()).unwrap_or_default();
    let first = same.and_then(|t| t.first_turn_ms);
    let turned = same.is_some_and(|t| t.turned);
    drop(st);
    r.work = work;
    r.read_job(p, desktop, &furniture, first, turned);
    r
}

/// Folds one read into a session's track. Whether anything it read differs
/// from the read before, or the session is active: activity, either way.
fn take(t: &mut Track, p: &crate::pty::ActivityProbe, r: Read, now: u64) -> bool {
    t.codex = p.provider == Provider::Codex;
    // A respawn (new settings, a resume) is a new CLI: what ran beside the
    // old one's turns went with it, and its furniture is its own.
    if t.spawned_at_ms != 0 && t.spawned_at_ms != p.spawned_at_ms {
        t.agents.clear();
        (t.stop_tasks, t.stop_crons) = (0, 0);
        t.turned = false;
        // Its hooks and shells are the new process's to say.
        (t.asked, t.prompt_ms, t.end_seen_ms) = (None, 0, 0);
        (t.shells_gone, t.exited_ms) = (Default::default(), 0);
        // Unless its first prompt has gone in already (`submitting`), its
        // furniture taken as it did.
        if t.furnished_for != p.spawned_at_ms {
            t.furniture.clear();
        }
        t.first_turn_ms = None;
    }
    let disk = r.registry.map(|(turn, _, _)| turn);
    let registry_none_named = r.registry.is_some_and(|(_, _, shells)| shells == 0);
    t.disk_at = r.registry.and_then(|(_, at, _)| at);
    // A registry that changed after the hook spoke is the later word: a
    // prompt answered "No" ends the turn with no Stop, and the waiting the
    // hook said would otherwise stand for STALE_WAIT_MS.
    if let Some((Turn::Idle, Some(at), _)) = r.registry {
        if t.hook == Some(Turn::Waiting) && at > t.hook_at_ms {
            t.hook = Some(Turn::Idle);
        }
    }
    t.disk = disk;
    match disk {
        Some(Turn::Idle) => {
            t.disk_idle_since_ms.get_or_insert(now);
        }
        _ => t.disk_idle_since_ms = None,
    }
    match disk {
        Some(Turn::Busy) => {
            t.disk_busy_since_ms.get_or_insert(now);
        }
        _ => t.disk_busy_since_ms = None,
    }
    t.registry_shells = r.registry.map_or(0, |(_, _, shells)| shells);
    t.api_error = r.api_error;
    let turned_now = t.turned || r.sees_turn();
    if let Some(agents) = r.agents {
        // Codex's subagents are what their rollouts say at this read, read
        // whole each time; one its own hook said is on a prompt (its thread
        // id is its `agent_id`) stays so until its next hook.
        let asking: Vec<String> = t.agents.iter().filter(|(_, asks)| **asks).map(|(id, _)| id.clone()).collect();
        t.agents = agents
            .into_iter()
            .map(|id| {
                let asks = asking.contains(&id);
                (id, asks)
            })
            .collect();
        t.agents_on_disk = true;
    }
    // Until the first turn, all its job holds is the CLI's own. Not at the
    // read that finds the first turn begun: what is in the job now may be its;
    // nor once its first prompt has gone in (`submitting`), which took the
    // last look.
    if !turned_now && t.furnished_for != p.spawned_at_ms {
        t.furniture.extend(r.job.iter().flatten().map(|(r, _)| *r));
    }
    t.turned = turned_now;
    if let Some(first) = r.rollout.as_ref().and_then(|r| r.first_started_ms) {
        t.first_turn_ms.get_or_insert(first);
    }
    let completed = r.rollout.as_ref().filter(|r| !r.unreadable).map(|r| r.completed);
    let len = r.rollout.as_ref().map_or(0, |r| r.len);
    t.rollout = r.rollout;
    t.dialog = r.dialog;
    t.unlisted = r.job.is_none();
    t.work = r.work;
    t.job = r.job;
    if let Some(end) = t.rollout.as_ref().and_then(|r| r.last_end_ms) {
        t.end_seen_ms = t.end_seen_ms.max(end);
    }
    if t.codex {
        settle_asked(t);
        settle_exit(t, now);
    }
    // What `Stop` said ran beside the turn goes once a look finds none of it:
    // nothing in the job its turns started, and a registry read that names
    // none. A registry that does not read says nothing, and leaves it.
    if !t.codex && t.stop_tasks > 0 && registry_none_named && shells_of(t).is_some_and(|s| s.is_empty()) {
        t.stop_tasks = 0;
    }
    // Codex: the rollout's count is the truth.
    count_on(t, p.spawned_at_ms, completed);
    refold(t, now);
    // Claude Code: `Stop` counts (on_hook). A turn whose end no hook said — a
    // `Stop` missed and the registry's idle believed, a start hook missed and
    // the registry's busy believed, no hooks at all — counts as its record
    // goes from a turn to none; a busy the registry was left at after a
    // `Stop` began no turn, and ends none.
    let busy = matches!(t.life.phase, Phase::Running | Phase::Asking);
    if !t.codex {
        if busy && t.hook != Some(Turn::Idle) {
            t.ended_by_hook = false;
            t.read_counted = false;
        }
        if busy && t.hook == Some(Turn::Idle) && disk == Some(Turn::Busy) && t.disk_at.is_some_and(|at| at > t.hook_at_ms) {
            t.ended_by_hook = false;
            t.read_counted = false;
        }
        if t.was_busy && !busy && t.life.phase == Phase::Ended && !t.ended_by_hook {
            t.turns_ended += 1;
            crate::library::exchange::save_point();
            t.life.turns_ended = t.turns_ended;
            t.ended_by_hook = true;
            // Its `Stop`, should it come after all, counts nothing (hooks.rs `count_stop`).
            t.read_counted = true;
        }
    }
    t.was_busy = busy;
    let signature = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (t.disk, t.disk_at, t.registry_shells, len, completed, r.dialog).hash(&mut h);
        t.job.as_ref().map(|job| job.iter().map(|(r, _)| *r).collect::<Vec<_>>()).hash(&mut h);
        let mut agents: Vec<&String> = t.agents.keys().collect();
        agents.sort();
        agents.hash(&mut h);
        (t.turns_ended, t.life.phase as u8).hash(&mut h);
        h.finish()
    };
    let changed = signature != t.signature;
    t.signature = signature;
    changed || t.life.active()
}

/// One pass over every live session. Serialize the reader, firing recheck
/// and arming report from the probes onward so an older read cannot win.
///
/// The registry, rollouts, transcripts and jobs are read outside the state
/// lock: a hook is answered only once `on_hook` has had it, and Claude Code
/// holds its turn until the hook's post is answered.
pub(crate) fn fresh() -> Summary {
    static READER: Mutex<()> = Mutex::new(());
    let _reader = READER.lock().unwrap_or_else(|e| e.into_inner());
    let desktop = crate::procs::Desktop::default();
    let probes = crate::pty::manager().activity_probes();
    let helpers = crate::background::lives_on(&desktop);
    // Taken before the reads: one begun before a hook is not read as after it.
    let now = now_ms();
    // The agents' registry is read before the state's lock is taken, never
    // under it.
    let owing = crate::agents::helpers_owing();
    let reads: Vec<Read> = probes.iter().map(|p| read_on(p, &desktop)).collect();
    let mut sessions = Vec::with_capacity(probes.len() + helpers.len());
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    let st = &mut *st;
    let live: Vec<&str> = probes.iter().map(|p| p.id.as_str()).collect();
    let before = st.tracks.len();
    drop_gone(&mut st.tracks, &mut st.ended, &live);
    let mut moved = st.tracks.len() != before;
    for (p, r) in probes.iter().zip(reads) {
        let t = track(&mut st.tracks, &mut st.ended, &p.id);
        moved |= take(t, p, r, now);
        sessions.push(SessionLife::of(&p.id, t.life.clone()));
    }
    sessions.extend(helpers.into_iter().map(|(id, life)| SessionLife::of(&id, life)));
    for s in &mut sessions {
        s.helpers = owing.get(&s.id).copied().unwrap_or(0);
    }
    if moved || sessions.iter().any(|s| s.busy) {
        stamp(st);
    }
    let stamp = st.summary.stamp;
    st.summary = Summary::of(sessions, st.last_activity);
    st.summary.stamp = stamp;
    st.summary.clone()
}

/// The usage limit a chat's last turn ended on, off its record: Claude Code's
/// `StopFailure` or its transcript's API error, Codex's rollout. None for a
/// chat not running or not stopped on one.
pub fn limit_of(chat_id: &str) -> Option<String> {
    life(chat_id)?.limit().map(str::to_owned)
}

/// Whether the clocks say the machine slept or had its clock set between two
/// reads: the monotonic gap far past the read's period, or the wall clock's
/// gap off from the monotonic one. Either way no quiet stretch is to be
/// trusted across it.
fn clock_moved(mono: std::time::Duration, wall_ms: i64) -> bool {
    span_moved(mono, std::time::Duration::ZERO, wall_ms)
}

/// `clock_moved` over a span that was to take `expected` (a countdown): the
/// monotonic time past it far beyond a read's period, or the wall clock's gap
/// off from the monotonic one.
pub fn span_moved(mono: std::time::Duration, expected: std::time::Duration, wall_ms: i64) -> bool {
    mono.saturating_sub(expected) > READ_EVERY * 6 || (wall_ms - mono.as_millis() as i64).abs() > CLOCK_SLACK_MS
}

/// The reader thread: reads, folds, hands the board to power/, with a fresh
/// read for the moment a power-off is due.
pub fn start() {
    std::thread::Builder::new()
        .name("luna-activity".into())
        .spawn(move || {
            let mut last = (std::time::Instant::now(), now_ms() as i64);
            loop {
                std::thread::sleep(READ_EVERY);
                crate::diagnostics::cpu_tick();
                let (mono, wall) = (last.0.elapsed(), now_ms() as i64 - last.1);
                last = (std::time::Instant::now(), now_ms() as i64);
                if clock_moved(mono, wall) {
                    crate::log::warn("activity", &format!("clocks moved ({mono:?} monotonic, {wall} ms wall); quiet stretch reset"));
                    reset_idle();
                    crate::power::woke();
                }
                crate::power::tick(&fresh(), fresh);
            }
        })
        .expect("spawn activity thread");
}

/// The records of terminal sessions none of whose sources has said anything
/// yet, each as a read folds it, the missing evidence made by what the disk
/// does: a session just started (no registry entry, no rollout), a registry
/// entry or a `sessions` folder that will not read, a Codex rollout that
/// holds no turn yet or that will not open. Each is a real read (`read`) of
/// files in a folder of the test's own. One thing is not made so: a job that
/// will not list, as the OS cannot be made to refuse a snapshot here, so
/// those two are `Read`s by hand. For the power rule's test that missing
/// evidence never reads as quiet.
#[cfg(test)]
pub(crate) fn lives_without_evidence_for_test() -> Vec<SessionLife> {
    // Run by several tests at once: a folder and chat ids of its own each.
    static RUNS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let run = RUNS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let root = std::env::temp_dir().join(format!("luna-no-evidence-{}-{run}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let now = now_ms();
    let spawned = now as u128 - 60_000;
    let probe = |tag: &str, provider, account: &std::path::Path, pid: Option<u32>| crate::pty::ActivityProbe {
        id: format!("no-evidence-{run}-{tag}"),
        provider,
        pid,
        cwd: "E:\\p".into(),
        spawned_at_ms: spawned,
        resume: None,
        account_path: account.to_string_lossy().into_owned(),
        account_dir: None,
        claude_thread: None,
        job: None,
    };
    let account = |tag: &str| {
        let dir = root.join(tag);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    };
    let read = |p: &crate::pty::ActivityProbe| read_on(p, &Default::default());
    let mut lives = Vec::new();
    let mut folded = |p: &crate::pty::ActivityProbe, r: Read| {
        let mut t = Track::default();
        take(&mut t, p, r, now);
        lives.push(SessionLife::of(&p.id, t.life.clone()));
    };

    // Claude Code: no registry entry yet; an entry that is a folder, which
    // will not read; and a `sessions` that is a file, which will not list.
    let none = probe("claude-none", Provider::Claude, &account("claude-none"), Some(4_001));
    folded(&none, read(&none));
    let acct = account("claude-entry");
    std::fs::create_dir_all(acct.join("sessions").join("4002.json")).unwrap();
    let entry = probe("claude-entry", Provider::Claude, &acct, Some(4_002));
    folded(&entry, read(&entry));
    let acct = account("claude-dir");
    std::fs::write(acct.join("sessions"), "not a folder").unwrap();
    let dir = probe("claude-dir", Provider::Claude, &acct, Some(4_003));
    folded(&dir, read(&dir));

    // Codex: no rollout yet; one with no turn in it; one that will not open.
    let codex_none = probe("codex-none", Provider::Codex, &account("codex"), None);
    folded(&codex_none, read(&codex_none));
    let acct = account("codex-rollouts");
    crate::codex::session::cli_rollout_for_test(&acct, now - 30_000, "evidence-empty");
    let blank = probe("codex-blank", Provider::Codex, &acct, None);
    let blank_read = read(&blank);
    assert!(blank_read.rollout.as_ref().is_some_and(|r| r.len > 0 && !r.seen_turn && !r.unreadable), "a rollout with no turn in it");
    folded(&blank, blank_read);
    let shut = crate::codex::session::cli_rollout_for_test(&acct, now - 20_000, "evidence-shut");
    let unreadable = probe("codex-shut", Provider::Codex, &acct, None);
    // Found while it reads, then kept from being read.
    assert!(read(&unreadable).rollout.is_some_and(|r| !r.unreadable));
    if let Some(_held) = deny_reads(&shut) {
        let r = read(&unreadable);
        assert!(r.rollout.as_ref().is_some_and(|r| r.unreadable), "a rollout that will not open says so");
        folded(&unreadable, r);
    }

    // A job that will not list, beside a turn the sources say ended.
    let by_hand = probe("hand", Provider::Claude, &account("hand"), None);
    folded(&by_hand, Read { registry: Some((Turn::Idle, None, 0)), job: None, ..Default::default() });
    let by_hand = probe("hand-codex", Provider::Codex, &account("hand-codex"), None);
    let ended = RolloutRead { seen_turn: true, completed: 1, len: 900, ..Default::default() };
    folded(&by_hand, Read { rollout: Some(ended), job: None, ..Default::default() });

    for p in [&codex_none, &blank, &unreadable] {
        crate::codex::session::release(&p.id);
    }
    let _ = std::fs::remove_dir_all(&root);
    lives
}

/// Keeps `path` from being opened for as long as what is returned lives: held
/// open without sharing on Windows, mode 000 elsewhere. None where the machine
/// cannot refuse the read (a process that is root).
#[cfg(test)]
fn deny_reads(path: &std::path::Path) -> Option<Box<dyn std::any::Any>> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(path).ok()?;
        Some(Box::new(held))
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000)).ok()?;
        std::fs::File::open(path).is_err().then(|| Box::new(()) as Box<dyn std::any::Any>)
    }
}

/// A real job read on both sides of a turn boundary, for the power rule.
#[cfg(all(test, windows))]
pub(crate) fn after_turn_for_test(provider: Provider, job: std::sync::Arc<crate::procs::Job>) -> SessionLife {
    let p = crate::pty::ActivityProbe {
        id: "power-app".into(),
        provider,
        pid: None,
        cwd: String::new(),
        spawned_at_ms: 1,
        resume: None,
        account_path: String::new(),
        account_dir: None,
        claude_thread: None,
        job: Some(job),
    };
    let mut t = Track::default();
    let mut sample = |running: bool, at| {
        let mut r = Read { work: t.work.clone(), ..Default::default() };
        match provider {
            Provider::Claude => r.registry = Some((if running { Turn::Busy } else { Turn::Idle }, Some(at), 0)),
            Provider::Codex => {
                r.rollout = Some(RolloutRead { seen_turn: true, working: running, completed: u32::from(!running), ..Default::default() })
            }
        }
        r.read_job(&p, &Default::default(), &t.furniture, t.first_turn_ms, t.turned);
        take(&mut t, &p, r, at)
    };
    assert!(sample(true, 1000));
    sample(false, 2000);
    let unchanged = !sample(false, 2000);
    assert_eq!(unchanged, !t.life.active());
    SessionLife::of(&p.id, t.life)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Missing evidence is never idle: every such record is active.
    #[test]
    fn missing_evidence_is_active() {
        for s in lives_without_evidence_for_test() {
            assert!(s.busy && s.life.active(), "{:?}", s.life);
        }
    }

    /// A rollout that will not open or read says nothing of its turn: the
    /// record, which the reads fold, is not known (active), never the ended
    /// the scan before had it as, and so are a registry entry that will not
    /// read and a `sessions` that will not list. By real files, as a read
    /// takes them.
    #[test]
    fn what_the_disk_will_not_say_reads_unknown_on_the_record() {
        let lives = lives_without_evidence_for_test();
        let of = |tag: &str| lives.iter().find(|s| s.id.ends_with(&format!("-{tag}"))).map(|s| s.life.phase);
        for tag in ["claude-none", "claude-entry", "claude-dir", "codex-none", "codex-blank"] {
            assert_eq!(of(tag), Some(Phase::Unknown), "{tag}");
        }
        // The one the machine could not be made to refuse a read of (root, off Windows).
        if cfg!(windows) {
            assert_eq!(of("codex-shut"), Some(Phase::Unknown), "a rollout that will not open");
        }
    }

    #[test]
    fn folds_the_clis_words() {
        assert_eq!(turn_of("busy"), Turn::Busy);
        assert_eq!(turn_of("working"), Turn::Busy);
        assert_eq!(turn_of("waiting"), Turn::Waiting);
        assert_eq!(turn_of("waiting_for_permission"), Turn::Waiting);
        assert_eq!(turn_of("idle"), Turn::Idle);
        assert_eq!(turn_of("resting"), Turn::Idle);
    }

    /// A sleep, a clock set forward or back: the quiet window starts over. A
    /// read on time with both clocks agreeing does not.
    #[test]
    fn a_suspend_or_a_clock_step_is_told() {
        let s = std::time::Duration::from_secs;
        assert!(!clock_moved(s(5), 5_000));
        assert!(!clock_moved(s(6), 5_200), "a slow read");
        assert!(clock_moved(s(31), 31_000), "a long gap on the monotonic clock: asleep (Windows)");
        assert!(clock_moved(s(5), 3_600_000), "the wall clock jumped an hour, or Linux slept with its monotonic clock stopped");
        assert!(clock_moved(s(5), -60_000), "the wall clock set back");
        assert!(!span_moved(s(65), s(60), 65_000), "a countdown decided on time");
        assert!(span_moved(s(60 + 31), s(60), 91_000), "a countdown whose read outlasted a suspend");
    }

    /// A probe of a terminal session, as the pty hands one over.
    fn probe(id: &str, provider: Provider) -> crate::pty::ActivityProbe {
        crate::pty::ActivityProbe {
            id: id.into(),
            provider,
            pid: None,
            cwd: String::new(),
            spawned_at_ms: 1,
            resume: None,
            account_path: String::new(),
            account_dir: None,
            claude_thread: None,
            job: None,
        }
    }

    fn fold(t: &mut Track, p: &crate::pty::ActivityProbe, r: Read, now: u64) -> Life {
        take(t, p, r, now);
        t.life.clone()
    }

    fn proc(pid: u32, started_ms: u64, name: &str) -> (crate::procs::ProcRead, String) {
        (crate::procs::ProcRead { pid, started_ms }, name.to_string())
    }

    /// Claude Code's registry, read: its turn word settles the record where
    /// no hook spoke, and a background shell it names keeps an ended turn's
    /// session active (2.1.327's `shell`).
    #[test]
    fn a_claude_registry_read_folds_into_the_record() {
        let p = probe("rc-claude", Provider::Claude);
        let mut t = Track::default();
        let job = || Some(Vec::new());
        assert_eq!(fold(&mut t, &p, Read { job: job(), ..Default::default() }, 1_000).phase, Phase::Unknown, "no registry yet");
        let busy = || Read { registry: Some((Turn::Busy, Some(1_500), 0)), job: job(), ..Default::default() };
        assert_eq!(fold(&mut t, &p, busy(), 2_000).phase, Phase::Running);
        let idle = |shells| Read { registry: Some((Turn::Idle, Some(2_500), shells)), job: job(), ..Default::default() };
        let l = fold(&mut t, &p, idle(1), 3_000);
        assert_eq!((l.phase, l.background.shells, l.turns_ended), (Phase::Ended, 1, 1), "no hooks: a transition counts");
        assert!(l.active());
        assert!(!fold(&mut t, &p, idle(0), 8_000).active());
        // The limit dialog is up and the transcript's last line says why.
        let limit =
            Read { registry: Some((Turn::Waiting, Some(9_000), 0)), api_error: Some("rate_limit"), job: job(), ..Default::default() };
        let l = fold(&mut t, &p, limit, 9_500);
        assert_eq!((l.phase, l.outcome, l.limit()), (Phase::Ended, Some(Outcome::UsageLimit), Some("rate_limit")));
        assert!(!l.active());
        let asking = Read { registry: Some((Turn::Waiting, Some(10_000), 0)), job: job(), ..Default::default() };
        assert_eq!(fold(&mut t, &p, asking, 10_500).phase, Phase::Asking, "a permission prompt, nothing failed");
    }

    /// A prompt answered "No" ends the turn with no Stop: a registry idle
    /// since the hook's waiting is the later word.
    #[test]
    fn a_newer_idle_registry_ends_a_hooks_wait() {
        let p = probe("rc-no", Provider::Claude);
        let mut t = Track { hook: Some(Turn::Waiting), hook_at_ms: 1_000, ..Default::default() };
        let stale = Read { registry: Some((Turn::Idle, Some(900), 0)), ..Default::default() };
        assert_eq!(fold(&mut t, &p, stale, 2_000).phase, Phase::Asking, "the registry's idle is older than the prompt");
        let newer = Read { registry: Some((Turn::Idle, Some(1_500), 0)), ..Default::default() };
        assert_eq!(fold(&mut t, &p, newer, 2_100).phase, Phase::Ended);
    }

    /// A busy hook just said is not aged out by registry idle time that ran up
    /// before it; a `Stop` missed still is, by the time since the hook, once
    /// the registry set its idle after the hook, and the turn it ended counts,
    /// so a `wait` returns. That `Stop`, come late, does not count it again.
    #[test]
    fn a_claude_hook_ages_only_from_its_own_time_and_a_missed_stop_counts_once() {
        let p = probe("rc-age", Provider::Claude);
        let idle = |at| Read { registry: Some((Turn::Idle, Some(at), 0)), job: Some(Vec::new()), ..Default::default() };
        let mut t = Track::default();
        fold(&mut t, &p, idle(500), 1_000);
        // Idle a minute; then a prompt's hook.
        apply(&mut t, HookEvent::Submitted, 61_000);
        let l = fold(&mut t, &p, idle(500), 62_000);
        assert_eq!(l.phase, Phase::Running, "an idle that ran up before the hook says nothing of it");
        let l = fold(&mut t, &p, idle(500), 61_000 + STALE_HOOK_MS + 1);
        assert_eq!(l.phase, Phase::Running, "nor does it ever, set before the hook");
        let l = fold(&mut t, &p, idle(61_500), 61_000 + 2 * STALE_HOOK_MS);
        assert_eq!((l.phase, l.turns_ended), (Phase::Ended, 1), "idle set since the hook, for long: a Stop missed, and a turn ended");
        // The Stop, late: the same turn, counted once.
        apply(&mut t, HookEvent::Idle, 61_000 + 2 * STALE_HOOK_MS + 10);
        assert_eq!(t.turns_ended, 1);
        // The next turn's counts as ever.
        apply(&mut t, HookEvent::Submitted, 200_000);
        apply(&mut t, HookEvent::Idle, 201_000);
        assert_eq!(t.turns_ended, 2);
    }

    /// A `Stop` heard, then a turn whose start hook was missed: the registry's
    /// busy, set after the `Stop`, stands however long, and its end counts.
    #[test]
    fn a_newer_registry_busy_stands_after_a_missed_start_hook() {
        let p = probe("rc-start", Provider::Claude);
        let mut t = Track { hook: Some(Turn::Idle), hook_at_ms: 1_000, ended_by_hook: true, ..Default::default() };
        let busy = Read { registry: Some((Turn::Busy, Some(2_000), 0)), job: Some(Vec::new()), ..Default::default() };
        assert_eq!(fold(&mut t, &p, busy, 3_000).phase, Phase::Running);
        let busy = Read { registry: Some((Turn::Busy, Some(2_000), 0)), job: Some(Vec::new()), ..Default::default() };
        assert_eq!(fold(&mut t, &p, busy, 3_000 + 10 * STALE_DISK_MS).phase, Phase::Running, "a genuine turn is not aged out");
        let idle = Read { registry: Some((Turn::Idle, Some(900_000), 0)), job: Some(Vec::new()), ..Default::default() };
        let l = fold(&mut t, &p, idle, 900_100);
        assert_eq!((l.phase, l.turns_ended), (Phase::Ended, 1));
        // A busy left over from before a Stop begins no turn, and ends none.
        let mut t = Track { hook: Some(Turn::Idle), hook_at_ms: 1_000, ended_by_hook: true, ..Default::default() };
        let left = || Read { registry: Some((Turn::Busy, Some(500), 0)), job: Some(Vec::new()), ..Default::default() };
        fold(&mut t, &p, left(), 1_500);
        let l = fold(&mut t, &p, left(), 1_500 + STALE_DISK_MS + 1);
        assert_eq!((l.phase, l.turns_ended), (Phase::Ended, 0));
    }

    /// Claude Code before 2.1.327 says nothing of its background shells: the
    /// job does. What was there before the first turn is its own furniture.
    #[test]
    fn a_claude_shell_is_seen_in_its_job_whatever_the_version() {
        let p = probe("rc-shell", Provider::Claude);
        let mut t = Track::default();
        let mcp = proc(10, 100, "node.exe");
        let read = |turn: Turn, job: Vec<(crate::procs::ProcRead, String)>| Read {
            registry: Some((turn, None, 0)),
            job: Some(job),
            ..Default::default()
        };
        fold(&mut t, &p, read(Turn::Idle, vec![mcp.clone()]), 1_000);
        // The first turn, by its hook: the job then is the CLI's own.
        t.hook = Some(Turn::Busy);
        t.turned = true;
        let build = proc(20, 5_000, "cargo.exe");
        fold(&mut t, &p, read(Turn::Busy, vec![mcp.clone(), build.clone()]), 6_000);
        // `Stop` with no lists (2.1.325): ended, the build still in its job.
        t.hook = Some(Turn::Idle);
        t.hook_at_ms = 7_000;
        t.ended_by_hook = true;
        let l = fold(&mut t, &p, read(Turn::Idle, vec![mcp.clone(), build]), 8_000);
        assert_eq!((l.phase, l.background.shells), (Phase::Ended, 1));
        assert_eq!(l.background.names, ["cargo.exe (pid 20)"]);
        assert!(l.active(), "the PC stays on under the build");
        let l = fold(&mut t, &p, read(Turn::Idle, vec![mcp]), 9_000);
        assert!(!l.active(), "the MCP server is the CLI's own");
        // A job that will not list: not known.
        let l = fold(&mut t, &p, Read { registry: Some((Turn::Idle, None, 0)), job: None, ..Default::default() }, 10_000);
        assert!(l.background.unlisted && l.active());
    }

    /// `Stop` named a task; once the job and the registry show none of it, it
    /// no longer holds the PC.
    #[test]
    fn a_stop_count_clears_once_a_look_finds_nothing() {
        let p = probe("rc-stop", Provider::Claude);
        let mut t = Track { hook: Some(Turn::Idle), turned: true, stop_tasks: 1, ended_by_hook: true, ..Default::default() };
        let job =
            |j: Vec<(crate::procs::ProcRead, String)>| Read { registry: Some((Turn::Idle, None, 0)), job: Some(j), ..Default::default() };
        assert!(fold(&mut t, &p, job(vec![proc(5, 9, "bash.exe")]), 1_000).active(), "its shell is still there");
        assert_eq!(t.stop_tasks, 1);
        assert!(!fold(&mut t, &p, job(Vec::new()), 2_000).active(), "gone: let go");
        assert_eq!(t.stop_tasks, 0);
        // A job that will not list proves nothing gone.
        let mut t = Track { hook: Some(Turn::Idle), turned: true, stop_tasks: 1, ended_by_hook: true, ..Default::default() };
        fold(&mut t, &p, Read { registry: Some((Turn::Idle, None, 0)), job: None, ..Default::default() }, 1_000);
        assert_eq!(t.stop_tasks, 1);
        // Nor does a registry that will not read, the job empty: a background
        // agent of the turn's is in no job.
        assert!(fold(&mut t, &p, Read { registry: None, job: Some(Vec::new()), ..Default::default() }, 2_000).active());
        assert_eq!(t.stop_tasks, 1);
    }

    /// The furniture is taken as the first prompt goes in (`submitting`): what
    /// a turn starts after that is no furniture, though the read that comes
    /// before the rollout shows the turn sees it in the job first.
    #[test]
    fn what_comes_after_the_first_prompt_is_no_furniture() {
        let p = probe("rc-furnish", Provider::Codex);
        let mut t = Track::default();
        let mcp = proc(10, 100, "node.exe");
        let shell = proc(20, 3_000, "bash.exe");
        fold(&mut t, &p, Read { job: Some(vec![mcp.clone()]), ..Default::default() }, 1_000);
        furnish(&mut t, p.spawned_at_ms, Some(vec![mcp.clone()]));
        // The turn's shell is up; the rollout says nothing of the turn yet.
        fold(&mut t, &p, Read { job: Some(vec![mcp.clone(), shell.clone()]), ..Default::default() }, 4_000);
        assert!(!t.furniture.contains(&shell.0), "taken after the first prompt");
        let ended = Read {
            rollout: Some(RolloutRead { seen_turn: true, completed: 1, len: 10, ..Default::default() }),
            job: Some(vec![mcp, shell]),
            ..Default::default()
        };
        let l = fold(&mut t, &p, ended, 6_000);
        assert_eq!((l.phase, l.background.names.as_slice()), (Phase::Ended, ["bash.exe (pid 20)".to_string()].as_slice()));
        assert!(l.active(), "the shell the turn left holds the PC");
    }

    /// Codex: its rollout's own turn boundaries, its count, and its job against
    /// what was in it before the first turn, a first turn begun and ended
    /// between two reads included.
    #[test]
    fn a_codex_rollout_read_folds_into_the_record() {
        let p = probe("rc-codex", Provider::Codex);
        let mut t = Track::default();
        let mcp = proc(10, 100, "node.exe");
        let quiet = || Read { job: Some(vec![mcp.clone()]), ..Default::default() };
        assert_eq!(fold(&mut t, &p, quiet(), 1_000).phase, Phase::Unknown, "no rollout yet: not known");
        assert!(fold(&mut t, &p, quiet(), 1_500).active(), "and active");
        // The first turn starts a server early and ends, all between two reads.
        let server = proc(20, 3_000, "node.exe");
        let done = |completed, job| Read {
            rollout: Some(RolloutRead {
                seen_turn: true,
                completed,
                first_started_ms: Some(2_000),
                len: 10 * completed as u64,
                ..Default::default()
            }),
            job: Some(job),
            ..Default::default()
        };
        let l = fold(&mut t, &p, done(1, vec![mcp.clone(), server.clone()]), 6_000);
        assert_eq!((l.phase, l.turns_ended, l.background.shells), (Phase::Ended, 1, 1), "{l:?}");
        assert!(l.active(), "the server it left");
        let l = fold(&mut t, &p, done(1, vec![mcp.clone()]), 7_000);
        assert!(!l.active());
        // The rollout found once and not now: not known.
        let lost = Read { job: Some(vec![mcp.clone()]), ..Default::default() };
        assert_eq!(fold(&mut t, &p, lost, 8_000).phase, Phase::Unknown);
        let unreadable = Read {
            rollout: Some(RolloutRead { unreadable: true, ..Default::default() }),
            job: Some(vec![mcp.clone()]),
            ..Default::default()
        };
        assert_eq!(fold(&mut t, &p, unreadable, 9_000).phase, Phase::Unknown);
    }

    /// A Codex chat's hook, as the hub hands it over: the turn's word, and what
    /// only Codex's hooks say (`hear_codex`).
    fn hook(t: &mut Track, ev: HookEvent, subject: Option<&str>, at: u64) {
        hear_codex(t, &ev, subject.map(str::to_owned), at);
        apply(t, ev, at);
    }

    fn codex_read(r: RolloutRead) -> Read {
        Read { rollout: Some(RolloutRead { seen_turn: true, ..r }), job: Some(Vec::new()), ..Default::default() }
    }

    /// Codex's hooks never end a turn: `Stop` comes before Codex decides to
    /// go on or compact, and the rollout alone says the turn ended. With no
    /// rollout to read, a prompt's hook says running, and an old `Stop` says
    /// nothing: not known.
    #[test]
    fn a_codex_stop_hook_ends_nothing_the_rollout_does() {
        let p = probe("rc-codex-stop", Provider::Codex);
        let mut t = Track { codex: true, ..Default::default() };
        let working = |len| codex_read(RolloutRead { working: true, len, ..Default::default() });
        // No rollout yet: the prompt's hook says the turn runs.
        hook(&mut t, HookEvent::Submitted, None, 1_000);
        assert_eq!(fold(&mut t, &p, Read { job: Some(Vec::new()), ..Default::default() }, 1_500).phase, Phase::Running);
        assert_eq!(fold(&mut t, &p, working(10), 2_000).phase, Phase::Running);
        // `Stop`, then Codex goes on (a hook of the account's blocked the stop)
        // or compacts: the rollout still says the turn runs, and so does the record.
        hook(&mut t, HookEvent::Idle, None, 3_000);
        let l = fold(&mut t, &p, working(20), 3_500);
        assert_eq!((l.phase, l.turns_ended), (Phase::Running, 0));
        // `Interrupt` as much.
        hook(&mut t, HookEvent::Interrupted, None, 4_000);
        assert_eq!(fold(&mut t, &p, working(20), 4_500).phase, Phase::Running);
        // The rollout's own end ends it, and counts it.
        let done = codex_read(RolloutRead { completed: 1, len: 30, last_end_ms: Some(5_000), ..Default::default() });
        let l = fold(&mut t, &p, done, 5_500);
        assert_eq!((l.phase, l.outcome, l.turns_ended), (Phase::Ended, Some(Outcome::Ok), 1));
        // A `Stop`, and then the rollout will not read: not known, never ended.
        hook(&mut t, HookEvent::Idle, None, 7_000);
        let shut =
            Read { rollout: Some(RolloutRead { unreadable: true, ..Default::default() }), job: Some(Vec::new()), ..Default::default() };
        let l = fold(&mut t, &p, shut, 7_500);
        assert_eq!(l.phase, Phase::Unknown);
        assert!(l.active());
        // A usage limit, which fires no hook: its rollout says it.
        let limited = codex_read(RolloutRead {
            completed: 2,
            len: 60,
            failed: Some("x".into()),
            limit: Some("usage_limit"),
            last_end_ms: Some(8_000),
            ..Default::default()
        });
        let l = fold(&mut t, &p, limited, 9_000);
        assert_eq!((l.phase, l.limit(), l.turns_ended), (Phase::Ended, Some("usage_limit"), 2));
    }

    /// A prompt later than the rollout's last turn end is a turn running, as
    /// long as the rollout writes no end after it: a rollout whose writes
    /// stopped after turn A still shows A's end, which never masks turn B; one
    /// that cannot be read is not known, as ever.
    #[test]
    fn a_newer_prompt_runs_whatever_older_end_the_rollout_shows() {
        let p = probe("rc-codex-prompt", Provider::Codex);
        let mut t = Track { codex: true, ..Default::default() };
        let after_a = || codex_read(RolloutRead { completed: 1, len: 40, last_end_ms: Some(2_000), ..Default::default() });
        hook(&mut t, HookEvent::Submitted, None, 1_000);
        assert_eq!(fold(&mut t, &p, after_a(), 2_500).phase, Phase::Ended, "turn A, its end after its prompt");
        // Turn B's prompt; the rollout's writes stopped after turn A.
        hook(&mut t, HookEvent::Submitted, None, 3_000);
        for at in [3_500, 60_000, 600_000] {
            let l = fold(&mut t, &p, after_a(), at);
            assert_eq!((l.phase, l.turns_ended), (Phase::Running, 1), "at {at}");
        }
        // Its `Stop` ends nothing.
        hook(&mut t, HookEvent::Idle, None, 700_000);
        assert_eq!(fold(&mut t, &p, after_a(), 700_500).phase, Phase::Running);
        let shut =
            Read { rollout: Some(RolloutRead { unreadable: true, ..Default::default() }), job: Some(Vec::new()), ..Default::default() };
        assert_eq!(fold(&mut t, &p, shut, 701_000).phase, Phase::Running, "not ended either way: the prompt says a turn runs");
        // Turn B's end written at last.
        let after_b = codex_read(RolloutRead { completed: 2, len: 80, last_end_ms: Some(702_000), ..Default::default() });
        assert_eq!(fold(&mut t, &p, after_b, 702_500).phase, Phase::Ended);
    }

    /// A permission its hook said is up holds the turn as asking until the
    /// call of exactly that command has its output (or its `PostToolUse`), a
    /// turn ends after it, the turn's model is done (`Stop`, `Interrupt`) or
    /// the next prompt goes in; a parallel call's output answers nothing, a
    /// command only like it neither, a long command once approved reads
    /// running from the output its yield writes, and one that named no command
    /// is answered by any tool's output.
    #[test]
    fn a_codex_permission_is_answered_by_its_own_call() {
        let p = probe("rc-codex-ask", Provider::Codex);
        let mut t = Track { codex: true, ..Default::default() };
        let read = |answered: &[(&str, u64)], last_end_ms: Option<u64>| {
            codex_read(RolloutRead {
                working: last_end_ms.is_none(),
                completed: u32::from(last_end_ms.is_some()),
                len: 10,
                answered: answered.iter().map(|(c, at)| (c.to_string(), *at)).collect(),
                last_end_ms,
                ..Default::default()
            })
        };
        hook(&mut t, HookEvent::Submitted, None, 1_000);
        // Two calls at once; one waits on its approval.
        hook(&mut t, HookEvent::Waiting, Some("git status"), 2_000);
        assert_eq!(fold(&mut t, &p, read(&[], None), 2_500).phase, Phase::Asking);
        // The other's output and its `PostToolUse`, a command only like it: still asking.
        hook(&mut t, HookEvent::Busy, Some("git status --short"), 3_000);
        assert_eq!(fold(&mut t, &p, read(&[("git status --short", 2_900)], None), 3_500).phase, Phase::Asking);
        // An output of the same command from before the ask is no answer.
        assert_eq!(fold(&mut t, &p, read(&[("git status", 1_500)], None), 3_600).phase, Phase::Asking);
        // Approved, a long one: its call's output at the yield answers it.
        assert_eq!(fold(&mut t, &p, read(&[("git status", 13_000)], None), 13_500).phase, Phase::Running);
        // Its `PostToolUse` answers one at once.
        hook(&mut t, HookEvent::Waiting, Some("git push"), 14_000);
        assert_eq!(fold(&mut t, &p, read(&[], None), 14_500).phase, Phase::Asking);
        hook(&mut t, HookEvent::Busy, Some("git push"), 15_000);
        assert_eq!(fold(&mut t, &p, read(&[], None), 15_500).phase, Phase::Running);
        // Turned down: the denied call's own output answers it.
        hook(&mut t, HookEvent::Waiting, Some("rm -rf build"), 16_000);
        assert_eq!(fold(&mut t, &p, read(&[("rm -rf build", 16_500)], None), 16_600).phase, Phase::Running);
        // Turned down with Esc: the turn's end, after the ask.
        hook(&mut t, HookEvent::Waiting, Some("rm -rf dist"), 17_000);
        assert_eq!(fold(&mut t, &p, read(&[], Some(16_900)), 17_500).phase, Phase::Asking, "an end from before the ask");
        assert_eq!(fold(&mut t, &p, read(&[], Some(18_000)), 18_500).phase, Phase::Ended);
        // One that named no command: the next tool output after it answers it.
        hook(&mut t, HookEvent::Submitted, None, 19_000);
        hook(&mut t, HookEvent::Waiting, None, 20_000);
        assert_eq!(fold(&mut t, &p, read(&[("ls", 19_500)], None), 20_500).phase, Phase::Asking);
        assert_eq!(fold(&mut t, &p, read(&[("ls", 21_000)], None), 21_500).phase, Phase::Running);
        // The turn's model done, its end not yet read (or its time off): `Stop` clears it.
        hook(&mut t, HookEvent::Waiting, Some("make"), 22_000);
        assert_eq!(fold(&mut t, &p, read(&[], None), 22_500).phase, Phase::Asking);
        hook(&mut t, HookEvent::Idle, None, 23_000);
        assert_eq!(fold(&mut t, &p, read(&[], None), 23_500).phase, Phase::Running);
        // And the next prompt.
        hook(&mut t, HookEvent::Waiting, Some("make"), 24_000);
        hook(&mut t, HookEvent::Submitted, None, 25_000);
        assert_eq!(fold(&mut t, &p, read(&[], None), 25_500).phase, Phase::Running);
    }

    /// An approval dialog on its screen while the rollout says a turn runs is
    /// asking, whatever hooks came: its `PermissionRequest` post may be the one
    /// lost. Never over a turn that is over.
    #[test]
    fn a_codex_screen_approval_is_asking_beside_its_hooks() {
        let p = probe("rc-codex-screen", Provider::Codex);
        let on_screen = |working| Read {
            rollout: Some(RolloutRead { seen_turn: true, working, completed: u32::from(!working), len: 10, ..Default::default() }),
            job: Some(Vec::new()),
            dialog: true,
            ..Default::default()
        };
        let mut t = Track { codex: true, ..Default::default() };
        assert_eq!(fold(&mut t, &p, on_screen(true), 2_000).phase, Phase::Asking, "no hook heard");
        hook(&mut t, HookEvent::Submitted, None, 3_000);
        hook(&mut t, HookEvent::Busy, Some("ls"), 3_100);
        assert_eq!(fold(&mut t, &p, on_screen(true), 3_500).phase, Phase::Asking, "the prompt's hook came, the permission's did not");
        let mut t = Track { codex: true, ..Default::default() };
        assert_eq!(fold(&mut t, &p, on_screen(false), 4_000).phase, Phase::Ended, "a dialog's words left after the turn");
    }

    /// The shells Codex's rollout names, by command, beside what its job
    /// holds; each stands until the rollout writes its end, whatever the job
    /// shows (one on Codex's exec server or a remote executor is in no job),
    /// and goes with the session at its `SessionEnd` (settled by the next read).
    #[test]
    fn a_codex_shell_named_by_its_rollout_holds_until_it_ends() {
        let p = probe("rc-codex-shell", Provider::Codex);
        let mut t = Track::default();
        let ping = proc(20, 5_000, "PING.EXE");
        let read = |shells: &[(&str, &str)], job: Vec<(crate::procs::ProcRead, String)>| Read {
            rollout: Some(RolloutRead {
                seen_turn: true,
                completed: 1,
                first_started_ms: Some(1_000),
                len: 10,
                shells: shells.iter().map(|(id, n)| (id.to_string(), n.to_string(), 4_000)).collect(),
                ..Default::default()
            }),
            job: Some(job),
            ..Default::default()
        };
        let named = [("27586", "exec_command `ping -n 20 127.0.0.1`")];
        let l = fold(&mut t, &p, read(&named, vec![ping.clone()]), 6_000);
        assert_eq!((l.phase, l.background.shells), (Phase::Ended, 1), "one shell, named twice");
        assert_eq!(l.background.names, ["exec_command `ping -n 20 127.0.0.1`", "PING.EXE (pid 20)"]);
        assert!(l.active());
        // In no job of Luna's, for as many reads as it runs, however long.
        for at in [7_000, 8_000, 9_000 + 3 * 24 * 3_600_000] {
            let l = fold(&mut t, &p, read(&named, Vec::new()), at);
            assert!(l.active() && l.background.names == ["exec_command `ping -n 20 127.0.0.1`"], "{l:?}");
        }
        // Its end written: nothing left.
        assert!(!fold(&mut t, &p, read(&[], Vec::new()), 10_000).active());
        // At `SessionEnd` what it ran goes with it, once a read settles it.
        let mut t = Track { codex: true, ..Default::default() };
        fold(&mut t, &p, read(&named, Vec::new()), 6_000);
        hook(&mut t, HookEvent::Gone, None, 6_500);
        refold(&mut t, 6_600);
        assert_eq!(t.life.phase, Phase::Unknown, "exited, not read since");
        assert!(t.life.active());
        assert!(!fold(&mut t, &p, read(&named, Vec::new()), 7_000).active());
    }

    /// A rollout that records no process's end (0.169.0's legacy persistence)
    /// leaves a shell's claim standing for as long as the CLI lives, however
    /// long, whatever its job holds or will not list: nothing ends one by the
    /// clock. The CLI's exit turns the record `unknown` until a read taken
    /// after it settles it; an id given again to a later call is another shell.
    #[test]
    fn a_shell_whose_end_is_never_recorded_stands_until_its_cli_exits() {
        let p = probe("rc-codex-legacy", Provider::Codex);
        let read = |since: u64, job: Option<Vec<(crate::procs::ProcRead, String)>>| Read {
            rollout: Some(RolloutRead {
                seen_turn: true,
                completed: 1,
                first_started_ms: Some(1_000),
                len: 10,
                shells: vec![("7".into(), "exec_command `npm run dev`".into(), since)],
                ..Default::default()
            }),
            job,
            ..Default::default()
        };
        let mut t = Track::default();
        for (at, job) in [(5_000, Some(Vec::new())), (4_000 + 10 * 60_000 + 1, Some(Vec::new())), (4_000 + 30 * 24 * 3_600_000, None)] {
            let l = fold(&mut t, &p, read(4_000, job), at);
            assert!(l.active() && l.background.names == ["exec_command `npm run dev`"], "at {at}: {l:?}");
        }
        // Its CLI exits: not known, whatever the rollout showed last.
        let exit = 4_000 + 31 * 24 * 3_600_000;
        hook(&mut t, HookEvent::Gone, None, exit);
        refold(&mut t, exit + 1);
        assert_eq!(t.life.phase, Phase::Unknown);
        assert!(t.life.active());
        // A read taken before the exit settles nothing.
        assert_eq!(fold(&mut t, &p, read(4_000, Some(Vec::new())), exit).phase, Phase::Unknown);
        // The next read, taken after it: the claim goes with the process.
        let l = fold(&mut t, &p, read(4_000, Some(Vec::new())), exit + 2);
        assert_eq!((l.phase, l.background.shells), (Phase::Ended, 0), "{l:?}");
        assert!(!l.active());
        // The id again, from a later call: a new shell.
        assert!(fold(&mut t, &p, read(exit + 3, Some(Vec::new())), exit + 4).active());
    }

    /// A record first made when its session is already past its first turn
    /// (its record lost, as after a core restart, its CLI still running): what
    /// its job holds then is not taken for furniture, as nothing says it came
    /// up with the CLI; it counts until it goes. A respawn starts the
    /// furniture over, for the new CLI.
    #[test]
    fn a_session_first_seen_past_its_first_turn_counts_what_its_job_holds() {
        let p = probe("rc-late", Provider::Codex);
        let mut t = Track::default();
        let left = proc(30, 50, "python.exe");
        let read = |job| Read {
            rollout: Some(RolloutRead { seen_turn: true, completed: 2, len: 40, ..Default::default() }),
            job: Some(job),
            ..Default::default()
        };
        let l = fold(&mut t, &p, read(vec![left.clone()]), 1_000);
        assert!(l.active() && l.background.names == ["python.exe (pid 30)"], "{l:?}");
        // Respawned: a new CLI process with nothing of its own turns yet.
        let again = crate::pty::ActivityProbe { spawned_at_ms: 2, ..probe("rc-late", Provider::Codex) };
        let fresh = Read { job: Some(vec![proc(40, 60, "node.exe")]), ..Default::default() };
        take(&mut t, &again, fresh, 2_000);
        assert!(!t.turned && t.furniture.contains(&crate::procs::ProcRead { pid: 40, started_ms: 60 }));
    }

    #[cfg(windows)]
    #[test]
    fn gui_furniture_is_captured_before_the_first_turn_and_never_seeds_an_app() {
        use crate::procs::testkit::{job_of, suspended_gui, Kids};
        let kids = Kids(vec![suspended_gui(), suspended_gui()]);
        let job = job_of(&kids.0[0]);
        let mut p = probe("rc-app-first", Provider::Codex);
        p.job = Some(job.clone());
        let mut t = Track::default();
        let mut before = Read::default();
        before.read_job(&p, &Default::default(), &t.furniture, t.first_turn_ms, t.turned);
        take(&mut t, &p, before, 1000);
        assert!(t.furniture.iter().any(|p| p.pid == kids.0[0].id()));
        assert!(crate::procs::join(&job, kids.0[1].id()));
        let mut after = codex_read(RolloutRead { completed: 1, first_started_ms: Some(1100), ..Default::default() });
        after.read_job(&p, &Default::default(), &t.furniture, t.first_turn_ms, t.turned);
        assert_eq!(after.job.as_ref().unwrap().len(), 1);
        assert_eq!(after.job.as_ref().unwrap()[0].0.pid, kids.0[0].id());
        assert_eq!(fold(&mut t, &p, after, 2000).status(), "idle");
    }

    #[cfg(windows)]
    #[test]
    fn a_gui_process_joining_the_job_does_not_restart_quiet_time() {
        use crate::procs::testkit::{job_of, suspended_gui, Kids};
        let kids = Kids(vec![suspended_gui(), suspended_gui()]);
        let job = job_of(&kids.0[0]);
        let p = probe("rc-app", Provider::Codex);
        let mut t = Track::default();
        let work = crate::procs::Work::default();
        let read = || Read {
            rollout: Some(RolloutRead { seen_turn: true, completed: 1, ..Default::default() }),
            job: work.helper(&job),
            work: work.clone(),
            ..Default::default()
        };
        assert!(take(&mut t, &p, read(), 1_000));
        assert!(crate::procs::join(&job, kids.0[1].id()));
        assert!(!take(&mut t, &p, read(), 2_000));
        let mut claimed = read();
        claimed.rollout.as_mut().unwrap().shells.push(("1".into(), "build".into(), 1_500));
        assert!(take(&mut t, &p, claimed, 3_000));
        assert_eq!(t.life.background.names, ["build"]);
    }

    /// The board: activity of any kind, a read whose inputs changed with no
    /// session active included, moves the last-activity stamp.
    #[test]
    fn a_change_between_reads_is_activity() {
        let p = probe("rc-sig", Provider::Codex);
        let mut t = Track::default();
        let r = |len| Read {
            rollout: Some(RolloutRead { seen_turn: true, completed: 1, len, ..Default::default() }),
            job: Some(Vec::new()),
            ..Default::default()
        };
        assert!(take(&mut t, &p, r(10), 1_000), "first sight");
        assert!(!take(&mut t, &p, r(10), 2_000), "nothing changed, nothing active");
        assert!(take(&mut t, &p, r(20), 3_000), "its rollout grew: a turn came and went between reads");
    }

    /// The board: one active session, unknown included, keeps it from quiet.
    #[test]
    fn the_board_is_quiet_only_with_nothing_active() {
        let now = std::time::Instant::now();
        let quiet = Life { phase: Phase::Ended, ..Default::default() };
        let b = Summary::of(vec![SessionLife::of("a", quiet.clone()), SessionLife::of("b", Life::default())], now);
        assert_eq!((b.busy, b.waiting, b.idle_since_ms), (1, 0, None));
        let b = Summary::of(vec![SessionLife::of("a", quiet)], now);
        assert!(b.busy == 0 && b.idle_since_ms.is_some() && b.last_activity == Some(now));
    }
}

//! What the disk says of each terminal session, read every few
//! seconds and folded into its record: Claude Code's registry (its status, a
//! background shell included), Codex's rollout and its subagents' rollouts.
//! No process is looked at. Then the board
//! — these records with every helper's (`background::lives`) — goes to power/.
//!
//! A read is no measurement: it settles what a hook missed (Claude Code's
//! registry), and it is the word on a Codex turn's end (its rollout). A
//! screen is looked at only where neither CLI says a word: for Codex's
//! approval dialog, while its rollout says a turn runs, taken only where its
//! status hooks do not deliver; and before the first turn, for a prompt the
//! CLI starts with and for Codex's composer.

use super::*;

/// How often the disk is read.
pub const READ_EVERY: std::time::Duration = std::time::Duration::from_secs(5);
/// The wall clock and the monotonic one may drift apart between two reads by
/// this much before the machine is taken to have slept (Linux's monotonic
/// clock stops in a suspend) or its clock to have been set: either way the
/// quiet window starts over.
const CLOCK_SLACK_MS: i64 = 30_000;
/// How long the composer is found on the screen before it is taken as
/// reached. Codex paints it for a moment as it starts, before the prompt it
/// starts with covers it, and a read may fall in between.
const COMPOSER_STANDS_MS: u64 = 2_000;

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
    /// Claude Code's registry: its turn word, when it last set it, and the
    /// background shells it names. None where no entry is its own for sure.
    registry: Option<(Turn, Option<u64>, u32)>,
    /// The API error the transcript's last line is, looked for only while the
    /// registry says a dialog is up.
    api_error: Option<&'static str>,
    rollout: Option<RolloutRead>,
    /// Codex's subagents at work, by their own rollouts.
    agents: Option<Vec<String>>,
    /// Codex: an approval dialog on its screen while its rollout says a turn runs.
    dialog: bool,
    /// What its screen shows, looked at only before the CLI has spoken of a
    /// turn of this process, and when; None too where it cannot tell just now.
    start: Option<(AtStart, u64)>,
}

/// The time is the look's own: the reads before it in a pass may take long.
fn look_at_start(id: &str) -> Option<(AtStart, u64)> {
    crate::pty::manager().at_start(id).map(|start| (start, now_ms()))
}

/// What the disk says of each of `probes`. The subagents come last, off one
/// listing of each account's rollouts for all its chats: made after every
/// chat's own rollout was read, it holds each subagent begun by a turn that
/// was read as ended.
///
/// Which rollout a chat is on is asked once: its turn and its subagents are of
/// the same conversation. One it is switched to meanwhile (`/new`, `/resume`) is
/// the next pass's: that takes a key, which is activity (pty/control.rs
/// `write_for`), so no power-off is decided on the pass before it.
fn read_all(probes: &[crate::pty::ActivityProbe]) -> Vec<Read> {
    let own: Vec<_> = probes
        .iter()
        .map(|p| (p.provider == Provider::Codex).then(|| crate::codex::session::rollout_for(&codex_live(p))).flatten())
        .collect();
    let mut reads: Vec<Read> = probes.iter().zip(&own).map(|(p, own)| read_on(p, own.clone())).collect();
    let mut listings = crate::codex::session::Listings::default();
    for ((p, own), read) in probes.iter().zip(&own).zip(&mut reads).filter(|((p, _), _)| p.provider == Provider::Codex) {
        read.agents = crate::codex::session::children_at_work(&codex_live(p), own.as_deref(), &mut listings);
    }
    reads
}

/// One session's, its subagents aside (`read_all`), a Codex one's off `own`.
fn read_on(p: &crate::pty::ActivityProbe, own: Option<std::path::PathBuf>) -> Read {
    match p.provider {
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
            let start = if registry.is_none() { look_at_start(&p.id) } else { None };
            Read { registry, api_error, start, ..Default::default() }
        }
        Provider::Codex => {
            let live = codex_live(p);
            let rollout = own.and_then(|own| crate::codex::session::rollout_read(&live, own));
            let working = rollout.as_ref().is_some_and(|r| r.working && !r.unreadable);
            let dialog = working && crate::pty::manager().screen(&p.id).is_some_and(|s| crate::codex::session::approval_on(&s));
            // No rollout until the first turn; a resumed thread's holds only
            // the turns before until then.
            let begun = rollout.as_ref().is_some_and(|r| r.unreadable || r.working || r.completed > 0);
            let start = if begun { None } else { look_at_start(&p.id) };
            Read { rollout, dialog, start, ..Default::default() }
        }
    }
}

/// Folds one read into a session's track. Whether anything it read differs
/// from the read before, or the session is active: activity, either way.
fn take(t: &mut Track, p: &crate::pty::ActivityProbe, r: Read, now: u64) -> bool {
    t.codex = p.provider == Provider::Codex;
    // A respawn (new settings, a resume) is a new CLI: what ran beside the
    // old one's turns went with it.
    if t.spawned_at_ms != 0 && t.spawned_at_ms != p.spawned_at_ms {
        t.agents.clear();
        (t.stop_tasks, t.stop_crons) = (Vec::new(), 0);
        // Its hooks and shells are the new process's to say, and it may have
        // spoken before this first read of it.
        let before = |at: u64| u128::from(at) < p.spawned_at_ms;
        if before(t.hook_at_ms) {
            (t.hook, t.hook_at_ms, t.failed) = (None, 0, None);
        }
        if t.asked.as_ref().is_some_and(|(_, at)| before(*at)) {
            t.asked = None;
        }
        if before(t.prompt_ms) {
            t.prompt_ms = 0;
        }
        if before(t.exited_ms) {
            t.exited_ms = 0;
        }
        (t.end_seen_ms, t.shells_gone) = (0, Default::default());
        (t.start, t.opened, t.composer_ms) = (AtStart::Neither, false, None);
    }
    let disk = r.registry.map(|(turn, _, _)| turn);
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
    let completed = r.rollout.as_ref().filter(|r| !r.unreadable).map(|r| r.completed);
    let len = r.rollout.as_ref().map_or(0, |r| r.len);
    t.rollout = r.rollout;
    t.dialog = r.dialog;
    if let Some((start, at)) = r.start {
        t.composer_ms = (start == AtStart::Prompt).then(|| t.composer_ms.unwrap_or(at));
        t.opened |= t.composer_ms.is_some_and(|since| at.saturating_sub(since) >= COMPOSER_STANDS_MS);
        t.start = match start {
            // A picker over the composer, which stands under it.
            AtStart::Held if t.opened => AtStart::Prompt,
            start => start,
        };
    }
    if let Some(end) = t.rollout.as_ref().and_then(|r| r.last_end_ms) {
        t.end_seen_ms = t.end_seen_ms.max(end);
    }
    if t.codex {
        settle_asked(t);
        settle_exit(t, now);
    }
    // A task `Stop` named goes once the registry, set since, says idle: one
    // ended by hand starts no turn, and so no `Stop` without it. A registry
    // that does not read, or with no time of its own, says nothing, and
    // leaves it to the next `Stop`, as a kind it does not speak for is.
    if !t.codex && matches!(r.registry, Some((Turn::Idle, Some(at), 0)) if at > t.hook_at_ms) {
        t.stop_tasks.retain(|task| !task.in_registry);
    }
    // Codex: the rollout's count is the truth.
    count_on(t, p.spawned_at_ms, completed);
    refold(t, now);
    // Claude Code: `Stop` counts (on_hook). A turn whose end no hook said — a
    // `Stop` missed and the registry's idle believed, a start hook missed and
    // the registry's busy believed, no hooks at all — counts as its record
    // goes from a turn to none; a busy the registry was left at after a
    // `Stop` began no turn, and ends none.
    let busy = matches!(t.life.phase, Phase::Running | Phase::Asking) && !t.held();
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
        let mut agents: Vec<&String> = t.agents.keys().collect();
        agents.sort();
        agents.hash(&mut h);
        (t.turns_ended, t.life.phase as u8, t.life.at_prompt).hash(&mut h);
        h.finish()
    };
    let changed = signature != t.signature;
    t.signature = signature;
    changed || t.life.active()
}

/// One pass over every live session. Serialize the reader, firing recheck
/// and arming report from the probes onward so an older read cannot win.
///
/// The registry, rollouts and transcripts are read outside the state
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
    let reads = read_all(&probes);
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
    sessions.extend(helpers.into_iter().map(|(id, life, unsure)| SessionLife::of_helper(&id, life, unsure)));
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

/// What each tick does before it reads: the diagnostics that need a look now
/// and then, and whether the clocks moved since the `last` one.
fn before_read(last: &mut (std::time::Instant, i64)) {
    crate::diagnostics::cpu_tick();
    crate::diagnostics::keys::watch();
    let (mono, wall) = (last.0.elapsed(), now_ms() as i64 - last.1);
    *last = (std::time::Instant::now(), now_ms() as i64);
    if clock_moved(mono, wall) {
        crate::log::warn("activity", &format!("clocks moved ({mono:?} monotonic, {wall} ms wall); quiet stretch reset"));
        reset_idle();
        crate::power::woke();
    }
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
                before_read(&mut last);
                crate::power::tick(&fresh(), fresh);
            }
        })
        .expect("spawn activity thread");
}

/// The records of terminal sessions none of whose sources has said anything
/// yet, each as a read folds it, the missing evidence made by what the disk
/// does: a session just started (no registry entry, no rollout), a registry
/// entry or a `sessions` folder that will not read, a Codex rollout that
/// holds no turn yet or that will not open. Each is a real read (`read_all`) of
/// files in a folder of the test's own. For the power rule's test that
/// missing evidence never reads as quiet.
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
    };
    let account = |tag: &str| {
        let dir = root.join(tag);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    };
    let read_one = |p: &crate::pty::ActivityProbe| read_all(std::slice::from_ref(p)).remove(0);
    let mut lives = Vec::new();
    let mut folded = |p: &crate::pty::ActivityProbe, r: Read| {
        let mut t = Track::default();
        take(&mut t, p, r, now);
        lives.push(SessionLife::of(&p.id, t.life.clone()));
    };

    // Claude Code: no registry entry yet; an entry that is a folder, which
    // will not read; and a `sessions` that is a file, which will not list.
    let none = probe("claude-none", Provider::Claude, &account("claude-none"), Some(4_001));
    folded(&none, read_one(&none));
    let acct = account("claude-entry");
    std::fs::create_dir_all(acct.join("sessions").join("4002.json")).unwrap();
    let entry = probe("claude-entry", Provider::Claude, &acct, Some(4_002));
    folded(&entry, read_one(&entry));
    let acct = account("claude-dir");
    std::fs::write(acct.join("sessions"), "not a folder").unwrap();
    let dir = probe("claude-dir", Provider::Claude, &acct, Some(4_003));
    folded(&dir, read_one(&dir));

    // Codex: no rollout yet; one with no turn in it; one that will not open.
    let codex_none = probe("codex-none", Provider::Codex, &account("codex"), None);
    folded(&codex_none, read_one(&codex_none));
    let acct = account("codex-rollouts");
    crate::codex::session::cli_rollout_for_test(&acct, now - 30_000, "evidence-empty");
    let blank = probe("codex-blank", Provider::Codex, &acct, None);
    let blank_read = read_one(&blank);
    assert!(blank_read.rollout.as_ref().is_some_and(|r| r.len > 0 && !r.seen_turn && !r.unreadable), "a rollout with no turn in it");
    folded(&blank, blank_read);
    let shut = crate::codex::session::cli_rollout_for_test(&acct, now - 20_000, "evidence-shut");
    let unreadable = probe("codex-shut", Provider::Codex, &acct, None);
    // Found while it reads, then kept from being read.
    assert!(read_one(&unreadable).rollout.is_some_and(|r| !r.unreadable));
    if let Some(_held) = deny_reads(&shut) {
        let r = read_one(&unreadable);
        assert!(r.rollout.as_ref().is_some_and(|r| r.unreadable), "a rollout that will not open says so");
        folded(&unreadable, r);
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tick_records_the_keys_no_cli_answered() {
        let output = crate::diagnostics::keys::unanswered_for_test();
        assert!(!output.was_recorded());
        before_read(&mut (std::time::Instant::now(), now_ms() as i64));
        assert!(output.was_recorded());
    }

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
        }
    }

    fn fold(t: &mut Track, p: &crate::pty::ActivityProbe, r: Read, now: u64) -> Life {
        take(t, p, r, now);
        t.life.clone()
    }

    /// Claude Code's registry, read: its turn word settles the record where
    /// no hook spoke, and a background shell it names keeps an ended turn's
    /// session active (2.1.327's `shell`).
    #[test]
    fn a_claude_registry_read_folds_into_the_record() {
        let p = probe("rc-claude", Provider::Claude);
        let mut t = Track::default();
        assert_eq!(fold(&mut t, &p, Read { ..Default::default() }, 1_000).phase, Phase::Unknown, "no registry yet");
        let busy = || Read { registry: Some((Turn::Busy, Some(1_500), 0)), ..Default::default() };
        assert_eq!(fold(&mut t, &p, busy(), 2_000).phase, Phase::Running);
        let idle = |shells| Read { registry: Some((Turn::Idle, Some(2_500), shells)), ..Default::default() };
        let l = fold(&mut t, &p, idle(1), 3_000);
        assert_eq!((l.phase, l.background.shells, l.turns_ended), (Phase::Ended, 1, 1), "no hooks: a transition counts");
        assert!(l.active());
        assert!(!fold(&mut t, &p, idle(0), 8_000).active());
        // The limit dialog is up and the transcript's last line says why.
        let limit = Read { registry: Some((Turn::Waiting, Some(9_000), 0)), api_error: Some("rate_limit"), ..Default::default() };
        let l = fold(&mut t, &p, limit, 9_500);
        assert_eq!((l.phase, l.outcome, l.limit()), (Phase::Ended, Some(Outcome::UsageLimit), Some("rate_limit")));
        assert!(!l.active());
        let asking = Read { registry: Some((Turn::Waiting, Some(10_000), 0)), ..Default::default() };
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
        let idle = |at| Read { registry: Some((Turn::Idle, Some(at), 0)), ..Default::default() };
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
        let busy = Read { registry: Some((Turn::Busy, Some(2_000), 0)), ..Default::default() };
        assert_eq!(fold(&mut t, &p, busy, 3_000).phase, Phase::Running);
        let busy = Read { registry: Some((Turn::Busy, Some(2_000), 0)), ..Default::default() };
        assert_eq!(fold(&mut t, &p, busy, 3_000 + 10 * STALE_DISK_MS).phase, Phase::Running, "a genuine turn is not aged out");
        let idle = Read { registry: Some((Turn::Idle, Some(900_000), 0)), ..Default::default() };
        let l = fold(&mut t, &p, idle, 900_100);
        assert_eq!((l.phase, l.turns_ended), (Phase::Ended, 1));
        // A busy left over from before a Stop begins no turn, and ends none.
        let mut t = Track { hook: Some(Turn::Idle), hook_at_ms: 1_000, ended_by_hook: true, ..Default::default() };
        let left = || Read { registry: Some((Turn::Busy, Some(500), 0)), ..Default::default() };
        fold(&mut t, &p, left(), 1_500);
        let l = fold(&mut t, &p, left(), 1_500 + STALE_DISK_MS + 1);
        assert_eq!((l.phase, l.turns_ended), (Phase::Ended, 0));
        // It may be a turn the account's own `Stop` hook sent on into a long
        // command, which no hook tells of: the session stays active for as
        // long as the registry says busy, and no longer.
        let l = fold(&mut t, &p, left(), 1_500 + 100 * STALE_DISK_MS);
        assert!(l.background.unlisted && l.active(), "{l:?}");
        let idle = Read { registry: Some((Turn::Idle, Some(900_000), 0)), ..Default::default() };
        assert!(!fold(&mut t, &p, idle, 900_100).active());
        // A turn that died on an error is over, whatever the registry says.
        apply(&mut t, HookEvent::Failed("rate_limit"), 1_000_000);
        fold(&mut t, &p, left(), 1_000_100);
        assert!(!fold(&mut t, &p, left(), 1_000_100 + 2 * STALE_DISK_MS).active());
    }

    /// A background shell holds the PC for as long as Claude Code says it runs,
    /// by its registry's status `shell`, and a task its `Stop` named until the
    /// registry, set since, says idle: one ended by hand starts no turn.
    #[test]
    fn a_claude_shell_holds_while_claude_code_says_it_runs() {
        let p = probe("rc-shell", Provider::Claude);
        let says = |shells, at| Read { registry: Some((Turn::Idle, at, shells)), ..Default::default() };
        // A turn cut off by hand fires no `Stop`: the registry alone says it.
        let mut t = Track { hook: Some(Turn::Idle), hook_at_ms: 1_000, ended_by_hook: true, ..Default::default() };
        let l = fold(&mut t, &p, says(1, Some(1_100)), 2_000);
        assert_eq!((l.phase, l.background.shells, l.active()), (Phase::Ended, 1, true), "a `dev` server on");
        assert!(!fold(&mut t, &p, says(0, Some(2_500)), 3_000).active(), "ended: let go");
        // `Stop` named two.
        let task = |name: &str, in_registry| Task { name: name.into(), in_registry };
        apply(&mut t, HookEvent::IdleWith { tasks: vec![task("Dev server", true), task("Build", true)], crons: 0 }, 4_000);
        for word in [says(0, Some(3_900)), says(0, None), says(1, Some(4_100)), Read::default()] {
            let l = fold(&mut t, &p, word, 5_000);
            assert!(l.active() && l.background.names == ["Dev server", "Build"], "{l:?}");
        }
        let l = fold(&mut t, &p, says(0, Some(6_000)), 6_100);
        assert!(!l.active() && l.background.names.is_empty(), "{l:?}");
        // A cron, or a monitor, the registry may have no word for.
        apply(&mut t, HookEvent::IdleWith { tasks: vec![task("Build", true)], crons: 1 }, 7_000);
        let l = fold(&mut t, &p, says(0, Some(7_100)), 7_200);
        assert_eq!((l.background.shells, l.background.crons, l.active()), (0, 1, true));
        apply(&mut t, HookEvent::IdleWith { tasks: vec![task("Watch CI", false), task("Build", true)], crons: 0 }, 8_000);
        let l = fold(&mut t, &p, says(0, Some(8_100)), 8_200);
        assert!(l.active() && l.background.names == ["Watch CI"], "{l:?}");
        apply(&mut t, HookEvent::Idle, 9_000);
        assert!(!fold(&mut t, &p, says(0, Some(9_100)), 9_200).active(), "the next `Stop` lists none");
    }

    /// A task ends, the turn it starts stops on a usage limit, and the limit's
    /// dialog stays up with nobody there: the tasks of the `Stop` before hold
    /// the PC no more.
    #[test]
    fn a_turn_stopped_on_a_limit_drops_the_tasks_named_before_it() {
        let p = probe("rc-limit-task", Provider::Claude);
        let mut t = Track::default();
        let build = Task { name: "Build".into(), in_registry: true };
        apply(&mut t, HookEvent::IdleWith { tasks: vec![build], crons: 0 }, 1_000);
        // Another error leaves them: the registry goes on to say what runs.
        apply(&mut t, HookEvent::Failed("server_error"), 1_500);
        assert_eq!(t.stop_tasks.len(), 1);
        apply(&mut t, HookEvent::Submitted, 2_000);
        apply(&mut t, HookEvent::Failed("rate_limit"), 3_000);
        let dialog = Read { registry: Some((Turn::Waiting, Some(3_100), 0)), api_error: Some("rate_limit"), ..Default::default() };
        let l = fold(&mut t, &p, dialog, 4_000);
        assert_eq!((l.phase, l.limit(), l.active()), (Phase::Ended, Some("rate_limit"), false), "{l:?}");
    }

    /// Codex: its rollout's own turn boundaries and its count.
    #[test]
    fn a_codex_rollout_read_folds_into_the_record() {
        let p = probe("rc-codex", Provider::Codex);
        let mut t = Track::default();
        assert_eq!(fold(&mut t, &p, Read::default(), 1_000).phase, Phase::Unknown, "no rollout yet: not known");
        assert!(fold(&mut t, &p, Read::default(), 1_500).active(), "and active");
        let l = fold(&mut t, &p, codex_read(RolloutRead { completed: 1, len: 10, ..Default::default() }), 6_000);
        assert_eq!((l.phase, l.turns_ended, l.active()), (Phase::Ended, 1, false), "{l:?}");
        // The rollout found once and not now: not known.
        assert_eq!(fold(&mut t, &p, Read::default(), 8_000).phase, Phase::Unknown);
        let unreadable = Read { rollout: Some(RolloutRead { unreadable: true, ..Default::default() }), ..Default::default() };
        assert_eq!(fold(&mut t, &p, unreadable, 9_000).phase, Phase::Unknown);
    }

    /// A Codex chat's hook, as the hub hands it over: the turn's word, and what
    /// only Codex's hooks say (`hear_codex`).
    fn hook(t: &mut Track, ev: HookEvent, subject: Option<&str>, at: u64) {
        hear_codex(t, &ev, subject.map(str::to_owned), at);
        apply(t, ev, at);
    }

    fn codex_read(r: RolloutRead) -> Read {
        Read { rollout: Some(RolloutRead { seen_turn: true, ..r }), ..Default::default() }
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
        assert_eq!(fold(&mut t, &p, Read::default(), 1_500).phase, Phase::Running);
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
        let shut = Read { rollout: Some(RolloutRead { unreadable: true, ..Default::default() }), ..Default::default() };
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
        let shut = Read { rollout: Some(RolloutRead { unreadable: true, ..Default::default() }), ..Default::default() };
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

    /// Before its first turn Codex writes no rollout and posts no hook, so
    /// its screen alone says whether it waits for the person at a prompt it
    /// starts with or stands at its composer. That is not for the clock or
    /// for a screen in between to say, and once a turn has begun the screen
    /// says nothing any more.
    #[test]
    fn a_codex_chat_before_its_first_turn_goes_by_its_screen() {
        let p = probe("rc-codex-start", Provider::Codex);
        let shows = |start, at| Read { start: Some((start, at)), ..Default::default() };
        let said = |l: Life| (l.status(), l.turn(), l.active(), l.turn_started_ms);
        let mut t = Track::default();
        assert_eq!(
            said(fold(&mut t, &p, shows(AtStart::Neither, 1_000), 1_000)),
            ("busy", Turn::Busy, true, None),
            "not drawn yet: not known"
        );
        assert_eq!(said(fold(&mut t, &p, shows(AtStart::Held, 2_000), 2_000)), ("waiting", Turn::Waiting, true, None));
        assert!(t.held());
        assert_eq!(fold(&mut t, &p, Read::default(), 2_500).status(), "waiting", "a repaint half drawn changes nothing");
        assert_eq!(
            said(fold(&mut t, &p, shows(AtStart::Prompt, 3_000), 3_000)),
            ("idle", Turn::Idle, true, None),
            "idle, and holds the PC"
        );
        assert_eq!(fold(&mut t, &p, shows(AtStart::Held, 3_500), 3_500).status(), "waiting", "a composer painted on the way to a prompt");
        fold(&mut t, &p, shows(AtStart::Prompt, 4_000), 4_000);
        assert_eq!(fold(&mut t, &p, shows(AtStart::Held, 6_500), 6_500).status(), "waiting", "seen once more, and once only");
        fold(&mut t, &p, shows(AtStart::Prompt, 7_000), 7_000);
        fold(&mut t, &p, shows(AtStart::Prompt, 12_000), 12_000);
        assert_eq!(fold(&mut t, &p, shows(AtStart::Held, 17_000), 17_000).status(), "idle", "a picker the person opened");
        assert_eq!(t.turns_ended, 0);
        hook(&mut t, HookEvent::Submitted, None, 18_000);
        assert_eq!(fold(&mut t, &p, shows(AtStart::Prompt, 18_500), 18_500).phase, Phase::Running, "the prompt's hook is the later word");
        // Two looks close together, in passes further apart: one took long.
        let mut t = Track::default();
        fold(&mut t, &p, shows(AtStart::Prompt, 4_500), 1_000);
        fold(&mut t, &p, shows(AtStart::Prompt, 6_100), 6_000);
        assert_eq!(fold(&mut t, &p, shows(AtStart::Held, 11_000), 11_000).status(), "waiting", "by the looks' own time");
        // A turn whose hook never came, by its rollout.
        let mut t = Track::default();
        fold(&mut t, &p, shows(AtStart::Prompt, 1_000), 1_000);
        assert_eq!(fold(&mut t, &p, codex_read(RolloutRead { working: true, ..Default::default() }), 2_000).phase, Phase::Running);
        // A rollout that will not open is no quiet, whatever the screen shows.
        let shut = Read { rollout: Some(RolloutRead { unreadable: true, ..Default::default() }), ..shows(AtStart::Prompt, 3_000) };
        assert_eq!(fold(&mut t, &p, shut, 3_000).status(), "busy");
    }

    /// A resumed Codex thread's rollout says its last turn is over; a prompt
    /// this process starts with waits for the person all the same.
    #[test]
    fn a_resumed_codex_chat_held_at_its_start_waits() {
        let p = probe("rc-codex-resumed", Provider::Codex);
        let read = |start, at| Read { start: Some((start, at)), ..codex_read(RolloutRead::default()) };
        let mut t = Track::default();
        assert_eq!(fold(&mut t, &p, read(AtStart::Held, 1_000), 1_000).phase, Phase::Asking);
        let l = fold(&mut t, &p, read(AtStart::Prompt, 2_000), 2_000);
        assert_eq!((l.phase, l.active(), l.at_prompt), (Phase::Ended, false, false), "its rollout's word, as before");
        fold(&mut t, &p, read(AtStart::Prompt, 7_000), 7_000);
        assert_eq!(fold(&mut t, &p, read(AtStart::Held, 12_000), 12_000).phase, Phase::Ended, "a picker the person opened");
    }

    /// A chat started again under its id before a read has dropped its track:
    /// what the CLI before it said is no word of this one's.
    #[test]
    fn a_chat_held_at_a_restart_waits_whatever_the_cli_before_it_said() {
        for provider in [Provider::Claude, Provider::Codex] {
            let before = probe("rc-restarted", provider);
            let mut t = Track::default();
            let idle = || match provider {
                Provider::Claude => Read { registry: Some((Turn::Idle, Some(2_500), 0)), ..Default::default() },
                Provider::Codex => codex_read(RolloutRead { completed: 1, last_end_ms: Some(3_500), ..Default::default() }),
            };
            fold(&mut t, &before, idle(), 1_000);
            for word in [HookEvent::Failed("rate_limit"), HookEvent::Gone] {
                hook(&mut t, HookEvent::Submitted, None, 2_000);
                hook(&mut t, word, None, 3_000);
            }
            t.failed = Some("rate_limit");
            assert_eq!(fold(&mut t, &before, idle(), 4_000).phase, Phase::Ended, "{provider:?}");
            let ended = t.turns_ended;
            let after = crate::pty::ActivityProbe { spawned_at_ms: 5_000, ..probe("rc-restarted", provider) };
            // A resumed Codex thread's rollout says the turns before are over.
            let rollout = (provider == Provider::Codex).then(RolloutRead::default);
            let held = Read { start: Some((AtStart::Held, 6_000)), rollout, ..Default::default() };
            let l = fold(&mut t, &after, held, 6_000);
            assert_eq!((l.phase, l.active(), t.held(), t.failed), (Phase::Asking, true, true, None), "{provider:?}");
            assert_eq!(l.turns_ended, ended, "{provider:?}: the count goes on");
        }
    }

    /// The new CLI's first hook may come before the first read of it: a turn it
    /// has begun runs, and a permission it asks for waits.
    #[test]
    fn a_restarted_chats_own_hook_outlives_the_first_read_of_it() {
        for provider in [Provider::Claude, Provider::Codex] {
            let before = probe("rc-spoke", provider);
            let after = crate::pty::ActivityProbe { spawned_at_ms: 5_000, ..probe("rc-spoke", provider) };
            for (word, phase) in [(HookEvent::Submitted, Phase::Running), (HookEvent::Waiting, Phase::Asking)] {
                let mut t = Track::default();
                let rollout = || (provider == Provider::Codex).then(RolloutRead::default);
                fold(&mut t, &before, Read { rollout: rollout(), ..Default::default() }, 1_000);
                hook(&mut t, HookEvent::Submitted, None, 2_000);
                hook(&mut t, HookEvent::Idle, None, 3_000);
                hook(&mut t, HookEvent::Submitted, None, 5_100);
                hook(&mut t, word.clone(), None, 5_200);
                let read = Read { start: Some((AtStart::Prompt, 6_000)), rollout: rollout(), ..Default::default() };
                let l = fold(&mut t, &after, read, 6_000);
                assert_eq!((l.phase, t.hook_at_ms, t.unheard()), (phase, 5_200, false), "{provider:?} {word:?}");
            }
        }
    }

    /// Claude Code has no registry entry until its start-up prompts are
    /// answered. Its idle then ends no turn: none was on.
    #[test]
    fn a_claude_chat_held_at_its_start_waits_and_ends_no_turn() {
        let p = probe("rc-claude-start", Provider::Claude);
        let mut t = Track::default();
        assert_eq!(fold(&mut t, &p, Read { start: Some((AtStart::Neither, 1_000)), ..Default::default() }, 1_000).status(), "busy");
        let l = fold(&mut t, &p, Read { start: Some((AtStart::Held, 2_000)), ..Default::default() }, 2_000);
        assert_eq!((l.status(), l.turn_started_ms), ("waiting", None));
        let idle = Read { registry: Some((Turn::Idle, Some(2_500), 0)), ..Default::default() };
        let l = fold(&mut t, &p, idle, 3_000);
        assert_eq!((l.status(), l.active(), l.turns_ended), ("idle", false, 0));
    }

    /// The shells Codex's rollout names, by command: each stands until the
    /// rollout writes its end, and goes with the session at its `SessionEnd`
    /// (settled by the next read).
    #[test]
    fn a_codex_shell_named_by_its_rollout_holds_until_it_ends() {
        let p = probe("rc-codex-shell", Provider::Codex);
        let read = |shells: &[(&str, &str)]| {
            codex_read(RolloutRead {
                completed: 1,
                len: 10,
                shells: shells.iter().map(|(id, n)| (id.to_string(), n.to_string(), 4_000)).collect(),
                ..Default::default()
            })
        };
        let named = [("27586", "exec_command `ping -n 20 127.0.0.1`")];
        let mut t = Track::default();
        for at in [6_000, 7_000, 9_000 + 3 * 24 * 3_600_000] {
            let l = fold(&mut t, &p, read(&named), at);
            assert_eq!((l.phase, l.background.shells, l.active()), (Phase::Ended, 1, true));
            assert_eq!(l.background.names, ["exec_command `ping -n 20 127.0.0.1`"]);
        }
        // Its end written: nothing left.
        assert!(!fold(&mut t, &p, read(&[]), 10_000).active());
        // At `SessionEnd` what it ran goes with it, once a read settles it.
        let mut t = Track { codex: true, ..Default::default() };
        fold(&mut t, &p, read(&named), 6_000);
        hook(&mut t, HookEvent::Gone, None, 6_500);
        refold(&mut t, 6_600);
        assert_eq!(t.life.phase, Phase::Unknown, "exited, not read since");
        assert!(t.life.active());
        assert!(!fold(&mut t, &p, read(&named), 7_000).active());
    }

    /// A rollout that records no process's end (0.169.0's legacy persistence)
    /// leaves a shell's claim standing for as long as the CLI lives, however
    /// long: nothing ends one by the clock. The CLI's exit turns the record
    /// `unknown` until a read taken after it settles it; an id given again to
    /// a later call is another shell.
    #[test]
    fn a_shell_whose_end_is_never_recorded_stands_until_its_cli_exits() {
        let p = probe("rc-codex-legacy", Provider::Codex);
        let read = |since: u64| {
            codex_read(RolloutRead {
                completed: 1,
                len: 10,
                shells: vec![("7".into(), "exec_command `npm run dev`".into(), since)],
                ..Default::default()
            })
        };
        let mut t = Track::default();
        for at in [5_000, 4_000 + 10 * 60_000 + 1, 4_000 + 30 * 24 * 3_600_000] {
            let l = fold(&mut t, &p, read(4_000), at);
            assert!(l.active() && l.background.names == ["exec_command `npm run dev`"], "at {at}: {l:?}");
        }
        // Its CLI exits: not known, whatever the rollout showed last.
        let exit = 4_000 + 31 * 24 * 3_600_000;
        hook(&mut t, HookEvent::Gone, None, exit);
        refold(&mut t, exit + 1);
        assert_eq!(t.life.phase, Phase::Unknown);
        assert!(t.life.active());
        // A read taken before the exit settles nothing.
        assert_eq!(fold(&mut t, &p, read(4_000), exit).phase, Phase::Unknown);
        // The next read, taken after it: the claim goes with the process.
        let l = fold(&mut t, &p, read(4_000), exit + 2);
        assert_eq!((l.phase, l.background.shells), (Phase::Ended, 0), "{l:?}");
        assert!(!l.active());
        // The id again, from a later call: a new shell.
        assert!(fold(&mut t, &p, read(exit + 3), exit + 4).active());
    }

    /// The board: activity of any kind, a read whose inputs changed with no
    /// session active included, moves the last-activity stamp.
    #[test]
    fn a_change_between_reads_is_activity() {
        let p = probe("rc-sig", Provider::Codex);
        let mut t = Track::default();
        let r =
            |len| Read { rollout: Some(RolloutRead { seen_turn: true, completed: 1, len, ..Default::default() }), ..Default::default() };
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

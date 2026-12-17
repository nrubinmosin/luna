//! Snapshot the old generation once, before any new helper can start.
//! helpers.json is rewritten after restore, so preserve unresolved jobs
//! separately until they are seen gone or the container restarts.
use super::*;
use crate::keeper::{self, LastTies, Unfinished};
use keeper::{container_start, stale_start};
use serde_json::Value;
use std::path::Path;

pub(crate) struct Retired {
    pub(super) ties: LastTies,
    pub(super) saved: Vec<Saved>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Pending {
    start: Option<String>,
    account: Option<String>,
    cli: Option<(u32, u64)>,
    job: Option<Unfinished>,
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Waiting {
    #[serde(skip)]
    start: Option<String>,
    pending: Vec<Pending>,
}

impl Waiting {
    fn add(&mut self, account: Option<String>, cli: Option<(u32, u64)>, job: Option<Unfinished>) {
        let pending = Pending { start: self.start.clone(), account, cli, job };
        if !self.pending.contains(&pending) {
            self.pending.push(pending);
        }
    }

    fn unknown(&mut self) {
        self.add(None, None, None);
    }

    pub fn scan(&mut self) {
        self.pending.retain(|p| !p.job.as_ref().map_or_else(|| cli_gone(p.cli), Unfinished::gone));
    }

    pub fn blocks(&self, path: &str) -> bool {
        self.pending.iter().any(|p| p.account.as_deref().is_none_or(|a| a == path))
    }

    #[cfg(test)]
    pub fn any(&self) -> bool {
        !self.pending.is_empty()
    }

    fn collect(&mut self, bytes: &[u8], (ties, left, broken): (LastTies, Vec<Unfinished>, Vec<Option<String>>)) -> Retired {
        let mut saved = Vec::new();
        let mut accounts = HashMap::new();
        match serde_json::from_slice::<Vec<Value>>(bytes) {
            Ok(records) => {
                for v in records {
                    let stale = stale_start(v["containerStart"].as_str(), self.start.as_deref());
                    let account = v["spec"]["accountPath"].as_str().filter(|a| account_path(a)).map(String::from);
                    if let Some(id) = v["id"].as_str() {
                        accounts.insert(id.to_owned(), account.clone());
                    }
                    let Ok(mut s) = serde_json::from_value::<Saved>(v) else {
                        if !stale {
                            self.add(account, None, None);
                        }
                        continue;
                    };
                    if stale {
                        s.cli_gone = true;
                        s.unsure = false;
                        s.cli = None;
                    } else if (s.running || s.unsure)
                        && !s.cli_gone
                        && !ties.confirmed(&s.id)
                        && !left.iter().any(|j| j.id() == s.id)
                        && !cli_gone(s.cli)
                    {
                        self.add(account, s.cli, None);
                    }
                    saved.push(s);
                }
            }
            Err(_) => self.unknown(),
        }
        for job in left {
            self.add(accounts.get(job.id()).cloned().flatten(), None, Some(job));
        }
        for id in broken {
            self.add(id.and_then(|id| accounts.get(&id).cloned().flatten()), None, None);
        }
        Retired { ties, saved }
    }
}

fn account_path(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    if crate::core_volume::root().is_none() {
        return true;
    }
    let Ok(root) = crate::accounts::default_accounts_root() else { return false };
    let Some(name) = Path::new(path).file_name().and_then(|n| n.to_str()) else { return false };
    crate::accounts::validate_name(name).is_ok()
        && [Provider::Claude, Provider::Codex].iter().any(|p| root.join(p.accounts_dir()).join(name).to_str() == Some(path))
}

fn recover(
    path: &Path,
    helpers: &Path,
    start: Option<String>,
    retire: impl FnOnce(Option<&str>) -> (LastTies, Vec<Unfinished>, Vec<Option<String>>),
    persist: impl FnOnce(&Path, &[u8]) -> std::io::Result<()>,
) -> (Retired, Waiting) {
    use crate::secret::read_private;
    let mut waiting = match read_private(path, 4 << 20) {
        Ok(None) => Waiting::default(),
        result => result.ok().flatten().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_else(|| {
            let mut w = Waiting { start: start.clone(), ..Waiting::default() };
            w.unknown();
            w
        }),
    };
    // A previous launch may have failed to publish recovery state
    // before new jobs started. No snapshot-wide generation is authoritative.
    waiting.pending.retain(|p| !stale_start(p.start.as_deref(), start.as_deref()));
    waiting.start = start;
    let bytes = match std::fs::read(helpers) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => b"[]".to_vec(),
        Err(_) => {
            waiting.unknown();
            Vec::new()
        }
    };
    let jobs = retire(waiting.start.as_deref());
    let retired = waiting.collect(&bytes, jobs);
    waiting.scan();
    let persisted = serde_json::to_vec(&waiting).map_err(std::io::Error::other).and_then(|b| persist(path, &b));
    if persisted.is_err() {
        waiting.unknown();
        crate::log::warn("background", "Could not save guest job recovery status");
    }
    (retired, waiting)
}

static WAITING: std::sync::LazyLock<Mutex<Waiting>> = std::sync::LazyLock::new(Default::default);

pub(crate) fn blocks_guest_account(path: &str) -> bool {
    let mut waiting = WAITING.lock().unwrap_or_else(|e| e.into_inner());
    waiting.scan();
    waiting.blocks(path)
}

pub(crate) fn retire_guest() -> Retired {
    let (retired, waiting) = recover(
        &crate::paths::data_dir().join("guest-retirement.json"),
        &saved_file(),
        container_start(),
        keeper::retire_guest,
        crate::secret::write_private_synced,
    );
    *WAITING.lock().unwrap_or_else(|e| e.into_inner()) = waiting;
    retired
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::background::testkit::with_lines;
    use crate::secret::write_private_synced;
    use serde_json::json;
    use std::fs;

    #[test]
    fn unreadable_and_partial_records_block_only_what_they_can_affect() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("helpers.json");
        let state = root.path().join("recovery");
        let run = |id: &str| recover(&state, &file, Some(id.into()), |_| Default::default(), write_private_synced);
        let mut valid = with_lines(false);
        valid.queue = Some(Vec::new());
        valid.running = false;
        valid.spec.account_path = "good".into();
        fs::write(&file, json!([valid,{"id":"bad","spec":{"accountPath":"bad"}}]).to_string()).unwrap();
        let (retired, waiting) = run("first");
        assert_eq!(retired.saved.len(), 1);
        assert!(waiting.blocks("bad") && !waiting.blocks("good"));
        fs::write(&file, "[]").unwrap();
        assert!(run("first").1.blocks("bad"), "restore may replace the old snapshot");
        fs::write(&file, "{").unwrap();
        assert!(run("first").1.blocks("good"));
        fs::write(&file, "[]").unwrap(); // restore replaces the torn snapshot
        assert!(!run("second").1.any());
        assert!(!run("second").1.any(), "an immediate crash must not revive stale evidence");
        fs::write(&file, "[{}]").unwrap();
        assert!(run("second").1.blocks("good"));
    }

    #[test]
    fn pre_spawn_crash_and_reused_pid_only_hold_this_container_start() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("helpers.json");
        let state = root.path().join("recovery");
        let mut record = with_lines(false);
        record.queue = Some(Vec::new());
        record.container_start = Some("first".into());
        record.cli = None;
        record.spec.account_path = "a".into();
        let mut other = with_lines(false);
        other.queue = Some(Vec::new());
        other.container_start = Some("first".into());
        other.id = "second".into();
        other.spec.account_path = "b".into();
        let pid = std::process::id();
        other.cli = Some((pid, keeper::inspect_start(pid as i32).unwrap().unwrap()));
        fs::write(&file, json!([record, other]).to_string()).unwrap();
        let run = |id: &str| recover(&state, &file, Some(id.into()), |_| Default::default(), write_private_synced);
        let (retired, waiting) = run("first");
        assert_eq!(retired.saved.len(), 2);
        assert!(waiting.blocks("a") && waiting.blocks("b") && !waiting.blocks("c"));
        let (retired, waiting) = run("second");
        assert!(!waiting.any());
        assert!(retired.saved.iter().all(|s| s.cli_gone && s.cli.is_none() && !s.unsure));
    }

    #[test]
    fn failed_retirement_write_cannot_mark_new_jobs_stale_after_a_second_crash() {
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join("recovery");
        let file = root.path().join("helpers.json");
        // Even a legacy summary still naming A cannot clear a B record.
        write_private_synced(&state, br#"{"start":"A","pending":[{"start":"A","account":"old"}]}"#).unwrap();
        let (_, held) = recover(&state, &file, Some("B".into()), |_| Default::default(), |_, _| Err(std::io::Error::other("disk full")));
        assert!(held.any());
        let mut current = with_lines(false);
        current.queue = Some(Vec::new());
        current.container_start = Some("B".into());
        current.spec.account_path = "current".into();
        current.cli = None;
        fs::write(&file, json!([current, {"containerStart":"A","spec":{"accountPath":"old"}}]).to_string()).unwrap();
        let (jobs, held) = recover(
            &state,
            &file,
            Some("B".into()),
            |start| {
                assert_eq!(start, Some("B"));
                Default::default()
            },
            write_private_synced,
        );
        assert!(held.blocks("current") && !held.blocks("old"));
        assert!(!jobs.saved[0].cli_gone);
    }

    #[test]
    fn a_later_scan_releases_only_confirmed_jobs() {
        let mut waiting = Waiting::default();
        waiting.add(Some("one".into()), Some((0x3fff_fffc, 1)), None);
        waiting.add(Some("two".into()), None, None);
        assert!(waiting.blocks("one"));
        waiting.scan();
        assert!(!waiting.blocks("one") && waiting.blocks("two"));
        assert!(container_start().is_some());
    }
}

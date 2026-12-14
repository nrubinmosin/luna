//! A view of job membership for liveness only. A CLI's own task reports
//! are folded separately. Cleanup and job handoff always use the raw list.

use super::{Job, ProcRead};
#[cfg(windows)]
use std::collections::{HashMap, HashSet};

type Processes = Vec<(ProcRead, String)>;

/// Share the two machine-wide snapshots across one pass, taking neither
/// until a job has a candidate. Ignore pids born since a snapshot began.
#[derive(Default)]
pub(crate) struct Desktop {
    #[cfg(windows)]
    windows: std::cell::OnceCell<(u64, HashSet<u32>)>,
    #[cfg(windows)]
    edges: std::cell::OnceCell<(u64, Option<Vec<(u32, u32)>>)>,
}

/// One generation of a chat or one helper job. Cloned so the OS reads
/// don't hold the activity or helper registry locks.
#[derive(Clone, Default)]
pub(crate) struct Work {
    #[cfg(windows)]
    history: std::sync::Arc<std::sync::Mutex<History>>,
}

#[cfg(windows)]
#[derive(Default)]
struct History {
    apps: HashMap<ProcRead, super::Pin>,
    console: HashSet<ProcRead>,
}

impl Work {
    pub(crate) fn below(&self, desktop: &Desktop, pid: u32, since: u64) -> Option<Processes> {
        let mut all = self.read(desktop, None, Some(pid), |p| p.started_ms >= since)?;
        all.retain(|(p, _)| p.started_ms >= since);
        Some(all)
    }

    pub(crate) fn helper(&self, job: &Job) -> Option<Processes> {
        self.read(&Desktop::default(), Some(job), None, |_| true)
    }

    pub(crate) fn read(
        &self,
        desktop: &Desktop,
        job: Option<&Job>,
        root: Option<u32>,
        eligible: impl Fn(&ProcRead) -> bool,
    ) -> Option<Processes> {
        #[cfg(not(windows))]
        {
            let _ = (desktop, eligible);
            super::in_job(job, root)
        }
        #[cfg(windows)]
        {
            let mut history = self.history.lock().unwrap_or_else(|e| e.into_inner());
            // A live member whose identity won't read leaves the job unknown.
            let mut all = match job {
                Some(job) => super::imp::list_for_exit(job, root.unwrap_or(0))?,
                None => match root {
                    Some(pid) => {
                        let (_, edges) = desktop.edges.get_or_init(|| (crate::throttle::now_ms(), super::imp::parents()));
                        super::imp::walk(pid, edges.as_deref()?)?
                    }
                    None => Vec::new(),
                },
            };
            all.retain(|(_, name)| !super::is_furniture(name));
            history.filter(desktop, &mut all, eligible);
            Some(all)
        }
    }
}

#[cfg(any(windows, test))]
pub(super) fn visual_studio_batch(command: &str) -> bool {
    command.replace('"', "").split_ascii_whitespace().any(|arg| {
        arg.strip_prefix(['/', '-'])
            .is_some_and(|option| ["build", "rebuild", "clean", "deploy"].iter().any(|name| option.eq_ignore_ascii_case(name)))
    })
}

/// These GUI images also run scripts and builds without an interactive
/// desktop. Treat them like console programs even if they show a window.
#[cfg(any(windows, test))]
fn batch_host(name: &str, visual_studio_build: impl FnOnce() -> Option<bool>) -> bool {
    let name = name.to_ascii_lowercase();
    match name.strip_suffix(".exe").unwrap_or(&name) {
        "pythonw" | "javaw" | "wscript" | "cscript" | "mshta" => true,
        "devenv" => visual_studio_build().unwrap_or(true),
        _ => false,
    }
}

#[cfg(windows)]
impl History {
    fn filter(&mut self, desktop: &Desktop, all: &mut Processes, eligible: impl Fn(&ProcRead) -> bool) {
        use super::imp;
        let candidates: Vec<_> = all.iter().map(|(p, _)| *p).filter(eligible).collect();
        if candidates.is_empty() {
            *self = Self::default();
            return;
        }
        let now = crate::throttle::now_ms;
        let (at, windows) = desktop.windows.get_or_init(|| (now(), imp::app_windows().unwrap_or_default()));
        self.console.retain(|p| candidates.contains(p));
        let mut seeds = HashSet::new();
        let mut pins = HashMap::new();
        for (p, name) in all.iter().filter(|(p, _)| candidates.contains(p)) {
            if self.apps.contains_key(p) {
                seeds.insert(p.pid);
                continue;
            }
            let Some(pin) = super::Pin::verified(*p) else { continue };
            if batch_host(name, || pin.visual_studio_build()) {
                pins.insert(*p, pin);
                continue;
            }
            if p.started_ms < *at && windows.contains(&p.pid) {
                seeds.insert(p.pid);
            } else if !self.console.contains(p) {
                match pin.gui() {
                    Some(true) => {
                        seeds.insert(p.pid);
                    }
                    Some(false) => {
                        self.console.insert(*p);
                    }
                    None => {} // Retry unreadable images next time.
                }
            }
            pins.insert(*p, pin);
        }
        let mut reads: Vec<_> = candidates.iter().copied().filter(|p| pins.contains_key(p) || self.apps.contains_key(p)).collect();
        // Keep a previous parent's handle until the next successful walk.
        // Windows cannot reuse its pid while pinned. An exited parent can
        // therefore still vouch for a child first seen on this pass.
        let mut complete = reads.len() == candidates.len();
        if seeds.len() < reads.len() && (!seeds.is_empty() || !self.apps.is_empty()) {
            let (at, edges) = desktop.edges.get_or_init(|| (now(), imp::parents()));
            if let Some(edges) = edges {
                // A snapshot shared with an earlier job may predate a new
                // child. Its parent must still be pinned for the next walk.
                complete &= reads.iter().all(|p| p.started_ms < *at);
                let births: HashMap<_, _> = reads.iter().map(|p| (p.pid, p.started_ms)).collect();
                let mut departed = HashMap::new();
                for (p, pin) in self.apps.iter().filter(|(p, _)| !births.contains_key(&p.pid)) {
                    seeds.insert(p.pid);
                    reads.push(*p);
                    departed.insert(p.pid, pin);
                }
                let edges: Vec<_> = edges
                    .iter()
                    .copied()
                    .filter(|(pid, parent)| {
                        births.get(pid).is_some_and(|birth| birth < at && departed.get(parent).is_none_or(|pin| pin.could_spawn(*birth)))
                    })
                    .collect();
                seeds = super::shown(&reads, &seeds, &edges);
            } else {
                complete = false;
            }
        }
        if complete {
            self.apps.retain(|p, _| candidates.contains(p));
        }
        self.apps.extend(pins.into_iter().filter(|(p, _)| seeds.contains(&p.pid)));
        all.retain(|(p, _)| !self.apps.contains_key(p));
    }
}

/// PE32 and PE32+ put Subsystem at the same offset. Bound both the seek
/// and the reads, even for an image replaced since the process started.
#[cfg(any(windows, test))]
pub(super) fn gui_image(mut file: impl std::io::Read + std::io::Seek) -> Option<bool> {
    let mut dos = [0; 64];
    file.read_exact(&mut dos).ok()?;
    let offset = u32::from_le_bytes(dos[60..].try_into().ok()?);
    if &dos[..2] != b"MZ" || !(64..=1_048_576).contains(&offset) {
        return None;
    }
    file.seek(std::io::SeekFrom::Start(offset.into())).ok()?;
    let mut header = [0; 24 + 70];
    file.read_exact(&mut header).ok()?;
    let word = |i: usize| u16::from_le_bytes([header[i], header[i + 1]]);
    if &header[..4] != b"PE\0\0" || word(20) < 70 || !matches!(word(24), 0x10b | 0x20b) {
        return None;
    }
    Some(word(24 + 68) == 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn batch_hosts_are_work_even_with_gui_images() {
        for name in ["PythonW.exe", "javaw", "wscript.exe", "cscript", "mshta.exe"] {
            assert!(batch_host(name, || panic!("only query Visual Studio")));
        }
        for prefix in ["/", "-"] {
            for action in ["Build", "REBUILD", "clean", "Deploy"] {
                let command = format!(r#"devenv.exe "Example Project.sln" "{prefix}{action}" Release"#);
                assert!(batch_host("devenv.exe", || Some(visual_studio_batch(&command))), "{command}");
            }
        }
        assert!(batch_host("devenv.exe", || None));
        for command in ["devenv.exe build.sln", "devenv.exe /builds", "devenv.exe --deploy", "devenv.exe /edit file"] {
            assert!(!batch_host("devenv.exe", || Some(visual_studio_batch(command))), "{command}");
        }
        assert!(!batch_host("Docker Desktop.exe", || None));
    }

    #[test]
    fn only_a_readable_gui_header_identifies_an_app() {
        let mut bytes = vec![0u8; 64 + 24 + 70];
        let read = |b: &[u8]| gui_image(Cursor::new(b));
        assert_eq!(read(&bytes), None);
        bytes[..2].copy_from_slice(b"MZ");
        bytes[60] = 64;
        bytes[64..68].copy_from_slice(b"PE\0\0");
        bytes[84] = 70;
        bytes[156] = 2;
        assert_eq!(read(&bytes), None);
        for magic in [0x10bu16, 0x20b] {
            bytes[88..90].copy_from_slice(&magic.to_le_bytes());
            bytes[156] = 3;
            assert_eq!(read(&bytes), Some(false));
            bytes[156] = 2;
            assert_eq!(read(&bytes), Some(true));
        }
        assert_eq!(read(&bytes[..157]), None);
        bytes[84] = 69;
        assert_eq!(read(&bytes), None);
        bytes[84] = 70;
        bytes[64] = 0;
        assert_eq!(read(&bytes), None);
        bytes[63] = 255;
        assert_eq!(read(&bytes), None);
    }

    #[test]
    fn docker_tree_includes_console_descendants_but_neither_siblings_nor_missing_links() {
        let reads: Vec<_> = [(1, 10), (2, 20), (3, 30), (4, 30), (5, 40), (6, 40), (7, 5)]
            .into_iter()
            .map(|(pid, started_ms)| ProcRead { pid, started_ms })
            .collect();
        // Desktop -> backend -> backend -> build. 4 is a console server
        // the GUI started, 5 an independent server, 6 has a missing parent,
        // and 7 predates the launcher (reused parent pid).
        let apps = super::super::shown(&reads, &[1].into(), &[(3, 2), (2, 1), (4, 3), (5, 0), (6, 8), (7, 1)]);
        assert_eq!(apps, [1, 2, 3, 4].into());
    }

    #[cfg(windows)]
    #[test]
    fn console_runner_still_counts_with_a_gui_child() {
        use crate::procs::testkit::{isolated, suspended_gui, Kids};
        if !isolated("procs::work::tests::console_runner_still_counts_with_a_gui_child") {
            return;
        }
        let pid = std::process::id();
        let job = crate::procs::adopt(pid).unwrap();
        let kids = Kids(vec![suspended_gui()]);
        assert!(crate::procs::left_in(&job).unwrap().iter().any(|(p, _)| p.pid == kids.0[0].id()));
        let left = Work::default().helper(&job).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].0.pid, pid);
    }

    #[cfg(windows)]
    #[test]
    fn hidden_window_and_exited_parent_are_remembered_only_by_verified_identity() {
        use crate::procs::testkit::{idler, Kids};
        let mut kids = Kids(vec![idler(30), idler(30)]);
        let process = |pid| ProcRead { pid, started_ms: super::super::started_of(pid).unwrap() };
        let parent = process(kids.0[0].id());
        let child = process(kids.0[1].id());
        assert_eq!(super::super::Pin::verified(parent).unwrap().visual_studio_build(), Some(false));
        let parent_read = || vec![(parent, "launcher.exe".into())];
        let desktop = |visible: bool| Desktop {
            windows: (u64::MAX, if visible { [parent.pid].into() } else { HashSet::new() }).into(),
            edges: (u64::MAX, Some(vec![(child.pid, parent.pid)])).into(),
        };
        let mut history = History::default();
        let mut all = parent_read();
        history.filter(&desktop(true), &mut all, |_| false);
        assert_eq!(all, parent_read(), "furniture cannot seed the tree");
        history.filter(&desktop(true), &mut all, |_| true);
        assert!(all.is_empty());
        all = parent_read();
        history.filter(&desktop(false), &mut all, |_| true);
        assert!(all.is_empty(), "now hidden");
        kids.0[0].kill().unwrap();
        kids.0[0].wait().unwrap();
        let stale_edges = [(parent.pid, child.pid)];
        assert!(super::super::imp::walk(child.pid, &stale_edges).unwrap().is_empty(), "exited between snapshot and walk");
        all = vec![(child, "server.exe".into())];
        let stale = Desktop { edges: (child.started_ms, Some(Vec::new())).into(), ..desktop(false) };
        history.filter(&stale, &mut all, |_| true);
        assert_eq!(all.len(), 1, "too early to tell");
        history.filter(&desktop(false), &mut all, |_| true);
        assert!(all.is_empty(), "child discovered after exit");
        all = vec![(child, "server.exe".into())];
        history.filter(&Desktop::default(), &mut all, |_| true);
        assert!(all.is_empty(), "survives its parent");
        all = vec![(ProcRead { started_ms: child.started_ms + 1, ..child }, "new.exe".into())];
        history.filter(&desktop(false), &mut all, |_| true);
        assert_eq!(all.len(), 1, "same pid alone proves nothing");
    }
}

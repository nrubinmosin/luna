//! A window can recover the outcome of an accepted operation from its core.
use super::{update::Progress, EnvironmentId, EnvironmentName};
use serde::Serialize;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    serial: u64,
    id: Option<EnvironmentId>,
    name: EnvironmentName,
    phase: Progress,
    result: Option<Result<(), String>>,
    canceled_download: bool,
    reported: bool,
    #[serde(skip)]
    canceled: Arc<AtomicBool>,
}

#[derive(Default)]
pub(super) struct Work {
    serial: u64,
    entries: Vec<Status>,
}

static WORK: Mutex<Work> = Mutex::new(Work { serial: 0, entries: Vec::new() });
const CANCELED: &str = "The environment image download was canceled.";

impl Work {
    fn begin(&mut self, id: Option<EnvironmentId>, name: EnvironmentName, phase: Progress) -> Result<Operation, String> {
        if self.entries.iter().any(|entry| entry.id == id && entry.result.is_none()) {
            return Err(
                if id.is_none() { "An environment is already being created." } else { "The environment is under maintenance." }.into()
            );
        }
        self.entries.retain(|entry| entry.id != id);
        self.serial += 1;
        let canceled = Arc::new(AtomicBool::new(false));
        self.entries.push(Status {
            serial: self.serial,
            id,
            name,
            phase,
            result: None,
            canceled_download: false,
            reported: false,
            canceled: canceled.clone(),
        });
        Ok(Operation { serial: self.serial, canceled })
    }

    fn entry(&mut self, serial: u64) -> &mut Status {
        self.entries.iter_mut().find(|entry| entry.serial == serial).expect("active work is retained")
    }

    fn cancel(&mut self, serial: u64) -> bool {
        if let Some(entry) = self.entries.iter_mut().find(|entry| {
            entry.serial == serial
                && entry.id.is_none()
                && entry.result.is_none()
                && matches!(entry.phase, Progress::PullingImage | Progress::CancelingPull)
        }) {
            entry.canceled.store(true, Ordering::Release);
            entry.phase = Progress::CancelingPull;
            true
        } else {
            false
        }
    }

    fn forget(&mut self, id: &EnvironmentId, name: Option<&EnvironmentName>) {
        let of_it = |entry: &Status| entry.id.as_ref().map_or(name == Some(&entry.name), |target| target == id);
        self.entries.retain(|entry| entry.result.is_none() || !of_it(entry));
    }

    fn report(&mut self, serial: u64) {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.serial == serial && entry.result.is_some()) {
            entry.reported = true;
        }
    }
}

fn lock() -> std::sync::MutexGuard<'static, Work> {
    WORK.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn snapshot() -> serde_json::Value {
    serde_json::json!(lock().entries)
}

pub(super) fn cancel_create(serial: u64) -> bool {
    lock().cancel(serial)
}

pub(super) fn report(serial: u64) {
    lock().report(serial);
}

pub(super) fn active(id: &EnvironmentId, name: &EnvironmentName) -> bool {
    lock().entries.iter().any(|entry| entry.result.is_none() && entry.id.as_ref().map_or(entry.name == *name, |target| target == id))
}

pub(super) struct Operation {
    serial: u64,
    canceled: Arc<AtomicBool>,
}

struct Settlement(u64);

impl Drop for Settlement {
    fn drop(&mut self) {
        if std::thread::panicking() {
            if let Some(entry) = lock().entries.iter_mut().find(|entry| entry.serial == self.0) {
                entry.result.get_or_insert_with(|| Err("The environment operation stopped unexpectedly.".into()));
            }
        }
    }
}

impl Operation {
    pub(super) fn run<T>(
        id: Option<EnvironmentId>,
        name: EnvironmentName,
        phase: Progress,
        run: impl FnOnce(&Self) -> Result<T, String>,
    ) -> Result<serde_json::Value, String> {
        let operation = lock().begin(id, name, phase)?;
        let _settlement = Settlement(operation.serial);
        let result = run(&operation).map_err(super::control::in_words);
        let mut work = lock();
        let entry = work.entry(operation.serial);
        entry.canceled_download = result.as_ref().is_err_and(|why| why == CANCELED);
        entry.result = Some(result.as_ref().map(|_| ()).map_err(|why| why.chars().take(1000).collect()));
        Ok(serde_json::json!({"work":entry,"canceledDownload":entry.canceled_download}))
    }

    pub(super) fn phase(&self, phase: Progress) {
        lock().entry(self.serial).phase = phase;
    }

    pub(super) fn pull<T>(&self, run: impl FnOnce(&AtomicBool) -> Result<T, String>) -> Result<T, String> {
        self.phase(Progress::PullingImage);
        let result = run(&self.canceled);
        // Check under the same lock as Cancel so it cannot succeed after
        // provisioning has been cleared to create Docker resources.
        let mut work = lock();
        if self.canceled.load(Ordering::Acquire) {
            Err(CANCELED.into())
        } else {
            work.entry(self.serial).phase = if result.is_ok() { Progress::Creating } else { Progress::CheckingImage };
            result
        }
    }
}

/// The environment is gone: so is what is known of its work, and of the
/// making that failed under its name, which had no ID yet.
pub(super) fn forget(id: &EnvironmentId, name: Option<&EnvironmentName>) {
    lock().forget(id, name);
}

#[test]
fn create_cancellation_is_bound_to_the_active_download() {
    let mut work = Work::default();
    let name = || EnvironmentName::try_from("work".to_owned()).unwrap();
    let first = work.begin(None, name(), Progress::CheckingImage).unwrap();
    work.report(first.serial);
    assert!(!work.entry(first.serial).reported);
    assert!(!work.cancel(first.serial));
    assert!(work.begin(None, name(), Progress::CheckingImage).is_err());
    let target = EnvironmentId::try_from("b".repeat(32)).unwrap();
    let replacement = work.begin(Some(target.clone()), name(), Progress::Replacing).unwrap();
    assert!(work.begin(Some(target), name(), Progress::Restoring).is_err());
    assert!(!work.cancel(replacement.serial));
    work.entry(first.serial).phase = Progress::Creating;
    assert!(!work.cancel(first.serial));
    assert!(!first.canceled.load(Ordering::Acquire));
    work.entry(first.serial).phase = Progress::PullingImage;
    assert!(work.cancel(first.serial));
    assert!(first.canceled.load(Ordering::Acquire));
    assert!(!replacement.canceled.load(Ordering::Acquire));
    work.entry(first.serial).result = Some(Err(CANCELED.into()));
    let newer = work.begin(None, name(), Progress::PullingImage).unwrap();
    assert!(!work.cancel(first.serial));
    assert!(!newer.canceled.load(Ordering::Acquire));
}

#[test]
fn a_failed_making_is_forgotten_with_its_environment() {
    let mut work = Work::default();
    let name = |name: &str| EnvironmentName::try_from(name.to_owned()).unwrap();
    let id = EnvironmentId::try_from("b".repeat(32)).unwrap();
    let serials = |work: &Work| work.entries.iter().map(|entry| entry.serial).collect::<Vec<_>>();
    let making = work.begin(None, name("work"), Progress::Creating).unwrap();
    work.forget(&id, Some(&name("work")));
    assert_eq!(serials(&work), [making.serial], "it is still being made");
    work.entry(making.serial).result = Some(Err("No room.".into()));
    work.forget(&id, Some(&name("docs")));
    work.forget(&id, None);
    assert_eq!(serials(&work), [making.serial], "another environment went");
    let update = work.begin(Some(id.clone()), name("work"), Progress::Replacing).unwrap();
    work.entry(update.serial).result = Some(Ok(()));
    work.forget(&id, Some(&name("work")));
    assert!(work.entries.is_empty());
}

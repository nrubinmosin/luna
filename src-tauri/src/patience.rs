//! Work waited for only so long: a read of a disk that may not answer, on a
//! thread of its own. No thread stuck in a read can be ended, so what is
//! bounded is how many there may be.

use std::collections::HashMap;
use std::sync::{mpsc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// The threads one kind of work may have at once in one account folder, those
/// that are stuck among them: a drive that does not answer leaves the others
/// theirs. In ordinary use each is through in a moment, and one past the bound
/// gets its turn.
const THREADS: usize = 4;

/// One kind of work, with the threads it has now in each folder it has any in.
pub(crate) struct Patience {
    name: &'static str,
    running: Mutex<Option<HashMap<String, usize>>>,
    ended: Condvar,
}

/// One of a folder's threads, given back however its work ends.
struct Turn(&'static Patience, String);

impl Drop for Turn {
    fn drop(&mut self) {
        let mut running = self.0.running.lock().unwrap_or_else(|e| e.into_inner());
        let running = running.get_or_insert_default();
        if let Some(threads) = running.get_mut(&self.1) {
            *threads -= 1;
            if *threads == 0 {
                running.remove(&self.1);
            }
        }
        // Whoever waits may wait on another folder.
        self.0.ended.notify_all();
    }
}

impl Patience {
    pub(crate) const fn new(name: &'static str) -> Patience {
        Patience { name, running: Mutex::new(None), ended: Condvar::new() }
    }

    /// What `work` in the account folder `account` gives within `limit`, on a
    /// thread that goes on after it. None where it is late, and where every
    /// thread of the folder is taken for all of `limit`: `work` is not begun
    /// then.
    pub(crate) fn within<T: Send + 'static>(
        &'static self,
        account: &str,
        limit: Duration,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        let deadline = Instant::now() + limit;
        let turn = self.turn(account, limit)?;
        let (tell, told) = mpsc::channel();
        std::thread::Builder::new()
            .name(self.name.into())
            .spawn(move || {
                let _turn = turn;
                let _ = tell.send(work());
            })
            .ok()?;
        told.recv_timeout(deadline.saturating_duration_since(Instant::now())).ok()
    }

    fn turn(&'static self, account: &str, limit: Duration) -> Option<Turn> {
        let running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        let full =
            |running: &mut Option<HashMap<String, usize>>| running.as_ref().and_then(|r| r.get(account)).is_some_and(|n| *n >= THREADS);
        let (mut running, _) = self.ended.wait_timeout_while(running, limit, full).unwrap_or_else(|e| e.into_inner());
        if full(&mut running) {
            return None;
        }
        *running.get_or_insert_default().entry(account.to_owned()).or_default() += 1;
        Some(Turn(self, account.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHORT: Duration = Duration::from_millis(50);
    const LONG: Duration = Duration::from_secs(10);

    #[test]
    fn work_that_does_not_end_is_not_waited_for() {
        static WORK: Patience = Patience::new("patience-late");
        let (end, ended) = mpsc::channel::<()>();
        let began = Instant::now();
        assert_eq!(WORK.within("slow", SHORT, move || ended.recv().is_ok()), None);
        assert!(began.elapsed() < LONG);
        drop(end);
        assert_eq!(WORK.within("slow", LONG, || 1), Some(1));
    }

    /// Work that is stuck takes no more than its folder's threads, however often
    /// it is asked for, and none of another's; one that gets through gives its
    /// thread to the next.
    #[test]
    fn stuck_work_takes_no_more_threads_than_its_bound() {
        static WORK: Patience = Patience::new("patience-stuck");
        let mut stuck = Vec::new();
        for _ in 0..THREADS {
            let (end, ended) = mpsc::channel::<()>();
            stuck.push(end);
            assert_eq!(WORK.within("stuck", Duration::from_millis(1), move || ended.recv().is_ok()), None);
        }
        assert_eq!(WORK.running.lock().unwrap().as_ref().unwrap()["stuck"], THREADS);
        assert_eq!(WORK.within("well", LONG, || 1), Some(1), "a folder that answers has threads of its own");
        let begun = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let theirs = begun.clone();
        assert_eq!(WORK.within("stuck", SHORT, move || theirs.store(true, std::sync::atomic::Ordering::SeqCst)), None);
        assert!(!begun.load(std::sync::atomic::Ordering::SeqCst), "no thread was left to begin it on");
        drop(stuck.pop());
        assert_eq!(WORK.within("stuck", LONG, || 1), Some(1), "one through lets the next in");
        drop(stuck);
        for _ in 0..THREADS * 2 {
            assert_eq!(WORK.within("stuck", LONG, || 1), Some(1));
        }
    }
}

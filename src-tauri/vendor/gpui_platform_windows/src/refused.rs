//! luna patch (8): the tasks and timers the thread pool refuses, short of
//! memory or handles. Upstream leaks them: what they hold stays until the
//! process ends, and whoever awaits one waits for good. Here a few workers run
//! them from one queue ordered by time, started at the first refusal and kept.
//! Where no worker can be started either, the tasks stay in the queue and every
//! later dispatch tries again. A task is never dropped, since that would make
//! its awaiter panic. Priorities are not kept.

use std::{
    cmp::Reverse,
    collections::BinaryHeap,
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use gpui::RunnableVariant;

use crate::WindowsDispatcher;

/// More than one, so that a task that takes long holds up neither the others
/// nor the timers.
const WORKERS: usize = 4;

/// A due time past what an `Instant` can say.
const NEVER: Duration = Duration::from_secs(100 * 365 * 24 * 60 * 60);

pub(crate) static REFUSED: RefusedTasks = RefusedTasks::new(start_worker);

pub(crate) struct RefusedTasks {
    state: Mutex<State>,
    changed: Condvar,
    /// Tasks wait and there is no worker.
    stranded: AtomicBool,
    start: fn(&'static RefusedTasks) -> io::Result<()>,
}

struct State {
    queue: BinaryHeap<Reverse<Waiting>>,
    /// Counts the tasks taken, so that those due at once run in their order.
    taken: u64,
    workers: usize,
}

struct Waiting {
    due: Instant,
    order: u64,
    runnable: RunnableVariant,
}

impl Ord for Waiting {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.due, self.order).cmp(&(other.due, other.order))
    }
}

impl PartialOrd for Waiting {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Waiting {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Waiting {}

impl RefusedTasks {
    const fn new(start: fn(&'static RefusedTasks) -> io::Result<()>) -> Self {
        Self {
            state: Mutex::new(State {
                queue: BinaryHeap::new(),
                taken: 0,
                workers: 0,
            }),
            changed: Condvar::new(),
            stranded: AtomicBool::new(false),
            start,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `runnable` once, on a worker, no sooner than `after` from now.
    pub(crate) fn run(&'static self, runnable: RunnableVariant, after: Duration) {
        let now = Instant::now();
        let mut state = self.lock();
        let order = state.taken;
        state.taken += 1;
        state.queue.push(Reverse(Waiting {
            due: now.checked_add(after).unwrap_or(now + NEVER),
            order,
            runnable,
        }));
        self.start_workers(&mut state);
        drop(state);
        // All of them: one that waits with no time to wake at does not know of
        // a timer, and the one that does may be busy when it is due.
        self.changed.notify_all();
    }

    /// Called at every dispatch: tasks left without a worker get another try.
    #[inline]
    pub(crate) fn next_chance(&'static self) {
        if self.stranded.load(Ordering::Relaxed) {
            self.start_workers(&mut self.lock());
        }
    }

    fn start_workers(&'static self, state: &mut State) {
        while state.workers < WORKERS {
            if let Err(error) = (self.start)(self) {
                let stranded = state.workers == 0 && !state.queue.is_empty();
                if !self.stranded.swap(stranded, Ordering::Relaxed) && stranded {
                    log::error!("no thread for the tasks the thread pool refused, they wait: {error}");
                }
                return;
            }
            state.workers += 1;
        }
        self.stranded.store(false, Ordering::Relaxed);
    }

    fn work(&self) {
        let mut state = self.lock();
        loop {
            let now = Instant::now();
            let wait = state.queue.peek().map(|Reverse(next)| next.due.saturating_duration_since(now));
            state = match wait {
                None => self.changed.wait(state).unwrap_or_else(PoisonError::into_inner),
                Some(Duration::ZERO) => {
                    let next = state.queue.pop();
                    drop(state);
                    if let Some(Reverse(next)) = next {
                        // The panic hook has told it; the worker goes on.
                        let _ = catch_unwind(AssertUnwindSafe(|| {
                            WindowsDispatcher::execute_runnable(next.runnable);
                        }));
                    }
                    self.lock()
                }
                Some(wait) => {
                    self.changed
                        .wait_timeout(state, wait)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
            };
        }
    }
}

fn start_worker(tasks: &'static RefusedTasks) -> io::Result<()> {
    std::thread::Builder::new()
        .name("RefusedTasks".to_owned())
        .spawn(|| tasks.work())
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{BackgroundExecutor, PlatformDispatcher, Priority};
    use std::{
        collections::HashSet,
        sync::{Arc, mpsc},
        thread::ThreadId,
    };

    const LONG: Duration = Duration::from_secs(30);

    /// A thread pool that refuses everything.
    struct Refusing(&'static RefusedTasks);

    impl PlatformDispatcher for Refusing {
        fn is_main_thread(&self) -> bool {
            false
        }
        fn dispatch(&self, runnable: RunnableVariant, _priority: Priority) {
            self.0.run(runnable, Duration::ZERO);
        }
        fn dispatch_on_main_thread(&self, _runnable: RunnableVariant, _priority: Priority) {
            unreachable!()
        }
        fn dispatch_after(&self, duration: Duration, runnable: RunnableVariant) {
            self.0.run(runnable, duration);
        }
        fn spawn_realtime(&self, _f: Box<dyn FnOnce() + Send>) {
            unreachable!()
        }
    }

    fn refusing(start: fn(&'static RefusedTasks) -> io::Result<()>) -> (&'static RefusedTasks, BackgroundExecutor) {
        let tasks: &'static RefusedTasks = Box::leak(Box::new(RefusedTasks::new(start)));
        (tasks, BackgroundExecutor::new(Arc::new(Refusing(tasks))))
    }

    #[test]
    fn a_burst_of_refused_tasks_and_timers_runs_once_each_on_a_few_threads() {
        let (tasks, executor) = refusing(start_worker);
        let (done, finished) = mpsc::channel();
        for n in 0..400 {
            let done = done.clone();
            let timer = (n % 2 == 0).then(|| executor.timer(Duration::from_millis(20)));
            executor
                .spawn(async move {
                    if let Some(timer) = timer {
                        timer.await;
                    }
                    std::thread::sleep(Duration::from_micros(200));
                    done.send((n, std::thread::current().id())).unwrap();
                })
                .detach();
        }
        drop(done);
        let mut ran = Vec::new();
        let mut threads = HashSet::<ThreadId>::new();
        while let Ok((n, thread)) = finished.recv_timeout(LONG) {
            ran.push(n);
            threads.insert(thread);
        }
        ran.sort_unstable();
        assert_eq!(ran, (0..400).collect::<Vec<_>>());
        assert!(threads.len() <= WORKERS, "{} threads", threads.len());
        assert!(tasks.lock().queue.is_empty());
    }

    #[test]
    fn tasks_no_thread_can_be_had_for_wait_for_the_next_chance() {
        static NONE_LEFT: AtomicBool = AtomicBool::new(true);
        let (tasks, executor) = refusing(|tasks| {
            if NONE_LEFT.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::OutOfMemory.into());
            }
            start_worker(tasks)
        });
        let (done, finished) = mpsc::channel();
        for n in 0..3 {
            let done = done.clone();
            executor.spawn(async move { done.send(n).unwrap() }).detach();
        }
        tasks.next_chance();
        assert_eq!(tasks.lock().queue.len(), 3);
        assert!(finished.try_recv().is_err());

        NONE_LEFT.store(false, Ordering::Relaxed);
        tasks.next_chance();
        let mut ran: Vec<i32> = (0..3).map(|_| finished.recv_timeout(LONG).expect("a task was lost")).collect();
        ran.sort_unstable();
        assert_eq!(ran, [0, 1, 2]);
        assert!(!tasks.stranded.load(Ordering::Relaxed));
    }

    #[test]
    fn timers_run_by_their_time_and_hold_up_no_task() {
        let (_, executor) = refusing(start_worker);
        let (done, finished) = mpsc::channel();
        let start = Instant::now();
        // More timers than workers, the farthest first.
        for after in [Duration::MAX, LONG * 100, LONG * 90, LONG * 80, LONG * 70] {
            executor.timer(after).detach();
        }
        for after in [200, 100, 0] {
            let done = done.clone();
            let timer = (after > 0).then(|| executor.timer(Duration::from_millis(after)));
            executor
                .spawn(async move {
                    if let Some(timer) = timer {
                        timer.await;
                    }
                    done.send((after, start.elapsed())).unwrap();
                })
                .detach();
        }
        for after in [0, 100, 200] {
            let (ran, at) = finished.recv_timeout(LONG).expect("the task never finished");
            assert_eq!(ran, after);
            assert!(at >= Duration::from_millis(after));
        }
    }

    #[test]
    fn a_task_that_panics_leaves_its_worker_at_work() {
        let (_, executor) = refusing(start_worker);
        for _ in 0..WORKERS * 2 {
            executor.spawn(async { panic!("a task of this test") }).detach();
        }
        let (done, finished) = mpsc::channel();
        executor.spawn(async move { done.send(()).unwrap() }).detach();
        finished.recv_timeout(LONG).expect("no worker was left");
    }
}

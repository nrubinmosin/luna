//! Incidents are offered to the log writer without waiting for the log.

mod context;
pub(crate) mod keys;
mod watchdog;

pub(crate) use context::{awake_ms, cpu_tick, sleep_gap_ms};
pub(crate) use watchdog::watch_window;

use jiff::Timestamp;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub(crate) const SLOW: Duration = Duration::from_millis(500);
const MINUTE: Duration = Duration::from_secs(60);
const BURST: u8 = 3;
const CAPACITY: usize = 64;

static WRITER: OnceLock<SyncSender<Incident>> = OnceLock::new();
static LOST: AtomicU64 = AtomicU64::new(0);

struct Incident {
    at: Timestamp,
    kind: &'static str,
    detail: &'static str,
    value: u64,
    timing: Option<luna_window::diagnostics::keys::Latency>,
    tasks: Option<u64>,
    unanswered: Option<keys::Unanswered>,
}

pub(crate) fn start(window: bool) {
    WRITER.get_or_init(|| {
        cpu_tick();
        let started = Instant::now();
        let (tx, rx) = mpsc::sync_channel(CAPACITY);
        let _ = std::thread::Builder::new().name("luna-diagnostics".into()).spawn(move || {
            run(rx, |at, message| {
                let context = context::sample(window, started);
                crate::log::write_at(at, "DIAG", "diagnostics", &format!("{message} {context}"));
            });
        });
        tx
    });
    luna_window::diagnostics::set_reporter(record);
    if window {
        luna_window::diagnostics::keys::enable(keys::monotonic_us, latency);
    }
}

fn offer(kind: &'static str, detail: &'static str, value: u64, timing: Option<luna_window::diagnostics::keys::Latency>) {
    if let Some(tx) = WRITER.get() {
        enqueue(tx, &LOST, Incident { at: Timestamp::now(), kind, detail, value, timing, tasks: None, unanswered: None });
    }
}

pub(crate) fn freeze_record(kind: &'static str, detail: &'static str, value: u64, tasks: Option<u64>) {
    if let Some(tx) = WRITER.get() {
        enqueue(tx, &LOST, Incident { at: Timestamp::now(), kind, detail, value, timing: None, tasks, unanswered: None });
    }
}

fn unanswered(run: keys::Unanswered) {
    if let Some(tx) = WRITER.get() {
        enqueue(tx, &LOST, no_answer(run));
    }
}

fn no_answer(run: keys::Unanswered) -> Incident {
    let value = run.waited_us / 1000;
    Incident { at: Timestamp::now(), kind: "key-unanswered", detail: "pty", value, timing: None, tasks: None, unanswered: Some(run) }
}

fn ms(us: Option<u64>) -> String {
    us.map_or_else(|| "unknown".into(), |us| format!("{:.3}", us as f64 / 1000.0))
}

fn enqueue(tx: &SyncSender<Incident>, lost: &AtomicU64, incident: Incident) {
    if tx.try_send(incident).is_err() {
        lost.fetch_add(1, Relaxed);
    }
}

pub(crate) fn record(kind: &'static str, detail: &'static str, value: u64) {
    offer(kind, detail, value, None);
}

pub(crate) fn io_kind(kind: std::io::ErrorKind) -> &'static str {
    use std::io::ErrorKind::*;
    match kind {
        UnexpectedEof => "eof",
        BrokenPipe => "broken-pipe",
        ConnectionReset => "connection-reset",
        ConnectionAborted => "connection-aborted",
        TimedOut | WouldBlock => "timeout",
        InvalidData => "invalid-frame",
        PermissionDenied => "permission-denied",
        _ => "io-error",
    }
}

fn latency(line: luna_window::diagnostics::keys::Latency) {
    offer(line.kind, line.detail, line.total_us / 1000, Some(line));
}

pub(crate) struct Timing {
    start: Instant,
    kind: &'static str,
    detail: &'static str,
}

pub(crate) fn time(kind: &'static str, detail: &'static str) -> Timing {
    Timing { start: Instant::now(), kind, detail }
}

impl Drop for Timing {
    fn drop(&mut self) {
        let elapsed = self.start.elapsed();
        if elapsed >= SLOW {
            record(self.kind, self.detail, elapsed.as_millis() as u64);
        }
    }
}

struct Bucket {
    start: Instant,
    written: u8,
    suppressed: u64,
    worst: Option<(u64, &'static str)>,
}

impl Bucket {
    fn new(start: Instant) -> Self {
        Self { start, written: 0, suppressed: 0, worst: None }
    }

    fn observe(&mut self, value: u64, activity: &'static str) {
        if self.worst.is_none_or(|(worst, _)| value > worst) {
            self.worst = Some((value, activity));
        }
    }

    fn summary(&self, kind: &str) -> Option<String> {
        (self.suppressed != 0).then(|| {
            let mut line = format!("kind={kind} suppressed={}", self.suppressed);
            if let Some((worst, activity)) = self.worst {
                use std::fmt::Write as _;
                let _ = write!(line, " worst={worst} worst_activity={activity}");
            }
            line
        })
    }
}

fn remember_loss(buckets: &mut BTreeMap<&str, Bucket>, lost: &AtomicU64, now: Instant) {
    let lost = lost.swap(0, Relaxed);
    if lost != 0 {
        buckets.entry("incident-queue-overflow").or_insert_with(|| Bucket::new(now)).suppressed += lost;
    }
}

fn flush_expired(buckets: &mut BTreeMap<&str, Bucket>, now: Instant, mut write: impl FnMut(String)) -> Option<Duration> {
    let mut next = None;
    buckets.retain(|kind, bucket| {
        let remaining = MINUTE.saturating_sub(now.saturating_duration_since(bucket.start));
        if remaining.is_zero() {
            if let Some(summary) = bucket.summary(kind) {
                write(summary);
            }
            false
        } else {
            next = Some(next.map_or(remaining, |old: Duration| old.min(remaining)));
            true
        }
    });
    next
}

fn run(rx: Receiver<Incident>, mut write: impl FnMut(Timestamp, String)) {
    let mut buckets: BTreeMap<&str, Bucket> = BTreeMap::new();
    loop {
        let now = Instant::now();
        remember_loss(&mut buckets, &LOST, now);
        let next = flush_expired(&mut buckets, now, |line| write(Timestamp::now(), line));
        let incident = match next {
            Some(wait) => rx.recv_timeout(wait),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let incident = match incident {
            Ok(incident) => incident,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                remember_loss(&mut buckets, &LOST, Instant::now());
                for (kind, bucket) in buckets {
                    if let Some(summary) = bucket.summary(kind) {
                        write(Timestamp::now(), summary);
                    }
                }
                break;
            }
        };
        let bucket = buckets.entry(incident.kind).or_insert_with(|| Bucket::new(Instant::now()));
        bucket.observe(incident.value, incident.detail);
        if bucket.written == BURST {
            bucket.suppressed += 1;
        } else {
            bucket.written += 1;
            let mut line = if let Some(tasks) = incident.tasks {
                format!("kind={} activity=busy:{} value={} tasks={tasks}", incident.kind, incident.detail, incident.value)
            } else {
                format!("kind={} activity={} value={}", incident.kind, incident.detail, incident.value)
            };
            if let Some(timing) = incident.timing {
                use std::fmt::Write as _;
                if let (Some(keys), Some(stage)) = (timing.keys, timing.stage) {
                    let _ = write!(line, " keys={keys} stage={stage}");
                }
            }
            if let Some([queue, up, write, output, down, paint]) = incident.timing.and_then(|timing| timing.stages) {
                use std::fmt::Write as _;
                let [queue, up, write, output, down, paint] = [queue, up, write, output, down, paint].map(ms);
                let (up_label, down_label) =
                    if incident.detail == "this-pc" { ("window_to_core", "output_to_window") } else { ("combined_links", "output_batch") };
                let _ = write!(line, " window_queue_ms={queue} {up_label}_ms={up} core_to_pty_ms={write} pty_to_output_ms={output} {down_label}_ms={down} window_to_paint_ms={paint}");
            }
            if let Some(timing) = incident.timing {
                use std::fmt::Write as _;
                if timing.reader_busy_us.is_some() {
                    let _ = write!(line, " reader_busy_ms={}", ms(timing.reader_busy_us));
                }
                if let Some(end) = timing.abandoned {
                    let (last, queue) = (ms(Some(end.last_key_us)), ms(Some(end.window_queue_us)));
                    let _ =
                        write!(line, " ended_by={} waited_for={} last_key_ms={last} window_queue_ms={queue}", end.ended_by, end.waited_for);
                }
            }
            if let Some(run) = incident.unanswered {
                use std::fmt::Write as _;
                let (write, busy) = (ms(run.core_to_pty_us), ms(run.reader_busy_us));
                let _ = write!(line, " keys={} stage={} core_to_pty_ms={write} reader_busy_ms={busy}", run.keys, run.stage);
            }
            write(incident.at, line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_storm_keeps_only_the_first_few_lines() {
        let (tx, rx) = mpsc::sync_channel(10);
        for value in 0..10 {
            tx.try_send(Incident {
                at: Timestamp::now(),
                kind: "pty-write",
                detail: "writer",
                value,
                timing: None,
                tasks: None,
                unanswered: None,
            })
            .unwrap();
        }
        drop(tx);
        let mut lines = Vec::new();
        run(rx, |_, line| lines.push(line));
        assert_eq!(lines.len(), BURST as usize + 1);
        assert_eq!(lines[0], "kind=pty-write activity=writer value=0");
        assert_eq!(lines[3], "kind=pty-write suppressed=7 worst=9 worst_activity=writer");
    }

    #[test]
    fn a_pauses_record_names_its_end_and_the_readers_part() {
        use luna_window::diagnostics::keys::{Abandoned, Latency};
        let (tx, rx) = mpsc::sync_channel(10);
        let ended = Latency {
            kind: "typing-stalled-ended",
            detail: "this-pc",
            total_us: 4_300_000,
            keys: Some(4),
            stage: Some("abandoned"),
            stages: None,
            reader_busy_us: None,
            abandoned: Some(Abandoned {
                ended_by: "window-left",
                waited_for: "awaiting-output",
                last_key_us: 3_800_000,
                window_queue_us: 7,
            }),
        };
        let stages = [Some(6), Some(62), Some(30), Some(5_160_096), Some(27_558), Some(8_775)];
        let painted =
            Latency { stage: Some("waiting-for-cli-output"), stages: Some(stages), reader_busy_us: Some(12_000), abandoned: None, ..ended };
        for timing in [ended, painted] {
            let incident = Incident {
                at: Timestamp::now(),
                kind: timing.kind,
                detail: timing.detail,
                value: timing.total_us / 1000,
                timing: Some(timing),
                tasks: None,
                unanswered: None,
            };
            tx.try_send(incident).unwrap();
        }
        let run = keys::Unanswered {
            waited_us: 3_500_000,
            keys: 4,
            stage: "waiting-for-cli-output",
            core_to_pty_us: Some(30),
            reader_busy_us: Some(0),
        };
        tx.try_send(no_answer(run)).unwrap();
        drop(tx);
        let mut lines = Vec::new();
        super::run(rx, |_, line| lines.push(line));
        assert_eq!(
            lines,
            [
                "kind=typing-stalled-ended activity=this-pc value=4300 keys=4 stage=abandoned ended_by=window-left \
                 waited_for=awaiting-output last_key_ms=3800.000 window_queue_ms=0.007",
                "kind=typing-stalled-ended activity=this-pc value=4300 keys=4 stage=waiting-for-cli-output window_queue_ms=0.006 \
                 window_to_core_ms=0.062 core_to_pty_ms=0.030 pty_to_output_ms=5160.096 output_to_window_ms=27.558 \
                 window_to_paint_ms=8.775 reader_busy_ms=12.000",
                "kind=key-unanswered activity=pty value=3500 keys=4 stage=waiting-for-cli-output core_to_pty_ms=0.030 reader_busy_ms=0.000",
            ]
        );
    }

    #[test]
    fn a_minute_summary_names_the_activity_of_the_worst_measurement() {
        let start = Instant::now();
        let mut bucket = Bucket::new(start);
        bucket.observe(990, "settings");
        bucket.observe(501, "chat-state");
        bucket.suppressed = 6;
        let mut buckets = BTreeMap::from([("file-save", bucket)]);
        let mut lines = Vec::new();
        let delay = flush_expired(&mut buckets, start + Duration::from_secs(59), |line| lines.push(line));
        assert_eq!(delay, Some(Duration::from_secs(1)));
        assert!(lines.is_empty());
        let delay = flush_expired(&mut buckets, start + MINUTE, |line| lines.push(line));
        assert_eq!(delay, None);
        assert!(buckets.is_empty());
        assert_eq!(lines, ["kind=file-save suppressed=6 worst=990 worst_activity=settings"]);
    }

    #[test]
    fn a_full_queue_counts_loss_without_waiting() {
        let (tx, rx) = mpsc::sync_channel(1);
        let lost = AtomicU64::new(0);
        for value in 0..3 {
            enqueue(
                &tx,
                &lost,
                Incident { at: Timestamp::now(), kind: "pty-write", detail: "writer", value, timing: None, tasks: None, unanswered: None },
            );
        }
        assert_eq!(rx.try_recv().unwrap().value, 0);
        assert!(rx.try_recv().is_err());
        let mut buckets = BTreeMap::new();
        remember_loss(&mut buckets, &lost, Instant::now());
        assert_eq!(
            buckets["incident-queue-overflow"].summary("incident-queue-overflow").unwrap(),
            "kind=incident-queue-overflow suppressed=2"
        );
        assert_eq!(lost.load(Relaxed), 0);
    }

    #[test]
    fn release_incident_writer_keeps_an_io_kind_without_error_text() {
        const MARKER: &str = "PRIVATE_DIAGNOSTICS_TEST_ERROR";
        let error = std::io::Error::new(std::io::ErrorKind::BrokenPipe, MARKER);
        let (tx, rx) = mpsc::sync_channel(1);
        enqueue(
            &tx,
            &AtomicU64::new(0),
            Incident {
                at: Timestamp::now(),
                kind: "native-link-ended",
                detail: io_kind(error.kind()),
                value: 1,
                timing: None,
                tasks: None,
                unanswered: None,
            },
        );
        drop(tx);
        let mut lines = Vec::new();
        run(rx, |_, line| lines.push(line));
        assert_eq!(lines, ["kind=native-link-ended activity=broken-pipe value=1"]);
        assert!(!lines[0].contains(MARKER));
    }
}

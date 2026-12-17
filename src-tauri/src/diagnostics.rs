//! Incidents are offered to the log writer without waiting for the log.

mod context;
pub(crate) mod keys;
mod watchdog;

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
    stages: Option<[Option<u64>; 5]>,
}

pub(crate) fn start(window: bool) {
    WRITER.get_or_init(|| {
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

fn offer(kind: &'static str, detail: &'static str, value: u64, stages: Option<[Option<u64>; 5]>) {
    if let Some(tx) = WRITER.get() {
        if tx.try_send(Incident { at: Timestamp::now(), kind, detail, value, stages }).is_err() {
            LOST.fetch_add(1, Relaxed);
        }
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

fn latency(detail: &'static str, total_us: u64, stages: [Option<u64>; 5]) {
    offer("key-to-paint", detail, total_us / 1000, Some(stages));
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
    worst: u64,
}

fn run(rx: Receiver<Incident>, mut write: impl FnMut(Timestamp, String)) {
    let mut buckets: BTreeMap<&str, Bucket> = BTreeMap::new();
    loop {
        let now = Instant::now();
        let mut next = None;
        buckets.retain(|kind, bucket| {
            let remaining = MINUTE.saturating_sub(now.saturating_duration_since(bucket.start));
            if remaining.is_zero() {
                if bucket.suppressed != 0 {
                    write(Timestamp::now(), format!("kind={kind} suppressed={} worst={}", bucket.suppressed, bucket.worst));
                }
                false
            } else {
                if bucket.suppressed != 0 {
                    next = Some(next.map_or(remaining, |old: Duration| old.min(remaining)));
                }
                true
            }
        });
        let lost = LOST.swap(0, Relaxed);
        if lost != 0 {
            buckets.entry("incident-queue-overflow").or_insert(Bucket { start: now, written: 0, suppressed: 0, worst: 0 }).suppressed +=
                lost;
            next = Some(next.map_or(MINUTE, |old| old.min(MINUTE)));
        }
        let incident = match next {
            Some(wait) => rx.recv_timeout(wait),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let incident = match incident {
            Ok(incident) => incident,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let bucket = buckets.entry(incident.kind).or_insert(Bucket { start: Instant::now(), written: 0, suppressed: 0, worst: 0 });
        if bucket.written == BURST {
            bucket.suppressed += 1;
            bucket.worst = bucket.worst.max(incident.value);
        } else {
            bucket.written += 1;
            let mut line = format!("kind={} activity={} value={}", incident.kind, incident.detail, incident.value);
            if let Some([up, write, output, down, paint]) = incident.stages {
                use std::fmt::Write as _;
                let [up, write, output, down, paint] =
                    [up, write, output, down, paint].map(|n| n.map_or_else(|| "unknown".into(), |us| format!("{:.3}", us as f64 / 1000.0)));
                let (up_label, down_label) =
                    if incident.detail == "this-pc" { ("window_to_core", "output_to_window") } else { ("combined_links", "output_batch") };
                let _ = write!(line, " {up_label}_ms={up} core_to_pty_ms={write} pty_to_output_ms={output} {down_label}_ms={down} window_to_paint_ms={paint}");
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
            tx.try_send(Incident { at: Timestamp::now(), kind: "pty-write", detail: "writer", value, stages: None }).unwrap();
        }
        drop(tx);
        let mut lines = Vec::new();
        run(rx, |_, line| lines.push(line));
        assert_eq!(lines.len(), BURST as usize);
        assert_eq!(lines[0], "kind=pty-write activity=writer value=0");
    }
}

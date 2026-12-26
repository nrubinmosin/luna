//! luna patch (7): presents that never wait. While the GPU is behind, a
//! present on the window's thread would hold it; the renderer refuses to wait
//! and the frame is put off (`Presented::PutOff`). The window then asks the
//! vsync thread, which paces the tries, and draws nothing new until the frame
//! that waits has gone through. This is a window's record of that, when it may
//! try again, and what it tells Luna's diagnostics.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// A frame put off for this long is reported.
const PAUSE: Duration = Duration::from_millis(500);

/// Refused for `PAUSE`, a frame may be so for long (a display that is off, a
/// remote session that is gone): each try is then twice as far from the last
/// one, from this gap on up to `RAREST`.
const FIRST_GAP: Duration = Duration::from_millis(16);
const RAREST: Duration = Duration::from_millis(250);

/// The most the time between two tries counts for: a hidden, minimized or
/// cloaked window tries nothing, and nobody waits for its frame. More than
/// `RAREST` and what a timer is late, less than `PAUSE`.
const LONGEST_GAP: Duration = Duration::from_millis(400);

type Observer = fn(bool, Duration);
static OBSERVER: OnceLock<Observer> = OnceLock::new();

/// Calls `observer` when a window's frame has been put off for half a second
/// (`false`), and when that window shows a frame again (`true`), with how long
/// it was put off.
pub fn observe_frames_put_off(observer: Observer) {
    let _ = OBSERVER.set(observer);
}

pub(crate) fn report(ended: bool, held: Option<Duration>) {
    if let (Some(observer), Some(held)) = (OBSERVER.get(), held) {
        observer(ended, held);
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PutOff {
    last_try: Option<Instant>,
    held: Duration,
    told: bool,
    /// The first refusal, or the last `hurry`: the pace holds for `PAUSE` from
    /// then.
    fast_from: Option<Instant>,
    /// The least time from the last try to the next, beyond the vsync that
    /// paces them all.
    gap: Duration,
}

/// What a window with a frame that waits may do now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Turn {
    Try,
    /// Not before this long from now.
    Later(Duration),
    /// Not on the screen: not before it is shown again.
    Hidden,
}

impl PutOff {
    /// The window owes a frame it could not show.
    pub(crate) fn owed(&self) -> bool {
        self.last_try.is_some()
    }

    fn since_last_try(&self, now: Instant) -> Duration {
        self.last_try.map_or(Duration::ZERO, |last| {
            now.saturating_duration_since(last).min(LONGEST_GAP)
        })
    }

    fn held(&self, now: Instant) -> Duration {
        self.held + self.since_last_try(now)
    }

    pub(crate) fn turn(&self, now: Instant, on_screen: bool) -> Turn {
        if !on_screen {
            return Turn::Hidden;
        }
        match self.gap.saturating_sub(self.since_last_try(now)) {
            Duration::ZERO => Turn::Try,
            left => Turn::Later(left),
        }
    }

    /// How long to leave the vsync thread alone after a refusal.
    pub(crate) fn gap(&self) -> Duration {
        self.gap
    }

    /// The person's input, or a window shown again: a try a vsync, as after
    /// the first refusal.
    pub(crate) fn hurry(&mut self, now: Instant) {
        if self.owed() {
            self.fast_from = Some(now);
            self.gap = Duration::ZERO;
        }
    }

    /// A frame was put off, or still is: how long it has been, once, when it
    /// has become a pause to report.
    pub(crate) fn put_off(&mut self, now: Instant) -> Option<Duration> {
        self.held = self.held(now);
        let fast_from = *self.fast_from.get_or_insert(now);
        if now.saturating_duration_since(fast_from) >= PAUSE {
            self.gap = (self.gap * 2).clamp(FIRST_GAP, RAREST);
        }
        self.last_try = Some(now);
        let report = !self.told && self.held >= PAUSE;
        self.told |= report;
        report.then_some(self.held)
    }

    /// A frame was shown: how long one had been put off, if that was a pause.
    pub(crate) fn shown(&mut self, now: Instant) -> Option<Duration> {
        let held = self.held(now);
        *self = Self::default();
        (held >= PAUSE).then_some(held)
    }
}

#[cfg(test)]
mod tests {
    use super::{FIRST_GAP, LONGEST_GAP, PAUSE, PutOff, RAREST, Turn};
    use std::time::{Duration, Instant};

    const VSYNC: Duration = Duration::from_millis(10);

    #[test]
    fn a_frame_put_off_is_owed_until_one_is_shown() {
        let mut state = PutOff::default();
        let start = Instant::now();
        assert!(!state.owed());
        assert_eq!(state.put_off(start), None);
        assert!(state.owed());
        assert_eq!(state.put_off(start + VSYNC), None);
        assert!(state.owed());
        // A frame or two late is no pause.
        assert_eq!(state.shown(start + VSYNC * 2), None);
        assert!(!state.owed());
        assert_eq!(state.shown(start + VSYNC * 3), None);
    }

    #[test]
    fn a_pause_is_told_once_and_its_end_with_the_whole_time() {
        let mut state = PutOff::default();
        let start = Instant::now();
        let told: Vec<_> = (0..=300).filter_map(|n| state.put_off(start + VSYNC * n)).collect();
        assert_eq!(told, [Duration::from_millis(500)]);
        assert_eq!(state.shown(start + VSYNC * 301), Some(Duration::from_millis(3010)));

        // The next one starts from nothing.
        assert_eq!(state.put_off(start + VSYNC * 302), None);
        assert_eq!(state.shown(start + VSYNC * 303), None);
    }

    #[test]
    fn time_a_window_spends_hidden_is_no_pause() {
        let mut state = PutOff::default();
        let start = Instant::now();
        assert_eq!(state.put_off(start), None);
        let shown_again = start + Duration::from_secs(3600);
        assert_eq!(state.put_off(shown_again), None);
        assert_eq!(state.held(shown_again), LONGEST_GAP);
        assert_eq!(state.shown(shown_again + VSYNC), None);
    }

    /// Every vsync from `from` on asks, and is refused: when each try was.
    fn refused(state: &mut PutOff, from: Instant, vsyncs: u32) -> Vec<Duration> {
        let mut tries = Vec::new();
        for n in 0..vsyncs {
            let now = from + VSYNC * n;
            match state.turn(now, true) {
                Turn::Try => {
                    state.put_off(now);
                    tries.push(VSYNC * n);
                }
                Turn::Later(left) => assert!(left <= RAREST),
                Turn::Hidden => unreachable!(),
            }
        }
        tries
    }

    #[test]
    fn refusals_that_go_on_make_the_tries_rarer() {
        let mut state = PutOff::default();
        let start = Instant::now();
        let tries = refused(&mut state, start, 1000);
        // One a vsync up to the pause that is reported.
        let fast = tries.iter().filter(|at| **at <= PAUSE).count();
        assert_eq!(fast, 51);
        let gaps: Vec<_> = tries.windows(2).map(|pair| pair[1] - pair[0]).skip(fast - 1).collect();
        assert!(gaps[0] >= FIRST_GAP && gaps.is_sorted(), "{gaps:?}");
        assert!(gaps.iter().skip(5).all(|gap| *gap == RAREST), "{gaps:?}");
        assert!(tries.len() < 100, "{} tries in ten seconds", tries.len());
    }

    #[test]
    fn input_and_a_frame_shown_bring_the_pace_back() {
        let mut state = PutOff::default();
        let start = Instant::now();
        refused(&mut state, start, 1000);
        let later = start + VSYNC * 1000;
        assert!(matches!(state.turn(later, true), Turn::Later(_)));

        state.hurry(later);
        assert_eq!(refused(&mut state, later, 40).len(), 40);
        // The pause goes on: it is not told anew.
        assert!(state.owed() && state.told);

        refused(&mut state, later + VSYNC * 40, 1000);
        let shown = later + VSYNC * 1040;
        assert!(state.shown(shown).is_some());
        assert_eq!(refused(&mut state, shown, 40).len(), 40);
    }

    #[test]
    fn a_window_not_on_the_screen_tries_nothing() {
        let mut state = PutOff::default();
        let start = Instant::now();
        state.put_off(start);
        assert_eq!(state.turn(start + VSYNC, false), Turn::Hidden);
        assert_eq!(state.turn(start + VSYNC, true), Turn::Try);
        assert!(state.owed());
    }
}

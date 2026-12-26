//! One clipboard write from a local gesture. Frame raw live OSC before the
//! terminal's general OSC cap can turn a cut sequence into valid-looking text.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub(super) const COPY_WINDOW: Duration = Duration::from_millis(250);
const FOCUS_FRESHNESS: Duration = Duration::from_millis(25);
const DECODED_MAX: usize = 100_000;
const ENCODED_MAX: usize = DECODED_MAX.div_ceil(3) * 4;
const SELECT_CLIPBOARD: &[u8] = b"52;c;";

#[derive(Clone)]
pub(crate) struct Permit {
    until: Instant,
    valid: Arc<AtomicBool>,
}

impl Permit {
    pub(super) fn valid_at(&self, now: Instant) -> bool {
        now < self.until && self.valid.load(Ordering::Acquire)
    }

    pub(super) fn remaining(&self) -> Duration {
        self.until.saturating_duration_since(Instant::now())
    }

    pub(super) fn can_publish(&self, observed: Instant, now: Instant) -> bool {
        self.valid_at(now) && now.saturating_duration_since(observed) < FOCUS_FRESHNESS
    }
}

#[derive(Default)]
pub(super) struct CopyInput {
    permit: Option<Permit>,
    armed: bool,
    scan: Scan,
}

impl CopyInput {
    pub(super) fn arm(&mut self, now: Instant) {
        self.cancel();
        if matches!(self.scan, Scan::Ground) {
            self.permit = Some(Permit { until: now + COPY_WINDOW, valid: Arc::new(AtomicBool::new(true)) });
            self.armed = true;
        }
    }

    pub(super) fn cancel(&mut self) {
        self.armed = false;
        if let Scan::Osc { payload, .. } = &mut self.scan {
            *payload = Payload::Ignore;
        }
        if let Some(permit) = self.permit.take() {
            permit.valid.store(false, Ordering::Release);
        }
    }

    pub(super) fn reset(&mut self) {
        self.cancel();
        self.scan = Scan::Ground;
    }

    /// Keep framing across the replay boundary without admitting an offer.
    pub(super) fn replay(&mut self, bytes: &[u8]) {
        self.cancel();
        for &byte in bytes {
            let _ = self.scan.step(byte, &mut self.armed);
        }
    }

    pub(super) fn receive(&mut self, bytes: &[u8], now: Instant) -> Option<(Permit, String)> {
        if self.armed && !self.permit.as_ref().is_some_and(|permit| permit.valid_at(now)) {
            self.cancel();
        }
        let mut offer = None;
        for &byte in bytes {
            let Some(payload) = self.scan.step(byte, &mut self.armed) else { continue };
            if std::mem::take(&mut self.armed)
                && let Some(text) = decode(&payload)
            {
                offer = self.permit.clone().map(|permit| (permit, text));
            }
        }
        offer
    }
}

#[derive(Default)]
enum Scan {
    #[default]
    Ground,
    Escape,
    Csi,
    Intermediate,
    ControlString {
        escaped: bool,
    },
    Osc {
        escaped: bool,
        payload: Payload,
    },
}

enum Payload {
    Header(usize),
    Data(Vec<u8>),
    Ignore,
}

impl Scan {
    fn step(&mut self, byte: u8, armed: &mut bool) -> Option<Vec<u8>> {
        match self {
            Self::Escape if byte == b']' => {
                *self = Self::Osc { escaped: false, payload: if *armed { Payload::Header(0) } else { Payload::Ignore } };
            }
            Self::Escape if byte == b'[' => *self = Self::Csi,
            Self::Escape if matches!(byte, b'P' | b'X' | b'^' | b'_') => *self = Self::ControlString { escaped: false },
            Self::Escape if matches!(byte, 0x20..=0x2f) => *self = Self::Intermediate,
            Self::Ground | Self::Escape => *self = if byte == 0x1b { Self::Escape } else { Self::Ground },
            Self::Csi if matches!(byte, 0x40..=0x7e) => *self = Self::Ground,
            Self::Intermediate if matches!(byte, 0x30..=0x7e) => *self = Self::Ground,
            Self::Csi | Self::Intermediate => {
                if matches!(byte, 0x18 | 0x1a) {
                    *self = Self::Ground;
                } else if byte == 0x1b {
                    // An interrupted escape cannot authorize an embedded OSC.
                    *armed = false;
                    *self = Self::Escape;
                }
            }
            Self::ControlString { escaped } => {
                if (*escaped && byte == b'\\') || matches!(byte, 0x18 | 0x1a) {
                    *self = Self::Ground;
                } else {
                    *escaped = byte == 0x1b;
                }
            }
            Self::Osc { escaped, payload } => {
                if (*escaped && byte == b'\\') || (!*escaped && byte == 7) {
                    let finished = std::mem::replace(payload, Payload::Ignore);
                    *self = Self::Ground;
                    match finished {
                        Payload::Data(bytes) => return Some(bytes),
                        Payload::Header(n) if n >= 2 => *armed = false,
                        _ => {}
                    }
                } else if *escaped || (byte.is_ascii_control() && byte != 0x1b) {
                    // An embedded ESC never begins another OSC here. BEL
                    // after an invalid ESC ends the rejected outer OSC.
                    *armed = false;
                    *payload = Payload::Ignore;
                    *escaped = byte == 0x1b;
                    if byte == 7 || matches!(byte, 0x18 | 0x1a) {
                        *self = Self::Ground;
                    }
                } else if byte == 0x1b {
                    *escaped = true;
                } else {
                    payload.push(byte, armed);
                }
            }
        }
        None
    }
}

impl Payload {
    fn push(&mut self, byte: u8, armed: &mut bool) {
        match self {
            Self::Header(n) if byte == SELECT_CLIPBOARD[*n] => {
                *n += 1;
                if *n == SELECT_CLIPBOARD.len() {
                    *self = Self::Data(Vec::new());
                }
            }
            Self::Header(n) => {
                if *n >= 2 {
                    *armed = false;
                }
                *self = Self::Ignore;
            }
            Self::Data(bytes)
                if *armed && bytes.len() < ENCODED_MAX && (byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=')) =>
            {
                bytes.push(byte);
            }
            Self::Data(_) => {
                // Keep framing the open OSC after dropping its payload.
                *armed = false;
                *self = Self::Ignore;
            }
            Self::Ignore => {}
        }
    }
}

fn decode(encoded: &[u8]) -> Option<String> {
    let bytes = STANDARD.decode(encoded).ok()?;
    if bytes.len() > DECODED_MAX {
        return None;
    }
    let text = String::from_utf8(bytes).ok()?.replace("\r\n", "\n");
    if text.chars().any(|c| {
        (c.is_control() && !matches!(c, '\t' | '\n'))
            || matches!(c, '\u{061c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}'..='\u{200f}' | '\u{2028}' | '\u{2029}' | '\u{feff}')
    }) {
        return None;
    }
    let text = text.strip_suffix('\n').map(str::to_owned).unwrap_or(text);
    (!text.is_empty()).then_some(text)
}

pub(super) fn summary(text: &str) -> String {
    const PREVIEW: usize = 48;
    let mut first = text.split('\n').next().unwrap_or_default().chars();
    let mut preview: String = first.by_ref().take(PREVIEW).map(|c| if c == '\t' { ' ' } else { c }).collect();
    if first.next().is_some() {
        preview.push('…');
    }
    let chars = text.chars().count();
    let lines = text.split('\n').count();
    let character = if chars == 1 { "character" } else { "characters" };
    let line = if lines == 1 { "line" } else { "lines" };
    format!("Copied {chars} {character}, {lines} {line} · {preview}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const OFFER: &[u8] = b"\x1b]52;c;eA==\x07";

    #[test]
    fn osc_copy_is_one_shot_and_expires_before_publication() {
        let now = Instant::now();
        let mut input = CopyInput::default();
        input.arm(now);
        assert!(input.receive(b"\x1b]52;c;dGFiCQ", now).is_none());
        assert!(input.receive(b"o=\x1b", now).is_none());
        let (permit, text) = input.receive(b"\\\x1b]52;c;bGF0ZXI=\x07", now).unwrap();
        assert_eq!(text, "tab\t");
        assert!(input.receive(OFFER, now).is_none());
        assert!(permit.valid_at(now));
        assert!(permit.can_publish(now, now + FOCUS_FRESHNESS / 2));
        assert!(!permit.can_publish(now, now + FOCUS_FRESHNESS));
        assert!(!permit.valid_at(now + COPY_WINDOW));
        input.cancel();
        assert!(!permit.valid_at(now));
        assert!(!permit.can_publish(now, now));
        input.arm(now);
        assert!(input.receive(OFFER, now + COPY_WINDOW).is_none());
    }

    #[test]
    fn osc_copy_a_grant_cannot_be_used_by_another_panes_stream() {
        let now = Instant::now();
        let mut first = CopyInput::default();
        let mut second = CopyInput::default();
        first.arm(now);
        assert!(second.receive(OFFER, now).is_none());
        assert!(first.receive(OFFER, now).is_some());
        assert!(second.receive(OFFER, now).is_none());
    }

    #[test]
    fn osc_copy_malformed_offers_spend_the_grant_and_cannot_restart_inside_an_osc() {
        let now = Instant::now();
        let mut input = CopyInput::default();
        for bytes in [
            &b"\x1b]52;c;?\x07"[..],
            b"\x1b]52;p;eA==\x07",
            b"\x1b]52;;eA==\x07",
            b"\x1b]52;cp;eA==\x07",
            b"\x1b]52;c;\x07",
            b"\x1b]52;c;YQ=\x07",
            b"\x1b]52;c;YQ==;eA==\x07",
            b"\x1b]52;c;YQ==\x1b\x07",
            b"\x1b]52;c;YQ==\x18\x07",
            b"\x1b]52;c;YQ==\n\x07",
            b"\x1b]52;c;/w==\x07",
            b"\x1b]52;c;AA==\x07",
            b"\x1b]52;c;Gw==\x07",
            b"\x1b]52;c;DQ==\x07",
            b"\x1b]52;c;garbled\x1b]52;c;eA==\x07",
            b"\x1b]0;title\x1b]52;c;eA==\x07",
        ] {
            input.arm(now);
            assert!(input.receive(bytes, now).is_none(), "{bytes:?}");
            assert!(input.receive(OFFER, now).is_none());
        }
        input.arm(now);
        assert!(input.receive(b"\x1b]52;c;unfinished", now).is_none());
        input.arm(now + COPY_WINDOW);
        assert!(input.receive(OFFER, now + COPY_WINDOW).is_none());
        input.arm(now);
        assert!(input.receive(b"\x1b]0;title\x07", now).is_none());
        assert!(input.receive(OFFER, now).is_some());
    }

    #[test]
    fn osc_copy_checks_the_independent_encoded_and_decoded_caps() {
        let now = Instant::now();
        let mut input = CopyInput::default();
        assert_eq!(ENCODED_MAX, 133_336);
        for size in [DECODED_MAX + 3, DECODED_MAX + 2, DECODED_MAX + 1, DECODED_MAX] {
            input.arm(now);
            let sequence = format!("\x1b]52;c;{}\x07", STANDARD.encode("x".repeat(size)));
            let copied = sequence.as_bytes().chunks(4096).find_map(|chunk| input.receive(chunk, now));
            assert_eq!(copied.map(|(_, text)| text.len()), (size == DECODED_MAX).then_some(size));
            assert!(input.receive(OFFER, now).is_none());
        }
    }

    #[test]
    fn osc_copy_normalizes_line_endings_and_refuses_invisible_format_controls() {
        assert_eq!(decode(STANDARD.encode("first\r\nsecond\r\n\n").as_bytes()).as_deref(), Some("first\nsecond\n"));
        for c in ['\u{061c}', '\u{202a}', '\u{202e}', '\u{2066}', '\u{2069}', '\u{200b}', '\u{200f}', '\u{2028}', '\u{2029}', '\u{feff}'] {
            assert!(decode(STANDARD.encode(format!("a{c}z")).as_bytes()).is_none());
        }
        assert_eq!(summary("a\tb\nnext"), "Copied 8 characters, 2 lines · a b");
        assert_eq!(summary(&format!("{}z\nlast", "x".repeat(48))), format!("Copied 54 characters, 2 lines · {}…", "x".repeat(48)));
    }
}

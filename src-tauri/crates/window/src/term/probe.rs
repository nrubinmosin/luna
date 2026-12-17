//! Test-only sign-in for the disposable background ProviderProbe guest.
//! Inspect only its login PTY, before rendering. Return fixed states only.

use super::{Attachment, Column, Line, Provider, SessionSpec, TermPane, parser};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::vte::{Parser, Perform};
use gpui::{App, Context, Focusable, Window};
use std::sync::{Arc, Mutex, OnceLock};

const LIMIT: usize = 128 * 1024;

// Parse in order, even while the operator is away. Keep the last challenge
// and bounded parser state, never the PTY history or an echoed reply.
#[derive(Clone, Default)]
pub(super) struct Source(Arc<OnceLock<Mutex<Option<Box<Capture>>>>>);

#[derive(Default)]
struct Capture {
    parser: Parser,
    osc: parser::OscCap,
    prompt: Prompt,
    received: usize,
}

impl Source {
    pub fn enable_for(&self, scope: &Attachment, spec: &SessionSpec, cx: &App) {
        if scope.session_paths().is_guest()
            && matches!(spec.id.as_str(), "login:claude:acceptance-claude" | "login:codex:acceptance-codex")
            && spec.args["accountId"].is_string()
            && std::env::var("LUNA_TEST_WINDOW").as_deref() == Ok("background")
            && std::env::var("LUNA_TEST_PROVIDER_PROBE")
                .ok()
                .as_deref()
                .is_some_and(|name| crate::target_name(scope.target(), cx) == Some(name))
        {
            self.enable();
        }
    }

    fn enable(&self) {
        let _ = self.0.set(Mutex::new(Some(Box::default())));
    }

    pub fn replace(&self, data: &[u8]) {
        self.record(data, true);
    }

    pub fn append(&self, data: &[u8]) {
        self.record(data, false);
    }

    fn record(&self, data: &[u8], reset: bool) {
        let Some(slot) = self.0.get() else { return };
        let mut slot = slot.lock().unwrap();
        let Some(capture) = slot.as_deref_mut() else { return };
        if reset {
            *capture = Capture::default();
        }
        capture.received = capture.received.saturating_add(data.len());
        capture.prompt.overflow = capture.received > LIMIT;
        for chunk in data.chunks(8192) {
            capture.parser.advance(&mut capture.prompt, &capture.osc.cap(chunk));
        }
    }

    fn prompt(&self, stop: bool) -> Option<Prompt> {
        let mut slot = self.0.get()?.lock().ok()?;
        Some(if stop { slot.take()?.prompt } else { slot.as_ref()?.prompt.clone() })
    }
}

impl TermPane {
    pub(crate) fn probe_login(&mut self, what: &str, window: &Window, cx: &mut Context<Self>) -> Option<&'static str> {
        self.login_scope.as_ref()?.ensure_current().ok()?;
        if !self.focus_handle(cx).is_focused(window) || !self.io.takes_input() {
            return Some("inactive");
        }
        let submit = what == "submit";
        let prompt = self.parser.signin.prompt(submit || what == "publish")?;
        let challenge = match self.spec.provider {
            Provider::Claude => match prompt.claude() {
                Ok(url) => url,
                Err("waiting") => return Some(onboarding(&self.parser)),
                Err(state) => return Some(state),
            },
            Provider::Codex => {
                let Some(offer) = prompt.device else { return Some(prompt.missing()) };
                if what != "publish" {
                    return Some("device");
                }
                offer
            }
        };
        match self.models.host.probe_signin(&challenge, submit) {
            Ok(Some(text)) if submit && self.spec.provider == Provider::Claude => Some(self.probe_reply(&text, cx)),
            Ok(None) if !submit => Some("published"),
            _ => Some("refused"),
        }
    }

    pub(super) fn probe_reply(&mut self, text: &str, cx: &mut Context<Self>) -> &'static str {
        // Never queue a private reply behind an unfinished clipboard read.
        if self.queue.is_empty() && self.send_input(&self.paste_framed(text), false, cx) { "entered" } else { "dropped" }
    }
}

// Ink reuses rows and moves the cursor instead of emitting spaces. Old
// screens must not cause Enter on a later, unrelated question.
fn onboarding(parser: &parser::Parser) -> &'static str {
    let term = parser.term.lock();
    let grid = term.grid();
    let mut text = String::new();
    for row in 0..grid.screen_lines() {
        for col in 0..grid.columns() {
            let c = grid[Line(row as i32)][Column(col)].c;
            if !c.is_whitespace() {
                text.push(c.to_ascii_lowercase());
            }
        }
    }
    if text.contains("selectloginmethod") && text.contains("subscription") {
        "subscription"
    } else if text.contains("choosethetextstyle") || text.contains("selectatheme") {
        "theme"
    } else if text.contains("pressentertocontinue") {
        "continue"
    } else {
        "waiting"
    }
}

#[derive(Clone, Default)]
struct Prompt {
    overflow: bool,
    link: Option<Result<String, &'static str>>,
    device: Option<String>,
    device_link: bool,
    word: String,
}

const DEVICE: &str = "https://auth.openai.com/codex/device";

impl Perform for Prompt {
    fn print(&mut self, c: char) {
        if c.is_whitespace() {
            if self.word == DEVICE {
                self.device_link = true;
            } else if self.device_link && is_code(&self.word) {
                self.device = Some(format!("{DEVICE}\n{}\n", self.word));
                self.device_link = false;
            }
            self.word.clear();
        } else if self.word.len() <= DEVICE.len() {
            // Keep one extra character so an overlong word cannot match.
            self.word.push(c);
        }
    }

    fn execute(&mut self, byte: u8) {
        if matches!(byte, b'\r' | b'\n' | b'\t') {
            self.print(' ');
        }
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], _: bool) {
        if let [b"8", _, target] = params
            && let Ok(url) = std::str::from_utf8(target)
        {
            if url.contains("/oauth/authorize?") {
                self.link = Some(claude_link(url));
            } else if url == DEVICE {
                self.device_link = true;
            }
        }
    }
}

impl Prompt {
    fn claude(self) -> Result<String, &'static str> {
        let missing = self.missing();
        self.link.unwrap_or(Err(missing))
    }

    fn missing(&self) -> &'static str {
        if self.overflow { "overflow" } else { "waiting" }
    }
}

// Only the OSC 8 destination is authoritative. Neither its label nor any
// plain address can substitute for the original bytes.
fn claude_link(url: &str) -> Result<String, &'static str> {
    let query = url.strip_prefix("https://claude.ai/oauth/authorize?").ok_or("destination")?;
    if query.is_empty() || url.len() > 8192 || !query.bytes().all(|b| b.is_ascii_graphic() && b != b'#') {
        return Err("invalidlink");
    }
    Ok(url.to_owned())
}

fn is_code(word: &str) -> bool {
    let Some((a, b)) = word.split_once('-') else { return false };
    (3..=6).contains(&a.len())
        && (3..=6).contains(&b.len())
        && a.bytes().chain(b.bytes()).all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_signin_uses_only_the_exact_claude_osc_target() {
        let source = Source::default();
        const URL: &str = "https://claude.ai/oauth/authorize?opaque-fixture-ABC_abc";
        source.append(URL.as_bytes());
        assert!(source.prompt(false).is_none());
        source.enable();
        source.append(URL.as_bytes());
        assert!(source.prompt(false).unwrap().claude().is_err());
        for bad in [
            URL.replace("https:", "http:"),
            URL.replace("claude.ai", "claude.ai.example.org"),
            URL.replace("claude.ai", "claude.ai@example.org"),
            URL.replace("claude.ai", "claude.com/cai"),
            URL.replace("authorize?", "authorize/other?"),
            "https://claude.ai/oauth/authorize?".to_owned(),
            format!("{URL}#fragment"),
        ] {
            source.replace(format!("\x1b]8;;{bad}\x07{URL}\x1b]8;;\x07").as_bytes());
            assert!(source.prompt(false).unwrap().claude().is_err());
        }
        source.replace(&[]);
        for chunk in format!("\x1b]8;id=login;{URL}").as_bytes().chunks(3) {
            source.append(chunk);
        }
        assert!(source.prompt(false).unwrap().claude().is_err());
        source.append(b"\x1b\\Other label\x1b]8;;\x07");
        assert!(source.prompt(true).unwrap().claude().is_ok_and(|s| s == URL));
        source.append(URL.as_bytes());
        assert!(source.prompt(false).is_none());
    }

    #[test]
    fn probe_signin_recognizes_only_current_onboarding() {
        let (parser, _rx) = parser::Parser::start(80, 2);
        let screen = |bytes| {
            parser.feed(bytes);
            parser.settle();
            onboarding(&parser)
        };
        assert_eq!(screen(b"Choose\x1b[Cthe\x1b[Ctext style"), "theme");
        assert_eq!(screen(b"\x1b[2J\x1b[HSelect\x1b[1Clogin method: Claude account with subscription"), "subscription");
        assert_eq!(screen(b"\r\n\r\nPress Enter to continue"), "continue");
        assert_eq!(screen(b"\x1b[2J\x1b[HUnrelated question"), "waiting");
    }

    #[test]
    fn probe_signin_reports_overflow_but_retains_and_updates_the_challenge() {
        let source = Source::default();
        source.enable();
        let noise = vec![b'x'; LIMIT + 1];
        source.append(&noise);
        assert_eq!(source.prompt(false).unwrap().claude(), Err("overflow"));
        let url = "https://claude.ai/oauth/authorize?fixture";
        source.replace(format!("\x1b]8;;{url}\x07").as_bytes());
        source.append(&noise);
        assert_eq!(source.prompt(false).unwrap().claude().as_deref(), Ok(url));
        source.append(format!("\x1b]8;;{url}-new\x07").as_bytes());
        assert_eq!(source.prompt(false).unwrap().claude(), Ok(format!("{url}-new")));
        source.replace(b"new session");
        assert_eq!(source.prompt(false).unwrap().claude(), Err("waiting"));
        source.append(format!("\x1b]8;;{url}\x07").as_bytes());
        source.append(&noise);
        assert_eq!(source.prompt(true).unwrap().claude().as_deref(), Ok(url));
        assert!(source.prompt(false).is_none());
    }

    #[test]
    fn probe_signin_checks_device_destination_and_code() {
        let source = Source::default();
        source.enable();
        for bad in ["https://auth.openai.com.example.org/codex/device TEST-ONLY", "https://auth.openai.com/codex/device NO-CODE"] {
            source.replace(format!("{bad}\r\n").as_bytes());
            assert!(source.prompt(false).unwrap().device.is_none());
        }
        source.replace(format!("\x1b[34m{DEVICE}\x1b[0m\r\n   TEST-ONLY\r\n").as_bytes());
        source.append(&vec![b'x'; LIMIT + 1]);
        assert!(source.prompt(false).unwrap().device.is_some());
        source.append(format!("\r\n{DEVICE}\r\nNEXT-ONLY").as_bytes());
        source.append(b"\r\n");
        assert_eq!(source.prompt(true).unwrap().device, Some(format!("{DEVICE}\nNEXT-ONLY\n")));
    }
}

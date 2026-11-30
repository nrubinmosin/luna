//! Claude Code removing its worktree on its way out, read off its output as
//! it streams (issue #137).
//!
//! Claude Code 2.1.332 started with `--worktree` removes a worktree git sees
//! as clean on the exit its own keys ask for (Ctrl+C twice, `/exit`): it
//! leaves its screen, writes "Removing worktree…" on a line of its own and
//! then removes the worktree, its branch and everything git ignores in it,
//! for up to ten minutes. A process ended in that stretch leaves the tree half
//! deleted. The session's reader latches the line the moment it comes
//! (`ExitLine`), so whatever ends the session later knows to let it finish
//! (control.rs `shut_down`), however far the line has since scrolled away.

use crate::provider::Provider;

/// The line, as 2.1.332 writes it: on the main screen, its alternate screen
/// left, from the first column, nothing else on it.
const LINE: &[u8] = "Removing worktree\u{2026}".as_bytes();

/// The first Claude Code version seen to write `LINE` as its removal begins
/// (docs/cli-compatibility.md). An older one is not watched: what it writes
/// on its way out was never looked at. A newer one is, until a CLI upgrade
/// sees it word the line otherwise (skill cli-upgrade): one that no longer
/// matches falls back to the hard kill at the grace, which control.rs holds
/// off while a git of its own still runs (`shut_down`).
const SINCE: &str = "2.1.332";

/// Whether a session of `provider` at CLI `version` is watched for `LINE`.
pub(super) fn watched(provider: Provider, version: Option<&str>) -> bool {
    provider == Provider::Claude && version.is_some_and(|v| crate::cli::version_cmp(v, SINCE).is_ge())
}

/// The longest line kept while it can still be `LINE`.
const KEPT: usize = 64;

/// Reads a session's output for `LINE` as it streams, keeping its place
/// between reads, so a line split across two of them still counts.
///
/// A line counts only where the CLI's own text could not put it: on the
/// main screen (the fullscreen renderer draws everything on the alternate
/// one), begun at the first column (a line start, a carriage return, the
/// cursor put at column 1), with nothing else visible on it, and ended by a
/// carriage return or a line feed. Claude Code draws every message, tool
/// output and prompt indented or behind a marker ("⏺ ", "  ⎿ ", "> "), so a
/// model's reply saying the words is not that line.
#[derive(Default)]
pub(super) struct ExitLine {
    /// 0 text, 1 after ESC, 2 in a CSI, 3 in an OSC, 4 after ESC in an OSC.
    state: u8,
    params: Vec<u8>,
    /// The alternate screen is up (`?1049h`, `?1047h`, `?47h`).
    alternate: bool,
    /// What the line holds since it began at the first column; None once
    /// it cannot be `LINE`.
    line: Option<Vec<u8>>,
}

impl ExitLine {
    /// Reads `bytes`, and whether `LINE` was among them.
    pub(super) fn feed(&mut self, bytes: &[u8]) -> bool {
        let mut seen = false;
        for &b in bytes {
            self.state = match (self.state, b) {
                (0, 0x1b) => 1,
                (0, b'\r' | b'\n') => {
                    seen |= !self.alternate && self.line.as_deref() == Some(LINE);
                    self.line = Some(Vec::new());
                    0
                }
                (0, b) => {
                    if b < 0x20 || b == 0x7f {
                        self.line = None;
                    } else if let Some(line) = &mut self.line {
                        line.push(b);
                        if line.len() > KEPT {
                            self.line = None;
                        }
                    }
                    0
                }
                (1, b'[') => {
                    self.params.clear();
                    2
                }
                (1, b']') => 3,
                // Any other escape (a saved cursor restored, an index) may
                // move the cursor anywhere.
                (1, _) => {
                    self.line = None;
                    0
                }
                (2, 0x20..=0x3f) => {
                    if self.params.len() < KEPT {
                        self.params.push(b);
                    }
                    2
                }
                (2, 0x40..=0x7e) => {
                    self.csi(b);
                    0
                }
                (2, _) => 0,
                (3, 0x07) => 0,
                (3, 0x1b) => 4,
                (3, _) => 3,
                // ST (ESC \) ends the OSC; anything else after its ESC begins
                // an escape of its own.
                (4, b'\\') => 0,
                (4, b'[') => {
                    self.params.clear();
                    2
                }
                (4, _) => 0,
                _ => 0,
            };
        }
        seen
    }

    /// A CSI with `params`, ended by `last`: the screen it switches to, and
    /// where it leaves the cursor.
    fn csi(&mut self, last: u8) {
        let params = std::mem::take(&mut self.params);
        if let Some(modes) = params.strip_prefix(b"?") {
            if matches!(last, b'h' | b'l') && modes.split(|&c| c == b';').any(|m| matches!(m, b"1049" | b"1047" | b"47")) {
                self.alternate = last == b'h';
                self.line = None;
            }
            return;
        }
        let first_column = |n: Option<&[u8]>| n.is_none_or(|n| n.is_empty() || n == b"0" || n == b"1");
        self.line = match last {
            // To a row, at the column given: the first is a line begun.
            b'H' | b'f' => first_column(params.split(|&c| c == b';').nth(1)).then(Vec::new),
            // To the first column of a row below or above it, or of its own.
            b'E' | b'F' => Some(Vec::new()),
            b'G' | b'`' => first_column(Some(&params)).then(Vec::new),
            // Erasing and styling leave the cursor where it is.
            b'K' | b'J' | b'm' | b'X' => return,
            // Any other move, or a CSI not known, may leave it anywhere.
            _ => None,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Claude Code 2.1.332's last output in a clean worktree, from the
    /// second Ctrl+C to the removal (ConPTY, test-build/harness-a.log): its
    /// alternate screen left, the main one cleared row by row, the title
    /// emptied and the cursor shown.
    const CAPTURED: &[u8] = b"\x1b[?1006l\x1b[?1003l\x1b[?1002l\x1b[?1000l\r\n\
        \x1b[?25h\x1b[?1049l\x1b[>4m\x1b[?2031l\x1b[?2004l\x1b[?25l\x1b[H\x1b[K\r\n\x1b[K\r\n\
        \x1b[K\x1b[H\x1b]0;\x07\x1b[?25hRemoving worktree\xe2\x80\xa6\r\r\nWorktree removed (no changes)\r\r\n";

    fn seen(output: &[u8]) -> bool {
        ExitLine::default().feed(output)
    }

    #[test]
    fn claude_codes_removal_line_is_latched_whole_or_in_pieces() {
        assert!(seen(CAPTURED));
        for at in 1..CAPTURED.len() {
            let mut watch = ExitLine::default();
            let (a, b) = CAPTURED.split_at(at);
            assert!(watch.feed(a) || watch.feed(b), "split at {at}");
        }
        // After its fullscreen session: the alternate screen it ran on, left.
        let mut watch = ExitLine::default();
        assert!(!watch.feed(b"\x1b[?1049h\x1b[2J\x1b[1;1Hhello\r\n"));
        assert!(watch.feed(CAPTURED));
    }

    /// The words in what a session draws while it runs, the line's own
    /// bytes beside them, are no removal.
    #[test]
    fn the_words_in_ordinary_output_are_not_the_removal() {
        let ordinary: &[&[u8]] = &[
            // The fullscreen renderer's screen, the words alone on a row.
            b"\x1b[?1049h\x1b[5;1HRemoving worktree\xe2\x80\xa6\r\n",
            b"\x1b[?1049h\x1b[HRemoving worktree\xe2\x80\xa6\x1b[K\r\n",
            // A reply, a tool's output and a prompt on the main screen.
            "\u{23fa} Removing worktree\u{2026}\r\n".as_bytes(),
            "  \u{23bf}  Removing worktree\u{2026}\r\n".as_bytes(),
            b"> Removing worktree\xe2\x80\xa6\r\n",
            b"\x1b[3;5HRemoving worktree\xe2\x80\xa6\r\n",
            b"\x1b[2CRemoving worktree\xe2\x80\xa6\r\n",
            // More on the line, or the words cut short.
            b"\r\nRemoving worktree\xe2\x80\xa6 done\r\n",
            b"\r\nRemoving worktree\xe2\x80\xa6\tx\r\n",
            b"\r\nRemoving worktree\r\n",
            b"\r\nRemoving worktree...\r\n",
            b"\r\nRemoving worktree\xe2\x80\xa6",
        ];
        for output in ordinary {
            assert!(!seen(output), "{:?}", String::from_utf8_lossy(output));
        }
        // On the line after one of them, still the removal.
        let mut both = b"\x1b[?1049h\x1b[5;1HRemoving worktree\xe2\x80\xa6\r\n".to_vec();
        both.extend_from_slice(CAPTURED);
        assert!(seen(&both));
    }

    #[test]
    fn only_claude_code_since_the_version_seen_is_watched() {
        assert!(watched(Provider::Claude, Some("2.1.332")));
        assert!(watched(Provider::Claude, Some("2.1.340")));
        assert!(!watched(Provider::Claude, Some("2.1.331")));
        assert!(!watched(Provider::Claude, None));
        assert!(!watched(Provider::Codex, Some("2.1.332")));
    }
}

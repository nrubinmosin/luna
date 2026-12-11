//! Ephemeral retry state. Neither a hook request nor an MCP answer is an
//! operator decision. The holder must authorize a decision before calling
//! `answer` and must ask policy again before consuming a grant.

use super::launch::{Mode, ACTION_MAX};
use super::runtime::End;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const ASK_LIFETIME: Duration = Duration::from_secs(90);
const GRANT_LIFETIME: Duration = Duration::from_secs(30);
const MAX_ASKS: usize = 32;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct CommandKey {
    pub environment: String,
    pub session: String,
    pub launch: String,
    pub cwd: PathBuf,
    pub command: String,
    execution: Option<(super::shell::Dialect, bool, String)>,
}

impl CommandKey {
    pub(super) fn new(environment: &str, session: &str, launch: &str, cwd: &Path, command: &str) -> Option<Self> {
        if !cwd.is_absolute() || session.is_empty() || launch.is_empty() || command.is_empty() {
            return None;
        }
        // The structured key normalizes the source of each field, but keeps
        // shell bytes intact. Stripping quotes, line endings, or whitespace
        // can change what an ambiguous command does on retry.
        Some(Self {
            environment: environment.into(),
            session: session.into(),
            launch: launch.into(),
            cwd: cwd.into(),
            command: command.into(),
            execution: None,
        })
    }

    pub(super) fn with_execution(mut self, action: &super::ShellAction<'_>) -> Self {
        self.execution = Some((action.shell, action.plain, action.profiles.to_owned()));
        self
    }

    pub(super) fn fits_ask(&self) -> bool {
        self.command.len() <= ACTION_MAX
    }

    fn same_chat(&self, other: &Self) -> bool {
        self.environment == other.environment && self.session == other.session
    }

    fn same_command(&self, other: &Self) -> bool {
        self.same_chat(other) && self.cwd == other.cwd && self.command == other.command
    }
}

#[derive(Clone)]
pub(super) struct Ask {
    pub nonce: String,
    pub command: CommandKey,
    expiry: Instant,
    granted: bool,
    // The operator still answers the originating generation. A normally
    // completed helper can advance the retry, but only to its next turn.
    carry: Option<(Mode, Option<String>)>,
}

#[derive(Default)]
pub(super) struct Pending(Vec<Ask>);

impl Pending {
    fn prune(&mut self, now: Instant) {
        self.0.retain(|ask| now < ask.expiry);
    }

    pub(super) fn offer(&mut self, now: Instant, nonce: String, command: CommandKey) -> Option<Ask> {
        self.prune(now);
        // One outstanding command per chat. Do not replace it with a
        // retry or with a different request while an operator reads it.
        if !command.fits_ask() || self.0.len() >= MAX_ASKS || self.0.iter().any(|ask| ask.nonce == nonce || ask.command.same_chat(&command))
        {
            return None;
        }
        let ask = Ask { nonce, command, expiry: now + ASK_LIFETIME, granted: false, carry: None };
        self.0.push(ask.clone());
        Some(ask)
    }

    pub(super) fn answer(&mut self, now: Instant, nonce: &str, command: &CommandKey, allow: bool, active: bool) -> bool {
        self.prune(now);
        let Some(at) = self.0.iter().position(|a| {
            a.nonce == nonce
                && a.command.same_command(command)
                && a.command.launch == command.launch
                && !a.granted
                && (active || a.carry.is_some())
        }) else {
            return false;
        };
        if allow {
            self.0[at].granted = true;
            self.0[at].expiry = now + GRANT_LIFETIME;
        } else {
            self.0.swap_remove(at);
        }
        true
    }

    pub(super) fn take(&mut self, now: Instant, command: &CommandKey) -> bool {
        self.prune(now);
        let Some(at) = self.0.iter().position(|a| {
            a.granted
                && a.command.same_command(command)
                && a.command.execution == command.execution
                && match &a.carry {
                    None => a.command.launch == command.launch,
                    Some((_, next)) => next.as_ref() == Some(&command.launch),
                }
        }) else {
            return false;
        };
        self.0.swap_remove(at);
        true
    }

    pub(super) fn start(&mut self, id: &str, generation: &str, mode: Mode) {
        for ask in self.0.iter_mut().filter(|a| a.command.session == id) {
            if let Some((provider_mode, next @ None)) = &mut ask.carry {
                if *provider_mode == mode {
                    *next = Some(generation.to_owned());
                }
            }
        }
    }

    pub(super) fn end(&mut self, id: &str, generation: &str, mode: Mode, end: End) {
        self.0.retain_mut(|a| {
            if a.command.session != id {
                return true;
            }
            if a.command.launch == generation {
                if end == End::Completed && mode.helper() {
                    a.carry = Some((mode, None));
                    return true;
                }
                return false;
            }
            if let Some((_, next)) = &mut a.carry {
                if next.as_deref() == Some(generation) {
                    if end != End::FailedStart {
                        return false;
                    }
                    *next = None;
                }
            }
            true
        });
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn retry_is_bound_to_session_and_command() {
        let now = Instant::now();
        let key = |env, chat, launch, cwd, command| CommandKey::new(env, chat, launch, Path::new(cwd), command).unwrap();
        let mut pending = Pending::default();
        let actual = key("env", "chat", "launch", "/work", "docker stop id");
        pending.offer(now, "nonce".into(), actual.clone()).unwrap();

        assert!(!pending.take(now, &actual), "a hook merely asking is not permission");
        for wrong in [
            key("other-env", "chat", "launch", "/work", "docker stop id"),
            key("env", "other-chat", "launch", "/work", "docker stop id"),
            key("env", "chat", "new-launch", "/work", "docker stop id"),
            key("env", "chat", "launch", "/elsewhere", "docker stop id"),
            key("env", "chat", "launch", "/work", "docker stop other-id"),
        ] {
            assert!(!pending.answer(now, "nonce", &wrong, true, true));
            assert!(!pending.take(now, &wrong));
        }
        assert!(!pending.answer(now, "wrong-nonce", &actual, true, true));
        assert!(pending.answer(now, "nonce", &actual, true, true));
        assert!(!pending.answer(now, "nonce", &actual, true, true), "answer replay");
        assert!(pending.take(now, &actual));
        assert!(!pending.take(now, &actual), "grant replay");
    }

    #[test]
    fn pending_and_granted_requests_expire() {
        let now = Instant::now();
        let command = CommandKey::new("env", "chat", "launch", Path::new("/work"), "docker stop id").unwrap();
        let mut pending = Pending::default();
        pending.offer(now, "old".into(), command.clone()).unwrap();
        assert!(!pending.answer(now + ASK_LIFETIME, "old", &command, true, true));
        pending.offer(now, "new".into(), command.clone()).unwrap();
        assert!(pending.answer(now, "new", &command, true, true));
        assert!(!pending.take(now + GRANT_LIFETIME, &command));
        assert!(!pending.answer(now + GRANT_LIFETIME, "new", &command, true, true));
    }

    #[test]
    fn helper_handoff_keeps_the_origins_answer_and_admits_only_the_next_matching_turn() {
        let now = Instant::now();
        let cwd = Path::new("/work");
        let action = super::super::ShellAction {
            command: "docker compose up",
            cwd,
            profiles: "debug",
            plain: true,
            shell: super::super::shell::Dialect::Bash,
        };
        let key = |launch| CommandKey::new("env", "helper", launch, cwd, action.command).unwrap();
        let mut pending = Pending::default();
        pending.offer(now, "nonce".into(), key("origin").with_execution(&action)).unwrap();
        pending.end("helper", "origin", Mode::CodexHelper, End::Completed);
        assert!(pending.answer(now, "nonce", &key("origin"), true, false));
        pending.start("helper", "interactive", Mode::Codex);
        assert!(!pending.take(now, &key("interactive").with_execution(&action)));
        pending.start("helper", "failed", Mode::CodexHelper);
        pending.end("helper", "failed", Mode::CodexHelper, End::FailedStart);
        assert!(!pending.take(now, &key("failed").with_execution(&action)));
        pending.start("helper", "next", Mode::CodexHelper);
        assert!(!pending.take(now, &key("next").with_execution(&super::super::ShellAction { profiles: "other", ..action })));
        assert!(pending.take(now, &key("next").with_execution(&action)));
        assert!(!pending.take(now, &key("next").with_execution(&action)));
    }
}

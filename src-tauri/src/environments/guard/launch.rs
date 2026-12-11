use super::Decision;
use serde_json::{json, Value};
use std::path::Path;

pub(crate) const TIMEOUT: u64 = 8;
pub(super) const ACTION_MAX: usize = 8 * 1024;
pub(crate) const URL_ENV: &str = "LUNA_DOCKER_GUARD_URL";
const DOWN: &str = "The Docker check is unavailable. The command was not approved.";
const RETRY: &str = "Get explicit operator approval in Luna before retrying this exact command.";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    ClaudeChat,
    ClaudeHelper,
    Codex,
    CodexHelper,
}

impl Mode {
    pub(super) fn arg(self) -> &'static str {
        match self {
            Self::ClaudeChat => "claude-chat",
            Self::ClaudeHelper => "claude-helper",
            Self::Codex | Self::CodexHelper => "codex",
        }
    }

    pub(crate) fn matcher(self) -> &'static str {
        match self {
            Self::ClaudeChat | Self::ClaudeHelper => "Bash|PowerShell",
            Self::Codex | Self::CodexHelper => "Bash",
        }
    }

    pub(super) fn helper(self) -> bool {
        matches!(self, Self::ClaudeHelper | Self::CodexHelper)
    }

    pub(super) fn reply(self, decision: Decision) -> Value {
        let (decision, reason) = match decision {
            Decision::Pass => return json!({}),
            Decision::Unavailable(reason) => ("deny", reason.to_owned()),
            Decision::NeedsConfirmation(reason) if self == Self::ClaudeChat => ("ask", reason.to_owned()),
            Decision::NeedsConfirmation(reason) => ("deny", format!("{reason} {RETRY}")),
        };
        json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": decision,
                "permissionDecisionReason": reason
            }
        })
    }
}

// The provider's POSIX launcher runs this fixed command. The hook URL and
// credential are inherited, never an argument. If Luna cannot start or
// reach the guard, still print a valid deny rather than an empty success.
pub(super) fn command(exe: &Path, mode: Mode) -> Result<String, &'static str> {
    let exe = exe.to_str().filter(|s| exe.is_absolute() && !s.chars().any(char::is_control)).ok_or("invalid guard executable")?;
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let unavailable = mode.reply(Decision::Unavailable(DOWN)).to_string();
    Ok(format!("{} docker-guard {} || printf '%s\\n' {}", quote(exe), mode.arg(), quote(&unavailable)))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn observed_windows_hook_contract_has_no_affirmative_permission_override() {
        for mode in [Mode::ClaudeChat, Mode::ClaudeHelper, Mode::Codex] {
            assert_eq!(mode.reply(Decision::Pass), json!({}));
            let reply = mode.reply(Decision::NeedsConfirmation("test"));
            let output = &reply["hookSpecificOutput"];
            assert_eq!(output["hookEventName"], "PreToolUse");
            assert_eq!(output["permissionDecision"], if mode == Mode::ClaudeChat { "ask" } else { "deny" });
            let denied = mode.reply(Decision::Unavailable("not verified"));
            assert_eq!(denied["hookSpecificOutput"]["permissionDecision"], "deny");
        }
        assert_eq!(Mode::ClaudeChat.matcher(), "Bash|PowerShell");
        assert_eq!(Mode::Codex.matcher(), "Bash");
        let hook = command(Path::new("/a'b/luna"), Mode::Codex).unwrap();
        assert!(hook.starts_with("'/a'\\''b/luna' docker-guard codex || printf"));
        assert!(!hook.contains("127.0.0.1"));
    }
}

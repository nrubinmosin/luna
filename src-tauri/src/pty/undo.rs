//! Composer undo requested by the window. Resolve it in the core that
//! launched the CLI and owns the account and project paths.

use crate::provider::Provider;
use serde_json::Value;
use std::path::Path;

pub(super) struct Undo {
    provider: Provider,
    account: String,
    folder: String,
    trust_key: Option<String>,
}

impl Undo {
    pub(super) fn at_launch(
        provider: Provider,
        version: Option<&str>,
        account: &str,
        folder: &str,
        trust_key: Option<String>,
        args: &[String],
    ) -> Option<Self> {
        let version = semver::Version::parse(version?).ok()?;
        if !version.pre.is_empty() || !default_undo(provider, &version) {
            return None;
        }
        // Codex loads the new checkout's config after it creates the
        // worktree. Luna has no project layers for it at launch.
        if provider == Provider::Codex
            && args.iter().any(|arg| matches!(arg.as_str(), "--worktree" | "--profile") || arg.starts_with("--profile="))
        {
            return None;
        }
        let undo = Self { provider, account: account.into(), folder: folder.into(), trust_key };
        undo.key().is_some().then_some(undo)
    }

    /// Settings may be reloaded within a running CLI. Recheck on the PTY
    /// writer, away from the session lock, before sending the same binding.
    pub(super) fn key(&self) -> Option<&'static [u8]> {
        match self.provider {
            Provider::Claude => claude_undo_in(Path::new(&self.account)).then_some(b"\x1f".as_slice()),
            Provider::Codex => {
                crate::codex::config::alt_z_undo(&self.account, &self.folder, self.trust_key.as_deref()).then_some(b"\x1bz".as_slice())
            }
        }
    }
}

fn default_undo(provider: Provider, version: &semver::Version) -> bool {
    match provider {
        Provider::Claude => version.major == 2 && version.minor == 1 && version.patch >= 325,
        Provider::Codex => version.major == 0 && matches!((version.minor, version.patch), (171..=179, 0) | (176, 1) | (177, 1..=4)),
    }
}

fn claude_undo_in(account: &Path) -> bool {
    match crate::boundary::read_settings_file(&account.join("keybindings.json"), crate::boundary::SETTINGS_MAX) {
        Ok(None) => true,
        Ok(Some(bytes)) => serde_json::from_slice::<Value>(&bytes).is_ok_and(|config| keeps_claude_undo(&config)),
        Err(_) => false,
    }
}

fn keeps_claude_undo(config: &Value) -> bool {
    let Some(bindings) = config.get("bindings").and_then(Value::as_array) else { return false };
    bindings.iter().all(|block| {
        block.get("bindings").and_then(Value::as_object).is_some_and(|keys| {
            keys.iter().all(|(key, action)| {
                let chat_undo = block["context"] == "Chat" && action == "chat:undo";
                let key = key.to_ascii_lowercase().replace("control+", "ctrl+");
                if key.split_whitespace().any(claude_undo_key) {
                    chat_undo && claude_undo_key(key.trim())
                } else {
                    action != "chat:undo"
                }
            })
        })
    })
}

fn claude_undo_key(key: &str) -> bool {
    matches!(key, "ctrl+_" | "ctrl+shift+-" | "shift+ctrl+-" | "ctrl+shift+_" | "shift+ctrl+_")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn codex_default_undo_starts_in_0171() {
        for (version, available) in [
            ("0.169.0", false),
            ("0.170.0", false),
            ("0.171.0", true),
            ("0.176.1", true),
            ("0.178.0", true),
            ("0.179.1", false),
            ("0.180.0", false),
        ] {
            assert_eq!(default_undo(Provider::Codex, &semver::Version::parse(version).unwrap()), available);
        }
    }

    #[test]
    fn the_writer_uses_undo_only_with_a_known_version_and_binding() {
        crate::codex::config::use_empty_machine_layers_for_test();
        let project = crate::golden::project();
        let account = Path::new(&project).join("account");
        std::fs::create_dir_all(&account).unwrap();
        let launch = |provider, version| Undo::at_launch(provider, version, account.to_str().unwrap(), &project, None, &[]);
        assert!(launch(Provider::Codex, None).is_none());
        assert!(launch(Provider::Codex, Some("0.170.0")).is_none());
        assert!(launch(Provider::Codex, Some("0.178.0-alpha.1")).is_none());
        let codex = launch(Provider::Codex, Some("0.178.0")).unwrap();
        let claude = launch(Provider::Claude, Some("2.1.353")).unwrap();
        assert_eq!(codex.key(), Some(b"\x1bz".as_slice()));
        assert_eq!(claude.key(), Some(b"\x1f".as_slice()));

        std::fs::write(account.join("config.toml"), "[tui.keymap.composer]\nsubmit = 'alt-z'\n").unwrap();
        std::fs::write(account.join("keybindings.json"), r#"{"bindings":[{"context":"Chat","bindings":{"ctrl+_":"chat:submit"}}]}"#)
            .unwrap();
        assert!(codex.key().is_none());
        assert!(claude.key().is_none());
        assert!(launch(Provider::Codex, Some("0.178.0")).is_none());
        assert!(launch(Provider::Claude, Some("2.1.353")).is_none());
    }

    #[test]
    fn claude_undo_allows_other_bindings_and_checks_both_undo_aliases() {
        for (keys, available) in [
            (json!({"ctrl+g": "chat:externalEditor"}), true),
            (json!({"ctrl+_": "chat:undo"}), true),
            (json!({"control+_": null}), false),
            (json!({"shift+ctrl+-": "chat:submit"}), false),
            (json!({"ctrl+_ x": "chat:submit"}), false),
            (json!({"ctrl+u": "chat:undo"}), false),
        ] {
            assert_eq!(keeps_claude_undo(&json!({"bindings": [{"context": "Chat", "bindings": keys}]})), available);
        }
    }

    #[test]
    fn claude_undo_recognizes_control_spellings_and_shifted_minus() {
        let allowed = |key: &str, action: &str| keeps_claude_undo(&json!({"bindings": [{"context": "Chat", "bindings": {key: action}}]}));
        for key in ["ctrl+_", "Ctrl+_", "control+_", "ctrl+shift+-", "SHIFT+CONTROL+-", "ctrl+shift+_", "shift+ctrl+_"] {
            assert!(allowed(key, "chat:undo"), "{key}");
            assert!(!allowed(key, "chat:submit"), "{key}");
            assert!(!allowed(&format!("ctrl+x {key}"), "chat:submit"), "{key} in a chord");
        }
        assert!(allowed("ctrl+alt+_", "chat:submit"));
    }
}

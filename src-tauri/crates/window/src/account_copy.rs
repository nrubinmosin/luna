//! What Copy now does with what an account has of its own: the words of its
//! question, and what the copy's own tests hold it to (the core's
//! account_settings/sync.rs).

use crate::panels::Provider;

/// Something an account has of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Own {
    SignIn,
    TrustedProjects,
    /// What Codex was told to trust of the account's hooks.
    HookApprovals,
    LibraryHooks,
    /// Those Codex reads from `hooks.json`, which no copy touches.
    HooksFile,
    /// Those in the file that is copied.
    Hooks,
    PermissionRules,
}

impl Own {
    fn words(self, cli: Provider) -> &'static str {
        match self {
            Own::SignIn => "sign-ins",
            Own::TrustedProjects => "trusted projects",
            Own::HookApprovals => "hook approvals",
            Own::LibraryHooks => "hooks from the Library",
            Own::HooksFile => "hooks in hooks.json",
            Own::Hooks if cli == Provider::Codex => "hooks in config.toml",
            Own::Hooks => "hooks",
            Own::PermissionRules => "permission rules",
        }
    }
}

/// What the account keeps.
pub fn stays(cli: Provider) -> &'static [Own] {
    match cli {
        Provider::Claude => &[Own::SignIn, Own::LibraryHooks],
        Provider::Codex => &[Own::SignIn, Own::TrustedProjects, Own::HookApprovals, Own::HooksFile, Own::LibraryHooks],
    }
}

/// What gives way to the source's, of what a person may not expect to.
pub fn goes(cli: Provider) -> &'static [Own] {
    match cli {
        Provider::Claude => &[Own::Hooks, Own::PermissionRules],
        Provider::Codex => &[Own::Hooks],
    }
}

/// "sign-ins and hooks from the Library".
pub(crate) fn listed(own: &[Own], cli: Provider) -> String {
    crate::library::list(&own.iter().map(|own| own.words(cli).to_owned()).collect::<Vec<_>>())
}

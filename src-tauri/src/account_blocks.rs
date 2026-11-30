//! Provider refusals follow the account folder's identity. Only structured
//! CLI evidence changes admission; prompts and terminal text never do.

use crate::provider::Provider;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub(crate) const CLAUDE_VERIFICATION: &str = "Your account can't receive replies from Claude right now.";

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Reason {
    OrganizationNotAllowed,
    AccountOnHold,
    VerificationRequired,
}

impl Reason {
    pub(crate) fn from_claude(kind: &str) -> Option<Self> {
        match kind {
            "oauth_org_not_allowed" => Some(Self::OrganizationNotAllowed),
            "account_on_hold" => Some(Self::AccountOnHold),
            "verification_required" => Some(Self::VerificationRequired),
            _ => None,
        }
    }

    fn text(self) -> &'static str {
        match self {
            Self::OrganizationNotAllowed => "Claude Code reports that the organization is not allowed.",
            Self::AccountOnHold => "Claude Code reports that the account is on hold.",
            Self::VerificationRequired => "Claude Code requires account verification before it can reply.",
        }
    }
}

/// Claude Code emits an assistant frame for a refusal as well as for a
/// model response. Only the CLI's own synthetic error or a real model
/// response is evidence, never nested agents or synthetic local messages.
pub(crate) fn claude_assistant(v: &serde_json::Value) -> Option<Option<Reason>> {
    if v["type"] != "assistant"
        || v["isSidechain"] == true
        || v["isMeta"] == true
        || v["is_meta"] == true
        || v["parent_tool_use_id"].is_string()
        || v["agent_id"].is_string()
    {
        return None;
    }
    if let Some(kind) = v["error"].as_str() {
        return Reason::from_claude(kind).map(Some);
    }
    let model = v["message"]["model"].as_str()?;
    (!model.is_empty() && !model.starts_with('<') && v["isApiErrorMessage"] != true).then_some(None)
}

/// A later observation wins across concurrent sessions. Keep the timestamp of
/// a recovery so a previous session still displaying its refusal stays older.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Observation {
    pub(crate) at: u64,
    pub(crate) blocked: Option<Reason>,
}

pub(crate) fn claude_observation(v: &serde_json::Value) -> Option<Observation> {
    let blocked = claude_assistant(v)?;
    let at = u64::try_from(v["timestamp"].as_str()?.parse::<jiff::Timestamp>().ok()?.as_millisecond()).ok()?;
    Some(Observation { at, blocked })
}

pub(crate) type Health = HashMap<String, Observation>;

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Blocked {
    pub(crate) reason: &'static str,
    last_seen_at_ms: u64,
}

fn is_new(health: &Health, id: &str, next: Observation) -> bool {
    health.get(id).is_none_or(|old| next.at > old.at || (next.at == old.at && old.blocked.is_some() && next.blocked.is_none()))
}

fn record(health: &mut Health, id: &str, next: Observation) -> bool {
    if !is_new(health, id, next) {
        return false;
    }
    health.insert(id.to_owned(), next);
    true
}

pub(crate) fn observe(id: Option<&str>, next: Observation) {
    let Some(id) = id else { return };
    // Recheck under the file lock. Keep healthy observations too, even when
    // the session they came from closes before an older refusal arrives.
    if !is_new(&crate::settings::get().provider_account_health, id, next) {
        return;
    }
    let mut changed = false;
    let result = crate::settings::update(|s| {
        let health = &mut s.provider_account_health;
        let was_blocked = health.get(id).is_some_and(|old| old.blocked.is_some());
        changed = record(health, id, next) && (was_blocked || next.blocked.is_some());
    });
    match result {
        Ok(()) if changed => crate::emit::to_ui("accounts://health", ()),
        Ok(()) => {}
        Err(e) => crate::log::warn("accounts", &format!("provider health: {e}")),
    }
}

/// Drop records absent from a complete identity scan of the active root.
/// Preserve the snapshot if any account could not be opened, and preserve
/// observations made while the scan was in progress.
pub(crate) fn prune(accounts: &[crate::accounts::AccountInfo], snapshot: &crate::settings::Settings) {
    use std::collections::HashSet;
    let old = &snapshot.provider_account_health;
    if old.is_empty() {
        return;
    }
    let found: Option<HashSet<_>> =
        accounts.iter().filter(|a| a.provider == Provider::Claude).map(|a| crate::accounts::folder_identity(&a.path)).collect();
    let Some(found) = found else { return };
    if old.keys().all(|id| found.contains(id)) {
        return;
    }
    if let Err(e) = crate::settings::update(|s| {
        if s.accounts_root == snapshot.accounts_root {
            s.provider_account_health.retain(|id, observed| found.contains(id) || old.get(id) != Some(observed));
        }
    }) {
        crate::log::warn("accounts", &format!("pruning provider health: {e}"));
    }
}

pub(crate) fn for_account(provider: Provider, path: &str) -> Option<Blocked> {
    let health = crate::settings::get().provider_account_health;
    if provider != Provider::Claude || health.is_empty() {
        return None;
    }
    blocked(&health, &crate::accounts::folder_identity(path)?)
}

fn blocked(health: &Health, id: &str) -> Option<Blocked> {
    let observation = health.get(id)?;
    Some(Blocked { reason: observation.blocked?.text(), last_seen_at_ms: observation.at })
}

pub(crate) fn check(provider: Provider, path: &str) -> Result<(), String> {
    refuse(for_account(provider, path))
}

pub(crate) fn check_identity(provider: Provider, id: Option<&str>) -> Result<(), String> {
    let block = id.filter(|_| provider == Provider::Claude).and_then(|id| blocked(&crate::settings::get().provider_account_health, id));
    refuse(block)
}

fn refuse(block: Option<Blocked>) -> Result<(), String> {
    match block {
        Some(block) => Err(format!("The provider blocked this account. {}", block.reason)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_structured_account_refusal_or_a_real_model_response_is_evidence() {
        let mut row = json!({
            "type": "assistant", "error": "verification_required", "isApiErrorMessage": true,
            "message": { "model": "<synthetic>", "content": [{ "type": "text", "text": CLAUDE_VERIFICATION }] }
        });
        assert_eq!(claude_assistant(&row), Some(Some(Reason::VerificationRequired)));
        row["error"] = json!("rate_limit");
        assert_eq!(claude_assistant(&row), None);
        row["error"] = json!("model_not_found");
        assert_eq!(claude_assistant(&row), None);
        row["error"] = json!(null);
        row["isApiErrorMessage"] = json!(false);
        assert_eq!(claude_assistant(&row), None);
        row["message"]["model"] = json!("claude-haiku-test");
        assert_eq!(claude_assistant(&row), Some(None));
        row["type"] = json!("user");
        assert_eq!(claude_assistant(&row), None);
    }

    #[test]
    fn a_new_model_reply_clears_only_an_older_refusal_of_that_account() {
        let mut health = Health::new();
        let refusal = Observation { at: 20, blocked: Some(Reason::VerificationRequired) };
        assert!(record(&mut health, "one", refusal));
        let block = blocked(&health, "one").unwrap();
        assert!(block.reason.contains("verification"));
        assert_eq!(block.last_seen_at_ms, 20);
        assert!(!record(&mut health, "one", Observation { at: 19, blocked: None }));
        assert!(record(&mut health, "two", Observation { at: 21, blocked: None }));
        assert!(blocked(&health, "one").is_some());
        assert!(record(&mut health, "one", Observation { at: 21, blocked: None }));
        assert!(blocked(&health, "one").is_none());
        assert!(!record(&mut health, "one", refusal));
        assert!(record(&mut health, "one", Observation { at: 22, ..refusal }));
        assert!(blocked(&health, "one").is_some());
    }

    #[test]
    fn a_closed_healthy_session_still_outweighs_a_late_older_refusal() {
        let mut health = Health::new();
        assert!(record(&mut health, "one", Observation { at: 21, blocked: None }));
        // The process is gone, and Luna can read the watermark after restart.
        let mut restored: Health = serde_json::from_slice(&serde_json::to_vec(&health).unwrap()).unwrap();
        assert!(!record(&mut restored, "one", Observation { at: 20, blocked: Some(Reason::VerificationRequired) }));
        assert!(blocked(&restored, "one").is_none());
    }

    #[test]
    fn a_complete_account_scan_prunes_only_missing_identities() {
        let dir = crate::paths::data_dir().join(format!("prune-account-test-{}", crate::secret::random_hex(8)));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.to_string_lossy().into_owned();
        let id = crate::accounts::folder_identity(&path).unwrap();
        let missing = format!("{id}-missing");
        let observed = Observation { at: 1, blocked: Some(Reason::AccountOnHold) };
        observe(Some(&id), observed);
        observe(Some(&missing), observed);
        let mut snapshot = crate::settings::get();
        snapshot.provider_account_health.retain(|key, _| key == &id || key == &missing);
        let account = |path| crate::accounts::AccountInfo { provider: Provider::Claude, name: "sample".into(), path };
        prune(&[account(dir.join("absent").to_string_lossy().into_owned())], &snapshot);
        assert!(crate::settings::get().provider_account_health.contains_key(&missing));
        prune(&[account(path)], &snapshot);
        let health = crate::settings::get().provider_account_health;
        assert!(health.contains_key(&id));
        assert!(!health.contains_key(&missing));
        crate::settings::update(|s| {
            s.provider_account_health.remove(&id);
        })
        .unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}

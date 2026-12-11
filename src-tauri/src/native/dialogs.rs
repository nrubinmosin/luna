//! The recovery dialog's desktop commands. Session and new-chat commands,
//! including account defaults, models, folder checks and trust, belong to the core.

use super::Command;
use serde::Serialize;
use serde_json::Value;

fn answer<T: Serialize>(value: T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|e| e.to_string())
}

/// Every command of the dialogs' the window may call, by name.
pub(super) const OWN: &[(&str, Command)] =
    &[("crash_report", |_| answer(crate::lifecycle::previous_crash())), ("restart_window", super::desktop::restart_window)];

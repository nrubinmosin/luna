//! Neither a core response nor a pathname can decide which desktop authority
//! a window command has. The originating attachment is supplied by the host.

use super::{corecmd, panels, Command, Lane};
use luna_window::identity::Binding;
use serde_json::Value;
use std::sync::Arc;

type Request = dyn Fn(&Binding, String, Value, Option<std::time::Duration>) -> Result<Value, String> + Send + Sync;
type Transmit = dyn Fn(&Binding, String, Value) -> Result<(), String> + Send + Sync;

/// The attachment layer binds these to an inspected target and one generation.
/// A guest attachment has no fallback to the ordinary local core link.
#[derive(Clone)]
pub(super) struct Guest {
    pub id: Arc<str>,
    pub generation: u64,
    pub binding: Arc<dyn Fn() -> Binding + Send + Sync>,
    pub request: Arc<Request>,
    pub send: Arc<Transmit>,
    pub outputs: Arc<super::Outputs>,
}

fn owns_desktop(cmd: &str) -> bool {
    matches!(
        cmd,
        "coordinate_environment"
            | "settings_unread"
            | "settings_defaults"
            | "read_text_file"
            | "open_text_file_editor"
            | "open_text_file_folder"
            | "open_session_folder"
            | "open_pane_folder"
            | "pane_repository"
            | "library_open"
            | "library_overview"
            | "library_sync"
            | "library_set_source"
            | "library_system_reset"
            | "library_new_skill"
            | "library_delete_skill"
            | "library_new_instructions"
            | "library_rename_instructions"
            | "library_delete_instructions"
            | "library_read"
            | "library_write_checked"
            | "library_check_system"
            | "library_system_compare"
            | "library_rename_skill"
            | "update_check"
            | "update_download"
            | "update_install"
            | "stop_all_sessions"
            | "update_called_off"
            | "core_restart"
            | "core_state"
            | "power_state"
            | "set_keep_awake"
            | "arm_power_off"
            | "disarm_power_off"
            | "tray_awake"
            | "window_state"
            | "flush_window_state"
            | "save_window_state"
            | "gsync_status"
            | "gsync_turn_off"
    )
}

pub(super) fn guard(cmd: &str) -> Result<(), String> {
    if owns_desktop(cmd) || corecmd::shared_account_command(cmd) {
        Err("This action is only available on This PC".into())
    } else {
        Ok(())
    }
}

impl Guest {
    pub fn call(
        &self,
        origin: &Binding,
        cmd: &str,
        args: Value,
        window: impl FnOnce(&str, Value) -> Result<Value, String>,
    ) -> Result<Value, String> {
        guard(cmd)?;
        let drafts = panels::drafts_for(Some(&self.id));
        if let Some(reply) = drafts.call(cmd, &args) {
            return reply;
        }
        match corecmd::lane(cmd) {
            Some(Lane::Call) => {
                let timeout = match cmd {
                    luna_window::cmd::SESSIONS_META => Some(luna_window::workspace::POLL_TIMEOUT),
                    luna_window::status::cmd::ORPHAN_SESSIONS => Some(luna_window::status::SCAN_TIMEOUT),
                    luna_window::cmd::FOLDER_CHILDREN | luna_window::cmd::PROJECT_FOLDER_CREATE => Some(std::time::Duration::from_secs(5)),
                    luna_window::cmd::READ_GUEST_TEXT_FILE => Some(std::time::Duration::from_secs(15)),
                    luna_window::cmd::GUEST_TEXT_FILE_MODIFIED => Some(std::time::Duration::from_secs(5)),
                    luna_window::panels::cmd::LIBRARY_FOLDER_OVERVIEW => Some(std::time::Duration::from_secs(5)),
                    _ => None,
                };
                let call = |args| (self.request)(origin, cmd.to_owned(), args, timeout);
                panels::adapt_core_call(&drafts, cmd, args, call)
            }
            Some(Lane::Send) => Err(format!("{cmd} is sent, not called")),
            None if cmd == "write_account_config_checked" => {
                panels::save_account_config_with(args, |args| (self.request)(origin, "save_account_config".into(), args, None))
            }
            None if matches!(cmd, "window_prefs" | "app_version" | "crash_report" | "restart_window") => window(cmd, args),
            None => Err(format!("{cmd} is unavailable for an environment")),
        }
    }

    pub fn send(&self, origin: &Binding, cmd: &str, args: Value, window: impl FnOnce(&str) -> Option<Command>) -> Result<(), String> {
        guard(cmd)?;
        let drafts = panels::drafts_for(Some(&self.id));
        if let Some(reply) = drafts.send(cmd, &args) {
            return reply.map(drop);
        }
        if matches!(cmd, "set_window_theme" | "set_window_prefs" | "quit_refused") {
            return window(cmd).ok_or("Unknown window preference")?(args).map(drop);
        }
        if corecmd::lane(cmd) != Some(Lane::Send) {
            return Err(format!("{cmd} is not sent to the core"));
        }
        (self.send)(origin, cmd.to_owned(), args)
    }
}

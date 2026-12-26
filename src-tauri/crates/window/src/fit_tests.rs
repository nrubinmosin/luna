//! Every control in reach on small screens. Each demo scene of the shots
//! (demo.rs; the light ones, since the theme changes no size) is opened over
//! its fake host, its popover, menu, panel or dialog opened as the shots open
//! it, at each of `SIZES` afresh (nothing scrolled), and every element named
//! with a selector (selector.rs) that is drawn there must be in reach:
//!
//! - inside the window and inside the content mask it was painted under,
//!   which every clipping ancestor narrows, with some size: a button cut off
//!   by its dialog's or panel's edge is caught though the dialog itself is on
//!   screen. One a scroller clips is in reach when wheeling that scroller
//!   brings it whole into view, as a person would;
//! - reached by a click at its middle: a hit test there finds its hitbox, so
//!   nothing drawn over it that takes the mouse (`occlude`) is in the way.
//!
//! A line of explanation (`ui::note`) must be no wider than the room it is
//! given: one that does not wrap loses its end.
//!
//! A scene that opens something names what it opens (`OPENS`), which must be
//! drawn at every size before and after the check, its frame fitting as it
//! opened, with nothing scrolled; a drop-down whose face scrolls out of view,
//! even in part, must close (`SCROLL_AWAY`). The title bar's and the status bar's controls
//! must be drawn in every scene. What is out of reach today is listed exactly
//! (`KNOWN`).
//!
//! The test platform lays text out at 0.6 em a character, a little wider than
//! Cascadia Mono's 0.586, so what fits here fits on screen; button labels stay
//! on one line (`whitespace_nowrap`), so a row too narrow for its buttons
//! shows as a button past its edge. Selectors are recorded only in debug
//! builds, so this runs in CI's Linux and macOS jobs and not in the
//! release-built Windows tests; scripts/gpui-shots.ps1 -Fit runs it, and
//! shoots the scenes at the same sizes to look at.

#![cfg_attr(not(debug_assertions), allow(dead_code, unused_imports))]

use crate::demo::{self, Scene};
use crate::dto::ThemePref;
use crate::root::LunaWindow;
use crate::selector::{Selector, clips};
use crate::title_bar::NARROW_BELOW;
use gpui::{
    Bounds, Context, Entity, InteractiveElement, IntoElement, ParentElement, Pixels, Point, Render, ScrollDelta, ScrollEvent, Size,
    StatefulInteractiveElement, Styled, TestAppContext, VisualTestContext, Window, div, point, px, size,
};
use std::collections::BTreeSet;
use std::sync::Mutex;

/// The window's size in logical pixels and the display's scaling: the size
/// it first opens at, the size it was checked at before, and its minimum
/// (lib.rs `SIZE`, `MIN_SIZE`); then the laptop screens the WebView window
/// was measured on: 1280x720 and 1024x600, 1280x720 at 125% and 150%, and
/// 1024x600 at 150%. The last three are under the minimum: no window there
/// is as big as it asks, so they are checked as the screens they are.
/// scripts/gpui-shots.ps1 -Fit shoots the scenes at the same sizes.
pub const SIZES: [(f32, f32, f32); 8] = [
    (1280., 800., 1.),
    (1000., 700., 1.),
    (900., 600., 1.),
    (1280., 720., 1.),
    (1024., 600., 1.),
    (1024., 576., 1.25),
    (853., 480., 1.5),
    (683., 400., 1.5),
];

/// A size's name, as the findings and `KNOWN` give it.
fn size_name((w, h, scale): (f32, f32, f32)) -> String {
    if scale == 1. { format!("{w}x{h}") } else { format!("{w}x{h}@{scale}") }
}

/// How much of a control may not show on each side before it is cut off: a
/// pixel of rounding, and the border a control that clips its own children
/// takes off the mask its probe is painted under. Some of it must show in
/// any case: a control narrower than this is not let off.
const SLACK: f32 = 1.5;

/// The longest a wheel step scrolls, and how many a control may take.
const WHEEL: f32 = 40.;
const WHEELS: usize = 400;

/// What a scene must draw whatever it shows: the title bar's and the status
/// bar's controls.
const CAPTION_BUTTONS: [&str; 3] = ["window-min", "window-max", "window-close"];
const ALWAYS: &[&str] = &[
    "board-1",
    "board-2",
    "board-3",
    "board-4",
    "board-5",
    "layout-1",
    "layout-2",
    "layout-3",
    "layout-4",
    "clear-board",
    "auto-tile",
    "title-menu",
    "theme",
    "status-waiting",
    "status-background",
    "status-power",
];

/// AppKit draws its own caption buttons outside GPUI's selector tree.
fn required_selectors(native_controls: bool) -> impl Iterator<Item = &'static str> {
    let caption = if native_controls { &[][..] } else { &CAPTION_BUTTONS[..] };
    ALWAYS.iter().chain(caption).copied()
}

/// What a scene that opens something (an act, a menu, a click or driver
/// lines) must then draw, `shows`, or the check would measure the scene
/// beneath it and pass; and the popup's own frame, which must fit where it
/// opened, with nothing scrolled. A `narrow` one opens only on a window
/// narrower than `NARROW_BELOW`, where what it opens is; on a wider one the
/// scene is checked as one that opens nothing.
struct Opens {
    scene: &'static str,
    shows: &'static str,
    frame: Option<&'static str>,
    narrow: bool,
}

const fn opens(scene: &'static str, shows: &'static str) -> Opens {
    Opens { scene, shows, frame: None, narrow: false }
}

const fn popup(scene: &'static str, shows: &'static str, frame: &'static str) -> Opens {
    Opens { scene, shows, frame: Some(frame), narrow: false }
}

const fn narrow(o: Opens) -> Opens {
    Opens { narrow: true, ..o }
}

const OPENS: &[Opens] = &[
    popup("peek", "peek-close", "peek"),
    opens("chats-targets-three", "env-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-group-start"),
    popup("chats-targets-empty", "close-empty-target", "empty-target"),
    popup("pane-menu", "menu-delete", "pane-menu"),
    popup("pane-menu-narrow-left", "menu-copy-session-id", "pane-menu"),
    popup("pane-menu-bottom", "menu-delete", "pane-menu"),
    popup("properties-claude", "session-properties-close", "session-properties"),
    popup("properties-codex", "session-properties-close", "session-properties"),
    popup("properties-reroute", "session-properties-close", "session-properties"),
    popup("properties-state", "props-open-transcript", "session-properties"),
    popup("properties-command", "props-copy-command", "session-properties"),
    popup("properties-library", "props-library-entry-0", "session-properties"),
    popup("peek-menu", "menu-delete", "pane-menu"),
    popup("title-menu", "title-settings", "title-menu-list"),
    popup("sidebar-overlay", "new-chat", "sidebar-frame"),
    popup("sidebar-menu", "sidebar-menu-delete", "sidebar-menu"),
    popup("sidebar-menu-one-pane", "sidebar-menu-pane-add", "sidebar-menu"),
    popup("sidebar-menu-three-panes", "sidebar-menu-pane-3", "sidebar-menu"),
    popup("sidebar-menu-four-panes", "sidebar-menu-pane-4", "sidebar-menu"),
    opens("carry-over-pane", "landing"),
    popup("sidebar-menu-bottom", "sidebar-menu-delete", "sidebar-menu"),
    opens("sidebar-rename", "rename-input"),
    popup("status-update-panel", "update-install", "update-panel"),
    popup("status-update-unsaved", "update-retry", "update-panel"),
    popup("status-power-panel", "power-disarm", "power-panel"),
    narrow(popup("status-more", "status-update", "status-more-list")),
    popup("status-accounts-overflow", "status-accounts-more", "status-accounts-list"),
    popup("status-accounts-refused", "status-accounts-more", "status-accounts-list"),
    popup("status-helper-waiting", "helper-stop-h-ask", "helpers"),
    opens("orphan-ask", "orphans-kill"),
    opens("orphan-list", "orphan-kill-1"),
    opens("orphan-ask-one", "orphan-kill-yes-1"),
    popup("library", "library-close", "library"),
    popup("library-everyone", "lib-save", "library"),
    popup("library-everyone-end", "lib-save", "library"),
    popup("library-only-work", "lib-save", "library"),
    popup("library-place", "lib-save", "library"),
    popup("library-helpers", "lib-save", "library"),
    popup("library-inner", "lib-rule-change-1", "library"),
    popup("library-broken", "lib-save", "library"),
    popup("library-new-account", "lib-save", "library"),
    popup("library-environment-only", "lib-add-folder", "library"),
    popup("library-stopped-skill", "lib-rules-start-ci", "library"),
    popup("library-long", "lib-save", "library"),
    popup("library-rule", "lib-rule-done", "library"),
    popup("library-rule-environment", "lib-rule-done", "library"),
    popup("library-folder-browser", "guest-folder-current", "lib-guest-folder"),
    popup("library-folders", "lib-folders-done", "lib-folder-list"),
    popup("library-folder-remove", "lib-ask-yes", "lib-ask"),
    popup("library-group", "lib-new", "library"),
    popup("library-new-menu", "lib-new-skill", "lib-new-list"),
    popup("library-more-menu", "lib-delete", "lib-more-list"),
    popup("library-folder-menu", "lib-change", "lib-source-menu-list"),
    popup("library-split", "lib-save", "library"),
    popup("library-system", "lib-compare", "library"),
    popup("library-system-environment", "lib-compare", "library"),
    popup("library-hook", "lib-hook-share", "library"),
    popup("library-hook-environment", "lib-hook-more", "library"),
    popup("library-hook-missing", "lib-hook-share", "library"),
    popup("library-hook-codex", "lib-hook-share", "library"),
    popup("library-hook-http", "lib-hook-more", "library"),
    popup("library-hook-form", "lib-hook-save", "lib-hook-form"),
    popup("library-hook-events", "lib-hook-events-0", "lib-hook-events-list"),
    popup("library-hook-conflict", "lib-hook-save", "lib-hook-form"),
    popup("library-hook-drop", "lib-ask-yes", "lib-ask"),
    popup("library-hook-none", "lib-hooks-of-new", "library"),
    popup("library-hook-broken", "lib-hook-reload", "library"),
    popup("library-hook-remove", "lib-hook-yes", "lib-hook-question"),
    popup("library-shared", "lib-shared-edit", "library"),
    popup("library-shared-states", "lib-shared-way-claude-home-0", "library"),
    popup("library-shared-problems", "lib-shared-way-codex-old-0", "library"),
    popup("library-shared-program", "lib-shared-again", "library"),
    popup("library-shared-folder", "lib-shared-put-folder", "library"),
    popup("library-shared-broken", "lib-shared-look-broken", "library"),
    popup("library-shared-new", "lib-shared-look", "library"),
    popup("library-shared-deleted", "lib-shared-way-codex-main-0", "library"),
    popup("library-shared-claude-only", "lib-shared-edit", "library"),
    popup("library-shared-menu", "lib-shared-delete", "lib-shared-more-list"),
    popup("library-shared-rename", "lib-rename-ok", "lib-rename-sheet"),
    popup("library-shared-delete", "lib-shared-yes", "lib-shared-question"),
    popup("library-shared-put-back", "lib-shared-remove-0", "lib-shared-question"),
    popup("library-shared-moves", "lib-shared-yes", "lib-shared-question"),
    popup("library-shared-form", "lib-shared-go", "lib-shared-form"),
    popup("library-shared-events", "lib-shared-events-0", "lib-shared-events-list"),
    popup("library-shared-refused", "lib-shared-form-error", "lib-shared-form"),
    popup("library-shared-drop", "lib-shared-yes", "lib-shared-question"),
    popup("library-shared-share", "lib-shared-go", "lib-shared-form"),
    popup("library-shared-approval", "lib-shared-allow", "lib-shared-approval"),
    popup("library-shared-approval-taken", "lib-shared-allow", "lib-shared-approval"),
    popup("library-shared-approval-changed", "lib-shared-allow", "lib-shared-approval"),
    popup("library-shared-approval-warned", "lib-shared-allow", "lib-shared-approval"),
    popup("library-shared-approval-end", "lib-shared-allow", "lib-shared-approval"),
    popup("library-shared-away", "lib-shared-way-codex-spare-0", "library"),
    popup("library-shared-forget", "lib-shared-yes", "lib-shared-question"),
    popup("library-shared-delete-away", "lib-shared-yes", "lib-shared-question"),
    popup("library-shared-env", "lib-shared-env-lab-claude-spare", "library"),
    popup("library-shared-env-states", "lib-shared-env-dev-box-codex-docs", "library"),
    popup("library-shared-env-approval", "lib-shared-allow", "lib-shared-approval"),
    popup("library-shared-env-delete", "lib-shared-yes", "lib-shared-question"),
    popup("library-shared-env-refused", "lib-shared-row-error", "library"),
    popup("library-shared-row-refused", "lib-shared-row-error", "library"),
    popup("library-shared-share-refused", "lib-share-error", "library"),
    popup("library-shared-rename-refused", "lib-shared-rename-error", "lib-rename-sheet"),
    popup("library-shared-approval-facts", "lib-shared-allow", "lib-shared-approval"),
    popup("library-shared-approval-hidden", "lib-shared-allow", "lib-shared-approval"),
    popup("library-shared-approval-refused", "lib-shared-approve-error", "lib-shared-approval"),
    popup("library-shared-approval-program", "lib-shared-no-program", "lib-shared-approval"),
    popup("library-session", "lib-check-role", "library"),
    popup("library-session-own", "lib-check-role", "library"),
    popup("library-session-environment", "lib-check-role", "library"),
    popup("library-session-broken", "lib-check-role", "library"),
    popup("library-session-account", "lib-check-account-0", "lib-check-account-list"),
    popup("library-stopped", "lib-check-start", "library"),
    popup("library-create", "lib-create", "lib-create-sheet"),
    popup("library-create-instructions", "lib-create", "lib-create-sheet"),
    popup("library-review", "lib-accept", "library"),
    popup("library-review-list", "lib-accept-all", "library"),
    popup("library-review-refused", "lib-reject", "library"),
    popup("library-review-runs", "lib-accept", "library"),
    popup("library-review-runs-long", "lib-edit-waits", "library"),
    popup("library-review-runs-lines", "lib-edit-runs", "library"),
    popup("library-review-confirm", "lib-batch-accept", "library"),
    popup("library-review-saved", "lib-saved-back", "library"),
    popup("library-review-empty", "lib-view-0", "library"),
    popup("library-problems", "lib-problems-close", "lib-problem-list"),
    popup("library-paused", "lib-confirm-layout", "library"),
    popup("library-replacement", "lib-confirm-layout", "library"),
    popup("library-confirm", "lib-ask-yes", "lib-ask"),
    popup("library-unfinished", "lib-try-again", "library"),
    popup("library-source-missing", "lib-source-change", "library"),
    popup("library-settings-unread", "lib-read-again", "library"),
    popup("library-missing-file", "lib-save", "library"),
    popup("library-empty", "lib-empty-ins", "library"),
    popup("library-from-accounts", "lib-hook-more", "library"),
    popup("settings", "settings-close", "settings"),
    popup("environments", "environment-folder-remove-0", "environments"),
    popup("environments-no-folders", "environment-folder-add", "environments"),
    popup("environments-none", "environment-create", "environments"),
    popup("environments-old-core", "environments-need-core", "environments"),
    popup("environments-name", "environment-new-name", "environment-new"),
    popup("environments-more", "environment-remove", "environment-more-list"),
    popup("environments-making", "environment-cancel-create", "environments"),
    popup("environments-updating", "environment-say", "environments"),
    popup("environments-older", "environment-remove", "environments"),
    popup("environments-remove-older", "environment-confirm", "environment-ask"),
    popup("environments-remove", "environment-confirm", "environment-ask"),
    popup("environments-stop", "environment-confirm", "environment-ask"),
    popup("environments-update", "environment-confirm", "environment-ask"),
    popup("environments-refused", "environment-say", "environments"),
    popup("environments-forget", "environment-confirm", "environment-ask"),
    popup("environments-other-engine", "environment-confirm", "environment-ask"),
    popup("environments-stopping", "environment-say", "environments"),
    popup("environments-trouble", "environment-update-error", "environments"),
    popup("environments-half-made", "environment-make", "environments"),
    popup("environments-broke-off", "environment-finish-update", "environments"),
    popup("environments-docker", "environment-status-retry", "environments"),
    popup("settings-window", "settings-gsync-turn-off", "settings"),
    popup("settings-chats", "settings-waiting-save", "settings"),
    popup("settings-helpers", "settings-open-accounts", "settings"),
    popup("settings-unread-page", "settings-helpers", "settings"),
    popup("settings-unread-once", "settings-read-again", "settings"),
    popup("settings-trust", "settings-trusted-add", "settings"),
    popup("settings-trust-browser", "guest-folder-go", "settings-trusted-browser"),
    popup("settings-pc", "settings-accounts-root-own", "settings"),
    popup("settings-accounts-root", "settings-ask-yes", "settings-ask"),
    popup("settings-updates", "settings-update-install", "settings"),
    popup("settings-restart", "settings-ask-yes", "settings-ask"),
    popup("settings-restart-armed", "settings-ask-yes", "settings-ask"),
    popup("settings-not-restarted", "settings-core-restart", "settings"),
    popup("settings-elevated-refused", "settings-core-restart", "settings"),
    popup("settings-start-asks", "settings-ask-yes", "settings-ask"),
    popup("core-restart-asks", "restart-yes", "restart-ask"),
    popup("settings-back", "settings-ask-yes", "settings-ask"),
    popup("settings-back-stopped", "settings-ask-no", "settings-ask"),
    popup("settings-updates-environments", "settings-open-environments", "settings"),
    popup("settings-update-confirm", "update-install", "update-panel"),
    popup("accounts", "accounts-row-0-3", "accounts"),
    popup("accounts-page", "accounts-untrust-0", "accounts"),
    popup("accounts-codex", "accounts-open-trusted", "accounts"),
    popup("accounts-refused", "accounts-signin", "accounts"),
    popup("accounts-more", "accounts-delete", "accounts-more-list"),
    popup("accounts-folder", "accounts-root-change", "accounts-root-list"),
    popup("accounts-root", "accounts-root-ask-yes", "accounts-root-ask"),
    popup("accounts-first", "accounts-first-codex", "accounts"),
    popup("accounts-unlisted", "accounts-over-root", "accounts"),
    popup("accounts-shared", "accounts-sync", "accounts"),
    popup("accounts-copy-ask", "accounts-copy-ask-yes", "accounts-copy-ask"),
    popup("accounts-shared-gone", "accounts-parent-claude", "accounts"),
    popup("accounts-signed-out", "accounts-signin", "accounts"),
    popup("accounts-usage-refused", "accounts-signin", "accounts"),
    popup("accounts-late", "accounts-late-0-ok", "accounts"),
    popup("accounts-add-elsewhere", "accounts-add-ok", "accounts-add-sheet"),
    popup("accounts-targets", "accounts-place-2-start", "accounts"),
    popup("accounts-stopped", "accounts-place-2-start", "accounts"),
    popup("accounts-closed", "accounts-unblock", "accounts"),
    popup("accounts-guest", "accounts-signin", "accounts"),
    popup("accounts-device", "login-close", "login"),
    popup("accounts-rules", "selectors-move", "selectors"),
    popup("accounts-paste-sources", "paste-source-0-1", "account-paste"),
    popup("accounts-paste-review", "paste-key-0", "account-paste"),
    popup("accounts-paste-confirmation", "paste-confirm-apply", "account-paste"),
    popup("accounts-add", "accounts-add-ok", "accounts-add-sheet"),
    popup("accounts-parent", "accounts-parent-claude-0", "accounts-parent-claude-list"),
    popup("accounts-rename", "accounts-rename-ok", "accounts-rename-sheet"),
    popup("accounts-delete", "accounts-ask-yes", "accounts-ask"),
    popup("accounts-signin", "login-close", "login"),
    popup("accounts-editor-json", "config-check", "account-editor"),
    popup("accounts-editor-toml", "config-check", "account-editor"),
    popup("accounts-editor-invalid", "config-question-yes", "config-question"),
    popup("accounts-editor-conflict", "config-overwrite", "account-editor"),
    popup("accounts-editor-draft", "config-save", "account-editor"),
    popup("accounts-editor-recovery", "config-copy-draft", "account-editor"),
    popup("accounts-editor-kept-draft", "config-kept-discard", "config-kept"),
    popup("viewer-markdown", "viewer-mode-1", "viewer"),
    popup("viewer-editor", "viewer-open-editor", "viewer"),
    popup("viewer-markdown-source", "viewer-mode-1", "viewer"),
    popup("viewer-narrow-board", "viewer-mode-1", "viewer"),
    popup("viewer-changed", "viewer-reload", "viewer"),
    popup("viewer-link-lost", "viewer-reload", "viewer"),
    popup("viewer-source", "viewer-folder", "viewer"),
    popup("viewer-binary", "viewer-close", "viewer"),
    popup("viewer-binary-editor", "viewer-error-editor", "viewer"),
    popup("viewer-missing", "viewer-close", "viewer"),
    popup("dialog-new-chat", "newchat-create", "newchat"),
    popup("dialog-new-chat-targets", "newchat-target-2", "newchat"),
    popup("dialog-new-chat-places", "newchat-target-0", "newchat-target-list"),
    popup("dialog-new-chat-stopped", "newchat-start", "newchat"),
    popup("dialog-new-chat-starting", "newchat-cancel", "newchat"),
    popup("dialog-new-chat-start-failed", "newchat-open-place", "newchat"),
    popup("dialog-new-chat-place-down", "newchat-open-place", "newchat"),
    popup("dialog-new-chat-connecting", "newchat-cancel", "newchat"),
    popup("dialog-new-chat-environment-one-folder", "newchat-folder-0", "newchat"),
    popup("dialog-new-chat-environment-no-folders", "newchat-browse", "newchat"),
    popup("dialog-new-chat-guest-folder", "guest-folder-use", "newchat-browser"),
    popup("dialog-new-chat-guest-folder-create", "guest-folder-create", "newchat-browser"),
    popup("dialog-new-chat-codex", "newchat-create", "newchat"),
    popup("dialog-new-chat-picked", "newchat-create", "newchat"),
    popup("dialog-new-chat-codex-picked", "newchat-create", "newchat"),
    popup("dialog-new-chat-unread", "newchat-unread", "newchat"),
    popup("dialog-new-chat-codex-environment", "newchat-no-sandbox", "newchat"),
    popup("dialog-new-chat-accounts", "newchat-spent", "newchat"),
    popup("dialog-new-chat-signed-out", "newchat-signin", "newchat"),
    popup("dialog-new-chat-usage-refused", "newchat-create", "newchat"),
    popup("dialog-new-chat-no-accounts", "newchat-add-account", "newchat"),
    popup("dialog-new-chat-settings-unread", "newchat-settings-unread", "newchat"),
    popup("dialog-new-chat-no-folder", "newchat-choose-folder", "newchat"),
    popup("dialog-new-chat-refused", "newchat-refusal", "newchat"),
    popup("dialog-new-chat-perms", "newchat-perm-plan", "newchat-perm-list"),
    popup("dialog-new-chat-sandboxes", "newchat-sandbox-read-only", "newchat-sandbox-list"),
    popup("dialog-new-chat-retired", "newchat-model-unlisted", "newchat"),
    popup("dialog-new-chat-codex-retired", "newchat-model-unlisted", "newchat"),
    popup("dialog-new-chat-codex-moves", "newchat-model-note", "newchat"),
    popup("dialog-new-chat-keys", "newchat-back-perm", "newchat"),
    popup("dialog-new-chat-models", "newchat-model-0", "newchat-model-list"),
    popup("dialog-new-chat-codex-models", "newchat-model-0", "newchat-model-list"),
    popup("dialog-new-chat-untrusted", "newchat-trust", "newchat"),
    popup("dialog-new-chat-trusted-above", "newchat-trust-through", "newchat"),
    popup("dialog-new-chat-trust-unknown", "newchat-trust-it", "newchat"),
    popup("dialog-new-chat-codex-untrusted", "newchat-trust", "newchat"),
    popup("dialog-new-chat-worktree", "newchat-worktree", "newchat"),
    popup("dialog-new-chat-worktree-untrusted", "newchat-trust-it", "newchat"),
    popup("dialog-new-chat-no-git", "newchat-create", "newchat"),
    popup("dialog-delete", "delete-yes", "delete"),
    popup("dialog-docker-held", "held-remember", "docker-held"),
    popup("dialog-docker-held-keys", "held-remember", "docker-held"),
    popup("dialog-docker-network-join", "held-allow", "docker-held"),
    popup("dialog-helper-approval", "approval-allow", "helper-approval"),
    popup("dialog-helper-approval-keys", "approval-allow", "helper-approval"),
    popup("dialog-helper-approval-spawn", "approval-allow", "helper-approval"),
    popup("dialog-helper-approval-turn", "approval-allow", "helper-approval"),
    popup("dialog-helper-approval-long", "approval-allow", "helper-approval"),
    popup("dialog-helper-approval-settings", "approval-allow", "helper-approval"),
    popup("dialog-helper-approval-settings-after", "approval-allow", "helper-approval"),
    popup("dialog-helper-approval-settings-long", "approval-allow", "helper-approval"),
    popup("dialog-new-chat-approval-waits", "approval-show", "newchat"),
    popup("dialog-delete-helpers", "delete-yes", "delete"),
    popup("dialog-helpers", "helper-h-review", "helpers"),
    popup("dialog-helpers-idle", "helper-h-done", "helpers"),
    popup("dialog-helpers-watch", "helpers-watch-status", "helpers-watch"),
    popup("dialog-helpers-many", "helper-h-many-13", "helpers"),
    popup("dialog-helpers-badge", "helper-stop-h-top", "helpers"),
    popup("dialog-helpers-badge-task", "helper-task-h-ask", "helpers"),
    popup("dialog-helpers-badge-bottom", "helper-stop-h-top", "helpers"),
    popup("dialog-helpers-status", "helper-h-review", "helpers"),
    popup("dialog-crash", "crash-reason", "crash"),
    popup("dialog-settings-defaults", "defaults-yes", "defaults-ask"),
];

/// The scenes that act and open nothing: a quick chat makes its chat at once,
/// with no dialog.
const OPENS_NOTHING: &[&str] = &["dialog-quick-chat"];

/// Which controls a hit test must reach: all in a scene that opens nothing;
/// in one that opens a frame, those laid out inside it after it (its own,
/// or drawn over it), as what a popup or a modal covers is meant to be out
/// of reach while it is up; in one that opens a menu, what it must show.
#[derive(Clone, Copy)]
enum Reach {
    All,
    Within(&'static str),
    Just(&'static str),
}

impl Reach {
    fn of(opened: Option<&Opens>) -> Reach {
        match opened {
            None => Reach::All,
            Some(Opens { frame: Some(frame), .. }) => Reach::Within(frame),
            Some(o) => Reach::Just(o.shows),
        }
    }

    fn checks(self, cx: &mut VisualTestContext, selector: &str, b: Bounds<Pixels>) -> bool {
        match self {
            Reach::All => true,
            Reach::Just(s) => s == selector,
            Reach::Within(frame) => {
                let inside = cx.debug_bounds(frame).is_some_and(|f| f.contains(&b.center()));
                inside && clips::order(selector) > clips::order(frame)
            }
        }
    }
}

/// The drop-downs whose face scrolls with what is round it, as `(scene,
/// face, an item of its list)`: wheeled until the face is cut off by its
/// view, the list must be gone rather than hang over what is not there.
const SCROLL_AWAY: &[(&str, &str, &str)] = &[
    ("dialog-new-chat-perms", "newchat-perm", "newchat-perm-plan"),
    ("dialog-new-chat-models", "newchat-model", "newchat-model-0"),
    ("accounts-parent", "accounts-parent-claude", "accounts-parent-claude-0"),
];

/// How a control is out of reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Past the window's edge, with no scrolling to it.
    Off,
    /// Cut off by a frame that clips it, with no scrolling to it.
    Cut,
    /// Laid out with no width or no height.
    Squeezed,
    /// Something drawn over its middle takes the click.
    Covered,
    /// A required control not drawn.
    NotDrawn,
    /// Gone once something was scrolled to bring it into view.
    Vanished,
    /// What the scene opens (`OPENS`) not drawn, or gone during the check.
    NotOpen,
    /// The popup's frame does not fit where it opened.
    PopupCut,
    /// A drop-down's list still drawn after its face scrolled out of view, in
    /// part or whole.
    StaysOpen,
}

/// The scenes a `Known` entry is for.
#[allow(dead_code, reason = "nothing is out of reach today")]
enum Scenes {
    /// Every light scene, for what the title bar or the status bar leaves
    /// out of reach at a size.
    Every,
    Only(&'static [&'static str]),
}

/// What is out of reach today, and why: each selector in `selectors` in each
/// scene of `scenes`, at `size`, out of reach as `kind`. The test fails on
/// anything else out of reach, and on any of these that is in reach, so the
/// list only shrinks as the window's own slices fix them.
#[allow(dead_code, reason = "nothing is out of reach today")]
struct Known {
    scenes: Scenes,
    size: &'static str,
    selectors: &'static [&'static str],
    kind: Kind,
    why: &'static str,
}

const KNOWN: &[Known] = &[];

/// Whether the required `selector` is a row of the title bar's Menu in
/// the scene `scene` at `width`, drawn only where the Menu is open: on a
/// narrow window Clear board and Auto-tile leave the bar for it (title_bar.rs
/// `NARROW_BELOW`).
fn in_menu(selector: &str, scene: &str, width: Pixels) -> bool {
    matches!(selector, "clear-board" | "auto-tile") && width < px(NARROW_BELOW) && scene != "title-menu"
}

/// Where `a` and `b` meet: the part of `a` inside `b`, or, where they do not
/// overlap, the edge between them with no size, as gpui narrows a content mask.
fn meet(a: Bounds<Pixels>, b: Bounds<Pixels>) -> Bounds<Pixels> {
    let (left, top) = (a.left().max(b.left()), a.top().max(b.top()));
    let (right, bottom) = (a.right().min(b.right()).max(left), a.bottom().min(b.bottom()).max(top));
    Bounds::from_corners(point(left, top), point(right, bottom))
}

fn empty(b: Bounds<Pixels>) -> bool {
    b.size.width <= px(0.) || b.size.height <= px(0.)
}

/// How far `b` reaches past each edge of `view`, left, top, right and
/// bottom: how much of it the view cuts off there.
fn cuts(b: Bounds<Pixels>, view: Bounds<Pixels>) -> [f32; 4] {
    [view.left() - b.left(), view.top() - b.top(), b.right() - view.right(), b.bottom() - view.bottom()].map(|c| f32::from(c).max(0.))
}

/// Whether `view` cuts `b` off: more than the slack on a side, or all of it.
fn cut_off(b: Bounds<Pixels>, view: Bounds<Pixels>) -> bool {
    empty(meet(b, view)) || cuts(b, view).iter().any(|&c| c > SLACK)
}

fn rect(b: Bounds<Pixels>) -> String {
    format!("{}x{} at ({}, {})", f32::from(b.size.width), f32::from(b.size.height), f32::from(b.origin.x), f32::from(b.origin.y))
}

fn window_of(size: Size<Pixels>) -> Bounds<Pixels> {
    Bounds { origin: Point::default(), size }
}

/// What of the window a control painted under `mask` (the whole window when
/// its probe noted none) can show in.
fn view_of(mask: Option<Bounds<Pixels>>, size: Size<Pixels>) -> Bounds<Pixels> {
    mask.map_or(window_of(size), |m| meet(m, window_of(size)))
}

/// What is wrong with a control laid out at `b` and painted under `mask` in
/// a window of `size`, if anything: squeezed to nothing, past the window's
/// edge, or cut off by a frame that clips it.
fn misfit(b: Bounds<Pixels>, mask: Option<Bounds<Pixels>>, size: Size<Pixels>) -> Option<(Kind, String)> {
    if b.size.width < px(1.) || b.size.height < px(1.) {
        return Some((Kind::Squeezed, format!("squeezed to {}", rect(b))));
    }
    if cut_off(b, window_of(size)) {
        return Some((Kind::Off, format!("past the window's edge, {}", rect(b))));
    }
    let view = view_of(mask, size);
    cut_off(b, view).then(|| {
        let shown = meet(b, view);
        let shown = if empty(shown) { "nothing".to_owned() } else { rect(shown) };
        (Kind::Cut, format!("cut off by the frame round it: {} shows {shown} (the frame shows {})", rect(b), rect(view)))
    })
}

/// Whether a click at the middle of `selector`'s part in view would not reach
/// it: a hit test there does not find its probe's hitbox.
fn covered(cx: &mut VisualTestContext, selector: &str, b: Bounds<Pixels>, size: Size<Pixels>) -> bool {
    let Some(hitbox) = clips::hitbox(selector) else { return false };
    let at = meet(b, view_of(clips::of(selector), size)).center();
    !cx.update(|window, _| hitbox.is_hovered_at(at, window))
}

/// Wheels `delta` at each of `points` in turn until a step makes `better`
/// true: false when none did.
fn wheel(
    cx: &mut VisualTestContext,
    points: &[Point<Pixels>],
    delta: Point<Pixels>,
    mut better: impl FnMut(&mut VisualTestContext) -> bool,
) -> bool {
    points.iter().any(|&at| {
        cx.simulate_event(ScrollEvent { position: at, delta: ScrollDelta::Pixels(delta), ..Default::default() });
        cx.run_until_parked();
        better(cx)
    })
}

/// Where to wheel for a control at `b` seen through `view`: the point of the
/// view nearest the control, just inside the edge the control lies past (a
/// view with no size, of a list scrolled wholly out of the scroller round it,
/// is that scroller's edge); or else, where something inside takes the wheel
/// for itself (an editor), the view's middle or a corner.
fn wheel_points(b: Bounds<Pixels>, view: Bounds<Pixels>) -> [Point<Pixels>; 6] {
    let inset = px(2.);
    let along = |c: Pixels, lo: Pixels, hi: Pixels| {
        if c < lo + inset {
            lo + inset
        } else if c > hi - inset {
            hi - inset
        } else {
            c
        }
    };
    let nearest = point(along(b.center().x, view.left(), view.right()), along(b.center().y, view.top(), view.bottom()));
    let (x0, x1, y0, y1) = (view.left() + inset, view.right() - inset, view.top() + inset, view.bottom() - inset);
    [nearest, view.center(), point(x0, y0), point(x1, y0), point(x0, y1), point(x1, y1)]
}

/// Wheels the scroller round `selector` toward it until it shows whole, as a
/// person scrolls to a control: one axis at a time, for as long as each step
/// brings it nearer. A step is never longer than the room the view has
/// beside the control, so no position where it fits is stepped over.
fn scroll_to(cx: &mut VisualTestContext, selector: &'static str, size: Size<Pixels>) {
    // How far it lies past its view, all sides together, and where both are.
    let hidden = |cx: &mut VisualTestContext| {
        let b = cx.debug_bounds(selector)?;
        let view = view_of(clips::of(selector), size);
        Some((cuts(b, view).iter().sum::<f32>(), b, view))
    };
    let mut notches = WHEELS;
    // The way the last event went, where it moved the control by all of it and
    // left its view as it was: the notches that follow that way are alike.
    let mut alike = None;
    while notches > 0 {
        let Some((before, b, view)) = hidden(cx) else { return };
        let [left, top, right, bottom] = cuts(b, view);
        // A notch along an axis, and how many of them bring the control in:
        // one where the view cannot hold it (no room, or cut on both sides).
        let step = |before: f32, after: f32, room: Pixels| {
            let room = f32::from(room);
            let (cut, sign) = if after > SLACK {
                (after, -1.)
            } else if before > SLACK {
                (before, 1.)
            } else {
                return (0., 0);
            };
            let fits = room >= 1. && (before <= SLACK || after <= SLACK);
            let room = room.clamp(1., WHEEL);
            (sign * room, if fits { ((cut - SLACK) / room).ceil() as usize } else { 1 })
        };
        let (dy, down) = step(top, bottom, view.size.height - b.size.height);
        let (dx, across) = step(left, right, view.size.width - b.size.width);
        let (notch, away, way) = if dy != 0. {
            (point(px(0.), px(dy)), down, (true, dy > 0.))
        } else if dx != 0. {
            (point(px(dx), px(0.)), across, (false, dx > 0.))
        } else {
            return;
        };
        // A frame is drawn for each event, so notches known to be alike go as
        // one, all but the last: that one is sent from where the control then
        // is, as each would have been.
        let count = if alike == Some(way) { away.saturating_sub(1).clamp(1, notches) } else { 1 };
        let delta = point(notch.x * count as f32, notch.y * count as f32);
        if !wheel(cx, &wheel_points(b, view), delta, |cx| hidden(cx).is_some_and(|(after, _, _)| after < before)) {
            return;
        }
        notches -= count;
        let all = |moved: Pixels, sent: Pixels| f32::from(moved - sent).abs() < 0.5;
        alike = hidden(cx)
            .filter(|&(_, now, seen)| seen == view && all(now.left() - b.left(), delta.x) && all(now.top() - b.top(), delta.y))
            .map(|_| way);
    }
}

/// A selector out of reach: how, and what was seen.
#[derive(Debug, PartialEq)]
struct Finding {
    selector: &'static str,
    kind: Kind,
    why: String,
}

/// Every selector out of reach in the window of `cx` at `size`, the scene
/// named `scene`: `candidates` each, and required controls not drawn; covered, those
/// `reach` checks.
fn out_of_reach(cx: &mut VisualTestContext, scene: &str, candidates: &[&'static str], size: Size<Pixels>, reach: Reach) -> Vec<Finding> {
    let mut out = Vec::new();
    for &selector in candidates {
        let Some(mut b) = cx.debug_bounds(selector) else {
            if required_selectors(crate::kit::native_controls()).any(|s| s == selector) && !in_menu(selector, scene, size.width) {
                out.push(Finding { selector, kind: Kind::NotDrawn, why: "not drawn".into() });
            }
            continue;
        };
        let mut wrong = misfit(b, clips::of(selector), size);
        if wrong.is_some() {
            scroll_to(cx, selector, size);
            let Some(after) = cx.debug_bounds(selector) else {
                out.push(Finding { selector, kind: Kind::Vanished, why: "gone once scrolled to".into() });
                continue;
            };
            b = after;
            wrong = misfit(b, clips::of(selector), size);
        }
        match wrong {
            Some((kind, why)) => out.push(Finding { selector, kind, why }),
            None if reach.checks(cx, selector, b) && covered(cx, selector, b, size) => {
                out.push(Finding { selector, kind: Kind::Covered, why: format!("covered at its middle, {}", rect(b)) })
            }
            None => {}
        }
    }
    out
}

/// The selectors the probes have noted, and the required controls, in order, each kept
/// for the life of the program (`debug_bounds` takes its key so) and once.
fn candidates() -> Vec<&'static str> {
    static KEPT: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut kept = KEPT.lock().unwrap();
    let mut all: Vec<&'static str> = required_selectors(crate::kit::native_controls()).collect();
    for s in clips::noted() {
        let s = match kept.get(s.as_str()) {
            Some(&k) => k,
            None => {
                let k: &'static str = Box::leak(s.into_boxed_str());
                kept.insert(k);
                k
            }
        };
        all.push(s);
    }
    all.sort();
    all.dedup();
    all
}

/// Opens `scene` as the shots open it (shots.rs `show`, `drive`), at `at`.
fn open<'a>(cx: &'a mut TestAppContext, scene: &Scene, at: (f32, f32, f32)) -> (Entity<LunaWindow>, &'a mut VisualTestContext) {
    clips::forget();
    let (host, _mailbox, inbox) = scene.host();
    let models = cx.update(|cx| crate::start(host, inbox, scene.theme, cx));
    models.status.update(cx, |v, _| crate::status::demo::hold(v));
    cx.update(|cx| scene.tell(&models, cx));
    let window_models = models.clone();
    let (view, vcx) = cx.add_window_view(move |window, cx| LunaWindow::new(window_models, window, cx));
    vcx.simulate_scale_factor_change(at.2);
    vcx.simulate_resize(size(px(at.0), px(at.1)));
    vcx.run_until_parked();
    vcx.update(|_, cx| scene.tell_events(&models, cx));
    vcx.run_until_parked();
    if let Some(act) = scene.act {
        models.status.update(vcx, act);
        // What the act waits on in time (an install's steps) comes about as
        // in the shots, which give it real seconds.
        vcx.run_until_parked();
        vcx.executor().advance_clock(std::time::Duration::from_secs(5));
    }
    if let Some(act) = scene.window_act {
        vcx.update(|window, cx| view.update(cx, |v, cx| act(v, window, cx)));
    }
    if let Some(menu) = scene.menu {
        let board = view.read_with(vcx, |v, _| v.board.clone());
        board.update(vcx, |b, cx| {
            b.menu = Some(menu);
            cx.notify();
        });
    }
    if let Some(id) = scene.click {
        models.workspace.update(vcx, |w, cx| w.show_chat(id, cx));
    }
    vcx.run_until_parked();
    for line in &scene.drive {
        let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
        let done = vcx.update(|window, cx| crate::panels::drive(verb, rest, window, cx) || crate::dialogs::drive(verb, rest, window, cx));
        assert!(done, "{}: {line} did nothing", scene.name);
        vcx.run_until_parked();
    }
    (view, vcx)
}

/// Wheels what is round the drop-down's `face` until the face no longer
/// shows whole, either way: None when it never does, else whether its list's
/// `item` is still drawn then.
fn scroll_away(cx: &mut VisualTestContext, face: &'static str, item: &'static str, size: Size<Pixels>) -> Option<bool> {
    for dy in [-WHEEL, WHEEL] {
        for _ in 0..WHEELS {
            let b = cx.debug_bounds(face)?;
            let view = view_of(clips::of(face), size);
            let shown = meet(b, view);
            if cut_off(b, view) {
                return Some(cx.debug_bounds(item).is_some());
            }
            // Over the scroller round the face, wherever the open list does
            // not cover it.
            if !wheel(cx, &wheel_points(shown, view), point(px(0.), px(dy)), |cx| cx.debug_bounds(face) != Some(b)) {
                break;
            }
        }
    }
    None
}

#[cfg(debug_assertions)]
#[gpui::test]
fn library_incoming_keeps_both_decisions_in_reach_without_scrolling(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let scene = demo::scenes()
        .into_iter()
        .find(|scene| scene.name == "library-review" && scene.theme == ThemePref::Light)
        .expect("Library incoming scene");
    for at in SIZES {
        let (_view, vcx) = open(cx, &scene, at);
        let window = size(px(at.0), px(at.1));
        for id in ["library", "lib-view-2", "lib-reject", "lib-accept", "lib-edit-sources", "lib-source-details"] {
            let b = vcx.debug_bounds(id).unwrap_or_else(|| panic!("{id} missing at {at:?}"));
            assert_eq!(misfit(b, clips::of(id), window), None, "{id} at {at:?}");
            assert!(!covered(vcx, id, b, window), "{id} covered at {at:?}");
        }
        let diff = vcx.debug_bounds("lib-diff-text").expect("diff");
        let footer = vcx.debug_bounds("lib-accept").expect("footer");
        assert!(diff.top() + px(42.) <= footer.top(), "first diff lines clipped at {at:?}");
        assert!(vcx.debug_bounds("lib-edit-reasons").is_none());
        let toggle = vcx.debug_bounds("lib-source-details").unwrap().center();
        vcx.simulate_click(toggle, gpui::Modifiers::none());
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("lib-edit-sources").is_some());
        assert!(vcx.debug_bounds("lib-edit-reasons").is_some());
        vcx.update(|window, _| window.remove_window());
        vcx.run_until_parked();
    }
}

/// What a proposal runs is said over its text, on the first screen, with the
/// decisions in reach: nobody has to scroll to learn of it.
#[cfg(debug_assertions)]
#[gpui::test]
fn what_a_proposal_runs_is_on_the_first_screen_above_its_text(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let scene = demo::scenes()
        .into_iter()
        .find(|scene| scene.name == "library-review-runs" && scene.theme == ThemePref::Light)
        .expect("a proposal that runs something");
    for at in SIZES {
        let (_view, vcx) = open(cx, &scene, at);
        let window = size(px(at.0), px(at.1));
        for id in ["lib-edit-runs", "lib-reject", "lib-accept"] {
            let b = vcx.debug_bounds(id).unwrap_or_else(|| panic!("{id} missing at {at:?}"));
            assert_eq!(misfit(b, clips::of(id), window), None, "{id} at {at:?}");
            assert!(!covered(vcx, id, b, window), "{id} covered at {at:?}");
        }
        let [runs, text, accept] = ["lib-edit-runs", "lib-diff-text", "lib-accept"].map(|id| vcx.debug_bounds(id).unwrap());
        assert!(runs.bottom() <= text.top() && runs.bottom() <= accept.top(), "{runs:?} {text:?} {accept:?} at {at:?}");
        assert!(vcx.debug_bounds("lib-edit-waits").is_none(), "it fits, so nothing waits at {at:?}");
        vcx.update(|window, _| window.remove_window());
        vcx.run_until_parked();
    }
}

/// Where the notice of what a proposal runs is longer than the window, a line
/// over the buttons says what Accept waits for, until its end was in view.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_long_notice_says_that_accept_waits_for_its_end_at_every_size(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let scene = demo::scenes()
        .into_iter()
        .find(|scene| scene.name == "library-review-runs-long" && scene.theme == ThemePref::Light)
        .expect("a proposal with a long notice");
    for at in SIZES {
        let (_view, vcx) = open(cx, &scene, at);
        let window = size(px(at.0), px(at.1));
        for id in ["lib-edit-waits", "lib-reject", "lib-accept"] {
            let b = vcx.debug_bounds(id).unwrap_or_else(|| panic!("{id} missing at {at:?}"));
            assert_eq!(misfit(b, clips::of(id), window), None, "{id} at {at:?}");
            assert!(!covered(vcx, id, b, window), "{id} covered at {at:?}");
        }
        let (runs, waits) = (vcx.debug_bounds("lib-edit-runs").unwrap(), vcx.debug_bounds("lib-edit-waits").unwrap());
        assert!(runs.bottom() > waits.top(), "{runs:?} fits at {at:?}");
        // Notch by notch, as one jump past the end is no look at it.
        let over = point(runs.center().x, waits.top() - px(40.));
        let read = wheel(vcx, &[over; WHEELS], point(px(0.), px(-WHEEL)), |cx| cx.debug_bounds("lib-edit-waits").is_none());
        assert!(read, "its end was in view at {at:?}");
        vcx.update(|window, _| window.remove_window());
        vcx.run_until_parked();
    }
}

/// What paused layout is read whole where the window has the room, and scrolls
/// where it has not, with the button that tries again beside it.
#[cfg(debug_assertions)]
#[gpui::test]
fn an_unfinished_write_is_read_without_a_tip_and_tried_again_at_every_size(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let scene = demo::scenes()
        .into_iter()
        .find(|scene| scene.name == "library-unfinished" && scene.theme == ThemePref::Light)
        .expect("the unfinished write's scene");
    for at in SIZES {
        let (_view, vcx) = open(cx, &scene, at);
        let window = size(px(at.0), px(at.1));
        for id in ["lib-source-problem", "lib-try-again"] {
            let b = vcx.debug_bounds(id).unwrap_or_else(|| panic!("{id} missing at {at:?}"));
            assert_eq!(misfit(b, clips::of(id), window), None, "{id} at {at:?}");
            assert!(!covered(vcx, id, b, window), "{id} covered at {at:?}");
        }
        let (shown, text) = (vcx.debug_bounds("lib-source-problem").unwrap(), vcx.debug_bounds("lib-source-problem-text").unwrap());
        assert!(text.size.height > px(30. * at.2), "wrapped at {at:?}");
        assert!(at.2 > 1. || text.bottom() <= shown.bottom(), "cut off at {at:?}");
        vcx.update(|window, _| window.remove_window());
        vcx.run_until_parked();
    }
}

/// An account's name is as long as 64 letters: its pill stays one line high
/// and inside its row, with the copy button beside it.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_long_account_name_stays_in_its_pill_at_every_size(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let scene = demo::scenes()
        .into_iter()
        .find(|scene| scene.name == "properties-reroute" && scene.theme == ThemePref::Light)
        .expect("a session with a long account name");
    for at in SIZES {
        let (_view, vcx) = open(cx, &scene, at);
        let [panel, pill, copy] = ["session-properties", "props-pill-account", "props-copy-account"]
            .map(|id| vcx.debug_bounds(id).unwrap_or_else(|| panic!("{id} missing at {at:?}")));
        assert!(pill.size.height <= px(20.), "{pill:?} at {at:?}");
        assert!(pill.size.width > px(100.) && pill.right() <= copy.left() && copy.right() <= panel.right(), "{pill:?} {copy:?} at {at:?}");
        vcx.update(|window, _| window.remove_window());
        vcx.run_until_parked();
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn pane_menus_show_every_row_at_the_default_window_size(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    for scene in
        demo::scenes().into_iter().filter(|s| s.theme == ThemePref::Light && matches!(s.name, "pane-menu-bottom" | "pane-menu-narrow-left"))
    {
        for at in [SIZES[0], (1000., 620., 1.)] {
            let (_, vcx) = open(cx, &scene, at);
            let last = if scene.name == "pane-menu-bottom" { "menu-swap-4" } else { "menu-swap-2" };
            for id in ["menu-ctx", "menu-copy-luna-id", "menu-delete", last] {
                let b = vcx.debug_bounds(id).unwrap_or_else(|| panic!("{id} missing"));
                assert_eq!(misfit(b, clips::of(id), size(px(at.0), px(at.1))), None, "{} {id} at {at:?}", scene.name);
            }
            vcx.update(|window, _| window.remove_window());
            vcx.run_until_parked();
        }
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn the_new_folder_form_opens_in_view_at_the_smallest_size(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let scene =
        demo::scenes().into_iter().find(|s| s.name == "dialog-new-chat-guest-folder-create" && s.theme == ThemePref::Light).unwrap();
    let at = *SIZES.last().unwrap();
    let (_, vcx) = open(cx, &scene, at);
    for id in ["guest-folder-name", "guest-folder-create", "guest-folder-cancel"] {
        let b = vcx.debug_bounds(id).unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(misfit(b, clips::of(id), size(px(at.0), px(at.1))), None, "{id}");
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn library_split_has_usable_content_at_the_smallest_size(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let scene = demo::scenes()
        .into_iter()
        .find(|scene| scene.name == "library-split" && scene.theme == ThemePref::Light)
        .expect("Library Split scene");
    let (_, vcx) = open(cx, &scene, *SIZES.last().unwrap());
    let panel = vcx.debug_bounds("library").unwrap();
    for id in ["lib-source-content", "lib-preview-content"] {
        let content = vcx.debug_bounds(id).unwrap_or_else(|| panic!("{id} was not drawn"));
        assert!(content.size.height >= px(64.) && content.size.width >= px(125.), "{id}: {}", rect(content));
        assert!(panel.contains(&content.origin) && panel.contains(&content.bottom_right()), "{id} is outside Library: {}", rect(content));
    }
}

/// No scene of `part` of the `PATH_PARTS` puts a path of Docker's own store on
/// screen: what the window lays out is read as it is laid out.
#[cfg(debug_assertions)]
fn renders_no_engine_path(part: usize) {
    use gpui::{
        DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, LineLayout, NoopTextSystem, PlatformTextSystem, RenderGlyphParams,
        TestDispatcher, TextRenderingMode,
    };
    use std::{borrow::Cow, sync::Arc};

    #[derive(Default)]
    struct CheckedText {
        engine_path: Mutex<Option<String>>,
    }

    impl PlatformTextSystem for CheckedText {
        fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> gpui::Result<()> {
            NoopTextSystem.add_fonts(fonts)
        }
        fn all_font_names(&self) -> Vec<String> {
            NoopTextSystem.all_font_names()
        }
        fn font_id(&self, descriptor: &Font) -> gpui::Result<FontId> {
            NoopTextSystem.font_id(descriptor)
        }
        fn font_metrics(&self, font_id: FontId) -> FontMetrics {
            NoopTextSystem.font_metrics(font_id)
        }
        fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> gpui::Result<Bounds<f32>> {
            NoopTextSystem.typographic_bounds(font_id, glyph_id)
        }
        fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> gpui::Result<Size<f32>> {
            NoopTextSystem.advance(font_id, glyph_id)
        }
        fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
            NoopTextSystem.glyph_for_char(font_id, ch)
        }
        fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> gpui::Result<Bounds<DevicePixels>> {
            NoopTextSystem.glyph_raster_bounds(params)
        }
        fn rasterize_glyph(&self, params: &RenderGlyphParams, bounds: Bounds<DevicePixels>) -> gpui::Result<(Size<DevicePixels>, Vec<u8>)> {
            NoopTextSystem.rasterize_glyph(params, bounds)
        }
        fn layout_line(&self, text: &str, size: Pixels, runs: &[FontRun]) -> LineLayout {
            if text.contains("/var/lib/docker") {
                *self.engine_path.lock().unwrap() = Some(text.into());
            }
            NoopTextSystem.layout_line(text, size, runs)
        }
        fn recommended_rendering_mode(&self, font_id: FontId, font_size: Pixels) -> TextRenderingMode {
            NoopTextSystem.recommended_rendering_mode(font_id, font_size)
        }
    }

    let text = Arc::new(CheckedText::default());
    let mut cx = TestAppContext::build_with_text_system(TestDispatcher::new(0), Some("demo paths"), text.clone());
    cx.executor().allow_parking();
    for scene in &part_of(demo::scenes(), part, PATH_PARTS) {
        let (_, vcx) = open(&mut cx, scene, SIZES[0]);
        let leaked = text.engine_path.lock().unwrap().take();
        assert!(leaked.is_none(), "{} rendered a Docker engine path: {leaked:?}", scene.name);
        vcx.update(|window, _| window.remove_window());
        vcx.run_until_parked();
    }
}

/// The scenes the fit check opens: the light ones but the kit's.
fn fit_scenes() -> Vec<Scene> {
    let scenes: Vec<_> = demo::scenes().into_iter().filter(|s| s.theme == ThemePref::Light && !s.name.starts_with("kit")).collect();
    assert!(scenes.len() > 40, "the scenes are all there");
    scenes
}

/// Run `n` of `of` runs of `scenes`, in their order: all of them together are
/// every scene, each once.
fn part_of(mut scenes: Vec<Scene>, n: usize, of: usize) -> Vec<Scene> {
    let count = scenes.len();
    scenes.truncate(count * (n + 1) / of);
    scenes.drain(..count * n / of);
    scenes
}

/// A check over the scenes in parts that cargo runs side by side, each a test
/// that `$test!` writes: test `n` takes the `n`th of `$parts` runs of scenes.
/// A run keeps the order of the scenes: what one leaves behind in the app can
/// decide what a later one draws.
macro_rules! in_parts {
    ($parts:ident, $test:ident: $($name:ident $n:literal),* $(,)?) => {
        const $parts: usize = [$($n),*].len();
        // Numbered from 0 on, or a scene is left to no test.
        const _: () = {
            let numbers = [$($n),*];
            let mut i = 0;
            while i < $parts {
                assert!(numbers[i] == i);
                i += 1;
            }
        };
        $( $test!($name, $n); )*
    };
}

macro_rules! fit_test {
    ($name:ident, $n:literal) => {
        #[cfg(debug_assertions)]
        #[gpui::test]
        fn $name(cx: &mut TestAppContext) {
            every_control_is_in_reach(cx, $n);
        }
    };
}

macro_rules! engine_path_test {
    ($name:ident, $n:literal) => {
        #[cfg(debug_assertions)]
        #[test]
        fn $name() {
            renders_no_engine_path($n);
        }
    };
}

in_parts!(PATH_PARTS, engine_path_test:
    demo_scenes_do_not_render_docker_engine_paths_00 0,
    demo_scenes_do_not_render_docker_engine_paths_01 1,
    demo_scenes_do_not_render_docker_engine_paths_02 2,
    demo_scenes_do_not_render_docker_engine_paths_03 3,
    demo_scenes_do_not_render_docker_engine_paths_04 4,
    demo_scenes_do_not_render_docker_engine_paths_05 5,
    demo_scenes_do_not_render_docker_engine_paths_06 6,
    demo_scenes_do_not_render_docker_engine_paths_07 7,
    demo_scenes_do_not_render_docker_engine_paths_08 8,
    demo_scenes_do_not_render_docker_engine_paths_09 9,
    demo_scenes_do_not_render_docker_engine_paths_10 10,
    demo_scenes_do_not_render_docker_engine_paths_11 11,
    demo_scenes_do_not_render_docker_engine_paths_12 12,
    demo_scenes_do_not_render_docker_engine_paths_13 13,
    demo_scenes_do_not_render_docker_engine_paths_14 14,
    demo_scenes_do_not_render_docker_engine_paths_15 15,
);

in_parts!(SHARDS, fit_test:
    every_control_of_every_scene_is_in_reach_on_small_screens_00 0,
    every_control_of_every_scene_is_in_reach_on_small_screens_01 1,
    every_control_of_every_scene_is_in_reach_on_small_screens_02 2,
    every_control_of_every_scene_is_in_reach_on_small_screens_03 3,
    every_control_of_every_scene_is_in_reach_on_small_screens_04 4,
    every_control_of_every_scene_is_in_reach_on_small_screens_05 5,
    every_control_of_every_scene_is_in_reach_on_small_screens_06 6,
    every_control_of_every_scene_is_in_reach_on_small_screens_07 7,
    every_control_of_every_scene_is_in_reach_on_small_screens_08 8,
    every_control_of_every_scene_is_in_reach_on_small_screens_09 9,
    every_control_of_every_scene_is_in_reach_on_small_screens_10 10,
    every_control_of_every_scene_is_in_reach_on_small_screens_11 11,
    every_control_of_every_scene_is_in_reach_on_small_screens_12 12,
    every_control_of_every_scene_is_in_reach_on_small_screens_13 13,
    every_control_of_every_scene_is_in_reach_on_small_screens_14 14,
    every_control_of_every_scene_is_in_reach_on_small_screens_15 15,
);

/// A scene the lists name and no shard opens would have its entries checked
/// by none.
#[test]
fn the_fit_lists_name_scenes_that_are_checked() {
    let scenes = fit_scenes();
    let known = KNOWN.iter().flat_map(|k| match k.scenes {
        Scenes::Every => &[][..],
        Scenes::Only(names) => names,
    });
    for name in known.copied().chain(SCROLL_AWAY.iter().map(|&(scene, _, _)| scene)) {
        assert!(scenes.iter().any(|s| s.name == name), "{name} is no scene the fit check opens");
    }
}

/// The parts of each split check, put end to end, are its scenes: a new one
/// falls into one of them.
#[test]
fn the_parts_of_a_split_check_hold_every_scene() {
    fn names(scenes: Vec<Scene>) -> Vec<(&'static str, bool)> {
        scenes.iter().map(|s| (s.name, s.theme == ThemePref::Light)).collect()
    }
    let splits: [(fn() -> Vec<Scene>, usize); 2] = [(demo::scenes, PATH_PARTS), (fit_scenes, SHARDS)];
    for (scenes, parts) in splits {
        let together: Vec<_> = (0..parts).flat_map(|n| names(part_of(scenes(), n, parts))).collect();
        assert_eq!(together, names(scenes()));
    }
}

#[cfg(debug_assertions)]
fn every_control_is_in_reach(cx: &mut TestAppContext, shard: usize) {
    // A sign-in terminal's parser has a thread of its own.
    cx.executor().allow_parking();
    let mut problems = Vec::new();
    let mut known_seen = BTreeSet::new();
    let mut scrolled_away = BTreeSet::new();
    let scenes = part_of(fit_scenes(), shard, SHARDS);
    for scene in &scenes {
        let acts =
            scene.act.is_some() || scene.window_act.is_some() || scene.menu.is_some() || scene.click.is_some() || !scene.drive.is_empty();
        let opened = OPENS.iter().find(|o| o.scene == scene.name);
        if acts && opened.is_none() && !OPENS_NOTHING.contains(&scene.name) {
            problems.push(format!("{}: opens something but OPENS names nothing it must show", scene.name));
        }
        for at in SIZES {
            let named = size_name(at);
            let wsize = size(px(at.0), px(at.1));
            let opened = opened.filter(|o| !o.narrow || wsize.width < px(NARROW_BELOW));
            let (_view, vcx) = open(cx, scene, at);
            let mut found = Vec::new();
            for (text, b, mask) in clips::lines() {
                if b.right() > mask.right() + px(SLACK) || b.left() < mask.left() - px(SLACK) {
                    problems.push(format!("{} at {named}: a line is cut off at its side, {}: {text}", scene.name, rect(b)));
                }
            }
            if let Some(o) = opened {
                if vcx.debug_bounds(o.shows).is_none() {
                    found.push(Finding { selector: o.shows, kind: Kind::NotOpen, why: "not drawn: the scene opened nothing".into() });
                }
                if let Some(frame) = o.frame {
                    match vcx.debug_bounds(frame) {
                        None => found.push(Finding { selector: frame, kind: Kind::NotOpen, why: "its frame is not drawn".into() }),
                        Some(b) => {
                            if let Some((_, why)) = misfit(b, clips::of(frame), wsize) {
                                found.push(Finding {
                                    selector: frame,
                                    kind: Kind::PopupCut,
                                    why: format!("does not fit where it opened: {why}"),
                                });
                            }
                        }
                    }
                }
            }
            // The frame is measured above, as it opened.
            let frame = opened.and_then(|o| o.frame);
            let candidates: Vec<_> = candidates().into_iter().filter(|s| Some(*s) != frame && !behind_panel_popup(frame, s)).collect();
            found.extend(out_of_reach(vcx, scene.name, &candidates, wsize, Reach::of(opened)));
            if let Some(o) = opened
                && !found.iter().any(|f| f.selector == o.shows && f.kind == Kind::NotOpen)
                && vcx.debug_bounds(o.shows).is_none()
            {
                found.push(Finding { selector: o.shows, kind: Kind::NotOpen, why: "closed during the check".into() });
            }
            for &(_, face, item) in SCROLL_AWAY.iter().filter(|(s, _, _)| *s == scene.name) {
                match scroll_away(vcx, face, item, wsize) {
                    None => {}
                    Some(stays) => {
                        scrolled_away.insert(face);
                        if stays {
                            found.push(Finding {
                                selector: item,
                                kind: Kind::StaysOpen,
                                why: format!("still drawn with {face} out of view"),
                            });
                        }
                    }
                }
            }
            for f in found {
                let known = KNOWN.iter().position(|k| {
                    k.size == named
                        && k.kind == f.kind
                        && k.selectors.contains(&f.selector)
                        && match k.scenes {
                            Scenes::Every => true,
                            Scenes::Only(names) => names.contains(&scene.name),
                        }
                });
                match known {
                    Some(i) => {
                        known_seen.insert((i, scene.name, f.selector));
                    }
                    None => problems.push(format!("{} at {named}: {} is {:?}: {}", scene.name, f.selector, f.kind, f.why)),
                }
            }
            vcx.update(|window, _| window.remove_window());
            vcx.run_until_parked();
        }
    }
    for (i, k) in KNOWN.iter().enumerate() {
        let names: Vec<&str> = match k.scenes {
            Scenes::Every => scenes.iter().map(|s| s.name).collect(),
            Scenes::Only(names) => names.iter().copied().filter(|n| scenes.iter().any(|s| s.name == *n)).collect(),
        };
        for &scene in &names {
            for &selector in k.selectors {
                if !known_seen.contains(&(i, scene, selector)) {
                    problems.push(format!("{scene} at {}: {selector} is no longer {:?} ({}); take it off KNOWN", k.size, k.kind, k.why));
                }
            }
        }
    }
    for &(scene, face, _) in SCROLL_AWAY {
        if scenes.iter().any(|s| s.name == scene) && !scrolled_away.contains(face) {
            problems.push(format!("{scene}: {face} never scrolled out of view at any size, so its list's closing was not checked"));
        }
    }
    assert!(problems.is_empty(), "{} out of reach:\n{}", problems.len(), problems.join("\n"));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn accounts_rename_controls_fit_a_small_window(cx: &mut TestAppContext) {
    let scene = demo::scenes().into_iter().find(|s| s.name == "accounts-rename" && s.theme == ThemePref::Light).unwrap();
    let at = (683., 400., 1.);
    let (_view, cx) = open(cx, &scene, at);
    let selectors = ["accounts-rename-ok", "accounts-rename-cancel"];
    for selector in selectors {
        assert!(cx.debug_bounds(selector).is_some(), "{selector} is missing from the question");
    }
    let opened = OPENS.iter().find(|o| o.scene == scene.name);
    let findings = out_of_reach(cx, scene.name, &selectors, size(px(at.0), px(at.1)), Reach::of(opened));
    assert!(findings.is_empty(), "{}", findings.iter().map(|f| f.why.as_str()).collect::<Vec<_>>().join("\n"));
}

/// The Accounts, Environments, Settings, and Library scenes check the whole panel. Each child popup
/// checks the controls it brings forward. Scrolling the panel under a modal
/// is intentionally blocked, and scrolling away from a menu dismisses it.
fn behind_panel_popup(frame: Option<&str>, selector: &str) -> bool {
    match frame {
        Some("settings-trusted-browser") => selector != "settings-trusted-browser-close" && selector.starts_with("settings-"),
        Some("settings-ask") => selector.starts_with("settings-") && !selector.starts_with("settings-ask"),
        // The panel covers the sidebar, whose chats may need scrolling under a
        // banner: the scenes without it check them.
        Some("environments") => selector.starts_with("env-"),
        // The questions about an environment, and its page's own menu.
        Some("environment-ask" | "environment-new") => {
            selector.starts_with("environments")
                || (selector.starts_with("environment-")
                    && !matches!(
                        selector,
                        "environment-cancel"
                            | "environment-confirm"
                            | "environment-discard"
                            | "environment-new-name"
                            | "environment-create"
                    ))
        }
        Some("environment-more-list") => {
            selector.starts_with("environments")
                || (selector.starts_with("environment-") && !matches!(selector, "environment-remove" | "environment-forget"))
        }
        // New chat covers the sidebar, whose environments may need scrolling.
        // Its folder browser covers the page, and a turn of the wheel closes
        // its open list: the scenes without either check the page.
        Some(frame) if frame.starts_with("newchat") => {
            let over = match frame {
                "newchat" => "newchat",
                "newchat-browser" => frame,
                list => list.strip_suffix("list").unwrap_or(list),
            };
            selector.starts_with("env-")
                || (selector.starts_with("newchat") && !selector.starts_with(over))
                || (frame == "newchat-model-list" && selector == "newchat-model-note")
        }
        Some(frame @ ("accounts-ask" | "accounts-copy-ask" | "accounts-add-sheet" | "accounts-rename-sheet" | "accounts-root-ask")) => {
            let own = format!("{}-", frame.strip_suffix("-sheet").unwrap_or(frame));
            selector.starts_with("accounts") && !selector.starts_with(&own)
        }
        Some("accounts-more-list") => {
            selector.starts_with("accounts") && !matches!(selector, "accounts-more-list" | "accounts-rename" | "accounts-delete")
        }
        Some("accounts-root-list") => selector.starts_with("accounts") && !selector.starts_with("accounts-root-"),
        Some("selectors" | "login" | "account-paste" | "account-editor" | "config-question" | "config-kept") => {
            selector == "accounts"
                || selector.starts_with("accounts-")
                || (frame == Some("config-question") && selector.starts_with("config-") && !selector.starts_with("config-question-"))
        }
        Some("accounts-parent-claude-list") => selector.starts_with("accounts-") && !selector.starts_with("accounts-parent-claude"),
        Some(frame) => {
            let own: &[&str] = match frame {
                "lib-guest-folder" => &["lib-guest-folder"],
                "lib-folder-list" => &["lib-folder"],
                "lib-problem-list" => &["lib-problem"],
                "lib-create-sheet" => &["lib-create"],
                "lib-ask" => &["lib-ask"],
                "lib-hook-question" => &["lib-hook-question", "lib-hook-yes", "lib-hook-no"],
                "lib-hook-events-list" => &["lib-hook-events"],
                "lib-hook-form" => &[
                    "lib-hook-form",
                    "lib-hook-account",
                    "lib-hook-events",
                    "lib-hook-matcher",
                    "lib-hook-command",
                    "lib-hook-timeout",
                    "lib-hook-save",
                    "lib-hook-cancel",
                ],
                "lib-rename-sheet" => &["lib-rename"],
                "lib-shared-events-list" => &["lib-shared-events"],
                "lib-shared-question" => &["lib-shared-question", "lib-shared-yes", "lib-shared-no", "lib-shared-remove"],
                "lib-shared-form" => &[
                    "lib-shared-form",
                    "lib-shared-name",
                    "lib-shared-events",
                    "lib-shared-matcher",
                    "lib-shared-timeout",
                    "lib-shared-runs",
                    "lib-shared-file",
                    "lib-shared-choose",
                    "lib-shared-for",
                    "lib-shared-go",
                    "lib-shared-cancel",
                ],
                "lib-shared-approval" => &["lib-shared-approv", "lib-shared-allow", "lib-shared-back"],
                _ => return false,
            };
            selector == "library" || (selector.starts_with("lib-") && !own.iter().any(|own| selector.starts_with(own)))
        }
        None => false,
    }
}

#[test]
fn caption_buttons_are_required_when_gpui_draws_them() {
    for selector in CAPTION_BUTTONS {
        assert!(required_selectors(false).any(|s| s == selector), "{selector}");
        assert!(!required_selectors(true).any(|s| s == selector), "{selector}");
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn the_paste_review_scrolls_to_the_last_key_and_keeps_its_footer(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let scene = demo::scenes().into_iter().find(|s| s.name == "accounts-paste-review" && s.theme == ThemePref::Light).unwrap();
    let at = *SIZES.last().unwrap();
    let (_, vcx) = open(cx, &scene, at);
    let bounds = size(px(at.0), px(at.1));
    let footer = vcx.debug_bounds("paste-apply").unwrap();
    assert!(vcx.debug_bounds("paste-key-4").is_some());
    assert_eq!(out_of_reach(vcx, scene.name, &["paste-key-4"], bounds, Reach::Within("account-paste")), [],);
    assert_eq!(vcx.debug_bounds("paste-apply"), Some(footer));
}

/// What each of the other hooks turns into can be read in the smallest window,
/// with the answers in their place.
#[cfg(debug_assertions)]
#[gpui::test]
fn the_hooks_question_scrolls_to_its_last_line(cx: &mut TestAppContext) {
    let scene = demo::scenes().into_iter().find(|s| s.name == "library-hook-remove" && s.theme == ThemePref::Light).unwrap();
    let at = *SIZES.last().unwrap();
    let (_, vcx) = open(cx, &scene, at);
    let bounds = size(px(at.0), px(at.1));
    let yes = vcx.debug_bounds("lib-hook-yes").unwrap();
    let last = vcx.debug_bounds("lib-hook-question-last").unwrap();
    assert!(last.bottom() > yes.top(), "the lines fit, so nothing is checked: {}", rect(last));
    assert_eq!(out_of_reach(vcx, scene.name, &["lib-hook-question-last"], bounds, Reach::Within("lib-hook-question")), []);
    assert_eq!(vcx.debug_bounds("lib-hook-yes"), Some(yes));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn the_paste_confirmation_button_fits_the_small_window(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let scene = demo::scenes().into_iter().find(|s| s.name == "accounts-paste-confirmation" && s.theme == ThemePref::Light).unwrap();
    let at = *SIZES.last().unwrap();
    let (_, vcx) = open(cx, &scene, at);
    let bounds = size(px(at.0), px(at.1));
    assert_eq!(out_of_reach(vcx, scene.name, &["paste-confirm-apply"], bounds, Reach::Within("account-paste")), []);
}

/// A frame with a Send button in it, for the check's own test: the frame on
/// screen and `frame_h` tall, the button `button_w` wide where `button_top`
/// puts it, which the frame clips or scrolls to; with `cover`, a box that
/// takes the mouse is drawn over the button.
struct Framed {
    frame_h: f32,
    button_top: f32,
    button_w: f32,
    scrolls: bool,
    cover: bool,
}

impl Default for Framed {
    fn default() -> Self {
        Framed { frame_h: 100., button_top: 150., button_w: 80., scrolls: false, cover: false }
    }
}

impl Render for Framed {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let frame = div().id("frame").absolute().top(px(20.)).left(px(20.)).w(px(200.)).h(px(self.frame_h)).flex().flex_col();
        let frame = if self.scrolls { frame.overflow_y_scroll() } else { frame.overflow_hidden() };
        let send = div().id("send").selector(|| "fit-send".into()).flex_none().w(px(self.button_w)).h(px(20.)).child("Send");
        let mut root = div().size_full().child(frame.child(div().flex_none().h(px(self.button_top))).child(send));
        if self.cover {
            root = root.child(div().id("cover").occlude().absolute().top_0().left_0().w(px(300.)).h(px(300.)));
        }
        root
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn a_control_cut_off_inside_a_frame_or_covered_is_out_of_reach(cx: &mut TestAppContext) {
    clips::forget();
    let (view, cx) = cx.add_window_view(|_, _| Framed::default());
    let at = size(px(400.), px(300.));
    cx.simulate_resize(at);
    cx.run_until_parked();
    let set = |cx: &mut VisualTestContext, f: fn(&mut Framed)| {
        view.update(cx, |v, cx| {
            *v = Framed::default();
            f(v);
            cx.notify();
        });
        cx.run_until_parked();
        out_of_reach(cx, "", &["fit-send"], at, Reach::All).into_iter().map(|f| f.kind).collect::<Vec<_>>()
    };
    let send = cx.debug_bounds("fit-send").expect("the button is laid out");
    assert!(send.bottom() < at.height, "the button is inside the window: only its frame hides it");
    assert_eq!(set(cx, |_| {}), [Kind::Cut], "wholly hidden by the frame");
    assert_eq!(set(cx, |v| v.button_top = 90.), [Kind::Cut], "half past the frame's bottom edge");
    assert_eq!(set(cx, |v| v.button_w = 1.), [Kind::Cut], "a pixel wide is not let off by the slack");
    assert_eq!(set(cx, |v| v.button_top = 40.), [], "moved up into the frame, it fits");
    assert_eq!(set(cx, |v| v.scrolls = true), [], "below the fold of a frame that scrolls, the wheel brings it in");
    let send = cx.debug_bounds("fit-send").expect("still laid out");
    assert!(send.bottom() <= px(120. + SLACK), "scrolled into view: {}", rect(send));
    // A 30px view, the button 20px tall at 25: in view only for scroll
    // offsets 15 to 25, which a 40px step would pass over.
    assert_eq!(
        set(cx, |v| {
            v.frame_h = 30.;
            v.button_top = 25.;
            v.scrolls = true;
        }),
        [],
        "a step no longer than the room beside it"
    );
    assert_eq!(
        set(cx, |v| {
            v.button_top = 40.;
            v.cover = true;
        }),
        [Kind::Covered],
        "in view, under something that takes the mouse"
    );
}

#[test]
fn a_control_off_the_edge_squeezed_or_cut_off_is_out_of_reach() {
    let window = size(px(900.), px(600.));
    let at = |x: f32, y: f32, w: f32, h: f32| Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) };
    let kind = |b, mask| misfit(b, mask, window).map(|(k, _)| k);
    assert_eq!(kind(at(870., 4., 25., 18.), None), None);
    assert_eq!(kind(at(880., 4., 25., 18.), None), Some(Kind::Off), "past the right edge");
    assert_eq!(kind(at(10., 590., 25., 18.), None), Some(Kind::Off), "past the bottom");
    assert_eq!(kind(at(900.2, 10., 1., 18.), None), Some(Kind::Off), "a pixel wide, just past the edge");
    assert_eq!(kind(at(10., 10., 0., 18.), None), Some(Kind::Squeezed), "no width");
    // Inside a frame from (100, 100) to (300, 200).
    let frame = Some(at(100., 100., 200., 100.));
    assert_eq!(kind(at(150., 150., 60., 20.), frame), None);
    assert_eq!(kind(at(150., 181., 60., 20.), frame), None, "a pixel of rounding");
    assert_eq!(kind(at(150., 190., 60., 20.), frame), Some(Kind::Cut), "past the frame's bottom");
    assert_eq!(kind(at(150., 300., 60., 20.), frame), Some(Kind::Cut), "wholly hidden by it");
    assert_eq!(kind(at(280., 150., 60., 20.), frame), Some(Kind::Cut), "past its right edge");
    assert_eq!(kind(at(300.5, 150., 1., 20.), frame), Some(Kind::Cut), "a pixel wide, just outside it");
    assert_eq!(size_name((853., 480., 1.5)), "853x480@1.5");
}

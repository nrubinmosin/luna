//! The dialogs over the window: new chat, quick chat, delete chat, the
//! helpers popover and the crash screen. One is up at a time, over a scrim
//! that keeps the window below from being clicked; Esc or its close button
//! closes it, Enter does what its main button does. They plug into the
//! window through `Workspace::seams` (the New chat button and Ctrl+N, Ctrl+
//! Shift+N, a chat's Delete, the status bar's Background count), a pane's
//! helpers badge through `helpers_from_pane`, and the crash screen opens
//! itself at start when the host
//! says the run before did not end by itself. Each asks the host for what the
//! page's dialog asks for, by the same commands (`cmd`).
//!
//! The layer starts below the title bar, as the panels' does, so the window's
//! own buttons stay in reach.

pub(crate) mod approval;
pub(crate) mod choice;
mod crash;
pub(crate) mod create;
pub(crate) mod defaults;
mod delete;
#[cfg(any(test, feature = "shots"))]
pub mod demo;
pub(crate) mod environment;
pub mod held;
pub(crate) mod helpers;
pub(crate) mod keys;
mod new_chat;
pub(crate) mod restart;
pub mod rows;

#[cfg(test)]
mod tests;

pub use crash::Report;

use crate::models::Models;
use crate::panels::ask;
use crate::scale::u;
use crate::selector::Selector;
use crash::CrashView;
use delete::DeleteChat;
use gpui::{
    AnyView, App, AppContext, Bounds, Context, Entity, FocusHandle, InteractiveElement, IntoElement, KeyBinding, ParentElement, Pixels,
    Render, Styled, WeakFocusHandle, Window, actions, canvas, div,
};
use helpers::HelpersView;
use new_chat::NewChat;
use serde_json::json;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// The commands the dialogs name, beside `cmd::ALL` and the panels' (a test
/// in luna_lib holds the host's dispatch to these too). Their arguments and
/// answers are the page's (`src/ipc/defaults.ts`, `trust.ts`, `sessions.ts`,
/// `worktrees.ts`, `agents.ts`), but for `crash_report` and `restart_window`,
/// which are the native window's own.
pub mod cmd {
    pub const CLAUDE_DEFAULTS: &str = "claude_defaults";
    pub const CLAUDE_DEFAULT_MODEL: &str = "claude_default_model";
    pub const CLAUDE_MODELS: &str = "claude_models";
    pub const CODEX_DEFAULTS: &str = "codex_defaults";
    pub const CODEX_MODELS: &str = "codex_models";
    pub const CHAT_FOLDER_CHECK: &str = "chat_folder_check";
    pub const CLAUDE_FOLDER_TRUSTED: &str = "claude_folder_trusted";
    pub const CODEX_FOLDER_TRUSTED: &str = "codex_folder_trusted";
    pub const CLAUDE_TRUST_FOLDER: &str = "claude_trust_folder";
    pub const DELETE_SESSION: &str = "delete_session";
    pub const BACKGROUND_HELPERS: &str = "background_helpers";
    pub const BACKGROUND_AT_STAKE: &str = "background_at_stake";
    pub const BACKGROUND_DELETE: &str = "background_delete";
    pub const BACKGROUND_KILL: &str = "background_kill";
    pub const BACKGROUND_PROMOTE: &str = "background_promote";
    pub const BACKGROUND_PROMOTED: &str = "background_promoted";
    pub const BACKGROUND_TRANSCRIPT: &str = "background_transcript";
    pub const HELD_ANSWER: &str = "environment_held_answer";
    /// `{ id, allow }`: the person's answer to a core's request about a helper.
    pub const HELPER_APPROVAL_ANSWER: &str = "helper_approval_answer";
    /// `{}`: what the record of the run before says of how it ended, or null
    /// when it ended by itself: `{ reason, at, log }`.
    pub const CRASH_REPORT: &str = "crash_report";
    /// `{}`: a new window of this kind, the core left alone (the tray's
    /// Restart window).
    pub const RESTART_WINDOW: &str = "restart_window";

    pub const CALLED: &[&str] = &[
        CLAUDE_DEFAULTS,
        CLAUDE_DEFAULT_MODEL,
        CLAUDE_MODELS,
        CODEX_DEFAULTS,
        CODEX_MODELS,
        CHAT_FOLDER_CHECK,
        CLAUDE_FOLDER_TRUSTED,
        CODEX_FOLDER_TRUSTED,
        CLAUDE_TRUST_FOLDER,
        DELETE_SESSION,
        BACKGROUND_HELPERS,
        BACKGROUND_AT_STAKE,
        BACKGROUND_DELETE,
        BACKGROUND_KILL,
        BACKGROUND_PROMOTE,
        BACKGROUND_PROMOTED,
        BACKGROUND_TRANSCRIPT,
        HELPER_APPROVAL_ANSWER,
        HELD_ANSWER,
        CRASH_REPORT,
        RESTART_WINDOW,
    ];
}

actions!(luna_dialog, [Close, Confirm]);

/// The key context every dialog's frame sets.
pub(crate) const CONTEXT: &str = "LunaDialog";
/// The layer's while New chat, a helper's request or a Docker request is up:
/// that one and theirs.
const ROUND_KEYS: &str = "LunaDialog LunaRound";
pub(crate) const ROUND_CONTEXT: &str = "LunaRound";

/// Esc closes the dialog up; Enter does what its main button does. With a
/// drop-down list open in it, either closes the list alone. Enter is the
/// control's that the keyboard is on in the new-chat dialog (new_chat/keys.rs)
/// and in a request, which has no main button (keys.rs).
pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Close, Some(CONTEXT)),
        KeyBinding::new("enter", Confirm, Some(CONTEXT)),
        // The component root's own Tab would walk out into the window below;
        // these go round their own controls (new_chat/keys.rs, keys.rs).
        KeyBinding::new("tab", gpui::NoAction, Some(ROUND_CONTEXT)),
        KeyBinding::new("shift-tab", gpui::NoAction, Some(ROUND_CONTEXT)),
    ]);
}

/// The dialog up, its view.
#[derive(Clone)]
pub(crate) enum Dialog {
    NewChat(Entity<NewChat>),
    Delete(Entity<DeleteChat>),
    Helpers(Entity<HelpersView>),
    Crash(Entity<CrashView>),
    Environment(Entity<environment::View>),
    NewEnvironment(Entity<environment::New>),
    Held(Entity<held::View>),
    HelperApproval(Entity<approval::View>),
    Defaults(Entity<defaults::View>),
    Restart(Entity<restart::View>),
}

impl Dialog {
    fn view(&self) -> AnyView {
        match self {
            Dialog::NewChat(v) => v.clone().into(),
            Dialog::Delete(v) => v.clone().into(),
            Dialog::Helpers(v) => v.clone().into(),
            Dialog::Crash(v) => v.clone().into(),
            Dialog::Environment(v) => v.clone().into(),
            Dialog::NewEnvironment(v) => v.clone().into(),
            Dialog::Held(v) => v.clone().into(),
            Dialog::HelperApproval(v) => v.clone().into(),
            Dialog::Defaults(v) => v.clone().into(),
            Dialog::Restart(v) => v.clone().into(),
        }
    }

    pub(crate) fn name(&self) -> &'static str {
        match self {
            Dialog::NewChat(_) => "new-chat",
            Dialog::Delete(_) => "delete",
            Dialog::Helpers(_) => "helpers",
            Dialog::Crash(_) => "crash",
            Dialog::Environment(_) => "environment-ask",
            Dialog::NewEnvironment(_) => "environment-new",
            Dialog::Held(_) => "docker-held",
            Dialog::HelperApproval(_) => "helper-approval",
            Dialog::Defaults(_) => "defaults-ask",
            Dialog::Restart(_) => "restart-ask",
        }
    }

    fn is(&self, id: gpui::EntityId) -> bool {
        self.view().entity_id() == id
    }

    /// Whether a helper's request comes up over it at once: it holds nothing
    /// the person has begun. Over another, a banner says that one waits.
    fn gives_way(&self) -> bool {
        matches!(self, Dialog::Helpers(_) | Dialog::Crash(_))
    }

    /// Whether the person may answer a helper's request first and come back to
    /// it. Not so a question with a time limit of its own.
    fn may_wait(&self) -> bool {
        !matches!(self, Dialog::Held(_) | Dialog::HelperApproval(_))
    }
}

/// The chat a Delete asks about.
type Deleting = Option<(Entity<crate::workspace::Workspace>, String)>;

/// The layer the dialogs sit on, over the whole window (root.rs): nothing at
/// all while none is up.
pub struct DialogLayer {
    pub(crate) models: Models,
    pub(crate) open: Option<Dialog>,
    focus: FocusHandle,
    /// What had the keyboard before the dialog came up: a Delete let go of
    /// gives it back (a peek's frame, where Esc still closes the peek).
    before: Option<WeakFocusHandle>,
    /// What of the dialog had the keyboard as last looked (`keep_keyboard`).
    inside: Option<WeakFocusHandle>,
    deleting: Deleting,
    /// The dialog a helper's request was put over, up again after it.
    under: Option<(Dialog, Deleting)>,
    /// New chat while the panel it led to is up; back as that goes.
    parked: Option<Entity<NewChat>>,
    window: gpui::AnyWindowHandle,
    held: std::collections::VecDeque<held::Pending>,
    approvals: std::collections::VecDeque<approval::Pending>,
    /// When a chat's list of changes went from under the person's eyes.
    list_gone: Option<std::time::Instant>,
}

/// The window's layer, for whoever opens a dialog from outside its views.
struct Layer(gpui::WeakEntity<DialogLayer>);

impl gpui::Global for Layer {}

/// No panel is up any more: New chat, where it led to the last, comes back.
pub(crate) fn panel_gone(cx: &mut App) {
    let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()).filter(|l| l.read(cx).parked.is_some()) else { return };
    let window = layer.read(cx).window;
    // After what took the panel down, which may bring up another.
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            if !crate::panels::any_up(cx) {
                layer.update(cx, |l, cx| l.unpark(window, cx));
            }
        });
    });
}

impl DialogLayer {
    /// Plugs the dialogs into the window's seams, and asks the host whether
    /// the run before crashed.
    pub fn new(models: Models, window: &mut Window, cx: &mut Context<Self>) -> DialogLayer {
        cx.observe(&models.shell, |_, _, cx| cx.notify()).detach();
        // A link that goes as it is clicked takes the keyboard with it, and
        // Esc would no longer reach the dialog.
        cx.on_focus_lost(window, |l, window, cx| {
            if l.open.is_some() {
                l.focus.focus(window, cx);
            }
        })
        .detach();
        // A key that comes before the next draw has looked (`render`).
        let (this, own) = (cx.weak_entity(), window.window_handle());
        cx.intercept_keystrokes(move |_, window, cx| {
            if window.window_handle() == own && !this.update(cx, |l, cx| l.keep_keyboard(window, cx)).unwrap_or(true) {
                cx.stop_propagation();
            }
        })
        .detach();
        let layer = Layer(cx.weak_entity());
        cx.set_global(layer);
        Self::bind(&models, cx);
        let asked = ask::<Option<Report>>(&models.host, cmd::CRASH_REPORT, json!({}));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Some(report)) = asked.await {
                let _ = this.update_in(cx, |l, window, cx| l.open_crash(report, window, cx));
            }
        })
        .detach();
        DialogLayer {
            models,
            open: None,
            focus: cx.focus_handle(),
            before: None,
            inside: None,
            deleting: None,
            under: None,
            parked: None,
            window: window.window_handle(),
            held: Default::default(),
            approvals: Default::default(),
            list_gone: None,
        }
    }

    fn bind(models: &Models, cx: &mut Context<Self>) {
        let me = cx.weak_entity();
        let (new, delete, helpers) = (me.clone(), me.clone(), me);
        let owner = models.workspace.downgrade();
        let target = models.host.binding().target;
        models.workspace.update(cx, |w, _| {
            w.seams.new_chat = Some(Rc::new(move |window, cx| {
                let _ = new.update(cx, |l, cx| l.open_new_chat(None, window, cx));
            }));
            w.seams.quick_chat = Some(Rc::new(move |window, cx| {
                // Read out first: the quick chat may open the dialog itself,
                // and the layer must not be borrowed then.
                create::quick_chat(window, cx);
            }));
            w.seams.delete_chat = Some(Rc::new(move |id, window, cx| {
                if let Some(models) = crate::target_models(&target, cx)
                    && Some(models.workspace.clone()) == owner.upgrade()
                {
                    let _ = delete.update(cx, |l, cx| l.delete_for(models, &id, window, cx));
                }
            }));
            // The status bar's Background count: every chat's helpers, over
            // the count.
            w.seams.helpers = Some(Rc::new(move |window, cx| {
                let _ = helpers.update(cx, |l, cx| l.open_helpers(None, Some(STATUS_OPENER.into()), window, cx));
            }));
        });
    }

    /// Existing dialogs keep the models they captured when opened.
    /// New requests follow the focused pane.
    pub(crate) fn focus_target(&mut self, models: Models, cx: &mut Context<Self>) {
        Self::bind(&models, cx);
        self.models = models;
    }

    /// The dialog's frame, for the keyboard, while one is up.
    pub(crate) fn keyboard(&self) -> Option<FocusHandle> {
        self.open.as_ref().map(|_| self.focus.clone())
    }

    pub fn shown(&self) -> Option<&'static str> {
        self.open.as_ref().map(Dialog::name)
    }

    /// The one guard of the keyboard of what is up. A panel or the board can
    /// take the focus late, as a reply comes or a timer ends: under a dialog it
    /// gives it back at once, and has it when the dialog has gone. True: the
    /// focus was in the dialog, as the window was last drawn, or none is up. The
    /// menu of a dialog's text field is drawn over the window, not in the layer,
    /// where the system has none of its own (Linux): it is the dialog's.
    fn keep_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.open.is_none() {
            self.inside = None;
            return true;
        }
        let now = window.focused(cx);
        if let Some(now) = now.as_ref().filter(|now| self.focus.contains(now, window)) {
            self.inside = Some(now.downgrade());
            return true;
        }
        if window.context_stack().iter().any(|context| context.contains("PopupMenu")) {
            return true;
        }
        // The window's own frame, which a click on the title bar gives it to,
        // asks for nothing.
        if let Some(took) = now.filter(|now| *now != self.models.home) {
            self.before = Some(took.downgrade());
        }
        let back = self.inside.take().and_then(|f| f.upgrade()).filter(|f| self.focus.contains(f, window));
        back.unwrap_or_else(|| self.focus.clone()).focus(window, cx);
        false
    }

    fn show(&mut self, dialog: Dialog, window: &mut Window, cx: &mut Context<Self>) {
        self.show_for(dialog, None, window, cx);
    }

    /// Puts `dialog` up in place of the one that is. A helper's request is not
    /// lost to it: it stays over one that gives way, or comes up over it, and
    /// waits again, with the time it has left, behind any other.
    fn show_for(&mut self, dialog: Dialog, deleting: Deleting, window: &mut Window, cx: &mut Context<Self>) {
        match &self.open {
            None => self.before = window.focused(cx).map(|f| f.downgrade()),
            Some(Dialog::HelperApproval(v)) => match v.read(cx).unanswered().filter(|_| !dialog.gives_way()) {
                Some(ask) => self.approvals.push_front(ask),
                None => {
                    self.under = Some((dialog, deleting));
                    return;
                }
            },
            // It comes once the dialog has said how the save went.
            Some(Dialog::Held(v)) if v.read(cx).saving() => {
                self.under = Some((dialog, deleting));
                return;
            }
            Some(_) => {}
        }
        self.under = None;
        if matches!(dialog, Dialog::NewChat(_)) {
            self.parked = None;
        }
        let gives_way = dialog.gives_way();
        self.put_up(dialog, deleting, window, cx);
        // One that waited behind the dialog before comes up over this one,
        // which shows no banner for it.
        if gives_way {
            self.raise_approval(window, cx);
        }
    }

    fn put_up(&mut self, dialog: Dialog, deleting: Deleting, window: &mut Window, cx: &mut Context<Self>) {
        self.deleting = deleting;
        self.open = Some(dialog);
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// The next of the helpers' requests, over the dialog that is up.
    fn raise_approval(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(approval) = self.next_approval(cx) else { return false };
        match self.open.take() {
            Some(open) => {
                self.under = Some((open, self.deleting.take()));
                self.put_up(approval, None, window, cx);
            }
            None => self.show(approval, window, cx),
        }
        true
    }

    /// The person answers the request a banner tells of.
    fn answer_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.as_ref().is_some_and(Dialog::may_wait) {
            self.raise_approval(window, cx);
        }
    }

    /// The new-chat dialog, on `folder` where it was asked for one.
    pub fn open_new_chat(&mut self, folder: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(models) = new_chat::initial_target(folder.is_some(), cx) else { return };
        self.open_new_chat_for(models, folder, window, cx);
    }

    fn open_new_chat_for(
        &mut self,
        models: Models,
        folder: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<NewChat> {
        let layer = cx.weak_entity();
        let dialog = cx.new(|cx| NewChat::new(models, layer, folder, cx));
        self.show(Dialog::NewChat(dialog.clone()), window, cx);
        dialog
    }

    /// The question before a chat is deleted; nothing for a chat that is not
    /// listed.
    fn delete_for(&mut self, models: Models, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = models.workspace.read(cx).state.find(id).cloned() else { return };
        let layer = cx.weak_entity();
        let workspace = models.workspace.clone();
        let dialog = cx.new(|cx| DeleteChat::new(models, layer, chat, cx));
        self.show_for(Dialog::Delete(dialog), Some((workspace, id.to_owned())), window, cx);
    }

    /// The helpers popover: `chat`'s helpers (its helpers' helpers with them),
    /// or all of them; hung from the control it was opened from (`opener`,
    /// as that noted itself), else in the bottom right corner.
    pub fn open_helpers(&mut self, chat: Option<String>, opener: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_helpers_on(self.models.clone(), chat, opener, None, window, cx);
    }

    fn open_helpers_on(
        &mut self,
        models: Models,
        chat: Option<String>,
        opener: Option<String>,
        tab: Option<rows::Tab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let layer = cx.weak_entity();
        let dialog = cx.new(|cx| HelpersView::new(models, layer, chat, opener, tab, cx));
        self.show(Dialog::Helpers(dialog), window, cx);
    }

    pub fn open_crash(&mut self, report: Report, window: &mut Window, cx: &mut Context<Self>) {
        let models = crate::target_models(&crate::identity::Target::ThisPc, cx).unwrap_or_else(|| self.models.clone());
        let layer = cx.weak_entity();
        let dialog = cx.new(|_| CrashView::new(models, layer, report));
        self.show(Dialog::Crash(dialog), window, cx);
    }

    /// The next question that waits for the person: those with the least time
    /// to answer first.
    fn next_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.as_ref().is_none_or(Dialog::gives_way) && self.raise_approval(window, cx) {
            return;
        }
        if self.open.is_some() {
            // For the banner of a request that waits behind it.
            cx.notify();
            return;
        }
        self.next_held(window, cx);
    }

    /// Takes the dialog down, at once: what asks first has asked already. The
    /// keyboard goes back to the panel under it, else to the terminal it
    /// belongs in; from a Delete whose chat is still listed (Esc, Cancel),
    /// back where it was before, while that is still there.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Dialog::Held(v)) = &self.open {
            v.update(cx, |v, cx| v.answer(false, cx));
        }
        if let Some(Dialog::HelperApproval(v)) = &self.open {
            v.update(cx, |v, cx| v.deny(cx));
        }
        if self.open.take().is_none() {
            return;
        }
        if let Some((dialog, deleting)) = self.under.take() {
            self.put_up(dialog, deleting, window, cx);
            self.next_question(window, cx);
            return;
        }
        let before = self.before.take().and_then(|f| f.upgrade());
        // Read here, not from the dialog: its own Cancel and Delete close it
        // while it is being updated.
        let kept = self.deleting.take().is_some_and(|(workspace, id)| workspace.read(cx).state.find(&id).is_some());
        let back = match &before {
            Some(before) if kept => Some(before.clone()),
            before => crate::panels::keyboard(before.as_ref(), window, cx),
        };
        match back {
            Some(before) => window.focus(&before, cx),
            None => {
                window.focus(&self.models.home, cx);
                self.models.workspace.update(cx, |w, cx| {
                    w.focus_home(cx);
                    cx.notify();
                });
            }
        }
        cx.notify();
        self.next_question(window, cx);
    }

    /// Takes down the dialog `id`, which is done, and none that has come over
    /// it.
    fn close_done(&mut self, id: gpui::EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.as_ref().is_some_and(|d| d.is(id)) {
            self.close(window, cx);
        } else if self.keeps(id) {
            self.under = None;
        }
    }

    /// Takes New chat down for a panel it leads to, with what is picked in it.
    fn park(&mut self, chat: Entity<NewChat>, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.as_ref().is_some_and(|open| open.is(chat.entity_id())) {
            self.close(window, cx);
            self.parked = Some(chat);
        }
    }

    /// Puts the New chat that led to a panel up again.
    fn unpark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.parked.take() else { return };
        let dialog = Dialog::NewChat(chat);
        if self.open.is_none() {
            self.show(dialog, window, cx);
        } else if self.under.is_none() {
            // It comes up after what is asked now.
            self.under = Some((dialog, None));
        }
    }

    /// Whether the dialog `id` is up, or comes up again after the request over
    /// it or the panel it led to.
    fn keeps(&self, id: gpui::EntityId) -> bool {
        self.parked.as_ref().is_some_and(|parked| parked.entity_id() == id)
            || self.open.iter().chain(self.under.iter().map(|(d, _)| d)).any(|d| d.is(id))
    }

    /// Puts `next` where the dialog `id` is kept, if it still is.
    fn hand_over(&mut self, id: gpui::EntityId, next: impl FnOnce(&mut Context<Self>) -> Dialog, cx: &mut Context<Self>) {
        if !self.keeps(id) {
            return;
        }
        let next = next(cx);
        if let Some(parked) = self.parked.as_mut().filter(|parked| parked.entity_id() == id) {
            if let Dialog::NewChat(next) = next {
                *parked = next;
            }
            return;
        }
        if let Some(kept) = self.open.iter_mut().chain(self.under.iter_mut().map(|(d, _)| d)).find(|d| d.is(id)) {
            *kept = next;
            cx.notify();
        }
    }

    /// A yes is on its way, whose dialog has yet to say whether it worked.
    fn settling(&self, cx: &App) -> bool {
        match &self.open {
            Some(Dialog::HelperApproval(v)) => v.read(cx).allowing(),
            Some(Dialog::Held(v)) => v.read(cx).saving(),
            _ => false,
        }
    }

    /// The person's no to a request, or the end of one that failed.
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settling(cx) {
            self.close(window, cx);
        }
    }

    /// Esc: the dialog says whether it may go (a list open, a chat being made).
    fn ask_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let go = match &self.open {
            Some(Dialog::NewChat(v)) => v.update(cx, |v, cx| v.may_close(window, cx)),
            Some(Dialog::Helpers(v)) => v.update(cx, |v, cx| v.may_close(cx)),
            Some(
                Dialog::Delete(_)
                | Dialog::Crash(_)
                | Dialog::Held(_)
                | Dialog::HelperApproval(_)
                | Dialog::Environment(_)
                | Dialog::NewEnvironment(_)
                | Dialog::Defaults(_)
                | Dialog::Restart(_),
            ) => !self.settling(cx),
            None => false,
        };
        if go {
            self.close(window, cx);
        }
    }

    /// Enter.
    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.open.clone() {
            Some(Dialog::NewChat(v)) => {
                let home = self.focus.clone();
                v.update(cx, |v, cx| v.confirm(&home, window, cx));
            }
            Some(Dialog::Delete(v)) if v.update(cx, |v, cx| v.confirm(cx)) => self.close(window, cx),
            // For the button the keyboard is on.
            Some(Dialog::HelperApproval(_) | Dialog::Held(_)) => cx.propagate(),
            _ => {}
        }
    }
}

pub(crate) fn showing(cx: &App) -> bool {
    cx.try_global::<Layer>().and_then(|l| l.0.upgrade()).is_some_and(|layer| layer.read(cx).open.is_some())
}

pub(crate) fn bind_guest(models: &Models, cx: &mut App) {
    if let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) {
        layer.update(cx, |_, cx| DialogLayer::bind(models, cx));
    }
}

pub(crate) fn helpers_from_pane(models: Models, id: &str, opener: &str, waiting: bool, window: &mut Window, cx: &mut App) {
    if let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) {
        layer.update(cx, |l, cx| {
            l.open_helpers_on(models, Some(id.into()), Some(opener.into()), waiting.then_some(rows::Tab::Waiting), window, cx);
        });
    }
}

pub fn open_helpers(chat: Option<&str>, window: &mut Window, cx: &mut App) {
    open_helpers_at(chat, None, None, window, cx);
}

pub fn open_waiting_helpers_from(chat: Option<&str>, opener: &str, window: &mut Window, cx: &mut App) {
    open_helpers_at(chat, Some(opener), Some(rows::Tab::Waiting), window, cx);
}

fn open_helpers_at(chat: Option<&str>, opener: Option<&str>, tab: Option<rows::Tab>, window: &mut Window, cx: &mut App) {
    if let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) {
        let (chat, opener) = (chat.map(str::to_owned), opener.map(str::to_owned));
        layer.update(cx, |l, cx| l.open_helpers_on(l.models.clone(), chat, opener, tab, window, cx));
    }
}

/// The status bar's Background count, as it notes itself (`opener`).
pub const STATUS_OPENER: &str = "status-background";

/// The view each opener is drawn in, whose render says which are there.
pub const BOARD: &str = "board";
pub const STATUS: &str = "status";

/// The name a pane's helpers badge notes itself under: its pane's and its
/// chat's, so a badge that now shows another chat is not the one opened from.
pub fn pane_opener(key: &str, chat: &crate::state::Place) -> String {
    match chat {
        crate::state::Place::Local(id) => format!("{key}-helpers/{id}"),
        crate::state::Place::Guest { environment, chat } => format!("{key}-guest-helpers/{}/{chat}", environment.as_str()),
    }
}

/// A control the helpers popover may hang from: the view it is drawn in,
/// whether that view's last render drew it, and where it was last laid out.
struct Noted {
    owner: &'static str,
    there: bool,
    bounds: Option<Bounds<Pixels>>,
}

thread_local! {
    /// Each opener by the name it notes itself under: the popover hangs from
    /// the one it was opened from while that is there.
    static OPENERS: RefCell<HashMap<String, Noted>> = RefCell::new(HashMap::new());
}

/// The names of `owner`'s openers that are there.
fn there_of(owner: &str) -> Vec<String> {
    OPENERS.with(|o| o.borrow().iter().filter(|(_, n)| n.owner == owner && n.there).map(|(k, _)| k.clone()).collect())
}

/// Starts a render of view `owner`: of the openers it drew, those it does not
/// draw again in this one are gone (a badge whose chat has no helpers left,
/// or moved to another pane), whatever their last bounds. Its openers are
/// known in full only once it renders, and a cached view that does not
/// render keeps them as they were, as it keeps what it drew. Once the render
/// is done, those gone are let go of, so chats passing through the panes
/// leave nothing behind; an open popover whose opener went is drawn again,
/// where nothing is known of it.
pub fn openers_of(owner: &'static str, cx: &mut App) {
    let before = there_of(owner);
    OPENERS.with(|o| o.borrow_mut().values_mut().filter(|n| n.owner == owner).for_each(|n| n.there = false));
    cx.defer(move |cx| {
        OPENERS.with(|o| o.borrow_mut().retain(|_, n| n.owner != owner || n.there));
        if there_of(owner).len() != before.len() || before.iter().any(|name| !is_there(name)) {
            notify_helpers(cx);
        }
    });
}

/// What the question before a restart of the core says, while it is up.
#[cfg(test)]
pub(crate) fn restart_says(cx: &App) -> Option<String> {
    match &cx.try_global::<Layer>()?.0.upgrade()?.read(cx).open {
        Some(Dialog::Restart(v)) => Some(v.read(cx).says(cx).0),
        _ => None,
    }
}

/// What the question before the defaults says, while it is up.
#[cfg(test)]
pub(crate) fn defaults_say(cx: &App) -> Option<&'static [&'static str]> {
    match &cx.try_global::<Layer>()?.0.upgrade()?.read(cx).open {
        Some(Dialog::Defaults(v)) => Some(v.read(cx).says(cx)),
        _ => None,
    }
}

/// Whether an opener is noted as `name` at all, there or not, for the tests.
#[cfg(test)]
pub(crate) fn opener_noted(name: &str) -> bool {
    OPENERS.with(|o| o.borrow().contains_key(name))
}

fn is_there(name: &str) -> bool {
    OPENERS.with(|o| o.borrow().get(name).is_some_and(|n| n.there))
}

fn notify_helpers(cx: &mut App) {
    let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) else { return };
    if let Some(Dialog::Helpers(v)) = layer.read(cx).open.clone() {
        v.update(cx, |_, cx| cx.notify());
    }
}

/// Notes the control it is put in as `name`, drawn by view `owner` (whose
/// render starts with `openers_of`), for the helpers popover to hang from:
/// that it is there, and where it is laid out. Nothing to see and no room
/// taken, over the control, which must be `relative`. A popover up as the
/// control moves (the window resized, the panes changed) is drawn again
/// where it now is.
pub fn opener(owner: &'static str, name: impl Into<String>) -> impl IntoElement {
    let name = name.into();
    OPENERS.with(|o| {
        o.borrow_mut().entry(name.clone()).or_insert(Noted { owner, there: true, bounds: None }).there = true;
    });
    canvas(
        move |bounds, _, cx| {
            let moved = OPENERS.with(|o| {
                let mut o = o.borrow_mut();
                let n = o.entry(name).or_insert(Noted { owner, there: true, bounds: None });
                n.bounds.replace(bounds) != Some(bounds)
            });
            if moved {
                cx.defer(notify_helpers);
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// Where the control noted as `name` was last laid out, while it is there.
pub(crate) fn opener_bounds(name: &str) -> Option<Bounds<Pixels>> {
    OPENERS.with(|o| o.borrow().get(name).filter(|n| n.there).and_then(|n| n.bounds))
}

/// The folder and its catalog travel together, even if a trust check
/// outlives a change of focus.
pub(crate) fn new_chat_for(models: Models, folder: Option<String>, window: &mut Window, cx: &mut App) {
    let _ = new_chat_draft(models, folder, window, cx);
}

fn new_chat_draft(models: Models, folder: Option<String>, window: &mut Window, cx: &mut App) -> Option<Entity<NewChat>> {
    let layer = cx.try_global::<Layer>().and_then(|l| l.0.upgrade())?;
    Some(layer.update(cx, |l, cx| l.open_new_chat_for(models, folder, window, cx)))
}

impl Render for DialogLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _activity = crate::diagnostics::doing(crate::diagnostics::Activity::RenderDialog);
        let Some(open) = &self.open else { return div().id("dialogs").into_any_element() };
        // Each change of the focus draws the window, and only once drawn is it
        // known where it is. One that has moved on since draws it again.
        let drawn = window.focused(cx);
        cx.defer_in(window, move |l, window, cx| {
            if window.focused(cx) == drawn {
                l.keep_keyboard(window, cx);
            }
        });
        let p = self.models.shell.read(cx).palette();
        let popover = matches!(open, Dialog::Helpers(_));
        let layer = div()
            .id("dialogs")
            .selector(|| "dialogs".into())
            .key_context(if matches!(open, Dialog::NewChat(_) | Dialog::HelperApproval(_) | Dialog::Held(_)) {
                ROUND_KEYS
            } else {
                CONTEXT
            })
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Close, window, cx| this.ask_close(window, cx)))
            .on_action(cx.listener(|this, _: &Confirm, window, cx| this.confirm(window, cx)))
            .absolute()
            .top(crate::title_bar::height())
            .left_0()
            .right_0()
            .bottom_0()
            .flex()
            .p(u(16.))
            // Nothing under it takes a click or a hover while a dialog is up.
            .occlude();
        let layer = match open {
            Dialog::NewChat(v) => {
                let (keys, mouse, home) = (v.clone(), v.clone(), self.focus.clone());
                layer
                    .tab_group()
                    .capture_key_down(move |e, window, cx| keys.update(cx, |v, cx| v.key_down(&home, e, window, cx)))
                    .capture_any_mouse_down(move |_, _, cx| mouse.update(cx, |v, _| v.mouse_used()))
            }
            Dialog::HelperApproval(v) => {
                let (view, this) = (v.clone(), cx.entity());
                keys::under(layer, &v.read(cx).keys, move |stop, window, cx| match stop.gives() {
                    true => view.update(cx, |v, cx| v.allow(window, cx)),
                    false => this.update(cx, |l, cx| l.dismiss(window, cx)),
                })
            }
            Dialog::Held(v) => {
                let (view, this) = (v.clone(), cx.entity());
                keys::under(layer, &v.read(cx).keys, move |stop, window, cx| match stop {
                    keys::Stop::Remember => view.update(cx, |v, cx| v.remember(true, window, cx)),
                    _ => this.update(cx, |l, cx| l.decide_held(stop.gives(), window, cx)),
                })
            }
            _ => layer,
        };
        // The popover hangs from what opened it (helpers.rs `place`) over a
        // scrim that hardly shows, in the bottom right corner where no such
        // control is known; a dialog is in the middle. Crash notices, held
        // Docker requests and helpers' requests appear right away.
        let layer = if popover {
            layer.items_end().justify_end().bg(crate::kit::scrim(&p).opacity(0.2)).child(open.view())
        } else if let Some(banner) = self.waiting_banner(&p, open.may_wait(), cx) {
            layer.flex_col().gap(u(8.)).bg(crate::kit::scrim(&p)).child(div().flex().flex_none().justify_center().child(banner)).child(
                // As tall as what the banner leaves, which the dialog scrolls in.
                div().flex().flex_1().min_h_0().items_center().justify_center().child(open.view()),
            )
        } else {
            layer.items_center().justify_center().bg(crate::kit::scrim(&p)).child(open.view())
        };
        if matches!(open, Dialog::Crash(_) | Dialog::Held(_) | Dialog::HelperApproval(_)) {
            layer.into_any_element()
        } else {
            crate::motion::fade_in(open.name(), layer)
        }
    }
}

/// A key pressed and let go of, each as the platform hands it over: a button
/// here takes a press only as the key comes up (keys.rs).
#[cfg(any(test, luna_test, feature = "shots"))]
pub(crate) fn strike(key: gpui::Keystroke, window: &mut Window, cx: &mut App) {
    window.dispatch_keystroke(key.clone(), cx);
    window.dispatch_event(gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke: key }), cx);
}

/// What is up, for the driver's `dialogs` line.
#[cfg(luna_test)]
pub(crate) fn describe(cx: &App) -> String {
    let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) else { return "no dialogs".into() };
    match &layer.read(cx).open {
        None => "no dialog up".into(),
        Some(Dialog::NewChat(v)) => {
            let v = v.read(cx);
            format!(
                "new-chat up, folder {:?}, account {:?}, worktree {}, tools {}, can create {}, creating {}, error {:?}, target {}, says {:?}",
                v.folder,
                v.account.as_ref().map(|a| &a.name),
                v.worktree,
                v.tools,
                v.can_create(),
                v.creating,
                v.error,
                v.target_description(cx),
                v.said(cx).map(|(text, _)| text).unwrap_or_default()
            )
        }
        Some(d) => format!("{} up", d.name()),
    }
}

/// The driver's lines for the dialogs (drive.rs, and the shots' scenes):
/// `dialog new-chat [folder]|quick|delete <n>|helpers [<n>|<chat>|all
/// [<opener>]]|crash|defaults|restart|none` (the nth chat of the list, as `row` counts; the
/// popover hung from the control noted as `opener`), `newchat target <name>|start|folder <path>|account
/// <n>|worktree|tools|trust|model <label>|effort <level>|menu <setting>|create`,
/// `deletechat helpers|stop|yes`, `restart-answer yes|no`, `helpers tab
/// working|idle`, `helpers watch|stop|delete|open|yes|task <id>`: each doing
/// what its click does. True when the line was one of these.
#[cfg(any(test, luna_test, feature = "shots"))]
pub(crate) fn drive(verb: &str, rest: &str, window: &mut Window, cx: &mut App) -> bool {
    let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) else { return false };
    let open = layer.read(cx).open.clone();
    match (verb, &open) {
        ("dialog", _) => {
            let (what, arg) = rest.split_once(' ').map_or((rest, ""), |(a, b)| (a, b.trim()));
            match what {
                "new-chat" => layer.update(cx, |l, cx| l.open_new_chat((!arg.is_empty()).then(|| arg.to_owned()), window, cx)),
                "quick" => create::quick_chat(window, cx),
                "delete" => {
                    let ws = layer.read(cx).models.workspace.clone();
                    let id = {
                        let ws = ws.read(cx);
                        arg.parse::<usize>()
                            .ok()
                            .and_then(|n| ws.state.numbered(ws.boards(cx).board).get(n.wrapping_sub(1)).cloned())
                            .unwrap_or_else(|| arg.to_owned())
                    };
                    layer.update(cx, |l, cx| l.delete_for(l.models.clone(), &id, window, cx));
                }
                "helpers" => {
                    let ws = layer.read(cx).models.workspace.clone();
                    let (arg, opener) = arg.split_once(' ').map_or((arg, None), |(a, o)| (a, Some(o.trim().to_owned())));
                    let chat = {
                        let ws = ws.read(cx);
                        arg.parse::<usize>()
                            .ok()
                            .and_then(|n| ws.state.numbered(ws.boards(cx).board).get(n.wrapping_sub(1)).cloned())
                            .or_else(|| (!arg.is_empty() && arg != "all").then(|| arg.to_owned()))
                    };
                    layer.update(cx, |l, cx| l.open_helpers(chat, opener, window, cx));
                }
                "crash" => layer.update(cx, |l, cx| {
                    l.open_crash(
                        Report {
                            reason: "a panic on the main thread: index out of bounds at src/board.rs:212".into(),
                            at: "14:02".into(),
                            log: "C:\\Luna\\luna.log".into(),
                        },
                        window,
                        cx,
                    )
                }),
                "defaults" => defaults::ask(|_| {}, window, cx),
                "restart" => restart::ask(window, cx),
                "docker-held" => layer.update(cx, |l, cx| {
                    l.held.push_back(held::example(crate::host::Attachment::capture(&l.models.host)));
                    l.next_question(window, cx);
                }),
                "docker-network-join" => layer.update(cx, |l, cx| {
                    l.held.push_back(held::network_example(crate::host::Attachment::capture(&l.models.host)));
                    l.next_question(window, cx);
                }),
                "helper-approval" => layer.update(cx, |l, cx| {
                    l.list_gone = (arg == "settings-after").then(std::time::Instant::now);
                    l.approvals.push_back(approval::example(arg, crate::host::Attachment::capture(&l.models.host)));
                    l.next_question(window, cx);
                }),
                _ => layer.update(cx, |l, cx| l.close(window, cx)),
            }
            true
        }
        // As the driver's own `keys` (drive.rs), for a scene.
        #[cfg(any(test, feature = "shots"))]
        ("keys", Some(_)) => {
            for key in rest.split_whitespace().filter_map(|k| gpui::Keystroke::parse_with_os(k, gpui::OperatingSystem::Linux).ok()) {
                strike(key, window, cx);
            }
            true
        }
        ("approval-show", Some(_)) => {
            layer.update(cx, |l, cx| l.answer_waiting(window, cx));
            true
        }
        ("approval-answer", Some(Dialog::HelperApproval(v))) if matches!(rest, "yes" | "no") => {
            match rest {
                "yes" => v.update(cx, |v, cx| v.allow(window, cx)),
                _ => layer.update(cx, |l, cx| l.close(window, cx)),
            }
            true
        }
        ("held-answer", Some(Dialog::Held(v))) if matches!(rest, "yes" | "no") => {
            // For a person who has read it.
            if rest == "yes" {
                v.update(cx, |v, _| v.arm());
            }
            layer.update(cx, |l, cx| l.decide_held(rest == "yes", window, cx));
            true
        }
        ("restart-answer", Some(Dialog::Restart(v))) if matches!(rest, "yes" | "no") => {
            match rest {
                "yes" => v.update(cx, |v, cx| v.submit(window, cx)),
                _ => layer.update(cx, |l, cx| l.close(window, cx)),
            }
            true
        }
        ("environment-confirm", Some(Dialog::Environment(v))) if rest == "yes" => {
            v.update(cx, |v, cx| v.submit(window, cx));
            true
        }
        ("newchat", Some(Dialog::NewChat(v))) => {
            let (what, arg) = rest.split_once(' ').map_or((rest, ""), |(a, b)| (a, b.trim()));
            v.update(cx, |v, cx| match what {
                "target" => {
                    let pick = cx.global::<crate::Targets>().0.iter().find(|(name, _)| name == arg).map(|(_, m)| m.clone());
                    if let Some(models) = pick {
                        v.choose_target(models, window, cx);
                    }
                }
                "start" => v.start_place(cx),
                "folder" => v.picked(arg, cx),
                "browse" => v.pick_folder(window, cx),
                "new-folder" => {
                    if let Some((browser, _)) = &v.browser {
                        browser.update(cx, |browser, cx| browser.new_folder(window, cx));
                    }
                }
                "create-folder" => {
                    if let Some((browser, _)) = &v.browser {
                        browser.update(cx, |browser, cx| browser.drive_create(arg, window, cx));
                    }
                }
                "account" => {
                    let account = arg.parse::<usize>().ok().and_then(|n| v.accounts(cx).get(n.wrapping_sub(1)).cloned());
                    if let Some(a) = account {
                        v.choose_account(a, cx);
                    }
                }
                "worktree" => {
                    v.worktree = match arg {
                        "on" => true,
                        "off" => false,
                        _ => !v.worktree,
                    };
                    cx.notify();
                }
                "tools" => {
                    v.tools = match arg {
                        "on" => true,
                        "off" => false,
                        _ => !v.tools,
                    };
                    cx.notify();
                }
                "trust" => v.tick_trust(cx),
                "model" | "effort" | "perm" | "approval" | "reviewer" | "sandbox" => v.pick(what, (!arg.is_empty()).then_some(arg), cx),
                "network" => v.pick_network(arg != "off", cx),
                "menu" => {
                    v.menu = ["target", "model", "perm", "sandbox", "approval", "reviewer"].into_iter().find(|m| *m == arg);
                    if let Some(menu) = v.menu {
                        v.scroll_to_part(new_chat::spot_of(menu));
                    }
                    cx.notify();
                }
                "create" => v.create(window, cx),
                _ => log::warn!("drive: newchat {what}: not understood"),
            });
            true
        }
        ("deletechat", Some(Dialog::Delete(v))) => {
            if rest == "yes" {
                layer.update(cx, |l, cx| l.confirm(window, cx));
            } else {
                v.update(cx, |v, cx| {
                    match rest {
                        "helpers" => v.choices.with_helpers = !v.choices.with_helpers,
                        "stop" => v.choices.stop_working = !v.choices.stop_working,
                        _ => log::warn!("drive: deletechat {rest}: not understood"),
                    }
                    cx.notify();
                });
            }
            true
        }
        ("helpers", Some(Dialog::Helpers(v))) => {
            let (what, id) = rest.split_once(' ').map_or((rest, ""), |(a, b)| (a, b.trim()));
            v.update(cx, |v, cx| v.drive(what, id, cx));
            true
        }
        _ => false,
    }
}

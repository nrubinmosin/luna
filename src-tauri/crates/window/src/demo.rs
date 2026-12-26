//! A host made of fixtures, for the tests and the screenshot harness
//! (src/bin/shots.rs): it answers from a table, keeps every call and send it
//! got, and its mailbox is the test's or the scene's to fill. Compiled only
//! for those two, never into the app.

use crate::dto::{Core, CoreState, LinkState, ThemePref};
use crate::host::{Answer, Host, Inbox, Mailbox, OutputSink, cmd, mailbox};
use crate::identity::{EnvironmentId, Qualified, Target};
use crate::term::SessionSpec;
use crate::term::paste::Provider;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

fn work_target() -> Target {
    Target::Docker(EnvironmentId::try_from("0123456789abcdef0123456789abcdef".to_owned()).unwrap())
}

type Responder = Arc<dyn Fn(&Value) -> Value + Send + Sync>;

#[derive(Default)]
pub struct FakeHost {
    #[cfg(test)]
    pub(crate) attachment_checks: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    pub(crate) coordinator: Mutex<Option<(String, u64)>>,
    pub(crate) target: Mutex<Target>,
    session_paths: Mutex<crate::SessionPaths>,
    revision: Mutex<Option<u64>>,
    answers: Mutex<HashMap<String, Value>>,
    failures: Mutex<HashMap<String, String>>,
    calls: Mutex<Vec<(String, Value)>>,
    sends: Mutex<Vec<(String, Value)>>,
    outputs: Mutex<HashMap<String, Arc<dyn OutputSink>>>,
    #[cfg(feature = "shots")]
    pub(crate) guest: std::sync::OnceLock<Arc<FakeHost>>,
    /// What a session prints as its next input reaches it (`echo_next`).
    #[cfg(feature = "shots")]
    echoes: Mutex<HashMap<String, String>>,
    /// Sends of a command it refuses yet, by name (`refuse`).
    refusals: Mutex<HashMap<String, usize>>,
    /// Answers worked out from a call's arguments (`respond`), asked before
    /// the fixed ones.
    responders: Mutex<HashMap<String, Responder>>,
    /// Calls of a command left unanswered until the test answers them
    /// (`defer`, `resolve`), by name, oldest first.
    deferred: Mutex<HashMap<String, Vec<futures::channel::oneshot::Sender<Result<Value, String>>>>>,
    /// Its desktop (desktop.rs `FakeDesktop`).
    pub desktop: crate::desktop::FakeDesktop,
}

impl FakeHost {
    pub fn new() -> Arc<FakeHost> {
        let host = Arc::new(FakeHost::default());
        host.answer(crate::panels::cmd::LIBRARY_INBOX, json!([]));
        host.answer(crate::panels::cmd::LIBRARY_PENDING, json!({"pending":0}));
        host.answer(crate::panels::cmd::LIBRARY_HOOKS, json!({ "hooks": [], "problem": null }));
        host
    }

    pub fn session_paths_as(&self, paths: crate::SessionPaths) {
        *self.session_paths.lock().unwrap() = paths;
    }

    #[cfg(test)]
    pub fn reconnect(&self, revision: u64) {
        *self.revision.lock().unwrap() = Some(revision);
    }

    #[cfg(test)]
    pub fn disconnect(&self) {
        *self.revision.lock().unwrap() = None;
    }

    /// What `cmd` answers from now on; null when nothing was set.
    pub fn answer(&self, cmd: &str, value: Value) {
        self.answers.lock().unwrap().insert(cmd.to_owned(), value);
    }

    /// What `cmd` answers now.
    #[cfg(test)]
    pub fn answers_of(&self, cmd: &str) -> Value {
        self.answers.lock().unwrap()[cmd].clone()
    }

    /// What `cmd` answers from now on, worked out from the arguments of each
    /// call.
    pub fn respond(&self, cmd: &str, f: impl Fn(&Value) -> Value + Send + Sync + 'static) {
        self.responders.lock().unwrap().insert(cmd.to_owned(), Arc::new(f));
    }

    /// `cmd` fails with `why` from now on; None answers it again.
    pub fn fail(&self, cmd: &str, why: Option<&str>) {
        let mut failures = self.failures.lock().unwrap();
        match why {
            Some(why) => failures.insert(cmd.to_owned(), why.to_owned()),
            None => failures.remove(cmd),
        };
    }

    /// Every call so far, in order.
    pub fn calls(&self) -> Vec<(String, Value)> {
        self.calls.lock().unwrap().clone()
    }

    /// The calls of `cmd` so far, their arguments.
    pub fn calls_of(&self, cmd: &str) -> Vec<Value> {
        self.calls().into_iter().filter(|(c, _)| c == cmd).map(|(_, a)| a).collect()
    }

    pub fn sends(&self) -> Vec<(String, Value)> {
        self.sends.lock().unwrap().clone()
    }

    /// The sends of `cmd` so far, their arguments.
    pub fn sends_of(&self, cmd: &str) -> Vec<Value> {
        self.sends().into_iter().filter(|(c, _)| c == cmd).map(|(_, a)| a).collect()
    }

    /// Refuses the next `times` sends of `cmd`, as a host whose line to the
    /// core is full for a moment; none of them is kept.
    pub fn refuse(&self, cmd: &str, times: usize) {
        self.refusals.lock().unwrap().insert(cmd.to_owned(), times);
    }

    /// Leaves the calls of `cmd` from now on unanswered until `resolve`.
    pub fn defer(&self, cmd: &str) {
        self.deferred.lock().unwrap().insert(cmd.to_owned(), Vec::new());
    }

    /// Answers the oldest call of `cmd` still unanswered: false when there
    /// is none, or its caller has stopped waiting.
    pub fn resolve(&self, cmd: &str, answer: Result<Value, String>) -> bool {
        let waiting = self.deferred.lock().unwrap().get_mut(cmd).filter(|w| !w.is_empty()).map(|w| w.remove(0));
        waiting.is_some_and(|tx| tx.send(answer).is_ok())
    }

    /// Answers the newest call of `cmd` still unanswered, ahead of older
    /// ones: false when there is none, or its caller has stopped waiting.
    pub fn resolve_newest(&self, cmd: &str, answer: Result<Value, String>) -> bool {
        let waiting = self.deferred.lock().unwrap().get_mut(cmd).and_then(Vec::pop);
        waiting.is_some_and(|tx| tx.send(answer).is_ok())
    }

    /// Output for `session`, as a host's reader hands it over: false when no
    /// sink is routed or it is gone.
    pub fn output(&self, session: &str, data: &[u8]) -> bool {
        self.output_at(session, data, None)
    }

    /// Whether a sink is routed for `session`.
    #[cfg(test)]
    pub(crate) fn routed(&self, session: &str) -> bool {
        self.outputs.lock().unwrap().contains_key(session)
    }

    /// `session` prints `text` as its next input reaches it.
    #[cfg(feature = "shots")]
    pub fn echo_next(&self, session: &str, text: String) {
        self.echoes.lock().unwrap().insert(session.to_owned(), text);
    }

    /// `output`, as a core that numbers its output sends it: the text starts
    /// at `offset`.
    pub fn output_at(&self, session: &str, data: &[u8], offset: Option<u64>) -> bool {
        let sink = self.outputs.lock().unwrap().get(session).cloned();
        sink.is_some_and(|s| s.bytes_at(data, offset, self.binding().revision))
    }
}

impl Host for FakeHost {
    #[cfg(test)]
    fn attachment_current(&self) -> bool {
        self.attachment_checks.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        true
    }

    fn binding(&self) -> crate::identity::Binding {
        crate::identity::Binding {
            #[cfg(test)]
            coordinator: self.coordinator.lock().unwrap().clone(),
            target: self.target.lock().unwrap().clone(),
            revision: *self.revision.lock().unwrap(),
            ..Default::default()
        }
    }

    fn call_bound(&self, binding: &crate::identity::Binding, cmd: &str, args: Value) -> Answer {
        if self.binding() != *binding {
            return Box::pin(async { Err(crate::host::Attachment::CHANGED.into()) });
        }
        self.call(cmd, args)
    }

    fn send_bound(&self, binding: &crate::identity::Binding, cmd: &str, args: Value) -> Result<(), String> {
        if self.binding() != *binding {
            return Err(crate::host::Attachment::CHANGED.into());
        }
        self.send(cmd, args)
    }
    fn offers_environments(&self) -> bool {
        self.answers.lock().unwrap().contains_key(crate::panels::cmd::ENVIRONMENT_LIST)
    }

    fn session_paths(&self) -> crate::SessionPaths {
        *self.session_paths.lock().unwrap()
    }
    fn read_text_file(self: Arc<Self>, path: String) -> Answer<crate::FileRead> {
        let read = if self.session_paths().is_guest() { cmd::READ_GUEST_TEXT_FILE } else { cmd::READ_TEXT_FILE };
        let answer = self.call(read, json!({ "path": path }));
        Box::pin(async move {
            let contents = answer.await?;
            let modified = contents
                .get("modified")
                .is_some()
                .then(|| Box::new(move || self.call("test_file_modified", Value::Null)) as Box<dyn Fn() -> Answer + Send + Sync>);
            Ok(crate::FileRead { contents, modified })
        })
    }

    fn call(&self, cmd: &str, args: Value) -> Answer {
        self.calls.lock().unwrap().push((cmd.to_owned(), args.clone()));
        if let Some(why) = self.failures.lock().unwrap().get(cmd).cloned() {
            return Box::pin(async move { Err(why) });
        }
        if let Some(waiting) = self.deferred.lock().unwrap().get_mut(cmd) {
            let (tx, rx) = futures::channel::oneshot::channel();
            waiting.push(tx);
            return Box::pin(async move { rx.await.unwrap_or_else(|_| Err("no answer".into())) });
        }
        let responder = self.responders.lock().unwrap().get(cmd).cloned();
        let mut answer = match responder {
            Some(f) => f(&args),
            None => self.answers.lock().unwrap().get(cmd).cloned().unwrap_or(Value::Null),
        };
        if cmd == cmd::FLUSH_WINDOW_STATE && answer.is_null() {
            // As the real host: it wrote every state it was sent.
            let seq = self.sends_of(cmd::SAVE_WINDOW_STATE).iter().filter_map(|a| a["seq"].as_u64()).max().unwrap_or(0);
            answer = json!({ "seq": seq });
        }
        Box::pin(async move { Ok(answer) })
    }

    fn send(&self, cmd: &str, args: Value) -> Result<(), String> {
        if let Some(left) = self.refusals.lock().unwrap().get_mut(cmd).filter(|n| **n > 0) {
            *left -= 1;
            return Err(format!("{cmd} refused"));
        }
        self.sends.lock().unwrap().push((cmd.to_owned(), args.clone()));
        #[cfg(feature = "shots")]
        if cmd == cmd::WRITE_SESSION
            && let Some(id) = args["id"].as_str()
            && let Some(text) = self.echoes.lock().unwrap().remove(id)
        {
            self.output(id, text.as_bytes());
        }
        Ok(())
    }

    fn route_output(&self, session: &str, sink: Arc<dyn OutputSink>) {
        self.outputs.lock().unwrap().insert(session.to_owned(), sink);
    }

    fn unroute_output(&self, session: &str, sink: &Arc<dyn OutputSink>) {
        let mut outputs = self.outputs.lock().unwrap();
        if outputs.get(session).is_some_and(|s| Arc::ptr_eq(s, sink)) {
            outputs.remove(session);
        }
    }
}

/// `cmd::SETTINGS_UNREAD`'s answer over a file cut short.
pub(crate) fn settings_unread() -> Value {
    let path = r"C:\Luna\settings.json";
    json!({ "path": path, "why": format!("{path}: EOF while parsing a string at line 6 column 17"), "gone": false })
}

/// The same with the file moved away since.
pub(crate) fn settings_gone() -> Value {
    json!({ "path": r"C:\Luna\settings.json", "why": "it could not be read, and now it is gone", "gone": true })
}

/// A screenshot's state of things: what the fake host answers, and what it
/// tells the window after.
/// Something done to the window's views by a scene (`Scene::window_act`).
pub type WindowAct = fn(&mut crate::root::LunaWindow, &mut gpui::Window, &mut gpui::Context<crate::root::LunaWindow>);

pub struct Scene {
    /// The file's name, without the theme or the extension.
    pub name: &'static str,
    pub theme: ThemePref,
    /// The core's state as the window first asks for it.
    pub core: CoreState,
    /// Told after that, in order, each newer than the first answer, which
    /// they come before and so drop (models.rs `CoreLink::take`): a core being
    /// replaced is told `up`, then `starting`.
    pub then: Vec<CoreState>,
    /// A terminal on the board, and what it shows.
    pub terminal: Option<TermDemo>,
    /// The host's `window_state` answer: what it kept of the window, or
    /// what the import found.
    pub kept: Value,
    /// A pane's menu open.
    pub menu: Option<crate::board::MenuAt>,
    /// A chat's row clicked once the window is up (the peek is not kept).
    pub click: Option<&'static str>,
    /// What the host answers beyond the defaults, by command.
    pub answers: Vec<(&'static str, Value)>,
    /// Commands the host answers with an error.
    pub failures: Vec<(&'static str, &'static str)>,
    /// Events told to the window once it is up, in order.
    pub events: Vec<(&'static str, Value)>,
    /// Something done to the status bar's model once the window is up.
    pub act: Option<crate::status::Act>,
    /// Something done to the window's own views once it is up: a menu of the
    /// title bar opened, a row's name being edited.
    pub window_act: Option<WindowAct>,
    /// Then the driver's lines, one after another (panels/mod.rs `drive`):
    /// the panel opened and what is done in it.
    pub drive: Vec<&'static str>,
    /// What a session prints once the driver's lines are done: its target, id and
    /// the text (the sign-in terminal's CLI).
    pub output: Option<(Qualified<&'static str>, String)>,
}

/// What a scene's terminal shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TermDemo {
    /// Truecolor, the 256 colors, the 16, every attribute, wide characters.
    Colors,
    /// Box drawing and block elements, as the CLIs draw their frames.
    Boxes,
    /// A session's text with a selection over it.
    Selection,
    /// An IME composition at the cursor.
    Ime,
    /// A session that exited.
    Exited,
    /// A Codex sandbox the environment cannot provide, with the way on.
    SandboxRefused,
    /// The core being found: the pane waits and says so.
    Waiting,
    AttachmentProgress,
    AttachmentError,
    AttachmentFolder,
}

impl Scene {
    /// The host, and the inbox it feeds.
    pub fn host(&self) -> (Arc<FakeHost>, Mailbox, Inbox) {
        let host = FakeHost::new();
        crate::panels::demo::answer_all(&host);
        if matches!(
            self.name,
            "environments"
                | "environments-no-folders"
                | "environments-name"
                | "environments-more"
                | "environments-making"
                | "environments-updating"
                | "environments-remove"
                | "environments-stop"
                | "environments-update"
                | "environments-stopping"
                | "environments-refused"
        ) {
            host.answer(
                crate::panels::cmd::ENVIRONMENT_LIST,
                json!({
                    "revision": 0, "available": true, "canCreate": true,
                    "environments": [{
                        "id":"0123456789abcdef0123456789abcdef","name":"work","containerId":"a".repeat(64),"volume":"work-luna","fingerprint":"shown","status":"Running","removable":true,
                        "settingsDelivery": (self.name == "environments").then_some("Settings pending · Library applied"),
                        "networkJoins": (self.name == "environments").then_some([json!({"id":"d".repeat(64),"name":"dev-dependencies"})]),
                        "hostRead": match self.name {
                            "environments" => Some(vec![r"E:\Projects\Work"]),
                            "environments-no-folders" => Some(Vec::new()),
                            _ => None,
                        },
                        "digest":format!("sha256:{}", "a".repeat(64)), "offeredDigest":format!("sha256:{}", "b".repeat(64))
                    }],
                }),
            );
        }
        if self.name == "environments-making" {
            host.answer(
                crate::panels::cmd::ENVIRONMENT_WORK,
                json!([{"serial":1,"id":null,"name":"research","phase":"pullingImage","result":null}]),
            );
        }
        if self.name == "environments-updating" {
            host.answer(
                crate::panels::cmd::ENVIRONMENT_WORK,
                json!([{"serial":1,"id":"0123456789abcdef0123456789abcdef","name":"work","phase":"replacing","result":null}]),
            );
        }
        if matches!(self.name, "settings-trust" | "settings-trust-browser" | "settings-updates-environments" | "settings-back-stopped") {
            host.answer(
                crate::panels::cmd::ENVIRONMENT_LIST,
                json!({
                    "revision":0,"available":true,"canCreate":true,"environments":[
                        {"id":"0123456789abcdef0123456789abcdef","name":"work","status":"Running","containerId":"a".repeat(64),"volume":"work-luna","fingerprint":"shown"},
                        {"id":"b".repeat(32),"name":"staging","status":"Stopped","volume":"staging-luna","fingerprint":"stopped"}
                    ]
                }),
            );
        }
        if self.name == "environments-old-core" {
            // Offered, and nothing answers until the core is restarted.
            host.answer(crate::panels::cmd::ENVIRONMENT_LIST, Value::Null);
            host.defer(crate::panels::cmd::ENVIRONMENT_LIST);
        }
        if self.name == "environments-stopping" {
            host.defer(crate::panels::cmd::ENVIRONMENT_STOP);
        }
        if matches!(self.name, "environments-older" | "environments-remove-older") {
            host.answer(crate::panels::cmd::ENVIRONMENT_LIST,json!({
                "revision":0,"available":true,"canCreate":true,"environments":[
                    {"id":"a".repeat(32),"name":"work","status":"Older environment layout","provisioning":"legacyLayout","recreate":true,"volume":"work-luna","fingerprint":"shown","removable":true},
                    {"id":"b".repeat(32),"name":"docs","status":"Older environment layout","provisioning":"legacyLayout","recreate":true,"volume":"docs-luna","fingerprint":"old","removable":true}
                ]
            }));
        }
        if matches!(
            self.name,
            "environments-trouble"
                | "environments-half-made"
                | "environments-broke-off"
                | "environments-forget"
                | "environments-other-engine"
        ) {
            host.answer(
                crate::panels::cmd::ENVIRONMENT_LIST,
                json!({
                    "revision": 0, "available": true, "canCreate": true,
                    "updateError":"The environment image signature is invalid.",
                    "environments":[
                        {"id":"ready","name":"work","volume":"work-luna","fingerprint":"shown","status":"Stopped","removable":true},
                        {"id":"retry","name":"sandbox","status":"Needs recovery","fingerprint":"partial","volume":"sandbox-luna","removable":true,"provisioning":"retryCreation"},
                        {
                            "id":"half","name":"parser","containerId":"half","status":"Stopped","fingerprint":"half","volume":"parser-luna",
                            "recovery":{"nonce":"n","candidateDigest":format!("sha256:{}", "c".repeat(64))},
                        },
                        {"id":"gone","name":"detached","containerId":"gone","status":"Needs recovery","fingerprint":"gone","volume":"detached-luna","removable":true},
                        {"id":"wrong","name":"replaced","status":"Needs recovery","fingerprint":"wrong","volume":"replaced-luna","provisioning":"replacedVolume"},
                        {
                            "id":"other","name":"previous","containerId":"recorded","status":"Different Docker engine",
                            "fingerprint":"other","volume":"previous-luna",
                            "forgetResources":["container previous-luna (recorded)","volume previous-luna","volume previous-projects"],
                        },
                        {
                            "id":"receipt","name":"archive","status":"Cleanup blocked by a receipt or resource mismatch",
                            "fingerprint":"lost","volume":"archive-luna","provisioning":"legacyLayout","recreate":true,
                            "forgetResources":["container archive-luna","volume archive-luna","volume archive-projects"],
                        },
                    ],
                }),
            );
        }
        if matches!(self.name, "environments-none" | "environments-docker") {
            let down = self.name == "environments-docker";
            let row = |id: &str, name: &str| json!({"id":id.repeat(32),"name":name,"status":"Engine unavailable","containerId":id.repeat(64),"volume":format!("{name}-luna"),"fingerprint":"shown"});
            host.answer(
                crate::panels::cmd::ENVIRONMENT_LIST,
                json!({
                    "revision":0,"available":!down,"canCreate":!down,
                    "statusError":down.then_some("Docker Desktop is unavailable. Start it and retry."),
                    "environments":if down { vec![row("a", "research"), row("b", "staging")] } else { Vec::new() },
                }),
            );
        }
        if self.name.starts_with("accounts-paste-") {
            crate::panels::demo::account_paste(&host, false);
        }
        if self.name.starts_with("accounts-editor-") {
            crate::panels::demo::account_editor(&host, self.name);
        }
        crate::dialogs::demo::answer_all(&host);
        if self.name.starts_with("dialog-new-chat-guest-folder") {
            host.session_paths_as(crate::SessionPaths::GuestLinux(1));
            host.answer(
                cmd::FOLDER_CHILDREN,
                json!({
                    "path": "/home/agent/projects", "parent": "/home/agent", "entries": ["Project", "project"], "next": null, "id": "projects"
                }),
            );
        }
        if self.name == "dialog-new-chat-codex-environment" {
            host.session_paths_as(crate::SessionPaths::GuestLinux(1));
            let mut defaults = crate::dialogs::demo::codex_defaults();
            defaults["ownSandbox"] = json!("sandboxed");
            host.answer(crate::dialogs::cmd::CODEX_DEFAULTS, defaults);
        }
        crate::viewer::demo::answer(&host, self.name);
        if matches!(self.name, "viewer-editor" | "viewer-binary-editor" | "settings-window") {
            host.answer(crate::panels::cmd::WINDOW_PREFS, json!({ "editor": "code --reuse-window" }));
        }
        match self.name {
            "settings-window" => host.answer(
                crate::desktop::cmd::GSYNC_STATUS,
                json!({
                    "state": "available", "profile": "Luna", "shared": { "kind": "names", "value": ["luna.exe", "game-launcher.exe"] },
                }),
            ),
            "settings" => host.answer(crate::desktop::cmd::GSYNC_STATUS, json!({ "state": "off" })),
            "settings-helpers" => host.answer(
                crate::panels::cmd::HELPER_SETTINGS,
                json!({ "maxHelpers": 12, "min": 1, "max": 64, "delegateAutoCompactTokens": 400_000, "agentSettings": true }),
            ),
            "settings-pc" => {
                host.answer(crate::panels::cmd::GET_ACCOUNTS_ROOT, json!({ "path": "D:\\accounts", "isDefault": false }));
            }
            "settings-updates" => crate::panels::demo::troubled_clis(&host),
            "settings-unread-page" => host.answer(cmd::SETTINGS_UNREAD, settings_unread()),
            "dialog-settings-defaults" => host.answer(cmd::SETTINGS_UNREAD, settings_gone()),
            "settings-unread-once" => {
                for c in [crate::panels::cmd::HELPER_SETTINGS, crate::panels::cmd::AGENT_BLOCKED_ACCOUNTS] {
                    host.fail(c, Some("The core did not answer in time."));
                }
            }
            _ => {}
        }
        if let Some((state, _)) = crate::state::WindowState::read(&self.kept["saved"]) {
            host.respond(cmd::PANE_REPOSITORY, move |arg| {
                let Some(id) = arg["id"].as_str() else { return Value::Null };
                let Some(folder) = state.folder_of(id) else { return Value::Null };
                let worktree = state.find(id).and_then(|chat| chat.worktree_path.as_deref());
                json!({
                    "name": crate::state::folder_leaf(&folder.path),
                    "path": worktree.unwrap_or(&folder.path),
                    "worktree": worktree.is_some(),
                })
            });
        }
        if self.name == "dialog-helpers-many" {
            host.answer(crate::dialogs::cmd::BACKGROUND_HELPERS, crate::dialogs::demo::many_helpers());
        }
        if self.name.starts_with("dialog-helpers-badge") {
            let parent = if self.name == "dialog-helpers-badge-bottom" { "c-old" } else { "c-parser" };
            host.answer(crate::dialogs::cmd::BACKGROUND_HELPERS, crate::dialogs::demo::badge_helpers(parent));
        }
        host.answer(cmd::CORE_STATE, serde_json::to_value(&self.core).unwrap());
        host.answer(cmd::ENSURE_CLAUDE_SESSION, attached("", 1));
        host.answer(cmd::ENSURE_CODEX_SESSION, attached("", 1));
        host.answer(cmd::WINDOW_STATE, self.kept.clone());
        host.answer(cmd::LIST_ACCOUNTS, accounts());
        if !self.drive.is_empty() {
            // The panels' scenes list the panels' accounts.
            host.answer(cmd::LIST_ACCOUNTS, crate::panels::demo::accounts());
        }
        if self.name.starts_with("dialog-new-chat-guest-folder") || self.name == "dialog-new-chat-codex-environment" {
            host.answer(cmd::LIST_ACCOUNTS, guest_chat_accounts());
        }
        crate::dialogs::demo::new_chat(&host, self.name);
        if ACCOUNT_CARDS.contains(&self.name) {
            crate::panels::demo::account_cards(&host);
        }
        host.answer(cmd::SESSIONS_META, looks());
        // The core's power rule, idle, as a core that is up says it.
        host.answer(crate::status::cmd::POWER_STATE, serde_json::to_value(crate::status::dto::PowerState::default()).unwrap());
        if self.name == "settings-not-restarted" {
            let why = "Luna is working on the environment work. Let it finish and try again.";
            let refused = CoreState { revision: 1, ..link(LinkState::Up, Some(core()), Some(why)) };
            host.answer(cmd::CORE_STATE, serde_json::to_value(refused).unwrap());
        }
        if self.name == "settings-restart-armed" {
            let armed = json!({ "keepAwake": true, "holding": true, "armed": { "action": "shutdown", "quietS": 300 } });
            host.answer(crate::status::cmd::POWER_STATE, armed);
        }
        for (command, answer) in &self.answers {
            host.answer(command, answer.clone());
        }
        for (command, why) in &self.failures {
            host.fail(command, Some(why));
        }
        let (mailbox, inbox) = mailbox();
        let accounts_demo = matches!(
            self.name,
            "accounts-targets"
                | "accounts-guest"
                | "accounts-stopped"
                | "accounts-closed"
                | "accounts-add"
                | "accounts-add-elsewhere"
                | "accounts-rules"
                | "accounts-device"
                | "accounts-paste-sources"
                | "accounts-paste-review"
                | "accounts-paste-confirmation"
        );
        let library_demo = self.name.starts_with("library");
        if accounts_demo
            || library_demo
            || new_chat_places(self.name)
            || matches!(
                self.name,
                "chats-targets"
                    | "chats-targets-three"
                    | "dialog-new-chat-environment-one-folder"
                    | "dialog-new-chat-environment-no-folders"
                    | "chats-targets-notices"
                    | "chats-targets-empty"
                    | "environments"
                    | "environments-no-folders"
                    | "environments-name"
                    | "environments-more"
                    | "environments-remove"
                    | "environments-stop"
                    | "environments-update"
                    | "environments-stopping"
                    | "environments-refused"
                    | "settings-trust"
                    | "settings-trust-browser"
                    | "settings-updates-environments"
                    | "settings-back-stopped"
            )
        {
            let guest = FakeHost::new();
            guest.session_paths_as(crate::SessionPaths::GuestLinux(1));
            *guest.target.lock().unwrap() = work_target();
            guest.answer(cmd::CORE_STATE, json!({"state":"up","core":core(),"revision":1}));
            if self.name == "environments-refused" {
                let why = "Luna in the environment refused this window: it runs as administrator. Its sessions were left running.";
                guest.answer(cmd::CORE_STATE, json!({"state":"down","core":core(),"error":why,"revision":1}));
            }
            let mut catalog = guest_catalog(1);
            let parser = catalog.find_mut("c-parser").unwrap();
            parser.worktree_path = None;
            parser.worktree = false;
            parser.provider = Provider::Codex;
            parser.account = "personal".into();
            if self.name == "chats-targets-empty" {
                catalog = Default::default();
            }
            if self.name.starts_with("dialog-new-chat-environment-") {
                crate::dialogs::demo::answer_all(&guest);
                catalog = Default::default();
                if self.name == "dialog-new-chat-environment-one-folder" {
                    catalog.folders.push(crate::state::Folder {
                        id: "f-project".into(),
                        path: "/home/agent/projects/Studio/Shop/shop-app".into(),
                        open: true,
                        chats: Vec::new(),
                        picked: true,
                        start: None,
                    });
                }
            }
            if accounts_demo
                || crate::library::demo::has_stopped(self.name)
                || new_chat_places(self.name)
                || self.name == "chats-targets-three"
            {
                crate::dialogs::demo::answer_all(&guest);
                catalog.new_chat.last_folder = Some("/home/agent/projects/parser".into());
                compact_catalog(&mut catalog);
                let stopped = FakeHost::new();
                stopped.session_paths_as(crate::SessionPaths::GuestLinux(2));
                *stopped.target.lock().unwrap() = Target::Docker(EnvironmentId::try_from("b".repeat(32)).unwrap());
                let state = if self.name == "dialog-new-chat-place-down" { "down" } else { "stopped" };
                stopped.answer(cmd::CORE_STATE, json!({"state":state,"revision":1}));
                if matches!(self.name, "dialog-new-chat-starting" | "dialog-new-chat-start-failed") {
                    host.answer(crate::panels::cmd::ENVIRONMENT_LIST, json!({
                        "revision":7,"available":true,"canCreate":true,
                        "environments":[{"id":"b".repeat(32),"name":"staging","fingerprint":"fp","status":"Stopped","containerId":"container"}]
                    }));
                    if self.name == "dialog-new-chat-start-failed" {
                        host.fail(crate::panels::cmd::ENVIRONMENT_START, Some("The Docker engine is not running."));
                    } else {
                        host.defer(crate::panels::cmd::ENVIRONMENT_START);
                    }
                }
                if self.name == "dialog-new-chat-places" {
                    for ((id, name), at) in [("c", "docs"), ("d", "research"), ("e", "sandbox")].into_iter().zip(3_u64..) {
                        let more = FakeHost::new();
                        more.session_paths_as(crate::SessionPaths::GuestLinux(at));
                        *more.target.lock().unwrap() = Target::Docker(EnvironmentId::try_from(id.repeat(32)).unwrap());
                        more.answer(cmd::CORE_STATE, json!({"state":"stopped","revision":1}));
                        more.answer(cmd::WINDOW_STATE, kept(&Default::default()));
                        mailbox.attachment(at as usize, name.into(), more);
                    }
                }
                let mut saved = catalog.clone();
                saved.clear_board(0);
                saved.folders[0].path = "/home/agent/projects/site".into();
                saved.find_mut("c-parser").unwrap().name = "Site layout".into();
                stopped.answer(cmd::WINDOW_STATE, kept(&saved));
                // Attach out of order. The registry puts work first.
                let name = if library_demo { crate::library::demo::STOPPED } else { "staging" };
                mailbox.attachment(2, name.into(), stopped);
            }
            let saved = if self.name == "chats-targets-notices" {
                json!({"readError":"Access denied reading /home/agent/.luna/window-state.json."})
            } else {
                kept(&catalog)
            };
            guest.answer(cmd::WINDOW_STATE, saved);
            if accounts_demo {
                crate::panels::demo::answer_all(&guest);
                if self.name.starts_with("accounts-paste-") {
                    crate::panels::demo::account_paste(&guest, true);
                }
                guest.answer(crate::panels::cmd::GET_ACCOUNTS_ROOT, json!({"path":"/home/agent/.luna/accounts","isDefault":true}));
                guest.answer(
                    cmd::LIST_ACCOUNTS,
                    json!([
                        {"provider":"claude","name":"work","path":"/home/agent/.luna/accounts/anthropic/work"},
                        {"provider":"codex","name":"main","path":"/home/agent/.luna/accounts/openai/main"}
                    ]),
                );
                if self.name == "accounts-rules" {
                    guest.answer(
                        cmd::LIST_ACCOUNTS,
                        json!([{"provider":"claude","name":"office","path":"/home/agent/.luna/accounts/anthropic/office"}]),
                    );
                }
                guest.answer(crate::panels::cmd::CODEX_LIMITS, json!({"signedIn":false}));
                guest.answer(crate::panels::cmd::CODEX_TRUSTED_ROOTS, json!(["/home/agent/projects"]));
                guest.answer(
                    crate::panels::cmd::CLAUDE_TRUSTED_FOLDERS,
                    json!([{ "folder": "/home/agent/projects/shop-app", "without": "asks" }]),
                );
            } else {
                guest.answer(cmd::LIST_ACCOUNTS, guest_chat_accounts());
            }
            let clis = matches!(self.name, "settings-updates-environments" | "settings-back-stopped");
            if clis || matches!(self.name, "accounts-targets" | "accounts-stopped" | "accounts-add-elsewhere") {
                let stopped = FakeHost::new();
                stopped.session_paths_as(crate::SessionPaths::GuestLinux(2));
                *stopped.target.lock().unwrap() = Target::Docker(EnvironmentId::try_from("b".repeat(32)).unwrap());
                stopped.answer(cmd::CORE_STATE, json!({"state":"stopped","revision":1}));
                stopped.answer(cmd::WINDOW_STATE, kept(&Default::default()));
                mailbox.attachment(2, "staging".into(), stopped);
            }
            if self.name.starts_with("environments") || clis {
                crate::panels::demo::clis(&guest);
                guest.answer(crate::panels::cmd::CODEX_TRUSTED_ROOTS, json!(["/home/agent/projects"]));
            }
            if matches!(self.name, "settings-trust" | "settings-trust-browser") {
                guest.answer(crate::panels::cmd::CODEX_TRUSTED_ROOTS, json!(["/home/agent/projects"]));
                guest.answer(crate::panels::cmd::TRUST_CODEX_HOOKS, json!(true));
                guest.answer(
                    cmd::FOLDER_CHILDREN,
                    json!({
                        "path":"/home/agent/projects","parent":"/home/agent","entries":["parser"],"next":null,"id":"projects"
                    }),
                );
            }
            if library_demo {
                crate::library::demo::answer(&host, &guest, self.name);
            }
            let mut observed = looks();
            observed[0]["meta"]["cwd"] = json!("/home/agent/projects/parser");
            guest.answer(cmd::SESSIONS_META, observed);
            guest.answer(cmd::ENSURE_CODEX_SESSION, attached("", 1));
            #[cfg(feature = "shots")]
            let _ = host.guest.set(guest.clone());
            let name = if library_demo { crate::library::demo::ENV } else { "work" };
            mailbox.attachment(1, name.into(), guest);
        }
        (host, mailbox, inbox)
    }

    /// Tells the models the scene's core states, one by one: through the
    /// inbox, the state events would come down to the last (`event::LATEST`).
    pub(crate) fn tell(&self, models: &crate::models::Models, cx: &mut gpui::App) {
        for link in &self.then {
            crate::models::on_event(models, crate::event::CORE_STATE, serde_json::to_value(link).unwrap(), cx);
        }
    }

    /// Then the scene's other events, once the window is up: told before the
    /// core's `up` was taken, a power state would be dropped, and the status
    /// bar's own first `cli_status` answers would replace a CLI's.
    pub(crate) fn tell_events(&self, models: &crate::models::Models, cx: &mut gpui::App) {
        for (name, payload) in &self.events {
            crate::models::on_event(models, name, payload.clone(), cx);
        }
    }
}

/// What a session's start answers: its backlog and its spawn's number.
pub fn attached(backlog: &str, generation: u64) -> Value {
    json!({ "backlog": backlog, "generation": generation })
}

/// The demo terminal's chat, a Claude Code one, and its session.
pub const DEMO_CHAT: &str = "demo-1";

/// `attached` from a core that numbers its output: the text offset the
/// backlog ends at, and the modes as of there.
pub fn attached_at(backlog: &str, generation: u64, end: u64, modes: &str) -> Value {
    json!({ "backlog": backlog, "generation": generation, "backlogEnd": end, "modes": modes })
}

/// The demo chat's session.
pub fn session() -> SessionSpec {
    SessionSpec { id: DEMO_CHAT.into(), provider: Provider::Claude, start: cmd::ENSURE_CLAUDE_SESSION, args: json!({ "id": DEMO_CHAT }) }
}

/// The demo's accounts, one of each CLI, as `list_accounts` answers.
pub fn accounts() -> Value {
    json!([
        { "provider": "claude", "name": "work", "path": "C:\\accounts\\anthropic\\work" },
        { "provider": "codex", "name": "personal", "path": "C:\\accounts\\openai\\personal" },
    ])
}

/// The scenes of Accounts with four accounts, each in its own state.
const ACCOUNT_CARDS: &[&str] = &[
    "accounts",
    "accounts-page",
    "accounts-codex",
    "accounts-refused",
    "accounts-more",
    "accounts-folder",
    "accounts-shared",
    "accounts-copy-ask",
    "accounts-parent",
];

fn guest_chat_accounts() -> Value {
    json!([
        { "provider": "claude", "name": "work", "path": "/home/agent/.luna/accounts/anthropic/work" },
        { "provider": "codex", "name": "personal", "path": "/home/agent/.luna/accounts/openai/personal" },
    ])
}

/// The scenes of New chat with a second environment beside the first.
fn new_chat_places(scene: &str) -> bool {
    matches!(
        scene,
        "dialog-new-chat-targets"
            | "dialog-new-chat-places"
            | "dialog-new-chat-stopped"
            | "dialog-new-chat-starting"
            | "dialog-new-chat-start-failed"
            | "dialog-new-chat-place-down"
    )
}

fn guest_catalog(layout: usize) -> crate::state::WindowState {
    let mut catalog = chats_state(layout, true);
    for folder in &mut catalog.folders {
        folder.path = format!("/home/agent/projects/{}", crate::state::folder_leaf(&folder.path));
    }
    catalog
}

/// What `sessions_meta` answers for the fixture's chats: one waiting with a
/// draft and its tokens to auto-compaction known, one working with messages
/// held, one in the background, the rest not running.
pub fn looks() -> Value {
    let meta = |status: &str, context: f64, draft: bool, held: u64, title: &str| json!({ "status": status, "context": context, "draft": draft, "held": held, "title": title, "titleRenamed": false });
    let mut parser = meta("waiting", 0.64, true, 0, "Parser fix");
    parser["contextAutoCompact"] = true.into();
    parser["contextToCompact"] = 347_400.into();
    json!([
        { "id": "c-parser", "meta": parser },
        { "id": "c-codex", "meta": meta("busy", 0.31, false, 2, "Lexer tests") },
        { "id": "c-notes", "meta": meta("background", 0.12, false, 0, "Notes") },
        { "id": "c-site", "meta": meta("busy", 0.48, false, 0, "Landing page") },
        { "id": DEMO_CHAT, "meta": meta("busy", 0.05, false, 0, "What the parser thread does") },
    ])
}

/// The same chats, three of them with something to ask: one at work, one with
/// its turn over, one with a helper at work.
fn asking_looks() -> Value {
    let mut looks = looks();
    for (i, status, count, goes_on) in [(0, "busy", 1, true), (1, "idle", 2, false), (2, "background", 1, true)] {
        looks[i]["meta"]["status"] = status.into();
        looks[i]["meta"]["held"] = 0.into();
        looks[i]["meta"]["draft"] = false.into();
        looks[i]["meta"]["question"] =
            json!({ "count": count, "waits": !goes_on, "goesOn": goes_on, "key": format!("k{i}"), "tell": format!("k{i}") });
    }
    looks
}

/// The window's state from the synthetic 0.19 store, on board I in
/// `layout`, its panes filled in tile order, the sidebar pinned or not.
pub fn chats_state(layout: usize, pinned: bool) -> crate::state::WindowState {
    let (mut state, _) = crate::import::from_storage(&crate::import::fixture()).ok().flatten().expect("the fixture imports");
    if let Some(c) = state.find_mut("c-old") {
        c.board = 0;
    }
    state.board = 0;
    state.auto_tile = true;
    state.clear_board(0);
    state.set_layout(layout);
    for (i, id) in ["c-parser", "c-codex", "c-notes", "c-old"].iter().take(layout).enumerate() {
        state.put(i, *id);
    }
    state.active = Some("c-parser".into());
    state.active_pane = 0;
    state.sidebar.pinned = pinned;
    // As a later run keeps it: the host took 0.19's choices then.
    state.prefs_to_import = None;
    state
}

fn compact_native() -> crate::state::WindowState {
    let mut state = chats_state(1, true);
    compact_catalog(&mut state);
    state
}

fn compact_catalog(state: &mut crate::state::WindowState) {
    for folder in &mut state.folders {
        folder.chats.retain(|c| c.id == "c-parser");
    }
    state.tidy();
}

/// The state a terminal scene keeps: the demo chat alone, in one pane.
pub fn term_state() -> crate::state::WindowState {
    let mut state = crate::state::WindowState::default();
    let chat = crate::state::Chat {
        id: DEMO_CHAT.into(),
        name: "What the parser thread does".into(),
        name_source: Some(crate::state::NameSource::Cli),
        status: crate::state::Status::Working,
        question_told: None,
        provider: Provider::Claude,
        account: "work".into(),
        board: 0,
        worktree: false,
        worktree_path: None,
        session_id: Some("5f0c9a7e-0000-4000-8000-00000000d3e0".into()),
        tools: false,
        codex_trust: None,
        model: Some("Opus".into()),
        effort: "high".into(),
        perm: Some("Ask".into()),
        approval: None,
        reviewer: None,
        sandbox: None,
        network: false,
        read_only: false,
        agent: None,
        model_seen: None,
        adopt: None,
    };
    state.add_chat("C:\\work\\parser", chat, true, || "f-demo".into());
    state.put(0, DEMO_CHAT);
    state
}

/// A `window_state` answer holding `state`.
pub fn kept(state: &crate::state::WindowState) -> Value {
    json!({ "saved": serde_json::from_str::<Value>(&state.to_text()).expect("the state reads back") })
}

/// What Codex's login prints in the sign-in window.
pub fn login_output() -> String {
    let lines = [
        "\x1b[1mWelcome to Codex\x1b[0m",
        "",
        "  Sign in with ChatGPT to use it as part of your paid plan",
        "  or connect an API key for usage-based billing",
        "",
        "\x1b[36m> 1. Sign in with ChatGPT\x1b[0m",
        "  2. Provide your own API key",
        "",
        "  Press Enter to continue",
    ];
    lines.iter().map(|l| format!("{l}\r\n")).collect()
}

/// What the demo session prints for `demo`.
pub fn term_output(demo: TermDemo) -> String {
    const R: &str = "\x1b[0m";
    let mut s = String::new();
    match demo {
        TermDemo::Colors => {
            s += "\x1b[1mTruecolor\x1b[0m  ";
            for i in 0..48 {
                let t = i as f32 / 47.;
                let (r, g, b) = ((255. * (1. - t)) as u8, (255. * (1. - (2. * t - 1.).abs())) as u8, (255. * t) as u8);
                s += &format!("\x1b[48;2;{r};{g};{b}m ");
            }
            s += R;
            s += "\r\n\x1b[1m256 colors\x1b[0m ";
            for i in 16..232u32 {
                if (i - 16) % 36 == 0 && i > 16 {
                    s += "\r\n           ";
                }
                s += &format!("\x1b[48;5;{i}m ");
            }
            s += R;
            s += "\r\n           ";
            for i in 232..256u32 {
                s += &format!("\x1b[48;5;{i}m  ");
            }
            s += R;
            s += "\r\n\x1b[1m16 colors\x1b[0m  ";
            for i in 0..8 {
                s += &format!("\x1b[3{i}m fg{i} ");
            }
            s += "\r\n           ";
            for i in 0..8 {
                s += &format!("\x1b[9{i}m br{i} ");
            }
            s += R;
            s += "\r\n           ";
            for i in 0..8 {
                s += &format!("\x1b[4{i}m\x1b[3{}m bg{i} ", if i == 0 { 7 } else { 0 });
            }
            s += R;
            s += "\r\n\r\n\x1b[1mbold\x1b[0m \x1b[2mdim\x1b[0m \x1b[3mitalic\x1b[0m \x1b[1;3mbold italic\x1b[0m \x1b[4munderline\x1b[0m \x1b[4:2mdouble\x1b[0m ";
            s += "\x1b[4:3;58;2;255;64;64mcurly\x1b[0m \x1b[9mstrike\x1b[0m \x1b[7minverse\x1b[0m [\x1b[8mhidden\x1b[0m] \x1b[2;31mdim red\x1b[0m";
            s += "\r\n\r\nWide: 日本語のテキスト 한국어 中文字符  Emoji: ✅ 🚀 📦  Combining: e\u{301} a\u{308}"; // lang-check: allow
            s += "\r\n\x1b[38;2;217;119;87m✻\x1b[0m Thinking... \x1b[2m(esc to interrupt)\x1b[0m\r\n\r\n> ";
            s += "\r\n\x1b[1m\x1b[38;2;255;255;255mWhich option should we use?\x1b[0m";
            s += "\r\n\x1b[38;2;20;24;20mDark text\x1b[0m  \x1b[48;2;210;240;210;38;2;190;220;190mAdded line\x1b[0m";
            s += "\r\n\x1b[38;5;231mIndexed white\x1b[0m  \x1b[38;2;224;224;224mOrdinary \x1b[2mdim\x1b[0m";
            s += "\r\n\x1b[48;2;210;240;210;38;2;190;220;190m▀▄█░▒▓\x1b[0m";
        }
        TermDemo::Boxes => {
            s += "\x1b[38;2;215;119;87m╭──────────────────────────────────────────────╮\x1b[0m\r\n";
            s += "\x1b[38;2;215;119;87m│\x1b[0m \x1b[1m✻ Welcome to the demo\x1b[0m                        \x1b[38;2;215;119;87m│\x1b[0m\r\n";
            s += "\x1b[38;2;215;119;87m│\x1b[0m   /help for help, /status for your setup     \x1b[38;2;215;119;87m│\x1b[0m\r\n";
            s += "\x1b[38;2;215;119;87m╰──────────────────────────────────────────────╯\x1b[0m\r\n\r\n";
            s += "┌─┬─┐ ┏━┳━┓ ╔═╦═╗ ╭─╮ ┄┄┄ ┅┅┅ ╱╲╳\r\n";
            s += "├─┼─┤ ┣━╋━┫ ╠═╬═╣ │ │ ┆ ┇  ╌╍ ╎╏\r\n";
            s += "└─┴─┘ ┗━┻━┛ ╚═╩═╝ ╰─╯ ╒═╕ ╓─╖ ┍━┑\r\n\r\n";
            s += "Blocks: █▉▊▋▌▍▎▏ ▁▂▃▄▅▆▇█ ░▒▓ ▖▗▘▙▚▛▜▝▞▟ ▀▐▔▕\r\n";
            s += "Meter:  \x1b[32m████████████\x1b[2m░░░░░░░░\x1b[0m 60%\r\n\r\n";
            s += "\x1b[2m─────────────────────────────────────────────────\x1b[0m\r\n";
            s += "> \r\n";
            s += "\x1b[2m─────────────────────────────────────────────────\x1b[0m\r\n";
            s += "  \x1b[2m? for shortcuts\x1b[0m\x1b[14;3H";
        }
        TermDemo::Selection
        | TermDemo::Ime
        | TermDemo::Exited
        | TermDemo::SandboxRefused
        | TermDemo::Waiting
        | TermDemo::AttachmentProgress
        | TermDemo::AttachmentError
        | TermDemo::AttachmentFolder => {
            s += "\x1b[1m> \x1b[0mwhat does the parser thread do?\r\n\r\n";
            s += "\x1b[38;2;217;119;87m⏺\x1b[0m It parses the session's output into the pane's grid, off the\r\n";
            s += "  window's thread, and wakes the pane once it has: the window\r\n";
            s += "  draws only when there is something new to show.\r\n\r\n";
            s += "\x1b[2m─────────────────────────────────────────────────\x1b[0m\r\n> ";
        }
    }
    s
}

/// The demo core: this build, two sessions running.
pub fn core() -> Core {
    Core {
        pid: 4242,
        version: "0.20.0".into(),
        build: "demo".into(),
        fingerprint: "0123456789abcdef".into(),
        started: 1_763_500_000_000,
        sessions: 2,
        refused: None,
        codex_sandbox_available: None,
        environment_work: false,
    }
}

fn link(state: LinkState, core: Option<Core>, error: Option<&str>) -> CoreState {
    CoreState { state, core, error: error.map(String::from), revision: 0, ..Default::default() }
}

/// Every scene, in both themes: the title bar over an empty board, the core
/// banner in each state, a terminal in each of its looks, the board with
/// the fixture's chats (each layout, the sidebar collapsed, the peek, a
/// pane's menu and the peek's, and the notice of an import that failed),
/// and the panels.
pub fn scenes() -> Vec<Scene> {
    let up = link(LinkState::Up, Some(core()), None);
    let older = Core { version: "0.19.0".into(), build: "a1b2c3d".into(), sessions: 3, ..core() };
    let elevated = Core { sessions: 2, refused: Some("elevated".into()), ..core() };
    let busy = "Luna is working on the environment work. Let it finish and try again.";
    let mut out = Vec::new();
    for theme in [ThemePref::Light, ThemePref::Dark] {
        // The answer first, then each event a revision newer.
        let one = |name, core: CoreState, then: Vec<CoreState>| Scene {
            name,
            theme,
            core: CoreState { revision: 1, ..core },
            then: then.into_iter().zip(2..).map(|(link, revision)| CoreState { revision, ..link }).collect(),
            terminal: None,
            kept: kept(&crate::state::WindowState::default()),
            menu: None,
            click: None,
            answers: Vec::new(),
            failures: Vec::new(),
            events: Vec::new(),
            act: None,
            window_act: None,
            drive: Vec::new(),
            output: None,
        };
        let term = |name, demo: TermDemo| Scene {
            terminal: Some(demo),
            kept: kept(&term_state()),
            ..one(name, if demo == TermDemo::Waiting { link(LinkState::Starting, None, None) } else { up.clone() }, vec![])
        };
        let chats = |name, mut state: crate::state::WindowState| {
            let parser = state.find_mut("c-parser").expect("the demo has a parser chat");
            parser.worktree = true;
            parser.worktree_path = Some(r"C:\work\parser\.claude\worktrees\wt-130".into());
            Scene { kept: kept(&state), ..one(name, up.clone(), vec![]) }
        };
        let mut overflow = chats("skills-overflow", chats_state(2, true));
        overflow.answers.push((cmd::ENSURE_CODEX_SESSION, json!({ "generation": 1, "skillsUnhidden": 12 })));
        let mut questions = chats("chats-questions", chats_state(4, true));
        questions.answers.push((cmd::SESSIONS_META, asking_looks()));
        let mut questions_wide = chats("chats-questions-strip", chats_state(1, false));
        questions_wide.answers.push((cmd::SESSIONS_META, asking_looks()));
        let mut peek = chats("peek", chats_state(2, true));
        peek.click = Some("c-notes");
        let mut menu = chats("pane-menu", chats_state(2, true));
        menu.menu = Some(crate::board::MenuAt::Pane(0));
        let mut narrow_left = chats_state(2, false);
        narrow_left.set_split(0, 2, crate::state::Split::Col, crate::state::SPLIT_MIN);
        let mut menu_narrow_left = chats("pane-menu-narrow-left", narrow_left);
        menu_narrow_left.menu = Some(crate::board::MenuAt::Pane(0));
        // A bottom pane's, which opens over its bar where it does not fit
        // under it.
        let mut menu_bottom = chats("pane-menu-bottom", chats_state(4, true));
        menu_bottom.menu = Some(crate::board::MenuAt::Pane(2));
        let mut peek_menu = chats("peek-menu", chats_state(2, true));
        peek_menu.click = Some("c-notes");
        peek_menu.menu = Some(crate::board::MenuAt::Peek);
        let pane_header = |name, layout, pinned| {
            let state = chats_state(layout, pinned);
            let mut scene = chats(name, state);
            let parent = "c-parser";
            let mut helpers = crate::dialogs::demo::badge_helpers(parent);
            helpers.as_array_mut().expect("the fixture is a list").extend(
                (0..4).map(|i| json!({ "id": format!("pane-helper-{i}"), "parent": parent, "state": "working", "provider": "claude" })),
            );
            scene.answers.push((crate::dialogs::cmd::BACKGROUND_HELPERS, helpers));
            scene
        };
        let mut title_menu = chats("title-menu", chats_state(2, true));
        title_menu.window_act = Some(|w, _, cx| w.title_bar.update(cx, |t, cx| t.open_menu(cx)));
        // The kit's every part, for the shots alone (the fit test leaves
        // them out: they are no screen of the window's).
        let mut kit = chats("kit", chats_state(2, true));
        let mut kit_states = chats("kit-states", chats_state(2, true));
        let mut kit_surfaces = chats("kit-surfaces", chats_state(2, true));
        #[cfg(feature = "shots")]
        {
            use crate::kit::gallery::Page;
            kit.window_act = Some(|w, _, cx| (w.gallery = Some(Page::Controls), cx.notify()).1);
            kit_states.window_act = Some(|w, _, cx| (w.gallery = Some(Page::States), cx.notify()).1);
            kit_surfaces.window_act = Some(|w, _, cx| (w.gallery = Some(Page::Surfaces), cx.notify()).1);
        }
        #[cfg(not(feature = "shots"))]
        for scene in [&mut kit, &mut kit_states, &mut kit_surfaces] {
            scene.window_act = Some(|_, _, _| {});
        }
        let mut empty_target = chats("chats-targets-empty", chats_state(1, true));
        empty_target.window_act = Some(|_, window, cx| {
            let guest = cx.global::<crate::Targets>().0[1].1.clone();
            crate::focus_target(guest, None, window, cx);
        });
        let mut sidebar_state = chats_state(2, true);
        sidebar_state.find_mut("c-parser").unwrap().name = "A long chat title that should show an ellipsis in the sidebar".into();
        let mut sidebar_overlay = chats("sidebar-overlay", chats_state(2, false));
        let mut hidden = looks();
        hidden[1]["meta"]["promptHidden"] = true.into();
        sidebar_overlay.answers.push((cmd::SESSIONS_META, hidden));
        sidebar_overlay.window_act = Some(|w, _, cx| w.sidebar.update(cx, |s, cx| s.demo_expand(cx)));
        let mut sidebar_menu = chats("sidebar-menu", sidebar_state.clone());
        sidebar_menu.window_act = Some(|w, _, cx| {
            w.sidebar.update(cx, |s, cx| s.open_menu("c-codex", gpui::point(crate::scale::u(172.), crate::scale::u(112.)), cx));
        });
        // The menu's row of panes on boards of one, three and four, and for a
        // chat that stands in none.
        let row_menu = |name, layout, chat: &'static str| {
            let mut scene = chats(name, chats_state(layout, true));
            scene.window_act = Some(match chat {
                "c-codex" => |w, _, cx| {
                    w.sidebar.update(cx, |s, cx| s.open_menu("c-codex", gpui::point(crate::scale::u(172.), crate::scale::u(112.)), cx));
                },
                _ => |w, _, cx| {
                    w.sidebar.update(cx, |s, cx| s.open_menu("c-notes", gpui::point(crate::scale::u(172.), crate::scale::u(112.)), cx));
                },
            });
            scene
        };
        let row_menus = [
            row_menu("sidebar-menu-one-pane", 1, "c-notes"),
            row_menu("sidebar-menu-three-panes", 3, "c-codex"),
            row_menu("sidebar-menu-four-panes", 4, "c-codex"),
        ];
        let mut carried = chats("carry-over-pane", chats_state(3, true));
        carried.window_act = Some(|w, window, cx| w.demo_carry("c-notes", 1, window, cx));
        let mut bottom_state = chats_state(2, true);
        let example = bottom_state.find("c-notes").unwrap().clone();
        let folder = bottom_state.folders.last_mut().unwrap();
        folder.open = true;
        folder.chats.extend((1..=36).map(|n| crate::state::Chat {
            id: format!("a81a02c7-0000-4000-8000-{n:012}"),
            name: format!("Chat {n}"),
            session_id: None,
            ..example.clone()
        }));
        let mut bottom_menu = chats("sidebar-menu-bottom", bottom_state);
        bottom_menu.window_act = Some(|w, window, cx| {
            w.sidebar.update(cx, |s, cx| s.demo_bottom_menu("a81a02c7-0000-4000-8000-000000000036", window, cx));
        });
        let mut renaming = chats("sidebar-rename", chats_state(2, true));
        renaming.window_act = Some(|w, window, cx| w.sidebar.update(cx, |s, cx| s.rename("c-notes", window, cx)));
        let mut notice = one("import-notice", up.clone(), vec![]);
        notice.kept = json!({ "saved": null, "old": null, "oldError": "the old window's store could not be copied: access denied" });
        // The chat list's own file: one that could not be read, one that did
        // not all read (another version, a chat of a CLI this build does not
        // know), one that was no JSON.
        let mut unread = one("notice-read", up.clone(), vec![]);
        unread.kept =
            json!({ "readError": "The process cannot access the file because it is being used by another process. (os error 32)" });
        let mut part = chats("notice-kept", chats_state(2, true));
        let mut newer: Value = serde_json::from_str(&chats_state(2, true).to_text()).expect("the state reads back");
        newer["version"] = 2.into();
        newer["folders"][0]["chats"][0]["provider"] = "gemini".into();
        part.kept = json!({ "saved": newer, "kept": r"C:\Luna\window\chats.kept-20261119-101500.json" });
        let mut aside = one("notice-aside", up.clone(), vec![]);
        aside.kept = json!({ "saved": null, "aside": r"C:\Luna\window\chats.unreadable-20261119-101500.json" });
        let mut notices = chats("chats-targets-notices", chats_state(2, true));
        notices.kept = part.kept.clone();
        // The core is there, and starts nothing: Luna's settings do not read.
        let mut settings = chats("settings-unread", chats_state(2, true));
        settings.answers.push((cmd::SETTINGS_UNREAD, settings_unread()));
        let mut gone = chats("settings-gone", chats_state(2, true));
        gone.answers.push((cmd::SETTINGS_UNREAD, settings_gone()));
        out.extend([
            notices,
            settings,
            gone,
            one("board", up.clone(), vec![]),
            one("core-starting", link(LinkState::Starting, None, None), vec![]),
            one("core-replacing", up.clone(), vec![up.clone(), link(LinkState::Starting, None, None)]),
            one("core-down", link(LinkState::Down, None, Some("the core is not reachable: pipe closed")), vec![]),
            one("core-mismatch", link(LinkState::Mismatch, Some(older.clone()), None), vec![]),
            one(
                "core-mismatch-environments",
                link(LinkState::Mismatch, Some(Core { sessions: 0, environment_work: true, ..older.clone() }), None),
                vec![],
            ),
            Scene {
                drive: vec!["panel environments"],
                ..one(
                    "environments-old-core",
                    link(LinkState::Mismatch, Some(Core { sessions: 0, environment_work: true, ..older.clone() }), None),
                    vec![],
                )
            },
            one("core-elevated", link(LinkState::Elevated, Some(elevated.clone()), None), vec![]),
            one("core-elevated-refused", link(LinkState::Elevated, Some(elevated.clone()), Some(busy)), vec![]),
            Scene {
                drive: vec!["panel settings", "page updates"],
                ..one("settings-elevated-refused", link(LinkState::Elevated, Some(elevated.clone()), Some(busy)), vec![])
            },
            // No word from that core on a power rule: the restart asks first.
            Scene {
                drive: vec!["dialog restart"],
                ..one("core-restart-asks", link(LinkState::Mismatch, Some(older.clone()), None), vec![])
            },
            Scene {
                drive: vec!["panel settings", "page updates", "settings-ask restart"],
                ..one("settings-start-asks", link(LinkState::Down, None, Some("the core is not reachable: pipe closed")), vec![])
            },
            term("term-colors", TermDemo::Colors),
            term("term-boxes", TermDemo::Boxes),
            term("term-selection", TermDemo::Selection),
            term("term-ime", TermDemo::Ime),
            term("term-exited", TermDemo::Exited),
            term("term-sandbox-refused", TermDemo::SandboxRefused),
            term("term-waiting", TermDemo::Waiting),
            term("term-attachment-progress", TermDemo::AttachmentProgress),
            term("term-attachment-error", TermDemo::AttachmentError),
            term("term-attachment-folder", TermDemo::AttachmentFolder),
            chats("chats-1", chats_state(1, true)),
            chats("chats-targets", chats_state(1, true)),
            chats("chats-targets-three", compact_native()),
            empty_target,
            chats("chats-2", chats_state(2, true)),
            overflow,
            chats("chats-3", chats_state(3, true)),
            chats("chats-4", chats_state(4, true)),
            questions,
            questions_wide,
            chats("sidebar-pinned", sidebar_state),
            chats("sidebar-collapsed", chats_state(2, false)),
            sidebar_overlay,
            sidebar_menu,
            bottom_menu,
            carried,
            peek,
            menu,
            menu_narrow_left,
            menu_bottom,
            peek_menu,
            pane_header("pane-header-wide", 1, false),
            pane_header("pane-header-medium", 1, true),
            pane_header("pane-header-narrow", 2, true),
            title_menu,
            kit,
            kit_states,
            kit_surfaces,
            renaming,
            notice,
            unread,
            part,
            aside,
        ]);
        out.extend(row_menus);
        out.extend(crate::status::demo::scenes(theme));
        for (name, act) in crate::viewer::demo::scenes() {
            let pinned = matches!(name, "viewer-narrow-board" | "viewer-stress-board");
            let state = chats_state(if pinned { 1 } else { 2 }, pinned);
            let mut scene = chats(name, state);
            scene.window_act = Some(act);
            out.push(scene);
        }
        for (name, drive) in
            crate::panels::demo::scenes().into_iter().chain(crate::library::demo::scenes()).chain(crate::dialogs::demo::scenes())
        {
            let mut scene = Scene { drive, ..one(name, up.clone(), vec![]) };
            match name {
                n if n.starts_with("properties-") => scene.kept = kept(&chats_state(2, true)),
                "accounts-rules" => {
                    scene.answers.push((crate::panels::cmd::AGENT_BLOCKED_ACCOUNTS, json!(["claude/work"])));
                    scene.answers.push((
                        crate::panels::cmd::ACCOUNT_SELECTORS,
                        json!({"revision":"revision","from":["agent block"],"to":["skill review"]}),
                    ));
                }
                "accounts-refused" => {
                    let mut list = crate::panels::demo::accounts();
                    list[0]["blocked"] =
                        json!({ "reason": "Your organization asks you to verify your identity.", "lastSeenAtMs": 1_763_540_000_000u64 });
                    let main = json!({ "provider": "claude", "name": "main", "path": "C:\\Users\\me\\luna-accounts\\anthropic\\main" });
                    list.as_array_mut().unwrap().insert(0, main);
                    scene.answers.push((cmd::LIST_ACCOUNTS, list));
                }
                "accounts-shared-gone" => {
                    let sync = json!({ "claude": "office", "codex": null, "onStart": true });
                    scene.answers.push((crate::panels::cmd::SETTINGS_SYNC_STATE, sync));
                }
                "accounts-signed-out" => {
                    let out = json!({ "signedIn": false, "refreshError": "sign-in expired — log in again" });
                    scene.answers.push((crate::panels::cmd::ACCOUNT_LIMITS, out));
                }
                "accounts-usage-refused" => scene.answers.push((
                    crate::panels::cmd::ACCOUNT_LIMITS,
                    json!({ "signedIn": true, "email": "work@example.com", "plan": "Team", "haveUsage": true, "h5": 0.42, "week": 0.71,
                            "resetH5": "2026-11-19T15:00:00Z", "resetWeek": "2026-11-24T09:00:00Z", "scoped": [],
                            "fetchedAtMs": 1_763_540_000_000u64, "usageRefused": true }),
                )),
                "accounts-late" => {
                    scene.failures.push((crate::panels::cmd::SET_ACCOUNTS_ROOT, "Chats are running on these accounts — stop them first"))
                }
                "accounts-first" => {
                    scene.answers.push((cmd::LIST_ACCOUNTS, json!([])));
                    scene.answers.push((crate::panels::cmd::AGENT_BLOCKED_ACCOUNTS, json!([])));
                }
                "accounts-unlisted" => scene.failures.push((cmd::LIST_ACCOUNTS, "D:\\accounts: The device is not ready. (os error 21)")),
                "accounts-targets" | "accounts-closed" => {
                    scene.answers.push((crate::panels::cmd::AGENT_BLOCKED_ACCOUNTS, json!(["claude/home", "codex/office"])))
                }
                // Chats on the account the question names.
                "accounts-delete" => scene.kept = kept(&chats_state(2, true)),
                // Four panes: a bottom one's badge.
                "dialog-helpers-badge-bottom" => scene.kept = kept(&chats_state(4, true)),
                "dialog-new-chat-no-folder" => {
                    let mut state = chats_state(2, true);
                    state.new_chat.last_folder = None;
                    scene.kept = kept(&state);
                }
                n if new_chat_places(n) => scene.kept = kept(&compact_native()),
                n if n.starts_with("dialog-new-chat-environment-") => scene.kept = kept(&compact_native()),
                "dialog-new-chat-connecting" => scene.core = CoreState { revision: 1, ..link(LinkState::Starting, None, None) },
                "dialog-new-chat-codex-environment" => {
                    scene.kept = kept(&guest_catalog(2));
                    scene.core.core.as_mut().unwrap().codex_sandbox_available = Some(false);
                }
                n if n.starts_with("dialog-new-chat-guest-folder") => scene.kept = kept(&guest_catalog(2)),
                n if n.starts_with("dialog-") => scene.kept = kept(&chats_state(2, true)),
                "accounts-signin" => scene.output = Some((Qualified(Target::ThisPc, "login:codex:main"), login_output())),
                "accounts-device" => {
                    let output = "Codex · Device sign-in\r\n\r\nEnter this one-time code in your browser: DEMO-1234\r\n";
                    scene.output = Some((Qualified(work_target(), "login:codex:main"), output.into()));
                }
                _ => {}
            }
            out.push(scene);
        }
    }
    out
}

/// The arguments a theme's `set_window_theme` carries.
pub fn theme_args(pref: ThemePref) -> Value {
    json!({ "theme": pref.name() })
}

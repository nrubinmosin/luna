//! Signing an account in: the account's CLI login in a terminal, over the
//! accounts window, as the page's LoginModal.tsx has it. The session is the
//! CLI's own login screen run in the account's folder, so the credentials
//! land there: a bare `claude` (which walks a fresh folder through its login),
//! or `codex login` (`login: true`). Its id is the account's, so one account
//! has one login session at a time. A new account's first sign-in carries
//! the identity of the folder the core made (`accountId`), and the core starts
//! it only on that folder still.
//!
//! It closes when the CLI exits, unless the exit says it failed (a code that
//! is not 0): the terminal then keeps what the CLI said until the person
//! closes the window. Closing it ends the session. The session a closed
//! window ends is still on its way out for a moment, and a window opened on
//! the same account in that time would attach to the very process being
//! killed: it waits for the end (`Ending`) before it starts its own.

use super::{Account, badge, label};
use crate::host::{Attachment, cmd};
use crate::keys::FocusPaneControls;
use crate::kit::{self as ui, OnClick};
use crate::models::Models;
use crate::panels::Provider;
use crate::scale::u;
use crate::term::{Exited, SessionSpec, TermPane};
use gpui::{
    App, AppContext, BorrowAppContext, Context, Entity, EventEmitter, FocusHandle, Global, InteractiveElement, IntoElement, ParentElement,
    Render, Styled, Subscription, Window, div,
};
use serde_json::json;
use std::collections::HashSet;
use std::rc::Rc;

/// A closing sign-in blocks only its own account on its own target.
#[derive(Default)]
struct Ending(HashSet<crate::identity::Qualified<String>>);

impl Global for Ending {}

/// The session's id: the account's, as the page names it.
pub fn session_id(a: &Account) -> String {
    format!("login:{}:{}", a.provider.key(), a.name)
}

/// The login session of `a`: the page's `loginSession`; `bound`, the
/// identity its folder must still have (`create_account`'s `id`).
pub fn spec(a: &Account, bound: Option<&str>) -> SessionSpec {
    let id = session_id(a);
    match a.provider {
        Provider::Claude => SessionSpec {
            id: id.clone(),
            provider: a.provider.into(),
            start: cmd::ENSURE_CLAUDE_SESSION,
            args: json!({
                "id": id,
                "folder": a.path,
                "accountPath": a.path,
                "model": "sonnet",
                "effort": "medium",
                "permissionMode": "default",
                "worktree": false,
                "worktreeName": null,
                "resume": null,
                "tools": false,
                "readOnly": false,
                "agent": null,
                "accountId": bound,
            }),
        },
        Provider::Codex => SessionSpec {
            id: id.clone(),
            provider: a.provider.into(),
            start: cmd::ENSURE_CODEX_SESSION,
            args: json!({
                "id": id,
                "folder": a.path,
                "accountPath": a.path,
                "model": null,
                "effort": "medium",
                "approval": "on-request",
                "sandbox": "read-only",
                "worktree": false,
                "resume": null,
                "login": true,
                "tools": false,
                "accountId": bound,
            }),
        },
    }
}

/// The window is done: the CLI exited, or it was closed.
pub struct Closed;

// The last kill can finish while another view still holds the closed
// window. Only a window actually waiting may start on that notification.
enum Login {
    Waiting,
    Open(Entity<TermPane>),
    Closing,
}

pub struct LoginWindow {
    models: Models,
    scope: Attachment,
    account: Account,
    /// The identity the account's folder must still have, for a new
    /// account's first sign-in.
    bound: Option<String>,
    login: Login,
    frame_focus: FocusHandle,
    close_focus: FocusHandle,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Closed> for LoginWindow {}

impl LoginWindow {
    pub(super) fn new(
        models: Models,
        scope: Attachment,
        account: Account,
        bound: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LoginWindow {
        let subs = vec![
            cx.observe(&models.shell, |_, _, cx| cx.notify()),
            cx.observe_global_in::<Ending>(window, |this, window, cx| this.begin(window, cx)),
            // The panel under it let go (another panel opened, the layer
            // closed): the session still ends.
            cx.on_release(|this, cx| this.end(cx)),
        ];
        let frame_focus = cx.focus_handle();
        // A waiting window can appear while the key that opened it is held.
        frame_focus.focus(window, cx);
        let mut login =
            LoginWindow { models, scope, account, bound, login: Login::Waiting, frame_focus, close_focus: cx.focus_handle(), _subs: subs };
        login.begin(window, cx);
        login
    }

    pub(super) fn scope(&self) -> Attachment {
        self.scope.refreshed_reader()
    }

    pub fn account(&self) -> &Account {
        &self.account
    }

    /// Starts the session, unless the last one of this account is still
    /// ending: then it is asked again when one ends.
    fn begin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scope = self.scope();
        if !matches!(self.login, Login::Waiting) || self.scope.ensure_current().is_err() {
            return;
        }
        if cx
            .try_global::<Ending>()
            .is_some_and(|e| e.0.contains(&crate::identity::Qualified(self.scope.target().clone(), session_id(&self.account))))
        {
            cx.notify();
            return;
        }
        let (models, spec) = (self.models.clone(), spec(&self.account, self.bound.as_deref()));
        let scope = self.scope.clone();
        let pane = cx.new(|cx| TermPane::new_bound(models, spec, scope, window, cx));
        cx.subscribe(&pane, |this, _, exit: &Exited, cx| {
            if exit.code.is_none_or(|c| c == 0) {
                this.close(cx);
            }
        })
        .detach();
        pane.update(cx, |p, cx| p.focus(window, cx));
        self.login = Login::Open(pane);
        cx.notify();
    }

    /// Its session and where it stands, for the driver's `panels`.
    #[cfg(luna_test)]
    pub fn state(&self, cx: &App) -> String {
        let id = session_id(&self.account);
        match &self.login {
            Login::Open(pane) => format!("{id} {:?}", pane.read(cx).phase()),
            Login::Waiting => format!("{id} waiting"),
            Login::Closing => format!("{id} closing"),
        }
    }

    /// Whether the CLI's terminal has the keyboard: Esc is then the CLI's.
    pub fn terminal_has_keyboard(&self, window: &Window, cx: &App) -> bool {
        use gpui::Focusable;
        matches!(&self.login, Login::Open(p) if p.read(cx).focus_handle(cx).is_focused(window))
    }

    /// The window is done with: its session ended, and whoever shows it told.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.end(cx);
        cx.emit(Closed);
    }

    /// Ends the session, if there is one still to end. A start the core has
    /// not answered yet is ended once it has: a kill sent sooner finds no
    /// session and leaves it running.
    pub fn end(&mut self, cx: &mut App) {
        let Login::Open(pane) = std::mem::replace(&mut self.login, Login::Closing) else { return };
        let Some(starts) = pane.update(cx, |p, _| p.close_login()) else { return };
        let key = crate::identity::Qualified(self.scope.target().clone(), session_id(&self.account));
        cx.default_global::<Ending>().0.insert(key.clone());
        let host = self.scope();
        cx.spawn(async move |cx| {
            for wait in starts {
                let _ = wait.await;
            }
            let mut scope = host.refreshed_reader();
            loop {
                if scope.call(cmd::KILL_SESSION, json!({ "id": key.1 })).await.is_ok() {
                    break;
                }
                let fresh = scope.refreshed_reader();
                if fresh.same(&scope) {
                    break;
                }
                scope = fresh;
            }
            cx.update(|cx| {
                cx.update_global(|e: &mut Ending, _| e.0.remove(&key));
            });
        })
        .detach();
    }
}

impl Render for LoginWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.models.shell.read(cx).palette();
        let this = cx.weak_entity();
        let close: OnClick = Rc::new(move |_, cx| {
            let _ = this.update(cx, |v, cx| v.close(cx));
        });
        let a = &self.account;
        let screen = match &self.login {
            Login::Open(pane) => div().flex_1().min_h_0().child(pane.clone()),
            Login::Closing => div(),
            Login::Waiting => div().flex_1().p(u(10.)).child(ui::note(&p, "Waiting for the last sign-in session to end...")),
        };
        let tips = ui::tips_on(window);
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(6.))
                    .px(u(8.))
                    .py(u(4.))
                    .child(badge(&p, a.provider))
                    .child(label("login-account", &p, a.name.clone(), false, tips).max_w(u(140.)))
                    .child(super::path_label("login-path", &p, self.scope.session_paths(), &a.path, tips).flex_1()),
            )
            .children(self.scope.session_paths().is_guest().then(|| {
                let name = crate::target_name(self.scope.target(), cx).unwrap_or("Unavailable");
                let help = match a.provider {
                    Provider::Codex => {
                        "Enter the device code in your browser. If disabled, enable device code login in \
                        ChatGPT security settings or ask your workspace admin."
                    }
                    Provider::Claude => "Paste the code from your browser into the terminal when prompted.",
                };
                let message = format!("{name} · {help}");
                ui::note(&p, message).px(u(8.)).pb(u(4.)).flex_none()
            }))
            .child(screen);
        let frame = ui::frame_with_close_focus(&p, "login", "Sign in", u(680.), close, body, &self.close_focus)
            .track_focus(&self.frame_focus)
            .h(u(500.));
        // Give the background fixture enough terminal rows to show a whole
        // wrapped sign-in address alongside the CLI's onboarding banner.
        #[cfg(luna_test)]
        let frame = if self.scope.session_paths().is_guest()
            && std::env::var("LUNA_TEST_WINDOW").as_deref() == Ok("background")
            && std::env::var("LUNA_TEST_PROVIDER_PROBE")
                .ok()
                .as_deref()
                .is_some_and(|name| crate::target_name(self.scope.target(), cx) == Some(name))
        {
            frame.size_full()
        } else {
            frame
        };
        div()
            .id("login-scrim")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(ui::scrim(&p))
            .occlude()
            .on_action(cx.listener(|this, _: &FocusPaneControls, window, cx| this.close_focus.focus(window, cx)))
            .child(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::FakeHost;
    use crate::dto::ThemePref;
    use gpui::{KeyDownEvent, KeyUpEvent, Keystroke, TestAppContext};

    struct SignIn {
        models: Models,
        account: Account,
        opener: FocusHandle,
        login: Option<Entity<LoginWindow>>,
    }

    impl Render for SignIn {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let p = self.models.shell.read(cx).palette();
            let this = cx.weak_entity();
            let sign_in = Rc::new(move |window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    let scope = Attachment::capture(&this.models.host);
                    let login = cx.new(|cx| LoginWindow::new(this.models.clone(), scope, this.account.clone(), None, window, cx));
                    this.login = Some(login);
                    cx.notify();
                });
            });
            div()
                .child(ui::primary("sign-in", &p, "Sign in", self.login.is_none(), sign_in).track_focus(&self.opener))
                .children(self.login.clone())
        }
    }

    #[gpui::test]
    fn opener_keys_do_not_close_a_waiting_login(cx: &mut TestAppContext) {
        let host = FakeHost::new();
        let (_, inbox) = crate::host::mailbox();
        let models = cx.update(|cx| crate::start(host, inbox, ThemePref::Light, cx));
        let scope = Attachment::capture(&models.host);
        for (provider, key) in [(Provider::Claude, "enter"), (Provider::Codex, "space")] {
            let account = Account { provider, name: "work".into(), path: "work".into(), blocked: None };
            cx.update(|cx| {
                cx.default_global::<Ending>().0.insert(crate::identity::Qualified(scope.target().clone(), session_id(&account)))
            });
            let models = models.clone();
            let mut view = None;
            let (_, cx) = cx.add_window_view(|window, cx| {
                let fixture = cx.new(|cx| {
                    let opener = cx.focus_handle();
                    opener.focus(window, cx);
                    SignIn { models, account, opener, login: None }
                });
                view = Some(fixture.clone());
                gpui_component::Root::new(fixture, window, cx)
            });
            let view = view.unwrap();
            cx.run_until_parked();

            let stroke = |key| Keystroke::parse(key).unwrap();
            let down = |key, is_held| KeyDownEvent { keystroke: stroke(key), is_held, prefer_character_input: false };
            let up = |key| KeyUpEvent { keystroke: stroke(key) };
            cx.simulate_event(down(key, false));
            cx.simulate_event(down(key, true));
            cx.simulate_event(up(key));
            cx.run_until_parked();
            let login = view.read_with(cx, |v, _| v.login.clone().expect("keyboard opened the sign-in window"));
            let waiting = |cx: &mut gpui::VisualTestContext| login.read_with(cx, |v, _| matches!(v.login, Login::Waiting));
            assert!(waiting(cx), "the opening key's release keeps the login open");

            cx.simulate_event(down(key, true));
            cx.simulate_event(up(key));
            cx.run_until_parked();
            assert!(waiting(cx), "a repeated opening key keeps the login open");

            cx.simulate_event(down("enter", false));
            cx.simulate_event(up("enter"));
            cx.run_until_parked();
            assert!(waiting(cx), "another Enter while waiting keeps the login open");
        }
    }
}

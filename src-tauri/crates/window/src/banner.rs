//! Said across the top of the board while the core is not there to run the
//! sessions (the page's CoreBanner.tsx, in its words). While the core is
//! being found, started or replaced the window waits and says so, in a color
//! of its own: that is no failure, and nothing here calls it one. A core that
//! stopped, one of another build, or none that is not run as administrator is
//! said in the colors of trouble, with the way back where a restart helps.
//! Never restarted behind the person's back: a core that keeps falling over
//! must not hide it.
//!
//! The same place says that a core which is there starts nothing, because it
//! cannot read Luna's settings: why, with the file to open and a second look.
//! With that file gone since, it offers to start with the defaults instead.

use crate::dto::{CoreState, LinkState, SettingsUnread};
use crate::host::cmd;
use crate::kit::face;
use crate::models::{CoreLink, Models};
use crate::scale::u;
use crate::selector::Selector;
use crate::theme::Palette;
use gpui::{
    App, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    Window, div,
};
use serde_json::json;

/// How a banner is colored: by what it asks of the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Nothing: Luna is getting there by itself.
    Waiting,
    /// A decision: the sessions run in another build's core.
    Decide,
    /// Something went wrong.
    Trouble,
}

/// What the banner says for a state, or None for no banner.
#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub tone: Tone,
    pub text: String,
    /// Restart the core is offered.
    pub restart: bool,
}

/// `was_up`: the core had been up in this window, so one starting now is one
/// being replaced.
pub fn said(link: &CoreState, was_up: bool) -> Option<Said> {
    let (tone, text, restart) = match link.state {
        LinkState::Up => return None,
        LinkState::Starting if was_up => {
            (Tone::Waiting, "Waiting for Luna's core: it is being replaced. The chats resume in the new one.".to_owned(), false)
        }
        LinkState::Starting => (Tone::Waiting, "Waiting for Luna's core: finding the one running, or starting it.".to_owned(), false),
        LinkState::Mismatch => {
            let (version, sessions) = link.core.as_ref().map(|c| (c.version.as_str(), c.sessions)).unwrap_or(("?", 0));
            (
                Tone::Decide,
                format!(
                    "The sessions are running in Luna's core from another build ({version}, {sessions} running). Restart it to work \
                     with them here: they quit and resume in the new one."
                ),
                true,
            )
        }
        LinkState::Stopped => (Tone::Waiting, "This environment is stopped. Use Start in the sidebar.".into(), false),
        LinkState::Down => {
            let why = link.error.as_ref().map(|e| format!(" ({e})")).unwrap_or_default();
            (
                Tone::Trouble,
                format!("Luna's core stopped, and the sessions in it ended{why}. Restart it and the chats resume from their transcripts."),
                true,
            )
        }
        // A restart helps only when there is an elevated core with sessions
        // to replace; a window that is itself elevated is mended by starting
        // Luna normally.
        LinkState::Elevated => (
            Tone::Trouble,
            link.error.clone().unwrap_or_else(|| "Luna is running as administrator; restart it normally.".to_owned()),
            link.core.is_some(),
        ),
    };
    Some(Said { tone, text, restart })
}

/// What it says while the core cannot read Luna's settings; `tried`: Try
/// again was pressed, and they still do not read.
pub fn said_unread(unread: &SettingsUnread, tried: bool) -> String {
    if unread.gone {
        let still = if tried { "still " } else { "" };
        return format!(
            "Luna's settings could not be read, and the file is {still}gone, so no chat or helper starts: {}. Put it back, or start \
             with the defaults: no account closed to agents, and nothing else you had set.",
            unread.path
        );
    }
    let still = if tried { "still " } else { "" };
    let why = unread.why.trim_end_matches('.');
    format!(
        "Luna's settings {still}cannot be read, so no chat or helper starts: {why}. Repair the file, or delete it to be \
         offered the defaults."
    )
}

/// The same of what `core` told last; None while it read them, or is not up
/// itself.
pub fn settings_said(core: &CoreLink) -> Option<String> {
    let unread = core.settings_unread().filter(|_| core.link().state == LinkState::Up)?;
    Some(said_unread(unread, core.settings_tried()))
}

pub struct Banner {
    models: Models,
    /// The settings file did not open: why, with the unread file it was for.
    open_failed: Option<(SettingsUnread, String)>,
    /// An update holds the core (`Vitals::core_held`): no Restart.
    held: bool,
    pub(crate) renders: usize,
}

impl Banner {
    pub fn new(models: Models, cx: &mut Context<Self>) -> Banner {
        cx.observe(&models.core, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.shell, |_, _, cx| cx.notify()).detach();
        // Drawn again only when the hold changes, not for every change of
        // the status bar's.
        cx.observe(&models.status, |b: &mut Banner, status, cx| {
            let held = status.read(cx).core_held();
            if held != b.held {
                b.held = held;
                cx.notify();
            }
        })
        .detach();
        Banner { models, open_failed: None, held: false, renders: 0 }
    }
}

impl Banner {
    /// What the banner says now, its color and buttons aside. For the driver.
    pub(crate) fn unread_text(&self, cx: &App) -> Option<String> {
        let core = self.models.core.read(cx);
        let mut text = settings_said(core)?;
        if let Some((_, why)) = self.open_failed.as_ref().filter(|(of, _)| core.settings_unread() == Some(of)) {
            text.push_str(&format!(" The file did not open: {why}"));
        }
        Some(text)
    }

    /// Opens the settings file in the editor the file viewer uses.
    pub(crate) fn open_settings(&mut self, cx: &mut Context<Self>) {
        let Some(unread) = self.models.core.read(cx).settings_unread().cloned() else { return };
        self.open_failed = None;
        cx.notify();
        let answer = self.models.host.call(cmd::OPEN_TEXT_FILE_EDITOR, json!({ "path": unread.path }));
        cx.spawn(async move |banner, cx| {
            if let Err(why) = answer.await {
                let _ = banner.update(cx, |b, cx| {
                    b.open_failed = Some((unread, why));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn retry_settings(&mut self, cx: &mut Context<Self>) {
        self.open_failed = None;
        cx.notify();
        self.models.ask_settings_unread(true, cx);
    }

    pub(crate) fn start_with_defaults(&mut self, cx: &mut Context<Self>) {
        let answer = self.models.host.call(cmd::SETTINGS_DEFAULTS, json!({}));
        let models = self.models.clone();
        cx.spawn(async move |_, cx| {
            if let Err(why) = answer.await {
                log::warn!("settings_defaults: {why}");
            }
            // Refused, the file is there again: said as it is now.
            cx.update(|cx| models.ask_settings_unread(false, cx));
        })
        .detach();
    }
}

fn fill(p: &Palette, tone: Tone) -> gpui::Hsla {
    match tone {
        Tone::Waiting => p.info,
        Tone::Decide => p.attention,
        Tone::Trouble => p.error,
    }
}

impl Render for Banner {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let core: &CoreLink = self.models.core.read(cx);
        let guest = self.models.host.session_paths().is_guest();
        let unread = self.unread_text(cx);
        let said = if guest {
            let (tone, text) = match (core.expected_shutdown, core.link().state) {
                (Some(text), _) => (Tone::Waiting, text),
                (_, LinkState::Up) => return div().id("core-banner"),
                (_, LinkState::Starting) => (Tone::Waiting, "Connecting to the environment's Luna core."),
                (_, LinkState::Stopped) => (Tone::Waiting, "This environment is stopped. Use Start in the sidebar."),
                (_, LinkState::Mismatch) => (
                    Tone::Decide,
                    "This environment runs another version of Luna. Let the work in it finish, then update it in Environments.",
                ),
                _ => (Tone::Trouble, "Luna has no contact with this environment. See how it is in Environments."),
            };
            let text = if tone == Tone::Trouble { core.link().error.as_deref().unwrap_or(text) } else { text };
            Said { tone, text: text.into(), restart: false }
        } else if let Some(text) = &unread {
            Said { tone: Tone::Trouble, text: text.clone(), restart: false }
        } else {
            let Some(said) = said(core.link(), core.was_up()) else { return div().id("core-banner") };
            said
        };
        let text = crate::target_text(&self.models.host.binding().target, said.text, cx);
        let p = self.models.shell.read(cx).palette();
        let models = self.models.clone();
        let restart = (said.restart && !self.held).then(|| {
            div()
                .id("core-restart")
                .selector(|| "core-restart".into())
                .flex_none()
                .on_click(move |_, _, cx| models.restart_core(cx))
                .child(face(&p, "Restart the core"))
        });
        let gone = core.settings_unread().is_some_and(|u| u.gone);
        // Under the text and not where Open the file stood: the file may go as
        // the person reaches for that one, and this lifts every limit they set.
        let defaults = (unread.is_some() && gone).then(|| {
            div()
                .id("settings-defaults")
                .selector(|| "settings-defaults".into())
                .flex_none()
                .on_click(cx.listener(|b, _, _, cx| b.start_with_defaults(cx)))
                .child(face(&p, "Start with the defaults"))
        });
        let open = (unread.is_some() && !gone).then(|| {
            div()
                .id("settings-open")
                .selector(|| "settings-open".into())
                .flex_none()
                .on_click(cx.listener(|b, _, _, cx| b.open_settings(cx)))
                .child(face(&p, "Open the file"))
        });
        let retry = unread.is_some().then(|| {
            div()
                .id("settings-retry")
                .selector(|| "settings-retry".into())
                .flex_none()
                .on_click(cx.listener(|b, _, _, cx| b.retry_settings(cx)))
                .child(face(&p, "Try again"))
        });
        div()
            .id("core-banner")
            .flex()
            .flex_none()
            .items_center()
            .gap(u(10.))
            .px(u(8.))
            .py(u(4.))
            .bg(crate::kit::bar(fill(&p, said.tone)))
            .text_color(p.on_status)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .items_start()
                    .gap(u(4.))
                    .child(div().w_full().font_weight(FontWeight::BOLD).child(SharedString::from(text)))
                    .children(defaults),
            )
            .children(restart)
            .children(open)
            .children(retry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::Core;

    fn link(state: LinkState, core: Option<Core>, error: Option<&str>) -> CoreState {
        CoreState { state, core, error: error.map(String::from), revision: 0 }
    }

    #[test]
    fn unread_settings_name_the_file_and_what_to_do() {
        let path = r"C:\Luna\settings.json";
        let unread = SettingsUnread { path: path.into(), why: format!("{path}: EOF at line 6."), gone: false };
        let text = said_unread(&unread, false);
        assert!(text.contains(r"starts: C:\Luna\settings.json: EOF at line 6. Repair"), "{text}");
        assert!(text.starts_with("Luna's settings cannot be read"), "{text}");
        assert!(said_unread(&unread, true).starts_with("Luna's settings still cannot be read"));
        let gone = SettingsUnread { gone: true, ..unread };
        let text = said_unread(&gone, false);
        assert!(text.contains("the file is gone") && text.contains(path) && !text.contains("EOF"), "{text}");
        assert!(said_unread(&gone, true).contains("the file is still gone"));
    }

    #[test]
    fn each_state_says_its_own_and_offers_restart_where_it_helps() {
        assert_eq!(said(&link(LinkState::Up, None, None), true), None);

        let first = said(&link(LinkState::Starting, None, None), false).unwrap();
        let again = said(&link(LinkState::Starting, None, None), true).unwrap();
        for s in [&first, &again] {
            assert_eq!(s.tone, Tone::Waiting);
            assert!(!s.restart);
            assert!(s.text.starts_with("Waiting for Luna's core"), "{}", s.text);
            // Waiting is never told as a failure.
            assert!(!s.text.contains("not running") && !s.text.contains("stopped"), "{}", s.text);
        }
        assert!(again.text.contains("being replaced"));

        let down = said(&link(LinkState::Down, None, Some("no core came up within 10s")), true).unwrap();
        assert_eq!((down.tone, down.restart), (Tone::Trouble, true));
        assert!(down.text.contains("(no core came up within 10s)"), "{}", down.text);

        let other = Core { version: "0.18.2".into(), sessions: 3, ..Default::default() };
        let mismatch = said(&link(LinkState::Mismatch, Some(other.clone()), None), true).unwrap();
        assert_eq!((mismatch.tone, mismatch.restart), (Tone::Decide, true));
        assert!(mismatch.text.contains("(0.18.2, 3 running)"), "{}", mismatch.text);

        let stuck = said(&link(LinkState::Elevated, None, Some("why")), false).unwrap();
        assert_eq!((stuck.tone, stuck.restart, stuck.text.as_str()), (Tone::Trouble, false, "why"));
        assert!(said(&link(LinkState::Elevated, Some(other), Some("why")), false).unwrap().restart);
        assert!(said(&link(LinkState::Elevated, None, None), false).unwrap().text.contains("administrator"));
    }
}

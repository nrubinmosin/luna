//! The pages of Settings but Updates: a sentence on how things stand, then
//! each setting with what it does and what its value means now.

use super::view::{Ask, SettingsPanel, sentence, words};
use super::{
    COPY_ON_SELECT, DELEGATE_COMPACT_DEFAULT, DELEGATE_COMPACT_MAX, DELEGATE_COMPACT_MIN, DELEGATE_COMPACT_STEP, HelperSettings, Page,
    starts,
};
use crate::desktop::GsyncStatus;
use crate::dto::WaitingTexts;
use crate::environments::Environment;
use crate::host::Attachment;
use crate::identity::{EnvironmentId, Target};
use crate::kit::{self as ui, OnClick, Tipped, Tone};
use crate::panels::{self, NewChatStart, Panel, Prefs};
use crate::scale::{self, u};
use crate::selector::Selector;
use crate::theme::Palette;
use gpui::{
    AnyElement, App, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString, Stateful, Styled, Window, div,
};
use std::rc::Rc;

/// What a page is drawn with.
pub(super) struct Draw<'a> {
    pub p: &'a Palette,
    pub tips: bool,
    pub narrow: bool,
}

/// `text`, and what Luna starts with (`start`, named by `name`) where the
/// value `now` is another.
fn with_start<T: PartialEq>(text: impl Into<String>, now: T, start: T, name: impl FnOnce(T) -> String) -> String {
    let text = text.into();
    if now == start { text } else { format!("{text} Luna starts with {}.", name(start)) }
}

/// The same of a switch.
fn with_switch(text: &str, on: bool, start: bool) -> String {
    with_start(text, on, start, |on| if on { "it on" } else { "it off" }.into())
}

// What each setting's value means now.

fn sound_says(on: bool) -> String {
    let text = if on { "On: Luna's notifications play the system's own sound." } else { "Off: Luna's notifications come without a sound." };
    with_switch(text, on, Prefs::default().sound)
}

fn worktree_says(on: bool) -> String {
    let text = if on {
        "On: in a folder in git, each chat gets a copy of the files for itself, so that chats do not get in each other's way."
    } else {
        "Off: chats of one folder work on the same files."
    };
    with_switch(text, on, NewChatStart::default().worktree)
}

fn tools_says(on: bool) -> String {
    let text = if on {
        "On: the chat can start helpers and talk to them. That costs about 2,500 tokens per request."
    } else {
        "Off: the chat cannot start helpers. With them on, each request costs about 2,500 tokens more."
    };
    with_switch(text, on, NewChatStart::default().tools)
}

fn copy_says(value: &str) -> String {
    let what = match value {
        "on" => "On: text you select in a chat is copied at once.",
        "account" => "As set: the settings of each account decide.",
        _ => "Off: selecting text in a chat copies nothing by itself.",
    };
    with_start(format!("{what} It holds from a chat's next start, in every place."), value, starts::COPY_ON_SELECT, |start| {
        match start {
            "account" => "the settings of each account",
            "on" => "it on",
            _ => "it off",
        }
        .into()
    })
}

fn waiting_says(on: bool) -> String {
    let text = if on {
        "On: a chat whose report ends on one of the texts below shows as waiting for you, and you are notified. Sleep and shutdown do not \
         wait for it."
    } else {
        "Off: a chat that asks you something in its report shows as idle."
    };
    with_switch(text, on, WaitingTexts::default().on)
}

fn texts_say(texts: &[String]) -> String {
    let text = "What the report's last line starts with, or a part of it after “·”. One that ends in a colon takes a number, and 0 is no \
                question. Separate them with commas.";
    with_start(text, texts, &WaitingTexts::default().texts, |start| start.join(", "))
}

fn most_says(n: u32) -> String {
    let text = format!("One more than {n} has to wait. A helper that waits for an answer counts too.");
    with_start(text, n, starts::MAX_HELPERS, |start| start.to_string())
}

fn compact_says(tokens: u32) -> String {
    let when =
        if tokens == 0 { "The CLI decides when.".to_owned() } else { format!("At {},000 tokens, set as each one starts.", tokens / 1000) };
    let text = format!("Helpers and leads drop detail from a long conversation to go on. {when}");
    with_start(text, tokens, starts::DELEGATE_COMPACT_TOKENS, |start| {
        if start == 0 { "the CLI deciding when".into() } else { format!("{},000 tokens", start / 1000) }
    })
}

fn agent_settings_say(on: bool) -> String {
    let text = if on {
        "On: a chat with Luna tools can look up how Luna is set, and change it where that gives nobody more. The log has each change."
    } else {
        "Off: chats have no tool that looks up or changes how Luna is set."
    };
    with_switch(text, on, starts::AGENT_SETTINGS)
}

/// `here`: This PC, where the switch is for the Library's hooks too.
fn hooks_say(on: bool, here: bool) -> String {
    let text = match (on, here) {
        (true, true) => {
            "On: new and changed hooks of projects run outside the sandbox before you see them. Shared ones run as you let them in Library."
        }
        (true, false) => "On: new and changed hooks run outside the sandbox before you see them.",
        (false, true) => "Off: you review a new or changed hook in Codex first, a shared one too, at the next start or resume.",
        (false, false) => "Off: you review a new or changed hook in Codex first, at the next start or resume.",
    };
    with_switch(text, on, starts::TRUST_CODEX_HOOKS)
}

fn awake_says(on: bool) -> String {
    let text = if on {
        "On: it does not go to sleep by itself until they are done. The same switch as in Power."
    } else {
        "Off: it can go to sleep in the middle of their work. The same switch as in Power."
    };
    with_switch(text, on, starts::KEEP_AWAKE)
}

pub(super) fn card(p: &Palette, title: &'static str) -> Div {
    ui::card(p).child(div().px(u(10.)).pb(u(2.)).font_weight(FontWeight::BOLD).text_size(u(13.)).child(title))
}

pub(super) fn plural(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

impl SettingsPanel {
    /// A switch that takes the keyboard, off while its value is not known.
    fn toggle(&self, id: &str, on: Option<bool>, flip: OnClick, d: &Draw<'_>) -> Stateful<Div> {
        self.stop(ui::switch(id, d.p, on.unwrap_or_default(), on.is_some(), flip), on.is_some())
    }

    // -------------------------------------------------------------- Window

    pub(super) fn window_page(&self, d: &Draw<'_>, cx: &Context<Self>) -> Vec<AnyElement> {
        let p = d.p;
        let prefs = self.prefs(cx);
        let sound = prefs.map(|prefs| if prefs.sound { "make a sound" } else { "are silent" });
        let sound = sound.map(|how| format!(" Notifications **{how}**.")).unwrap_or_default();
        let say = format!("Everything in the window is drawn at **{:.0}%**.{sound}", scale::current() * 100.);
        let card = ui::card(p).child(self.scale_row(d, cx)).child(self.sound_row(prefs, d, cx)).child(self.editor_row(prefs, d, cx));
        let card = card.children(self.gsync_row(d, cx));
        vec![sentence(p, d.narrow, &say).into_any_element(), card.into_any_element()]
    }

    fn scale_row(&self, d: &Draw<'_>, cx: &Context<Self>) -> impl IntoElement + use<> {
        let pct = self.models.workspace.read(cx).state.ui_scale;
        let system = scale::system();
        let key = crate::keys::primary_modifier();
        let mut about = format!("The terminals too. {key}+= and {key}+- change it, {key}+0 goes back to 100%.");
        if (system - 1.).abs() > 0.01 {
            about.push_str(&format!(" The system's text size, {:.0}%, is on top of it.", system * 100.));
        }
        if scale::current() < scale::of(pct, system) - 0.001 {
            let now = scale::current() * 100.;
            about.push_str(&format!(" The window is too small for all of it: it is drawn at {now:.0}% until it is bigger."));
        }
        let pick = |to: u16| -> OnClick {
            let ws = self.models.workspace.clone();
            Rc::new(move |_, cx| ws.update(cx, |w, cx| w.set_ui_scale(to, cx)))
        };
        let step = |up: bool| Some(scale::step(pct, up)).filter(|to| *to != pct).map(pick);
        let reset = (pct != scale::DEFAULT).then(|| {
            let back = ui::Button::new("settings-ui-scale-reset", "Back to 100%").small().on_click_rc(pick(scale::DEFAULT)).render(d.p);
            self.stop(back, true)
        });
        let control = div().flex().items_center().gap(u(6.)).children(reset).child(ui::stepper(
            "settings-ui-scale",
            d.p,
            format!("{pct}%"),
            step(false),
            step(true),
            self.reachable(),
        ));
        ui::setting_row("settings-scale-row", d.p, d.tips, "Size of everything", about, control)
    }

    fn sound_row(&self, prefs: Option<&Prefs>, d: &Draw<'_>, cx: &Context<Self>) -> impl IntoElement + use<> {
        let on = prefs.map(|prefs| prefs.sound);
        let about = on.map_or_else(|| self.prefs_not_known().into(), sound_says);
        let flip = self.act(cx, |v, _, cx| v.set_prefs(|x| x.sound = !x.sound, cx));
        let control = self.toggle("settings-sound", on, flip, d);
        ui::next_setting_row("settings-sound-row", d.p, d.tips, "Sound with notifications", about, control)
    }

    fn editor_row(&self, prefs: Option<&Prefs>, d: &Draw<'_>, cx: &Context<Self>) -> impl IntoElement + use<> {
        let kept = prefs.map(|prefs| prefs.editor.trim());
        let now = match kept {
            None => self.prefs_not_known().to_owned(),
            Some("") if cfg!(windows) => "Now it is Notepad, as this is empty.".into(),
            Some("") => "Now there is none, as this is empty.".into(),
            Some(_) if cfg!(windows) => "Empty, as Luna starts with it, means Notepad.".into(),
            Some(_) => "Empty, as Luna starts with it, means none.".into(),
        };
        let about = format!(
            "Opens files from Luna, and a chat's prompt with Ctrl+G, unless VISUAL or EDITOR names another for that. With Ctrl+G it has to \
             wait until you close the file, as **code --wait** does. {now}"
        );
        let typed = self.editor.read(cx).value().trim().to_owned();
        let save = self.act(cx, |v, _, cx| v.save_editor(cx));
        let changed = kept.is_some_and(|kept| kept != typed);
        let control = div()
            .flex()
            .items_center()
            .gap(u(6.))
            .child(
                ui::field(d.p, &self.editor, self.editor_loaded)
                    .w(u(if d.narrow { 170. } else { 244. }))
                    .selector(|| "settings-editor-input".into()),
            )
            .child(self.stop(ui::primary("settings-editor-save", d.p, "Save", changed, save), changed));
        ui::next_setting_row("settings-editor-row", d.p, d.tips, "Editor", words(d.p, &about), control)
    }

    fn gsync_row(&self, d: &Draw<'_>, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        const GUIDE: &str = "See G-SYNC in the user guide's The window and panes.";
        const SLOW: &str = "The whole monitor can slow down and stutter while Luna is on it.";
        let mut button = None;
        let (wrong, detail) = match &self.gsync {
            GsyncStatus::NoNvidia => return None,
            GsyncStatus::Off => (false, "Off for Luna, as it should be.".to_owned()),
            GsyncStatus::Available { profile, shared } => {
                let own = shared.is_none();
                let whose = shared.as_ref().map(|apps| format!(" {}", apps.scope(profile))).unwrap_or_default();
                let profile = profile.clone();
                let label = if self.gsync_busy { "Turning off…" } else { "Turn off" };
                let off = self.act(cx, move |v, _, cx| v.check_gsync(Some((profile.clone(), own)), cx));
                let control = ui::button("settings-gsync-turn-off", d.p, label, !self.gsync_busy, off);
                button = Some(self.stop(control, !self.gsync_busy));
                (true, format!("On for Luna. {SLOW}{whose}"))
            }
            GsyncStatus::Unavailable { reason } => (true, format!("{reason} {GUIDE}")),
            GsyncStatus::Unreadable => (true, format!("Luna could not read its G-SYNC setting. {GUIDE}")),
        };
        let about = if wrong { ui::marked(d.p, Tone::Attention, div().min_w_0().child(detail)) } else { div().child(detail) };
        Some(ui::next_setting_row("settings-gsync-row", d.p, d.tips, "NVIDIA G-SYNC", about, div().children(button)))
    }

    // ----------------------------------------------------------- New chats

    pub(super) fn chats_page(&self, d: &Draw<'_>, cx: &Context<Self>) -> Vec<AnyElement> {
        let p = d.p;
        let start = self.prefs(cx).map(|x| x.new_chat);
        let say = match start {
            None => format!("How a new chat starts: {}", self.prefs_not_known()),
            Some(NewChatStart { worktree, tools }) => format!(
                "A new chat works {} and **{}** start helpers.",
                if worktree { "in **a git worktree of its own**" } else { "**in the folder itself**" },
                if tools { "can" } else { "cannot" }
            ),
        };
        let mut hint = "New chat shows both, to change for one chat or to keep for one folder. The same in every place.".to_owned();
        let own: Vec<_> =
            self.models.workspace.read(cx).state.folders.iter().filter(|f| f.start.is_some()).map(|f| f.path.as_str()).collect();
        if !own.is_empty() {
            let more = own.len().saturating_sub(3);
            let more = if more > 0 { format!(" and {more} more") } else { String::new() };
            hint.push_str(&format!(" Kept for a folder: {}{more}.", own.iter().take(3).copied().collect::<Vec<_>>().join(", ")));
        }
        let worktree = start.map(|start| start.worktree);
        let tools = start.map(|start| start.tools);
        let about = worktree.map_or_else(|| self.prefs_not_known().into(), worktree_says);
        let flip = self.act(cx, |v, _, cx| v.set_prefs(|x| x.new_chat.worktree = !x.new_chat.worktree, cx));
        let control = self.toggle("settings-new-worktree", worktree, flip, d);
        let first = ui::setting_row("settings-new-worktree-row", p, d.tips, "Start in a git worktree", about, control);
        let about = tools.map_or_else(|| self.prefs_not_known().into(), tools_says);
        let flip = self.act(cx, |v, _, cx| v.set_prefs(|x| x.new_chat.tools = !x.new_chat.tools, cx));
        let control = self.toggle("settings-new-tools", tools, flip, d);
        let second = ui::next_setting_row("settings-new-tools-row", p, d.tips, "Give Luna tools", about, control);
        vec![
            sentence(p, d.narrow, &say).into_any_element(),
            ui::note(p, hint).into_any_element(),
            ui::card(p).child(first).child(second).into_any_element(),
            card(p, "In every chat")
                .child(self.copy_row(d, cx))
                .child(self.waiting_row(d, cx))
                .child(self.waiting_texts_row(d, cx))
                .into_any_element(),
        ]
    }

    fn copy_row(&self, d: &Draw<'_>, cx: &Context<Self>) -> impl IntoElement + use<> {
        let copy = self.known(&self.copy_on_select, cx).map(String::as_str);
        let about = copy.map_or_else(|| self.not_known(cx), copy_says);
        let choices = COPY_ON_SELECT
            .iter()
            .map(|&(value, label)| (label.into(), copy == Some(value), self.act(cx, move |v, _, cx| v.set_copy_on_select(value, cx))));
        let control = self.choices("settings-copy-on-select", choices.collect(), copy.is_some(), d.p);
        ui::setting_row("settings-copy-on-select-row", d.p, d.tips, "Copy text as you select it", about, control)
    }

    fn waiting_row(&self, d: &Draw<'_>, cx: &Context<Self>) -> impl IntoElement + use<> {
        let on = self.known(&self.waiting, cx).map(|waiting| waiting.on);
        let about = on.map_or_else(|| self.not_known(cx), waiting_says);
        let flip = self.act(cx, |v, _, cx| {
            if let Some(waiting) = v.waiting.clone() {
                v.set_waiting(WaitingTexts { on: !waiting.on, ..waiting }, cx);
            }
        });
        let control = self.toggle("settings-waiting", on, flip, d);
        ui::next_setting_row("settings-waiting-row", d.p, d.tips, "Show chats that ask you something", about, control)
    }

    fn waiting_texts_row(&self, d: &Draw<'_>, cx: &Context<Self>) -> impl IntoElement + use<> {
        let waiting = self.known(&self.waiting, cx);
        let about = waiting.map_or_else(|| self.not_known(cx), |waiting| texts_say(&waiting.texts));
        let save = self.act(cx, |v, _, cx| v.save_waiting(cx));
        let changed = self.waiting_typed(cx).is_some();
        let control = div()
            .flex()
            .items_center()
            .gap(u(6.))
            .child(
                ui::field(d.p, &self.waiting_field, waiting.is_some() && self.waiting_loaded)
                    .w(u(if d.narrow { 170. } else { 244. }))
                    .selector(|| "settings-waiting-input".into()),
            )
            .child(self.stop(ui::primary("settings-waiting-save", d.p, "Save", changed, save), changed));
        ui::next_setting_row("settings-waiting-texts-row", d.p, d.tips, "Texts to look for", about, control)
    }

    /// A few choices in one row that takes the keyboard, each `{id}-{i}`.
    fn choices(&self, id: &str, choices: Vec<(SharedString, bool, OnClick)>, enabled: bool, p: &Palette) -> Div {
        let mut row = ui::Segmented::new().enabled(enabled);
        if self.reachable() {
            row = row.keyboard();
        }
        for (i, (label, on, on_click)) in choices.into_iter().enumerate() {
            row = row.segment(ui::Segment { id: format!("{id}-{i}"), label, on, tip: None, on_click });
        }
        row.render(p, false)
    }

    // ------------------------------------------------------------- Helpers

    pub(super) fn helpers_page(&self, d: &Draw<'_>, cx: &Context<Self>) -> Vec<AnyElement> {
        let p = d.p;
        let helpers = self.known(&self.helpers, cx).cloned();
        let say = match &helpers {
            None => self.not_known(cx),
            Some(h) => {
                format!(
                    "One chat can have up to **{}** at work at once, their own helpers included.",
                    plural(h.max_helpers as usize, "helper")
                )
            }
        };
        let card = ui::card(p)
            .child(self.most_row(helpers.as_ref(), d, cx))
            .child(self.compact_row(helpers.as_ref(), d, cx))
            .child(self.closed_row(d, cx));
        let chats = helpers.as_ref().is_none_or(|h| h.agent_settings.is_some());
        let chats = chats.then(|| self::card(p, "Chats on This PC").child(self.agent_settings_row(helpers.as_ref(), d, cx)));
        let mut parts = vec![
            sentence(p, d.narrow, &say).into_any_element(),
            ui::note(p, "Limits and closed accounts are the same in every place: Luna sends them to its environments.").into_any_element(),
            card.into_any_element(),
        ];
        parts.extend(chats.map(IntoElement::into_any_element));
        parts
    }

    fn agent_settings_row(&self, helpers: Option<&HelperSettings>, d: &Draw<'_>, cx: &Context<Self>) -> impl IntoElement + use<> {
        let on = helpers.and_then(|h| h.agent_settings);
        let about = on.map_or_else(|| self.not_known(cx), agent_settings_say);
        let flip = self.act(cx, move |v, _, cx| {
            if let Some(on) = on {
                v.set_agent_settings(!on, cx);
            }
        });
        let control = self.stop(ui::switch("settings-agent-settings", d.p, on.unwrap_or_default(), on.is_some(), flip), on.is_some());
        ui::setting_row("settings-agent-settings-row", d.p, d.tips, "Let chats read and change Luna's settings", about, control)
    }

    fn most_row(&self, helpers: Option<&HelperSettings>, d: &Draw<'_>, cx: &Context<Self>) -> impl IntoElement + use<> {
        let to = |n: u32| self.act(cx, move |v, _, cx| v.set_max_helpers(n, cx));
        let dec = helpers.filter(|h| h.max_helpers > h.min).map(|h| to(h.max_helpers - 1));
        let inc = helpers.filter(|h| h.max_helpers < h.max).map(|h| to(h.max_helpers + 1));
        let value = helpers.map_or_else(|| "–".to_owned(), |h| h.max_helpers.to_string());
        let about = helpers.map_or_else(|| self.not_known(cx), |h| most_says(h.max_helpers));
        let control = ui::stepper("settings-helpers", d.p, value, dec, inc, self.reachable());
        ui::setting_row("settings-helpers-row", d.p, d.tips, "Helpers at work in one chat", about, control)
    }

    fn compact_row(&self, helpers: Option<&HelperSettings>, d: &Draw<'_>, cx: &Context<Self>) -> impl IntoElement + use<> {
        let tokens = helpers.map(|h| h.delegate_auto_compact_tokens);
        let about = tokens.map_or_else(|| self.not_known(cx), compact_says);
        let set = |n: u32| self.act(cx, move |v, _, cx| v.set_delegate_auto_compact_tokens(n, cx));
        let at = tokens.filter(|n| *n != 0);
        let choices = [("CLI decides", 0), ("At a size", at.unwrap_or(DELEGATE_COMPACT_DEFAULT))];
        let choices = choices.into_iter().map(|(label, n)| (label.into(), tokens == Some(n), set(n))).collect();
        let step = at.map(|n| {
            let dec = (n > DELEGATE_COMPACT_MIN).then(|| set(n - DELEGATE_COMPACT_STEP));
            let inc = (n < DELEGATE_COMPACT_MAX).then(|| set(n + DELEGATE_COMPACT_STEP));
            ui::stepper("settings-delegate-compact-step", d.p, format!("{}k", n / 1000), dec, inc, self.reachable())
        });
        let choices = self.choices("settings-delegate-compact", choices, tokens.is_some(), d.p);
        let control = div().flex().flex_wrap().justify_end().items_center().gap(u(4.)).child(choices).children(step);
        ui::next_setting_row("settings-delegate-compact-row", d.p, d.tips, "Shorten long conversations", about, control)
    }

    fn closed_row(&self, d: &Draw<'_>, cx: &Context<Self>) -> impl IntoElement + use<> {
        let about = match self.known(&self.closed, cx) {
            None => self.not_known(cx),
            Some(closed) if closed.is_empty() => "None: they may use every account.".into(),
            Some(closed) => format!("{}. Each account's page opens and closes it.", closed.join(", ")),
        };
        let native = self.models.clone();
        let open = self.act(cx, move |_, window, cx| {
            let native = native.clone();
            window.defer(cx, move |window, cx| panels::open_for(Panel::Accounts, native, window, cx));
        });
        let link = self.stop(ui::link("settings-open-accounts", d.p, "Open Accounts", true, open), true);
        ui::next_setting_row("settings-closed-row", d.p, d.tips, "Accounts helpers may not use", about, link)
    }

    // ----------------------------------------------------- Trusted folders

    pub(super) fn trust_page(&self, d: &Draw<'_>, cx: &Context<Self>) -> Vec<AnyElement> {
        let p = d.p;
        let say = "In a trusted folder a chat starts without asking, and the project's own settings and hooks work.";
        let mut parts = vec![
            sentence(p, d.narrow, say).into_any_element(),
            self.trusted_card("Codex on This PC".into(), Target::ThisPc, None, d, cx).into_any_element(),
        ];
        parts.extend(self.environments.read(cx).rows().iter().filter_map(|row| {
            let target = Target::Docker(EnvironmentId::try_from(row.id.clone()).ok()?);
            Some(self.trusted_card(format!("Codex on {}", row.name), target, Some(row), d, cx).into_any_element())
        }));
        parts.push(
            card(p, "Claude Code")
                .child(
                    ui::note(p, "Claude Code trusts one folder at a time, for one account. New chat asks where it is needed.").px(u(10.)),
                )
                .into_any_element(),
        );
        parts.push(ui::note(p, "A folder you trusted for one Codex chat alone is not listed here.").into_any_element());
        parts
    }

    fn trusted_card(&self, title: String, target: Target, row: Option<&Environment>, d: &Draw<'_>, cx: &Context<Self>) -> Div {
        let p = d.p;
        let head = |title: String| div().px(u(10.)).pb(u(2.)).font_weight(FontWeight::BOLD).text_size(u(13.)).truncate().child(title);
        if let Some(row) = row
            && let Err(why) = self.guest(row, cx)
        {
            let id = format!("settings-trusted-row-{}", row.id);
            let way = self.way(&format!("settings-trusted-{}", row.id), row, p, cx);
            let about = "Its folders show while it runs and Luna has contact with it.";
            return ui::card(p).child(head(title)).child(ui::setting_row(&id, p, d.tips, why, about, div().children(way)));
        }
        let guest = row.and_then(|row| self.guest_trust.get(&row.id));
        let (key, roots, hooks, scope) = match &target {
            Target::ThisPc => (
                String::new(),
                self.known(&self.trusted, cx),
                self.known(&self.trust_codex_hooks, cx).copied(),
                Some(Attachment::capture(&self.models.host)),
            ),
            Target::Docker(id) => (
                format!("-{}", id.as_str()),
                guest.and_then(|g| g.roots.as_ref()),
                guest.and_then(|g| g.hooks),
                guest.map(|g| g.scope.clone()),
            ),
        };
        let saving = self.trust_writes.get(&target).is_some_and(|pending| pending.ensure_current().is_ok());
        let error = guest.and_then(|g| g.error.clone());
        let ready = roots.is_some() && !saving && error.is_none();
        let wait: Vec<SharedString> = if saving { vec!["Saving the folders…".into()] } else { Vec::new() };
        let mut list = ui::card(p).child(head(title));
        list = list.children(error.map(|why| ui::alert(p, Tone::Trouble, format!("{why} Luna tries again by itself.")).mx(u(10.))));
        match (roots, &scope) {
            (Some(roots), Some(scope)) => {
                if roots.is_empty() {
                    list = list.child(ui::note(p, "None. Codex asks in each new project.").px(u(10.)).py(u(4.)));
                }
                for (i, root) in roots.iter().enumerate() {
                    let paths = scope.session_paths();
                    let (on, of, gone) = (scope.clone(), target.clone(), root.clone());
                    let remove = self.act(cx, move |v, _, cx| v.edit_trusted_on(&on, of.clone(), gone.clone(), false, cx));
                    let path = ui::target_path(p, paths, root).id(SharedString::from(format!("settings-trusted-path{key}-{i}")));
                    let path = path.tip(d.tips, p, vec![paths.full_display(root).into_owned().into()]);
                    let button = ui::button(&format!("settings-trusted-remove{key}-{i}"), p, "Remove", ready, remove);
                    let button = self.stop(button, ready).tip(d.tips && !wait.is_empty(), p, wait.clone());
                    list = list.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(10.))
                            .px(u(10.))
                            .py(u(3.))
                            .child(div().flex().flex_col().flex_1().min_w_0().child(path).child(ui::note(p, "and every project inside it")))
                            .child(button),
                    );
                }
            }
            _ if row.is_none() => list = list.child(ui::note(p, self.not_known(cx)).px(u(10.)).py(u(4.))),
            _ => list = list.child(ui::note(p, "Not read yet.").px(u(10.)).py(u(4.))),
        }
        let of = target.clone();
        let add = self.act(cx, move |v, window, cx| v.pick_trusted_folder(of.clone(), window, cx));
        let add = self.stop(ui::button(&format!("settings-trusted-add{key}"), p, "Add a folder…", ready, add), ready);
        let add = add.tip(d.tips && !wait.is_empty(), p, wait);
        list.child(div().flex().px(u(10.)).py(u(3.)).child(add)).child(self.hooks_row(&key, target, hooks, scope.filter(|_| ready), d, cx))
    }

    fn hooks_row(
        &self,
        key: &str,
        target: Target,
        hooks: Option<bool>,
        scope: Option<Attachment>,
        d: &Draw<'_>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let here = target == Target::ThisPc;
        let about = match hooks {
            None => div().child("Whether you review a new or changed hook in Codex first."),
            Some(true) => ui::marked(d.p, Tone::Attention, div().min_w_0().child(hooks_say(true, here))),
            Some(false) => div().child(hooks_say(false, here)),
        };
        let ready = hooks.is_some() && scope.is_some();
        let flip = self.act(cx, move |v, _, cx| {
            if let (Some(on), Some(scope)) = (hooks, &scope) {
                match &target {
                    Target::ThisPc => v.set_trust_codex_hooks(!on, cx),
                    Target::Docker(id) => v.set_guest_trust_codex_hooks(id.as_str().into(), scope, !on, cx),
                }
            }
        });
        let id = format!("settings-trust-codex-hooks{key}");
        let control = self.stop(ui::switch(&id, d.p, hooks.unwrap_or_default(), ready, flip), ready);
        let label = match here {
            true => "Run shared hooks and the hooks of these projects without review",
            false => "Run the hooks of these projects without review",
        };
        ui::next_setting_row(&format!("settings-trust-codex-hooks-row{key}"), d.p, d.tips, label, about, control)
    }

    // ------------------------------------------------------------- This PC

    pub(super) fn pc_page(&self, d: &Draw<'_>, cx: &Context<Self>) -> Vec<AnyElement> {
        let p = d.p;
        let awake = self.awake(cx);
        let say = match awake {
            None => self.not_known(cx),
            Some(true) => "This PC **stays awake** while sessions work.".into(),
            Some(false) => "This PC **may go to sleep** while sessions work.".into(),
        };
        let about = awake.map_or_else(|| self.not_known(cx), awake_says);
        let flip = self.act(cx, |v, _, cx| {
            if let Some(on) = v.awake(cx) {
                v.models.status.update(cx, |status, cx| status.set_keep_awake(!on, cx));
            }
        });
        let control = self.toggle("settings-keep-awake", awake, flip, d);
        let row = ui::setting_row("settings-keep-awake-row", p, d.tips, "Stay awake while sessions work", about, control);
        vec![
            sentence(p, d.narrow, &say).into_any_element(),
            ui::card(p)
                .child(row)
                .child(ui::note(p, "What this PC does once all is done is set in Power, each time.").px(u(10.)).pb(u(4.)))
                .into_any_element(),
            card(p, "Where Luna keeps things").child(self.accounts_row(d, cx)).child(self.library_row(d, cx)).into_any_element(),
        ]
    }

    /// A folder of Luna's: where it is, whose choice that is, and the way to
    /// another.
    fn place_row(
        &self,
        (id, label): (&str, &'static str),
        at: Option<(&str, bool)>,
        [change, own]: [OnClick; 2],
        d: &Draw<'_>,
        cx: &App,
    ) -> Div {
        let p = d.p;
        let ready = at.is_some() && !self.moving && self.core_says(cx).is_none();
        let about = match at {
            None => div().child(self.not_known(cx)),
            Some((path, default)) => {
                let path: SharedString = path.to_owned().into();
                let whose = if default { "Luna's own place." } else { "You chose it." };
                let shown = ui::path_text(p, path.clone()).id(SharedString::from(format!("{id}-path"))).tip(d.tips, p, vec![path]);
                div().flex().flex_col().min_w_0().child(shown).child(whose)
            }
        };
        let back = at
            .is_some_and(|(_, default)| !default)
            .then(|| self.stop(ui::button(&format!("{id}-own"), p, "Use Luna's own", ready, own), ready));
        let change = self.stop(ui::button(&format!("{id}-change"), p, "Change…", ready, change), ready);
        let control = div().flex().flex_wrap().justify_end().gap(u(4.)).children(back).child(change);
        div().child(ui::setting_row(&format!("{id}-row"), p, d.tips, label, about, control))
    }

    fn accounts_row(&self, d: &Draw<'_>, cx: &Context<Self>) -> Div {
        let at = self.known(&self.accounts_root, cx).map(|root| (root.path.as_str(), root.is_default));
        let ask = |own: bool| self.act(cx, move |v, window, cx| v.question_up(Ask::AccountsRoot { own }, window, cx));
        self.place_row(("settings-accounts-root", "Accounts"), at, [ask(false), ask(true)], d, cx)
    }

    fn library_row(&self, d: &Draw<'_>, cx: &Context<Self>) -> Div {
        let library = self.known(&self.library, cx);
        let at = library.map(|library| (library.root.as_str(), library.is_default));
        let change = self.act(cx, |v, window, cx| v.pick_library(window, cx));
        let own = self.act(cx, |v, _, cx| v.set_library(String::new(), cx));
        let row = self.place_row(("settings-library", "Library"), at, [change, own], d, cx);
        let wrong = library.and_then(|library| match () {
            _ if !library.found => Some("This folder is not there now.".to_owned()),
            _ if library.source_problem.is_some() => library.source_problem.clone(),
            _ if library.removal_confirmation.is_some() => Some("Library has a question before it takes files away.".to_owned()),
            _ => None,
        });
        row.children(wrong.map(|why| {
            let open = self.act(cx, |_, window, cx| window.defer(cx, |window, cx| panels::open(Panel::Library, window, cx)));
            let link = self.stop(ui::link("settings-open-library", d.p, "Open Library", true, open), true);
            let words = div().flex().flex_wrap().gap_x(u(8.)).child(why).child(link);
            ui::marked(d.p, Tone::Attention, words).px(u(10.)).pb(u(6.))
        }))
    }

    /// Whether This PC is kept awake; None until the core says.
    fn awake(&self, cx: &App) -> Option<bool> {
        let status = self.models.status.read(cx);
        (status.power_known() && self.core_says(cx).is_none()).then(|| status.power().keep_awake)
    }

    /// How a page's settings stand, for its line in the list.
    pub(super) fn line(&self, page: Page, cx: &App) -> String {
        let read = if self.core_says(cx).is_some() { "not known now" } else { "not read yet" };
        match page {
            Page::Window => {
                let size = format!("size {:.0}%", scale::current() * 100.);
                let sound = self.prefs(cx).map(|prefs| if prefs.sound { ", sound on" } else { ", sound off" });
                format!("{size}{}", sound.unwrap_or_default())
            }
            Page::Chats => self.prefs(cx).map_or_else(
                || "not read yet".into(),
                |prefs| {
                    let place = if prefs.new_chat.worktree { "in a git worktree" } else { "in the folder itself" };
                    format!("{place}, Luna tools {}", if prefs.new_chat.tools { "on" } else { "off" })
                },
            ),
            Page::Helpers => {
                self.known(&self.helpers, cx).map_or_else(|| read.into(), |h| format!("up to {} for each chat", h.max_helpers))
            }
            Page::Trust => match self.known(&self.trusted, cx) {
                None => read.into(),
                Some(roots) => {
                    let n = roots.len() + self.guest_trust.values().filter_map(|g| g.roots.as_ref()).map(Vec::len).sum::<usize>();
                    if n == 0 { "none".into() } else { format!("{} for Codex", plural(n, "folder")) }
                }
            },
            Page::Pc => match self.awake(cx) {
                None => read.into(),
                Some(true) => "stays awake while sessions work".into(),
                Some(false) => "may sleep while sessions work".into(),
            },
            Page::Updates => self.updates_line(cx),
        }
    }

    /// The browser of an environment's folders, over the panel.
    pub(super) fn browser(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let (id, browser, _) = self.trust_browser.as_ref()?;
        let row = self.environments.read(cx).row(id);
        let title = row.map_or_else(|| "Choose a trusted folder".into(), |row| format!("Choose a trusted folder for {}", row.name));
        let close = self.act(cx, |v, window: &mut Window, cx| {
            v.trust_browser = None;
            v.focus.focus(window, cx);
            cx.notify();
        });
        let body = div().p(u(12.)).tab_group().child(browser.clone());
        let frame = ui::frame(p, "settings-trusted-browser", title, u(620.), close, body);
        Some(div().absolute().inset_0().flex().items_center().justify_center().p(u(12.)).bg(ui::scrim(p)).occlude().child(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each setting's words for the value Luna starts with and for another.
    /// That value itself is the core's own default (`starts`) or the
    /// window's (`Prefs::default`).
    #[test]
    fn each_setting_says_what_luna_starts_with() {
        let on_off = |says: fn(bool) -> String| [says(true), says(false)];
        let cases = [
            ("sound", on_off(sound_says), "Luna starts with it on."),
            ("worktree", on_off(worktree_says), "Luna starts with it on."),
            (
                "tools",
                {
                    let [on, off] = on_off(tools_says);
                    [off, on]
                },
                "Luna starts with it off.",
            ),
            ("copy, on", [copy_says("off"), copy_says("on")], "Luna starts with it off."),
            ("copy, as set", [copy_says("off"), copy_says("account")], "Luna starts with it off."),
            ("waiting", on_off(waiting_says), "Luna starts with it on."),
            (
                "waiting texts",
                [texts_say(&WaitingTexts::default().texts), texts_say(&["NEEDS INPUT".into()])],
                "Luna starts with AWAITING OPERATOR, QUESTIONS:.",
            ),
            ("helpers", [most_says(32), most_says(12)], "Luna starts with 32."),
            ("long conversations", [compact_says(0), compact_says(400_000)], "Luna starts with the CLI deciding when."),
            ("hooks", on_off(|on| hooks_say(on, false)), "Luna starts with it on."),
            ("hooks, shared ones too", on_off(|on| hooks_say(on, true)), "Luna starts with it on."),
            ("awake", on_off(awake_says), "Luna starts with it on."),
        ];
        for (what, [as_it_starts, changed], start) in cases {
            assert!(!as_it_starts.contains("Luna starts with"), "{what}: {as_it_starts}");
            assert!(changed.ends_with(&format!(" {start}")), "{what}: {changed}");
        }
        assert!(Prefs::default().editor.is_empty(), "the editor's row says it starts empty");
    }
}

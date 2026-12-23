//! An account's own hooks: each as the CLI's file has it, and a form for a
//! command. The core reads and writes the files (account_settings/editor/hooks.rs);
//! what is typed here is text of a file, shown escaped and never run.

use super::{Account, Identity, badge, label};
use crate::account_hooks::{Change, Draft, Effect, Effects, Fate, FileHooks, Hook, HookFile, Outlook, Review};
use crate::host::Attachment;
use crate::kit::text::{unsafe_text, visible};
use crate::kit::{self as ui, Button, Confirm, DropItem, Dropdown, OnClick, Tone};
use crate::panels::{Provider, Save, ask, cmd};
use crate::scale::u;
use crate::selector::Selector;
use crate::theme::Palette;
use gpui::{
    AnyElement, App, AppContext, Context, Div, Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement, ParentElement, Render,
    ScrollHandle, Styled, Subscription, Window, div,
};
use gpui_component::input::{InputEvent, InputState};
use serde_json::json;
use std::rc::Rc;

const SAVING: &str = "Saving...";

/// A change that waits for a yes: a removal, or one that does something to
/// other hooks too.
struct Asked {
    file: HookFile,
    revision: Option<String>,
    change: Change,
    /// What the hook to remove runs.
    removes: Option<String>,
    effects: Effects,
}

fn event_of(change: &Change) -> &str {
    match change {
        Change::Add { hook } | Change::Edit { hook, .. } => &hook.event,
        Change::Remove { at } => &at.event,
    }
}

/// What to say when the file is no longer as it was.
fn moved(change: &Change) -> &'static str {
    match change {
        Change::Remove { .. } => "The file changed on disk, so nothing was removed. Check the list and try again.",
        _ => "The file changed on disk. Check the hook and save again.",
    }
}

/// `text` escaped, and cut where it is long.
fn brief(text: &str, max: usize) -> String {
    let text = visible(text);
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

struct Form {
    file: HookFile,
    /// The hook as it was opened; None for a new one.
    was: Option<Hook>,
    revision: Option<String>,
    event: String,
    menu: bool,
    matcher: Entity<InputState>,
    command: Entity<InputState>,
    timeout: Entity<InputState>,
    /// The hook is no longer in the file as it was opened.
    lost: bool,
    _subs: [Subscription; 3],
}

impl Form {
    fn draft(&self, cx: &App) -> Draft {
        let text = |field: &Entity<InputState>| field.read(cx).value().to_string();
        Draft {
            event: self.event.clone(),
            matcher: text(&self.matcher),
            command: text(&self.command),
            timeout: text(&self.timeout).trim().to_owned(),
        }
    }

    fn changed(&self, cx: &App) -> bool {
        self.was.as_ref().is_none_or(|was| self.draft(cx) != draft_of(was))
    }
}

fn draft_of(hook: &Hook) -> Draft {
    Draft {
        event: hook.at.event.clone(),
        matcher: hook.matcher.clone().unwrap_or_default(),
        command: hook.runs.clone(),
        timeout: hook.timeout.clone().unwrap_or_default(),
    }
}

/// The hook as its file has it, without what was found out about it.
fn as_filed(hook: &Hook) -> Hook {
    Hook { missing: None, review: None, ..hook.clone() }
}

/// Where a file is changed when not here. Edit settings opens only the CLI's
/// settings file.
fn by_hand(file: HookFile) -> &'static str {
    match file {
        HookFile::Settings | HookFile::Config => "Use Edit settings for it.",
        HookFile::Hooks => "Use another editor for it.",
    }
}

pub(super) struct HooksDialog {
    host: Attachment,
    account: Account,
    id: Option<String>,
    close: OnClick,
    palette: Palette,
    files: Vec<FileHooks>,
    read: bool,
    busy: Option<&'static str>,
    error: Option<String>,
    form: Option<Form>,
    asked: Option<Asked>,
    scroll: ScrollHandle,
    focus: FocusHandle,
}

impl HooksDialog {
    pub fn new(host: Attachment, account: Account, close: OnClick, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut dialog = Self {
            host,
            account,
            id: None,
            close,
            palette,
            files: Vec::new(),
            read: false,
            busy: None,
            error: None,
            form: None,
            asked: None,
            scroll: ScrollHandle::new(),
            focus,
        };
        dialog.load(None, cx);
        dialog
    }

    pub fn set_palette(&mut self, p: Palette, cx: &mut Context<Self>) {
        self.palette = p;
        cx.notify();
    }

    pub fn saving(&self) -> bool {
        self.busy == Some(SAVING)
    }

    /// Escape leaves what is open over the list before the list.
    pub fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        cx.notify();
        if self.asked.take().is_some() {
            return false;
        }
        if let Some(form) = self.form.as_mut().filter(|f| f.menu) {
            form.menu = false;
            return false;
        }
        if self.saving() {
            return false;
        }
        if self.form.is_some() {
            self.back(window, cx);
            return false;
        }
        true
    }

    fn act(&self, cx: &Context<Self>, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> OnClick {
        let this = cx.weak_entity();
        Rc::new(move |window, cx| {
            let _ = this.update(cx, |v, cx| f(v, window, cx));
        })
    }

    fn ready(&self) -> bool {
        self.busy.is_none() && self.asked.is_none()
    }

    /// Reads the hooks again. `moved` is what to say of a change that found
    /// the file no longer as it was.
    fn load(&mut self, moved: Option<&'static str>, cx: &mut Context<Self>) {
        self.busy = Some("Reading hooks...");
        let (host, account, id) = (self.host.clone(), self.account.clone(), self.id.clone());
        cx.spawn(async move |this, cx| {
            let result = async {
                let args = json!({ "provider": account.provider, "name": account.name });
                let identity = ask::<Identity>(&host, cmd::EDIT_ACCOUNT_IDENTITY, args).await?;
                if identity.path != account.path || id.is_some_and(|id| id != identity.id) {
                    return Err("The account folder has changed. Open the account again.".into());
                }
                let args = json!({ "provider": account.provider, "name": account.name, "accountId": identity.id });
                Ok::<_, String>((identity.id, ask::<Vec<FileHooks>>(&host, cmd::ACCOUNT_HOOKS, args).await?))
            }
            .await;
            let _ = this.update(cx, |v, cx| {
                v.busy = None;
                match result {
                    Ok(_) if v.host.ensure_current().is_err() => {
                        v.files.clear();
                        v.error = Some("The session core has changed. Open the account again.".into());
                    }
                    Ok((id, files)) => {
                        v.id = Some(id);
                        v.files = files;
                        v.read = true;
                        if let Some(moved) = moved {
                            v.error = Some(moved.into());
                            v.follow_file();
                        }
                    }
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The open form, on the file as it is now: with the same hook in the
    /// same place, what was typed can still be saved.
    fn follow_file(&mut self) {
        let Some(form) = &mut self.form else { return };
        let file = self.files.iter().find(|f| f.file == form.file);
        form.revision = file.and_then(|f| f.revision.clone());
        if let Some(was) = &form.was {
            form.lost = !file.is_some_and(|f| f.hooks.iter().any(|h| as_filed(h) == as_filed(was)));
            if form.lost {
                self.error = Some("This hook changed on disk since you opened it. Go back to see it as it is now.".into());
            }
        }
    }

    fn reload(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.ready() && self.form.is_none() {
            self.error = None;
            self.load(None, cx);
        }
    }

    /// The file a new hook goes to: where the hooks are, so that Codex does
    /// not find them in two files, and else the settings file.
    fn file_for_new(&self) -> Option<&FileHooks> {
        let settings = self.files.first()?;
        let other = self.files.get(1).filter(|f| !f.hooks.is_empty() && f.error.is_none());
        Some(other.filter(|_| settings.hooks.is_empty()).unwrap_or(settings))
    }

    fn can_add(&self) -> bool {
        self.ready() && self.form.is_none() && self.file_for_new().is_some_and(|f| f.error.is_none())
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_add() {
            return;
        }
        let Some((file, revision)) = self.file_for_new().map(|f| (f.file, f.revision.clone())) else { return };
        let empty = Draft { event: String::new(), matcher: String::new(), command: String::new(), timeout: String::new() };
        self.open_form(file, revision, None, empty, window, cx);
    }

    fn edit(&mut self, file: HookFile, hook: Hook, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready() || self.form.is_some() || !hook.editable {
            return;
        }
        let revision = self.files.iter().find(|f| f.file == file).and_then(|f| f.revision.clone());
        let draft = draft_of(&hook);
        self.open_form(file, revision, Some(hook), draft, window, cx);
    }

    fn open_form(
        &mut self,
        file: HookFile,
        revision: Option<String>,
        was: Option<Hook>,
        draft: Draft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut field = |text: String, hint: &'static str| cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(text));
        let matcher = field(draft.matcher, "Empty for every one");
        let command = field(draft.command, "Command line");
        let timeout = field(draft.timeout, "Default");
        let subs = [&matcher, &command, &timeout].map(|f| {
            cx.subscribe(f, |v, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    v.error = None;
                    cx.notify();
                }
            })
        });
        command.update(cx, |f, cx| f.focus(window, cx));
        self.error = None;
        self.form =
            Some(Form { file, was, revision, event: draft.event, menu: false, matcher, command, timeout, lost: false, _subs: subs });
        cx.notify();
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_none() && self.form.take().is_some() {
            self.error = None;
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    fn can_save(&self, cx: &App) -> bool {
        self.ready()
            && self
                .form
                .as_ref()
                .is_some_and(|f| !f.lost && !f.event.is_empty() && !f.command.read(cx).value().trim().is_empty() && f.changed(cx))
    }

    fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        if !self.can_save(cx) {
            return;
        }
        let Some(form) = &mut self.form else { return };
        form.menu = false;
        let hook = form.draft(cx);
        let change = match &form.was {
            Some(was) => Change::Edit { at: was.at.clone(), hook },
            None => Change::Add { hook },
        };
        let (file, revision) = (form.file, form.revision.clone());
        self.propose(file, revision, change, None, cx);
    }

    fn ask_remove(&mut self, file: HookFile, hook: Hook, cx: &mut Context<Self>) {
        if self.ready() && self.form.is_none() && hook.removable {
            let revision = self.files.iter().find(|f| f.file == file).and_then(|f| f.revision.clone());
            self.error = None;
            self.propose(file, revision, Change::Remove { at: hook.at }, Some(hook.runs), cx);
        }
    }

    /// Makes the change, or asks first: for a removal, and for one that does
    /// something to another hook. Codex alone keeps a hook's state by its place.
    fn propose(&mut self, file: HookFile, revision: Option<String>, change: Change, removes: Option<String>, cx: &mut Context<Self>) {
        let mut asked = Asked { file, revision, change, removes, effects: Effects::default() };
        if self.account.provider != Provider::Codex {
            return self.ask_or_write(asked, cx);
        }
        self.busy = Some("Checking the file...");
        self.error = None;
        let answer = ask::<Outlook>(&self.host, cmd::ACCOUNT_HOOK_EFFECTS, self.args(&asked));
        cx.spawn(async move |this, cx| {
            let result = answer.await;
            let _ = this.update(cx, |v, cx| {
                v.busy = None;
                match result {
                    Ok(Outlook::Effects { effects }) => {
                        asked.effects = effects;
                        v.ask_or_write(asked, cx);
                    }
                    Ok(Outlook::Conflict { .. }) => v.load(Some(moved(&asked.change)), cx),
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn ask_or_write(&mut self, asked: Asked, cx: &mut Context<Self>) {
        if asked.removes.is_none() && asked.effects == Effects::default() {
            self.write(asked, cx);
        } else {
            self.asked = Some(asked);
            cx.notify();
        }
    }

    fn agree(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(asked) = self.asked.take().filter(|_| self.busy.is_none()) {
            self.write(asked, cx);
        }
    }

    fn args(&self, asked: &Asked) -> serde_json::Value {
        json!({
            "provider": self.account.provider, "name": self.account.name, "accountId": self.id,
            "file": asked.file, "revision": asked.revision, "change": asked.change,
        })
    }

    fn write(&mut self, asked: Asked, cx: &mut Context<Self>) {
        let mut args = self.args(&asked);
        args["effects"] = json!(asked.effects);
        let moved = moved(&asked.change);
        self.busy = Some(SAVING);
        self.error = None;
        let answer = ask::<super::editor::Written>(&self.host, cmd::CHANGE_ACCOUNT_HOOK, args);
        cx.spawn(async move |this, cx| {
            let result = answer.await;
            let _ = this.update(cx, |v, cx| {
                v.busy = None;
                match result {
                    Ok(super::editor::Written::Saved { durability_error, .. }) => {
                        v.form = None;
                        v.load(None, cx);
                        v.error = durability_error;
                    }
                    Ok(super::editor::Written::Conflict { .. }) => v.load(Some(moved), cx),
                    Ok(super::editor::Written::Invalid { .. }) => v.error = Some("The change was refused. Edit the file itself.".into()),
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub fn drive(&mut self, action: &str, text: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let nth = || {
            let n: usize = text.parse().ok()?;
            self.files.iter().flat_map(|f| f.hooks.iter().map(|h| (f.file, h.clone()))).nth(n)
        };
        let field = |form: &Form| match action {
            "matcher" => Some(form.matcher.clone()),
            "command" => Some(form.command.clone()),
            "timeout" => Some(form.timeout.clone()),
            _ => None,
        };
        match action {
            "add" => self.add(window, cx),
            "edit" => {
                let Some((file, hook)) = nth() else { return false };
                self.edit(file, hook, window, cx);
            }
            "remove" => {
                let Some((file, hook)) = nth() else { return false };
                self.ask_remove(file, hook, cx);
            }
            "yes" => self.agree(window, cx),
            "save" => self.save(&Save, window, cx),
            "reload" => self.reload(window, cx),
            "event" | "events" => {
                let Some(form) = &mut self.form else { return false };
                form.menu = action == "events";
                if action == "event" {
                    form.event = text.into();
                }
            }
            _ => {
                let Some(field) = self.form.as_ref().and_then(field) else { return false };
                field.update(cx, |f, cx| f.set_value(text.to_owned(), window, cx));
            }
        }
        cx.notify();
        true
    }

    fn list(&self, tips: bool, cx: &Context<Self>) -> AnyElement {
        let p = &self.palette;
        let ready = self.ready();
        let toolbar = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(u(6.))
            .child(ui::primary("hooks-add", p, "Add hook...", self.can_add(), self.act(cx, Self::add)))
            .child(ui::button("hooks-reload", p, "Reload", ready, self.act(cx, Self::reload)))
            .child(div().flex_1())
            .child(ui::note(p, "Applies to sessions started after saving."));
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut n = 0;
        if let Some(off) = self.files.iter().find(|f| f.off) {
            let why = match off.file {
                HookFile::Settings => {
                    "disableAllHooks is on in settings.json. Claude Code runs none of these hooks, unless a project turns it off."
                }
                _ => "hooks is off under [features] in config.toml. Codex runs none of these hooks.",
            };
            rows.push(div().flex_none().child(ui::alert(p, Tone::Attention, why)).into_any_element());
        }
        for file in &self.files {
            if self.files.len() > 1 {
                let name = file.file.name();
                rows.push(
                    div()
                        .flex_none()
                        .pt(u(4.))
                        .px(u(4.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.text_dim)
                        .child(name)
                        .into_any_element(),
                );
            }
            if let Some(error) = &file.error {
                rows.push(div().flex_none().child(ui::alert(p, Tone::Trouble, error.clone())).into_any_element());
                continue;
            }
            if file.will_overwrite_on_sync {
                rows.push(self.sync_warning().into_any_element());
            }
            if let Some(why) = &file.not_loaded {
                let why = format!("Codex loads no hook from {}: {}.", file.file.name(), visible(why));
                rows.push(div().flex_none().child(ui::alert(p, Tone::Trouble, why)).into_any_element());
            }
            for hook in &file.hooks {
                rows.push(self.card(n, file.file, hook, tips, cx).into_any_element());
                n += 1;
            }
            if file.cut {
                rows.push(ui::note(p, format!("The file has more hooks than are listed here. {}", by_hand(file.file))).into_any_element());
            }
            if file.hooks.is_empty() && self.files.len() > 1 {
                rows.push(ui::note(p, "No hooks").px(u(4.)).into_any_element());
            }
        }
        if n == 0 && self.read && self.files.len() == 1 && self.files[0].error.is_none() {
            rows.push(
                ui::note(p, "This account has no hooks of its own. Hooks from a project, a plugin or Luna are not listed here.")
                    .p(u(4.))
                    .into_any_element(),
            );
        }
        let area = div().flex_1().min_h_0().flex().flex_col().gap(u(6.)).children(rows);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(u(8.))
            .child(toolbar)
            .child(ui::scroll("hooks-scroll", p, area).tracked(&self.scroll))
            .into_any_element()
    }

    fn sync_warning(&self) -> Div {
        div().flex_none().child(ui::alert(&self.palette, Tone::Attention, "Sync can replace this file with the parent account's settings."))
    }

    fn card(&self, n: usize, file: HookFile, hook: &Hook, tips: bool, cx: &Context<Self>) -> Div {
        let p = &self.palette;
        let ready = self.ready();
        let (edit, remove) = (hook.clone(), hook.clone());
        let codex = self.account.provider == Provider::Codex;
        let head = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(u(6.))
            .child(label(format!("hook-event-{n}"), p, visible(&hook.at.event), false, tips).max_w(u(220.)).font_weight(FontWeight::BOLD))
            .children(hook.matcher.as_ref().filter(|m| !m.is_empty()).map(|m| {
                label(format!("hook-matcher-{n}"), p, format!("matcher {}", visible(m)), false, tips).max_w(u(200.)).text_color(p.text_dim)
            }))
            .children((!hook.kind.is_empty() && hook.kind != "command").then(|| ui::tag(p, visible(&hook.kind))))
            .children(hook.missing.as_ref().map(|_| ui::badge(p, Some(p.error), "Script missing")))
            .children(hook.review.map(|review| match review {
                Review::Needed => ui::badge(p, Some(p.attention), "Needs review in Codex"),
                Review::Off => ui::badge(p, None, "Turned off in Codex"),
            }))
            .child(div().flex_1())
            .children(hook.editable.then(|| {
                let edit = self.act(cx, move |v, window, cx| v.edit(file, edit.clone(), window, cx));
                ui::button(&format!("hook-edit-{n}"), p, "Edit...", ready, edit)
            }))
            .children(hook.removable.then(|| {
                Button::new(format!("hook-remove-{n}"), "Remove...")
                    .danger()
                    .enabled(ready)
                    .on_click_rc(self.act(cx, move |v, _, cx| v.ask_remove(file, remove.clone(), cx)))
                    .render(p)
            }));
        let mut more: Vec<String> = hook.timeout.iter().map(|t| format!("timeout {}", visible(t))).collect();
        more.extend(hook.fields.iter().map(|f| visible(f)));
        let elsewhere = match (hook.editable, hook.removable) {
            (true, _) => None,
            (false, true) if hook.kind == "command" => Some("Its text does not fit the form here."),
            (false, true) => Some("Luna edits only command hooks here."),
            (false, false) => Some("Not a hook in a form Luna knows."),
        }
        .map(|why| format!("{why} {}", by_hand(file)));
        ui::card(p)
            .selector(move || format!("hook-{n}"))
            .child(head)
            .children(hook.runs_key.as_ref().map(|key| ui::note(p, visible(key))))
            .children((!hook.runs.is_empty()).then(|| {
                div()
                    .flex()
                    .child(ui::well(p, label(format!("hook-runs-{n}"), p, visible(&hook.runs), false, tips).text_color(p.text)).w_full())
            }))
            .children((!more.is_empty()).then(|| {
                let more = more.join(" · ");
                label(format!("hook-more-{n}"), p, more, false, tips).text_color(p.text_dim)
            }))
            .children(hook.missing.as_ref().map(|path| {
                ui::marked(p, Tone::Trouble, label(format!("hook-missing-{n}"), p, format!("Not found: {}", visible(path)), false, tips))
            }))
            .children(
                (codex && hook.review == Some(Review::Needed)).then(|| ui::note(p, "Codex runs it once you approve it there, in /hooks.")),
            )
            .children(
                (codex && matches!(hook.kind.as_str(), "prompt" | "agent"))
                    .then(|| ui::note(p, format!("Codex does not run {} hooks.", hook.kind))),
            )
            .children(elsewhere.map(|why| ui::note(p, why)))
    }

    fn form(&self, form: &Form, cx: &Context<Self>) -> AnyElement {
        let p = &self.palette;
        let ready = self.ready();
        let known = form.file.events();
        // One this Luna does not know stays a choice for the hook that has it.
        let own = form.was.as_ref().map(|w| w.at.event.as_str()).filter(|e| !known.contains(e));
        let items = own
            .into_iter()
            .chain(known.iter().copied())
            .map(|event| {
                let name = event.to_owned();
                DropItem {
                    label: visible(event).into(),
                    chosen: form.event == event,
                    enabled: true,
                    group: None,
                    pick: self.act(cx, move |v, _, cx| {
                        if let Some(form) = &mut v.form {
                            form.event.clone_from(&name);
                            form.menu = false;
                            v.error = None;
                        }
                        cx.notify();
                    }),
                }
            })
            .collect();
        let menu = |open: Option<bool>| {
            self.act(cx, move |v, _, cx| {
                if let Some(form) = &mut v.form {
                    form.menu = open.unwrap_or(!form.menu);
                }
                cx.notify();
            })
        };
        let events = Dropdown {
            id: "hook-events".into(),
            face: if form.event.is_empty() { "Choose an event".into() } else { visible(&form.event).into() },
            open: form.menu && ready,
            enabled: ready && !form.lost,
            width: u(220.),
            items,
            on_toggle: menu(None),
            on_close: menu(Some(false)),
        }
        .render(p);
        let input = |id: &'static str, field: &Entity<InputState>| ui::field(p, field, ready && !form.lost).selector(move || id.into());
        let key = form.was.as_ref().and_then(|w| w.runs_key.as_ref());
        let names = if key.is_some() { u(120.) } else { u(70.) };
        let row = |name: String, control: AnyElement| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(u(8.))
                .child(div().flex_none().w(names).font_weight(FontWeight::BOLD).child(name))
                .child(control)
        };
        let wide = |id, field| div().flex_1().min_w_0().child(input(id, field)).into_any_element();
        // The fields show their text as it is, so what it hides is told below.
        let hidden = |field: &Entity<InputState>| {
            let text = field.read(cx).value();
            text.contains(unsafe_text).then(|| {
                let shown = format!("With its hidden characters: {}", brief(&text, 400));
                ui::marked(p, Tone::Trouble, div().flex_1().min_w_0().child(shown))
            })
        };
        let kept = form.was.as_ref().map(|w| w.fields.iter().map(|f| visible(f)).collect::<Vec<_>>().join(" · ")).filter(|f| !f.is_empty());
        let warned = self.files.iter().any(|f| f.file == form.file && f.will_overwrite_on_sync);
        let codex = self.account.provider == Provider::Codex;
        let area = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(u(8.))
            .children(warned.then(|| self.sync_warning()))
            .child(row("Event".into(), events.into_any_element()))
            .child(row("Matcher".into(), wide("hook-matcher", &form.matcher)))
            .children(hidden(&form.matcher))
            .child(row(key.map_or_else(|| "Command".into(), |key| visible(key)), wide("hook-command", &form.command)))
            .children(hidden(&form.command))
            .child(row(
                "Timeout".into(),
                div()
                    .flex()
                    .items_center()
                    .gap(u(6.))
                    .child(div().w(u(110.)).child(input("hook-timeout", &form.timeout)))
                    .child(ui::note(p, "seconds"))
                    .into_any_element(),
            ))
            .children(kept.map(|kept| ui::note(p, format!("Kept as it is: {kept}"))))
            .child(ui::note(p, format!("Luna writes this to {} and does not run it.", form.file.name())))
            .children(codex.then(|| {
                ui::note(
                    p,
                    "Codex asks you to review a new or changed hook before it runs it, unless it already trusts the same one at its place.",
                )
            }));
        let buttons = div()
            .flex()
            .flex_none()
            .justify_end()
            .gap(u(6.))
            .child(ui::button("hook-cancel", p, "Cancel", self.busy.is_none(), self.act(cx, Self::back)))
            .child(ui::primary(
                "hook-save",
                p,
                format!("Save  {}+S", crate::keys::primary_modifier()),
                self.can_save(cx),
                self.act(cx, |v, w, cx| v.save(&Save, w, cx)),
            ));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(u(8.))
            .child(ui::scroll("hook-form-scroll", p, area))
            .child(buttons)
            .into_any_element()
    }

    fn question(&self, asked: &Asked, p: &Palette, cx: &Context<Self>) -> Div {
        let (title, yes) = match &asked.removes {
            Some(_) => ("Remove this hook?", "Remove"),
            None => ("Save this hook?", "Save"),
        };
        let confirm = Confirm {
            title: title.into(),
            body: asked_text(asked).into(),
            yes: yes.into(),
            on_yes: self.act(cx, Self::agree),
            on_no: self.act(cx, |v, _, cx| {
                v.asked = None;
                cx.notify();
            }),
        };
        match asked.effects.hooks.is_empty() {
            true => confirm.render(p, "hooks-question"),
            false => confirm.listing(p, "hooks-question", effect_lines(&asked.effects)),
        }
    }
}

/// The question's text: what goes, then what the lines below it are about.
fn asked_text(asked: &Asked) -> String {
    let mut lines = Vec::new();
    if let Some(runs) = &asked.removes {
        lines.push(format!("This takes the hook on {} out of {}.", brief(event_of(&asked.change), 40), asked.file.name()));
        if !runs.is_empty() {
            lines.push(format!("It has: {}", brief(runs, 100)));
        }
    }
    let hooks = &asked.effects.hooks;
    if hooks.iter().any(|effect| !effect.own) {
        lines.push("Codex keeps what you approved or turned off by a hook's place, and this changes places:".into());
    } else if !hooks.is_empty() {
        lines.push("Codex keeps what you approved or turned off by a hook's place, and has kept something for this one:".into());
    }
    lines.join("\n")
}

/// What happens to each hook, in the order the core gives them.
fn effect_lines(effects: &Effects) -> Vec<String> {
    let line = |effect: &Effect| {
        let who = match (effect.own, effect.runs.as_str()) {
            (true, _) => "This hook".into(),
            (false, "") => format!("A hook on {}", brief(&effect.event, 40)),
            (false, runs) => brief(runs, 60),
        };
        let fate = match effect.fate {
            Fate::Off => "will be turned off",
            Fate::On => "is turned off and will run again",
            Fate::OnNeedsReview => "is no longer turned off and needs your review",
            Fate::NeedsReview => "needs your review again",
            Fate::Approved if effect.own => "runs at once, without a review: Codex already trusts it there",
            Fate::Approved => "will count as approved and run",
        };
        format!("• {who} – {fate}")
    };
    effects.hooks.iter().map(line).collect()
}

impl Render for HooksDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let tips = ui::tips_on(window);
        let title = match &self.form {
            None => "Hooks",
            Some(form) if form.was.is_some() => "Edit hook",
            Some(_) => "Add hook",
        };
        let head = div()
            .flex()
            .items_center()
            .gap(u(8.))
            .child(div().flex_none().font_weight(FontWeight::BOLD).child(title))
            .child(badge(p, self.account.provider))
            .child(label("hooks-account", p, self.account.name.as_str(), false, tips).max_w(u(140.)).font_weight(FontWeight::BOLD))
            .child(super::path_label("hooks-path", p, self.host.session_paths(), &self.account.path, tips).flex_1());
        let content = match &self.form {
            Some(form) => self.form(form, cx),
            None => self.list(tips, cx),
        };
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(u(8.))
            .p(u(10.))
            .child(content)
            .children(self.busy.map(|busy| ui::note(p, busy)))
            .children(self.error.as_ref().map(|e| ui::alert(p, Tone::Trouble, e.clone()).id("hooks-error")));
        let frame = ui::frame_title(p, "account-hooks", head, u(760.), self.close.clone(), body)
            .h(u(560.))
            .relative()
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::save));
        let question = self.asked.as_ref().map(|asked| self.question(asked, p, cx));
        super::editor::editor_scrim(p, frame.children(question))
    }
}

#[cfg(test)]
impl HooksDialog {
    /// The question that is open.
    pub fn test_question(&self) -> Option<String> {
        let text = |asked: &Asked| [vec![asked_text(asked)], effect_lines(&asked.effects)].concat().join("\n");
        self.asked.as_ref().map(text)
    }

    /// Whether the form can be saved, and what is said at the foot.
    pub fn test_state(&self, cx: &App) -> (bool, Option<String>) {
        (self.can_save(cx), self.error.clone())
    }
}

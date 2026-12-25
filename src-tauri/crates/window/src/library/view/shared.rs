//! The page of one of the Library's own hooks: what it runs, the accounts
//! ticked for it and how it stands on each. Its form, and the approval that
//! has all a yes covers, are over the panel.

use super::super::hooks::{Copy, brief, effect_lines, event_when};
use super::super::shared::{
    Approval, At, Editing, Lines, Question, Settled, SharedHooks, Side, Way, changes, ends_text, events, folder_text, has_event,
    not_just_runs, note_text, place_note, provider_of, row_key, runs_away, same_command, script_lines, spelled, takes_out, takes_over,
    told_away, what_it_is, will_run,
};
use super::page::{line, set};
use super::*;
use crate::dialogs::{ROUND_CONTEXT, keys};
use crate::kit::text::show;
use crate::kit::{DropItem, Dropdown};
use crate::panels::Provider;
use crate::shared_hooks::{
    Command, Contact, Covered, Environment, Folder, Form, Interpreter, MAX_SCRIPT, Note, On, Program, SharedHook, Standing, View as Offer,
};
use gpui_component::input::Editor;

fn seconds(timeout: Option<u32>) -> String {
    match timeout {
        None => "The CLI's own".into(),
        Some(1) => "1 second".into(),
        Some(n) => format!("{n} seconds"),
    }
}

/// An event in words, with its own name where the words are others.
fn event_label(event: &str) -> String {
    match event_when(event) {
        when if when == format!("on {}", visible(event)) => visible(event),
        when => format!("{} · {}", cap(&when), visible(event)),
    }
}

/// What it runs in one CLI, in a box of its own; why that is nothing.
fn command(p: &Palette, command: &Command) -> Div {
    let words = (!command.words.is_empty()).then(|| {
        let text = div().px(u(8.)).py(u(4.)).child(incoming::wrap(&spelled(&command.words)));
        ui::inset(p, text).h_auto()
    });
    let problem = command.problem.as_ref().map(|why| {
        let why = visible(why.trim_end_matches('.'));
        ui::note(p, if words.is_some() { format!("Waits: {why}.") } else { format!("Does not get it: {why}.") }).pt(u(2.))
    });
    div().flex().flex_col().min_w_0().gap(u(2.)).children(words).children(problem)
}

/// The matcher as it is written, or in Luna's own words, set apart from any
/// that a matcher could have, that there is none.
fn only_for(p: &Palette, form: &Form) -> Div {
    let text = div().min_w_0().pt(u(2.));
    match form.matcher.is_empty() {
        true => text.text_color(p.text_dim).italic().child("Every one"),
        false => text.child(incoming::wrap(&show(&form.matcher))),
    }
}

/// Review's ground for what goes and what comes.
fn ground(p: &Palette, side: Side) -> Option<Hsla> {
    match side {
        Side::Both => None,
        Side::Gone => Some(p.error.opacity(0.22)),
        Side::New => Some(p.ok.opacity(0.22)),
    }
}

/// When it runs and what, as the page has it.
fn facts(p: &Palette, form: &Form, claude: &Command, codex: &Command) -> Div {
    let what = |text: String| div().min_w_0().pt(u(2.)).child(incoming::wrap(&text));
    ui::card(p)
        .child(set(p, "When", true, what(event_label(&form.event))))
        .child(set(p, "Only for", false, only_for(p, form)))
        .child(set(p, "Timeout", false, what(seconds(form.timeout))))
        .child(set(p, "Claude Code", false, command(p, claude)).debug_selector(|| "lib-shared-claude".into()))
        .child(set(p, "Codex", false, command(p, codex)).debug_selector(|| "lib-shared-codex".into()))
}

/// The same as a yes covers it: what was approved before beside each thing
/// that is another now.
fn facts_asked(p: &Palette, form: &Form, view: &Offer) -> Div {
    let was = view.approved.as_ref().and_then(|was| Some((was, was.form.as_ref()?)));
    let side = |side: Side, content: Div| {
        let mark = if side == Side::Gone { "−" } else { "+" };
        div()
            .flex()
            .gap(u(6.))
            .px(u(4.))
            .when_some(ground(p, side), |d, ground| d.bg(ground))
            .child(div().flex_none().font_weight(FontWeight::BOLD).child(mark))
            .child(content.flex_1().min_w_0())
    };
    let both = |old: Option<Div>, new: Div| match old {
        Some(old) => div().flex().flex_col().min_w_0().gap(u(2.)).child(side(Side::Gone, old)).child(side(Side::New, new)),
        None => new,
    };
    let what = |text: String| div().min_w_0().pt(u(2.)).child(incoming::wrap(&text));
    let row = |new: String, old: Option<String>| both(old.filter(|old| *old != new).map(what), what(new));
    let of = |text: fn(&Form) -> String| row(text(form), was.map(|(_, old)| text(old)));
    let before = was.filter(|(_, old)| old.matcher != form.matcher).map(|(_, old)| only_for(p, old));
    let matcher = both(before, only_for(p, form));
    let runs = |form: &Form, program: Option<&String>| match program {
        Some(program) => format!("{} · {}", form.interpreter.name(), show(program)),
        None => form.interpreter.name().into(),
    };
    let runs = row(runs(form, view.program.as_ref()), was.map(|(was, old)| runs(old, Some(&was.program))));
    let command = |new: &Command, old: Option<&Command>| {
        let old = was.zip(old).filter(|((was, _), old)| !same_command(was, old, view, new)).map(|(_, old)| command(p, old));
        both(old, command(p, new))
    };
    let (claude, codex) = (was.map(|(was, _)| &was.claude), was.map(|(was, _)| &was.codex));
    ui::card(p)
        .debug_selector(|| "lib-shared-facts".into())
        .child(set(p, "When", true, of(|f| event_label(&f.event))))
        .child(set(p, "Only for", false, matcher))
        .child(set(p, "Timeout", false, of(|f| seconds(f.timeout))))
        .child(set(p, "Runs with", false, runs))
        .child(set(p, "Claude Code", false, command(&view.claude, claude)))
        .child(set(p, "Codex", false, command(&view.codex, codex)))
}

/// The script, its lines numbered as an editor does: a line that goes on
/// below has no second number.
fn script(p: &Palette, lines: &Lines) -> Div {
    let blocks = lines.iter().map(|block| {
        div()
            .flex()
            .w_full()
            .px(u(8.))
            .gap(u(10.))
            .when_some(ground(p, block.side), |d, ground| d.bg(ground))
            .child(div().flex_none().whitespace_nowrap().text_color(p.text_dim).child(block.numbers.clone()))
            .child(div().flex_1().min_w_0().when(block.told, |d| d.text_color(p.text_dim).italic()).child(incoming::wrap(&block.text)))
    });
    div().flex().flex_col().py(u(4.)).children(blocks)
}

impl LibraryPanel {
    fn shared(&self, cx: &Context<Self>, f: impl Fn(&mut SharedHooks, &mut Window, &mut Context<SharedHooks>) + 'static) -> OnClick {
        self.act(cx, move |v, window, cx| {
            v.close_menu(cx);
            v.shared.update(cx, |s, cx| f(s, window, cx));
        })
    }

    /// The accounts have changed, or may have.
    pub(super) fn shared_settled(&mut self, settled: &Settled, cx: &mut Context<Self>) {
        self.hooks.update(cx, |h, cx| h.reload(cx));
        if let Some(name) = &settled.to {
            self.look(View::Everything, cx);
            // Another page is left alone while a text there is not saved.
            if !self.dirty(cx) {
                self.editor = None;
                self.selected = Some(Sel::Shared(name.clone()));
                self.opened = true;
                if self.group.is_some_and(|g| g != Group::Hooks) {
                    self.group = None;
                }
            }
        }
        cx.notify();
    }

    pub(super) fn add_shared(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        let account = match self.hooks_from() {
            Some((crate::identity::Target::ThisPc, account)) => Some(account.key()),
            _ => None,
        };
        self.shared.update(cx, |s, cx| s.start(account, window, cx));
    }

    /// The copy of an account's own hook that can become the Library's.
    pub(super) fn shareable(copies: &[Copy]) -> Option<&Copy> {
        copies.iter().find(|c| c.owner.env.is_none() && c.hook.kind == "command")
    }

    pub(super) fn share_hook(&mut self, copy: &Copy, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        let (account, file, at) = (copy.owner.account.clone(), copy.file, copy.hook.at.clone());
        self.shared.update(cx, |s, cx| s.share(account, file, at, window, cx));
    }

    fn pick_script(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let scope = self.scope_host.clone();
        let pick = Pick { kind: PickKind::File, title: Some("The hook's script".into()), start: None, filters: Vec::new() };
        let picked = self.models.host.pick(pick, Some(window));
        cx.spawn_in(window, async move |this, cx| match picked.await {
            Ok(Some(path)) => {
                let _ = this.update_in(cx, |v, window, cx| {
                    if v.on_scope(&scope) {
                        let path = path.to_string_lossy().into_owned();
                        v.shared.update(cx, |s, cx| s.take_script(path, window, cx));
                    }
                });
            }
            Ok(None) => {}
            Err(e) => {
                log::warn!("script picker: {e}");
                let _ = this.update(cx, |v, cx| v.shared.update(cx, |s, cx| s.no_picker(&e.to_string(), cx)));
            }
        })
        .detach();
    }

    /// What a click at `at` was refused for.
    fn refused(&self, at: &At, id: &'static str, p: &Palette, cx: &App) -> Option<Div> {
        let why = self.shared.read(cx).error_at(at)?;
        Some(ui::alert(p, Tone::Trouble, incoming::wrap(&visible(why))).flex_none().debug_selector(move || id.into()))
    }

    /// What the last change came to, at the head of the page: a refusal of
    /// something there, or by an account that `hook` has no box for.
    fn shared_said(&self, hook: Option<&SharedHook>, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let shared = self.shared.read(cx);
        let at = match &shared.error {
            Some((At::Row(key), _)) if hook.is_none_or(|h| !self.shared_keys(provider_of(key), h, cx).contains(key)) => {
                At::Row(key.clone())
            }
            _ => At::Page,
        };
        let busy = shared.busy.map(|busy| ui::note(p, busy).flex_none().into_any_element());
        busy.into_iter().chain(self.refused(&at, "lib-shared-error", p, cx).map(IntoElement::into_any_element)).collect()
    }

    /// What **Share…** came to, under it.
    pub(super) fn share_said(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        self.refused(&At::Share, "lib-share-error", p, cx)
    }

    /// By the box of an account: what a click on it was refused for, or what
    /// it leaves behind for a while. Over the box, not under it: it then
    /// stands where the click was, which is in view however far the page was
    /// scrolled.
    fn row_said(&self, key: &str, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let said = self.shared.read(cx).said.as_ref().filter(|(of, _)| of == key);
        let said = said.map(|(_, text)| ui::note(p, incoming::wrap(text)).flex_none().debug_selector(|| "lib-shared-gone".into()));
        self.refused(&At::Row(key.into()), "lib-shared-row-error", p, cx).or(said)
    }

    pub(super) fn shared_page(&self, name: &str, narrow: bool, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let shared = self.shared.read(cx);
        let reload = self.shared(cx, |s, _, cx| s.load(cx));
        let reload = self.button("lib-shared-reload", p, "Reload", shared.busy.is_none(), reload);
        let Some(hook) = shared.hook(name) else {
            let text = match (&shared.unread, shared.listing.is_some()) {
                (Some(why), _) => format!("The Library's hooks cannot be read: {}", visible(why)),
                (None, false) => "Reading…".into(),
                (None, true) => "This hook is not in the Library any more.".into(),
            };
            return std::iter::once(self.head(name, "Shared hook", Some(reload.into_any_element()), narrow, p, cx))
                .chain([ui::note(p, incoming::wrap(&text)).into_any_element()])
                .chain(self.shared_said(None, p, cx))
                .collect();
        };
        let ready = shared.ready();
        let more = self.menu_button("lib-shared-more", "More", (false, true), 170., || self.shared_menu(hook, ready, cx), p, cx);
        let more = div().flex().flex_none().gap(u(6.)).child(reload).child(more);
        let form = hook.approved.as_ref().and_then(|a| a.form.as_ref());
        let body = hook.approved.as_ref().zip(form).map(|(a, form)| facts(p, form, &a.claude, &a.codex).into_any_element());
        let accounts = (hook.approved.is_some() || !hook.accounts.is_empty() || !hook.away.is_empty())
            .then(|| self.shared_accounts(hook, ready, p, cx));
        let text = form.map(|form| {
            let edit = hook.name.clone();
            let edit = self.shared(cx, move |s, window, cx| s.edit(&edit, window, cx));
            let text = div().max_h(u(300.)).child(script(p, &script_lines(None, &form.text)));
            ui::card(p)
                .gap(u(6.))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(u(8.))
                        .child(self.short_text("lib-shared-script", visible(&form.script), None, p).font_weight(FontWeight::BOLD))
                        .child(ui::note(p, format!("runs with {}", form.interpreter.name())).flex_none())
                        .child(self.button("lib-shared-edit", p, "Edit…", ready, edit)),
                )
                .child(ui::inset(p, ui::scroll("lib-shared-text", p, text)).h_auto())
                .into_any_element()
        });
        std::iter::once(self.head(&hook.name, "Shared hook", Some(more.into_any_element()), narrow, p, cx))
            .chain([self.said("lib-sentence", &shared.sentence(hook), narrow, p).into_any_element()])
            .chain(self.shared_said(Some(hook), p, cx))
            .chain(self.shared_alerts(hook, ready, p, cx))
            .chain(body)
            .chain(accounts)
            .chain(text)
            .collect()
    }

    fn shared_menu(&self, hook: &SharedHook, ready: bool, cx: &Context<Self>) -> Vec<Line> {
        let (rename, delete) = (hook.name.clone(), hook.name.clone());
        let item = |item: MenuItem| Line::Item(item.keyboard());
        let approved = hook.approved.is_some();
        vec![
            item(
                self.item("lib-shared-rename", "Rename…", cx, move |v, window, cx| {
                    v.shared.update(cx, |s, cx| s.start_rename(&rename, window, cx));
                })
                .enabled(ready && approved),
            ),
            Line::Rule,
            item(
                self.item("lib-shared-delete", "Delete…", cx, move |v, _, cx| v.shared.update(cx, |s, cx| s.ask_delete(&delete, cx)))
                    .enabled(ready && !hook.deleted)
                    .danger(true),
            ),
        ]
    }

    /// What keeps the hook from running as it should, each with what helps.
    fn shared_alerts(&self, hook: &SharedHook, ready: bool, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let row = |id: &'static str, tone: Tone, text: String, buttons: Vec<Stateful<Div>>| {
            let words = div().flex_1().min_w_0().child(incoming::wrap(&text));
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap(u(6.))
                .debug_selector(move || id.into())
                .child(ui::marked(p, tone, words).flex_1().min_w(u(240.)))
                .children(buttons)
                .into_any_element()
        };
        let folder = |id: &str| {
            let name = hook.name.clone();
            self.button(id, p, "Look at it…", ready, self.shared(cx, move |s, _, cx| s.look_at_folder(&name, cx)))
        };
        let again = || {
            let name = hook.name.clone();
            self.button("lib-shared-again", p, "Look at it…", ready, self.shared(cx, move |s, _, cx| s.look_again(&name, cx)))
        };
        let put_back = || {
            let name = hook.name.clone();
            self.button("lib-shared-put-folder", p, "Put it back", ready, self.shared(cx, move |s, _, cx| s.put_back_folder(&name, cx)))
        };
        let mut out = Vec::new();
        let Some(approved) = &hook.approved else {
            if !hook.deleted {
                let text = "It came with the Library's folder. Look at what it runs before you let it.".into();
                out.push(row("lib-shared-new", Tone::Attention, text, vec![folder("lib-shared-look")]));
            }
            return out;
        };
        if let Some(text) = hook.trouble() {
            // The approved copy is gone, and the folder's is what is left.
            let button = match (&approved.broken, &approved.stands) {
                (Some(_), _) => Some(folder("lib-shared-look-broken")),
                (None, Program::Gone { found: Some(_) }) => Some(again()),
                _ => None,
            };
            out.push(row("lib-shared-trouble", Tone::Trouble, text, button.into_iter().collect()));
        } else if approved.outdated {
            let text = "This Luna would start the script with other options. The hook goes on as you approved it.".into();
            out.push(row("lib-shared-outdated", Tone::Attention, text, vec![again()]));
        }
        if let Some(text) = folder_text(hook.folder).filter(|_| approved.broken.is_none()) {
            let look = (hook.folder == Some(Folder::Changed)).then(|| folder("lib-shared-look"));
            out.push(row("lib-shared-folder", Tone::Attention, text.into(), look.into_iter().chain([put_back()]).collect()));
        }
        out
    }

    /// The accounts of This PC and then of each environment, each ticked or
    /// cleared by a click of its own.
    fn shared_accounts(&self, hook: &SharedHook, ready: bool, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let form = hook.approved.as_ref().and_then(|a| a.form.as_ref());
        // Nothing is laid out from an approved copy that was changed.
        let whole = form.is_some();
        let mut card = ui::card(p).child(div().flex_none().font_weight(FontWeight::BOLD).text_color(p.text_dim).child("Accounts"));
        for provider in Provider::ALL {
            let has = form.is_none_or(|f| has_event(provider, &f.event));
            let (rows, rest): (Vec<_>, Vec<_>) =
                self.shared_keys(provider, hook, cx).into_iter().map(|key| (hook.on(&key).cloned(), key)).partition(|(on, _)| on.is_some());
            let rows = rows.iter().filter_map(|(on, _)| on.as_ref()).map(|on| self.shared_row(hook, on, ready, p, cx));
            let boxes = rest.iter().map(|(_, key)| {
                let (name, account) = (hook.name.clone(), key.clone());
                let tick = self.shared(cx, move |s, _, cx| s.tick(&name, &account, true, cx));
                self.account_box("lib-shared-acc", key, false, ready && has && whole, tick, p)
            });
            let boxes = (!rest.is_empty()).then(|| line().children(boxes));
            let said = rest.iter().filter_map(|(_, key)| self.row_said(key, p, cx));
            let none = (!has).then(|| ui::note(p, format!("{} has no such event.", provider.label())));
            card = card.child(ui::fade(p)).child(
                div()
                    .flex()
                    .flex_none()
                    .gap(u(8.))
                    .px(u(4.))
                    .child(div().flex_none().w(u(80.)).pt(u(2.)).font_weight(FontWeight::BOLD).child(provider.label()))
                    .child(
                        div().flex().flex_col().flex_1().min_w_0().gap(u(4.)).children(rows).children(said).children(boxes).children(none),
                    ),
            );
        }
        for environment in self.shared.read(cx).environments() {
            card = card.child(ui::fade(p)).child(self.shared_place(hook, environment, ready, p, cx));
        }
        card.into_any_element()
    }

    /// One environment's accounts. What is not known to be there is unticked.
    fn shared_place(&self, hook: &SharedHook, environment: &Environment, ready: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let form = hook.approved.as_ref().and_then(|a| a.form.as_ref());
        let takes = environment.contact != Contact::Old;
        let slug = |account: &str| format!("{}-{}", visible(&environment.name), account.replace('/', "-"));
        let tick = |account: &str, on: bool| {
            let (name, id, account) = (hook.name.clone(), environment.id.clone(), account.to_owned());
            self.shared(cx, move |s, _, cx| s.tick_away(&name, &id, &account, on, cx))
        };
        let check = |account: &str, on: bool, enabled: bool| {
            ui::check(&format!("lib-shared-env-{}", slug(account)), p, visible(account), on, enabled, tick(account, !on))
                .flex_shrink(1.)
                .min_w_0()
                .when(enabled, |d| d.focusable().tab_stop(true))
        };
        let here: Vec<_> = hook.away.iter().filter(|on| on.environment == environment.id).collect();
        let rows = here.iter().map(|on| {
            let told = told_away(on, environment, form.map(|form| form.interpreter));
            let word = match told.tone {
                Some(tone) => ui::marked(p, tone, told.word.clone()),
                None if told.runs => div().text_color(p.good()).child(told.word.clone()),
                None => div().text_color(p.text_dim).child(told.word.clone()),
            };
            // A tick can be cleared whatever the environment is; only one that
            // takes hooks gets a new one.
            let able = ready && (on.ticked || takes && form.is_some());
            let id = slug(&on.account);
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(u(1.))
                .debug_selector(move || format!("lib-shared-in-{id}"))
                .children(self.row_said(&row_key(Some(&environment.id), &on.account), p, cx))
                .child(line().gap_x(u(8.)).child(check(&on.account, on.ticked, able)).child(word.font_weight(FontWeight::BOLD)))
                .children(told.notes.into_iter().map(|n| ui::note(p, incoming::wrap(&n)).pl(u(20.))))
        });
        let rest: Vec<_> = environment.accounts.iter().filter(|key| !here.iter().any(|on| on.account == **key)).collect();
        let boxes = rest.iter().map(|key| {
            let has = form.is_some_and(|f| has_event(provider_of(key), &f.event));
            check(key, false, ready && has && takes)
        });
        let boxes = (!rest.is_empty()).then(|| line().children(boxes));
        let said = rest.iter().filter_map(|key| self.row_said(&row_key(Some(&environment.id), key), p, cx));
        let note = ui::note(p, incoming::wrap(&place_note(environment, form)));
        div()
            .flex()
            .flex_none()
            .gap(u(8.))
            .px(u(4.))
            .child(div().flex_none().w(u(80.)).pt(u(2.)).font_weight(FontWeight::BOLD).child(self.short_text(
                format!("lib-shared-place-{}", environment.id),
                visible(&environment.name),
                None,
                p,
            )))
            .child(div().flex().flex_col().flex_1().min_w_0().gap(u(4.)).child(note).children(rows).children(said).children(boxes))
    }

    /// Every account of a CLI on This PC, and those the hook knows besides.
    fn shared_keys(&self, provider: Provider, hook: &SharedHook, cx: &App) -> Vec<String> {
        let here = self.library.read(cx).overview.iter().flat_map(|o| o.accounts.iter().map(AccountRef::key));
        let all: std::collections::BTreeSet<_> = here.chain(hook.accounts.iter().map(|on| on.account.clone())).collect();
        all.into_iter().filter(|key| provider_of(key) == provider).collect()
    }

    fn account_box(&self, id: &str, key: &str, on: bool, enabled: bool, click: OnClick, p: &Palette) -> Stateful<Div> {
        let name = key.split_once('/').map_or(key, |(_, name)| name);
        ui::check(&format!("{id}-{}", key.replace('/', "-")), p, visible(name), on, enabled, click)
            .flex_shrink(1.)
            .min_w_0()
            .when(enabled, |d| d.focusable().tab_stop(true))
    }

    fn shared_row(&self, hook: &SharedHook, on: &On, ready: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let told = hook.told(on);
        let (name, account, ticked) = (hook.name.clone(), on.account.clone(), on.ticked);
        let act = |f: fn(&mut SharedHooks, &str, &str, &mut Context<SharedHooks>)| {
            let (name, account) = (name.clone(), account.clone());
            self.shared(cx, move |s, _, cx| f(s, &name, &account, cx))
        };
        let tick = match ticked {
            true => act(|s, name, account, cx| s.tick(name, account, false, cx)),
            false => act(|s, name, account, cx| s.tick(name, account, true, cx)),
        };
        let word = match told.tone {
            Some(tone) => ui::marked(p, tone, told.word.clone()),
            None if told.runs => div().text_color(p.good()).child(told.word.clone()),
            None => div().text_color(p.text_dim).child(told.word.clone()),
        };
        let slug = account.replace('/', "-");
        let ways = told.ways.iter().enumerate().map(|(i, way)| {
            let (label, click) = match way {
                Way::Again(label) if ticked => (*label, act(|s, name, account, cx| s.tick(name, account, true, cx))),
                Way::Again(label) => (*label, act(|s, name, account, cx| s.tick(name, account, false, cx))),
                Way::PutBack => ("Put back…", act(SharedHooks::ask_row)),
                Way::Apply(label) => (*label, act(SharedHooks::ask_row)),
                Way::Keep(label) => (*label, act(SharedHooks::keep)),
            };
            self.button(&format!("lib-shared-way-{slug}-{i}"), p, label, ready, click)
        });
        let running = self.shared.read(cx).running(&account);
        let after = (told.runs && provider_of(&account) == Provider::Codex && running)
            .then_some("Sessions that run there now keep the version they started with.".to_owned());
        let id = slug.clone();
        // One that is still to go can be had back only where the hook is, and
        // the account.
        let able = ready && (ticked || hook.approved.is_some() && !matches!(on.standing, Standing::Away { .. }));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(u(1.))
            .debug_selector(move || format!("lib-shared-on-{id}"))
            .children(self.row_said(&account, p, cx))
            .child(
                line()
                    .gap_x(u(8.))
                    .child(self.account_box("lib-shared-acc", &account, ticked, able, tick, p))
                    .child(word.font_weight(FontWeight::BOLD))
                    .child(div().flex_1())
                    .children(ways),
            )
            .children(told.notes.iter().cloned().chain(after).map(|n| ui::note(p, incoming::wrap(&n)).pl(u(20.))))
    }

    /// The account's own page has the Library's hooks it gets, too.
    pub(super) fn shared_of(&self, source: &Source, cx: &App) -> Vec<(Sel, String, String)> {
        let key = source.owner.account.key();
        if source.owner.env.is_some() {
            return Vec::new();
        }
        let line = |hook: &SharedHook, on: &On| {
            let about = format!("From the Library · {}", hook.told(on).word);
            (Sel::Shared(hook.name.clone()), visible(&hook.name), about)
        };
        self.shared.read(cx).hooks().iter().filter_map(|h| h.on(&key).map(|on| line(h, on))).collect()
    }

    /// Where a refusal is said, and what a cleared box left to say.
    #[cfg(test)]
    pub(crate) fn shared_says(&self, cx: &App) -> (Option<String>, Option<String>) {
        let shared = self.shared.read(cx);
        (shared.error.as_ref().map(|(at, _)| format!("{at:?}")), shared.said.as_ref().map(|(_, text)| text.clone()))
    }

    #[cfg(test)]
    pub(crate) fn shared_lines(&self, account: &AccountRef, cx: &App) -> Vec<String> {
        let source = self.hooks.read(cx).source_at(&crate::identity::Target::ThisPc, account).expect("the account");
        self.shared_of(source, cx).into_iter().map(|(_, _, about)| about).collect()
    }

    /// Whatever of it is uppermost goes; false: there was nothing.
    pub(super) fn shared_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let went = self.shared.update(cx, |s, cx| s.back(cx));
        let shared = self.shared.read(cx);
        if let Some(editing) = shared.editing.as_ref().filter(|_| went && shared.ready_to_type()) {
            editing.text.clone().update(cx, |f, cx| f.focus(window, cx));
        }
        went
    }

    fn back_click(&self, cx: &Context<Self>) -> OnClick {
        self.act(cx, |v, window, cx| {
            v.shared_back(window, cx);
        })
    }

    /// Where the keyboard is while an approval is up.
    pub(crate) fn approval_focus(&self, cx: &App) -> Option<FocusHandle> {
        Some(self.shared.read(cx).approval.as_ref()?.keys.read(cx).home.clone())
    }

    /// The question, the approval, the form or the new name, over the panel.
    pub(super) fn shared_over(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let shared = self.shared.read(cx);
        if let Some(asked) = &shared.asked {
            return Some(self.shared_question(asked, p, cx));
        }
        if let Some(approval) = &shared.approval {
            return Some(self.shared_approval(approval, shared, p, cx));
        }
        if let Some(editing) = &shared.editing {
            return Some(self.shared_form(editing, shared, p, cx));
        }
        let (name, field) = shared.renaming.as_ref()?;
        let to = field.read(cx).value();
        let ready = shared.busy.is_none() && !to.trim().is_empty() && to.trim() != name;
        let note = "The accounts keep it as it is. Nothing is approved again.";
        let error = self.refused(&At::Over, "lib-shared-rename-error", p, cx);
        Some(self.rename_box(name, field, note, error, ready, self.shared(cx, |s, _, cx| s.rename(cx)), self.back_click(cx), p))
    }

    fn shared_question(&self, asked: &Question, p: &Palette, cx: &Context<Self>) -> Div {
        const PLACES: &str = "Codex keeps what you approved or turned off by a hook's place, and this changes places:";
        let mut boxes = Vec::new();
        let (title, lines, yes) = match asked {
            Question::Delete(name, covers) => {
                let mut lines = takes_out(covers);
                lines.push("Luna keeps it in its backups for 30 days.".into());
                (format!("Delete {}?", visible(name)), lines, "Delete")
            }
            Question::Drop => ("Throw away what you typed?".into(), vec!["Nothing of the hook has been saved.".to_owned()], "Throw away"),
            Question::PutBack { name, account, file, named, remove, effects, .. } => {
                let mut lines = Vec::new();
                if let Some(effects) = effects {
                    lines.push(PLACES.to_owned());
                    lines.extend(effect_lines(effects));
                } else {
                    lines.push(format!("Luna writes its entry to {} again, as you approved it.", file.name()));
                    if !named.is_empty() {
                        lines.push("These run its script too. The ticked ones are taken out:".into());
                    }
                    boxes = named
                        .iter()
                        .zip(remove)
                        .enumerate()
                        .map(|(i, (named, on))| {
                            let label = format!("{}: {}", visible(&named.at.event), brief(&named.runs, 400));
                            let flip = self.shared(cx, move |s, _, cx| s.toggle_removed(i, cx));
                            ui::check(&format!("lib-shared-remove-{i}"), p, incoming::wrap(&label), *on, true, flip)
                                .flex_none()
                                .max_w_full()
                                .focusable()
                                .tab_stop(true)
                        })
                        .collect();
                }
                (format!("Put {} back on {}?", visible(name), visible(account)), lines, "Put back")
            }
            Question::Moves { name, account, effects, update } => {
                let (title, yes) = match update {
                    true => (format!("Update {} on {}?", visible(name), visible(account)), "Update"),
                    false => (format!("Take {} out of {}?", visible(name), visible(account)), "Take it out"),
                };
                (title, std::iter::once(PLACES.to_owned()).chain(effect_lines(effects)).collect(), yes)
            }
            Question::Forget { name, account } => {
                let lines = vec![
                    "Luna no longer writes or takes out the hook there.".to_owned(),
                    "What the account has stays in it. Once it is back the hook runs there as its own, and you take it out on the account's Hooks page.".into(),
                    "Luna keeps the script for 90 days. After that the hook may find none and fail.".into(),
                ];
                (format!("Forget {} on {}?", visible(name), visible(account)), lines, "Forget it")
            }
        };
        let no = self.back_click(cx);
        let agree = self.shared(cx, |s, _, cx| s.yes(cx));
        let danger = matches!(asked, Question::Delete(..) | Question::Forget { .. } | Question::Moves { update: false, .. });
        let answer = match danger {
            true => ui::Button::new("lib-shared-yes", yes).danger().on_click_rc(agree).render(p).focusable().tab_stop(true),
            false => self.primary("lib-shared-yes", p, yes, true, agree),
        };
        let foot = div().child(self.button("lib-shared-no", p, "Cancel", true, no.clone())).child(answer);
        let body = div().children(lines.into_iter().map(|line| div().flex_none().child(incoming::wrap(&line)))).children(boxes);
        self.dialog("lib-shared-question", &title, 560., body, foot, no, p)
    }

    fn shared_form(&self, form: &Editing, shared: &SharedHooks, p: &Palette, cx: &Context<Self>) -> Div {
        let ready = shared.busy.is_none();
        let title = form.was.as_ref().map_or_else(|| "New shared hook".to_owned(), |name| format!("Edit {}", visible(name)));
        let row = |name: &'static str, control: AnyElement| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(u(8.))
                .child(div().flex_none().w(u(86.)).font_weight(FontWeight::BOLD).child(name))
                .child(control)
        };
        let field = |id: &'static str, field: &Entity<InputState>, enabled: bool| {
            div().flex_1().min_w_0().child(ui::field(p, field, enabled).selector(move || id.into())).into_any_element()
        };
        // What both CLIs have first, then a CLI's own under its heading.
        let mut events: Vec<_> = events().collect();
        events.sort_by_key(|(_, only)| only.map(|cli| Provider::ALL.iter().position(|p| *p == cli)));
        let items = events
            .into_iter()
            .map(|(event, only)| DropItem {
                label: event_label(event).into(),
                chosen: form.event == event,
                enabled: true,
                group: only.map(|cli| format!("{} only", cli.label()).into()),
                pick: self.shared(cx, move |s, _, cx| s.set(|e| e.event = event.into(), cx)),
            })
            .collect();
        let face = if form.event.is_empty() { "Choose an event".into() } else { event_label(&form.event) };
        let runs = Interpreter::ALL
            .into_iter()
            .map(|runs| DropItem {
                label: runs.name().into(),
                chosen: form.interpreter == runs,
                enabled: true,
                group: None,
                pick: self.shared(cx, move |s, _, cx| s.set(|e| e.interpreter = runs, cx)),
            })
            .collect();
        let choose = self.act(cx, |v, window, cx| v.pick_script(window, cx));
        let hidden = |text: String| {
            text.contains(crate::kit::text::unsafe_text).then(|| {
                let shown = format!("With its hidden characters: {}", brief(&text, 400));
                ui::marked(p, Tone::Trouble, div().flex_1().min_w_0().child(shown)).flex_none()
            })
        };
        let size = form.text.read(cx).value().len();
        let long =
            (size > MAX_SCRIPT).then(|| ui::alert(p, Tone::Trouble, format!("A script has {} KB at most.", MAX_SCRIPT / 1024)).flex_none());
        let note = match &form.was {
            Some(_) => "Nothing changes until you have looked at the new version and let it run.",
            None => "Nothing runs until you have looked at it and let it run. No session can do that for you.",
        };
        let body = div()
            .when(form.was.is_none(), |d| d.child(row("Name", field("lib-shared-name", &form.name, ready))))
            .child(row("When", self.shared_list("lib-shared-events", face, 330., ready, items, p, cx)))
            .child(row("Only for", field("lib-shared-matcher", &form.matcher, ready)))
            .children(hidden(form.matcher.read(cx).value().to_string()))
            .child(row(
                "Timeout",
                div()
                    .flex()
                    .items_center()
                    .gap(u(6.))
                    .child(div().flex().w(u(110.)).child(field("lib-shared-timeout", &form.timeout, ready)))
                    .child(ui::note(p, "seconds"))
                    .into_any_element(),
            ))
            .child(row("Runs with", self.shared_list("lib-shared-runs", form.interpreter.name().into(), 150., ready, runs, p, cx)))
            .child(row(
                "Script",
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(u(6.))
                    .child(field("lib-shared-file", &form.script, ready))
                    .child(self.button("lib-shared-choose", p, "Choose a file…", ready, choose))
                    .into_any_element(),
            ))
            .child(
                ui::inset(p, Editor::new(&form.text).h_full().bg(p.well).disabled(!ready))
                    .flex_none()
                    .h(u(190.))
                    .p(u(3.))
                    .debug_selector(|| "lib-shared-source".into()),
            )
            .children(long)
            .when(form.was.is_none(), |d| d.child(self.form_accounts(form, ready, p, cx)))
            .child(ui::note(p, note).flex_none());
        let back = self.back_click(cx);
        let lacks = form.lacks(cx);
        let foot = div()
            .items_center()
            .child(ui::note(p, shared.busy.or(lacks).unwrap_or_default()).flex_1().min_w_0())
            .child(self.button("lib-shared-cancel", p, "Cancel", ready, back.clone()))
            .child(self.primary(
                "lib-shared-go",
                p,
                "Look at it…",
                ready && lacks.is_none() && size <= MAX_SCRIPT,
                self.shared(cx, |s, _, cx| s.look(cx)),
            ));
        let foot = said_over(self.refused(&At::Over, "lib-shared-form-error", p, cx), foot);
        self.dialog("lib-shared-form", &title, 660., body, foot, back, p)
    }

    /// The accounts a new hook is for. One it is taken from has it ticked.
    fn form_accounts(&self, form: &Editing, ready: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let library = self.library.read(cx);
        let accounts: Vec<_> = library.overview.iter().flat_map(|o| o.accounts.iter().map(AccountRef::key)).collect();
        let lines = Provider::ALL.map(|provider| {
            let has = form.event.is_empty() || has_event(provider, &form.event);
            let boxes = accounts.iter().filter(|key| provider_of(key) == provider).map(|key| {
                let flip = key.clone();
                let click = self.shared(cx, move |s, _, cx| {
                    s.set(
                        |e| {
                            if !e.on.remove(&flip) {
                                e.on.insert(flip.clone());
                            }
                        },
                        cx,
                    )
                });
                self.account_box("lib-shared-for", key, form.on.contains(key), ready && has, click, p)
            });
            let none = (!has).then(|| ui::note(p, "No such event"));
            div()
                .flex()
                .gap(u(8.))
                .child(div().flex_none().w(u(80.)).pt(u(2.)).text_color(p.text_dim).child(provider.label()))
                .child(line().flex_1().min_w_0().children(boxes).children(none))
        });
        let other = form.taken.iter().flat_map(|t| &t.other).map(|o| {
            let why = visible(o.why.trim_end_matches('.'));
            let text = format!("{} keeps its own: {why}. Ticked, it goes on with that one and does not get this.", visible(&o.account));
            ui::marked(p, Tone::Attention, div().flex_1().min_w_0().child(incoming::wrap(&text))).flex_none()
        });
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(u(2.))
            .debug_selector(|| "lib-shared-accounts".into())
            .child(div().font_weight(FontWeight::BOLD).child("Accounts"))
            .children(lines)
            .children(other)
    }

    #[allow(clippy::too_many_arguments)]
    fn shared_list(
        &self,
        id: &'static str,
        face: String,
        width: f32,
        enabled: bool,
        items: Vec<DropItem>,
        p: &Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        Dropdown {
            id: id.into(),
            face: face.into(),
            open: enabled && self.menu.as_deref() == Some(id),
            enabled,
            width: u(width),
            items,
            on_toggle: self.act(cx, move |v, _, cx| v.toggle_menu(id, cx)),
            on_close: self.act(cx, |v, _, cx| v.close_menu(cx)),
        }
        .render(p)
        .focusable()
        .tab_stop(true)
        .into_any_element()
    }

    /// All that a yes covers, and the yes: it opens once the script has been
    /// in view to its end.
    fn shared_approval(&self, a: &Approval, shared: &SharedHooks, p: &Palette, cx: &Context<Self>) -> Div {
        let covers = &a.view.covers;
        let of = |provider| covers.iter().filter(move |c| provider_of(&c.account) == provider);
        let codex = of(Provider::Codex).next().is_some();
        let codex_here = of(Provider::Codex).any(|c| c.environment.is_none());
        let plain = |text: String| div().flex_none().child(incoming::wrap(&text));
        let warn = |text: String| ui::marked(p, Tone::Attention, div().flex_1().min_w_0().child(incoming::wrap(&text))).flex_none();
        let replaced: Vec<_> = covers.iter().filter(|c| c.replaces).map(|c| c.account.clone()).collect();
        let taken = a.taken.as_ref().map(|t| plain(takes_over(&t.replaces.source, &replaced)));
        // Ticked as having the same hook, and by now it is another or gone.
        let moved = a.taken.iter().flat_map(|t| &t.equal).filter(|key| {
            let to_write = |c: &Covered| matches!(c.standing, Some(Standing::Waits { .. } | Standing::AllOff));
            covers.iter().any(|c| c.account == **key && !c.replaces && to_write(c))
        });
        let moved: Vec<_> = moved.cloned().collect();
        let moved = (!moved.is_empty()).then(|| {
            let on = visible(&super::super::gets::list(&moved));
            warn(format!("{on}: the hook is no longer there as it was when you clicked Share, so nothing is replaced there."))
        });
        let before = a.view.approved.as_ref().map(|was| {
            let changes = changes(&a.form, &a.view);
            let text = match &changes {
                None => "The version you approved before was changed or cannot be read, so nothing here shows what is new.".into(),
                Some(changes) if changes.is_empty() => "Nothing in it changed since you approved it.".into(),
                Some(changes) => {
                    let changes: Vec<_> = changes.iter().map(|c| c.to_string()).collect();
                    let stays = match (was.there, was.digest != a.view.digest) {
                        (true, true) => " Until you let it run, that version stays.",
                        (true, false) => "",
                        (false, _) => " That version does not run now: its program is gone.",
                    };
                    format!("Changed since the version you approved before: {}.{stays}", super::super::gets::list(&changes))
                }
            };
            let text = div().flex_1().min_w_0().child(incoming::wrap(&text));
            ui::marked(p, Tone::Attention, text).flex_none().debug_selector(|| "lib-shared-changes".into())
        });
        let was = a.view.approved.as_ref().and_then(|was| was.form.as_ref());
        let ends = was.map(|was| ends_text(&was.text, &a.form.text)).unwrap_or_default();
        let ends: Vec<_> = ends.into_iter().map(warn).collect();
        let missing = a.view.program.is_none().then(|| {
            let text = format!("Luna finds no {} on this PC, so the hook cannot run.", a.form.interpreter.name());
            ui::alert(p, Tone::Trouble, text).flex_none().debug_selector(|| "lib-shared-no-program".into())
        });
        let for_codex =
            |note: &Note| matches!(note, Note::CodexNoMatcher | Note::CodexShell | Note::CodexEdits | Note::CodexNoTool | Note::CodexShort);
        let notes = a.view.notes.iter().filter(|note| codex || !for_codex(note)).map(|note| match note {
            Note::GitShell | Note::CodexShell | Note::CodexEdits => ui::note(p, note_text(*note, &a.form)).flex_none(),
            _ => warn(note_text(*note, &a.form)),
        });
        let asks = (codex_here && a.view.codex_asks).then(|| {
            warn(
                "Codex asks about it first: Settings → Trusted folders has running hooks without review off. Type /hooks in a session to approve it there."
                    .into(),
            )
        });
        let running = |provider| {
            let on: Vec<_> = of(provider).filter(|c| c.running).map(|c| c.account.clone()).collect();
            let then = match provider {
                Provider::Claude => "They have it from their next turn.",
                Provider::Codex => "They have it once they have ended and start again.",
            };
            (!on.is_empty()).then(|| ui::note(p, format!("Sessions run on {} now. {then}", super::super::gets::list(&on))).flex_none())
        };
        let changed = a.lines.iter().any(|block| block.side != Side::Both);
        let heading = if changed { format!("{}, with what changed", visible(&a.form.script)) } else { visible(&a.form.script) };
        let body = div()
            .child(ui::note(p, what_it_is(&a.form.event, &a.form.matcher)).flex_none())
            .child(self.said("lib-shared-will", &will_run(&a.form, &a.view), true, p))
            .children(not_just_runs(covers).into_iter().map(warn))
            .children(runs_away(covers, &a.form).into_iter().map(plain))
            .children(taken)
            .children(moved)
            .children(before)
            .child(facts_asked(p, &a.form, &a.view))
            .children(missing)
            .children(asks)
            .children(notes)
            .children(Provider::ALL.map(running).into_iter().flatten())
            .child(ui::note(p, "Your yes covers this file and the program's path, not what the script calls or reads.").flex_none())
            .child(div().flex_none().pt(u(2.)).font_weight(FontWeight::BOLD).child(heading))
            .children(ends)
            .child(ui::inset(p, script(p, &a.lines)).h_auto().flex_none().debug_selector(|| "lib-shared-lines".into()))
            .child(ui::end_mark(&a.end, &a.scroll));
        let back = self.back_click(cx);
        let (ready, keys) = (shared.busy.is_none(), a.keys.read(cx));
        let open = ready && a.open();
        let status = shared.busy.or(a.unread().then_some("Read to the end of the script first.")).unwrap_or_default();
        let foot = div()
            .items_center()
            .child(ui::note(p, status).flex_1().min_w_0())
            .child(
                ui::button("lib-shared-back", p, if shared.editing.is_some() { "Back" } else { "Cancel" }, ready, back.clone())
                    .track_focus(&keys.deny),
            )
            // The keyboard is on it only while it takes a click.
            .child(
                ui::primary("lib-shared-allow", p, "Let it run", open, self.shared(cx, |s, _, cx| s.approve(cx)))
                    .when(open, |b| b.track_focus(&keys.allow)),
            );
        let title = match a.new {
            true => format!("Let {} run?", visible(&a.name)),
            false => format!("Let this version of {} run?", visible(&a.name)),
        };
        let foot = said_over(self.refused(&At::Over, "lib-shared-approve-error", p, cx), foot);
        let (yes, no) = (self.shared(cx, |s, _, cx| s.approve(cx)), back.clone());
        let dialog = self.dialog_scrolled("lib-shared-approval", &title, 720., body, foot, back, Some(keys), p);
        keys::under(dialog.key_context(ROUND_CONTEXT).track_focus(&keys.home), &a.keys, move |stop, window, cx| match stop.gives() {
            true => yes(window, cx),
            false => no(window, cx),
        })
    }
}

/// The buttons under what they were refused for, which no scrolling hides.
fn said_over(refused: Option<Div>, foot: Div) -> Div {
    match refused {
        Some(refused) => div().flex_col().child(refused).child(foot.flex().flex_none().justify_end().gap(u(6.))),
        None => foot,
    }
}

/// What the driver's lines and the tests do as a click would.
#[cfg(any(test, luna_test, feature = "shots"))]
impl LibraryPanel {
    /// `find <name>`, `add`, `edit`, `share` (the own hook that is up), `name|
    /// matcher|timeout|file|text|event|runs <text>`, `for <account>` (its box
    /// in the form), `pick <path>`, `look`, `again`, `folder`, `put-folder`,
    /// `end` (the approval's end), `allow`, `let` (the same with no wait for
    /// the dialog to be up a moment, for a picture), `tick|untick|row|keep <account>`,
    /// `tick-in|untick-in <environment's id> <account>`,
    /// `remove <n>`, `rename <name>` (typed; `yes` commits), `delete`, `yes`,
    /// `back`, `reload`. True when it was one of these.
    pub(crate) fn drive_shared(&mut self, action: &str, text: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let name = if let Some(Sel::Shared(name)) = &self.selected { name.clone() } else { String::new() };
        let shared = self.shared.clone();
        match action {
            "find" => self.select(Sel::Shared(text.into()), window, cx),
            "add" => self.add_shared(window, cx),
            "share" => {
                let Some(Sel::Hook(key)) = &self.selected else { return false };
                let shown = self.shown(cx);
                let hook = shown.as_ref().and_then(|s| s.hooks.iter().find(|h| h.key == *key));
                let Some(copy) = hook.and_then(|h| Self::shareable(&h.copies)).cloned() else { return false };
                self.share_hook(&copy, window, cx);
            }
            "name" | "matcher" | "timeout" | "file" => {
                let Some(form) = &shared.read(cx).editing else { return false };
                let field = match action {
                    "name" => &form.name,
                    "matcher" => &form.matcher,
                    "timeout" => &form.timeout,
                    _ => &form.script,
                };
                field.clone().update(cx, |f, cx| f.set_value(text.to_owned(), window, cx));
                shared.update(cx, |_, cx| cx.notify());
            }
            "text" => {
                let Some(form) = &shared.read(cx).editing else { return false };
                form.text.clone().update(cx, |f, cx| f.set_value(text.replace("\\n", "\n"), window, cx));
                shared.update(cx, |_, cx| cx.notify());
            }
            "event" => shared.update(cx, |s, cx| s.set(|e| e.event = text.into(), cx)),
            "runs" => {
                let Some(runs) = Interpreter::ALL.into_iter().find(|i| i.name() == text) else { return false };
                shared.update(cx, |s, cx| s.set(|e| e.interpreter = runs, cx));
            }
            "for" => shared.update(cx, |s, cx| {
                s.set(
                    |e| {
                        if !e.on.remove(text) {
                            e.on.insert(text.into());
                        }
                    },
                    cx,
                )
            }),
            "pick" => shared.update(cx, |s, cx| s.take_script(text.into(), window, cx)),
            "edit" => shared.update(cx, |s, cx| s.edit(&name, window, cx)),
            "look" => shared.update(cx, |s, cx| s.look(cx)),
            "again" => shared.update(cx, |s, cx| s.look_again(&name, cx)),
            "folder" => shared.update(cx, |s, cx| s.look_at_folder(&name, cx)),
            "put-folder" => shared.update(cx, |s, cx| s.put_back_folder(&name, cx)),
            "end" => {
                let Some(approval) = &shared.read(cx).approval else { return false };
                let end = -approval.scroll.max_offset().y;
                approval.scroll.set_offset(gpui::point(gpui::px(0.), end));
                cx.notify();
            }
            "allow" => shared.update(cx, |s, cx| s.approve(cx)),
            #[cfg(any(test, feature = "shots"))]
            "let" => shared.update(cx, |s, cx| {
                s.approval.iter_mut().for_each(Approval::arm);
                s.approve(cx);
            }),
            // `<environment's id> <account>`.
            "tick-in" | "untick-in" => {
                let Some((id, account)) = text.split_once(' ') else { return false };
                shared.update(cx, |s, cx| s.tick_away(&name, id, account, action == "tick-in", cx));
            }
            "tick" | "untick" => shared.update(cx, |s, cx| s.tick(&name, text, action == "tick", cx)),
            "row" => shared.update(cx, |s, cx| s.ask_row(&name, text, cx)),
            "keep" => shared.update(cx, |s, cx| s.keep(&name, text, cx)),
            "remove" => {
                let Ok(i) = text.parse() else { return false };
                shared.update(cx, |s, cx| s.toggle_removed(i, cx));
            }
            "rename" => {
                shared.update(cx, |s, cx| s.start_rename(&name, window, cx));
                let Some((_, field)) = &shared.read(cx).renaming else { return false };
                field.clone().update(cx, |f, cx| f.set_value(text.to_owned(), window, cx));
            }
            "delete" => shared.update(cx, |s, cx| s.ask_delete(&name, cx)),
            "yes" if shared.read(cx).renaming.is_some() => shared.update(cx, |s, cx| s.rename(cx)),
            "yes" => shared.update(cx, |s, cx| s.yes(cx)),
            "back" => {
                self.shared_back(window, cx);
            }
            "reload" => shared.update(cx, |s, cx| s.load(cx)),
            // What the page says of each account in environments, for a script.
            "say" => {
                let shared = shared.read(cx);
                for (hook, (on, environment, told)) in shared.hooks().iter().flat_map(|h| shared.away(h).map(move |row| (h, row))) {
                    log::warn!("drive: shared-hook {} {} {}: {} {:?}", hook.name, environment.name, on.account, told.word, told.notes);
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
impl LibraryPanel {
    /// What is over the page, and what is said of the last change.
    pub fn shared_up(&self, cx: &App) -> (Option<&'static str>, Option<String>) {
        let shared = self.shared.read(cx);
        let up = match shared {
            s if s.asked.is_some() => Some("question"),
            s if s.approval.is_some() => Some("approval"),
            s if s.editing.is_some() => Some("form"),
            s if s.renaming.is_some() => Some("name"),
            _ => None,
        };
        (up, shared.error.as_ref().map(|(_, why)| why.clone()))
    }

    /// The accounts ticked in the form, and its script.
    pub fn shared_form_state(&self, cx: &App) -> Option<(Vec<String>, String)> {
        let form = self.shared.read(cx).editing.as_ref()?;
        Some((form.on.iter().cloned().collect(), form.text.read(cx).value().to_string()))
    }

    /// Let it run is open.
    pub fn shared_can_allow(&self, cx: &App) -> bool {
        self.shared.read(cx).approval.as_ref().is_some_and(Approval::open)
    }

    /// The keyboard of the approval that is up.
    pub fn shared_approval_keys(&self, cx: &App) -> Entity<Keys> {
        self.shared.read(cx).approval.as_ref().expect("the approval is up").keys.clone()
    }
}

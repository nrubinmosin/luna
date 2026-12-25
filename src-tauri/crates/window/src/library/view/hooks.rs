//! A hook's page: when it runs and what, and the accounts that have it, each
//! changed by itself. The form and the questions are over the panel.

use super::super::hooks::{
    Asked, Copy, Entry as Hook, Form, Owner, SAVING, Saved, Source, Standing, Trouble, asked_text, brief, by_hand, effect_lines, event_when,
};
use super::page::set;
use super::*;
use crate::account_hooks::HookFile;
use crate::accounts::COPIED;
use crate::identity::Target;
use crate::kit::text::unsafe_text;
use crate::kit::{DropItem, Dropdown};
use crate::panels::Provider;

const SHARE: &str = "Keep the hook and its script in the Library once, and tick the accounts that get it.";

pub(super) fn provider(p: &Palette, provider: Provider) -> Div {
    let gel = match provider {
        Provider::Claude => ui::Gel::claude(p),
        Provider::Codex => ui::Gel::codex(p),
    };
    ui::capsule_gel(gel, false, provider.label())
}

/// What an account has, over its own page.
pub(super) fn hooks_of_said(source: &Source, hooks: usize) -> Say {
    let name = source.owner.named();
    let say = Say::default().strong(&name);
    match hooks {
        0 if !source.read && source.error.is_none() => Say::default().plain("Reading the hooks of ").strong(&name).plain("…"),
        0 if !source.troubles().is_empty() => Say::default().plain("Luna cannot tell which hooks ").strong(&name).plain(" has."),
        0 => say.plain(" has no hooks yet."),
        1 => say.plain(" has 1 hook."),
        n => say.plain(format!(" has {n} hooks.")),
    }
}

impl LibraryPanel {
    /// What is wrong with an account's files, where its hooks are, each with
    /// the way to the file.
    fn troubles(&self, id: &str, source: &Source, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let line = |(i, trouble): (usize, Trouble)| {
            let words = div().flex_1().min_w(u(200.)).child(incoming::wrap(&trouble.text));
            let way = self.file_way(&format!("{id}-{i}"), source, &trouble, p, cx);
            let line = div().flex().flex_wrap().items_center().gap(u(8.)).child(words).children(way);
            ui::alert_content(p, trouble.tone, line).flex_none().debug_selector(|| "lib-hooks-trouble".into()).into_any_element()
        };
        source.troubles().into_iter().enumerate().map(line).collect()
    }

    /// The way to the file a trouble is about: the person's editor, or for a
    /// settings file of an environment Accounts, whose **Edit…** has it.
    pub(super) fn file_way(&self, id: &str, source: &Source, trouble: &Trouble, p: &Palette, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let file = trouble.file?;
        if source.opens() {
            let owner = source.owner.clone();
            let open = self.act(cx, move |v, _, cx| v.hooks.update(cx, |h, cx| h.open_file(&owner, file, cx)));
            return Some(self.button(id, p, "Open the file", true, open));
        }
        let next = Self::in_accounts(&source.owner);
        let accounts = self.act(cx, move |v, window, cx| v.guard(next.clone(), window, cx));
        (file != HookFile::Hooks).then(|| self.button(id, p, "Edit it in Accounts", true, accounts))
    }

    /// An account's own page in Accounts.
    fn in_accounts(owner: &Owner) -> Next {
        Next::Accounts(owner.scope.target().clone(), owner.account.clone())
    }

    /// The hooks of one account, as its button in Accounts asks: its own page,
    /// or the first hook it has once they are read; `add`, the form of a new
    /// one.
    pub(crate) fn show_hooks_of(&mut self, target: Target, account: AccountRef, add: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.look(View::Everything, cx);
        self.group = Some(Group::Hooks);
        self.guard(Next::HooksOf(target, account, add), window, cx);
        cx.notify();
    }

    /// Goes from an account's page to the first hook it has, once that is known.
    pub(super) fn find_hooks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.finding {
            return;
        }
        let Some(Sel::HooksOf(target, account)) = self.selected.clone() else {
            self.finding = false;
            return;
        };
        let hooks = self.hooks.read(cx);
        let Some(source) = hooks.source_at(&target, &account).filter(|s| s.read || s.error.is_some()) else { return };
        let owner = source.owner.clone();
        self.finding = false;
        if std::mem::take(&mut self.adding) {
            return self.add_hook(window, cx);
        }
        let own = self.shown(cx).and_then(|s| s.hooks.iter().find(|h| h.has(&owner)).map(|h| Sel::Hook(h.key.clone())));
        let source = self.hooks.read(cx).source(&owner);
        let shared = || Some(self.shared_of(source?, cx).first()?.0.clone());
        if let Some(sel) = own.or_else(shared) {
            self.show(sel, None, window, cx);
        }
    }

    /// The account a new hook is for, where the person came from one.
    pub(super) fn hooks_from(&self) -> Option<(&Target, &AccountRef)> {
        match &self.selected {
            Some(Sel::HooksOf(target, account)) => Some((target, account)),
            _ => self.hooks_of.as_ref().map(|(target, account)| (target, account)),
        }
    }

    pub(super) fn hook_saved(&mut self, saved: &Saved, cx: &mut Context<Self>) {
        if let Some(to) = &saved.to {
            self.look(View::Everything, cx);
            if self.selected.is_none() || matches!(self.selected, Some(Sel::Hook(_) | Sel::HooksOf(..))) {
                self.selected = Some(Sel::Hook(to.clone()));
                self.opened = true;
            }
        }
        cx.notify();
    }

    pub(super) fn add_hook(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        let hooks = self.hooks.clone();
        let on = self.hooks_from();
        hooks.update(cx, |h, cx| h.add(on, window, cx));
    }

    fn copy_hook(&mut self, like: &Hook, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        self.hooks.update(cx, |h, cx| h.add_copy(like, window, cx));
    }

    /// Reads the files again: they change outside Luna too.
    fn reload_hooks(&self, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let reload = self.hook(cx, |h, _, cx| h.reload(cx));
        self.button("lib-hook-reload", p, "Reload", self.hooks.read(cx).can_reload(), reload).into_any_element()
    }

    /// What the last change came to, while no form is there to say it.
    pub(super) fn hook_said(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let hooks = self.hooks.read(cx);
        if hooks.form.is_some() {
            return Vec::new();
        }
        let busy = hooks.busy.map(|busy| ui::note(p, busy).flex_none().into_any_element());
        let error = hooks.error.as_ref().map(|e| {
            ui::alert(p, Tone::Trouble, incoming::wrap(e)).flex_none().debug_selector(|| "lib-hook-error".into()).into_any_element()
        });
        busy.into_iter().chain(error).collect()
    }

    /// The page of a hook that is no longer there.
    pub(super) fn no_hook_page(&self, narrow: bool, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let text = if self.hooks.read(cx).loading() { "Reading…" } else { "No account has this hook any more." };
        self.back(narrow, p, cx).into_iter().chain([ui::note(p, text).into_any_element()]).chain(self.hook_said(p, cx)).collect()
    }

    /// An account's own page: what it has, what is wrong with its files, and
    /// a new hook for it.
    pub(super) fn hooks_of_page(
        &self,
        target: &Target,
        account: &AccountRef,
        shown: &Shown,
        narrow: bool,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let hooks = self.hooks.read(cx);
        let Some(source) = hooks.source_at(target, account) else {
            let text = "This account is not here now, so its hooks cannot be shown.";
            return std::iter::once(self.head(&account.key(), "Hooks", None, narrow, p, cx))
                .chain([ui::note(p, text).into_any_element()])
                .chain(self.hook_said(p, cx))
                .collect();
        };
        let name = source.owner.named();
        let mine: Vec<_> = shown.hooks.iter().filter(|h| h.has(&source.owner)).collect();
        let why = (!source.can_add() && source.read).then(|| format!("No new hook now: {}.", hooks.no_room(source)));
        let new = self.act(cx, |v, window, cx| v.add_hook(window, cx));
        let mut card = ui::card(p);
        let own = mine.iter().map(|hook| (Sel::Hook(hook.key.clone()), hook.name.clone(), cap(&event_when(&hook.event))));
        let rows: Vec<_> = own.chain(self.shared_of(source, cx)).collect();
        let count = rows.len();
        for (i, (sel, name, about)) in rows.into_iter().enumerate() {
            let open = self.act(cx, move |v, window, cx| v.select(sel.clone(), window, cx));
            card = card.when(i > 0, |d| d.child(ui::fade(p))).child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.short_text(format!("lib-hooks-of-{i}"), name, None, p).font_weight(FontWeight::BOLD))
                            .child(ui::note(p, about)),
                    )
                    .child(self.link(format!("lib-hooks-of-open-{i}"), p, "Open", true, open)),
            );
        }
        let new = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(u(8.))
            .child(self.primary("lib-hooks-of-new", p, "New hook…", hooks.ready() && hooks.form.is_none() && source.can_add(), new))
            .children(why.map(|why| ui::note(p, why).min_w_0()));
        std::iter::once(self.head(&name, "Hooks", Some(self.reload_hooks(p, cx)), narrow, p, cx))
            .chain([self.said("lib-sentence", &hooks_of_said(source, count), narrow, p).into_any_element()])
            .chain(self.troubles("lib-hooks-open", source, p, cx))
            .chain(self.hook_said(p, cx))
            .chain((count > 0).then(|| card.into_any_element()))
            .chain([new.into_any_element()])
            .collect()
    }

    fn hook(&self, cx: &Context<Self>, f: impl Fn(&mut Hooks, &mut Window, &mut Context<Hooks>) + 'static) -> OnClick {
        self.act(cx, move |v, window, cx| {
            v.menu = None;
            v.hooks.update(cx, |h, cx| f(h, window, cx));
        })
    }

    pub(super) fn hook_page(&self, hook: &Hook, narrow: bool, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let hooks = self.hooks.read(cx);
        let several = hook.copies.len() > 1;
        let what = |text: String| div().min_w_0().pt(u(2.)).child(text);
        let timeout = hook.copies.first().and_then(|c| c.hook.timeout.as_ref());
        let timeout = timeout.map_or_else(|| "The CLI's own".into(), |t| format!("{} seconds", visible(t)));
        let label = match hook.kind.as_str() {
            "http" => "Address",
            "prompt" | "agent" => "Prompt",
            _ if hook.command() => "Command",
            _ => "Runs",
        };
        let when = div()
            .flex()
            .flex_wrap()
            .gap(u(8.))
            .pt(u(2.))
            .child(cap(&event_when(&hook.event)))
            .when(event_when(&hook.event) != format!("on {}", visible(&hook.event)), |d| d.child(ui::note(p, visible(&hook.event))));
        let facts = ui::card(p)
            .child(set(p, "When", true, when))
            .when(!hook.matcher.is_empty(), |d| d.child(set(p, "Only for", false, what(visible(&hook.matcher)))))
            .when(!hook.command(), |d| d.child(set(p, "Kind", false, what(visible(&hook.kind)))))
            .when(!hook.runs.is_empty(), |d| {
                let text = div().px(u(8.)).py(u(4.)).child(incoming::wrap(&visible(&hook.runs)));
                d.child(set(p, label, false, ui::inset(p, text).h_auto().debug_selector(|| "lib-hook-runs".into())))
            })
            .child(set(p, "Timeout", false, what(timeout)));
        let mut copies =
            ui::card(p).child(div().flex_none().font_weight(FontWeight::BOLD).text_color(p.text_dim).child("Accounts with this hook"));
        for (i, copy) in hook.copies.iter().enumerate() {
            copies = copies.when(i > 0, |d| d.child(ui::fade(p))).child(self.hook_copy(i, copy, p, cx));
        }
        let like = hook.clone();
        let add = self.act(cx, move |v, window, cx| v.copy_hook(&like, window, cx));
        let to = hooks.copy_to(hook);
        let free = hooks.can_add() && to.is_ok();
        let share = Self::shareable(&hook.copies).cloned().filter(|_| self.shared.read(cx).here()).map(|copy| {
            let ready = self.shared.read(cx).ready() && hooks.ready() && hooks.form.is_none();
            let share = self.act(cx, move |v, window, cx| v.share_hook(&copy, window, cx));
            self.button("lib-hook-share", p, "Share…", ready, share).tip(self.tips, p, vec![SHARE.into()])
        });
        // Over the buttons: where the click was, so it cannot be out of view.
        copies = copies.children(self.share_said(p, cx));
        copies = copies.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(u(8.))
                .pt(u(4.))
                .child(self.button("lib-hook-more", p, "Add to another account…", free, add))
                .children(share)
                .children(self.shared.read(cx).busy.map(|busy| ui::note(p, busy)))
                .children(to.err().map(|why| ui::note(p, why).min_w_0().debug_selector(|| "lib-hook-more-why".into()))),
        );
        std::iter::once(self.head(&hook.name, "Hook", Some(self.reload_hooks(p, cx)), narrow, p, cx))
            .chain([self.said("lib-sentence", &hook.sentence(), narrow, p).into_any_element()])
            .chain(several.then(|| {
                ui::note(p, "Each account has its own copy. A change to one leaves the others as they are.").flex_none().into_any_element()
            }))
            .chain(self.hook_said(p, cx))
            .chain([facts.into_any_element(), copies.into_any_element()])
            .collect()
    }

    fn hook_copy(&self, i: usize, copy: &Copy, p: &Palette, cx: &Context<Self>) -> Div {
        let hooks = self.hooks.read(cx);
        let Some(source) = hooks.source(&copy.owner) else { return div() };
        let account = &copy.owner.account;
        let ready = hooks.ready() && hooks.form.is_none();
        let codex = account.provider == Provider::Codex;
        let file = source.files.iter().find(|f| f.file == copy.file);
        let state = match copy.standing {
            Standing::Runs => div().text_color(p.good()).child("Runs"),
            Standing::NoStart => ui::marked(p, Tone::Trouble, "Codex does not start"),
            Standing::Missing => ui::marked(p, Tone::Trouble, "Script missing"),
            Standing::Review => div().text_color(p.markdown_heading()).child("Needs review in Codex"),
            Standing::Off => div().text_color(p.text_dim).child("Turned off in Codex"),
            Standing::AllOff => div().text_color(p.markdown_heading()).child("All hooks turned off"),
            Standing::NotLoaded => div().text_color(p.markdown_heading()).child("Not loaded"),
            Standing::Never => div().text_color(p.text_dim).child("Never runs"),
        };
        let mut notes: Vec<String> = Vec::new();
        if let Some(missing) = &copy.hook.missing {
            notes.push(format!("There is no file at {}. Edit the command or put the script back.", visible(missing)));
        }
        match (copy.standing, copy.file) {
            (Standing::AllOff, HookFile::Settings) => notes.push(
                "disableAllHooks is on in settings.json. Claude Code runs none of these hooks, unless a project turns it off.".into(),
            ),
            (Standing::AllOff, _) => notes.push("hooks is off under [features] in config.toml. Codex runs none of these hooks.".into()),
            (Standing::NotLoaded, file_of) => {
                let why = file.and_then(|f| f.not_loaded.as_deref()).unwrap_or_default();
                notes.push(format!("Codex loads no hook from {}: {}.", file_of.name(), visible(why)));
            }
            (Standing::Never, _) => notes.push(format!("Codex does not run {} hooks.", visible(&copy.hook.kind))),
            _ => {}
        }
        let more: Vec<_> = copy.hook.runs_key.iter().chain(&copy.hook.fields).map(|f| visible(f)).collect();
        if !more.is_empty() {
            notes.push(format!("Also in it: {}.", more.join(" · ")));
        }
        if file.is_some_and(|f| f.will_overwrite_on_sync) {
            notes.push(COPIED.into());
        }
        let command = copy.hook.kind == "command";
        let elsewhere = match (copy.hook.editable, copy.hook.removable) {
            (true, _) => None,
            (false, true) if command => Some("Its text does not fit the form here."),
            (false, true) => Some("Luna edits only command hooks here."),
            (false, false) => Some("It is not in a form Luna knows."),
        };
        let accounts = Self::in_accounts(&copy.owner);
        let elsewhere = elsewhere.map(|why| {
            let row = div().flex().flex_wrap().gap_x(u(8.)).child(ui::note(p, format!("{why} {}", by_hand(copy.file))).min_w_0());
            row.when(copy.file != HookFile::Hooks, |d| {
                d.child(self.link(
                    format!("lib-hook-accounts-{i}"),
                    p,
                    "Open Accounts",
                    true,
                    self.act(cx, move |v, w, cx| v.guard(accounts.clone(), w, cx)),
                ))
            })
        });
        let review = (codex && copy.standing == Standing::Review).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap_x(u(8.))
                .child(ui::note(p, "Type /hooks in a Codex session and approve it there. Luna cannot do it for you.").min_w_0())
                .child(self.link(
                    format!("lib-hook-review-{i}"),
                    p,
                    "Copy /hooks",
                    true,
                    self.act(cx, |v, _, cx| v.copy("/hooks".into(), cx)),
                ))
        });
        let (edit, remove) = (copy.clone(), copy.clone());
        let place = copy.owner.env.as_deref().map(|env| ui::note(p, format!("in {}", visible(env))));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .py(u(3.))
            .gap(u(2.))
            .debug_selector(move || format!("lib-hook-copy-{i}"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(u(8.))
                    .child(provider(p, account.provider))
                    .child(div().min_w_0().truncate().font_weight(FontWeight::BOLD).child(visible(&account.name)))
                    .children(place)
                    .child(state.font_weight(FontWeight::BOLD))
                    .child(div().flex_1())
                    .when(copy.hook.editable, |d| {
                        let edit = self.hook(cx, move |h, window, cx| h.edit(edit.clone(), window, cx));
                        d.child(self.button(&format!("lib-hook-edit-{i}"), p, "Edit…", ready, edit))
                    })
                    .when(copy.hook.removable, |d| {
                        let remove = self.hook(cx, move |h, _, cx| h.ask_remove(remove.clone(), cx));
                        d.child(self.button(&format!("lib-hook-remove-{i}"), p, "Remove…", ready, remove))
                    }),
            )
            .children(notes.into_iter().map(|n| ui::note(p, n)))
            .children(self.troubles(&format!("lib-hook-open-{i}"), source, p, cx))
            .children(review)
            .children(elsewhere)
    }

    /// The question or the form that is up goes; false: there was none. A form
    /// left by its question has the keyboard again.
    pub(super) fn hook_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let asked = self.hooks.read(cx).asked.is_some();
        let went = self.hooks.update(cx, |h, cx| h.back(cx));
        if let Some(form) = self.hooks.read(cx).form.as_ref().filter(|_| asked) {
            form.command.clone().update(cx, |f, cx| f.focus(window, cx));
        }
        went
    }

    /// The form or the question that is up, over the panel.
    pub(super) fn hook_over(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let hooks = self.hooks.read(cx);
        if let Some(asked) = &hooks.asked {
            return Some(self.hook_question(asked, p, cx));
        }
        hooks.form.as_ref().map(|form| self.hook_form(form, hooks, p, cx))
    }

    fn hook_question(&self, asked: &Asked, p: &Palette, cx: &Context<Self>) -> Div {
        let who = asked.owner.named();
        let removes = asked.removes.is_some();
        let (title, yes) = match removes {
            true => (format!("Remove the hook from {who}?"), "Remove"),
            false => (format!("Save the hook on {who}?"), "Save"),
        };
        let lines = asked_text(asked).lines().map(str::to_owned).chain(effect_lines(&asked.effects)).collect::<Vec<_>>();
        let no = self.act(cx, |v, window, cx| {
            v.hook_back(window, cx);
        });
        let agree = self.hook(cx, |h, _, cx| h.agree(cx));
        let answer = match removes {
            true => ui::Button::new("lib-hook-yes", yes).danger().on_click_rc(agree).render(p).focusable().tab_stop(true),
            false => self.primary("lib-hook-yes", p, yes, true, agree),
        };
        let foot = div().child(self.button("lib-hook-no", p, "Cancel", true, no.clone())).child(answer);
        let last = lines.len() - 1;
        let body = div().children(lines.into_iter().enumerate().map(|(i, line)| {
            div().flex_none().when(i == last, |d| d.debug_selector(|| "lib-hook-question-last".into())).child(incoming::wrap(&line))
        }));
        self.dialog("lib-hook-question", &title, 560., body, foot, no, p)
    }

    fn hook_form(&self, form: &Form, hooks: &Hooks, p: &Palette, cx: &Context<Self>) -> Div {
        let ready = hooks.ready();
        let able = ready && !form.lost;
        let who = form.owner.named();
        let title = if form.was.is_some() { format!("Edit the hook on {who}") } else { "New hook".to_owned() };
        let row = |name: String, control: AnyElement| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(u(8.))
                .child(div().flex_none().w(u(86.)).font_weight(FontWeight::BOLD).child(name))
                .child(control)
        };
        let accounts = form.was.is_none().then(|| {
            let items = hooks
                .choices()
                .map(|s: &Source| {
                    let (owner, able) = (s.owner.clone(), s.can_add());
                    let label = if able { owner.named() } else { format!("{} · {}", owner.named(), hooks.no_room(s)) };
                    DropItem {
                        label: label.into(),
                        chosen: owner == form.owner,
                        enabled: able,
                        group: None,
                        pick: self.hook(cx, move |h, _, cx| h.form_account(&owner, cx)),
                    }
                })
                .collect();
            let face = who.clone();
            row("Account".into(), self.hook_list("lib-hook-account", face, ready, items, p, cx))
        });
        let known = form.file.events();
        // One this Luna does not know stays a choice for the hook that has it.
        let own = form.was.as_ref().map(|w| w.at.event.as_str()).filter(|e| !known.contains(e));
        let label = |event: &str| match event_when(event) {
            when if when == format!("on {}", visible(event)) => visible(event),
            when => format!("{} · {}", cap(&when), visible(event)),
        };
        let events = own
            .into_iter()
            .chain(known.iter().copied())
            .map(|event| {
                let name = event.to_owned();
                DropItem {
                    label: label(event).into(),
                    chosen: form.event == event,
                    enabled: true,
                    group: None,
                    pick: self.hook(cx, move |h, _, cx| h.set_event(&name, cx)),
                }
            })
            .collect();
        let face = if form.event.is_empty() { "Choose an event".into() } else { label(&form.event) };
        let field = |id: &'static str, field: &Entity<InputState>| {
            div().flex_1().min_w_0().child(ui::field(p, field, able).selector(move || id.into())).into_any_element()
        };
        // The fields show their text as it is, so what it hides is told below.
        let hidden = |field: &Entity<InputState>| {
            let text = field.read(cx).value();
            text.contains(unsafe_text).then(|| {
                let shown = format!("With its hidden characters: {}", brief(&text, 400));
                ui::marked(p, Tone::Trouble, div().flex_1().min_w_0().child(shown)).flex_none()
            })
        };
        let key = form.was.as_ref().and_then(|w| w.runs_key.as_ref());
        let kept = form.was.as_ref().map(|w| w.fields.iter().map(|f| visible(f)).collect::<Vec<_>>().join(" · ")).filter(|f| !f.is_empty());
        let source = hooks.source(&form.owner);
        let warned = source.is_some_and(|s| s.files.iter().any(|f| f.file == form.file && f.will_overwrite_on_sync));
        let troubles = source.map(|s| self.troubles("lib-hook-form-open", s, p, cx)).unwrap_or_default();
        let held = hooks.form_held();
        let codex = form.owner.account.provider == Provider::Codex;
        let note = |text: String| ui::note(p, text).flex_none();
        let written = format!(
            "Luna writes it to {} of {} and does not run it. Sessions you start after that use it.{}",
            form.file.name(),
            who,
            if codex {
                " Codex asks you to review a new or changed hook first, unless it already trusts the same one at its place."
            } else {
                ""
            }
        );
        let body = div()
            // First, for the form may have more than a small window shows.
            .children(
                hooks
                    .error
                    .as_ref()
                    .map(|e| ui::alert(p, Tone::Trouble, incoming::wrap(e)).flex_none().debug_selector(|| "lib-hook-form-error".into())),
            )
            .children(
                held.map(|held| ui::alert(p, Tone::Trouble, incoming::wrap(&held)).flex_none().debug_selector(|| "lib-hook-held".into())),
            )
            .children(troubles)
            .when(warned, |d| d.child(ui::alert(p, Tone::Attention, COPIED).flex_none()))
            .children(accounts)
            .child(row("When".into(), self.hook_list("lib-hook-events", face, able, events, p, cx)))
            .child(row("Only for".into(), field("lib-hook-matcher", &form.matcher)))
            .children(hidden(&form.matcher))
            .child(row(key.map_or_else(|| "Command".into(), |key| visible(key)), field("lib-hook-command", &form.command)))
            .children(hidden(&form.command))
            .child(row(
                "Timeout".into(),
                div()
                    .flex()
                    .items_center()
                    .gap(u(6.))
                    .child(div().flex().w(u(110.)).child(field("lib-hook-timeout", &form.timeout)))
                    .child(ui::note(p, "seconds"))
                    .into_any_element(),
            ))
            .children(kept.map(|kept| note(format!("Kept as it is: {kept}"))))
            .child(note(written))
            .children(hooks.busy.map(|busy| note(busy.into())));
        let back = self.hook(cx, |h, _, cx| {
            h.back(cx);
        });
        let saving = hooks.busy == Some(SAVING);
        let foot = div().child(self.button("lib-hook-cancel", p, "Cancel", hooks.busy.is_none(), back.clone())).child(self.primary(
            "lib-hook-save",
            p,
            if saving { "Saving…".to_owned() } else { format!("Save  {}+S", crate::keys::primary_modifier()) },
            hooks.can_save(cx),
            self.hook(cx, |h, _, cx| h.save(cx)),
        ));
        self.dialog("lib-hook-form", &title, 620., body, foot, back, p)
    }

    fn hook_list(
        &self,
        id: &'static str,
        face: String,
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
            width: u(330.),
            items,
            on_toggle: self.act(cx, move |v, _, cx| v.toggle_menu(id, cx)),
            on_close: self.act(cx, |v, _, cx| v.close_menu(cx)),
        }
        .render(p)
        .focusable()
        .tab_stop(true)
        .into_any_element()
    }
}

/// What the driver's lines and the tests do as a click would.
#[cfg(any(test, luna_test, feature = "shots"))]
impl LibraryPanel {
    /// `add`, `edit <n>` and `remove <n>` (the nth account of the hook that
    /// is up), `event <name>`, `matcher <text>`, `command <text>`, `timeout
    /// <text>`, `save`, `yes`, `back`, `find <name>` (the hook of that name
    /// picked), `of <account>` (its page). True when it was one of these.
    pub(crate) fn drive_hook(&mut self, action: &str, text: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let shown = self.shown(cx);
        let entry = |v: &Self| {
            let Some(Sel::Hook(key)) = &v.selected else { return None };
            shown.as_ref()?.hooks.iter().find(|h| h.key == *key).cloned()
        };
        let copy = |v: &Self| entry(v)?.copies.get(text.parse::<usize>().ok()?).cloned();
        match action {
            "find" => {
                let key = shown.as_ref().and_then(|s| s.hooks.iter().find(|h| h.name == text)).map(|h| h.key.clone());
                let Some(key) = key else { return false };
                self.select(Sel::Hook(key), window, cx);
            }
            "add" => match entry(self).filter(|_| text == "like") {
                Some(like) => self.copy_hook(&like, window, cx),
                None => self.add_hook(window, cx),
            },
            "edit" | "remove" => {
                let Some(copy) = copy(self) else { return false };
                self.hooks.update(cx, |h, cx| if action == "edit" { h.edit(copy, window, cx) } else { h.ask_remove(copy, cx) });
            }
            "account" => {
                let hooks = self.hooks.read(cx);
                let Some(owner) = hooks.choices().map(|s| s.owner.clone()).find(|o| o.named() == text) else { return false };
                self.hooks.update(cx, |h, cx| h.form_account(&owner, cx));
            }
            "of" => {
                let Scope::Account(account) = super::super::gets::scope_of(text) else { return false };
                self.show_hooks_of(Target::ThisPc, account, false, window, cx);
            }
            "event" => self.hooks.update(cx, |h, cx| h.set_event(text, cx)),
            "matcher" | "command" | "timeout" => {
                let Some(form) = &self.hooks.read(cx).form else { return false };
                let field = match action {
                    "matcher" => &form.matcher,
                    "command" => &form.command,
                    _ => &form.timeout,
                };
                field.clone().update(cx, |f, cx| f.set_value(text.to_owned(), window, cx));
                self.hooks.update(cx, |_, cx| cx.notify());
            }
            "reload" => self.hooks.update(cx, |h, cx| h.reload(cx)),
            "save" => self.hooks.update(cx, |h, cx| h.save(cx)),
            "yes" => self.hooks.update(cx, |h, cx| h.agree(cx)),
            "back" => {
                self.hook_back(window, cx);
            }
            // As **Edit it in Accounts** in the form does.
            "accounts" => {
                let Some(next) = self.hooks.read(cx).form.as_ref().map(|form| Self::in_accounts(&form.owner)) else { return false };
                self.guard(next, window, cx);
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
impl LibraryPanel {
    /// The accounts the form offers, and the one it is for.
    pub fn hook_form_accounts(&self, cx: &App) -> (Vec<String>, String) {
        let hooks = self.hooks.read(cx);
        (hooks.choices().map(|s| s.owner.named()).collect(), hooks.form.as_ref().map(|f| f.owner.named()).unwrap_or_default())
    }

    /// What is typed as the form's command, and why the form cannot be saved.
    pub fn hook_form_text(&self, cx: &App) -> Option<(String, Option<String>)> {
        let hooks = self.hooks.read(cx);
        Some((hooks.form.as_ref()?.command.read(cx).value().to_string(), hooks.form_held()))
    }

    /// Why the hook that is up can go to no other account.
    pub fn hook_no_copy(&self, cx: &App) -> Option<&'static str> {
        let Some(Sel::Hook(key)) = &self.selected else { return None };
        let hooks = self.hooks.read(cx);
        hooks.copy_to(hooks.entries().iter().find(|h| h.key == *key)?).err()
    }

    /// As on a host that is not Linux, whose commands an environment has not.
    pub fn hooks_apart(&mut self, cx: &mut Context<Self>) {
        self.hooks.update(cx, |h, _| h.apart = true);
    }

    /// The question on a hook that is up.
    pub fn hook_question_text(&self, cx: &App) -> Option<String> {
        let hooks = self.hooks.read(cx);
        let text = |a: &Asked| [vec![asked_text(a)], effect_lines(&a.effects)].concat().join("\n");
        hooks.asked.as_ref().map(text)
    }

    /// Whether the form can be saved, and what is said of the last change.
    pub fn hook_state(&self, cx: &App) -> (bool, Option<String>) {
        let hooks = self.hooks.read(cx);
        (hooks.can_save(cx), hooks.error.clone())
    }

    pub fn hook_form_open(&self, cx: &App) -> bool {
        self.hooks.read(cx).form.is_some()
    }
}

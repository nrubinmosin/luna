//! **Check a session**: what a session of a kind, an account, a folder and a
//! place gets, and why.

use super::super::gets::{Verdict, folder_label};
use super::super::hooks::Standing;
use super::super::placement::folder_order;
use super::*;
use crate::identity::Target;
use crate::kit::{DropItem, Dropdown};

/// One line of the answer.
struct Answer {
    group: Group,
    name: String,
    gets: bool,
    why: String,
    /// What leads to where it is decided.
    go: Option<(&'static str, Next)>,
}

impl LibraryPanel {
    /// The session asked about, with what is there in place of what is not.
    fn asked(&self, shown: &Shown, cx: &App) -> Session {
        let env = self.checked.target.as_ref().and_then(|t| crate::target_name(t, cx)).map(str::to_owned);
        let role = self.checked.role.unwrap_or(Role::Chat);
        let here =
            |a: &AccountRef| shown.world.known.iter().any(|k| k.account == *a && env.as_ref().map_or(k.pc, |env| k.envs.contains(env)));
        let first = || shown.world.known.iter().map(|k| &k.account).find(|a| here(a)).or(shown.world.known.first().map(|k| &k.account));
        let account = self.checked.account.as_ref().filter(|a| here(a)).or_else(first).cloned();
        let account = account.unwrap_or(AccountRef { provider: crate::panels::Provider::Claude, name: String::new() });
        let o = shown.world.overview(env.as_deref());
        let folder = self.checked.folder.clone().filter(|f| o.is_some_and(|o| o.folders.iter().any(|x| x.path == *f)));
        Session { account, role, env, folder }
    }

    fn dropdown(&self, id: &'static str, face: String, width: f32, items: Vec<DropItem>, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        Dropdown {
            id: id.into(),
            face: face.into(),
            open: self.menu.as_deref() == Some(id),
            enabled: true,
            width: u(width),
            items,
            on_toggle: self.act(cx, move |v, _, cx| v.toggle_menu(id, cx)),
            on_close: self.act(cx, |v, _, cx| v.close_menu(cx)),
        }
        .render_fitted(p, u(width.max(250.)), self.tips)
        .focusable()
        .tab_stop(true)
    }

    fn check(&mut self, f: impl FnOnce(&mut Checked), cx: &mut Context<Self>) {
        f(&mut self.checked);
        self.session_scroll.set_offset(Default::default());
        self.close_menu(cx);
    }

    /// Where the session runs. An environment's answer is read again, as it
    /// stands now.
    fn check_at(&mut self, target: Option<Target>, cx: &mut Context<Self>) {
        if self.checked.target != target {
            self.checked.folder = None;
        }
        if let Some(target) = &target {
            let target = target.clone();
            self.read_guest(&target, cx);
        }
        self.check(|c| c.target = target, cx);
    }

    fn asking_bar(&self, q: &Session, shown: &Shown, p: &Palette, cx: &Context<Self>) -> Div {
        let world = &shown.world;
        let item = |label: String, chosen: bool, pick: OnClick| DropItem { label: label.into(), chosen, enabled: true, group: None, pick };
        let role_name = |r: Role| match r {
            Role::Chat => "chat",
            Role::Lead => "lead",
            Role::Helper => "helper",
        };
        let roles = Role::ALL
            .map(|r| item(role_name(r).into(), r == q.role, self.act(cx, move |v, _, cx| v.check(|c| c.role = Some(r), cx))))
            .into();
        let accounts = world
            .known
            .iter()
            .map(|k| {
                let here = q.env.as_ref().map_or(k.pc, |env| k.envs.contains(env));
                let label = match here {
                    true => k.key(),
                    false if k.pc => format!("{} · only on This PC", k.key()),
                    false => format!("{} · only in {}", k.key(), visible(&k.envs[0])),
                };
                // One that is only somewhere else takes the question there.
                let away = (!here).then(|| if k.pc { None } else { places::target_of(&k.envs[0], cx) });
                let account = k.account.clone();
                let pick = self.act(cx, move |v, _, cx| {
                    if let Some(target) = &away {
                        v.check_at(target.clone(), cx);
                    }
                    let account = account.clone();
                    v.check(|c| c.account = Some(account), cx);
                });
                item(label, k.account == q.account, pick)
            })
            .collect();
        let mut targets = vec![item("This PC".into(), q.env.is_none(), self.act(cx, |v, _, cx| v.check_at(None, cx)))];
        let mut names: Vec<_> = world.envs.iter().map(|e| (e.name.clone(), None)).collect();
        names.extend(shown.unread.iter().map(|e| (e.name.clone(), Some(e.why))));
        names.sort();
        targets.extend(names.into_iter().filter_map(|(name, why)| {
            let target = places::target_of(&name, cx)?;
            let label = why.map_or_else(|| visible(&name), |why| format!("{} · {}", visible(&name), why.trim_start_matches("is ")));
            Some(item(label, q.env.as_ref() == Some(&name), self.act(cx, move |v, _, cx| v.check_at(Some(target.clone()), cx))))
        }));
        let folders = world.overview(q.env.as_deref()).map(|o| (o, folder_order(&o.folders)));
        let any = if folders.as_ref().is_some_and(|(_, f)| !f.is_empty()) { "any other folder" } else { "any folder" };
        let mut inside = vec![item(any.into(), q.folder.is_none(), self.act(cx, |v, _, cx| v.check(|c| c.folder = None, cx)))];
        let mut folder = any.to_owned();
        for (o, f) in folders.iter().flat_map(|(o, list)| list.iter().map(move |f| (o, f))) {
            let (label, path) = (folder_label(&o.folders, f), f.path.clone());
            let chosen = q.folder.as_ref() == Some(&path);
            if chosen {
                folder.clone_from(&label);
            }
            inside.push(item(label, chosen, self.act(cx, move |v, _, cx| v.check(|c| c.folder = Some(path.clone()), cx))));
        }
        let place = q.env.as_deref().map_or_else(|| "This PC".to_owned(), visible);
        let word = |text: &'static str| div().flex_none().text_size(u(15.)).child(text);
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_x(u(8.))
            .gap_y(u(6.))
            .child(word("What does a"))
            .child(self.dropdown("lib-check-role", role_name(q.role).into(), 86., roles, p, cx))
            .child(word("on"))
            .child(self.dropdown("lib-check-account", q.account.key(), 150., accounts, p, cx))
            .child(word("in"))
            .child(self.dropdown("lib-check-folder", folder, 150., inside, p, cx))
            .child(word("on"))
            .child(self.dropdown("lib-check-place", place, 120., targets, p, cx))
            .child(word("get?"))
    }

    fn source_asked<'a>(&self, q: &Session, cx: &'a App) -> Option<&'a Source> {
        self.hooks.read(cx).sources.iter().find(|s| s.owner.account == q.account && s.owner.env == q.env)
    }

    fn answers(&self, q: &Session, shown: &Shown, cx: &App) -> Vec<Answer> {
        let world = &shown.world;
        let mut out = Vec::new();
        if let Some(own) = world.session_own_file(q) {
            out.push(Answer {
                group: Group::Instructions,
                name: format!("Its own {own}"),
                gets: true,
                why: "Not from the library. Luna never changes it.".into(),
                go: None,
            });
        }
        let given = |item: Item| {
            let Verdict { gets, why, folder } = world.verdict(&item, q);
            let sel = Sel::of(&item.entry());
            let next = match folder {
                Some(path) => Next::Rule(sel.clone(), q.env.clone(), path),
                None => Next::Select(sel.clone()),
            };
            Answer { group: sel.group(), name: item.name, gets, why, go: Some(("Change", next)) }
        };
        out.extend(world.pc.instructions.iter().map(|i| given(i.into())));
        out.extend(world.pc.skills.iter().map(|s| given(s.into())));
        for e in &shown.hooks {
            // Only the account's own hooks can be said anything of here.
            let copies = e.copies.iter().filter(|c| c.owner.account == q.account && c.owner.env == q.env);
            let Some(best) = copies.min_by_key(|c| c.standing != Standing::Runs) else { continue };
            let when = super::super::hooks::event_when(&e.event);
            let (gets, why) = match best.standing {
                Standing::Runs => (true, format!("Runs {when}")),
                Standing::NoStart => (false, "Codex does not start with its config.toml".into()),
                Standing::Missing => (false, "Its script is missing".into()),
                Standing::Review => (false, "Waits for your review in Codex".into()),
                Standing::Off => (false, "Turned off in Codex".into()),
                Standing::AllOff => (false, "All hooks of the account are turned off".into()),
                Standing::NotLoaded => (false, "Codex loads no hook from its file".into()),
                Standing::Never => (false, "Codex does not run hooks of this kind".into()),
            };
            let go = Some(("Change", Next::Select(Sel::Hook(e.key.clone()))));
            out.push(Answer { group: Group::Hooks, name: e.name.clone(), gets, why, go });
        }
        for hook in self.shared.read(cx).hooks() {
            let (gets, why) = match &q.env {
                None => hook.gets(&q.account.key()),
                Some(_) => (false, "The Library's hooks run on This PC only".into()),
            };
            let go = Some(("Change", Next::Select(Sel::Shared(hook.name.clone()))));
            out.push(Answer { group: Group::Hooks, name: hook.name.clone(), gets, why, go });
        }
        out.extend(shown_system(&world.pc).filter_map(|s| {
            let Verdict { gets, why, .. } = world.system_verdict(s, q)?;
            let go = Some(("Open", Next::Select(Sel::System(s.name.clone()))));
            Some(Answer { group: Group::Luna, name: s.name.clone(), gets, why, go })
        }));
        // Nor does it get the rest where no session starts.
        if let Some(file) = self.source_asked(q, cx).and_then(Source::stopped_by) {
            for a in out.iter_mut().filter(|a| a.gets) {
                a.gets = false;
                a.why = format!("{} does not start with its {}", q.account.provider.label(), file.name());
            }
        }
        out
    }

    pub(super) fn session(&self, shown: &Shown, p: &Palette, cx: &Context<Self>) -> Div {
        let q = self.asked(shown, cx);
        let view = div().flex().flex_col().flex_1().min_h_0().gap(u(10.)).px(u(2.)).child(self.asking_bar(&q, shown, p, cx));
        if let Some(env) = q.env.as_ref().and_then(|env| shown.unread.iter().find(|e| e.name == *env)) {
            let name = visible(&env.name);
            let text = if env.stopped() {
                "Start it to see what its sessions get.".to_owned()
            } else {
                format!("What its sessions get shows once {name} answers.")
            };
            return view.child(
                div()
                    .debug_selector(|| "lib-check-unread".into())
                    .flex()
                    .flex_col()
                    .gap(u(6.))
                    .p(u(12.))
                    .child(div().text_size(u(16.)).font_weight(FontWeight::BOLD).child(format!("{name} {}", env.why)))
                    .child(ui::note(p, text))
                    .children(self.way_in("lib-check-start", env, p, cx).map(|start| div().flex().child(start))),
            );
        }
        let answers = self.answers(&q, shown, cx);
        let column = |gets: bool| {
            let mine: Vec<_> = answers.iter().filter(|a| a.gets == gets).collect();
            let title = if gets { "Gets" } else { "Does not get" };
            let head = div()
                .flex()
                .flex_none()
                .items_center()
                .gap(u(8.))
                .text_color(p.text_dim)
                .child(div().font_weight(FontWeight::BOLD).child(title))
                .child(ui::tag(p, mine.len().to_string()));
            let mut card = ui::card(p).flex_1().min_w_0().child(head);
            for group in Group::ALL {
                let lines: Vec<_> = mine.iter().filter(|a| a.group == group).collect();
                if lines.is_empty() {
                    continue;
                }
                card = card.child(div().flex_none().pt(u(5.)).font_weight(FontWeight::BOLD).text_color(p.text_dim).child(group.label()));
                card = card.children(lines.into_iter().map(|a| self.answer(a, p, cx)));
            }
            if mine.is_empty() { card.child(ui::note(p, "Nothing.")) } else { card }
        };
        let note = shown.world.session_note(&q);
        let hooks = self.hook_note(&q, cx);
        let columns = div()
            .size_full()
            .flex()
            .flex_col()
            .gap(u(8.))
            .pb(u(4.))
            .children(note.map(|n| ui::note(p, n).flex_none()))
            .children(hooks.map(|(tone, n)| {
                let words = div().flex_1().min_w(u(200.)).child(incoming::wrap(&n));
                let source = self.source_asked(&q, cx);
                let ways = source.into_iter().flat_map(|s| s.troubles().into_iter().enumerate().map(move |(i, t)| (i, s, t)));
                let ways = ways.filter_map(|(i, s, t)| self.file_way(&format!("lib-check-open-{i}"), s, &t, p, cx));
                let line = div().flex().flex_none().flex_wrap().items_center().gap(u(8.));
                line.child(ui::marked(p, tone, words).flex_1().min_w(u(240.))).children(ways)
            }))
            .child(div().flex().flex_none().items_start().gap(u(12.)).child(column(true)).child(column(false)));
        view.child(ui::scroll("lib-check", p, columns.flex_1().min_h_0()).tracked(&self.session_scroll))
    }

    /// Why no session starts there, or the answer may leave out hooks of the
    /// account.
    fn hook_note(&self, q: &Session, cx: &App) -> Option<(Tone, String)> {
        let source = self.source_asked(q, cx)?;
        let why: Vec<_> = source.troubles().into_iter().map(|t| t.text).collect();
        let (name, why) = (source.owner.named(), (!why.is_empty()).then(|| why.join(" "))?);
        Some(match source.stopped_by() {
            Some(_) => (Tone::Trouble, format!("No session starts on {name}. {why}")),
            None => (Tone::Attention, format!("Not all hooks of {name} are known here. {why}")),
        })
    }

    fn answer(&self, a: &Answer, p: &Palette, cx: &Context<Self>) -> Div {
        let id = format!("lib-check-{}-{}", a.group.key(), a.name);
        let link = a.go.clone().map(|(label, next)| {
            let go = self.act(cx, move |v, window, cx| match &next {
                Next::Select(sel) => v.select(sel.clone(), window, cx),
                // The page is up already: nothing of it goes.
                Next::Rule(sel, ..) if v.selected.as_ref() == Some(sel) => v.go(next.clone(), window, cx),
                _ => v.guard(next.clone(), window, cx),
            });
            self.link(id.clone(), p, label, true, go)
        });
        let (mark, color) = if a.gets { ("✓", p.good()) } else { ("✕", p.muted()) };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(6.))
            .py(u(2.))
            .child(div().flex_none().w(u(14.)).self_start().text_color(color).font_weight(FontWeight::BOLD).child(mark))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.short_text(format!("{id}-name"), visible(&a.name), None, p).font_weight(FontWeight::BOLD))
                    .child(ui::note(p, a.why.clone())),
            )
            .children(link)
    }
}

#[cfg(any(test, luna_test, feature = "shots"))]
impl LibraryPanel {
    /// **Check a session** on what `line` names, in any order: `chat`, `lead`
    /// or `helper`, an account as `claude/work`, `at=` an environment or
    /// `pc`, `in=` a listed folder's path or nothing.
    pub(crate) fn drive_check(&mut self, line: &str, cx: &mut Context<Self>) -> bool {
        self.look(View::Session, cx);
        for word in line.split_whitespace() {
            if let Some(role) = Role::ALL.into_iter().find(|r| r.key() == word) {
                self.checked.role = Some(role);
            } else if let Some(path) = word.strip_prefix("in=") {
                self.checked.folder = (!path.is_empty()).then(|| path.to_owned());
            } else if let Some(name) = word.strip_prefix("at=") {
                let target = places::target_of(name, cx);
                if target.is_none() && name != "pc" {
                    return false;
                }
                self.check_at(target, cx);
            } else if let Scope::Account(account) = super::super::gets::scope_of(word) {
                self.checked.account = Some(account);
            } else {
                return false;
            }
        }
        cx.notify();
        true
    }
}

#[cfg(test)]
impl LibraryPanel {
    /// What **Check a session** answers now: a name, whether it gets it, why.
    pub fn checked_answers(&self, cx: &App) -> Vec<(String, bool, String)> {
        let Some(shown) = self.shown(cx) else { return Vec::new() };
        let q = self.asked(&shown, cx);
        self.answers(&q, &shown, cx).into_iter().map(|a| (a.name, a.gets, a.why)).collect()
    }

    /// What it says of hooks it cannot know.
    pub fn checked_hook_note(&self, cx: &App) -> Option<String> {
        let shown = self.shown(cx)?;
        self.hook_note(&self.asked(&shown, cx), cx).map(|(_, text)| text)
    }
}

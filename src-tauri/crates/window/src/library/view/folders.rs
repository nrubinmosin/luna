//! Project folders with a choice of accounts of their own for a skill: the
//! rows on a skill's page, the list of the folders, and an environment's
//! folder browser.

use super::super::change::{self, Click};
use super::super::gets::{FolderLine, Tick, folder_can_seed, folder_label};
use super::super::placement::{folder_order, setting_folder};
use super::super::{Folder, Widened};
use super::page::{Boxes, line};
use super::places::Place;
use super::*;
use crate::guest_folders::{Browser, Picked};

pub(super) struct FolderBrowser {
    pub(super) place: Place,
    browser: Entity<Browser>,
    _picked: Subscription,
}

/// The accounts of a folder's side, which its choice is made among.
fn accounts(world: &World, env: Option<&str>) -> Vec<String> {
    world.folder_keys(env).into_iter().filter(|k| k.contains('/')).collect()
}

/// What a folder without a choice of its own starts from: what its sessions
/// get now. None where that is not known, or it has one.
fn seed(world: &World, env: Option<&str>, path: &str, skill: &str) -> Option<Vec<String>> {
    let o = world.overview(env)?;
    let folder = o.folders.iter().find(|f| f.path == path)?;
    if !folder_can_seed(folder) || folder.skills.contains_key(skill) {
        return None;
    }
    let entry = world.pc.skills.iter().find(|s| s.name == skill)?;
    let reach = setting_folder(o, Some(folder), skill).map_or(entry.accounts.as_slice(), |f| &f.skills[skill]);
    Some(change::reach_of(&world.folder_boxes(reach, env), &accounts(world, env)))
}

impl LibraryPanel {
    /// A skill's rows for the folders where it is not the same as elsewhere.
    pub(super) fn folder_rows(&self, item: &Item, shown: &Shown, p: &Palette, cx: &Context<Self>) -> Div {
        let world = &shown.world;
        let lines = world.folders(&item.name);
        let runs = |f: &FolderLine| item.runs_on.takes(if f.env.is_some() { RunPlace::Environments } else { RunPlace::ThisPc });
        let rows: Vec<_> = lines
            .iter()
            .enumerate()
            .filter(|(_, f)| f.own.is_some() || f.from.is_some() && runs(f) && !f.ignored)
            .map(|(i, f)| self.folder_row(i, f, item, world, runs(f), p, cx))
            .collect();
        let left: Vec<_> = lines.iter().enumerate().filter(|(_, f)| f.own.is_none() && f.from.is_none() && runs(f)).collect();
        let unread =
            item.runs_on.takes(RunPlace::Environments).then(|| self.unread_lines("lib-rules", shown, "folders are not known", p, cx));
        let add = self.menu_button("lib-add-folder", "Add a folder", (false, false), 230., || self.add_menu(&left, item, shown, cx), p, cx);
        div()
            .flex()
            .flex_col()
            .gap(u(2.))
            .when(rows.is_empty(), |d| d.child(line().child("The same in every folder")))
            .children(rows)
            .children(unread.into_iter().flatten())
            .child(div().flex().pt(u(2.)).child(add))
    }

    #[allow(clippy::too_many_arguments)]
    fn folder_row(&self, i: usize, f: &FolderLine, item: &Item, world: &World, runs: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let at = (f.env.clone(), f.path.clone());
        let busy = self.place(f.env.as_deref(), cx).is_none_or(|place| place.library.read(cx).locked());
        let unread = self.place(f.env.as_deref(), cx).is_some_and(|place| place.library.read(cx).settings_unread());
        let row = || line().ml(u(18. * f.depth as f32));
        let name = || div().flex().flex_none().gap(u(7.)).child("In").child(div().font_weight(FontWeight::BOLD).child(f.named()));
        let give_up = |id: &str, label: String| {
            let (at, skill) = (at.clone(), item.name.clone());
            let act = self.act(cx, move |v, _, cx| {
                v.rule = v.rule.take().filter(|r| *r != at);
                v.set_rule(&at, &skill, None, cx);
            });
            self.link(format!("{id}-{i}"), p, label, !busy, act)
        };
        let words = |text: String| div().min_w_0().child(text);
        let Some(own) = &f.own else {
            let from = f.from.as_deref().unwrap_or_default();
            let start = at.clone();
            let apart = self.act(cx, move |v, _, cx| v.start_rule(start.clone(), cx));
            return row().child(name()).child(words(format!("the same as {from}"))).child(self.link(
                format!("lib-rule-apart-{i}"),
                p,
                "Set apart",
                !busy && f.can_seed,
                apart,
            ));
        };
        let unused = if f.ignored {
            Some("not used, its path leads outside ~/projects".to_owned())
        } else if !runs {
            item.runs_on
                .only()
                .map(|only| format!("not used, the skill is for {}", if only == "This PC only" { only } else { "environments only" }))
        } else {
            None
        };
        if let Some(why) = unused {
            return row().child(name()).child(words(why)).child(give_up("lib-rule-remove", "Remove".into()));
        }
        if self.rule.as_ref() != Some(&at) {
            let open = at.clone();
            let change = self.act(cx, move |v, _, cx| {
                v.rule = Some(open.clone());
                cx.notify();
            });
            let who = world.folder_who(own, f.env.as_deref()).text;
            return row().child(name()).child(words(who)).children(f.note.map(|note| ui::note(p, note))).child(self.link(
                format!("lib-rule-change-{i}"),
                p,
                "Change",
                !unread,
                change,
            ));
        }
        let env = f.env.clone();
        let paths = self.place(env.as_deref(), cx).map(|place| place.scope.session_paths()).unwrap_or_default();
        let (clicked, skill) = (at.clone(), item.name.clone());
        let on = world.folder_boxes(own, env.as_deref());
        let boxes = Boxes {
            id: "lib-rule".into(),
            keys: world.folder_keys(env.as_deref()),
            tick: Box::new(move |key| if on.contains(key) { Tick::On } else { Tick::Off }),
            more: false,
            note: Box::new(|_| None),
            enabled: !busy,
            click: Rc::new(move |v, click, _, cx| v.click_rule(&clicked, &skill, &click, cx)),
        };
        let done = self.act(cx, |v, _, cx| {
            v.rule = None;
            cx.notify();
        });
        let same = f.from.as_ref().map_or_else(|| "Same as elsewhere".to_owned(), |from| format!("Same as {from}"));
        let path = self.short_text_tipped(
            "lib-rule-path",
            paths.display(&f.path).into_owned(),
            paths.full_display(&f.path).into_owned().into(),
            Some(p.text_dim),
            p,
        );
        div().ml(u(18. * f.depth as f32)).py(u(2.)).child(
            ui::inset(
                p,
                div().flex().flex_col().px(u(8.)).py(u(4.)).children([
                    line().flex_nowrap().child(name()).child(path),
                    line().children(self.quick(&boxes, p, cx)).child(give_up("lib-rule-same", same)).child(self.link(
                        "lib-rule-done",
                        p,
                        "Done",
                        true,
                        done,
                    )),
                    self.boxes(&boxes, p, cx),
                ]),
            )
            .h_auto(),
        )
    }

    fn add_menu(&self, left: &[(usize, &FolderLine)], item: &Item, shown: &Shown, cx: &Context<Self>) -> Vec<Line> {
        let able = |env: Option<&str>| self.place(env, cx).is_some_and(|place| !place.library.read(cx).locked());
        let mut lines: Vec<Line> = left
            .iter()
            .map(|(i, f)| {
                let at = (f.env.clone(), f.path.clone());
                let act = self.item(&format!("lib-rule-add-{i}"), f.named(), cx, move |v, _, cx| v.start_rule(at.clone(), cx));
                Line::Item(act.enabled(f.can_seed && able(f.env.as_deref())).keyboard())
            })
            .collect();
        if !lines.is_empty() {
            lines.push(Line::Rule);
        }
        for (i, env) in self.sides(item.runs_on, shown).into_iter().enumerate() {
            let label = match &env {
                None if shown.world.envs.is_empty() => "Another folder…".to_owned(),
                None => "Another folder on This PC…".to_owned(),
                Some(name) => format!("Another folder in {}…", visible(name)),
            };
            let on = able(env.as_deref());
            let act = self.item(&format!("lib-rule-new-{i}"), label, cx, move |v, w, cx| v.add_folder(env.clone(), true, w, cx));
            lines.push(Line::Item(act.enabled(on).keyboard()));
        }
        lines
    }

    /// Where a folder can be: This PC, and each environment that answers.
    fn sides(&self, runs_on: RunsOn, shown: &Shown) -> Vec<Option<String>> {
        let pc = runs_on.takes(RunPlace::ThisPc).then_some(None);
        let envs = shown.world.envs.iter().filter(|_| runs_on.takes(RunPlace::Environments)).map(|e| Some(e.name.clone()));
        pc.into_iter().chain(envs).collect()
    }

    /// A box of a folder's own choice, by that choice as it is now: the page
    /// drew what an answer may have changed since.
    fn click_rule(&mut self, at: &(Option<String>, String), skill: &str, click: &Click, cx: &mut Context<Self>) {
        let Some(shown) = self.shown(cx) else { return };
        let Some(o) = shown.world.overview(at.0.as_deref()) else { return };
        let Some(reach) = o.folders.iter().find(|f| f.path == at.1).and_then(|f| f.skills.get(skill)) else { return };
        let next = change::reach_after(reach, &accounts(&shown.world, at.0.as_deref()), click);
        self.set_rule(at, skill, Some(next), cx);
    }

    /// Writes a folder's choice for a skill, or gives it up.
    fn set_rule(&mut self, (env, path): &(Option<String>, String), skill: &str, reach: Option<Vec<String>>, cx: &mut Context<Self>) {
        let place = self.place(env.as_deref(), cx);
        if let Some(place) = place.as_ref().filter(|place| !place.library.read(cx).locked()) {
            return place.library.update(cx, |l, cx| l.set_folder_skill(path, skill, reach, cx).detach());
        }
        let why = if place.is_some() { "Another change is still on its way" } else { "The environment does not answer now" };
        self.library.update(cx, |l, cx| {
            l.error = Some(format!("{why}, so the folder's choice was not changed. Try again."));
            cx.notify();
        });
        cx.notify();
    }

    /// A choice of its own for a folder, from what it gets now; an
    /// environment's is read again first, for what it gets may have changed.
    fn start_rule(&mut self, at: (Option<String>, String), cx: &mut Context<Self>) {
        let Some(Sel::Skill(skill)) = self.selected.clone() else { return };
        let Some(place) = self.place(at.0.as_deref(), cx).filter(|place| !place.library.read(cx).locked()) else { return };
        self.rule = Some(at.clone());
        let read = place.guest().then(|| place.library.update(cx, |l, cx| l.load_folders(cx)));
        cx.spawn(async move |this, cx| {
            if let Some(read) = read
                && !read.await
            {
                return;
            }
            let _ = this.update(cx, |v, cx| {
                if !v.knows_place(&place) || v.rule.as_ref() != Some(&at) || v.selected != Some(Sel::Skill(skill.clone())) {
                    return;
                }
                let reach = v.shown(cx).and_then(|s| seed(&s.world, at.0.as_deref(), &at.1, &skill));
                if let Some(reach) = reach {
                    v.set_rule(&at, &skill, Some(reach), cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// A folder picked and listed; with `rule`, its choice for the skill
    /// that is up opens after.
    fn add_folder(&mut self, env: Option<String>, rule: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.place(env.as_deref(), cx).filter(|place| !place.library.read(cx).locked()) else { return };
        if place.guest() {
            return self.browse_guest_folder(place, env, rule, window, cx);
        }
        self.pick_folder("Choose which skills the sessions in a folder get", window, cx, move |v, path, _, cx| {
            v.list_folder(place, env, path, rule, cx);
        });
    }

    fn list_folder(&mut self, place: Place, env: Option<String>, path: String, rule: bool, cx: &mut Context<Self>) {
        let task = place.library.update(cx, |l, cx| l.add_folder(path, cx));
        let selected = self.selected.clone();
        cx.spawn(async move |this, cx| {
            let Some(path) = task.await else { return };
            let _ = this.update(cx, |v, cx| {
                if rule && v.knows_place(&place) && v.selected == selected {
                    v.start_rule((env, path), cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn browse_guest_folder(&mut self, place: Place, env: Option<String>, rule: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(models) = crate::target_models(place.scope.target(), cx) else { return };
        let browser = cx.new(|cx| Browser::new(models, "", window, cx).existing());
        browser.update(cx, |b, cx| b.focus_path(window, cx));
        let bound = place.clone();
        let picked = cx.subscribe(&browser, move |v, browser, picked: &Picked, cx| {
            if v.folder_browser.as_ref().is_some_and(|active| active.browser == browser) && v.knows_place(&bound) {
                v.folder_browser = None;
                v.list_folder(bound.clone(), env.clone(), picked.0.clone(), rule, cx);
            }
        });
        self.folder_browser = Some(FolderBrowser { place, browser, _picked: picked });
        self.close_menu(cx);
    }

    pub(super) fn folder_browser_sheet(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let browser = self.folder_browser.as_ref()?;
        let name = crate::target_name(browser.place.scope.target(), cx).unwrap_or("Environment");
        let close = self.act(cx, |v, _, cx| {
            v.folder_browser = None;
            cx.notify();
        });
        let body = div().child(browser.browser.clone());
        Some(self.dialog("lib-guest-folder", &format!("Add a folder in {}", visible(name)), 760., body, div(), close, p))
    }

    /// The folders themselves: which are listed, and what each has.
    pub(super) fn folders_dialog(&self, shown: &Shown, p: &Palette, cx: &Context<Self>) -> Div {
        let world = &shown.world;
        let mut n = 0;
        let mut cards = Vec::new();
        for (env, o) in std::iter::once((None, &world.pc)).chain(world.envs.iter().map(|e| (Some(e.name.clone()), &e.o))) {
            let busy = self.place(env.as_deref(), cx).is_none_or(|place| place.library.read(cx).locked());
            let name = env.as_deref().map_or_else(|| "This PC".to_owned(), visible);
            let to = env.clone();
            let add = self.act(cx, move |v, w, cx| v.add_folder(to.clone(), false, w, cx));
            let head = div()
                .flex()
                .flex_none()
                .items_center()
                .child(div().flex_1().min_w_0().font_weight(FontWeight::BOLD).text_color(p.text_dim).child(name))
                .child(self.button(&format!("lib-folder-add-{}", env.as_deref().unwrap_or("pc")), p, "Add a folder…", !busy, add));
            let mut card = ui::card(p).child(head);
            for folder in folder_order(&o.folders) {
                card = card.child(ui::fade(p)).child(self.listed_folder(n, env.as_deref(), folder, o, busy, p, cx));
                n += 1;
            }
            if o.folders.is_empty() {
                card = card.child(ui::note(p, "No folders yet."));
            }
            cards.push(card);
        }
        let body = div()
            .child(ui::note(
                p,
                "A folder can have its own choice of accounts for each skill. It covers everything inside, worktrees too. A folder inside another goes first.",
            ).flex_none())
            .children(cards)
            .children(self.unread_lines("lib-folders", shown, "folders are not shown", p, cx));
        let close = self.close_sheet(cx);
        let foot = div().child(self.primary("lib-folders-done", p, "Done", true, close.clone()));
        self.dialog("lib-folder-list", "Project folders", 760., body, foot, close, p)
    }

    #[allow(clippy::too_many_arguments)]
    fn listed_folder(&self, n: usize, env: Option<&str>, f: &Folder, o: &Overview, busy: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let paths = self.place(env, cx).map(|place| place.scope.session_paths()).unwrap_or_default();
        let names = |names: Vec<String>| super::super::gets::list(&names.iter().map(|n| visible(n)).collect::<Vec<_>>());
        let mut said = Vec::new();
        if f.ignored {
            said.push("Its choices are not used: its path leads outside ~/projects.".to_owned());
        } else if f.checked == Some(false) || f.parents_checked == Some(false) {
            said.push("It could not be checked. Its choices are used as saved.".to_owned());
        } else if !f.found {
            said.push("It is not there now.".to_owned());
        }
        said.push(match f.skills.is_empty() {
            true => "No choices of its own.".into(),
            false => format!("Its own choice for {}.", names(f.skills.keys().cloned().collect())),
        });
        let outer: Vec<_> = o
            .skills
            .iter()
            .filter(|s| !f.skills.contains_key(&s.name))
            .filter_map(|s| Some(format!("{} as in {}", s.name, folder_label(&o.folders, setting_folder(o, Some(f), &s.name)?))))
            .collect();
        if !outer.is_empty() {
            said.push(format!("{}.", names(outer)));
        }
        if !f.repositories.is_empty() {
            let more = if f.more_repositories == 0 { String::new() } else { format!(" and {} more", f.more_repositories) };
            said.push(format!("Repositories: {}{more}.", f.repositories.iter().map(|r| visible(r)).collect::<Vec<_>>().join(", ")));
        }
        // Its choices for the whole of the folder it lies in; what that one
        // has a choice for already stays here.
        let conflicts: std::collections::BTreeSet<&str> = f
            .scope_parent
            .iter()
            .flat_map(|parent| o.folders.iter().filter(move |x| paths.same(&x.path, parent)))
            .flat_map(|x| f.skills.keys().filter(|name| x.skills.contains_key(*name)).map(String::as_str))
            .chain(f.scope_conflicts.iter().map(String::as_str))
            .collect();
        if f.scope_parent.is_some() && !conflicts.is_empty() {
            said.push(format!(
                "These stay here, for the folder over it has its own: {}.",
                names(conflicts.iter().map(|c| (*c).to_owned()).collect())
            ));
        }
        let at = (env.map(str::to_owned), f.path.clone());
        let wide =
            f.scope_parent.as_ref().filter(|_| !f.ignored && !f.skills.is_empty() && conflicts.len() < f.skills.len()).map(|parent| {
                let label = format!("Use for all of {}", paths.full_display(paths.leaf(parent)));
                let at = at.clone();
                let act = self.act(cx, move |v, _, cx| v.widen_folder(at.clone(), cx));
                self.link(format!("lib-folder-widen-{n}"), p, div().max_w(u(260.)).truncate().child(label.clone()), !busy, act).tip(
                    self.tips,
                    p,
                    vec![label.into()],
                )
            });
        let skills: Vec<_> = f.skills.keys().cloned().collect();
        let shown = paths.full_display(&f.path).into_owned();
        let remove = self.act(cx, move |v, _, cx| match skills.is_empty() {
            true => v.remove_folder(&at, cx),
            false => {
                v.ask = Some(Ask::Folder { at: at.clone(), shown: shown.clone(), skills: skills.clone() });
                cx.notify();
            }
        });
        let path = self.short_text_tipped(
            format!("lib-folder-path-{n}"),
            paths.display(&f.path).into_owned(),
            paths.full_display(&f.path).into_owned().into(),
            None,
            p,
        );
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(10.))
            .py(u(4.))
            .pl(u(18. * f.parents.iter().filter(|x| o.folders.iter().any(|y| y.path == **x)).count() as f32))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().flex().font_weight(FontWeight::BOLD).child(path))
                    .child(ui::note(p, said.join(" ")))
                    .children(wide.map(|link| div().flex().child(link))),
            )
            .child(self.button(&format!("lib-folder-remove-{n}"), p, if f.skills.is_empty() { "Remove" } else { "Remove…" }, !busy, remove))
    }

    /// A folder off the list, with the choices it has.
    pub(super) fn remove_folder(&mut self, at: &(Option<String>, String), cx: &mut Context<Self>) {
        self.rule = self.rule.take().filter(|r| r != at);
        if let Some(place) = self.place(at.0.as_deref(), cx) {
            place.library.update(cx, |l, cx| l.set_folder(&at.1, false, cx).detach());
        }
    }

    /// The question before a folder goes that has choices of its own.
    pub(super) fn folder_question(shown: &str, skills: &[String]) -> Vec<String> {
        let names = super::super::gets::list(&skills.iter().map(|n| visible(n)).collect::<Vec<_>>());
        let lose = match skills.len() {
            1 => "1 skill loses the choice you made for it here:".to_owned(),
            n => format!("{n} skills lose the choices you made for them here:"),
        };
        vec![
            shown.to_owned(),
            format!("{lose} {names}."),
            "Sessions there then get what the folder around it gives them, or what they get everywhere else.".into(),
            "The folder and its files stay. Luna does not keep the choices.".into(),
        ]
    }

    /// A folder's choices made those of the whole folder it lies in.
    fn widen_folder(&mut self, at: (Option<String>, String), cx: &mut Context<Self>) {
        let Some(place) = self.place(at.0.as_deref(), cx).filter(|place| !place.library.read(cx).locked()) else { return };
        let task = place.library.update(cx, |l, cx| l.widen_folder(&at.1, cx));
        cx.spawn(async move |this, cx| {
            let Ok(Widened { selected_path, layout_error, .. }) = task.await else { return };
            let _ = this.update(cx, |v, cx| {
                if !v.knows_place(&place) {
                    return;
                }
                if let Some(error) = layout_error {
                    place.library.update(cx, |l, cx| {
                        l.error = Some(format!("Folder layout failed: {error}"));
                        cx.notify();
                    });
                }
                if v.rule.as_ref() == Some(&at) {
                    v.rule = Some((at.0.clone(), selected_path));
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(any(test, luna_test, feature = "shots"))]
impl LibraryPanel {
    /// A folder's choice for the skill that is up, by the environment's name
    /// or `pc`: opened, or started where it has none; without a path, the
    /// folder browser.
    pub(crate) fn drive_rule(&mut self, env: &str, path: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let env = (env != "pc").then(|| env.to_owned());
        let Some(shown) = self.shown(cx) else { return false };
        let (Some(o), Some(Sel::Skill(skill))) = (shown.world.overview(env.as_deref()), &self.selected) else { return false };
        let Some(path) = path else {
            self.add_folder(env, true, window, cx);
            return true;
        };
        let Some(folder) = o.folders.iter().find(|f| f.path == path) else { return false };
        if folder.skills.contains_key(skill) {
            self.rule = Some((env, path.to_owned()));
            cx.notify();
        } else {
            self.start_rule((env, path.to_owned()), cx);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder starts from what its sessions get now, and only where the
    /// core has made sure what that is.
    #[test]
    fn an_unchecked_or_ignored_folder_cannot_start_a_choice() {
        let mut json = crate::panels::demo::guest_folder_scope_overview();
        let folder = crate::panels::demo::GUEST_REPO;
        json["folders"][0]["skills"] = serde_json::json!({});
        let seeded = |json| {
            let o: Overview = serde_json::from_value(json).unwrap();
            let world = World::new(o.clone(), vec![Env { name: "dev-box".into(), o }], Vec::new());
            seed(&world, Some("dev-box"), folder, "review")
        };
        assert!(seeded(json.clone()).is_some());
        json["folders"][0]["parentsChecked"] = serde_json::json!(false);
        assert!(seeded(json.clone()).is_none());
        json["folders"][0]["parentsChecked"] = serde_json::json!(true);
        json["folders"][0]["ignored"] = serde_json::json!(true);
        assert!(seeded(json).is_none());
    }
}

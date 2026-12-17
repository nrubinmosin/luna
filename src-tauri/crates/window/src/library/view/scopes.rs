use super::super::placement::{AccountFile, account_files, change_reach, file_from, folder_ticks, positive_accounts, reach_at, reach_from};
use super::super::{Folder, Place, PlaceTarget};
use super::*;
use crate::kit::{DropItem, Dropdown};

struct Placement<'a> {
    overview: &'a Overview,
    folder: Option<&'a Folder>,
    busy: bool,
    compact: bool,
    palette: &'a Palette,
    cx: &'a Context<'a, LibraryPanel>,
}

struct Placed<'a> {
    entry: Entry,
    reach: &'a [String],
    audience: Audience,
    problem: Option<&'a str>,
}

enum MapColumn<'a> {
    Instructions,
    Entry(Placed<'a>),
}

impl MapColumn<'_> {
    fn name(&self) -> &str {
        match self {
            Self::Instructions => "Account file",
            Self::Entry(item) => item.entry.name(),
        }
    }

    fn standing(&self, scope: &Scope, o: &Overview, folder: Option<&Folder>) -> (String, bool) {
        match self {
            Self::Instructions => match file_from(o, scope) {
                Some((source, file)) if &source == scope => (file.label().to_owned(), true),
                Some((source, file)) => (format!("{} · from {}", file.label(), source.label()), false),
                None => ("No choice".into(), false),
            },
            Self::Entry(item) => {
                let source = setting_folder(o, folder, item.entry.name());
                let reach = source.map_or(item.reach, |f| f.skills[item.entry.name()].as_slice());
                let result = match reach_from(reach, scope) {
                    Some((s, true)) if &s == scope => ("Set here".into(), true),
                    Some((s, true)) => (format!("From {}", s.label()), false),
                    Some((s, false)) => (format!("Kept out by {}", s.label()), false),
                    None if source.is_some() => ("Outside folder reach".into(), false),
                    None => ("No reach".into(), false),
                };
                if folder.is_some() && scope != &Scope::All {
                    let summary = folder_summary(reach, scope, o);
                    return (summary, result.1);
                }
                result
            }
        }
    }
}

fn skills(o: &Overview) -> impl Iterator<Item = Placed<'_>> {
    o.skills.iter().map(|s| Placed {
        entry: Entry::Skill(s.name.clone()),
        reach: &s.accounts,
        audience: s.audience,
        problem: s.problem.as_deref(),
    })
}

fn additions(o: &Overview) -> impl Iterator<Item = Placed<'_>> {
    o.instructions.iter().filter(|i| i.per_session).map(|i| Placed {
        entry: Entry::Instructions(i.name.clone()),
        reach: &i.accounts,
        audience: i.audience,
        problem: i.problem.as_deref(),
    })
}

fn entry_id(entry: &Entry) -> String {
    let kind = if matches!(entry, Entry::Skill(_)) { "skill" } else { "instructions" };
    format!("{kind}-{}", entry.name())
}

pub(super) fn select_entry(entry: &Entry) -> Sel {
    match entry {
        Entry::Skill(n) => Sel::Skill(n.clone()),
        Entry::Instructions(n) => Sel::Instructions(n.clone()),
        Entry::System(n) => Sel::System(n.clone()),
    }
}

pub(super) fn instruction_ties(o: &Overview) -> Vec<String> {
    Scope::all(o)
        .iter()
        .filter_map(|scope| {
            let files = account_files(o, scope);
            (files.len() > 1).then(|| tie(scope, &files))
        })
        .collect()
}

fn tie(scope: &Scope, files: &[AccountFile]) -> String {
    let names = files.iter().map(AccountFile::label).collect::<Vec<_>>().join(", ");
    format!("{} has competing instructions choices ({names}). Choose one to resolve the conflict.", scope.label())
}

fn setting_folder<'a>(o: &'a Overview, folder: Option<&'a Folder>, name: &str) -> Option<&'a Folder> {
    let f = folder?;
    std::iter::once(f)
        .chain(f.parents.iter().filter_map(|path| o.folders.iter().find(|f| f.path == *path)))
        .find(|f| f.skills.contains_key(name))
}

impl LibraryPanel {
    pub(super) fn placement(&self, o: &Overview, busy: bool, compact: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let folder = self.folder.as_ref().and_then(|path| o.folders.iter().find(|f| f.path == *path));
        let page = Placement { overview: o, folder, busy, compact, palette: p, cx };
        let body = div()
            .flex()
            .flex_col()
            .gap(u(8.))
            .p(u(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(6.))
                    .child(
                        self.short_text("lib-scope-title", self.scope.label(), None, p)
                            .flex_none()
                            .max_w(relative(0.65))
                            .font_weight(FontWeight::BOLD),
                    )
                    .child(ui::badge(
                        p,
                        Some(p.info),
                        match &self.scope {
                            Scope::All => "Every account",
                            Scope::Provider(_) => "Provider",
                            Scope::Account(_) => "One account",
                        },
                    )),
            )
            .when(folder.is_none(), |d| d.child(self.account_files_card(&page)))
            .when(folder.is_none(), |d| {
                d.child(self.placement_card("Additional instructions · for some roles only", false, additions(o), &page))
            })
            .child(self.placement_card("Skills", true, skills(o), &page));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(u(8.))
            .child(ui::note(p, "A session gets what its account gets, adjusted for its project folder, plus what is meant for its role."))
            .child(self.where_bar(&page))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(u(8.))
                    .child(self.scope_list(o, p, cx))
                    .child(ui::scroll("lib-placement", p, div().flex_1().min_w_0().h_full().child(body)).tracked(&self.placement_scroll)),
            )
            .child(self.preview(&page))
    }

    fn picker(
        &self,
        id: &str,
        face: String,
        items: Vec<DropItem>,
        width: f32,
        page: &Placement<'_>,
        item_tips: &[Option<SharedString>],
    ) -> Stateful<Div> {
        let key = id.to_owned();
        let caption = items
            .iter()
            .position(|item| item.chosen)
            .and_then(|i| item_tips.get(i).cloned().flatten())
            .unwrap_or_else(|| face.clone().into());
        Dropdown {
            id: key.clone(),
            face: face.into(),
            open: self.menu.as_deref() == Some(id),
            enabled: true,
            width: u(width),
            items,
            on_toggle: self.act(page.cx, move |v, _, cx| v.toggle_menu(&key, cx)),
            on_close: self.act(page.cx, |v, _, cx| v.close_menu(cx)),
        }
        .render_tipped(page.palette, self.tips, item_tips)
        .focusable()
        .tab_stop(true)
        .focus(|style| style.bg(page.palette.raise))
        .tip(self.tips, page.palette, vec![caption])
    }

    fn where_picker(&self, id: &str, page: &Placement<'_>) -> Stateful<Div> {
        let paths = self.scope_host.session_paths();
        let mut items: Vec<_> = std::iter::once(None)
            .chain(page.overview.folders.iter().map(Some))
            .map(|folder| {
                let path = folder.map(|f| f.path.clone());
                DropItem {
                    label: path.as_deref().map_or_else(|| "Everywhere".into(), |path| paths.display(path).into_owned()).into(),
                    chosen: page.folder.map(|f| &f.path) == path.as_ref(),
                    enabled: true,
                    group: None,
                    pick: self.act(page.cx, move |v, _, cx| {
                        v.folder.clone_from(&path);
                        v.close_menu(cx);
                    }),
                }
            })
            .collect();
        items.push(DropItem {
            label: "Add folder…".into(),
            chosen: false,
            enabled: !page.busy,
            group: None,
            pick: self.act(page.cx, |v, w, cx| {
                v.close_menu(cx);
                v.add_folder(w, cx);
            }),
        });
        let face = page.folder.map_or_else(|| "Everywhere".into(), |f| paths.display(&f.path).into_owned());
        let item_tips = if paths.is_guest() {
            std::iter::once(None)
                .chain(page.overview.folders.iter().map(|f| Some(paths.full_display(&f.path).into_owned().into())))
                .collect()
        } else {
            Vec::new()
        };
        self.picker(id, face, items, 190., page, &item_tips)
    }

    fn where_bar(&self, page: &Placement<'_>) -> Div {
        let (p, cx) = (page.palette, page.cx);
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(u(6.))
            .child(div().text_color(p.text_dim).child("Where"))
            .child(self.where_picker("lib-where", page))
            .when_some(page.folder, |d, f| {
                let path = f.path.clone();
                d.when(!f.found, |d| d.child(ui::badge(p, Some(p.attention), "Folder missing"))).child(
                    ui::button(
                        "lib-folder-remove",
                        p,
                        "Remove folder",
                        !page.busy,
                        self.act(cx, move |v, _, cx| {
                            let scope = v.scope_host.clone();
                            let task = v.library.update(cx, |l, cx| l.set_folder(&path, false, cx));
                            let path = path.clone();
                            cx.spawn(async move |this, cx| {
                                if task.await {
                                    let _ = this.update(cx, |v, cx| {
                                        if v.on_scope(&scope) && v.folder.as_ref() == Some(&path) {
                                            v.folder = None;
                                            cx.notify();
                                        }
                                    });
                                }
                            })
                            .detach();
                        }),
                    )
                    .when(!page.busy, |d| d.focusable().tab_stop(true).focus(|style| style.bg(p.raise))),
                )
            })
            .child(div().flex_1())
            .child(ui::button("lib-overview", p, "Overview", true, self.act(cx, |v, _, cx| v.show_map(cx))))
    }

    fn scope_list(&self, o: &Overview, p: &Palette, cx: &Context<Self>) -> Div {
        let folder = self.folder.as_ref().and_then(|path| o.folders.iter().find(|f| f.path == *path));
        let list = div()
            .flex()
            .flex_col()
            .pb(u(6.))
            .child(ui::list::heading(p, "Scopes"))
            .children(Scope::all(o).into_iter().map(|scope| {
                let label = scope.label();
                let id = format!("lib-scope-{}", scope.key());
                let selector = id.clone();
                let depth = scope.ancestors().count() - 1;
                let summary = scope_summary(o, folder, &scope);
                ui::list::row(p, self.scope == scope)
                    .h(u(35.))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().child(label.clone()))
                            .child(div().truncate().font_weight(FontWeight::NORMAL).text_size(u(11.)).child(summary.clone())),
                    )
                    .pl(u(10. + depth as f32 * 12.))
                    .id(SharedString::from(id))
                    .selector(move || selector.clone())
                    .focusable()
                    .tab_stop(true)
                    .focus(|style| style.bg(p.raise))
                    .tip(self.tips, p, vec![label.into(), summary.into()])
                    .on_click({
                        let act = self.act(cx, move |v, _, cx| v.pick_scope(scope.clone(), cx));
                        move |_, window, cx| act(window, cx)
                    })
            }))
            .child(div().p(u(10.)).child(ui::note(p, "A scope passes its choices down. The closest scope with a choice decides.")));
        self.source_list("lib-scopes", p, list, Some(&self.scope_scroll))
    }

    pub(super) fn pick_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if let Scope::Account(a) = &scope {
            self.preview_account = Some(a.clone());
        }
        self.scope = scope;
        self.close_menu(cx);
    }

    fn account_files_card(&self, page: &Placement<'_>) -> Div {
        let (o, p, cx) = (page.overview, page.palette, page.cx);
        let own = account_files(o, &self.scope);
        let inherited = self.scope.parent().and_then(|parent| file_from(o, &parent));
        let inherited_label = match &inherited {
            Some((scope, file)) => format!("Inherit · {} from {}", file.label(), scope.label()),
            None => "Inherit · no account file".into(),
        };
        let mut card =
            ui::card(p).gap(u(3.)).child(div().font_weight(FontWeight::BOLD).child("Account instructions file")).child(ui::note(
                p,
                "One file per account: CLAUDE.md for Claude Code or AGENTS.md for Codex. None leaves the account's own file alone.",
            ));
        if own.len() > 1 {
            card = card.child(ui::alert(p, Tone::Attention, tie(&self.scope, &own)));
        }
        if self.scope != Scope::All && own.len() <= 1 {
            let chosen = own.first().cloned();
            let scope = self.scope.clone();
            card = card.child(
                ui::radio(
                    "lib-instructions-inherit",
                    p,
                    inherited_label.clone(),
                    own.is_empty(),
                    !page.busy && chosen.is_some(),
                    self.act(cx, move |v, _, cx| {
                        if let Some(file) = &chosen {
                            v.library.update(cx, |l, cx| l.set_account_file(file, &scope, false, cx));
                        }
                    }),
                )
                .when(!page.busy && !own.is_empty(), |d| d.focusable().tab_stop(true).focus(|style| style.bg(p.raise)))
                .tip(self.tips, p, vec![inherited_label.into()]),
            );
        }
        let choices = o
            .instructions
            .iter()
            .filter(|i| !i.per_session)
            .map(|i| AccountFile::File(i.name.clone()))
            .chain(std::iter::once(AccountFile::None));
        card.children(choices.enumerate().map(|(i, file)| {
            let scope = self.scope.clone();
            let on = own.as_slice() == std::slice::from_ref(&file);
            let label = file.label().to_owned();
            let edit = file.name().map(|name| {
                let selected = Sel::Instructions(name.to_owned());
                ui::Button::new(format!("lib-instructions-edit-{i}"), "Edit")
                    .small()
                    .flat()
                    .on_click_rc(self.act(cx, move |v, w, cx| v.select(selected.clone(), w, cx)))
                    .render(p)
                    .focusable()
                    .tab_stop(true)
                    .focus(|style| style.bg(p.raise))
            });
            let radio = ui::radio(
                &format!("lib-instructions-choice-{i}"),
                p,
                label.clone(),
                on,
                !page.busy,
                self.act(cx, move |v, _, cx| {
                    if !on {
                        v.library.update(cx, |l, cx| l.set_account_file(&file, &scope, true, cx));
                    }
                }),
            )
            .flex_1()
            .min_w_0()
            .when(!page.busy, |d| d.focusable().tab_stop(true).focus(|style| style.bg(p.raise)))
            .tip(self.tips, p, vec![label.into()]);
            div().flex().gap(u(5.)).items_center().child(radio).children(edit)
        }))
    }

    fn placement_card<'a>(&self, label: &'static str, skill: bool, entries: impl Iterator<Item = Placed<'a>>, page: &Placement<'_>) -> Div {
        let p = page.palette;
        let kind = if skill { "skill" } else { "instructions" };
        let can_create = !page.busy && page.overview.source_problem.is_none();
        let mut card = ui::card(p)
            .gap(u(3.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(5.))
                    .child(self.short_text(format!("lib-title-{kind}"), label.to_owned(), None, p).font_weight(FontWeight::BOLD))
                    .child(
                        ui::button(
                            &format!("lib-place-new-{kind}"),
                            p,
                            format!("New {kind}…"),
                            can_create,
                            self.act(page.cx, move |v, w, cx| v.start_creation(skill, true, w, cx)),
                        )
                        .when(can_create, |d| d.focusable().tab_stop(true).focus(|style| style.bg(p.raise))),
                    ),
            )
            .child(ui::note(
                p,
                if skill {
                    "Skills follow the account and project folder. Role chips open the file's session roles."
                } else {
                    "Luna adds these files when it starts a session of one of their roles."
                },
            ));
        for (i, entry) in entries.enumerate() {
            if i > 0 {
                card = card.child(ui::fade(p));
            }
            card = card.child(self.placement_row(entry, page));
        }
        card
    }

    fn placement_row(&self, placed: Placed<'_>, page: &Placement<'_>) -> Div {
        let (o, p, cx) = (page.overview, page.palette, page.cx);
        let entry = placed.entry;
        let key = entry_id(&entry);
        let name = entry.name();
        let own_folder_reach = page.folder.and_then(|folder| folder.skills.get(name));
        let decides = setting_folder(o, page.folder, name);
        let reach = decides.map_or(placed.reach, |folder| folder.skills[name].as_slice());
        let ticks = decides.map(|_| folder_ticks(reach, o));
        let reach = ticks.as_deref().unwrap_or(reach);
        let own = reach_at(reach, &self.scope);
        let from = reach_from(reach, &self.scope);
        let inherited_tick = from.as_ref().is_some_and(|(source, on)| *on && source != &self.scope);
        let enabled = !page.busy && (page.folder.is_none() || (own_folder_reach.is_some() && !inherited_tick));
        let path = page.folder.map(|f| f.path.clone());
        let summary = match (page.folder, decides, &from) {
            (Some(current), Some(source), _) if current.path != source.path => {
                let paths = self.scope_host.session_paths();
                let label = if paths.is_guest() { paths.display(&source.path) } else { paths.leaf(&source.path).into() };
                format!("As {label} says · {}", folder_summary(reach, &self.scope, o))
            }
            (Some(_), None, _) => format!("As outside · {}", folder_summary(reach, &self.scope, o)),
            (Some(_), Some(_), _) => folder_summary(reach, &self.scope, o),
            (None, _, Some((scope, true))) if scope == &self.scope => "Set here".into(),
            (None, _, Some((scope, false))) if scope == &self.scope => "Kept out here".into(),
            (None, _, Some((scope, true))) => format!("From {}", scope.label()),
            (None, _, Some((scope, false))) => format!("Kept out by {}", scope.label()),
            (None, _, None) => "Not placed".into(),
        };
        let on = from.as_ref().is_some_and(|(_, on)| *on);
        let next = if on && self.scope == Scope::All { None } else { Some(!on) };
        let scope = self.scope.clone();
        let next_reach = change_reach(reach, &scope, if path.is_some() { (!on).then_some(true) } else { next });
        let toggle = self.reach_action(&entry, path.clone(), Some(next_reach), cx);
        let file = select_entry(&entry);
        let roles = Role::ALL.into_iter().filter(|role| placed.audience.has(*role)).map(Role::label).collect::<Vec<_>>().join(", ");
        let file_label = if placed.audience.every() { div().child("File") } else { ui::badge(p, Some(p.info), roles.clone()) };
        let link = ui::Button::new(format!("lib-entry-{key}"), file_label)
            .small()
            .flat()
            .on_click_rc(self.act(cx, move |v, w, cx| v.select(file.clone(), w, cx)))
            .render(p)
            .focusable()
            .tab_stop(true)
            .focus(|style| style.bg(p.raise))
            .tip(self.tips, p, vec![format!("Edit {name} · {roles}").into()]);
        let mut line = div()
            .flex()
            .items_center()
            .gap(u(5.))
            .child(
                ui::check(&format!("lib-place-{key}"), p, "", on, enabled, toggle)
                    .when(enabled, |d| d.focusable().tab_stop(true).focus(|style| style.bg(p.raise))),
            )
            .child(
                self.short_text(format!("lib-name-{key}"), name.to_owned(), None, p)
                    .flex_none()
                    .max_w(relative(0.32))
                    .font_weight(FontWeight::BOLD),
            )
            .child(link);
        if path.is_none() {
            line = line.child(self.short_text(format!("lib-reach-summary-{key}"), summary.clone(), Some(p.text_dim), p));
        }
        if path.is_none() && own.is_some() && enabled && (self.scope != Scope::All || !on) {
            let action = self.reach_action(&entry, path.clone(), Some(change_reach(reach, &scope, None)), cx);
            line = line.child(
                ui::Button::new(format!("lib-inherit-{key}"), "Use inherited")
                    .small()
                    .flat()
                    .on_click_rc(action)
                    .render(p)
                    .focusable()
                    .tab_stop(true)
                    .focus(|style| style.bg(p.raise)),
            );
        }
        let mut descendants = Scope::all(o).into_iter().filter(|s| *s != scope && s.ancestors().any(|parent| parent == scope)).peekable();
        if path.is_none() && enabled && own == Some(true) && descendants.peek().is_some() {
            let items = descendants
                .map(|s| {
                    let excluded = reach_at(reach, &s) == Some(false);
                    DropItem {
                        label: s.label().into(),
                        chosen: excluded,
                        enabled: true,
                        group: None,
                        pick: self.reach_action(&entry, path.clone(), Some(change_reach(reach, &s, (!excluded).then_some(false))), cx),
                    }
                })
                .collect();
            line = line.child(self.picker(&format!("lib-except-{key}"), "Except…".into(), items, 92., page, &[]));
        }
        let mut row = div().flex().flex_col().gap(u(2.)).child(line);
        if let Some(folder) = page.folder {
            let setting = own_folder_reach.is_some();
            let label = if setting { "Use inherited reach".to_owned() } else { "Set for this folder".to_owned() };
            let source = from.filter(|(scope, on)| *on && (!setting || scope != &self.scope)).map(|(scope, _)| {
                let path = decides.map(|f| f.path.clone());
                ui::Button::new(format!("lib-folder-inherited-{key}"), "Show source")
                    .small()
                    .flat()
                    .on_click_rc(self.act(cx, move |v, _, cx| {
                        v.folder.clone_from(&path);
                        v.pick_scope(scope.clone(), cx);
                    }))
                    .render(p)
                    .focusable()
                    .tab_stop(true)
                    .focus(|style| style.bg(p.raise))
            });
            row = row.child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(6.))
                    .child(self.short_text(format!("lib-reach-summary-{key}"), summary, Some(p.text_dim), p))
                    .children(source)
                    .child(
                        ui::button(
                            &format!("lib-folder-set-{key}"),
                            p,
                            label,
                            !page.busy,
                            self.reach_action(&entry, Some(folder.path.clone()), (!setting).then(|| positive_accounts(reach, o)), cx),
                        )
                        .when(!page.busy, |d| d.focusable().tab_stop(true).focus(|style| style.bg(p.raise))),
                    ),
            );
        }
        row.when_some(placed.problem, |d, issue| {
            d.child(self.short_text(format!("lib-entry-problem-{key}"), issue.to_owned(), Some(p.attention), p).flex_none())
        })
    }

    fn reach_action(&self, entry: &Entry, folder: Option<String>, reach: Option<Vec<String>>, cx: &Context<Self>) -> OnClick {
        let entry = entry.clone();
        self.act(cx, move |v, _, cx| {
            v.close_menu(cx);
            v.library.update(cx, |l, cx| {
                if l.busy() {
                    return;
                }
                if let Some(path) = &folder {
                    l.set_folder_skill(path, entry.name(), reach.clone(), cx).detach();
                } else {
                    l.set_reach(&entry, reach.clone().unwrap_or_default(), cx).detach();
                }
            });
        })
    }
}

fn scope_summary(o: &Overview, folder: Option<&Folder>, scope: &Scope) -> String {
    let local = |entry: &Placed<'_>| {
        let reach = folder
            .and_then(|folder| folder.skills.get(entry.entry.name()))
            .map_or_else(|| if folder.is_none() { entry.reach } else { &[] }, Vec::as_slice);
        reach_at(reach, scope)
    };
    let mut parts = Vec::new();
    if folder.is_none() {
        parts.extend(account_files(o, scope).first().map(|file| file.label().to_owned()));
        let additions = additions(o).filter(|entry| local(entry) == Some(true)).count();
        if additions > 0 {
            parts.push(format!("{additions} additional"));
        }
    }
    let skill_count = skills(o).filter(|entry| local(entry) == Some(true)).count();
    if skill_count > 0 {
        parts.push(format!("{skill_count} skills"));
    }
    let excluded = if folder.is_none() { skills(o).chain(additions(o)).filter(|entry| local(entry) == Some(false)).count() } else { 0 };
    if excluded > 0 {
        parts.push(format!("{excluded} kept out"));
    }
    if parts.is_empty() { "Inherits".into() } else { format!("Sets: {}", parts.join(" · ")) }
}

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Gets,
    KeptOut,
    Unplaced,
    OtherRole,
    Problem,
}

fn verdict(aud: Audience, role: Role, scope: &Scope, reach: &[String], folder: bool, problem: Option<&str>) -> (Verdict, Option<Scope>) {
    if !aud.has(role) {
        return (Verdict::OtherRole, None);
    }
    match reach_from(reach, scope) {
        Some((source, true)) if problem.is_some() => (Verdict::Problem, Some(source)),
        Some((source, true)) => (Verdict::Gets, Some(source)),
        Some((source, false)) => (Verdict::KeptOut, Some(source)),
        None if folder => (Verdict::KeptOut, None),
        None => (Verdict::Unplaced, None),
    }
}

fn copy_delivery(place: &Place, occupied: &str) -> Option<String> {
    match place.status.as_str() {
        "current" => None,
        "taken" | "occupied" => Some(occupied.into()),
        "missing" => Some("Copy is missing".into()),
        "behind" => Some("Copy is out of date".into()),
        _ => Some(place.problem.clone().unwrap_or_else(|| "Copy could not be laid out".into())),
    }
}

fn account_file_delivery(o: &Overview, account: &AccountRef, name: &str, source: &Scope) -> String {
    if account.provider == crate::panels::Provider::Codex && o.overridden.contains(&account.name) {
        return format!("{name} · hidden by AGENTS.override.md");
    }
    let copy = o.places.iter().find(|place| {
        matches!(&place.target, Some(PlaceTarget::Account(owner)) if owner == account) && place.instructions.as_deref() == Some(name)
    });
    match copy {
        Some(place) => copy_delivery(place, "Account's own file")
            .map_or_else(|| format!("{name} · from {}", source.label()), |why| format!("{why} · {name} selected at {}", source.label())),
        None => format!("No copy · {name} selected at {}", source.label()),
    }
}

fn skill_copy<'a>(o: &'a Overview, folder: Option<&Folder>, account: &AccountRef, name: &str) -> Option<&'a Place> {
    let places = o.places.iter().filter(|place| place.skill.as_deref() == Some(name));
    if let Some(place) = places.clone().find(|p| matches!(&p.target, Some(PlaceTarget::Account(owner)) if owner == account)) {
        return Some(place);
    }
    let folder = folder?;
    // When the account has no copy, the outermost folder that provides one
    // owns it. A more specific folder may decide whether the session uses it.
    folder.parents.iter().rev().chain(std::iter::once(&folder.path)).find_map(|folder_path| {
        places.clone().find(|p| {
            matches!(&p.target, Some(PlaceTarget::Folder { path, provider, name })
                if path == folder_path && *provider == account.provider && *name == account.name)
        })
    })
}

impl LibraryPanel {
    fn preview(&self, page: &Placement<'_>) -> Div {
        let (o, p, cx) = (page.overview, page.palette, page.cx);
        let toggle = page.compact.then(|| {
            ui::Button::new("lib-preview-toggle", if self.preview_open { "Hide" } else { "Show" })
                .small()
                .on_click_rc(self.act(cx, |v, _, cx| {
                    v.preview_open = !v.preview_open;
                    v.close_menu(cx);
                }))
                .render(p)
                .focusable()
                .tab_stop(true)
                .focus(|style| style.bg(p.raise))
        });
        if page.compact && !self.preview_open {
            return ui::card(p)
                .flex_row()
                .items_center()
                .child(div().flex_1().font_weight(FontWeight::BOLD).child("Session preview"))
                .children(toggle);
        }
        let account = self.preview_account.as_ref().filter(|a| o.accounts.contains(a)).or_else(|| o.accounts.first());
        let account_items = o
            .accounts
            .iter()
            .cloned()
            .map(|a| DropItem {
                label: a.key().into(),
                chosen: Some(&a) == account,
                enabled: true,
                group: None,
                pick: self.act(cx, move |v, _, cx| {
                    v.preview_account = Some(a.clone());
                    v.close_menu(cx);
                }),
            })
            .collect();
        let role_items = Role::ALL
            .into_iter()
            .map(|role| DropItem {
                label: role.label().into(),
                chosen: self.preview_role == role,
                enabled: true,
                group: None,
                pick: self.act(cx, move |v, _, cx| {
                    v.preview_role = role;
                    v.close_menu(cx);
                }),
            })
            .collect();
        let controls = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(u(6.))
            .child(div().font_weight(FontWeight::BOLD).child("Session preview"))
            .child(self.picker("lib-preview-role", self.preview_role.label().into(), role_items, 88., page, &[]))
            .when_some(account, |d, a| d.child(self.picker("lib-preview-account", a.key(), account_items, 145., page, &[])))
            .child(self.where_picker("lib-preview-where", page))
            .children(toggle);
        let mut lines = div().flex().flex_col().gap(u(2.)).pb(u(3.));
        if let Some(account) = account {
            let scope = Scope::Account(account.clone());
            let key = account.key();
            let note = if o.source_problem.is_some() || o.removal_confirmation.is_some() {
                Some("Layout is paused. Existing copies may differ from this preview.")
            } else if page.folder.is_some_and(|f| !f.found) {
                Some("The selected folder is missing. This preview shows its saved placements.")
            } else {
                None
            };
            lines = lines.children(note.map(|note| ui::note(p, note)));
            let picked = file_from(o, &scope);
            let effective = o.instructions_for.get(&key);
            let (origin, summary) = match picked {
                Some((source, AccountFile::File(name))) if effective == Some(&name) => {
                    let result = account_file_delivery(o, account, &name, &source);
                    (source, result)
                }
                Some((source, AccountFile::None)) if effective.is_none() => (source.clone(), format!("None · from {}", source.label())),
                Some((source, choice)) => {
                    let actual = effective.map_or("none", String::as_str);
                    (source.clone(), format!("{actual} · {} sets {}", source.label(), choice.label()))
                }
                None => (Scope::All, "No account file is placed here".into()),
            };
            let filename = match account.provider {
                crate::panels::Provider::Claude => "CLAUDE.md",
                crate::panels::Provider::Codex => "AGENTS.md",
            };
            lines = lines.child(self.preview_line("account-file", filename.into(), summary, Some((origin, None)), page));
            let mut additional = additions(o).peekable();
            if additional.peek().is_some() {
                lines = lines.child(ui::fade(p).my(u(1.))).child(ui::note(p, "Additional instructions"));
            }
            for entry in additional {
                lines = lines.child(self.preview_row(entry, account, &scope, page));
            }
            if !o.skills.is_empty() {
                lines = lines.child(ui::fade(p).my(u(1.))).child(ui::note(p, "Skills"));
            }
            for entry in skills(o) {
                lines = lines.child(ui::fade(p).my(u(1.))).child(self.preview_row(entry, account, &scope, page));
            }
        } else {
            lines = lines.child(ui::note(p, "Add an account to see what its sessions get."));
        }
        let height = if page.compact { 48. } else { 124. };
        ui::card(p)
            .flex_none()
            .gap(u(4.))
            .child(controls)
            .child(ui::scroll("lib-preview-scroll", p, div().max_h(u(height)).child(lines)).tracked(&self.preview_scroll))
    }

    fn preview_row(&self, placed: Placed<'_>, account: &AccountRef, scope: &Scope, page: &Placement<'_>) -> Div {
        let folder =
            if matches!(placed.entry, Entry::Skill(_)) { setting_folder(page.overview, page.folder, placed.entry.name()) } else { None };
        let reach = folder.map_or(placed.reach, |f| f.skills[placed.entry.name()].as_slice());
        let name = placed.entry.name();
        let o = page.overview;
        let problem = match placed.entry {
            Entry::Skill(_) => placed.problem.map(str::to_owned).or_else(|| {
                if let Some(copy) = skill_copy(o, page.folder, account, name) {
                    copy_delivery(copy, "Account's own skill")
                } else if account.provider == crate::panels::Provider::Claude
                    && folder.is_some_and(|f| f.found)
                    && o.source_problem.is_none()
                    && o.removal_confirmation.is_none()
                {
                    None // Claude folder skills are made at session start.
                } else {
                    Some("No library copy".into())
                }
            }),
            _ => {
                let overflow =
                    o.role_problems.iter().find(|p| p.entry == name && p.account == account.key() && p.role == self.preview_role);
                let source_problem = placed.problem.filter(|_| !o.role_problems.iter().any(|p| p.entry == name));
                overflow
                    .map(|p| format!("Account config may block delivery · {}", p.message))
                    .or_else(|| source_problem.map(str::to_owned))
                    .or_else(|| {
                        (o.source_problem.is_some() || o.removal_confirmation.as_ref().is_some_and(|p| p.replacement))
                            .then(|| "Source unavailable for sessions".into())
                    })
            }
        };
        let (verdict, origin) = verdict(placed.audience, self.preview_role, scope, reach, folder.is_some(), problem.as_deref());
        let source = if let Some(folder) = folder {
            let paths = self.scope_host.session_paths();
            let label = if paths.is_guest() { paths.display(&folder.path) } else { paths.leaf(&folder.path).into() };
            if page.folder.is_some_and(|current| current.path != folder.path) {
                format!("outer folder {label}")
            } else {
                format!("folder {label}")
            }
        } else {
            origin.as_ref().map_or_else(String::new, Scope::label)
        };
        let message = match verdict {
            Verdict::Gets if matches!(placed.entry, Entry::Instructions(_)) && account.provider == crate::panels::Provider::Codex => {
                format!("Gets unless project config blocks delivery · {source}")
            }
            Verdict::Gets => format!("Gets · {source}"),
            Verdict::KeptOut => format!("Kept out by {source}"),
            Verdict::Unplaced => "Not placed for this account".into(),
            Verdict::OtherRole => "Not written for this role".into(),
            Verdict::Problem => format!("{} · placed by {source}", problem.unwrap_or_default()),
        };
        let id = entry_id(&placed.entry);
        if verdict == Verdict::OtherRole {
            let file = select_entry(&placed.entry);
            return self.preview_line(&id, placed.entry.name().to_owned(), message, None, page).child(
                ui::Button::new(format!("lib-preview-source-{id}"), "File")
                    .small()
                    .flat()
                    .on_click_rc(self.act(page.cx, move |v, w, cx| v.select(file.clone(), w, cx)))
                    .render(page.palette)
                    .focusable()
                    .tab_stop(true)
                    .focus(|style| style.bg(page.palette.raise)),
            );
        }
        let target = (origin.unwrap_or_else(|| scope.clone()), folder.map(|f| f.path.clone()));
        self.preview_line(&id, placed.entry.name().to_owned(), message, Some(target), page)
    }

    fn preview_line(&self, id: &str, name: String, message: String, target: Option<(Scope, Option<String>)>, page: &Placement<'_>) -> Div {
        let p = page.palette;
        div()
            .flex()
            .items_center()
            .gap(u(7.))
            .child(self.short_text(format!("lib-preview-name-{id}"), name, None, p).flex_none().w(relative(0.27)))
            .child(self.short_text(format!("lib-preview-result-{id}"), message, Some(p.text_dim), p))
            .children(target.map(|(scope, folder)| {
                ui::Button::new(format!("lib-preview-source-{id}"), "Show scope")
                    .small()
                    .flat()
                    .on_click_rc(self.act(page.cx, move |v, _, cx| {
                        v.folder.clone_from(&folder);
                        v.scope = scope.clone();
                        v.close_menu(cx);
                    }))
                    .render(p)
                    .focusable()
                    .tab_stop(true)
                    .focus(|style| style.bg(p.raise))
            }))
    }

    pub(super) fn overview_sheet(&self, o: &Overview, width: gpui::Pixels, p: &Palette, cx: &Context<Self>) -> Div {
        let close = self.act(cx, |v, _, cx| {
            v.show_overview = false;
            cx.notify();
        });
        let folder = self.folder.as_ref().and_then(|path| o.folders.iter().find(|f| f.path == *path));
        let scopes = Scope::all(o);
        let columns: Vec<_> = (folder.is_none().then_some(MapColumn::Instructions))
            .into_iter()
            .chain(additions(o).filter(|_| folder.is_none()).map(MapColumn::Entry))
            .chain(skills(o).map(MapColumn::Entry))
            .collect();
        let per_group = if width >= u(960.) { 5 } else { 3 };
        let content = div()
            .flex()
            .flex_col()
            .gap(u(6.))
            .p(u(10.))
            .child(
                self.short_text_tipped(
                    "lib-map-where",
                    folder.map_or_else(|| "Everywhere".to_owned(), |f| self.scope_host.session_paths().display(&f.path).into_owned()),
                    folder
                        .map_or_else(|| "Everywhere".into(), |f| self.scope_host.session_paths().full_display(&f.path).into_owned().into()),
                    Some(p.text_dim),
                    p,
                )
                .flex_none(),
            )
            .when(columns.is_empty(), |d| d.child(ui::note(p, "There are no skills in the library.")))
            .children(scopes.chunks(per_group).enumerate().map(|(group, scopes)| {
                let head =
                    div().flex().gap(u(8.)).child(div().w(u(142.)).flex_none().font_weight(FontWeight::BOLD).child("Entry")).children(
                        scopes.iter().enumerate().map(|(n, scope)| {
                            self.short_text(format!("lib-map-heading-{group}-{n}"), scope.label(), None, p).font_weight(FontWeight::BOLD)
                        }),
                    );
                ui::card(p).gap(u(5.)).child(head).children(columns.iter().enumerate().map(|(row, entry)| {
                    div()
                        .flex()
                        .gap(u(8.))
                        .child(
                            self.short_text(format!("lib-map-{group}-{row}"), entry.name().to_owned(), Some(p.text_dim), p)
                                .flex_none()
                                .w(u(142.)),
                        )
                        .children(scopes.iter().enumerate().map(|(n, scope)| {
                            let (label, own) = entry.standing(scope, o, folder);
                            self.short_text(format!("lib-map-{group}-{row}-{n}"), label, Some(if own { p.text } else { p.text_dim }), p)
                                .when(own, |cell| cell.font_weight(FontWeight::BOLD))
                        }))
                }))
            }));
        self.sheet("lib-overview-sheet", "Overview", content, close, p)
    }
}

fn folder_summary(reach: &[String], scope: &Scope, o: &Overview) -> String {
    if reach.is_empty() {
        return "No accounts".into();
    }
    let reached: Vec<_> =
        o.accounts.iter().filter(|a| scope.contains(a) && super::super::how(reach, a).is_some()).map(AccountRef::key).collect();
    let standing = match reach_from(reach, scope) {
        Some((source, true)) if scope == &source => "Set here".into(),
        Some((source, true)) => format!("From {} · untick it there", source.label()),
        Some((source, false)) => format!("Kept out by {}", source.label()),
        None => "Scope has no tick".into(),
    };
    if reached.is_empty() || reached.len() == o.accounts.iter().filter(|a| scope.contains(a)).count() {
        format!("{standing} · {}", describe(reach))
    } else {
        format!("{standing} · partly: {}", reached.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::Provider;

    #[test]
    fn a_folder_deciding_an_empty_reach_keeps_out_every_account() {
        let scope = Scope::Account(AccountRef { provider: Provider::Codex, name: "work".into() });
        let check = |reach: &[String], folder| verdict(Audience::default(), Role::Chat, &scope, reach, folder, None);
        assert_eq!(check(&[], true), (Verdict::KeptOut, None));
        assert_eq!(check(&[], false), (Verdict::Unplaced, None));
        assert_eq!(check(&["codex".into()], true), (Verdict::Gets, Some(Scope::Provider(Provider::Codex))));
    }

    #[test]
    fn the_nearest_folder_that_sets_the_skill_decides() {
        let root = Folder { path: "root".into(), skills: [("review".into(), vec![])].into(), ..Default::default() };
        let parent = Folder { path: "parent".into(), parents: vec!["root".into()], ..Default::default() };
        let child = Folder { path: "child".into(), parents: vec!["parent".into(), "root".into()], ..Default::default() };
        let o = Overview { folders: vec![root, parent, child], ..Default::default() };
        assert_eq!(setting_folder(&o, o.folders.last(), "review").map(|f| f.path.as_str()), Some("root"));
    }

    #[test]
    fn a_selected_but_blank_account_file_has_no_copy_to_deliver() {
        let a = AccountRef { provider: Provider::Claude, name: "work".into() };
        assert_eq!(account_file_delivery(&Overview::default(), &a, "blank", &Scope::All), "No copy · blank selected at All accounts");
    }

    #[test]
    fn skill_delivery_uses_the_hosts_matching_account_or_outer_copy_and_status() {
        let a = AccountRef { provider: Provider::Codex, name: "work".into() };
        let folder = Folder { path: "inner".into(), parents: vec!["outer".into()], ..Default::default() };
        let copy = |status: &str, name: &str, folder: Option<&str>| Place {
            skill: Some("review".into()),
            target: Some(folder.map_or_else(
                || PlaceTarget::Account(AccountRef { name: name.into(), ..a.clone() }),
                |path| PlaceTarget::Folder { path: path.into(), provider: a.provider, name: name.into() },
            )),
            status: status.into(),
            problem: (status == "failed").then(|| "Folder copy is inaccessible".into()),
            ..Default::default()
        };
        let mut o = Overview { places: vec![copy("current", "other", None), copy("failed", "work", Some("outer"))], ..Default::default() };
        let matching = skill_copy(&o, Some(&folder), &a, "review").unwrap();
        assert_eq!(copy_delivery(matching, "Account's own skill").as_deref(), Some("Folder copy is inaccessible"));
        o.places.push(copy("taken", "work", None));
        let matching = skill_copy(&o, Some(&folder), &a, "review").unwrap();
        assert_eq!(copy_delivery(matching, "Account's own skill").as_deref(), Some("Account's own skill"));
    }
}

use super::super::placement::{
    AccountFile, account_files, change_reach, choice_label, competing, file_from, files_in_words, folder_order, folder_overrides,
    folder_summary_text, folder_ticks, positive_accounts, reach_at, reach_from, used_in,
};
use super::super::{Folder, Place, PlaceTarget};
use super::places::Place as PlacementPlace;
use super::*;
use crate::kit::{DropItem, Dropdown};

struct Placement<'a> {
    overview: &'a Overview,
    place: PlacementPlace,
    folder: Option<&'a Folder>,
    busy: bool,
    compact: bool,
    palette: &'a Palette,
    cx: &'a Context<'a, LibraryPanel>,
}

impl Placement<'_> {
    /// Where its sessions run; None for Everywhere, which is both.
    fn runs_in(&self) -> Option<RunPlace> {
        runs_in(&self.place, self.folder)
    }
}

fn runs_in(place: &PlacementPlace, folder: Option<&Folder>) -> Option<RunPlace> {
    if place.guest() { Some(RunPlace::Environments) } else { folder.map(|_| RunPlace::ThisPc) }
}

/// What to say in place of any reach where `runs_on` leaves `place` out.
fn forbidden(runs_on: RunsOn, place: Option<RunPlace>) -> Option<String> {
    place.filter(|place| !runs_on.takes(*place)).map(|_| runs_on.qualify("Doesn't run here"))
}

struct Placed<'a> {
    entry: Entry,
    reach: &'a [String],
    audience: Audience,
    runs_on: RunsOn,
    problem: Option<&'a str>,
}

enum MapColumn<'a> {
    /// The account files as they stand in one place; None: in both alike.
    Instructions(Option<RunPlace>),
    Entry(Placed<'a>),
}

impl MapColumn<'_> {
    fn name(&self) -> &str {
        match self {
            Self::Instructions(_) => "Account file",
            Self::Entry(item) => item.entry.name(),
        }
    }

    /// The place it speaks of, under its name.
    fn place(&self) -> Option<&'static str> {
        match self {
            Self::Instructions(place) => place.map(RunPlace::label),
            Self::Entry(item) => item.runs_on.only(),
        }
    }

    fn standing(&self, scope: &Scope, o: &Overview, folder: Option<&Folder>, place: Option<RunPlace>) -> (String, bool) {
        match self {
            Self::Instructions(at) => match file_from(o, scope, at.unwrap_or(RunPlace::ThisPc)) {
                Some((source, file)) if &source == scope => (file.label().to_owned(), true),
                Some((source, file)) => (format!("{} · from {}", file.label(), source.label()), false),
                None => ("No choice".into(), false),
            },
            Self::Entry(item) => {
                if let Some(forbidden) = forbidden(item.runs_on, place) {
                    return (forbidden, false);
                }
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
        runs_on: s.runs_on,
        problem: s.problem.as_deref(),
    })
}

fn additions(o: &Overview) -> impl Iterator<Item = Placed<'_>> {
    o.instructions.iter().filter(|i| i.per_session).map(|i| Placed {
        entry: Entry::Instructions(i.name.clone()),
        reach: &i.accounts,
        audience: i.audience,
        runs_on: i.runs_on,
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
    Scope::all(o).iter().filter(|scope| competing(o, scope)).map(|scope| tie(scope, &account_files(o, scope))).collect()
}

fn tie(scope: &Scope, files: &[AccountFile]) -> String {
    let names = files.iter().map(AccountFile::label).collect::<Vec<_>>().join(", ");
    format!("{} has competing instructions choices ({names}). Choose one to resolve the conflict.", scope.label())
}

fn setting_folder<'a>(o: &'a Overview, folder: Option<&'a Folder>, name: &str) -> Option<&'a Folder> {
    let f = folder.filter(|f| !f.ignored)?;
    std::iter::once(f)
        .chain(f.parents.iter().filter_map(|path| o.folders.iter().find(|f| f.path == *path)))
        .find(|f| !f.ignored && f.skills.contains_key(name))
}

const UNREAD: (&str, &str) = ("Reading…", "is being read");
const OUTDATED: (&str, &str) = ("Needs refresh", "needs a refresh");

/// The registered environments, by name.
fn guests(cx: &App) -> Vec<&(String, Models)> {
    let mut guests: Vec<_> = cx
        .try_global::<crate::Targets>()
        .into_iter()
        .flat_map(|t| t.0.iter())
        .filter(|(_, m)| matches!(m.host.binding().target, crate::identity::Target::Docker(_)))
        .collect();
    guests.sort_by(|(a, _), (b, _)| a.cmp(b));
    guests
}

impl LibraryPanel {
    pub(super) fn placement(&self, o: &Overview, busy: bool, compact: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let place = self.placement_place();
        let folder = self.placement_folder(o, &place);
        let page = Placement { overview: o, place, folder, busy, compact, palette: p, cx };
        let body = div()
            .flex()
            .flex_col()
            .gap(u(8.))
            .p(u(4.))
            .when_some(folder, |d, f| d.child(self.folder_scope(f, &page)))
            .when(page.runs_in().is_none(), |d| d.child(ui::note(p, "Account reach applies in the places each file runs.")))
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
            .when(folder.is_none() && !page.place.guest(), |d| d.child(self.account_files_card(&page)))
            .when(folder.is_none() && !page.place.guest(), |d| {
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
            .when_some(page.place.guest().then(|| page.place.library.read(cx).error.as_deref()).flatten(), |d, error| {
                d.child(ui::note(p, ui::text::visible(error)))
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(u(8.))
                    .child(self.scope_list(&page))
                    .child(ui::scroll("lib-placement", p, div().flex_1().min_w_0().h_full().child(body)).tracked(&self.placement_scroll)),
            )
            .child(self.preview(&page))
    }

    fn placement_folder<'a>(&self, o: &'a Overview, place: &PlacementPlace) -> Option<&'a Folder> {
        if self.placement_guest.is_some() && !place.guest() {
            return None;
        }
        let path = self.folder.as_ref()?;
        o.folders.iter().find(|f| &f.path == path)
    }

    fn picker(
        &self,
        id: &str,
        face: String,
        items: Vec<DropItem>,
        width: f32,
        page: &Placement<'_>,
        rows: &[(Option<SharedString>, usize)],
    ) -> Stateful<Div> {
        let key = id.to_owned();
        let caption = items
            .iter()
            .position(|item| item.chosen)
            .and_then(|i| rows.get(i).and_then(|(tip, _)| tip.clone()))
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
        .render_tipped(page.palette, self.tips, rows)
        .focusable()
        .tab_stop(true)
        .focus(|style| style.bg(page.palette.raise))
        .tip(self.tips, page.palette, vec![caption])
    }

    fn where_picker(&self, id: &str, page: &Placement<'_>) -> Stateful<Div> {
        let cx = page.cx;
        let mut entries = vec![(
            DropItem {
                label: "Everywhere".into(),
                chosen: page.folder.is_none(),
                enabled: true,
                group: None,
                pick: self.act(cx, |v, _, cx| v.select_native_folder(None, cx)),
            },
            (None, 0),
        )];
        let guests = guests(cx);
        let native_group = (!guests.is_empty()).then(|| SharedString::from("This PC"));
        let native = self.native_place();
        entries.extend(self.place_items(&native, native_group, page));
        for (name, models) in guests {
            use crate::dto::LinkState;
            let group = Some(name.clone().into());
            let state = models.core.read(cx).link().state;
            let place = self.guest_place(&models.host.binding().target);
            if let Some(place) = place.filter(|p| {
                state == LinkState::Up && p.library.read(cx).overview.is_some() && p.library.read(cx).folder_load_error.is_none()
            }) {
                entries.extend(self.place_items(place, group, page));
                continue;
            }
            let error = place.and_then(|p| p.library.read(cx).folder_load_error.as_deref());
            let old = error.is_some_and(|e| e == "the core has no command library_folder_overview");
            let retry = place.filter(|p| state == LinkState::Up && error.is_some() && !old && !p.library.read(cx).busy()).cloned();
            let reason = match state {
                LinkState::Starting => "Connecting…".into(),
                LinkState::Stopped => "Stopped".into(),
                LinkState::Mismatch => "Refresh for folder placement".into(),
                LinkState::Up if place.is_some_and(|p| p.library.read(cx).busy()) => "Reading folders…".into(),
                LinkState::Up if old => "Refresh for folder placement".into(),
                LinkState::Up if error.is_some() => format!("Retry · {}", ui::text::visible(error.unwrap_or_default())),
                _ => "Unavailable".into(),
            };
            entries.push((
                DropItem {
                    label: reason.clone().into(),
                    chosen: false,
                    enabled: retry.is_some(),
                    group,
                    pick: self.act(cx, move |v, _, cx| {
                        if let Some(place) = &retry
                            && v.guest_place(place.scope.target()).is_some_and(|p| p.scope.same(&place.scope))
                        {
                            place.library.update(cx, |l, cx| l.load_folders(cx).detach());
                        }
                    }),
                },
                (Some(reason.into()), 0),
            ));
        }
        let paths = page.place.scope.session_paths();
        let face = page.folder.map_or_else(|| "Everywhere".into(), |f| paths.display(&f.path).into_owned());
        let (items, rows): (Vec<_>, Vec<_>) = entries.into_iter().unzip();
        self.picker(id, face, items, 190., page, &rows)
    }

    fn place_items(
        &self,
        place: &PlacementPlace,
        group: Option<SharedString>,
        page: &Placement<'_>,
    ) -> Vec<(DropItem, (Option<SharedString>, usize))> {
        let cx = page.cx;
        let paths = place.scope.session_paths();
        let library = place.library.read(cx);
        let mut items: Vec<_> = library
            .overview
            .iter()
            .flat_map(|o| folder_order(&o.folders))
            .map(|f| {
                let path = f.path.clone();
                let display = paths.display(&f.path);
                let label = f
                    .parents
                    .first()
                    .and_then(|parent| display.strip_prefix(&*paths.display(parent)).map(|s| s.trim_start_matches(|c| paths.separator(c))))
                    .unwrap_or(&display);
                let chosen = page.place.scope.same(&place.scope) && page.folder.is_some_and(|picked| picked.path == path);
                let place = place.clone();
                (
                    DropItem {
                        label: label.to_owned().into(),
                        chosen,
                        enabled: true,
                        group: group.clone(),
                        pick: self.act(cx, move |v, _, cx| v.select_placement(place.clone(), Some(path.clone()), cx)),
                    },
                    (Some(paths.full_display(&f.path).into_owned().into()), f.parents.len()),
                )
            })
            .collect();
        let place = place.clone();
        items.push((
            DropItem {
                label: "Add folder…".into(),
                chosen: false,
                enabled: !library.busy(),
                group,
                pick: self.act(cx, move |v, w, cx| {
                    v.close_menu(cx);
                    if place.guest() {
                        v.browse_guest_folder(place.clone(), w, cx);
                    } else if v.on_scope(&place.scope) {
                        v.add_folder(w, cx);
                    }
                }),
            },
            (None, 0),
        ));
        items
    }

    fn folder_scope(&self, folder: &Folder, page: &Placement<'_>) -> Div {
        let p = page.palette;
        if folder.ignored {
            return ui::note(p, "Folder rules are ignored because the path no longer resolves inside ~/projects.");
        }
        let summary = folder_summary_text(folder);
        let summary = if page.place.guest() { ui::text::visible(&summary) } else { summary };
        let paths = page.place.scope.session_paths();
        let overrides = folder_overrides(folder, &page.overview.folders);
        let section = div()
            .flex()
            .flex_col()
            .gap(u(6.))
            .child(ui::note(p, summary))
            .child(ui::note(
                p,
                if overrides.is_empty() {
                    "An inner folder's own skill setting takes priority.".into()
                } else {
                    let names =
                        overrides.iter().map(|path| paths.full_display(paths.leaf(path)).into_owned()).collect::<Vec<_>>().join(", ");
                    format!("Inner folders decide for the skills they set: {names}")
                },
            ))
            .when(!folder_can_seed(folder), |d| {
                d.child(ui::note(p, "Set for this folder is available after its parent scopes are checked."))
            });
        let Some(parent) = &folder.scope_parent else { return section };
        let conflicts: std::collections::BTreeSet<_> = page
            .overview
            .folders
            .iter()
            .find(|f| paths.same(&f.path, parent))
            .into_iter()
            .flat_map(|f| folder.skills.keys().filter(|name| f.skills.contains_key(*name)).map(String::as_str))
            .chain(folder.scope_conflicts.iter().map(String::as_str))
            .collect();
        let path = folder.path.clone();
        let place = page.place.clone();
        let label = format!("Use for all of {}", paths.full_display(paths.leaf(parent)));
        section
            .when(conflicts.len() < folder.skills.len() || folder.skills.is_empty(), |d| {
                d.child(
                    div().flex().child(
                        ui::Button::new("lib-folder-widen", div().max_w(u(220.)).truncate().child(label.clone()))
                            .enabled(!page.busy)
                            .on_click_rc(self.act(page.cx, move |v, _, cx| v.widen_folder(place.clone(), &path, cx)))
                            .render(p)
                            .tip(self.tips, p, vec![label.into()])
                            .when(!page.busy, |d| d.focusable().tab_stop(true).focus(|style| style.bg(p.raise))),
                    ),
                )
            })
            .when(!conflicts.is_empty(), |d| {
                let conflicts = conflicts.into_iter().collect::<Vec<_>>().join(", ");
                let conflicts = if page.place.guest() { ui::text::visible(&conflicts) } else { conflicts };
                d.child(ui::note(p, format!("These conflicting settings stay here: {conflicts}")))
            })
    }

    fn widen_folder(&mut self, place: PlacementPlace, path: &str, cx: &mut Context<Self>) {
        if !self.on_placement(&place) {
            return;
        }
        let task = place.library.update(cx, |l, cx| l.widen_folder(path, cx));
        let path = path.to_owned();
        cx.spawn(async move |this, cx| {
            let Ok(reply) = task.await else { return };
            let _ = this.update(cx, |v, cx| {
                if !v.on_placement(&place) {
                    return;
                }
                if let Some(error) = reply.layout_error {
                    place.library.update(cx, |l, cx| {
                        l.error = Some(format!("Folder layout failed: {error}"));
                        cx.notify();
                    });
                }
                if v.folder.as_ref() == Some(&path) {
                    v.folder = Some(reply.selected_path);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn where_bar(&self, page: &Placement<'_>) -> Div {
        let (p, cx) = (page.palette, page.cx);
        let name = page.place.guest().then(|| crate::target_name(page.place.scope.target(), cx)).flatten();
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(u(6.))
            .child(div().text_color(p.text_dim).child("Where"))
            .child(self.where_picker("lib-where", page))
            .children(
                name.map(|name| self.short_text("lib-placement-target", name.to_owned(), Some(p.text_dim), p).flex_none().max_w(u(130.))),
            )
            .when_some(page.folder, |d, f| {
                let path = f.path.clone();
                let place = page.place.clone();
                d.when(!f.found, |d| {
                    d.child(ui::badge(p, Some(p.attention), if f.checked == Some(false) { "Folder unchecked" } else { "Folder missing" }))
                })
                .child(
                    ui::button(
                        "lib-folder-remove",
                        p,
                        "Remove folder",
                        !page.busy,
                        self.act(cx, move |v, _, cx| {
                            if !v.on_placement(&place) {
                                return;
                            }
                            let task = place.library.update(cx, |l, cx| l.set_folder(&path, false, cx));
                            let place = place.clone();
                            let path = path.clone();
                            cx.spawn(async move |this, cx| {
                                if task.await {
                                    let _ = this.update(cx, |v, cx| {
                                        if v.on_placement(&place) && v.folder.as_ref() == Some(&path) {
                                            v.select_native_folder(None, cx);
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

    fn scope_list(&self, page: &Placement<'_>) -> Div {
        let (o, p, cx, folder) = (page.overview, page.palette, page.cx, page.folder);
        let place = page.runs_in();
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
                let summary = scope_summary(o, folder, &scope, place);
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
        let tied = competing(o, &self.scope);
        let from = |found: Option<(Scope, AccountFile)>| match found {
            Some((scope, file)) => format!("{} from {}", file.label(), scope.label()),
            None => "no account file".into(),
        };
        let inherited_label = match self.scope.parent() {
            Some(parent) => format!("Inherit · {}", files_in_words(o, &parent, from)),
            None => "Inherit · no account file".into(),
        };
        // A choice for one place leaves the other to the wider scopes.
        let left = RunPlace::ALL.into_iter().find(|place| !own.is_empty() && !own.iter().any(|file| file.runs_on(o).takes(*place)));
        let left = left.map(|place| {
            let label = place.label();
            let found = self.scope.parent().and_then(|parent| file_from(o, &parent, place));
            format!("{label}: {}", from(found))
        });
        let mut card =
            ui::card(p).gap(u(3.)).child(div().font_weight(FontWeight::BOLD).child("Account instructions file")).child(ui::note(
                p,
                "One file per account: CLAUDE.md for Claude Code or AGENTS.md for Codex. None leaves the account's own file alone.",
            ));
        if tied {
            card = card.child(ui::alert(p, Tone::Attention, tie(&self.scope, &own)));
        }
        if self.scope != Scope::All && !tied {
            let chosen = own.clone();
            let scope = self.scope.clone();
            card = card.child(
                ui::radio(
                    "lib-instructions-inherit",
                    p,
                    inherited_label.clone(),
                    own.is_empty(),
                    !page.busy && !own.is_empty(),
                    self.act(cx, move |v, _, cx| {
                        v.library.update(cx, |l, cx| l.inherit_account_files(chosen.clone(), scope.clone(), cx));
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
        let card = card.children(choices.enumerate().map(|(i, file)| {
            let scope = self.scope.clone();
            // One for each place where they differ.
            let on = !tied && own.contains(&file);
            let label = choice_label(o, &self.scope, &file);
            // Chosen again, one for both places takes back the other.
            let left = used_in(o, &self.scope, &file);
            let mut tip: Vec<SharedString> = vec![label.clone().into()];
            if let Some((place, other)) = &left {
                let taken = if *place == RunPlace::ThisPc { "environments" } else { "This PC" };
                tip.push(format!("{} has {taken}. Select {} again to use it in both places.", other.label(), file.label()).into());
            }
            let held = on && left.is_none();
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
                    if !held {
                        v.library.update(cx, |l, cx| l.choose_account_file(&file, &scope, true, cx)).detach();
                    }
                }),
            )
            .flex_1()
            .min_w_0()
            .when(!page.busy, |d| d.focusable().tab_stop(true).focus(|style| style.bg(p.raise)))
            .tip(self.tips, p, tip);
            div().flex().gap(u(5.)).items_center().child(radio).children(edit)
        }));
        card.children(left.map(|left| self.short_text("lib-instructions-left", left, Some(p.text_dim), p).flex_none()))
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
                    .when(!page.place.guest(), |d| {
                        d.child(
                            ui::button(
                                &format!("lib-place-new-{kind}"),
                                p,
                                format!("New {kind}…"),
                                can_create,
                                self.act(page.cx, move |v, w, cx| v.start_creation(skill, true, w, cx)),
                            )
                            .when(can_create, |d| d.focusable().tab_stop(true).focus(|style| style.bg(p.raise))),
                        )
                    }),
            )
            .child(ui::note(
                p,
                if skill {
                    if page.place.guest() {
                        "Skills follow the environment's accounts and project folder."
                    } else {
                        "Skills follow the account and project folder. Role chips open the file's session roles."
                    }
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
        if let Some(forbidden) = forbidden(placed.runs_on, page.runs_in()) {
            let file = select_entry(&entry);
            return div()
                .flex()
                .items_center()
                .gap(u(5.))
                // Where the other rows have their box.
                .child(div().flex_none().w(u(14.)))
                .child(
                    self.short_text(format!("lib-name-{key}"), name.to_owned(), None, p)
                        .flex_none()
                        .max_w(relative(0.32))
                        .font_weight(FontWeight::BOLD),
                )
                .child(self.short_text(format!("lib-reach-summary-{key}"), forbidden, Some(p.text_dim), p))
                .child(
                    ui::Button::new(format!("lib-entry-runs-on-{key}"), "Runs on")
                        .small()
                        .flat()
                        .on_click_rc(self.act(cx, move |v, w, cx| v.guard(Next::RunsOn(file.clone()), w, cx)))
                        .render(p)
                        .focusable()
                        .tab_stop(true)
                        .focus(|style| style.bg(p.raise)),
                );
        }
        let own_folder_reach = page.folder.filter(|f| !f.ignored).and_then(|folder| folder.skills.get(name));
        let decides = setting_folder(o, page.folder, name);
        let reach = decides.map_or(placed.reach, |folder| folder.skills[name].as_slice());
        let ticks = decides.map(|_| folder_ticks(reach, o));
        let reach = ticks.as_deref().unwrap_or(reach);
        let own = reach_at(reach, &self.scope);
        let from = reach_from(reach, &self.scope);
        let inherited_tick = from.as_ref().is_some_and(|(source, on)| *on && source != &self.scope);
        let enabled = !page.busy && if page.folder.is_none() { !page.place.guest() } else { own_folder_reach.is_some() && !inherited_tick };
        let path = page.folder.map(|f| f.path.clone());
        let summary = match (page.folder, decides, &from) {
            (Some(current), Some(source), _) if current.path != source.path => {
                let paths = page.place.scope.session_paths();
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
        let summary = if page.runs_in().is_none() { placed.runs_on.qualify(summary) } else { summary };
        let on = from.as_ref().is_some_and(|(_, on)| *on);
        let next = if on && self.scope == Scope::All { None } else { Some(!on) };
        let scope = self.scope.clone();
        let next_reach = change_reach(reach, &scope, if path.is_some() { (!on).then_some(true) } else { next });
        let toggle = self.reach_action(&entry, path.clone(), Some(next_reach), page);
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
            .when(!page.place.guest(), |d| d.child(link))
            .when(page.place.guest() && !placed.audience.every(), |d| d.child(ui::badge(p, Some(p.info), roles)));
        if path.is_none() {
            line = line.child(self.short_text(format!("lib-reach-summary-{key}"), summary.clone(), Some(p.text_dim), p));
        }
        if path.is_none() && own.is_some() && enabled && (self.scope != Scope::All || !on) {
            let action = self.reach_action(&entry, path.clone(), Some(change_reach(reach, &scope, None)), page);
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
                        pick: self.reach_action(&entry, path.clone(), Some(change_reach(reach, &s, (!excluded).then_some(false))), page),
                    }
                })
                .collect();
            line = line.child(self.picker(&format!("lib-except-{key}"), "Except…".into(), items, 92., page, &[]));
        }
        let mut row = div().flex().flex_col().gap(u(2.)).child(line);
        if let Some(folder) = page.folder {
            let setting = own_folder_reach.is_some();
            let editable = !page.busy && !folder.ignored && (setting || folder_can_seed(folder));
            let label = if setting { "Use inherited reach".to_owned() } else { "Set for this folder".to_owned() };
            let source = from
                .filter(|(scope, on)| *on && (!setting || scope != &self.scope) && (!page.place.guest() || decides.is_some()))
                .map(|(scope, _)| {
                    let path = decides.map(|f| f.path.clone());
                    let place = page.place.clone();
                    ui::Button::new(format!("lib-folder-inherited-{key}"), "Show source")
                        .small()
                        .flat()
                        .on_click_rc(self.act(cx, move |v, _, cx| {
                            if v.on_placement(&place) {
                                v.select_placement(place.clone(), path.clone(), cx);
                                v.pick_scope(scope.clone(), cx);
                            }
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
                            editable,
                            if !setting && page.place.guest() {
                                let place = page.place.clone();
                                let path = folder.path.clone();
                                let skill = name.to_owned();
                                self.act(cx, move |v, _, cx| v.seed_guest_reach(place.clone(), path.clone(), skill.clone(), cx))
                            } else {
                                self.reach_action(&entry, Some(folder.path.clone()), (!setting).then(|| positive_accounts(reach, o)), page)
                            },
                        )
                        .when(editable, |d| d.focusable().tab_stop(true).focus(|style| style.bg(p.raise))),
                    ),
            );
        }
        row.when_some(placed.problem, |d, issue| {
            d.child(self.short_text(format!("lib-entry-problem-{key}"), issue.to_owned(), Some(p.attention), p).flex_none())
        })
    }

    fn reach_action(&self, entry: &Entry, folder: Option<String>, reach: Option<Vec<String>>, page: &Placement<'_>) -> OnClick {
        let entry = entry.clone();
        let place = page.place.clone();
        self.act(page.cx, move |v, _, cx| {
            if !v.on_placement(&place) {
                return;
            }
            v.close_menu(cx);
            place.library.update(cx, |l, cx| {
                if l.busy() {
                    return;
                }
                if let Some(path) = &folder {
                    l.set_folder_skill(path, entry.name(), reach.clone(), cx).detach();
                } else if !place.guest() {
                    l.set_reach(&entry, reach.clone().unwrap_or_default(), cx).detach();
                }
            });
        })
    }

    fn seed_guest_reach(&mut self, place: PlacementPlace, path: String, skill: String, cx: &mut Context<Self>) {
        if !self.on_placement(&place) || place.library.read(cx).busy() {
            return;
        }
        let read = place.library.update(cx, |l, cx| l.load_folders(cx));
        cx.spawn(async move |this, cx| {
            if read.await {
                let _ = this.update(cx, |v, cx| {
                    if !v.on_placement(&place) || v.folder.as_ref() != Some(&path) {
                        return;
                    }
                    place.library.update(cx, |l, cx| {
                        if let Some(reach) = l.overview.as_ref().and_then(|o| guest_seed(o, &path, &skill)) {
                            l.set_folder_skill(&path, &skill, Some(reach), cx).detach();
                        }
                    });
                });
            }
        })
        .detach();
    }
}

fn folder_can_seed(folder: &Folder) -> bool {
    !folder.ignored && folder.checked != Some(false) && folder.parents_checked != Some(false)
}

fn guest_seed(o: &Overview, path: &str, skill: &str) -> Option<Vec<String>> {
    let folder = o.folders.iter().find(|f| f.path == path)?;
    if !folder_can_seed(folder) || folder.skills.contains_key(skill) {
        return None;
    }
    let entry = o.skills.iter().find(|s| s.name == skill)?;
    let reach = setting_folder(o, Some(folder), skill).map_or(entry.accounts.as_slice(), |f| &f.skills[skill]);
    Some(positive_accounts(reach, o))
}

#[cfg(test)]
#[test]
fn an_unchecked_or_ignored_folder_cannot_seed_inherited_reach() {
    let mut json = crate::panels::demo::guest_folder_scope_overview();
    let folder = crate::panels::demo::GUEST_REPO;
    json["folders"][0]["skills"] = serde_json::json!({});
    let seed = |json| guest_seed(&serde_json::from_value(json).unwrap(), folder, "review");
    assert!(seed(json.clone()).is_some());
    json["folders"][0]["parentsChecked"] = serde_json::json!(false);
    assert!(seed(json.clone()).is_none());
    json["folders"][0]["parentsChecked"] = serde_json::json!(true);
    json["folders"][0]["ignored"] = serde_json::json!(true);
    assert!(seed(json).is_none());
}

fn scope_summary(o: &Overview, folder: Option<&Folder>, scope: &Scope, place: Option<RunPlace>) -> String {
    let local = |entry: &Placed<'_>| {
        if forbidden(entry.runs_on, place).is_some() {
            return None;
        }
        let reach = folder
            .and_then(|folder| folder.skills.get(entry.entry.name()))
            .map_or_else(|| if folder.is_none() { entry.reach } else { &[] }, Vec::as_slice);
        reach_at(reach, scope)
    };
    let mut parts = Vec::new();
    if folder.is_none() {
        let files = account_files(o, scope);
        // Of several that compete, the first; else one for each place.
        let shown = if competing(o, scope) { 1 } else { files.len() };
        parts.extend(files.iter().take(shown).map(|file| choice_label(o, scope, file)));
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
        // A folder fixes the place; Everywhere, it is chosen here.
        let fixed = page.runs_in().is_some();
        let target = if fixed { None } else { self.preview_target.as_ref() };
        let models = target.and_then(|target| crate::target_models(target, cx));
        let seen = models.as_ref().map(|models| self.guest_standing(models, cx));
        let guest = target.and_then(|target| self.guest_place(target)).filter(|_| seen == Some(None));
        let placed = guest.and_then(|place| Some((place, place.library.read(cx).overview.clone()?.placed_by(o))));
        let unavailable = target.filter(|_| placed.is_none()).map(|target| {
            let name = crate::target_name(target, cx).unwrap_or("The environment");
            let (_, why) = seen.flatten().unwrap_or(UNREAD);
            format!("{name} {why}. Session preview is unavailable.")
        });
        let other = placed.as_ref().map(|(place, overview)| Placement { overview, place: (*place).clone(), folder: None, ..*page });
        let (page, everywhere) = (other.as_ref().unwrap_or(page), page);
        let o = page.overview;
        let account = self
            .preview_account
            .as_ref()
            .filter(|a| o.accounts.contains(a))
            .or_else(|| o.accounts.first())
            .filter(|_| unavailable.is_none());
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
            .child(if fixed {
                let name = page.place.guest().then(|| crate::target_name(page.place.scope.target(), cx)).flatten();
                let name = name.unwrap_or(RunPlace::ThisPc.label()).to_owned();
                ui::badge(p, None, name).debug_selector(|| "lib-preview-place-fixed".into()).into_any_element()
            } else {
                self.preview_place_picker(everywhere).into_any_element()
            })
            .child(self.picker("lib-preview-role", self.preview_role.label().into(), role_items, 88., page, &[]))
            .when_some(account, |d, a| d.child(self.picker("lib-preview-account", a.key(), account_items, 145., page, &[])))
            .children(toggle);
        let mut lines = div().flex().flex_col().gap(u(2.)).pb(u(3.));
        if let Some(unavailable) = unavailable {
            lines = lines.child(ui::note(p, unavailable).debug_selector(|| "lib-preview-unavailable".into()));
        } else if let Some(account) = account {
            let runs_in = page.runs_in().unwrap_or(RunPlace::ThisPc);
            let scope = Scope::Account(account.clone());
            let key = account.key();
            let note = if o.source_problem.is_some() || o.removal_confirmation.is_some() {
                Some("Layout is paused. Existing copies may differ from this preview.")
            } else if page.folder.is_some_and(|f| f.ignored) {
                Some("This folder's rules are ignored. The preview shows shared placement.")
            } else if page.folder.is_some_and(|f| f.checked == Some(false) || f.parents_checked == Some(false)) {
                Some("The folder could not be checked. This preview shows its saved placements.")
            } else if page.folder.is_some_and(|f| !f.found) {
                Some("The selected folder is missing. This preview shows its saved placements.")
            } else {
                None
            };
            lines = lines.children(note.map(|note| ui::note(p, note)));
            let picked = file_from(o, &scope, runs_in);
            let effective = o.instructions_for.get(&key);
            let (origin, summary) = match picked {
                Some((source, AccountFile::File(name))) if effective == Some(&name) => {
                    let result = account_file_delivery(o, account, &name, &source);
                    (source, result)
                }
                Some((source, AccountFile::None)) if effective.is_none() => (source.clone(), format!("None · from {}", source.label())),
                Some((source, choice)) => {
                    let actual = effective.map_or("none", String::as_str);
                    let gone = if choice.missing(o) { ", which is missing from the library" } else { "" };
                    (source.clone(), format!("{actual} · {} sets {}{gone}", source.label(), choice.label()))
                }
                None => (Scope::All, "No account file is placed here".into()),
            };
            let filename = match account.provider {
                crate::panels::Provider::Claude => "CLAUDE.md",
                crate::panels::Provider::Codex => "AGENTS.md",
            };
            lines = lines.child(self.preview_line("account-file", filename.into(), summary, Some((origin, None)), page));
            // A choice that would reach the account, were it to run here.
            for file in o.instructions.iter().filter(|i| !i.per_session && !i.runs_on.takes(runs_in)) {
                if reach_from(&file.accounts, &scope).is_some_and(|(_, on)| on) {
                    let id = format!("account-{}", file.name);
                    lines = lines.child(self.left_out(&id, &file.name, file.runs_on, Sel::Instructions(file.name.clone()), "File", page));
                }
            }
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
            for text in shown_system(o).filter(|text| text.runs_on() != RunsOn::Both) {
                lines = lines.child(ui::fade(p).my(u(1.)));
                let sel = Sel::System(text.name.clone());
                lines = lines.child(if text.runs_on().takes(runs_in) {
                    let whose = if text.state == "library" { "yours" } else { "Luna's own" };
                    self.preview_line(&text.name, text.name.clone(), format!("Gets · {whose}"), None, page).child(self.file_link(
                        &text.name,
                        sel,
                        "System text",
                        page,
                    ))
                } else {
                    self.left_out(&text.name, &text.name, text.runs_on(), sel, "System text", page)
                });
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

    /// Why an environment can show no preview, if it cannot: a word for its
    /// row in the list, and what completes its name in a sentence.
    fn guest_standing(&self, models: &Models, cx: &App) -> Option<(&'static str, &'static str)> {
        use crate::dto::LinkState;
        let library = self.guest_place(&models.host.binding().target).map(|place| place.library.read(cx));
        match models.core.read(cx).link().state {
            LinkState::Up => match library {
                Some(l) if l.folder_load_error.as_deref() == Some("the core has no command library_folder_overview") => Some(OUTDATED),
                Some(l) if l.folder_load_error.is_some() => Some(("Unavailable", "did not answer")),
                Some(l) if l.overview.is_some() => None,
                _ => Some(UNREAD),
            },
            LinkState::Starting => Some(("Connecting…", "is connecting")),
            LinkState::Stopped => Some(("Stopped", "is stopped")),
            LinkState::Mismatch => Some(OUTDATED),
            LinkState::Down | LinkState::Elevated => Some(("Unavailable", "is not connected")),
        }
    }

    fn preview_place_picker(&self, page: &Placement<'_>) -> Stateful<Div> {
        let cx = page.cx;
        let mut items = vec![DropItem {
            label: RunPlace::ThisPc.label().into(),
            chosen: self.preview_target.is_none(),
            enabled: true,
            group: None,
            pick: self.act(cx, |v, _, cx| v.preview_at(None, cx)),
        }];
        items.extend(guests(cx).into_iter().map(|(name, models)| {
            let target = models.host.binding().target;
            let label = match self.guest_standing(models, cx) {
                Some((word, _)) => format!("{name} · {word}"),
                None => name.clone(),
            };
            DropItem {
                label: label.into(),
                chosen: self.preview_target.as_ref() == Some(&target),
                enabled: true,
                group: None,
                pick: self.act(cx, move |v, _, cx| v.preview_at(Some(target.clone()), cx)),
            }
        }));
        let face = items.iter().find(|item| item.chosen).map_or_else(String::new, |item| item.label.to_string());
        self.picker("lib-preview-place", face, items, 175., page, &[])
    }

    fn file_link(&self, id: &str, sel: Sel, label: &'static str, page: &Placement<'_>) -> Stateful<Div> {
        ui::Button::new(format!("lib-preview-source-{id}"), label)
            .small()
            .flat()
            .on_click_rc(self.act(page.cx, move |v, w, cx| v.select(sel.clone(), w, cx)))
            .render(page.palette)
            .focusable()
            .tab_stop(true)
            .focus(|style| style.bg(page.palette.raise))
    }

    /// A row of what does not run where the preview looks, whatever its
    /// reach and roles.
    fn left_out(&self, id: &str, name: &str, runs_on: RunsOn, sel: Sel, link: &'static str, page: &Placement<'_>) -> Div {
        self.preview_line(id, name.to_owned(), runs_on.qualify("Left out"), None, page).child(self.file_link(id, sel, link, page))
    }

    fn preview_row(&self, placed: Placed<'_>, account: &AccountRef, scope: &Scope, page: &Placement<'_>) -> Div {
        if !placed.runs_on.takes(page.runs_in().unwrap_or(RunPlace::ThisPc)) {
            let sel = select_entry(&placed.entry);
            return self.left_out(&entry_id(&placed.entry), placed.entry.name(), placed.runs_on, sel, "File", page);
        }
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
            let paths = page.place.scope.session_paths();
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
            let link = self.file_link(&id, select_entry(&placed.entry), "File", page);
            return self.preview_line(&id, placed.entry.name().to_owned(), message, None, page).child(link);
        }
        let target = (origin.unwrap_or_else(|| scope.clone()), folder.map(|f| f.path.clone()));
        self.preview_line(&id, placed.entry.name().to_owned(), message, Some(target), page)
    }

    fn preview_line(&self, id: &str, name: String, message: String, target: Option<(Scope, Option<String>)>, page: &Placement<'_>) -> Div {
        let p = page.palette;
        let place = page.place.clone();
        div()
            .flex()
            .items_center()
            .gap(u(7.))
            .child(self.short_text(format!("lib-preview-name-{id}"), name, None, p).flex_none().w(relative(0.27)))
            .child(self.short_text(format!("lib-preview-result-{id}"), message, Some(p.text_dim), p))
            .children(target.filter(|(_, folder)| !page.place.guest() || folder.is_some()).map(|(scope, folder)| {
                ui::Button::new(format!("lib-preview-source-{id}"), "Show scope")
                    .small()
                    .flat()
                    .on_click_rc(self.act(page.cx, move |v, _, cx| {
                        if v.on_placement(&place) {
                            v.select_placement(place.clone(), folder.clone(), cx);
                            v.pick_scope(scope.clone(), cx);
                        }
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
        let place = self.placement_place();
        let folder = self.placement_folder(o, &place);
        let runs_in = runs_in(&place, folder);
        let paths = place.scope.session_paths();
        let scopes = Scope::all(o);
        // A row for each place once some account file runs in one alone.
        let split = o.instructions.iter().any(|i| !i.per_session && i.runs_on != RunsOn::Both);
        let files = if split { RunPlace::ALL.map(Some).to_vec() } else { vec![None] };
        let columns: Vec<_> = files
            .into_iter()
            .filter(|_| folder.is_none())
            .map(MapColumn::Instructions)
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
                    folder.map_or_else(
                        || "Everywhere".to_owned(),
                        |f| {
                            let label = paths.display(&f.path);
                            if place.guest() {
                                crate::target_text(place.scope.target(), label.into_owned(), cx)
                            } else {
                                label.into_owned()
                            }
                        },
                    ),
                    folder.map_or_else(|| "Everywhere".into(), |f| paths.full_display(&f.path).into_owned().into()),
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
                            div()
                                .flex()
                                .flex_col()
                                .flex_none()
                                .w(u(142.))
                                .child(
                                    self.short_text(format!("lib-map-{group}-{row}"), entry.name().to_owned(), Some(p.text_dim), p)
                                        .flex_none(),
                                )
                                .children(
                                    entry
                                        .place()
                                        .filter(|_| folder.is_none())
                                        .map(|place| div().truncate().text_size(u(11.)).text_color(p.text_dim).child(place)),
                                ),
                        )
                        .children(scopes.iter().enumerate().map(|(n, scope)| {
                            let (label, own) = entry.standing(scope, o, folder, runs_in);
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

    /// The place comes before any reach, a folder's own setting included, and
    /// Everywhere names it beside the reach that is saved.
    #[test]
    fn a_place_an_entry_does_not_run_in_comes_before_its_reach() {
        let folder = Folder { path: "inner".into(), skills: [("deploy".into(), vec!["all".into()])].into(), ..Default::default() };
        let o = Overview {
            skills: vec![
                crate::library::Skill {
                    name: "deploy".into(),
                    accounts: vec!["all".into()],
                    runs_on: RunsOn::Environments,
                    ..Default::default()
                },
                crate::library::Skill { name: "review".into(), accounts: vec!["all".into()], ..Default::default() },
            ],
            instructions: vec![
                crate::library::Instructions {
                    name: "env".into(),
                    accounts: vec!["all".into()],
                    runs_on: RunsOn::Environments,
                    ..Default::default()
                },
                crate::library::Instructions {
                    name: "pc".into(),
                    accounts: vec!["all".into()],
                    runs_on: RunsOn::ThisPc,
                    ..Default::default()
                },
            ],
            folders: vec![folder],
            ..Default::default()
        };
        let folder = o.folders.first();
        let deploy = MapColumn::Entry(skills(&o).next().unwrap());
        let standing = |folder, place| deploy.standing(&Scope::All, &o, folder, place).0;
        assert_eq!(standing(folder, Some(RunPlace::ThisPc)), "Doesn't run here · Environments only");
        assert_eq!(standing(folder, Some(RunPlace::Environments)), "Set here");
        assert_eq!((standing(None, None).as_str(), deploy.place()), ("Set here", Some("Environments only")));
        let files = |place| MapColumn::Instructions(Some(place)).standing(&Scope::All, &o, None, None).0;
        assert_eq!(RunPlace::ALL.map(files), ["pc", "env"]);
        assert!(instruction_ties(&o).is_empty());

        assert_eq!(scope_summary(&o, folder, &Scope::All, Some(RunPlace::ThisPc)), "Inherits");
        assert_eq!(scope_summary(&o, folder, &Scope::All, Some(RunPlace::Environments)), "Sets: 1 skills");
        assert_eq!(scope_summary(&o, None, &Scope::All, None), "Sets: env · Environments only · pc · This PC only · 2 skills");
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

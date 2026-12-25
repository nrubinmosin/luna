//! A new skill or instructions file, with who gets it chosen before it is
//! there; and an item's new name.

use super::super::change::{self, Click};
use super::super::gets::{Boxes as On, Tick, list};
use super::super::{Instructions, Skill};
use super::page::{Boxes, line, set};
use super::*;

#[derive(Clone)]
pub(super) struct Creation {
    skill: bool,
    audience: Audience,
    runs_on: RunsOn,
    /// The accounts' boxes that are on.
    on: On,
}

impl Creation {
    fn item(&self, name: &str) -> Item {
        let name = name.to_owned();
        match self.skill {
            true => Item::from(&Skill { name, audience: self.audience, runs_on: self.runs_on, ..Default::default() }),
            false => Item::from(&Instructions {
                name,
                audience: self.audience,
                runs_on: self.runs_on,
                per_session: !self.audience.every(),
                ..Default::default()
            }),
        }
    }

    /// The library as it would be with it there, before anyone gets it.
    fn there(&self, world: &World, name: &str) -> World {
        let mut world = world.clone();
        let item = self.item(name);
        let o = &mut world.pc;
        if self.skill {
            o.skills.push(Skill { name: item.name, audience: item.audience, runs_on: item.runs_on, ..Default::default() });
        } else {
            let per_session = !self.audience.every();
            let entry = Instructions { name: item.name, audience: item.audience, runs_on: item.runs_on, per_session, ..Default::default() };
            o.instructions.push(entry);
        }
        world
    }
}

impl LibraryPanel {
    pub(super) fn start_creation(&mut self, skill: bool, window: &mut Window, cx: &mut Context<Self>) {
        let field = if skill { &self.new_skill } else { &self.new_instructions };
        field.update(cx, |f, cx| {
            f.set_value("", window, cx);
            f.focus(window, cx);
        });
        // A skill is read only where it is wanted, so everyone may have it;
        // a file of instructions takes the place of another.
        let known = self.shown(cx).map(|s| s.world.keys(&RunPlace::ALL)).unwrap_or_default();
        let on = if skill { known.into_iter().collect() } else { On::new() };
        self.library.update(cx, |l, cx| {
            l.error = None;
            cx.notify();
        });
        self.menu = None;
        self.creation = Some(Creation { skill, audience: Audience::default(), runs_on: RunsOn::Both, on });
        cx.notify();
    }

    /// The name typed made an item, with what was chosen for it.
    pub(crate) fn create(&mut self, skill: bool, window: &mut Window, cx: &mut Context<Self>) {
        let library = self.library.read(cx);
        if library.busy() || library.overview.as_ref().is_some_and(|o| o.source_problem.is_some()) {
            return;
        }
        let field = if skill { self.new_skill.clone() } else { self.new_instructions.clone() };
        let name = field.read(cx).value().trim().to_string();
        if name.is_empty() {
            return;
        }
        let entry = if skill { Entry::Skill(name) } else { Entry::Instructions(name) };
        let setup = self.creation.clone().filter(|setup| setup.skill == skill);
        let scope = self.scope_host.clone();
        let library = self.library.clone();
        let task = self.library.update(cx, |l, cx| l.create(&entry, cx));
        cx.spawn_in(window, async move |this, cx| {
            if !task.await {
                return;
            }
            if let Some(setup) = setup {
                // Its places and sessions first: until then it is for all of
                // them. Where one is refused the item stays as it is, up,
                // with why over it.
                let mut done = true;
                if setup.runs_on != RunsOn::Both {
                    done = library.update(cx, |l, cx| l.set_runs_on(&entry, setup.runs_on, cx)).await;
                }
                if done && !setup.audience.every() {
                    done = library.update(cx, |l, cx| l.set_audience(&entry, setup.audience, cx)).await;
                }
                let writes = this.update(cx, |v, cx| {
                    v.stale();
                    let shown = v.shown(cx).filter(|_| done && v.on_scope(&scope))?;
                    let item = shown.world.item(&entry)?;
                    Some(change::give(&shown.world, &item, &setup.on))
                });
                if let Ok(Some(writes)) = writes {
                    library.update(cx, |l, cx| l.write(writes, cx)).await;
                }
            }
            let _ = this.update_in(cx, |v, window, cx| {
                if v.on_scope(&scope) {
                    field.update(cx, |f, cx| f.set_value("", window, cx));
                    v.creation = None;
                    v.editor_view = EditorView::Source;
                    v.select(Sel::of(&entry), window, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn creation_dialog(&self, setup: &Creation, shown: &Shown, p: &Palette, cx: &Context<Self>) -> Div {
        let busy = self.library.read(cx).busy();
        let skill = setup.skill;
        let field = if skill { &self.new_skill } else { &self.new_instructions };
        let name = field.read(cx).value().trim().to_owned();
        let item = setup.item(&name);
        let there = setup.there(&shown.world, &name);
        let writes = change::give(&there, &item, &setup.on);
        let after = change::after(&there, &writes);
        let item = after.item(&item.entry()).unwrap_or(item);
        let taken = change::replaced(&there, &item, &writes);
        let beside = change::beside(&there, &writes, &setup.on);
        let places: Vec<_> = item.places().collect();
        let keys = there.keys(&places);
        let known: Vec<_> = there.keys(&RunPlace::ALL);
        let on = &setup.on;
        let boxes = Boxes {
            id: "lib-create-acc".into(),
            keys,
            tick: Box::new(|key| if on.contains(key) { Tick::On } else { Tick::Off }),
            more: false,
            note: Box::new(|key| {
                let k = shown.world.known.iter().find(|k| k.key() == key && !k.pc)?;
                Some(format!("in {}", list(&k.envs.iter().map(|e| visible(e)).collect::<Vec<_>>())))
            }),
            enabled: !busy,
            click: Rc::new(move |v, click, _, cx| {
                let Some(setup) = v.creation.as_mut() else { return };
                match click {
                    Click::All => setup.on = known.iter().cloned().collect(),
                    Click::None => setup.on.clear(),
                    Click::One(key) => {
                        if !setup.on.remove(&key) {
                            setup.on.insert(key);
                        }
                    }
                }
                cx.notify();
            }),
        };
        let close = self.act(cx, |v, _, cx| {
            v.creation = None;
            cx.notify();
        });
        let card = ui::card(p)
            .child(set(
                p,
                "Accounts",
                true,
                div().flex().flex_col().child(line().children(self.quick(&boxes, p, cx))).child(self.boxes(&boxes, p, cx)),
            ))
            .child(set(
                p,
                "Sessions",
                false,
                self.role_boxes("lib-create-role", setup.audience, busy, p, cx, |v, next, cx| {
                    if let Some(setup) = v.creation.as_mut() {
                        setup.audience = next;
                        cx.notify();
                    }
                }),
            ))
            .child(set(
                p,
                "Places",
                false,
                self.place_boxes("lib-create-runs", setup.runs_on, busy, p, cx, |v, next, cx| {
                    if let Some(setup) = v.creation.as_mut() {
                        setup.runs_on = next;
                        cx.notify();
                    }
                }),
            ));
        let ready = !busy && !name.is_empty();
        let body =
            div()
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(u(8.))
                        .child(div().flex_none().w(u(80.)).font_weight(FontWeight::BOLD).child("Name"))
                        .child(ui::field(p, field, !busy).flex_1().selector(|| "lib-create-name".into())),
                )
                .child(self.said("lib-create-sentence", &after.sentence(&item), true, p))
                .child(card)
                .when(!taken.is_empty(), |d| {
                    let text = format!(
                        "It takes the place of {} for the accounts you ticked.",
                        list(&taken.iter().map(|n| visible(n)).collect::<Vec<_>>())
                    );
                    d.child(ui::marked(p, Tone::Attention, div().flex_1().min_w_0().child(text)).flex_none())
                })
                .when(!beside.is_empty(), |d| {
                    let text = format!("It also changes accounts you did not tick: {}.", beside.join("; "));
                    let text = div().flex_1().min_w_0().child(text);
                    d.child(ui::marked(p, Tone::Attention, text).flex_none().debug_selector(|| "lib-create-beside".into()))
                })
                .child(ui::note(p, "You write the text next.").flex_none())
                .children(self.library.read(cx).error.as_ref().map(|error| {
                    ui::alert(p, Tone::Trouble, incoming::wrap(error)).flex_none().debug_selector(|| "lib-create-error".into())
                }));
        let create = self.act(cx, move |v, w, cx| v.create(skill, w, cx));
        let foot = div().child(self.button("lib-create-cancel", p, "Cancel", !busy, close.clone())).child(self.primary(
            "lib-create",
            p,
            "Create",
            ready,
            create,
        ));
        self.dialog("lib-create-sheet", if skill { "New skill" } else { "New instructions" }, 640., body, foot, close, p)
    }

    pub(super) fn rename_dialog(&self, entry: &Entry, field: &Entity<InputState>, p: &Palette, cx: &Context<Self>) -> Div {
        let busy = self.library.read(cx).busy();
        let to = field.read(cx).value();
        let ready = !busy && !to.trim().is_empty() && to.trim() != entry.name();
        let close = self.act(cx, |v, _, cx| {
            v.renaming = None;
            cx.notify();
        });
        let note = "Everyone who gets it keeps it. In a chat, use the new name.";
        self.rename_box(entry.name(), field, note, None, ready, self.act(cx, |v, window, cx| v.commit_rename(window, cx)), close, p)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn rename_box(
        &self,
        name: &str,
        field: &Entity<InputState>,
        note: &'static str,
        error: Option<Div>,
        ready: bool,
        commit: OnClick,
        close: OnClick,
        p: &Palette,
    ) -> Div {
        let body = div()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(8.))
                    .child(div().flex_none().font_weight(FontWeight::BOLD).child("New name"))
                    .child(ui::field(p, field, true).flex_1()),
            )
            .child(ui::note(p, note).flex_none())
            .children(error);
        let foot = div().child(self.button("lib-rename-cancel", p, "Cancel", true, close.clone())).child(self.primary(
            "lib-rename-ok",
            p,
            "Rename",
            ready,
            commit,
        ));
        self.dialog("lib-rename-sheet", &format!("Rename {}", visible(name)), 480., body, foot, close, p)
    }
}

#[cfg(any(test, luna_test, feature = "shots"))]
impl LibraryPanel {
    /// The dialog for a new skill or instructions, `label` typed as its name.
    pub(crate) fn demo_creation(&mut self, skill: bool, label: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.start_creation(skill, window, cx);
        let field = if skill { self.new_skill.clone() } else { self.new_instructions.clone() };
        field.update(cx, |field, cx| field.set_value(label.to_owned(), window, cx));
    }
}

//! The page of what is picked: a sentence saying who gets it, the rows that
//! change that, and its text.

use super::super::change::{self, Click};
use super::super::editor::StatusKind;
use super::super::gets::{self, Tick, main_name, roles_text};
use super::super::{AudienceChange, SystemText};
use super::*;
use crate::panels::Provider;
use gpui_component::input::Editor;
use gpui_component::text::{FrontmatterPlugin, MarkdownExtensions, TextView};

const ONE_PLACE: &str = "Choose at least one place.";
const ONE_ROLE: &str = "Choose at least one kind of session.";
const NEW: &str = "Accounts you add to Luna later";

/// A row of a card: its name in a column of its own, a fade line over each
/// but the first.
pub(super) fn set(p: &Palette, label: &'static str, first: bool, content: impl IntoElement) -> Div {
    div().flex().flex_col().flex_none().when(!first, |d| d.child(ui::fade(p))).child(
        div()
            .flex()
            .gap(u(8.))
            .px(u(4.))
            .py(u(2.))
            .child(div().flex_none().w(u(80.)).pt(u(2.)).font_weight(FontWeight::BOLD).child(label))
            .child(div().flex_1().min_w_0().child(content)),
    )
}

/// Controls and words in a line, which wraps.
pub(super) fn line() -> Div {
    div().flex().flex_wrap().items_center().gap_x(u(12.)).gap_y(u(2.)).min_h(u(22.))
}

/// Accounts to tick: those of a kind of place, and each CLI's new ones.
pub(super) struct Boxes<'a> {
    pub id: String,
    pub keys: Vec<String>,
    pub tick: Box<dyn Fn(&str) -> Tick + 'a>,
    /// Tick all gives more than the boxes can show.
    pub more: bool,
    /// What else to say beside a box.
    pub note: Box<dyn Fn(&str) -> Option<String> + 'a>,
    pub enabled: bool,
    pub click: Rc<dyn Fn(&mut LibraryPanel, Click, &mut Window, &mut Context<LibraryPanel>)>,
}

impl LibraryPanel {
    /// Tick all and Clear all, the two that replace the whole choice.
    pub(super) fn quick(&self, boxes: &Boxes<'_>, p: &Palette, cx: &Context<Self>) -> [Stateful<Div>; 2] {
        let on = |tick: fn(Tick) -> bool| boxes.keys.iter().all(|k| tick((boxes.tick)(k)));
        let link = |name: &str, label: &'static str, click: Click, enabled| {
            let run = boxes.click.clone();
            let act = self.act(cx, move |v, window, cx| run(v, click.clone(), window, cx));
            self.link(format!("{}-{name}", boxes.id), p, label, enabled && boxes.enabled, act)
        };
        [
            link("all", "Tick all", Click::All, boxes.more || !on(|t| t != Tick::Off)),
            link("none", "Clear all", Click::None, !on(|t| t == Tick::Off)),
        ]
    }

    /// A line of boxes for each CLI.
    pub(super) fn boxes(&self, boxes: &Boxes<'_>, p: &Palette, cx: &Context<Self>) -> Div {
        let lines = Provider::ALL.map(|provider| {
            let prefix = format!("{}/", provider.key());
            let mine = boxes.keys.iter().filter(|k| k.starts_with(&prefix) || *k == provider.key()).map(|key| {
                let name = key.strip_prefix(&prefix);
                let run = boxes.click.clone();
                let click = Click::One(key.clone());
                let tick = match (boxes.tick)(key) {
                    Tick::Off => ui::Tick::Off,
                    Tick::On => ui::Tick::On,
                    Tick::Dash => ui::Tick::Part,
                };
                let act = self.act(cx, move |v, window, cx| run(v, click.clone(), window, cx));
                let label = name.map_or_else(|| "new accounts".to_owned(), visible);
                let id = format!("{}-{}", boxes.id, key.replace('/', "-"));
                // A long name wraps inside its row.
                let check = ui::check_part(&id, p, label, tick, boxes.enabled, act)
                    .flex_shrink(1.)
                    .min_w_0()
                    .when(boxes.enabled, |d| d.focusable().tab_stop(true))
                    .when(name.is_none(), |d| d.tip(self.tips, p, vec![NEW.into()]));
                let note = (boxes.note)(key).map(|note| {
                    let color = if tick == ui::Tick::Part { p.markdown_heading() } else { p.text_dim };
                    div().text_color(color).child(note)
                });
                div().flex().min_w_0().max_w_full().items_center().gap(u(8.)).child(check).children(note)
            });
            // The boxes that wrap stay under the first of them.
            div()
                .flex()
                .gap(u(12.))
                .child(div().flex_none().w(u(80.)).pt(u(2.)).text_color(p.text_dim).child(provider.label()))
                .child(line().flex_1().min_w_0().children(mine))
        });
        div().flex().flex_col().children(lines)
    }

    fn accounts_row(&self, item: &Item, shown: &Shown, busy: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let world = &shown.world;
        let places: Vec<_> = item.places().collect();
        let here = |key: &str| world.known.iter().find(|k| k.key() == key);
        let clicked = item.clone();
        let boxes = Boxes {
            id: "lib-acc".into(),
            keys: world.keys(&places),
            tick: Box::new(|key| world.tick(item, key)),
            more: world.shares(item),
            note: Box::new(move |key| {
                world.reads(item, key).or_else(|| {
                    let k = here(key).filter(|k| !k.pc && places.len() > 1)?;
                    Some(format!("in {}", gets::list(&k.envs.iter().map(|e| visible(e)).collect::<Vec<_>>())))
                })
            }),
            enabled: !busy,
            click: Rc::new(move |v, click, _, cx| v.click_account(&clicked, click, cx)),
        };
        let content = div()
            .flex()
            .flex_col()
            .child(line().children(self.quick(&boxes, p, cx)))
            .child(self.boxes(&boxes, p, cx))
            .children(world.new_note(item).map(|text| ui::note(p, text).debug_selector(|| "lib-new-note".into())))
            .children(
                Provider::ALL
                    .into_iter()
                    .filter_map(|cli| change::beside_new(world, item, cli))
                    .map(|text| ui::note(p, text).debug_selector(|| "lib-beside-note".into())),
            )
            .children(world.dash_note(item).map(|(text, _)| ui::note(p, text).debug_selector(|| "lib-dash-note".into())));
        set(p, "Accounts", true, content)
    }

    /// Only the box clicked changes (`change::click`), whatever else the
    /// writes behind it name.
    fn click_account(&mut self, item: &Item, click: Click, cx: &mut Context<Self>) {
        let Some(shown) = self.shown(cx) else { return };
        // As it is now: the page drew what an answer may have changed since.
        let Some(item) = shown.world.item(&item.entry()) else { return };
        let writes = change::click(&shown.world, &item, &click);
        self.library.update(cx, |l, cx| l.write(writes, cx)).detach();
    }

    /// The kinds of session, the last one ticked fixed: nobody's is no
    /// audience at all.
    pub(super) fn role_boxes(
        &self,
        id: &str,
        audience: Audience,
        busy: bool,
        p: &Palette,
        cx: &Context<Self>,
        change: impl Fn(&mut Self, Audience, &mut Context<Self>) + Clone + 'static,
    ) -> Div {
        line().children(Role::ALL.map(|role| {
            let next = audience.flipped(role);
            let change = change.clone();
            let about = match role {
                Role::Chat => "you start",
                Role::Lead => "start helpers",
                Role::Helper => "",
            };
            let check = ui::check(
                &format!("{id}-{}", role.key()),
                p,
                role.label(),
                audience.has(role),
                !busy && next.is_some(),
                self.act(cx, move |v, _, cx| {
                    if let Some(next) = next {
                        change(v, next, cx);
                    }
                }),
            )
            .focusable()
            .tab_stop(true)
            .when(next.is_none(), |d| d.tip(self.tips, p, vec![ONE_ROLE.into()]));
            div().flex().flex_none().items_center().gap(u(8.)).child(check).when(!about.is_empty(), |d| d.child(ui::note(p, about)))
        }))
    }

    /// The places, the last one ticked fixed.
    pub(super) fn place_boxes(
        &self,
        id: &str,
        runs_on: RunsOn,
        busy: bool,
        p: &Palette,
        cx: &Context<Self>,
        change: impl Fn(&mut Self, RunsOn, &mut Context<Self>) + Clone + 'static,
    ) -> Div {
        line().children(RunPlace::ALL.map(|place| {
            let next = runs_on.flipped(place);
            let change = change.clone();
            let check = ui::check(
                &format!("{id}-{}", place.key()),
                p,
                place.label(),
                runs_on.takes(place),
                !busy && next.is_some(),
                self.act(cx, move |v, _, cx| {
                    if let Some(next) = next {
                        change(v, next, cx);
                    }
                }),
            )
            .focusable()
            .tab_stop(true)
            .when(next.is_none(), |d| d.tip(self.tips, p, vec![ONE_PLACE.into()]));
            let docker = place == RunPlace::Environments;
            div().flex().flex_none().items_center().gap(u(8.)).child(check).when(docker, |d| d.child(ui::note(p, "Docker")))
        }))
    }

    /// The page of what is picked, scrolled as one.
    pub(super) fn page(&self, shown: &Shown, narrow: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let library = self.library.read(cx);
        let busy = library.locked();
        let gone = |what: &str| vec![ui::note(p, what.to_owned()).into_any_element()];
        let parts = match &self.selected {
            None => gone("Nothing here yet. New adds the first one."),
            Some(Sel::Hook(key)) => match shown.hooks.iter().find(|h| h.key == *key) {
                Some(hook) => self.hook_page(hook, narrow, p, cx),
                None => self.no_hook_page(narrow, p, cx),
            },
            Some(Sel::Shared(name)) => self.shared_page(name, narrow, p, cx),
            Some(Sel::HooksOf(target, account)) => self.hooks_of_page(target, account, shown, narrow, p, cx),
            Some(Sel::System(name)) => match shown.world.pc.system.iter().find(|s| s.name == *name) {
                Some(s) => self.system_page(s, narrow, busy, p, cx),
                None => gone("Not one of this Luna's texts."),
            },
            Some(sel) => match sel.entry().and_then(|e| shown.world.item(&e)) {
                Some(item) => self.item_page(&item, shown, narrow, busy, p, cx),
                None => self
                    .back(narrow, p, cx)
                    .into_iter()
                    .chain(gone("Not in the library any more."))
                    .chain(self.text(None, narrow, p, cx))
                    .collect(),
            },
        };
        let area = div().size_full().flex().flex_col().gap(u(6.)).px(u(4.)).pb(u(4.)).children(parts);
        div().flex_1().min_w_0().min_h_0().child(ui::scroll("lib-page", p, area).tracked(&self.page_scroll))
    }

    /// In a narrow window: back to the list.
    pub(super) fn back(&self, narrow: bool, p: &Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let back = self.act(cx, |v, _, cx| {
            v.opened = false;
            v.menu = None;
            cx.notify();
        });
        narrow.then(|| self.button("lib-back", p, "‹ List", true, back).into_any_element())
    }

    /// Its name and what kind of thing it is, `more` at the end.
    pub(super) fn head(
        &self,
        name: &str,
        kind: &'static str,
        more: Option<AnyElement>,
        narrow: bool,
        p: &Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let name = visible(name);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(8.))
            .min_h(u(26.))
            .children(self.back(narrow, p, cx))
            .child(div().id("lib-file-name").min_w_0().truncate().text_size(u(14.)).font_weight(FontWeight::BOLD).child(name.clone()).tip(
                self.tips,
                p,
                vec![name.into()],
            ))
            .child(ui::tag(p, kind))
            .child(div().flex_1())
            .children(more)
            .into_any_element()
    }

    /// The sentence of the page that is up.
    #[cfg(test)]
    pub(super) fn said_of(&self, shown: &Shown, cx: &App) -> Option<Say> {
        match self.selected.as_ref()? {
            Sel::Hook(key) => Some(shown.hooks.iter().find(|h| h.key == *key)?.sentence()),
            Sel::Shared(name) => self.shared.read(cx).hook(name).map(|hook| self.shared.read(cx).sentence(hook)),
            Sel::HooksOf(target, account) => {
                let source = self.hooks.read(cx).source_at(target, account)?;
                let own = shown.hooks.iter().filter(|h| h.has(&source.owner)).count();
                Some(hooks::hooks_of_said(source, own + self.shared_of(source, cx).len()))
            }
            Sel::System(name) => Some(gets::system_sentence(shown.world.pc.system.iter().find(|s| s.name == *name)?)),
            sel => Some(shown.world.sentence(&shown.world.item(&sel.entry()?)?)),
        }
    }

    fn item_page(&self, item: &Item, shown: &Shown, narrow: bool, busy: bool, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let kind = if item.kind == Kind::Skill { "Skill" } else { "Instructions" };
        let more = self.menu_button("lib-more", "More", (false, true), 170., || self.more_menu(item, busy, cx), p, cx);
        let hint = match item.kind {
            Kind::Skill => None,
            Kind::Main => Some(
                "An account reads one main file in each place: CLAUDE.md or AGENTS.md. Ticking an account here replaces the library file it reads.",
            ),
            Kind::Added => Some("Luna adds it on top of the account's main file when it starts the session."),
        };
        let (roles, placed) = (item.clone(), item.entry());
        let card = ui::card(p)
            .child(self.accounts_row(item, shown, busy, p, cx))
            .child(set(
                p,
                "Sessions",
                false,
                self.role_boxes("lib-audience", item.audience, busy, p, cx, move |v, next, cx| v.change_audience(&roles, next, cx)),
            ))
            .child(
                set(
                    p,
                    "Places",
                    false,
                    self.place_boxes("lib-runs-on", item.runs_on, busy, p, cx, move |v, next, cx| {
                        v.library.update(cx, |l, cx| l.set_runs_on(&placed, next, cx)).detach()
                    }),
                )
                .debug_selector(|| "lib-runs-on".into()),
            )
            .when(item.kind == Kind::Skill, |d| d.child(set(p, "Folders", false, self.folder_rows(item, shown, p, cx))));
        let problem = item.problem.as_ref().map(|problem| {
            let text = format!("{}. Write it below and save it.", cap(visible(problem).trim_end_matches('.')));
            ui::marked(p, Tone::Trouble, div().flex_1().min_w_0().child(text)).flex_none().into_any_element()
        });
        std::iter::once(self.head(&item.name, kind, Some(more.into_any_element()), narrow, p, cx))
            .chain([self.said("lib-sentence", &shown.world.sentence(item), narrow, p).into_any_element()])
            .chain(hint.map(|hint| ui::note(p, hint).flex_none().into_any_element()))
            .chain([card.into_any_element()])
            .chain(problem)
            .chain((!item.runs.is_empty()).then(|| {
                let runs = incoming::skill_runs(p, &item.runs).flex_none().text_color(p.text_dim);
                runs.debug_selector(|| "lib-runs".into()).into_any_element()
            }))
            .chain(self.text(None, narrow, p, cx))
            .collect()
    }

    fn more_menu(&self, item: &Item, busy: bool, cx: &Context<Self>) -> Vec<Line> {
        let entry = item.entry();
        let (rename, copy, delete, open) = (entry.clone(), entry.clone(), entry, item.name.clone());
        let line = |item: MenuItem| Line::Item(item.keyboard());
        let mut lines = vec![
            line(self.item("lib-rename", "Rename…", cx, move |v, window, cx| v.start_rename(rename.clone(), window, cx)).enabled(!busy)),
            line(self.item("lib-copy-name", "Copy name", cx, move |v, _, cx| v.copy(copy.name().to_owned(), cx))),
        ];
        if item.kind == Kind::Skill {
            let native = !self.models.host.session_paths().is_guest();
            lines.push(line(
                self.item("lib-open-skill", "Open its folder", cx, move |v, _, cx| {
                    v.library.update(cx, |l, cx| l.open_folder(Some(&open), cx))
                })
                .enabled(native),
            ));
        }
        lines.push(Line::Rule);
        let delete = self.item("lib-delete", "Delete…", cx, move |v, window, cx| v.guard(Next::Delete(delete.clone()), window, cx));
        lines.push(line(delete.enabled(!busy).danger(true)));
        lines
    }

    /// Text onto the clipboard.
    pub(super) fn copy(&self, text: String, cx: &mut Context<Self>) {
        let written = self.models.host.write_clipboard_text(text);
        cx.background_spawn(async move {
            if let Err(e) = written.await {
                log::warn!("copy from the library: {e}");
            }
        })
        .detach();
    }

    fn system_page(&self, s: &SystemText, narrow: bool, busy: bool, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let (compare, reset) = (s.name.clone(), s.name.clone());
        let compared = self.compare.as_ref().filter(|(n, _)| *n == s.name).map(|(_, c)| c);
        let hint = match s.yours() {
            true => "There are no accounts or folders to choose. Luna's version is kept beside yours.",
            false => "There are no accounts or folders to choose. Edit it and save to make it yours.",
        };
        // Which text of Luna's it is, for whoever compares two of them.
        let version = format!("Luna {} · SHA-256 {}", visible(&s.version), &s.sha256[..s.sha256.len().min(12)]);
        let label = if compared.is_some() { "Hide Luna's version" } else { "Show Luna's version" };
        let buttons = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .gap(u(6.))
            .child(self.button("lib-compare", p, label, true, self.act(cx, move |v, _, cx| v.compare_with_luna(compare.clone(), cx))))
            .when(s.yours(), |d| {
                let back = self.act(cx, move |v, window, cx| v.guard(Next::Reset(reset.clone()), window, cx));
                d.child(self.button("lib-reset", p, "Go back to Luna's version…", !busy, back))
            });
        let luna = compared.map(|c| match c {
            Err(e) => ui::alert(p, Tone::Trouble, e.clone()).flex_none().into_any_element(),
            Ok(c) if c.yours.as_ref() == Some(&c.luna) => ui::note(p, "Your text and Luna's are the same.").flex_none().into_any_element(),
            Ok(c) => {
                let text = div().max_h(u(170.)).p(u(6.)).child(c.luna.clone());
                ui::card(p)
                    .child(div().flex_none().font_weight(FontWeight::BOLD).text_color(p.text_dim).child("Luna's version"))
                    .child(ui::inset(p, ui::scroll("lib-luna-text", p, text)).h_auto())
                    .into_any_element()
            }
        });
        std::iter::once(self.head(&s.name, "Luna's text", None, narrow, p, cx))
            .chain([
                self.said("lib-sentence", &gets::system_sentence(s), narrow, p).into_any_element(),
                ui::note(p, s.what()).flex_none().into_any_element(),
                ui::note(p, hint).flex_none().into_any_element(),
                ui::note(p, version).flex_none().debug_selector(|| "lib-luna-version".into()).into_any_element(),
                buttons.into_any_element(),
            ])
            .chain(luna)
            .chain(self.text(Some(s), narrow, p, cx))
            .collect()
    }

    /// The text of what is picked, in the editor.
    fn text(&self, system: Option<&SystemText>, narrow: bool, p: &Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let editor = self.editor.clone()?;
        let library = self.library.read(cx);
        let paused = library.overview.as_ref().is_none_or(|o| o.source_problem.is_some());
        let idle = !library.busy() && !paused;
        let root = library.overview.as_ref().map(|o| o.root.clone()).unwrap_or_default();
        let doc = editor.read(cx);
        let paths = self.scope_host.session_paths();
        let (kind, said) = doc.status(cx);
        let (dirty, saving, loaded, conflict) = (doc.dirty(cx), doc.saving, doc.file.is_some(), doc.conflict.is_some());
        let state = doc.state.clone();
        let preview = (loaded && self.editor_view != EditorView::Source).then(|| {
            let image = std::sync::Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                include_bytes!("../../../../../icons/32x32.png").to_vec(),
            ));
            TextView::markdown("lib-markdown", doc.text(cx))
                .markdown_extensions(MarkdownExtensions::default().frontmatter())
                .plugin(FrontmatterPlugin::new())
                // Previewing a file must not read its image paths or open its links.
                .image_source(move |_| gpui::ImageSource::Image(image.clone()))
                .on_link_click(|_, _, _, _| {})
        });
        let path = doc.file.as_ref().map(|f| {
            // Under the library's folder, which **Library folder** has.
            let short =
                f.path.strip_prefix(root.as_str()).map(|s| s.trim_start_matches(['/', '\\'])).filter(|s| !root.is_empty() && !s.is_empty());
            let label = short.map_or_else(|| paths.display(&f.path).into_owned(), visible);
            self.short_text_tipped("lib-editor-path", label, paths.full_display(&f.path).into_owned().into(), Some(p.text_dim), p)
        });
        let word = if saving {
            Some(ui::note(p, "Saving…"))
        } else {
            dirty.then(|| div().text_color(p.markdown_heading()).font_weight(FontWeight::BOLD).child("Not saved"))
        };
        // What is more than a word is said under the text.
        let new = doc.file.as_ref().is_some_and(|f| !f.exists && !dirty);
        let text = paths.display_message(&said).into_owned();
        let under = match kind {
            StatusKind::Plain if new && system.is_some() => {
                Some(ui::note(p, "This is Luna's own text to start from. Saving makes it yours."))
            }
            StatusKind::Plain if new => Some(ui::note(p, "The file is not there yet. Saving makes it.")),
            StatusKind::Plain if !loaded => Some(ui::note(p, text)),
            StatusKind::Plain | StatusKind::Working => None,
            StatusKind::Attention => Some(ui::alert(p, Tone::Attention, incoming::wrap(&text))),
            StatusKind::Trouble => Some(ui::alert(p, Tone::Trouble, incoming::wrap(&text))),
            StatusKind::Done => Some(ui::marked(p, Tone::Done, div().flex_1().min_w_0().child(text))),
        };
        let views =
            [(EditorView::Source, "Source"), (EditorView::Split, "Split"), (EditorView::Preview, "Preview")].map(|(mode, label)| {
                let show = self.act(cx, move |v, _, cx| {
                    v.editor_view = mode;
                    cx.notify();
                });
                (label.into(), self.editor_view == mode, show)
            });
        // A conflict's Reload takes the file's text: nothing more to ask.
        let reload = self.act(cx, move |v, window, cx| match (&v.editor, &v.selected) {
            (Some(e), _) if conflict => e.clone().update(cx, |e, cx| e.reload(window, cx)),
            (_, Some(selected)) if v.ask.is_none() => v.guard(Next::Select(selected.clone()), window, cx),
            _ => {}
        });
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(8.))
            .child(Self::segments(p, "lib-editor-view", views, loaded))
            .map(|d| match path {
                Some(path) if !narrow => d.child(path),
                _ => d.child(div().flex_1()),
            })
            .children(word.map(|w| w.flex_none().debug_selector(|| "lib-editor-word".into())))
            .child(self.button("lib-reload", p, "Reload", (loaded || doc.error.is_some()) && !saving, reload))
            .when(conflict, |d| {
                let over = self.act(cx, |v, _, cx| {
                    if let Some(e) = &v.editor {
                        e.update(cx, |e, cx| e.overwrite(cx));
                    }
                });
                d.child(self.button("lib-overwrite", p, "Overwrite", !saving && idle, over))
            })
            .child(self.primary(
                "lib-save",
                p,
                "Save",
                dirty && !saving && idle,
                self.act(cx, |v, _, cx| {
                    if let Some(e) = &v.editor {
                        e.update(cx, |e, cx| e.save(cx));
                    }
                }),
            ));
        let source = (self.editor_view != EditorView::Preview || preview.is_none()).then(|| {
            ui::inset(p, Editor::new(&state).h_full().bg(p.well).disabled(!loaded))
                .min_w_0()
                .min_h_0()
                .flex_1()
                .p(u(3.))
                .id("lib-source-content")
                .debug_selector(|| "lib-source-content".into())
        });
        let preview = preview.map(|preview| {
            ui::inset(p, ui::scroll("lib-markdown-scroll", p, div().h_full().p(u(6.)).child(preview)))
                .min_w_0()
                .min_h_0()
                .flex_1()
                .id("lib-preview-content")
                .debug_selector(|| "lib-preview-content".into())
        });
        let card = ui::card(p)
            .flex_1()
            .min_h(u(210.))
            .gap(u(6.))
            .child(bar)
            .child(div().flex().flex_1().min_h_0().gap(u(8.)).children(source).children(preview))
            .children(under.map(|d| d.flex_none().debug_selector(|| "lib-editor-status-text".into())));
        Some(card.into_any_element())
    }
}

/// `own`: the accounts of the change that read a main file of their own, and
/// its name. What is added to a session reaches them all the same.
pub(super) fn audience_summary(
    change: Option<&AudienceChange>,
    before: Audience,
    after: Audience,
    own: &[(String, &'static str)],
) -> String {
    let Some(change) = change else { return "No account gets these instructions now, so nothing changes for one.".into() };
    if let Some(refusal) = &change.refusal {
        return refusal.clone();
    }
    let layer = |a: Audience| match roles_text(a) {
        None => format!("The main file ({} or {}) of", main_name(Provider::Claude), main_name(Provider::Codex)),
        Some(roles) => format!("Added for {roles} on"),
    };
    let keeps = |account: &String| own.iter().find(|(a, _)| a == account);
    let accounts = |a: Audience, list: &[String]| {
        let list: Vec<_> = list.iter().filter(|account| !a.every() || keeps(account).is_none()).cloned().collect();
        if list.is_empty() { "no account".into() } else { gets::list(&list) }
    };
    let mut text = format!(
        "Now: {} {}.\nAfter: {} {}.",
        layer(before),
        accounts(before, &change.before),
        layer(after),
        accounts(after, &change.after)
    );
    for (a, list, still) in [(before, &change.before, "reads"), (after, &change.after, "keeps reading")] {
        let kept: Vec<_> = list
            .iter()
            .filter(|_| a.every())
            .filter_map(keeps)
            .map(|(account, file)| format!("{account} {still} its own {file}"))
            .collect();
        if !kept.is_empty() {
            text.push_str(&format!("\n{} instead.", gets::list(&kept)));
        }
    }
    if !change.competing.is_empty() {
        let kept: Vec<_> = change
            .competing
            .iter()
            .map(|(account, winner)| match winner {
                Some(winner) => format!("{account} reads {winner}"),
                None => format!("{account} is set to read none"),
            })
            .collect();
        text.push_str(&format!("\nThese keep their own choice: {}.", gets::list(&kept)));
    }
    let lost: Vec<_> = Role::ALL.into_iter().filter(|r| before.has(*r) && !after.has(*r)).map(|r| r.label().to_lowercase()).collect();
    if !lost.is_empty() {
        text.push_str(&format!("\n{} no longer get them.", cap(&gets::list(&lost))));
    }
    text
}

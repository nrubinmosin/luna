//! The library window's tabs, source status, and file editor.

mod incoming;
mod places;
mod scopes;

use super::editor::{StatusKind, forget};
use super::placement::Scope;
use super::{
    AccountRef, Audience, AudienceChange, Draft, EditorDoc, Entry, Library, Overview, Role, RunPlace, RunsOn, SyncState, SystemCompare,
    describe, shown_system,
};
use crate::desktop::{Pick, PickKind};
use crate::host::Attachment;
use crate::kit::{self as ui, Confirm, OnClick, Tipped, Tone};
use crate::models::{DeliveryChanged, Models, NewEpoch};
use crate::panels::{PanelLayer, Save, ask, cmd};
use crate::scale::u;
use crate::selector::Selector;
use crate::theme::Palette;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Context, Div, Entity, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, Render,
    ScrollHandle, SharedString, Stateful, StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div, relative,
};
use gpui_component::input::{Editor, Input, InputEvent, InputState};
use gpui_component::text::{FrontmatterPlugin, MarkdownExtensions, TextView};
use serde_json::json;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Placement,
    Files,
    System,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditorView {
    Source,
    Split,
    Preview,
}

#[derive(Clone)]
struct Creation {
    skill: bool,
    audience: Audience,
    runs_on: RunsOn,
    placement: Option<(Scope, Option<String>)>,
}

impl Creation {
    fn account_file_slot_taken(&self, overview: Option<&Overview>) -> bool {
        !self.skill
            && self.audience.every()
            && self.placement.as_ref().zip(overview).is_some_and(|((scope, _), o)| super::placement::slot_taken(o, scope, self.runs_on))
    }

    /// The folder it is made for is on This PC, where it would not run.
    fn folder_forbidden(&self) -> bool {
        !self.runs_on.takes(RunPlace::ThisPc) && self.placement.as_ref().is_some_and(|(_, folder)| folder.is_some())
    }
}

struct FileInfo<'a> {
    description: &'a str,
    problem: Option<&'a str>,
    audience: Audience,
    runs_on: RunsOn,
    reach: &'a [String],
}

/// What is picked in a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sel {
    Instructions(String),
    Skill(String),
    System(String),
    Folder(String),
}

impl Sel {
    /// The file it has in the editor.
    fn entry(&self) -> Option<Entry> {
        match self {
            Sel::Instructions(n) => Some(Entry::Instructions(n.clone())),
            Sel::Skill(n) => Some(Entry::Skill(n.clone())),
            Sel::System(n) => Some(Entry::System(n.clone())),
            Sel::Folder(_) => None,
        }
    }
}

/// A question the panel waits on.
#[derive(Clone, Debug, PartialEq)]
enum Ask {
    Delete(Entry),
    Reset(String),
    Audience(Entry, Audience, String),
    AudienceRefused(String),
    /// Unsaved text in the editor, before what replaces or closes it.
    Discard(Next),
}

/// What replaces or closes the editor: each goes through the discard
/// question while the editor has text not saved (`LibraryPanel::guard`).
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    Select(Sel),
    /// Its file, at the choice of where it runs.
    RunsOn(Sel),
    Tab(Tab),
    Placement {
        scope: String,
        folder: Option<String>,
    },
    /// The window closes.
    Close,
    Rename(Entry, String),
    /// Delete..., Back to Luna's...: their own question after.
    Delete(Entry),
    Reset(String),
    /// Another library folder ("": Luna's own).
    Source(String),
    AddFolder(String),
    /// The draft kept from before, in the editor again.
    Restore(Draft),
}

pub struct LibraryPanel {
    models: Models,
    scope_host: Attachment,
    layer: WeakEntity<PanelLayer>,
    pub library: Entity<Library>,
    pub selected: Option<Sel>,
    pub editor: Option<Entity<EditorDoc>>,
    editor_view: EditorView,
    tab: Tab,
    scope: Scope,
    folder: Option<String>,
    placement_guest: Option<places::Place>,
    guest_places: places::GuestPlaces,
    folder_browser: Option<places::FolderBrowser>,
    preview_account: Option<AccountRef>,
    preview_role: Role,
    /// The environment Session preview looks at while Where is Everywhere;
    /// None: This PC.
    preview_target: Option<crate::identity::Target>,
    preview_open: bool,
    inbox: incoming::Inbox,
    /// Review's heading, Accept all and the confirmation's Cancel, for the
    /// keyboard to land on as Review opens, the confirmation closes and opens.
    review_focus: gpui::FocusHandle,
    accept_all_focus: gpui::FocusHandle,
    cancel_focus: gpui::FocusHandle,
    /// The Runs on row, for its link from Placement to land on.
    runs_focus: gpui::FocusHandle,
    detail_scroll: ScrollHandle,
    show_overview: bool,
    show_problems: bool,
    scope_scroll: ScrollHandle,
    placement_scroll: ScrollHandle,
    preview_scroll: ScrollHandle,
    tips: bool,
    creation: Option<Creation>,
    pub(crate) new_instructions: Entity<InputState>,
    pub(crate) new_skill: Entity<InputState>,
    /// The entry being renamed, and its name field.
    renaming: Option<(Entry, Entity<InputState>)>,
    /// The drop-down list open, by its id.
    menu: Option<String>,
    ask: Option<Ask>,
    /// Luna's own text of a system text beside yours, while it is shown.
    compare: Option<(String, Result<SystemCompare, String>)>,
    /// Text not saved when the window last went (`library_draft`), offered
    /// until it is restored or thrown away.
    pub offer: Option<Draft>,
    library_sub: Subscription,
    _subs: Vec<Subscription>,
}

impl LibraryPanel {
    pub fn new(models: Models, layer: WeakEntity<PanelLayer>, window: &mut Window, cx: &mut Context<Self>) -> LibraryPanel {
        let scope_host = Attachment::capture(&models.host);
        let host = scope_host.clone();
        let library = cx.new(|_| Library::new(host));
        let library_sub = cx.observe(&library, |_, _, cx| cx.notify());
        let new_instructions = cx.new(|cx| InputState::new(window, cx).placeholder("new-instructions-name"));
        let new_skill = cx.new(|cx| InputState::new(window, cx).placeholder("new-skill-name"));
        let subs = vec![
            cx.observe(&models.shell, |_, _, cx| cx.notify()),
            cx.subscribe(&models.core, |v, _, _: &NewEpoch, cx| v.reload(cx)),
            cx.subscribe(&models.core, |v, _, change: &DeliveryChanged, cx| v.delivered(&change.id, cx)),
            cx.subscribe(&models.shell, |v, _, _: &crate::TargetsChanged, cx| v.reconcile_places(cx)),
            cx.subscribe_in(&new_instructions, window, |this, _, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) {
                    this.create(false, window, cx);
                }
                cx.notify();
            }),
            cx.subscribe_in(&new_skill, window, |this, _, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) {
                    this.create(true, window, cx);
                }
                cx.notify();
            }),
        ];
        let mut panel = LibraryPanel {
            models,
            scope_host,
            layer,
            library,
            selected: None,
            editor: None,
            editor_view: EditorView::Source,
            tab: Tab::Placement,
            scope: Scope::All,
            folder: None,
            placement_guest: None,
            guest_places: Default::default(),
            folder_browser: None,
            preview_account: None,
            preview_role: Role::Chat,
            preview_target: None,
            preview_open: false,
            inbox: Default::default(),
            review_focus: cx.focus_handle(),
            accept_all_focus: cx.focus_handle(),
            cancel_focus: cx.focus_handle(),
            runs_focus: cx.focus_handle(),
            detail_scroll: ScrollHandle::new(),
            show_overview: false,
            show_problems: false,
            scope_scroll: ScrollHandle::new(),
            placement_scroll: ScrollHandle::new(),
            preview_scroll: ScrollHandle::new(),
            tips: false,
            creation: None,
            new_instructions,
            new_skill,
            renaming: None,
            menu: None,
            ask: None,
            compare: None,
            offer: None,
            library_sub,
            _subs: subs,
        };
        if panel.models.core.read(cx).link().state == crate::dto::LinkState::Up {
            panel.load(cx);
        }
        panel.reconcile_places(cx);
        panel
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        // Old editors and in-flight work retain the original Library and
        // Attachment. Replace only the browsing model, not an unsaved editor.
        self.inbox = Default::default();
        self.scope_host = Attachment::capture(&self.models.host);
        self.library = cx.new(|_| Library::new(self.scope_host.clone()));
        self.library_sub = cx.observe(&self.library, |_, _, cx| cx.notify());
        self.ask = None;
        self.renaming = None;
        self.creation = None;
        self.menu = None;
        self.compare = None;
        self.offer = None;
        self.reconcile_places(cx);
        self.load(cx);
        cx.notify();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.refresh_incoming(cx);
        self.library.update(cx, |l, cx| l.load(cx));
        let scope = self.scope_host.clone();
        let kept = ask::<Option<Draft>>(&scope, cmd::LIBRARY_DRAFT, json!({}));
        cx.spawn(async move |this, cx| {
            if let Ok(Some(draft)) = kept.await {
                let _ = this.update(cx, |v, cx| {
                    if v.on_scope(&scope) {
                        v.offer = Some(draft);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn on_scope(&self, scope: &Attachment) -> bool {
        scope.same(&self.scope_host) && scope.ensure_current().is_ok()
    }

    fn act(&self, cx: &Context<Self>, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> OnClick {
        let this = cx.weak_entity();
        Rc::new(move |window, cx| {
            let _ = this.update(cx, |v, cx| f(v, window, cx));
        })
    }

    fn dirty(&self, cx: &App) -> bool {
        self.editor.as_ref().is_some_and(|e| e.read(cx).dirty(cx))
    }

    /// Esc: a question, a list or a rename goes first, then unsaved text
    /// asks once; the window closes after.
    pub fn may_close(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        cx.notify();
        if self.ask.take().is_some()
            || self.review_back(cx)
            || std::mem::take(&mut self.show_overview)
            || std::mem::take(&mut self.show_problems)
            || self.creation.take().is_some()
            || self.folder_browser.take().is_some()
            || self.menu.take().is_some()
            || self.renaming.take().is_some()
        {
            return false;
        }
        if self.dirty(cx) {
            self.ask = Some(Ask::Discard(Next::Close));
            return false;
        }
        true
    }

    /// `next`, which replaces or closes the editor: asked first while the
    /// editor has text not saved.
    pub(crate) fn guard(&mut self, next: Next, window: &mut Window, cx: &mut Context<Self>) {
        if self.dirty(cx) {
            self.ask = Some(Ask::Discard(next));
            cx.notify();
            return;
        }
        self.go(next, window, cx);
    }

    fn go(&mut self, next: Next, window: &mut Window, cx: &mut Context<Self>) {
        match next {
            Next::Select(sel) => self.show(sel, None, window, cx),
            Next::RunsOn(sel) => {
                self.show(sel, None, window, cx);
                // It is the last of what the file is.
                self.detail_scroll.scroll_to_bottom();
                let handle = self.runs_focus.clone();
                window.defer(cx, move |window, cx| handle.focus(window, cx));
            }
            Next::Tab(tab) => {
                self.reset(cx);
                self.tab = tab;
            }
            Next::Placement { scope: key, folder } => {
                let scope = self
                    .library
                    .read(cx)
                    .overview
                    .as_ref()
                    .and_then(|o| Scope::all(o).into_iter().find(|scope| scope.key() == key))
                    .unwrap_or_default();
                self.reset(cx);
                self.tab = Tab::Placement;
                self.select_native_folder(folder, cx);
                self.pick_scope(scope, cx);
            }
            Next::Close => self.close(cx),
            Next::Rename(entry, to) => self.rename(entry, to, window, cx),
            Next::Delete(entry) => self.ask = Some(Ask::Delete(entry)),
            Next::Reset(name) => self.ask = Some(Ask::Reset(name)),
            Next::Source(path) => {
                let scope = self.scope_host.clone();
                let task = self.library.update(cx, |l, cx| l.set_source(&path, cx));
                // The editor's file was the old library's: nothing of it is
                // left open on the new one.
                cx.spawn(async move |this, cx| {
                    if task.await {
                        let _ = this.update(cx, |v, cx| {
                            if v.on_scope(&scope) {
                                v.reset(cx);
                                v.select_native_folder(None, cx);
                            }
                        });
                    }
                })
                .detach();
            }
            Next::AddFolder(path) => {
                let scope = self.scope_host.clone();
                let task = self.library.update(cx, |l, cx| l.add_folder(path, cx));
                cx.spawn(async move |this, cx| {
                    if let Some(path) = task.await {
                        let _ = this.update(cx, |v, cx| {
                            if v.on_scope(&scope) {
                                v.reset(cx);
                                v.tab = Tab::Placement;
                                v.select_native_folder(Some(path.clone()), cx);
                                v.selected = Some(Sel::Folder(path));
                            }
                        });
                    }
                })
                .detach();
            }
            Next::Restore(draft) => {
                self.offer = None;
                let sel = match &draft.entry {
                    Entry::Skill(n) => Sel::Skill(n.clone()),
                    Entry::Instructions(n) => Sel::Instructions(n.clone()),
                    Entry::System(n) => Sel::System(n.clone()),
                };
                self.selected = None;
                self.show(sel, Some(draft), window, cx);
            }
        }
        cx.notify();
    }

    /// Nothing picked, nothing in the editor.
    fn reset(&mut self, cx: &mut Context<Self>) {
        self.selected = None;
        self.editor = None;
        self.renaming = None;
        self.menu = None;
        self.compare = None;
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if let Some(layer) = self.layer.upgrade() {
            layer.update(cx, |l, cx| l.close(cx));
        }
    }

    /// Picks `sel`; unsaved text in the editor asks first.
    pub fn select(&mut self, sel: Sel, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.as_ref() == Some(&sel) {
            return;
        }
        self.guard(Next::Select(sel), window, cx);
    }

    /// `sel` in the editor; with `draft`, its text over the file's.
    fn show(&mut self, sel: Sel, draft: Option<Draft>, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = match &sel {
            Sel::System(_) => Tab::System,
            Sel::Folder(path) => {
                self.select_native_folder(Some(path.clone()), cx);
                Tab::Placement
            }
            _ => Tab::Files,
        };
        self.renaming = None;
        self.menu = None;
        self.compare = None;
        self.editor = sel.entry().map(|entry| {
            let (host, library) = (self.scope_host.clone(), self.library.clone());
            cx.new(|cx| EditorDoc::new(host, library, entry, draft, window, cx))
        });
        if let Some(e) = &self.editor {
            cx.observe(e, |_, _, cx| cx.notify()).detach();
        }
        self.selected = Some(sel);
        cx.notify();
    }

    /// The name typed under Instructions or Skills, made and picked.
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
            if task.await {
                if let Some(setup) = setup {
                    // Before anything else is said of it: until then it runs
                    // in both places.
                    if setup.runs_on != RunsOn::Both {
                        let task = library.update(cx, |l, cx| l.set_runs_on(&entry, setup.runs_on, cx));
                        if !task.await {
                            let _ = this.update_in(cx, |v, w, cx| {
                                if v.on_scope(&scope) {
                                    v.finish_creation(field, &entry, w, cx);
                                }
                            });
                            return;
                        }
                    }
                    if !setup.audience.every() {
                        let task = library.update(cx, |l, cx| l.set_audience(&entry, setup.audience, cx));
                        if !task.await {
                            let _ = this.update_in(cx, |v, w, cx| {
                                if v.on_scope(&scope) {
                                    v.finish_creation(field, &entry, w, cx);
                                }
                            });
                            return;
                        }
                    }
                    if let Some((scope, folder)) = setup.placement.as_ref().filter(|_| !setup.folder_forbidden()) {
                        let reach = vec![scope.key()];
                        let task = library.update(cx, |l, cx| {
                            if setup.account_file_slot_taken(l.overview.as_ref()) {
                                return gpui::Task::ready(false);
                            }
                            if let Some(folder) = folder {
                                l.set_folder_skill(folder, entry.name(), Some(reach), cx)
                            } else if !skill && setup.audience.every() {
                                l.choose_account_file(&super::placement::AccountFile::File(entry.name().to_owned()), scope, true, cx)
                            } else {
                                l.set_reach(&entry, reach, cx)
                            }
                        });
                        task.await;
                    }
                }
                let _ = this.update_in(cx, |v, window, cx| {
                    if v.on_scope(&scope) {
                        v.finish_creation(field, &entry, window, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn finish_creation(&mut self, field: Entity<InputState>, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        field.update(cx, |f, cx| f.set_value("", window, cx));
        self.creation = None;
        self.editor_view = EditorView::Source;
        self.select(scopes::select_entry(entry), window, cx);
    }

    fn start_creation(&mut self, skill: bool, place: bool, window: &mut Window, cx: &mut Context<Self>) {
        let field = if skill { &self.new_skill } else { &self.new_instructions };
        field.update(cx, |f, cx| {
            f.set_value("", window, cx);
            f.focus(window, cx);
        });
        self.creation = Some(Creation {
            skill,
            audience: if place && !skill { Audience { chat: true, lead: false, helper: false } } else { Audience::default() },
            runs_on: RunsOn::Both,
            placement: place.then(|| (self.scope.clone(), self.folder.clone())),
        });
        cx.notify();
    }

    fn start_rename(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        let name = entry.name().to_owned();
        let field = cx.new(|cx| InputState::new(window, cx).default_value(name));
        cx.subscribe_in(&field, window, |this, _, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                this.commit_rename(window, cx);
            }
        })
        .detach();
        field.update(cx, |f, cx| f.focus(window, cx));
        self.renaming = Some((entry, field));
        cx.notify();
    }

    fn commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((entry, field)) = self.renaming.take() else { return };
        let to = field.read(cx).value().trim().to_string();
        cx.notify();
        if to.is_empty() || to == entry.name() {
            return;
        }
        // The editor opens again on the renamed file: text not saved asks.
        self.guard(Next::Rename(entry, to), window, cx);
    }

    fn rename(&mut self, entry: Entry, to: String, window: &mut Window, cx: &mut Context<Self>) {
        let scope = self.scope_host.clone();
        let task = self.library.update(cx, |l, cx| l.rename(&entry, &to, cx));
        cx.spawn_in(window, async move |this, cx| {
            if task.await {
                let _ = this.update_in(cx, |v, window, cx| {
                    if !v.on_scope(&scope) {
                        return;
                    }
                    let sel = match entry {
                        Entry::Skill(_) => {
                            v.read_guests(cx);
                            Sel::Skill(to)
                        }
                        _ => Sel::Instructions(to),
                    };
                    v.editor = None;
                    v.selected = None;
                    v.show(sel, None, window, cx);
                });
            }
        })
        .detach();
    }

    /// The question answered yes.
    fn yes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.ask.take() else { return };
        let scope = self.scope_host.clone();
        match ask {
            Ask::Delete(entry) => {
                let task = self.library.update(cx, |l, cx| l.delete(&entry, cx));
                cx.spawn(async move |this, cx| {
                    if task.await {
                        let _ = this.update(cx, |v, cx| {
                            if v.on_scope(&scope) {
                                v.selected = None;
                                v.editor = None;
                                cx.notify();
                            }
                        });
                    }
                })
                .detach();
            }
            Ask::Reset(name) => {
                self.compare = None;
                let task = self.library.update(cx, |l, cx| l.system_reset(&name, cx));
                // The editor had the override; it opens again on Luna's own.
                cx.spawn_in(window, async move |this, cx| {
                    if task.await {
                        let _ = this.update_in(cx, |v, window, cx| {
                            if v.on_scope(&scope) {
                                v.editor = None;
                                v.selected = None;
                                v.show(Sel::System(name), None, window, cx);
                            }
                        });
                    }
                })
                .detach();
            }
            Ask::Audience(entry, next, _) => {
                self.library.update(cx, |l, cx| l.set_audience(&entry, next, cx)).detach();
            }
            Ask::AudienceRefused(_) => {}
            Ask::Discard(next) => {
                if let Some(e) = self.editor.take() {
                    e.update(cx, |e, _| e.forget_draft());
                }
                self.go(next, window, cx);
            }
        }
        cx.notify();
    }

    fn save(&mut self, _: &Save, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = &self.editor {
            e.update(cx, |e, cx| e.save(cx));
        }
    }

    /// The system's folder picker, modal to the window; `then` of what was
    /// picked, guarded (`guard`).
    fn pick_folder(&mut self, title: &str, window: &mut Window, cx: &mut Context<Self>, then: fn(String) -> Next) {
        let scope = self.scope_host.clone();
        let pick = Pick { kind: PickKind::Folder, title: Some(title.to_owned()), start: None, filters: Vec::new() };
        let picked = self.models.host.pick(pick, Some(window));
        cx.spawn_in(window, async move |this, cx| match picked.await {
            Ok(Some(path)) => {
                let _ = this.update_in(cx, |v, window, cx| {
                    if v.on_scope(&scope) {
                        v.guard(then(path.to_string_lossy().into_owned()), window, cx);
                    }
                });
            }
            Ok(None) => {}
            Err(e) => log::warn!("folder picker: {e}"),
        })
        .detach();
    }

    /// The draft on offer thrown away.
    pub(crate) fn drop_offer(&mut self, cx: &mut Context<Self>) {
        // That draft alone: one an editor has kept since stays.
        if let Some(d) = self.offer.take() {
            forget(&self.scope_host, &d.id);
        }
        cx.notify();
    }

    pub(crate) fn toggle_menu(&mut self, id: &str, cx: &mut Context<Self>) {
        if id.starts_with("lib-preview-") {
            self.preview_open = true;
        }
        self.menu = if self.menu.as_deref() == Some(id) { None } else { Some(id.to_owned()) };
        cx.notify();
    }

    fn close_menu(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        cx.notify();
    }

    pub(crate) fn compare_with_luna(&mut self, name: String, cx: &mut Context<Self>) {
        if self.compare.as_ref().is_some_and(|(n, _)| *n == name) {
            self.compare = None;
            cx.notify();
            return;
        }
        let scope = self.scope_host.clone();
        let answer = ask::<SystemCompare>(&scope, cmd::LIBRARY_SYSTEM_COMPARE, json!({ "name": name }));
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            let _ = this.update(cx, |v, cx| {
                if v.on_scope(&scope) {
                    v.compare = Some((name, got));
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

impl LibraryPanel {
    fn segments(p: &Palette, id: &str, choices: impl IntoIterator<Item = (SharedString, bool, OnClick)>, enabled: bool) -> Div {
        choices
            .into_iter()
            .enumerate()
            .fold(ui::Segmented::new().enabled(enabled).keyboard(), |segments, (i, (label, on, on_click))| {
                segments.segment(ui::Segment { id: format!("{id}-{i}"), label, on, tip: None, on_click })
            })
            .render(p, false)
    }

    /// The boxes of the places something runs in; `change` takes the next
    /// choice. The last one ticked keeps its place in the tab order and
    /// cannot be unticked.
    fn place_boxes(
        &self,
        id: &str,
        runs_on: RunsOn,
        busy: bool,
        p: &Palette,
        cx: &Context<Self>,
        change: impl Fn(&mut Self, RunsOn, &mut Context<Self>) + Clone + 'static,
    ) -> [Stateful<Div>; 2] {
        RunPlace::ALL.map(|place| {
            let next = runs_on.flipped(place);
            let change = change.clone();
            ui::check(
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
            .focus(|style| style.bg(p.raise))
            .when(next.is_none(), |d| d.tip(self.tips, p, vec![ONE_PLACE.into()]))
        })
    }

    fn audience_boxes(&self, entry: &Entry, audience: Audience, reach: &[String], busy: bool, p: &Palette, cx: &Context<Self>) -> Div {
        div().flex().flex_wrap().gap(u(12.)).children(Role::ALL.map(|role| {
            let on = audience.has(role);
            let next = audience.flipped(role);
            let entry = entry.clone();
            let reach = reach.to_vec();
            let id = format!("lib-audience-{}", role.key());
            // The last role ticked stays: nobody's is no audience at all.
            ui::check(
                &id,
                p,
                role.label(),
                on,
                !busy && next.is_some(),
                self.act(cx, move |v, _, cx| {
                    if let Some(next) = next {
                        if matches!(entry, Entry::Instructions(_)) && next.every() != audience.every() && !reach.is_empty() {
                            let overview = v.library.read(cx).overview.as_ref();
                            let change = overview.and_then(|o| o.audience_changes.get(entry.name()));
                            let mut summary = audience_summary(change, audience, next);
                            // The accounts listed are This PC's, which get none of it.
                            let runs_on = overview.and_then(|o| o.instructions.iter().find(|i| i.name == entry.name())).map(|i| i.runs_on);
                            if runs_on == Some(RunsOn::Environments) {
                                summary.push_str("\nThis file runs in environments only. The change applies to their accounts.");
                            }
                            v.ask = Some(if change.is_some_and(|c| c.refusal.is_some()) {
                                Ask::AudienceRefused(summary)
                            } else {
                                Ask::Audience(entry.clone(), next, summary)
                            });
                            cx.notify();
                        } else {
                            v.library.update(cx, |l, cx| l.set_audience(&entry, next, cx)).detach();
                        }
                    }
                }),
            )
            .when(!busy && next.is_some(), |d| d.focusable().tab_stop(true).focus(|style| style.bg(p.raise)))
        }))
    }
}

const ONE_PLACE: &str = "Choose at least one place.";

/// A name beside its boxes, as the choices of a file are laid out.
fn choice_row(p: &Palette, label: &'static str) -> Div {
    div().flex().flex_wrap().items_center().gap(u(12.)).py(u(2.)).child(div().flex_none().w(u(80.)).text_color(p.text_dim).child(label))
}

fn audience_summary(change: Option<&AudienceChange>, before: Audience, after: Audience) -> String {
    let Some(change) = change else { return "The instructions have no placement on current accounts.".into() };
    if let Some(refusal) = &change.refusal {
        return refusal.clone();
    }
    let role_names =
        |audience: Audience| Role::ALL.into_iter().filter(|role| audience.has(*role)).map(Role::label).collect::<Vec<_>>().join(", ");
    let layer = |audience: Audience| if audience.every() { "Account file" } else { "Session instructions" };
    let accounts = |list: &[String]| if list.is_empty() { "none".into() } else { list.join(", ") };
    let mut text = format!(
        "Configured before · {} for {} · {}\nConfigured after · {} for {} · {}",
        layer(before),
        role_names(before),
        accounts(&change.before),
        layer(after),
        role_names(after),
        accounts(&change.after)
    );
    if !change.competing.is_empty() {
        let kept = change
            .competing
            .iter()
            .map(|(account, winner)| format!("{account} ({})", winner.as_deref().unwrap_or("None")))
            .collect::<Vec<_>>()
            .join(", ");
        text.push_str(&format!("\nCloser account choices stay in effect for {kept}."));
    }
    let lost = Role::ALL.into_iter().filter(|role| before.has(*role) && !after.has(*role)).map(Role::label).collect::<Vec<_>>();
    if !lost.is_empty() {
        text.push_str(&format!("\nPlacement is removed for {}.", lost.join(", ")));
    }
    text
}

impl Render for LibraryPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.tips = ui::tips_on(window);
        let p = self.models.shell.read(cx).palette();
        let library = self.library.read(cx);
        let (overview, error, busy, sync) = (library.overview.clone(), library.error.clone(), library.busy(), library.sync.clone());
        let review =
            (overview.is_some() && self.inbox.open && self.ask.is_none() && self.creation.is_none()).then(|| self.review(&p, window, cx));
        let place = self.placement_place();
        let placed = place.library.read(cx);
        let placed_overview = match (&placed.overview, &overview) {
            (Some(guest), Some(pc)) if place.guest() => Some(guest.clone().placed_by(pc)),
            (shown, _) => shown.clone(),
        };
        let placed_busy = placed.busy();
        let close = self.act(cx, |v, window, cx| {
            if v.may_close(window, cx) {
                v.close(cx);
            }
        });
        let body = match &overview {
            None => div().p(u(10.)).child(match &error {
                Some(e) => ui::alert(&p, Tone::Trouble, e.clone()),
                None => ui::note(&p, "Reading the library..."),
            }),
            Some(o) => div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .p(u(8.))
                .gap(u(6.))
                .child(self.header(o, error.as_deref(), &sync, busy, &p, cx))
                .children(review)
                .when(!self.inbox.open && !self.show_overview && !self.show_problems && self.creation.is_none(), |d| {
                    d.child(match self.tab {
                        Tab::Placement => self.placement(
                            placed_overview.as_ref().unwrap_or(o),
                            placed_busy,
                            window.viewport_size().height < u(520.),
                            &p,
                            cx,
                        ),
                        Tab::Files | Tab::System => div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .gap(u(8.))
                            .child(self.list(o, busy, &p, cx))
                            .child(self.detail(o, busy, window.viewport_size(), &p, cx)),
                    })
                }),
        };
        let tabs = Self::segments(
            &p,
            "lib-tab",
            [(Tab::Placement, "Placement"), (Tab::Files, "Files"), (Tab::System, "System texts")].into_iter().map(|(tab, name)| {
                (name.into(), self.tab == tab && !self.inbox.open, self.act(cx, move |v, w, cx| v.change_tab(tab, w, cx)))
            }),
            true,
        );
        let frame = ui::frame_with_controls(&p, "library", "Library", u(1240.), close, body, tabs).h(u(1080.)).relative();
        let frame = frame.on_action(cx.listener(Self::save));
        if let Some(ask) = self.ask.clone() {
            if matches!(ask, Ask::Audience(..) | Ask::AudienceRefused(_)) {
                let question = self.question(ask, &p, cx);
                let body = div()
                    .flex()
                    .flex_col()
                    .gap(u(8.))
                    .p(u(10.))
                    .children(question.body.lines().map(|line| ui::note(&p, line.to_owned())))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(u(6.))
                            .child(ui::button("lib-ask-no", &p, "Cancel", true, question.on_no.clone()))
                            .child(ui::primary("lib-ask-yes", &p, question.yes, true, question.on_yes)),
                    );
                return frame.child(self.sheet("lib-ask", &question.title, body, question.on_no, &p));
            }
            return frame.child(self.question(ask, &p, cx).render(&p, "lib-ask"));
        }
        if let Some(creation) = &self.creation {
            return frame.child(self.creation_sheet(creation, busy, &p, cx));
        }
        if let Some(browser) = self.folder_browser_sheet(&p, cx) {
            return frame.child(browser);
        }
        frame.children(overview.as_ref().and_then(|o| {
            if self.show_overview {
                Some(self.overview_sheet(placed_overview.as_ref().unwrap_or(o), window.viewport_size().width, &p, cx))
            } else if self.show_problems {
                Some(self.problems_sheet(o, error.as_deref(), &sync, &p, cx))
            } else {
                None
            }
        }))
    }
}

impl LibraryPanel {
    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn demo_creation(&mut self, label: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.start_creation(true, true, window, cx);
        self.new_skill.update(cx, |field, cx| field.set_value(label, window, cx));
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn demo_split(&mut self, cx: &mut Context<Self>) {
        self.editor_view = EditorView::Split;
        cx.notify();
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn demo_except(&mut self, cx: &mut Context<Self>) {
        self.placement_scroll.scroll_to_bottom();
        self.toggle_menu("lib-except-skill-review", cx);
    }

    fn change_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        if self.accepting() {
            return;
        }
        if self.inbox.open {
            self.inbox.close();
            cx.notify();
        }
        if tab == self.tab {
            return;
        }
        let o = self.library.read(cx).overview.as_ref();
        let pick = match tab {
            Tab::Placement => None,
            Tab::Files => o.and_then(|o| {
                o.instructions
                    .first()
                    .map(|i| Sel::Instructions(i.name.clone()))
                    .or_else(|| o.skills.first().map(|s| Sel::Skill(s.name.clone())))
            }),
            Tab::System => o.and_then(|o| shown_system(o).next()).map(|s| Sel::System(s.name.clone())),
        };
        if let Some(pick) = pick {
            self.select(pick, window, cx);
        } else if self.dirty(cx) {
            self.ask = Some(Ask::Discard(Next::Tab(tab)));
            cx.notify();
        } else {
            self.go(Next::Tab(tab), window, cx);
        }
    }

    fn header(&self, o: &Overview, error: Option<&str>, sync: &SyncState, busy: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let problems = self.problems(o, error, sync);
        let waiting = o.pending_removals || o.places.iter().any(|place| matches!(place.status.as_str(), "missing" | "behind"));
        let state = if busy {
            ui::badge(p, Some(p.info), "Laying out…")
        } else if !problems.is_empty() {
            return self.header_with_status(
                o,
                busy,
                p,
                cx,
                ui::button(
                    "lib-problems",
                    p,
                    if problems.len() == 1 { "1 problem ▸".into() } else { format!("{} problems ▸", problems.len()) },
                    true,
                    self.act(cx, |v, _, cx| v.show_layout_problems(cx)),
                ),
            );
        } else if let Some(pending) = &o.removal_confirmation {
            ui::badge(p, Some(p.attention), if pending.replacement { "Replacement pending" } else { "Layout paused" })
        } else if !o.found {
            ui::badge(p, None, "Folder missing")
        } else if waiting {
            ui::badge(p, Some(p.attention), "Layout pending")
        } else {
            ui::badge(p, Some(p.ok), "All up to date")
        };
        let state = match sync {
            SyncState::Synced(report) => state.id("lib-layout-status").tip(self.tips, p, vec![report.said().into()]).into_any_element(),
            _ => state.into_any_element(),
        };
        self.header_with_status(o, busy, p, cx, state)
    }

    fn header_with_status(&self, o: &Overview, busy: bool, p: &Palette, cx: &Context<Self>, status: impl IntoElement) -> Div {
        let offer = self.offer.as_ref().map(|d| {
            let restore = d.clone();
            div()
                .flex()
                .items_center()
                .gap(u(6.))
                .child(div().flex_1().min_w_0().child(ui::alert(
                    p,
                    Tone::Attention,
                    format!("{} has text not saved from when the window last went.", d.entry.name()),
                )))
                .child(ui::button(
                    "lib-draft-restore",
                    p,
                    "Restore",
                    !busy,
                    self.act(cx, move |v, window, cx| v.guard(Next::Restore(restore.clone()), window, cx)),
                ))
                .child(ui::button("lib-draft-drop", p, "Throw away", true, self.act(cx, |v, _, cx| v.drop_offer(cx))))
        });
        div()
            .flex()
            .flex_col()
            .gap(u(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(6.))
                    .child(div().flex_none().text_color(p.text_dim).child("Library folder"))
                    .child(ui::well(p, ui::target_path(p, self.scope_host.session_paths(), &o.root)).flex_1().id("lib-root").tip(
                        self.tips,
                        p,
                        vec![self.scope_host.session_paths().full_display(&o.root).into_owned().into()],
                    ))
                    .child(ui::button(
                        "lib-open",
                        p,
                        "Open",
                        !self.models.host.session_paths().is_guest() && (o.found || (o.is_default && o.source_problem.is_none())),
                        self.act(cx, |v, _, cx| v.library.update(cx, |l, cx| l.open_folder(None, cx))),
                    ))
                    .child(ui::button(
                        "lib-change",
                        p,
                        "Change...",
                        !busy && !self.models.host.session_paths().is_guest(),
                        self.act(cx, |v, window, cx| v.pick_folder("The library's folder", window, cx, Next::Source)),
                    ))
                    .child(ui::button(
                        "lib-default",
                        p,
                        "Default",
                        !busy && !o.is_default && !self.models.host.session_paths().is_guest(),
                        self.act(cx, |v, window, cx| v.guard(Next::Source(String::new()), window, cx)),
                    ))
                    .child(status)
                    .child(self.review_control(p, cx)),
            )
            .children(o.source_problem.as_ref().map(|problem| {
                let said = self.scope_host.session_paths().display_message(problem);
                if o.unfinished_write {
                    return self.unfinished_write(&said, busy, p, cx);
                }
                self.short_text_tipped(
                    "lib-source-problem",
                    said.into_owned(),
                    self.scope_host.session_paths().full_display(problem).into_owned().into(),
                    Some(p.error),
                    p,
                )
                .into_any_element()
            }))
            .children(o.removal_confirmation.as_ref().filter(|_| !self.models.host.session_paths().is_guest()).map(|pending| {
                let token = pending.token.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(u(6.))
                    .child(ui::badge(p, Some(p.attention), if pending.replacement { "Source changed" } else { "Paused" }))
                    .child(self.short_text("lib-paused-message", pending.message.clone(), Some(p.attention), p))
                    .child(ui::button(
                        "lib-confirm-layout",
                        p,
                        if pending.replacement { "Confirm replacement" } else { "Confirm removal" },
                        !busy,
                        self.act(cx, move |v, _, cx| v.library.update(cx, |l, cx| l.confirm_layout(&token, cx))),
                    ))
            }))
            .when(!o.found && o.source_problem.is_none(), |d| {
                d.child(ui::note(
                    p,
                    "The folder is not there yet: nothing is laid out until it is. Writing instructions or a new skill makes it.",
                ))
            })
            .children(offer)
    }

    /// What paused layout, in full: the way out is in the words, so they wrap,
    /// and scroll past what a small window can spare.
    fn unfinished_write(&self, said: &str, busy: bool, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let text = div().text_color(p.error).child(incoming::wrap(said)).debug_selector(|| "lib-source-problem-text".into());
        let text = div()
            .flex_1()
            .min_w_0()
            .child(ui::scroll("lib-source-problem-scroll", p, div().max_h(u(100.)).child(text)))
            .debug_selector(|| "lib-source-problem".into());
        div()
            .flex()
            .flex_none()
            .items_start()
            .gap(u(6.))
            .child(text)
            // A pass finishes the write, then lays out.
            .child(ui::button(
                "lib-try-again",
                p,
                "Try again",
                !busy,
                self.act(cx, |v, _, cx| v.library.update(cx, |l, cx| l.sync_now(cx))),
            ))
            .into_any_element()
    }

    /// A file's row: its name, what it is and, on a line of its own, the one
    /// place it runs in.
    fn line(
        &self,
        id: String,
        (label, details, only): (String, String, Option<&'static str>),
        sel: Sel,
        flag: Option<&str>,
        p: &Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let chosen = self.selected.as_ref() == Some(&sel);
        let selector = id.clone();
        let small = |text: String| div().truncate().font_weight(FontWeight::NORMAL).text_size(u(11.)).child(text);
        ui::list::row(p, chosen)
            .h(u(if only.is_some() { 56. } else { 38. }))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().child(label.clone()))
                    .child(small(details.clone()))
                    .children(only.map(|only| {
                        let selector = format!("{id}-only");
                        small(only.into()).debug_selector(move || selector)
                    })),
            )
            .id(SharedString::from(id))
            .selector(move || selector.clone())
            .focusable()
            .tab_stop(true)
            .focus(|style| style.bg(p.raise))
            .tip(self.tips, p, [label, details].into_iter().chain(only.map(str::to_owned)).map(Into::into).collect())
            .children(flag.map(|f| ui::badge(p, Some(p.attention), f.to_owned())))
            .on_click({
                let act = self.act(cx, move |v, window, cx| v.select(sel.clone(), window, cx));
                move |_, window, cx| act(window, cx)
            })
            .into_any_element()
    }

    fn short_text(&self, id: impl Into<SharedString>, label: String, color: Option<Hsla>, p: &Palette) -> Stateful<Div> {
        self.short_text_tipped(id, label.clone(), label.into(), color, p)
    }

    fn short_text_tipped(
        &self,
        id: impl Into<SharedString>,
        label: String,
        tip: SharedString,
        color: Option<Hsla>,
        p: &Palette,
    ) -> Stateful<Div> {
        div().id(id.into()).flex_1().min_w_0().truncate().when_some(color, |d, color| d.text_color(color)).child(label).tip(
            self.tips,
            p,
            vec![tip],
        )
    }

    fn source_list(&self, id: &str, p: &Palette, content: impl IntoElement, handle: Option<&ScrollHandle>) -> Div {
        let list = ui::scroll(SharedString::from(id.to_owned()), p, div().size_full().child(content));
        let list = match handle {
            Some(handle) => list.tracked(handle),
            None => list,
        };
        ui::inset(p, list).w(relative(0.27)).max_w(u(262.)).flex_none()
    }

    fn problems(&self, o: &Overview, error: Option<&str>, sync: &SyncState) -> Vec<String> {
        let mut problems = o.settings_problems.clone();
        problems.extend(o.not_removed.iter().cloned());
        problems.extend(scopes::instruction_ties(o));
        problems.extend(o.source_problem.iter().cloned());
        problems.extend(o.old_instructions.iter().map(|old| format!("The old instructions file at {old} is unused.")));
        problems.extend(o.system_aside.iter().map(|path| format!("System text set aside at {path}.")));
        problems
            .extend(o.overridden.iter().map(|account| format!("codex/{account} reads AGENTS.override.md in place of its account file.")));
        problems.extend(o.places.iter().filter_map(|place| {
            let problem =
                place.problem.as_deref().or_else(|| (place.status == "taken").then_some("This destination holds a file of your own."))?;
            Some(format!("{} · {problem}", place.dest))
        }));
        problems.extend(o.instructions.iter().filter_map(|i| Some(format!("{} · {}", i.name, i.problem.as_ref()?))));
        problems.extend(o.skills.iter().filter_map(|s| Some(format!("{} · {}", s.name, s.problem.as_ref()?))));
        problems.extend(o.system.iter().filter_map(|s| Some(format!("{} · {}", s.name, s.problem.as_ref()?))));
        problems.extend(o.not_removed.iter().cloned());
        problems.extend(error.map(str::to_owned));
        if let SyncState::Failed(problem) = sync {
            problems.push(problem.clone());
        }
        problems.sort();
        problems.dedup();
        problems
    }

    fn problems_sheet(&self, o: &Overview, error: Option<&str>, sync: &SyncState, p: &Palette, cx: &Context<Self>) -> Div {
        let close = self.act(cx, |v, _, cx| {
            v.show_problems = false;
            cx.notify();
        });
        let paths = self.scope_host.session_paths();
        let body = div().flex().flex_col().gap(u(5.)).p(u(10.)).children(self.problems(o, error, sync).into_iter().enumerate().map(
            |(i, problem)| {
                ui::alert(p, Tone::Attention, paths.display_message(&problem).into_owned())
                    .id(SharedString::from(format!("lib-layout-problem-{i}")))
                    .tip(self.tips && paths.is_guest(), p, vec![paths.full_display(&problem).into_owned().into()])
            },
        ));
        self.sheet("lib-problem-list", "Layout problems", body, close, p)
    }

    fn sheet(&self, id: &str, title: &str, content: Div, close: OnClick, p: &Palette) -> Div {
        div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().px(u(22.)).bg(ui::scrim(p)).occlude().child(
            ui::frame(
                p,
                id,
                title.to_owned(),
                u(1100.),
                close,
                ui::scroll(SharedString::from(format!("{id}-scroll")), p, div().flex_1().min_h_0().child(content)),
            )
            .h(relative(0.84)),
        )
    }

    fn list(&self, o: &Overview, busy: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let heading = |label: &str| ui::list::heading(p, label.to_owned());
        let new_row = |id: &str, label: &'static str, skill: bool| {
            div().px(u(4.)).py(u(2.)).child(ui::button(
                id,
                p,
                label,
                !busy && o.source_problem.is_none(),
                self.act(cx, move |v, w, cx| v.start_creation(skill, false, w, cx)),
            ))
        };
        let mut col = div().flex().flex_col().pb(u(6.));
        if self.tab == Tab::System {
            col = col.child(heading("System texts"));
            for s in shown_system(o) {
                let flag = match s.state.as_str() {
                    "library" => Some("yours"),
                    "broken" => Some("!"),
                    _ => None,
                };
                col = col.child(self.line(
                    format!("lib-sys-{}", s.name),
                    (s.name.clone(), s.state_words(), s.runs_on().only()),
                    Sel::System(s.name.clone()),
                    flag,
                    p,
                    cx,
                ));
            }
        } else {
            col = col.child(heading("Instructions"));
            for i in &o.instructions {
                let flag = i.problem.as_ref().map(|_| "!");
                let details = i.problem.as_deref().filter(|_| i.description.is_empty()).unwrap_or(&i.description);
                let details = if details.is_empty() { "Instructions" } else { details };
                col = col.child(self.line(
                    format!("lib-ins-{}", i.name),
                    (i.name.clone(), details.into(), i.runs_on.only()),
                    Sel::Instructions(i.name.clone()),
                    flag,
                    p,
                    cx,
                ));
            }
            col = col.child(new_row("lib-new-ins", "New instructions…", false)).child(heading("Skills"));
            for s in &o.skills {
                let flag = s.problem.as_ref().map(|_| "!");
                let details = s.problem.as_deref().filter(|_| s.description.is_empty()).unwrap_or(&s.description);
                let details = if details.is_empty() { "Skill" } else { details };
                col = col.child(self.line(
                    format!("lib-skill-{}", s.name),
                    (s.name.clone(), details.into(), s.runs_on.only()),
                    Sel::Skill(s.name.clone()),
                    flag,
                    p,
                    cx,
                ));
            }
            col = col.child(new_row("lib-new-skill", "New skill…", true));
        }
        self.source_list("lib-list", p, col, None)
    }

    fn creation_sheet(&self, setup: &Creation, busy: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let skill = setup.skill;
        let field = if skill { &self.new_skill } else { &self.new_instructions };
        let slot_taken = setup.account_file_slot_taken(self.library.read(cx).overview.as_ref());
        let forbidden = setup.folder_forbidden();
        let close = self.act(cx, |v, _, cx| {
            v.creation = None;
            cx.notify();
        });
        let create = ui::primary(
            "lib-create",
            p,
            if setup.placement.is_some() && !slot_taken && !forbidden { "Create and place here" } else { "Create" },
            !busy && !field.read(cx).value().trim().is_empty(),
            self.act(cx, move |v, w, cx| v.create(skill, w, cx)),
        )
        .when(!busy && !field.read(cx).value().trim().is_empty(), |d| d.focusable().tab_stop(true).focus(|style| style.bg(p.raise)));
        let body = div()
            .flex()
            .flex_col()
            .p(u(10.))
            .gap(u(8.))
            .child(div().flex().items_center().gap(u(8.)).child("Name").child(ui::field(p, Input::new(field).appearance(false)).flex_1()))
            .child(choice_row(p, "Written for").children(Role::ALL.map(|role| {
                let next = setup.audience.flipped(role);
                ui::check(
                    &format!("lib-create-{}", role.key()),
                    p,
                    role.label(),
                    setup.audience.has(role),
                    !busy && next.is_some(),
                    self.act(cx, move |v, _, cx| {
                        if let Some((setup, next)) = v.creation.as_mut().zip(next) {
                            setup.audience = next;
                            cx.notify();
                        }
                    }),
                )
                .when(!busy && next.is_some(), |d| d.focusable().tab_stop(true).focus(|style| style.bg(p.raise)))
            })))
            .child(choice_row(p, "Runs on").children(self.place_boxes("lib-create-runs", setup.runs_on, busy, p, cx, |v, next, cx| {
                if let Some(setup) = v.creation.as_mut() {
                    setup.runs_on = next;
                    cx.notify();
                }
            })))
            .child(ui::note(p, ONE_PLACE))
            .when_some(setup.placement.as_ref(), |d, (scope, folder)| {
                let location = folder
                    .as_ref()
                    .map_or_else(|| scope.label(), |f| format!("{} · {}", self.models.host.session_paths().leaf(f), scope.label()));
                d.child(ui::note(
                    p,
                    if forbidden {
                        setup.runs_on.qualify("Placement · Doesn't run here")
                    } else if slot_taken {
                        format!("{} already has a choice. Select the new file in Placement after creating it.", scope.label())
                    } else {
                        format!("Placement · {location}")
                    },
                ))
            })
            .children(
                self.library
                    .read(cx)
                    .error
                    .as_ref()
                    .map(|error| self.short_text("lib-create-error", error.clone(), Some(p.error), p).flex_none()),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(u(6.))
                    .child(ui::button("lib-create-cancel", p, "Cancel", !busy, close.clone()))
                    .child(create),
            );
        div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().bg(ui::scrim(p)).occlude().child(ui::frame(
            p,
            "lib-create-sheet",
            if skill { "New skill" } else { "New instructions" },
            u(520.),
            close,
            body,
        ))
    }

    fn detail(&self, o: &Overview, busy: bool, viewport: gpui::Size<gpui::Pixels>, p: &Palette, cx: &Context<Self>) -> Div {
        let info: AnyElement = match self.selected.clone() {
            None => {
                ui::note(p, if self.tab == Tab::System { "Choose a system text." } else { "Choose or create a file." }).into_any_element()
            }
            Some(Sel::Instructions(name)) => match o.instructions.iter().find(|i| i.name == name) {
                Some(i) => self
                    .file_info(
                        Entry::Instructions(name),
                        FileInfo {
                            description: &i.description,
                            problem: i.problem.as_deref(),
                            audience: i.audience,
                            runs_on: i.runs_on,
                            reach: &i.accounts,
                        },
                        busy,
                        p,
                        cx,
                    )
                    .into_any_element(),
                None => ui::note(p, "Not in the library any more.").into_any_element(),
            },
            Some(Sel::Skill(name)) => match o.skills.iter().find(|s| s.name == name) {
                Some(s) => self
                    .file_info(
                        Entry::Skill(name),
                        FileInfo {
                            description: &s.description,
                            problem: s.problem.as_deref(),
                            audience: s.audience,
                            runs_on: s.runs_on,
                            reach: &s.accounts,
                        },
                        busy,
                        p,
                        cx,
                    )
                    .into_any_element(),
                None => ui::note(p, "Not in the library any more.").into_any_element(),
            },
            Some(Sel::System(name)) => match o.system.iter().find(|s| s.name == name) {
                Some(s) => self.system_info(s, busy, p, cx).into_any_element(),
                None => ui::note(p, "Not a system text of this Luna.").into_any_element(),
            },
            Some(Sel::Folder(_)) => div().into_any_element(),
        };
        let Some(editor) = self.editor.clone() else {
            return div().flex_1().min_w_0().child(ui::scroll("lib-detail", p, div().size_full().child(info)));
        };
        let doc = editor.read(cx);
        let (kind, said) = doc.status(cx);
        let (dirty, saving, loaded, conflict) = (doc.dirty(cx), doc.saving, doc.file.is_some(), doc.conflict.is_some());
        let state = doc.state.clone();
        let built_in = match (&self.compare, &self.selected) {
            (Some((name, Ok(comparison))), Some(Sel::System(selected))) if name == selected => Some(&comparison.luna),
            _ => None,
        };
        let files = self.tab == Tab::Files;
        let short_split = files && self.editor_view == EditorView::Split && viewport.height < u(520.);
        let stack = viewport.width < u(790.) && (built_in.is_some() || !short_split);
        let preview = (files && loaded && self.editor_view != EditorView::Source).then(|| {
            let image = std::sync::Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                include_bytes!("../../../../icons/32x32.png").to_vec(),
            ));
            TextView::markdown("lib-markdown", doc.text(cx))
                .markdown_extensions(MarkdownExtensions::default().frontmatter())
                .plugin(FrontmatterPlugin::new())
                // Previewing a file must not read its image paths or open its links.
                .image_source(move |_| gpui::ImageSource::Image(image.clone()))
                .on_link_click(|_, _, _, _| {})
        });
        let source = doc.file.as_ref().map(|f| f.path.clone());
        let paths = self.scope_host.session_paths();
        let text = paths.display_message(&said).into_owned();
        let status = match kind {
            StatusKind::Plain if source.as_ref() == Some(&said) => ui::note(p, "Up to date"),
            StatusKind::Plain => ui::note(p, text),
            StatusKind::Working => ui::alert(p, Tone::Working, text),
            StatusKind::Attention => ui::alert(p, Tone::Attention, text),
            StatusKind::Trouble => ui::alert(p, Tone::Trouble, text),
            StatusKind::Done => ui::alert(p, Tone::Done, text),
        }
        .id("lib-editor-status-text")
        .tip(self.tips && paths.is_guest(), p, vec![said.into()]);
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(u(6.))
            // What the file is, which scrolls and gives way first where the
            // window is short, so that the editor keeps its room and Save
            // stays in the window under it.
            .child(
                ui::scroll("lib-detail", p, div().flex_shrink(1.).max_h(u(if short_split { 80. } else { 250. })).child(info))
                    .tracked(&self.detail_scroll),
            )
            .when(files, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(u(5.))
                        .child(Self::segments(
                            p,
                            "lib-editor-view",
                            [(EditorView::Source, "Source"), (EditorView::Split, "Split"), (EditorView::Preview, "Preview")]
                                .into_iter()
                                .map(|(mode, label)| {
                                    (
                                        label.into(),
                                        self.editor_view == mode,
                                        self.act(cx, move |v, _, cx| {
                                            v.editor_view = mode;
                                            cx.notify();
                                        }),
                                    )
                                }),
                            loaded,
                        ))
                        .child(
                            ui::button(
                                "lib-reload",
                                p,
                                "Reload",
                                (loaded || doc.error.is_some()) && !saving,
                                self.act(cx, move |v, w, cx| {
                                    if v.ask.is_none()
                                        && let Some(selected) = v.selected.clone()
                                    {
                                        v.guard(Next::Select(selected), w, cx);
                                    }
                                }),
                            )
                            .when((loaded || doc.error.is_some()) && !saving, |d| {
                                d.focusable().tab_stop(true).focus(|style| style.bg(p.raise))
                            }),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(u(80.))
                    .gap(u(8.))
                    .when(stack && (built_in.is_some() || preview.is_some()), |d| d.flex_col().gap(u(4.)))
                    .when(!files || self.editor_view != EditorView::Preview, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .gap(u(3.))
                                .children(source.map(|path| {
                                    self.short_text_tipped(
                                        "lib-editor-path",
                                        paths.display(&path).into_owned(),
                                        paths.full_display(&path).into_owned().into(),
                                        Some(p.text_dim),
                                        p,
                                    )
                                    .flex_none()
                                }))
                                .child(
                                    ui::inset(p, Editor::new(&state).h_full().bg(p.well).disabled(!loaded))
                                        .min_h_0()
                                        .flex_1()
                                        .p(u(3.))
                                        .id("lib-source-content")
                                        .debug_selector(|| "lib-source-content".into()),
                                ),
                        )
                    })
                    .children(preview.map(|preview| {
                        ui::inset(p, ui::scroll("lib-markdown-scroll", p, div().h_full().p(u(5.)).child(preview)))
                            .min_w_0()
                            .min_h_0()
                            .flex_1()
                            .id("lib-preview-content")
                            .debug_selector(|| "lib-preview-content".into())
                    }))
                    .children(built_in.map(|text| {
                        div().flex().flex_col().min_w_0().min_h_0().gap(u(3.)).flex_1().child(ui::note(p, "Luna's own · read-only")).child(
                            ui::inset(p, ui::scroll("lib-luna-text", p, div().h_full().p(u(5.)).child(text.clone()))).min_h_0().flex_1(),
                        )
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(6.))
                    .child(div().flex_1().min_w_0().child(status))
                    .when(conflict && !files, |d| {
                        d.child(ui::button(
                            "lib-reload",
                            p,
                            "Reload",
                            !saving,
                            self.act(cx, |v, window, cx| {
                                if let Some(e) = &v.editor {
                                    e.update(cx, |e, cx| e.reload(window, cx));
                                }
                            }),
                        ))
                    })
                    .when(conflict, |d| {
                        d.child(ui::button(
                            "lib-overwrite",
                            p,
                            "Overwrite",
                            !saving && !busy && o.source_problem.is_none(),
                            self.act(cx, |v, _, cx| {
                                if let Some(e) = &v.editor {
                                    e.update(cx, |e, cx| e.overwrite(cx));
                                }
                            }),
                        ))
                    })
                    .child(ui::primary(
                        "lib-save",
                        p,
                        if saving { "Saving..." } else { "Save" },
                        dirty && !saving && !busy && o.source_problem.is_none(),
                        self.act(cx, |v, _, cx| {
                            if let Some(e) = &v.editor {
                                e.update(cx, |e, cx| e.save(cx));
                            }
                        }),
                    )),
            )
    }

    /// The entry's name onto the clipboard, to name it in a chat.
    fn copy_name(&self, entry: &Entry, cx: &mut Context<Self>) {
        let written = self.models.host.write_clipboard_text(entry.name().to_owned());
        cx.background_spawn(async move {
            if let Err(e) = written.await {
                log::warn!("copy a library entry's name: {e}");
            }
        })
        .detach();
    }

    /// An entry's name with its copy button, and Rename beside it or the
    /// field renaming it.
    fn title_row(&self, entry: &Entry, extra: Vec<AnyElement>, busy: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let row = div().flex().flex_wrap().items_center().gap(u(6.));
        if let Some((renamed, field)) = &self.renaming
            && renamed == entry
        {
            return row
                .child(div().w(u(240.)).child(ui::field(p, Input::new(field).appearance(false))))
                .child(ui::primary("lib-rename-ok", p, "Rename", !busy, self.act(cx, |v, window, cx| v.commit_rename(window, cx))))
                .child(ui::button(
                    "lib-rename-cancel",
                    p,
                    "Cancel",
                    true,
                    self.act(cx, |v, _, cx| {
                        v.renaming = None;
                        cx.notify();
                    }),
                ));
        }
        let (copy, rename, delete) = (entry.clone(), entry.clone(), entry.clone());
        row.child(self.short_text("lib-file-name", entry.name().to_owned(), None, p).font_weight(FontWeight::BOLD))
            .child(ui::button("lib-copy-name", p, "Copy name", true, self.act(cx, move |v, _, cx| v.copy_name(&copy, cx))))
            .child(ui::button(
                "lib-rename",
                p,
                "Rename",
                !busy,
                self.act(cx, move |v, window, cx| v.start_rename(rename.clone(), window, cx)),
            ))
            .children(extra)
            .child(ui::button(
                "lib-delete",
                p,
                "Delete...",
                !busy,
                self.act(cx, move |v, window, cx| v.guard(Next::Delete(delete.clone()), window, cx)),
            ))
    }

    /// Add folder...: one picked in the system's picker, listed and picked.
    pub(crate) fn add_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_folder("Give skills to the sessions Luna starts in a folder", window, cx, Next::AddFolder);
    }

    fn file_info(&self, entry: Entry, file: FileInfo<'_>, busy: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let extra = match &entry {
            Entry::Skill(name) => {
                let name = name.clone();
                vec![
                    ui::button(
                        "lib-open-skill",
                        p,
                        "Open folder",
                        !self.models.host.session_paths().is_guest(),
                        self.act(cx, move |v, _, cx| v.library.update(cx, |l, cx| l.open_folder(Some(&name), cx))),
                    )
                    .into_any_element(),
                ]
            }
            _ => Vec::new(),
        };
        let scope = file.reach.iter().find(|selector| !selector.starts_with('!')).cloned();
        let folders: Vec<_> = self
            .library
            .read(cx)
            .overview
            .iter()
            .flat_map(|o| &o.folders)
            .filter(|f| matches!(entry, Entry::Skill(_)) && f.skills.contains_key(entry.name()))
            .collect();
        let reach = if folders.is_empty() {
            describe(file.reach)
        } else {
            let names = folders.iter().map(|f| self.models.host.session_paths().leaf(&f.path)).collect::<Vec<_>>().join(", ");
            format!("Everywhere · {} · Folder settings in {names}", describe(file.reach))
        };
        let reach = file.runs_on.qualify(reach);
        let placed = entry.clone();
        let target = Next::Placement {
            folder: folders.first().filter(|_| scope.is_none()).map(|f| f.path.clone()),
            scope: scope.unwrap_or_else(|| Scope::All.key()),
        };
        let kind = match entry {
            Entry::Skill(_) => "Skill",
            _ if file.audience.every() => "Account instructions",
            _ => "Session instructions",
        };
        div()
            .flex()
            .flex_col()
            .gap(u(6.))
            .child(self.title_row(&entry, extra, busy, p, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(6.))
                    .child(ui::badge(p, None, kind))
                    .child(self.short_text("lib-file-reach", reach, Some(p.text_dim), p))
                    .child(
                        ui::Button::new("lib-open-placement", "Open Placement")
                            .small()
                            .flat()
                            .on_click_rc(self.act(cx, move |v, w, cx| v.guard(target.clone(), w, cx)))
                            .render(p)
                            .focusable()
                            .tab_stop(true)
                            .focus(|style| style.bg(p.raise)),
                    ),
            )
            .when_some(file.problem, |d, problem| d.child(ui::alert(p, Tone::Attention, problem.to_owned())))
            .when(!file.description.is_empty(), |d| {
                d.child(self.short_text("lib-description", file.description.to_owned(), Some(p.text_dim), p).flex_none())
            })
            .child(
                ui::card(p)
                    .gap(u(4.))
                    .child(choice_row(p, "Written for").child(self.audience_boxes(&entry, file.audience, file.reach, busy, p, cx)))
                    .child(ui::note(
                        p,
                        match entry {
                            Entry::Skill(_) => "Sessions of the other roles have this skill switched off at start.",
                            _ if file.audience.every() => "All roles use the account file chosen in Placement.",
                            _ => "Luna adds this file when sessions of these roles start.",
                        },
                    ))
                    .child(ui::fade(p))
                    .child(
                        choice_row(p, "Runs on")
                            .id("lib-runs-on")
                            .debug_selector(|| "lib-runs-on".into())
                            .track_focus(&self.runs_focus)
                            .rounded(u(4.))
                            .focus(|style| style.bg(p.raise))
                            .children(self.place_boxes("lib-runs-on", file.runs_on, busy, p, cx, move |v, next, cx| {
                                v.library.update(cx, |l, cx| l.set_runs_on(&placed, next, cx)).detach()
                            })),
                    )
                    .child(ui::note(p, ONE_PLACE)),
            )
    }

    fn system_info(&self, s: &super::SystemText, busy: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let yours = s.yours();
        let (compare, reset) = (s.name.clone(), s.name.clone());
        let compared = self.compare.as_ref().filter(|(n, _)| *n == s.name).map(|(_, c)| c.clone());
        let shown = compared.is_some();
        let mut d = div()
            .flex()
            .flex_col()
            .gap(u(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(6.))
                    .child(self.short_text("lib-system-name", s.name.clone(), None, p).font_weight(FontWeight::BOLD))
                    .child(ui::badge(
                        p,
                        None,
                        match s.name.as_str() {
                            "environment" => "Environment text",
                            "note" => "Note",
                            _ => "Role text",
                        },
                    ))
                    .child(ui::button(
                        "lib-compare",
                        p,
                        if shown { "Hide Luna's" } else { "Compare with Luna's" },
                        yours,
                        self.act(cx, move |v, _, cx| v.compare_with_luna(compare.clone(), cx)),
                    ))
                    .child(ui::button(
                        "lib-reset",
                        p,
                        "Back to Luna's...",
                        yours && !busy,
                        self.act(cx, move |v, window, cx| v.guard(Next::Reset(reset.clone()), window, cx)),
                    )),
            )
            .children(s.runs_on().only().map(|only| ui::note(p, only)))
            .child(ui::note(p, s.what()))
            .child(if s.state == "broken" { ui::alert(p, Tone::Attention, s.state_words()) } else { ui::note(p, s.state_words()) });
        match compared {
            Some(Err(e)) => d = d.child(ui::alert(p, Tone::Trouble, e)),
            Some(Ok(c)) if c.yours.as_ref() == Some(&c.luna) => {
                d = d.child(ui::note(p, "Both texts are identical."));
            }
            _ => {}
        }
        d
    }

    fn question(&self, ask: Ask, _p: &Palette, cx: &Context<Self>) -> Confirm {
        let (title, body, yes) = match &ask {
            Ask::Delete(Entry::Skill(n)) => (
                "Take the skill out",
                format!(
                    "Moves {n} out of the library into Luna's backups, and takes its copies out wherever they are still exactly as Luna wrote them."
                ),
                "Take out",
            ),
            Ask::Delete(entry) => (
                "Take the instructions out",
                format!(
                    "Moves {} out of the library into Luna's backups. The accounts it went into get the next instructions that take them in, or none.",
                    entry.name()
                ),
                "Take out",
            ),
            Ask::Reset(n) => (
                "Back to Luna's own",
                format!(
                    "Moves your override of {n} out of the library into Luna's backups, kept for 30 days. Luna's own text is served from then on."
                ),
                "Back to Luna's",
            ),
            Ask::Discard(_) => ("Unsaved changes", "The editor has changes not saved. Throw them away?".to_owned(), "Throw away"),
            Ask::Audience(_, _, summary) => ("Change who gets these instructions?", summary.clone(), "Change roles"),
            Ask::AudienceRefused(why) => ("Role change unavailable", why.clone(), "Close"),
        };
        Confirm {
            title: title.into(),
            body: body.into(),
            yes: yes.into(),
            on_yes: self.act(cx, |v, window, cx| v.yes(window, cx)),
            on_no: self.act(cx, |v, _, cx| {
                v.ask = None;
                cx.notify();
            }),
        }
    }
}

impl LibraryPanel {
    pub(crate) fn show_map(&mut self, cx: &mut Context<Self>) {
        self.show_overview = true;
        cx.notify();
    }

    pub(crate) fn show_layout_problems(&mut self, cx: &mut Context<Self>) {
        self.show_problems = true;
        cx.notify();
    }
}

/// What the driver's lines and the tests do as a click would.
#[cfg(any(test, luna_test, feature = "shots"))]
impl LibraryPanel {
    /// The question up answered yes, as its button does.
    pub fn answer_yes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.yes(window, cx);
    }

    /// Rename typed and committed, as its field and button do.
    pub fn rename_to(&mut self, entry: Entry, to: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.start_rename(entry, window, cx);
        if let Some((_, field)) = &self.renaming {
            field.update(cx, |f, cx| f.set_value(to.to_owned(), window, cx));
        }
        self.commit_rename(window, cx);
    }

    /// The editor's Reload or Overwrite, as its buttons do.
    pub fn settle_conflict(&mut self, overwrite: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = self.editor.clone() {
            e.update(cx, |e, cx| if overwrite { e.overwrite(cx) } else { e.reload(window, cx) });
        }
    }

    /// The draft on offer restored, as its button does.
    pub fn restore_offer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.offer.clone() {
            self.guard(Next::Restore(d), window, cx);
        }
    }
}

#[cfg(test)]
impl LibraryPanel {
    pub fn new_skill_field(&self) -> Entity<InputState> {
        self.new_skill.clone()
    }

    pub fn new_instructions_field(&self) -> Entity<InputState> {
        self.new_instructions.clone()
    }

    pub fn previews(&self, role: Role) -> bool {
        self.preview_role == role
    }

    /// A question is up.
    pub fn asking(&self) -> bool {
        self.ask.is_some()
    }

    /// Delete... on the entry picked, as its button does.
    pub fn ask_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = self.selected.as_ref().and_then(Sel::entry) {
            self.guard(Next::Delete(entry), window, cx);
        }
    }

    /// The question up is the discard question.
    pub fn asking_discard(&self) -> bool {
        matches!(self.ask, Some(Ask::Discard(_)))
    }

    pub fn ask_reset(&mut self, name: String, cx: &mut Context<Self>) {
        self.ask = Some(Ask::Reset(name));
        cx.notify();
    }

    /// The system text Luna's own is shown beside.
    pub fn comparing(&self) -> Option<&str> {
        self.compare.as_ref().map(|(n, _)| n.as_str())
    }
}

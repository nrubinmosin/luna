//! The library window (docs/design/library-clarity): everything in it in one
//! list, and beside the list the page of what is picked, which opens with
//! who gets it and holds what changes that. **Check a session** (session.rs)
//! answers the opposite question, and **Review** (incoming.rs) has the edits
//! sessions made.

mod create;
mod folders;
mod front_matter;
mod hooks;
mod incoming;
mod page;
mod places;
mod session;
mod shared;

use super::editor::forget;
use super::gets::{Ask as Session, Env, Item, Kind, Mark, Say, World, cap, system_who};
use super::hooks::{Entry as HookEntry, Hooks, Source};
use super::placement::{AccountFile, Scope, account_files, competing};
use super::shared::{Settled, SharedHooks};
use super::{
    AccountRef, Audience, Draft, EditorDoc, Entry, Library, Overview, Place, PlaceTarget, Role, RunPlace, RunsOn, SyncState, SystemCompare,
    shown_system,
};
use crate::desktop::{Pick, PickKind};
use crate::dialogs::keys::{Keys, Stop};
use crate::environments::{WayIn, start_environment, way_in};
use crate::host::Attachment;
use crate::kit::text::visible;
use crate::kit::{self as ui, Line, MenuItem, OnClick, Tipped, Tone};
use crate::models::{DeliveryChanged, HooksTold, Models, NewEpoch};
use crate::panels::{PanelLayer, Save, ask, cmd};
use crate::scale::u;
use crate::selector::Selector;
use crate::theme::Palette;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Context, Div, Entity, FocusHandle, FontWeight, HighlightStyle, Hsla, InteractiveElement, IntoElement,
    ParentElement, Render, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement, Styled, StyledText, Subscription, WeakEntity,
    Window, anchored, canvas, deferred, div, relative,
};
use gpui_component::input::{InputEvent, InputState};
use serde_json::json;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Under this the list and the page take turns.
const NARROW: f32 = 800.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditorView {
    Source,
    Split,
    Preview,
}

/// The two views beside Review, which is up while `inbox.open`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    Everything,
    Session,
}

/// A group of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Group {
    Instructions,
    Skills,
    Hooks,
    Luna,
}

impl Group {
    pub(crate) const ALL: [Group; 4] = [Group::Instructions, Group::Skills, Group::Hooks, Group::Luna];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Group::Instructions => "instructions",
            Group::Skills => "skills",
            Group::Hooks => "hooks",
            Group::Luna => "luna",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Group::Instructions => "Instructions",
            Group::Skills => "Skills",
            Group::Hooks => "Hooks",
            Group::Luna => "Luna's texts",
        }
    }

    /// What they are, over the group shown by itself.
    fn what(self) -> &'static str {
        match self {
            Group::Instructions => "Text a session reads when it starts",
            Group::Skills => "Folders with know-how, used when needed",
            Group::Hooks => "Commands a CLI runs on an event",
            Group::Luna => "What Luna itself tells a session",
        }
    }
}

/// What is picked in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sel {
    Instructions(String),
    Skill(String),
    System(String),
    /// Equal hooks, by what makes them equal (`hooks::Entry::key`).
    Hook(String),
    /// An account's hooks, for one with none or with a file to put right.
    HooksOf(crate::identity::Target, AccountRef),
    /// One of the Library's own hooks, by its name.
    Shared(String),
}

impl Sel {
    fn of(entry: &Entry) -> Sel {
        match entry {
            Entry::Skill(n) => Sel::Skill(n.clone()),
            Entry::Instructions(n) => Sel::Instructions(n.clone()),
            Entry::System(n) => Sel::System(n.clone()),
        }
    }

    /// The file it has in the editor.
    fn entry(&self) -> Option<Entry> {
        match self {
            Sel::Instructions(n) => Some(Entry::Instructions(n.clone())),
            Sel::Skill(n) => Some(Entry::Skill(n.clone())),
            Sel::System(n) => Some(Entry::System(n.clone())),
            Sel::Hook(_) | Sel::HooksOf(..) | Sel::Shared(_) => None,
        }
    }

    fn group(&self) -> Group {
        match self {
            Sel::Instructions(_) => Group::Instructions,
            Sel::Skill(_) => Group::Skills,
            Sel::System(_) => Group::Luna,
            Sel::Hook(_) | Sel::HooksOf(..) | Sel::Shared(_) => Group::Hooks,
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
    /// A project folder off the list, at its environment and path: as it is
    /// shown, and the skills it has a choice for.
    Folder {
        at: (Option<String>, String),
        shown: String,
        skills: Vec<String>,
    },
    /// What the next pass takes out or replaces, by its token.
    Layout(super::RemovalConfirmation),
    /// Unsaved text in the editor, before what replaces or closes it.
    Discard(Next),
    /// What was typed in the form of a hook, before what closes it.
    DropHook(Next),
}

/// What replaces or closes the editor: each goes through the discard
/// question while the editor has text not saved (`LibraryPanel::guard`).
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    Select(Sel),
    /// A skill, with a folder's choice of accounts open; the folder's
    /// environment by its name, None: This PC.
    Rule(Sel, Option<String>, String),
    /// The window closes.
    Close,
    /// An account's hooks, as Accounts asks for them.
    /// `true`, with the form of a new one.
    HooksOf(crate::identity::Target, AccountRef, bool),
    /// Accounts in the window's place, on this one's page.
    Accounts(crate::identity::Target, AccountRef),
    Rename(Entry, String),
    /// Delete…, Go back to Luna's version…: their own question after.
    Delete(Entry),
    Reset(String),
    /// Another library folder ("": Luna's own).
    Source(String),
    /// The draft kept from before, in the editor again.
    Restore(Draft),
}

/// A window over the panel that asks nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sheet {
    Problems,
    Folders,
}

/// The session **Check a session** is asked about.
#[derive(Default)]
struct Checked {
    account: Option<AccountRef>,
    role: Option<Role>,
    /// Where it runs; None: This PC.
    target: Option<crate::identity::Target>,
    folder: Option<String>,
}

/// One of the list's rows.
struct Row {
    sel: Sel,
    id: String,
    name: String,
    /// What Find looks through beside the name.
    also: String,
    short: String,
    badge: Option<Tone>,
}

/// One line of what to put right, and where that is done.
struct Problem {
    name: String,
    text: String,
    open: Option<Sel>,
}

/// An environment that cannot be asked now.
struct Unread {
    name: String,
    why: &'static str,
    models: Models,
}

impl Unread {
    fn stopped(&self) -> bool {
        self.why == places::STOPPED
    }
}

/// What the library is everywhere, worked out once for each change of it: a
/// key typed in the editor draws the panel too.
struct Shown {
    world: World,
    hooks: Vec<HookEntry>,
    rows: Vec<Row>,
    problems: Vec<Problem>,
    unread: Vec<Unread>,
}

impl Shown {
    fn group(&self, group: Group) -> impl Iterator<Item = &Row> {
        self.rows.iter().filter(move |r| r.sel.group() == group)
    }

    /// Nothing in it of the person's own.
    fn empty(&self) -> bool {
        self.rows.iter().all(|r| r.sel.group() == Group::Luna) && self.world.pc.source_problem.is_none()
    }
}

pub struct LibraryPanel {
    models: Models,
    scope_host: Attachment,
    layer: WeakEntity<PanelLayer>,
    pub library: Entity<Library>,
    hooks: Entity<Hooks>,
    /// The Library's own, for the accounts ticked.
    shared: Entity<SharedHooks>,
    /// The account Accounts asked for the hooks of: a new one is for it, until
    /// something else is picked.
    hooks_of: Option<(crate::identity::Target, AccountRef)>,
    /// Its page goes to its first hook once they are read.
    finding: bool,
    /// Once they are known, the form of a new hook for it.
    adding: bool,
    pub selected: Option<Sel>,
    pub editor: Option<Entity<EditorDoc>>,
    /// What to go to once the editor's text is saved.
    after_save: Option<Next>,
    editor_view: EditorView,
    view: View,
    group: Option<Group>,
    find: Entity<InputState>,
    /// In a narrow window: the page is up, not the list.
    opened: bool,
    /// The folder whose own choice for the skill is open, with its
    /// environment's name.
    rule: Option<(Option<String>, String)>,
    guest_places: places::GuestPlaces,
    folder_browser: Option<folders::FolderBrowser>,
    checked: Checked,
    inbox: incoming::Inbox,
    /// Review's heading, Accept all and the confirmation's Cancel, for the
    /// keyboard to land on as Review opens, the confirmation closes and opens.
    review_focus: FocusHandle,
    accept_all_focus: FocusHandle,
    cancel_focus: FocusHandle,
    rows: RefCell<HashMap<String, FocusHandle>>,
    list_scroll: ScrollHandle,
    page_scroll: ScrollHandle,
    session_scroll: ScrollHandle,
    review_scroll: ScrollHandle,
    tips: bool,
    sheet: Option<Sheet>,
    creation: Option<create::Creation>,
    pub(crate) new_instructions: Entity<InputState>,
    pub(crate) new_skill: Entity<InputState>,
    /// The entry being renamed, and its name field.
    renaming: Option<(Entry, Entity<InputState>)>,
    /// The menu or drop-down list open, by its id.
    menu: Option<String>,
    ask: Option<Ask>,
    /// Luna's own text of a system text beside yours, while it is shown.
    compare: Option<(String, Result<SystemCompare, String>)>,
    /// Text not saved when the window last went (`library_draft`), offered
    /// until it is restored or thrown away.
    pub offer: Option<Draft>,
    cache: RefCell<Option<Rc<Shown>>>,
    library_sub: Subscription,
    _subs: Vec<Subscription>,
}

impl LibraryPanel {
    pub fn new(models: Models, layer: WeakEntity<PanelLayer>, window: &mut Window, cx: &mut Context<Self>) -> LibraryPanel {
        let scope_host = Attachment::capture(&models.host);
        let (host, shared) = (scope_host.clone(), scope_host.clone());
        let library = cx.new(|_| Library::new(host));
        let shared = cx.new(|_| SharedHooks::new(shared));
        let hooks = cx.new(|_| Hooks::new());
        let library_sub = cx.observe_in(&library, window, Self::changed);
        let mut field = |hint: &'static str| cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let (new_instructions, new_skill, find) = (field("work-rules"), field("release-notes"), field("Find"));
        let mut subs = vec![
            cx.observe(&models.shell, |_, _, cx| cx.notify()),
            cx.subscribe_in(&models.core, window, |v, _, _: &NewEpoch, window, cx| v.reload(window, cx)),
            cx.subscribe(&models.core, |v, _, change: &DeliveryChanged, cx| v.delivered(&change.id, cx)),
            cx.subscribe(&models.core, |v, _, _: &HooksTold, cx| v.shared.update(cx, |s, cx| s.load(cx))),
            cx.subscribe(&models.shell, |v, _, _: &crate::TargetsChanged, cx| v.reconcile_places(cx)),
            cx.observe_in(&hooks, window, |v, _, window, cx| {
                v.stale();
                v.find_hooks(window, cx);
                v.settle(window, cx);
                cx.notify();
            }),
            cx.subscribe(&hooks, |v, _, saved: &super::hooks::Saved, cx| v.hook_saved(saved, cx)),
            cx.observe_in(&shared, window, |v, _, window, cx| {
                v.stale();
                v.settle(window, cx);
                cx.notify();
            }),
            cx.subscribe(&shared, |v, _, settled: &Settled, cx| v.shared_settled(settled, cx)),
            cx.subscribe(&find, |_, _, _: &InputEvent, cx| cx.notify()),
        ];
        for (field, skill) in [(&new_instructions, false), (&new_skill, true)] {
            subs.push(cx.subscribe_in(field, window, move |this, _, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) {
                    this.create(skill, window, cx);
                }
                cx.notify();
            }));
        }
        let mut panel = LibraryPanel {
            models,
            scope_host,
            layer,
            library,
            hooks,
            shared,
            hooks_of: None,
            finding: false,
            adding: false,
            selected: None,
            editor: None,
            after_save: None,
            editor_view: EditorView::Source,
            view: View::Everything,
            group: None,
            find,
            opened: false,
            rule: None,
            guest_places: Default::default(),
            folder_browser: None,
            checked: Checked::default(),
            inbox: Default::default(),
            review_focus: cx.focus_handle(),
            accept_all_focus: cx.focus_handle(),
            cancel_focus: cx.focus_handle(),
            rows: Default::default(),
            list_scroll: ScrollHandle::new(),
            page_scroll: ScrollHandle::new(),
            session_scroll: ScrollHandle::new(),
            review_scroll: ScrollHandle::new(),
            tips: false,
            sheet: None,
            creation: None,
            new_instructions,
            new_skill,
            renaming: None,
            menu: None,
            ask: None,
            compare: None,
            offer: None,
            cache: Default::default(),
            library_sub,
            _subs: subs,
        };
        if panel.models.core.read(cx).link().state == crate::dto::LinkState::Up {
            panel.load(cx);
        }
        panel.reconcile_places(cx);
        panel
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Old editors and in-flight work retain the original Library and
        // Attachment. Replace only the browsing model, not an unsaved editor.
        self.inbox = Default::default();
        self.scope_host = Attachment::capture(&self.models.host);
        self.library = cx.new(|_| Library::new(self.scope_host.clone()));
        self.library_sub = cx.observe_in(&self.library, window, Self::changed);
        let host = self.scope_host.clone();
        self.shared.update(cx, |s, cx| s.connect(host, cx));
        self.ask = None;
        self.sheet = None;
        self.renaming = None;
        self.creation = None;
        self.menu = None;
        self.compare = None;
        self.offer = None;
        self.reconcile_places(cx);
        self.load(cx);
        cx.notify();
    }

    /// A chat changed who gets what: read again, whatever is being written stays.
    pub(crate) fn settings_changed(&mut self, cx: &mut Context<Self>) {
        self.library.update(cx, |l, cx| l.load(cx));
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.refresh_incoming(cx);
        self.library.update(cx, |l, cx| l.load(cx));
        self.shared.update(cx, |s, cx| s.load(cx));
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

    /// The library answered.
    fn changed(&mut self, _: Entity<Library>, window: &mut Window, cx: &mut Context<Self>) {
        self.stale();
        self.reconcile_hooks(cx);
        self.settle(window, cx);
        cx.notify();
    }

    fn stale(&self) {
        self.cache.take();
    }

    fn on_scope(&self, scope: &Attachment) -> bool {
        scope.same(&self.scope_host) && scope.ensure_current().is_ok()
    }

    /// What the library is everywhere; None until This PC's is read.
    fn shown(&self, cx: &App) -> Option<Rc<Shown>> {
        let unread = self.unread(cx);
        let same = |s: &Shown| s.unread.iter().map(|u| (&u.name, u.why)).eq(unread.iter().map(|u| (&u.name, u.why)));
        if let Some(shown) = self.cache.borrow().as_ref().filter(|s| same(s)) {
            return Some(shown.clone());
        }
        let library = self.library.read(cx);
        let pc = library.overview.clone()?;
        let envs = self.read_envs(&pc, cx);
        let world = World::new(pc, envs, unread.iter().map(|u| (u.name.clone(), u.why)).collect());
        let hooks = self.hooks.read(cx);
        let shared = self.shared.read(cx);
        let entries = hooks.entries_beside(shared);
        let rows = rows(&world, &entries, shared);
        let problems = problems(&world, &entries, &hooks.sources, shared);
        let shown = Rc::new(Shown { world, hooks: entries, rows, problems, unread });
        *self.cache.borrow_mut() = Some(shown.clone());
        Some(shown)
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

    /// Esc: a question, a list or a dialog goes first, then unsaved text
    /// asks once; the window closes after.
    pub fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        cx.notify();
        if self.stay(window, cx)
            || self.menu.take().is_some()
            || self.review_back(cx)
            || self.folder_browser.take().is_some()
            || self.sheet.take().is_some()
            || self.creation.take().is_some()
            || self.renaming.take().is_some()
            || self.hook_back(window, cx)
            || self.shared_back(window, cx)
        {
            return false;
        }
        if self.dirty(cx) {
            self.ask = Some(Ask::Discard(Next::Close));
            return false;
        }
        true
    }

    /// The question up answered no. The one about unsaved text leaves the text
    /// where it was, and the keyboard with it.
    fn stay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(ask) = self.ask.take() else { return false };
        if matches!(ask, Ask::Discard(_)) {
            self.type_on(window, cx);
        }
        cx.notify();
        true
    }

    /// The keyboard back in the editor. A preview takes none: there the panel
    /// has it, for its keys.
    fn type_on(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        if self.editor_view == EditorView::Preview {
            let layer = self.layer.clone();
            window.defer(cx, move |window, cx| {
                if let Some(layer) = layer.upgrade() {
                    layer.update(cx, |l, cx| l.take_keyboard(window, cx));
                }
            });
        } else {
            editor.read(cx).state.clone().update(cx, |s, cx| s.focus(window, cx));
        }
    }

    /// `next`, which replaces or closes the editor: asked first while the
    /// editor has text not saved.
    pub(crate) fn guard(&mut self, next: Next, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        // The form of a hook is over the panel, and goes with it.
        if matches!(next, Next::Accounts(..)) && self.hooks.read(cx).form.as_ref().is_some_and(|form| form.typed(cx)) {
            self.ask = Some(Ask::DropHook(next));
            cx.notify();
            return;
        }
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
            Next::Rule(sel, env, path) => {
                if self.selected.as_ref() != Some(&sel) {
                    self.show(sel, None, window, cx);
                }
                self.look(View::Everything, cx);
                self.opened = true;
                self.rule = Some((env, path));
            }
            Next::HooksOf(target, account, add) => {
                self.show(Sel::HooksOf(target.clone(), account.clone()), None, window, cx);
                (self.hooks_of, self.finding, self.adding) = (Some((target, account)), true, add);
                self.find_hooks(window, cx);
            }
            Next::Close => self.close(cx),
            Next::Accounts(target, account) => {
                window.defer(cx, move |window, cx| crate::panels::open_account(target, &account, window, cx));
            }
            Next::Rename(entry, to) => self.rename(entry, to, window, cx),
            Next::Delete(entry) => self.ask = Some(Ask::Delete(entry)),
            Next::Reset(name) => self.ask = Some(Ask::Reset(name)),
            Next::Source(path) => {
                let scope = self.scope_host.clone();
                let task = self.library.update(cx, |l, cx| l.set_source(&path, cx));
                // The editor's file was the old library's: nothing of it is
                // left open on the new one.
                cx.spawn_in(window, async move |this, cx| {
                    if task.await {
                        let _ = this.update_in(cx, |v, window, cx| {
                            if v.on_scope(&scope) {
                                v.drop_page(window, cx);
                            }
                        });
                    }
                })
                .detach();
            }
            Next::Restore(draft) => {
                self.offer = None;
                self.look(View::Everything, cx);
                self.show(Sel::of(&draft.entry), Some(draft), window, cx);
            }
        }
        cx.notify();
    }

    /// Nothing picked, nothing in the editor; the list's first is picked in
    /// its place.
    fn drop_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = None;
        self.editor = None;
        self.renaming = None;
        self.menu = None;
        self.compare = None;
        self.rule = None;
        self.opened = false;
        self.settle(window, cx);
        cx.notify();
    }

    /// Something is always picked where there is something to pick.
    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_some() || self.editor.is_some() {
            return;
        }
        let Some(shown) = self.shown(cx) else { return };
        let first = match self.group {
            Some(group) => shown.group(group).next(),
            None if shown.empty() => None,
            None => shown.rows.first(),
        };
        if let Some(sel) = first.map(|r| r.sel.clone()) {
            let opened = self.opened;
            self.show(sel, None, window, cx);
            self.opened = opened;
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if let Some(layer) = self.layer.upgrade() {
            layer.update(cx, |l, cx| l.close(cx));
        }
    }

    /// Picks `sel`; unsaved text in the editor asks first.
    pub fn select(&mut self, sel: Sel, window: &mut Window, cx: &mut Context<Self>) {
        self.look(View::Everything, cx);
        self.hooks_of = None;
        if self.selected.as_ref() == Some(&sel) {
            self.opened = true;
            return;
        }
        self.guard(Next::Select(sel), window, cx);
    }

    /// `sel` in the editor; with `draft`, its text over the file's.
    fn show(&mut self, sel: Sel, draft: Option<Draft>, window: &mut Window, cx: &mut Context<Self>) {
        self.renaming = None;
        self.menu = None;
        self.compare = None;
        self.rule = None;
        self.after_save = None;
        self.opened = true;
        self.editor = sel.entry().map(|entry| {
            let (host, library) = (self.scope_host.clone(), self.library.clone());
            cx.new(|cx| EditorDoc::new(host, library, entry, draft, window, cx))
        });
        if let Some(e) = &self.editor {
            cx.observe_in(e, window, |v, e, window, cx| {
                if v.editor.as_ref() == Some(&e) {
                    v.saved(window, cx);
                }
                cx.notify();
            })
            .detach();
        }
        if self.group.is_some_and(|g| g != sel.group()) {
            self.group = None;
        }
        if self.selected.as_ref() != Some(&sel) {
            self.shared.update(cx, |s, _| s.gone_on());
            self.page_scroll.set_offset(Default::default());
            let shown = self.shown(cx);
            if let Some(at) = shown.and_then(|s| list_place(&s, self.group, &sel)) {
                self.list_scroll.scroll_to_item(at);
            }
        }
        self.selected = Some(sel);
        cx.notify();
    }

    /// Goes on where the discard question was answered with Save, once the
    /// text is saved; a save refused stays where it is.
    fn saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.editor.as_ref().map(|e| e.read(cx)).filter(|_| self.after_save.is_some()) else { return };
        if doc.saving {
            return;
        }
        let done = doc.saved && !doc.dirty(cx);
        match self.after_save.take().filter(|_| done) {
            Some(next) => self.go(next, window, cx),
            None => self.type_on(window, cx),
        }
    }

    fn start_rename(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        let name = entry.name().to_owned();
        let field = cx.new(|cx| InputState::new(window, cx).default_value(name));
        cx.subscribe_in(&field, window, |this, _, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                this.commit_rename(window, cx);
            }
            cx.notify();
        })
        .detach();
        field.update(cx, |f, cx| f.focus(window, cx));
        self.menu = None;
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
                cx.spawn_in(window, async move |this, cx| {
                    if task.await {
                        let _ = this.update_in(cx, |v, window, cx| {
                            if v.on_scope(&scope) {
                                v.drop_page(window, cx);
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
            Ask::Folder { at, .. } => self.remove_folder(&at, cx),
            Ask::Layout(pending) => self.library.update(cx, |l, cx| l.confirm_layout(&pending.token, cx)),
            Ask::DropHook(next) => {
                self.hooks.update(cx, |h, cx| h.drop_form(cx));
                self.guard(next, window, cx);
            }
            Ask::Discard(next) => {
                if let Some(e) = self.editor.take() {
                    e.update(cx, |e, _| e.forget_draft());
                }
                // What comes next is about this file: until then its page stays.
                let stays = matches!(next, Next::Rename(..) | Next::Delete(_) | Next::Reset(_) | Next::Source(_));
                if let Some(sel) = self.selected.take().filter(|_| stays) {
                    self.show(sel, None, window, cx);
                }
                self.go(next, window, cx);
            }
        }
        cx.notify();
    }

    /// The discard question answered with Save.
    fn save_and_go(&mut self, cx: &mut Context<Self>) {
        let Some(Ask::Discard(next)) = self.ask.take() else { return };
        self.after_save = Some(next);
        if let Some(e) = &self.editor {
            e.update(cx, |e, cx| e.save(cx));
        }
        cx.notify();
    }

    fn save(&mut self, _: &Save, _window: &mut Window, cx: &mut Context<Self>) {
        if self.hooks.read(cx).form.is_some() {
            self.hooks.update(cx, |h, cx| h.save(cx));
        } else if self.shared.read(cx).editing.is_some() {
            self.shared.update(cx, |s, cx| s.look(cx));
        } else if let Some(e) = &self.editor {
            e.update(cx, |e, cx| e.save(cx));
        }
    }

    /// The system's folder picker, modal to the window; `then` with what was
    /// picked.
    fn pick_folder(
        &mut self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, String, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.menu = None;
        let scope = self.scope_host.clone();
        let pick = Pick { kind: PickKind::Folder, title: Some(title.to_owned()), start: None, filters: Vec::new() };
        let picked = self.models.host.pick(pick, Some(window));
        cx.spawn_in(window, async move |this, cx| match picked.await {
            Ok(Some(path)) => {
                let _ = this.update_in(cx, |v, window, cx| {
                    if v.on_scope(&scope) {
                        then(v, path.to_string_lossy().into_owned(), window, cx);
                    }
                });
            }
            Ok(None) => {}
            Err(e) => log::warn!("folder picker: {e}"),
        })
        .detach();
    }

    fn pick_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_folder("The library's folder", window, cx, |v, path, window, cx| v.guard(Next::Source(path), window, cx));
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

    /// One of the two views in place of Review or the other. The page and
    /// what is typed in it stay for the way back.
    fn look(&mut self, view: View, cx: &mut Context<Self>) {
        if self.accepting() {
            return;
        }
        if self.inbox.open {
            self.inbox.close();
        }
        self.view = view;
        self.menu = None;
        cx.notify();
    }

    /// One group of the list, or all of it.
    pub(crate) fn pick_group(&mut self, group: Option<Group>, window: &mut Window, cx: &mut Context<Self>) {
        self.look(View::Everything, cx);
        self.group = group;
        self.hooks_of = None;
        if group == Some(Group::Hooks) {
            self.hooks.update(cx, |h, cx| h.reload(cx));
            self.shared.update(cx, |s, cx| s.load(cx));
        }
        let shown = self.shown(cx);
        let picked = self.selected.as_ref().is_some_and(|sel| group.is_none_or(|g| g == sel.group()));
        self.opened = false;
        if let Some(first) = shown.filter(|_| !picked).and_then(|s| s.group(group?).next().map(|r| r.sel.clone())) {
            self.guard(Next::Select(first), window, cx);
            self.opened = false;
        }
        cx.notify();
    }

    /// The question or the refusal of an audience that changes how an
    /// instructions file reaches its accounts, or the change itself.
    fn change_audience(&mut self, item: &Item, next: Audience, cx: &mut Context<Self>) {
        let entry = item.entry();
        if item.kind != Kind::Skill && next.every() != item.audience.every() && !item.reach.is_empty() {
            let shown = self.shown(cx);
            let overview = self.library.read(cx).overview.as_ref();
            let change = overview.and_then(|o| o.audience_changes.get(entry.name()));
            let own = shown.map(|s| s.world.keep_own(change)).unwrap_or_default();
            let mut summary = page::audience_summary(change, item.audience, next, &own);
            // The accounts listed are This PC's, which get none of it.
            if item.runs_on == RunsOn::Environments {
                summary.push_str("\nThis file is for environments only. The change applies to their accounts.");
            }
            self.ask = Some(if change.is_some_and(|c| c.refusal.is_some()) {
                Ask::AudienceRefused(summary)
            } else {
                Ask::Audience(entry, next, summary)
            });
            cx.notify();
        } else {
            self.library.update(cx, |l, cx| l.set_audience(&entry, next, cx)).detach();
        }
    }
}

fn row_id(sel: &Sel) -> String {
    match sel {
        Sel::Instructions(n) => format!("lib-ins-{n}"),
        Sel::Skill(n) => format!("lib-skill-{n}"),
        Sel::System(n) => format!("lib-sys-{n}"),
        Sel::Hook(key) => format!("lib-hook-{}", key.replace('\n', "-")),
        Sel::HooksOf(_, account) => format!("lib-hooks-of-{}", account.key()),
        Sel::Shared(name) => format!("lib-shared-{name}"),
    }
}

fn rows(world: &World, entries: &[HookEntry], shared: &SharedHooks) -> Vec<Row> {
    let item = |item: Item| {
        let sel = Sel::of(&item.entry());
        let short = world.short(&item);
        Row { id: row_id(&sel), sel, name: item.name, also: item.description, short, badge: item.problem.map(|_| Tone::Trouble) }
    };
    let mut rows: Vec<Row> = world.pc.instructions.iter().map(|i| item(i.into())).collect();
    rows.extend(world.pc.skills.iter().map(|s| item(s.into())));
    let mut hooks: Vec<_> = entries
        .iter()
        .map(|e| {
            let sel = Sel::Hook(e.key.clone());
            Row { id: row_id(&sel), sel, name: e.name.clone(), also: e.runs.clone(), short: e.short(), badge: e.badge() }
        })
        .collect();
    // Each to its place by name: the entries keep their own order, where two of
    // one name go by their accounts.
    for h in shared.hooks() {
        let sel = Sel::Shared(h.name.clone());
        let also = h.approved.iter().filter_map(|a| a.form.as_ref()).map(|f| f.script.clone()).collect();
        let row = Row { id: row_id(&sel), sel, name: visible(&h.name), also, short: shared.short(h), badge: shared.badge(h) };
        let at = hooks.iter().position(|r| r.name.to_lowercase() > row.name.to_lowercase()).unwrap_or(hooks.len());
        hooks.insert(at, row);
    }
    rows.extend(hooks);
    rows.extend(shown_system(&world.pc).map(|s| {
        let sel = Sel::System(s.name.clone());
        let short = match s.state.as_str() {
            "library" => format!("{} · your version", system_who(&s.name)),
            "broken" => format!("{} · your version cannot be used", system_who(&s.name)),
            _ => system_who(&s.name).to_owned(),
        };
        Row {
            id: row_id(&sel),
            sel,
            name: s.name.clone(),
            also: String::new(),
            short,
            badge: (s.state == "broken").then_some(Tone::Trouble),
        }
    }));
    rows
}

/// What to put right, each with where that is done.
fn problems(world: &World, entries: &[HookEntry], sources: &[Source], shared: &SharedHooks) -> Vec<Problem> {
    let o = &world.pc;
    let mut out: Vec<Problem> = Vec::new();
    let mut say = |name: &str, text: String, open: Option<Sel>| {
        if !out.iter().any(|p| p.name == name && p.text == text) {
            out.push(Problem { name: visible(name), text, open });
        }
    };
    let instructions = |name: &str| o.instructions.iter().any(|i| i.name == name).then(|| Sel::Instructions(name.to_owned()));
    for item in o.instructions.iter().map(Item::from).chain(o.skills.iter().map(Item::from)) {
        let sel = Sel::of(&item.entry());
        if let Some(problem) = &item.problem {
            say(&item.name, format!("{}. No session gets it.", visible(problem.trim_end_matches('.'))), Some(sel.clone()));
        }
        for text in world.own_files(&item) {
            say(&item.name, text, Some(sel.clone()));
        }
    }
    // What an account has of its own is told with the item above.
    let own = |p: &Place| p.instructions.is_some() || matches!(p.target, Some(PlaceTarget::Account(_)));
    for p in o.places.iter().filter(|p| !own(p) || !matches!(p.status.as_str(), "taken" | "occupied")) {
        let why = p
            .problem
            .clone()
            .or_else(|| (p.status == "taken").then(|| "This is a skill of the account's own. Luna leaves it alone.".into()));
        let Some(why) = why else { continue };
        let (name, open) = match (&p.skill, &p.instructions) {
            (Some(n), _) => (n.as_str(), Some(Sel::Skill(n.clone()))),
            (_, Some(n)) => (n.as_str(), instructions(n)),
            _ => ("Copies", None),
        };
        say(name, format!("{}: {why}", p.dest), open);
    }
    for p in &o.role_problems {
        say(&p.entry, format!("{}: {}", p.account, visible(&p.message)), instructions(&p.entry));
    }
    for scope in Scope::all(o).iter().filter(|s| competing(o, s)) {
        let files: Vec<_> = account_files(o, scope).iter().map(|f| f.label().to_owned()).collect();
        let open = account_files(o, scope).iter().find_map(|f| instructions(f.name()?));
        say(&scope.label(), format!("More than one main file is chosen: {}. Tick the one to read.", super::gets::list(&files)), open);
    }
    for i in &o.missing_instructions {
        let file = AccountFile::File(i.name.clone());
        let who: Vec<_> = Scope::all(o).iter().filter(|s| account_files(o, s).contains(&file)).map(Scope::label).collect();
        let text = match who.is_empty() {
            true => "No longer in the library.".into(),
            false => format!(
                "No longer in the library, and still chosen for {}, which get the next wider choice or none. Tick another file for them.",
                super::gets::list(&who)
            ),
        };
        say(&i.name, text, None);
    }
    for e in entries {
        for text in e.to_fix() {
            say(&e.name, text.into(), Some(Sel::Hook(e.key.clone())));
        }
    }
    for h in shared.hooks() {
        for text in shared.to_fix(h) {
            say(&h.name, text, Some(Sel::Shared(h.name.clone())));
        }
    }
    if let Some(why) = shared.listing.as_ref().and_then(|l| l.problem.as_ref()) {
        say("Shared hooks", format!("The Library's folder of hooks cannot be read: {}", visible(why)), None);
    }
    for s in sources {
        for text in s.to_fix() {
            let page = Sel::HooksOf(s.owner.scope.target().clone(), s.owner.account.clone());
            say(&s.owner.named(), text, Some(page));
        }
    }
    for s in &o.system {
        if let Some(problem) = &s.problem {
            say(&s.name, visible(problem), Some(Sel::System(s.name.clone())));
        }
    }
    for text in &o.settings_problems {
        say("Library settings", text.clone(), None);
    }
    for text in &o.not_removed {
        say("Not taken out", text.clone(), None);
    }
    if let Some(old) = &o.old_instructions {
        say("Old instructions", format!("The file at {old} is not used."), None);
    }
    for path in &o.system_aside {
        say("Luna's texts", format!("Set aside at {path}, and read by nothing."), None);
    }
    out
}

/// Where a row is among the list's children, its headings counted.
fn list_place(shown: &Shown, group: Option<Group>, sel: &Sel) -> Option<usize> {
    let mut at = 0;
    for g in Group::ALL.into_iter().filter(|g| group.is_none_or(|x| x == *g)) {
        at += 1;
        for row in shown.group(g) {
            if row.sel == *sel {
                return Some(at);
            }
            at += 1;
        }
    }
    None
}

/// The parts the pages are composed of.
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

    fn button(&self, id: &str, p: &Palette, label: impl Into<SharedString>, enabled: bool, on_click: OnClick) -> Stateful<Div> {
        ui::button(id, p, label, enabled, on_click).when(enabled, |d| d.focusable().tab_stop(true))
    }

    fn primary(&self, id: &str, p: &Palette, label: impl Into<SharedString>, enabled: bool, on_click: OnClick) -> Stateful<Div> {
        ui::primary(id, p, label, enabled, on_click).when(enabled, |d| d.focusable().tab_stop(true))
    }

    fn link(&self, id: impl Into<String>, p: &Palette, label: impl IntoElement, enabled: bool, on_click: OnClick) -> Stateful<Div> {
        ui::link(id, p, label, enabled, on_click).when(enabled, |d| d.focusable().tab_stop(true))
    }

    /// A button with a menu under it; `right`: hung from its right edge.
    #[allow(clippy::too_many_arguments)]
    fn menu_button(
        &self,
        id: &str,
        label: impl IntoElement,
        (main, right): (bool, bool),
        min_w: f32,
        lines: impl FnOnce() -> Vec<Line>,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let open = self.menu.as_deref() == Some(id);
        let gel = if open || main { ui::Gel::primary(p) } else { ui::Gel::neutral(p) };
        let mut button = ui::Button::new(id, div().flex().items_center().gap(u(2.)).child(label).child(ui::caret(open, gel.text, true)));
        if main {
            button = button.gel();
        }
        let toggle = id.to_owned();
        let button = button.on(open).on_click_rc(self.act(cx, move |v, _, cx| v.toggle_menu(&toggle, cx))).render(p);
        let list = open.then(|| {
            let list = ui::menu(&format!("{id}-list"), p, u(min_w), lines()).on_mouse_down_out(cx.listener(|v, _, _, cx| v.close_menu(cx)));
            let hung = anchored().snap_to_window_with_margin(u(8.));
            let hung = if right { hung.anchor(gpui::Anchor::TopRight) } else { hung };
            let below = div().absolute().top(u(ui::H + 5.)).child(deferred(hung.child(list)).with_priority(1));
            if right { below.right_0() } else { below.left_0() }
        });
        button.relative().focusable().tab_stop(true).children(list)
    }

    /// A line of a menu that closes it.
    fn item(
        &self,
        id: &str,
        label: impl Into<SharedString>,
        cx: &Context<Self>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> MenuItem {
        MenuItem::new(
            id,
            label,
            self.act(cx, move |v, window, cx| {
                v.close_menu(cx);
                f(v, window, cx);
            }),
        )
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

    fn source_list(&self, id: &str, p: &Palette, content: Div, handle: &ScrollHandle, narrow: bool) -> Div {
        let list = ui::scroll(SharedString::from(id.to_owned()), p, content.size_full().flex().flex_col().py(u(4.))).tracked(handle);
        let list = ui::inset(p, list).flex_none();
        if narrow { list.w_full() } else { list.w(u(278.)) }
    }

    /// A row of the list: its name over a few words about it, an exclamation
    /// mark where something is to be put right.
    #[allow(clippy::too_many_arguments)]
    fn list_row(
        &self,
        id: &str,
        name: &str,
        short: &str,
        badge: Option<Tone>,
        chosen: bool,
        p: &Palette,
        cx: &Context<Self>,
        on_click: OnClick,
    ) -> Stateful<Div> {
        let focus = self.rows.borrow_mut().entry(id.to_owned()).or_insert_with(|| cx.focus_handle().tab_stop(true)).clone();
        let selector = id.to_owned();
        let fill = |tone| if tone == Tone::Trouble { p.error } else { p.attention };
        ui::list::row_for(p, chosen, &focus)
            .h(u(41.))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(6.))
                            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::BOLD).child(name.to_owned()))
                            .children(badge.map(|tone| ui::badge(p, Some(fill(tone)), "!"))),
                    )
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::NORMAL)
                            .when(!chosen, |d| d.text_color(p.text_dim))
                            .child(short.to_owned()),
                    ),
            )
            .id(SharedString::from(id.to_owned()))
            .selector(move || selector.clone())
            .track_focus(&focus)
            .tip(self.tips, p, vec![name.to_owned().into(), short.to_owned().into()])
            .on_click(move |_, window, cx| on_click(window, cx))
    }

    /// A window over the panel, as tall as what it holds, `foot` under it.
    #[allow(clippy::too_many_arguments)]
    fn dialog(&self, id: &str, title: &str, width: f32, body: Div, foot: Div, close: OnClick, p: &Palette) -> Div {
        self.dialog_scrolled(id, title, width, body, foot, close, None, p)
    }

    #[allow(clippy::too_many_arguments)]
    fn dialog_scrolled(
        &self,
        id: &str,
        title: &str,
        width: f32,
        body: Div,
        foot: Div,
        close: OnClick,
        keys: Option<&Keys>,
        p: &Palette,
    ) -> Div {
        let body = ui::scroll(SharedString::from(format!("{id}-scroll")), p, body.flex().flex_col().min_h_0().p(u(10.)).gap(u(8.)));
        let body = if let Some(keys) = keys { body.tracked(&keys.scroll) } else { body };
        let content =
            div().flex().flex_col().min_h_0().child(body).child(foot.flex().flex_none().justify_end().gap(u(6.)).px(u(10.)).pb(u(10.)));
        div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().p(u(12.)).bg(ui::scrim(p)).occlude().child(
            match keys {
                Some(keys) => ui::frame_with_close_focus(p, id, title.to_owned(), u(width), close, content, &keys.close),
                None => ui::frame(p, id, title.to_owned(), u(width), close, content),
            },
        )
    }

    /// Who gets it, larger than the rest: the words that carry it in the
    /// accent, trouble under a red dot.
    fn said(&self, id: &'static str, say: &Say, narrow: bool, p: &Palette) -> Div {
        let mut text = String::new();
        let mut runs = Vec::new();
        let mut at = 0;
        let bold = |color| HighlightStyle { color: Some(color), font_weight: Some(FontWeight::BOLD), ..Default::default() };
        for (range, mark) in &say.marks {
            text.push_str(&say.text[at..range.start]);
            if *mark == Mark::Bad {
                let start = text.len();
                text.push_str("● ");
                runs.push((start..text.len(), HighlightStyle { color: Some(p.error), ..Default::default() }));
            }
            let start = text.len();
            text.push_str(&say.text[range.clone()]);
            let color = match mark {
                Mark::Strong => p.accent(),
                Mark::Bad => p.text,
                Mark::Warn => p.markdown_heading(),
            };
            runs.push((start..text.len(), bold(color)));
            at = range.end;
        }
        text.push_str(&say.text[at..]);
        div()
            .flex_none()
            .selector(move || id.into())
            .text_size(u(if narrow { 14. } else { 15. }))
            .line_height(relative(1.45))
            .child(StyledText::new(text).with_highlights(runs))
    }
}

impl Render for LibraryPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.tips = ui::tips_on(window);
        // A scroll draws the panel again, and with it is known what was read.
        let covered = crate::dialogs::showing(cx);
        let to_focus = self.shared.update(cx, |s, cx| {
            s.cover(covered, cx);
            let ready = s.busy.is_none();
            let approval = s.approval.as_mut()?;
            if !covered {
                approval.look();
            }
            // On its way it takes no answer, as its buttons and Esc.
            let yes = [Stop::Allow].into_iter().filter(|_| approval.open());
            let stops = Stop::with(yes).into_iter().filter(|_| ready);
            approval.keys.update(cx, |k, cx| k.drawn(stops, window, cx));
            std::mem::take(&mut approval.to_focus).then(|| approval.keys.read(cx).home.clone())
        });
        if let Some(focus) = to_focus {
            window.defer(cx, move |window, cx| focus.focus(window, cx));
        }
        let narrow = crate::scale::width(window) < NARROW;
        let p = self.models.shell.read(cx).palette();
        let shown = self.shown(cx);
        let review = (shown.is_some() && self.inbox.open).then(|| self.review(narrow, &p, window, cx));
        let close = self.act(cx, |v, window, cx| {
            if v.may_close(window, cx) {
                v.close(cx);
            }
        });
        let body = div().flex().flex_col().flex_1().min_h_0();
        let body = match &shown {
            None => body.p(u(10.)).gap(u(8.)).child(match &self.library.read(cx).error {
                Some(e) => self.unreadable(e, &p, cx),
                None => ui::note(&p, "Reading the library…"),
            }),
            Some(shown) => body
                .px(u(if narrow { 8. } else { 10. }))
                .pt(u(8.))
                .pb(u(if narrow { 8. } else { 10. }))
                .gap(u(8.))
                .children(self.banners(&shown.world.pc, &p, cx))
                .child(match (review, self.view) {
                    (Some(review), _) => review,
                    (None, View::Session) => self.session(shown, &p, cx),
                    (None, View::Everything) if shown.empty() && self.selected.is_none() && self.group.is_none() => self.empty(&p, cx),
                    (None, View::Everything) => self.everything(shown, narrow, &p, cx),
                }),
        };
        let frame =
            ui::frame_with_controls(&p, "library", "Library", u(1240.), close, body, self.controls(shown.as_deref(), narrow, &p, cx))
                .h(u(1080.))
                .relative()
                .on_action(cx.listener(Self::save));
        let over = self.over(shown.as_deref(), &p, cx);
        frame.children(over)
    }
}

impl LibraryPanel {
    /// The title bar's: the views, what to fix, and the library's folder.
    fn controls(&self, shown: Option<&Shown>, narrow: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let n = self.inbox.len();
        let views = [
            ("Everything".into(), !self.inbox.open && self.view == View::Everything, self.act(cx, |v, _, cx| v.look(View::Everything, cx))),
            (
                if narrow { "A session".into() } else { "Check a session".into() },
                !self.inbox.open && self.view == View::Session,
                self.act(cx, |v, _, cx| v.look(View::Session, cx)),
            ),
            (
                if n > 0 { format!("Review {n}").into() } else { "Review".into() },
                self.inbox.open,
                self.act(cx, |v, _, cx| {
                    if !v.models.host.session_paths().is_guest() {
                        v.show_incoming(cx);
                    }
                }),
            ),
        ];
        let row = div().flex().flex_1().min_w_0().items_center().gap(u(8.)).child(Self::segments(p, "lib-view", views, shown.is_some()));
        let Some(shown) = shown else { return row };
        let fix = shown.problems.len();
        row.child(div().flex_1())
            .when(fix > 0, |d| {
                d.child(self.button("lib-problems", p, format!("{fix} to fix"), true, self.act(cx, |v, _, cx| v.show_layout_problems(cx))))
            })
            .child(self.menu_button(
                "lib-source-menu",
                if narrow { "Folder" } else { "Library folder" },
                (false, true),
                250.,
                || self.folder_menu(&shown.world.pc, p, cx),
                p,
                cx,
            ))
    }

    fn folder_menu(&self, o: &Overview, p: &Palette, cx: &Context<Self>) -> Vec<Line> {
        let _ = p;
        let library = self.library.read(cx);
        let paths = self.scope_host.session_paths();
        let native = !paths.is_guest();
        let idle = !library.locked() && native;
        let copies = match &library.sync {
            _ if library.busy() => ("Laying out…", None),
            SyncState::Synced(report) if !report.clean() => ("Some copies were not written", Some(report.said())),
            _ if !o.found => ("Not there yet", None),
            _ if o.pending_removals || o.places.iter().any(|p| matches!(p.status.as_str(), "missing" | "behind")) => {
                ("Some copies wait for the next pass", None)
            }
            SyncState::Synced(report) => ("All copies are up to date", Some(report.said())),
            _ => ("All copies are up to date", None),
        };
        let full: SharedString = paths.full_display(&o.root).into_owned().into();
        let item = |item: MenuItem| Line::Item(item.keyboard());
        vec![
            Line::Item(MenuItem::information("lib-root", paths.display(&o.root).into_owned()).truncate(self.tips, vec![full])),
            Line::Item(
                MenuItem::information("lib-layout-status", copies.0).truncate(self.tips, copies.1.into_iter().map(Into::into).collect()),
            ),
            Line::Rule,
            item(
                self.item("lib-open", "Open it", cx, |v, _, cx| v.library.update(cx, |l, cx| l.open_folder(None, cx)))
                    .enabled(native && (o.found || (o.is_default && o.source_problem.is_none()))),
            ),
            item(self.item("lib-change", "Choose another…", cx, Self::pick_source).enabled(idle)),
            item(
                self.item("lib-default", "Use Luna's default", cx, |v, window, cx| v.guard(Next::Source(String::new()), window, cx))
                    .enabled(idle && !o.is_default),
            ),
            Line::Rule,
            item(self.item("lib-folders", "Project folders…", cx, |v, _, cx| {
                v.sheet = Some(Sheet::Folders);
                cx.notify();
            })),
        ]
    }

    /// In place of everything, where the library was never read.
    fn unreadable(&self, why: &str, p: &Palette, cx: &Context<Self>) -> Div {
        let said = self.scope_host.session_paths().display_message(why).into_owned();
        let again = self.act(cx, |v, _, cx| v.library.update(cx, |l, cx| l.load(cx)));
        let open = crate::banner::settings_opens(&self.models, cx).then(|| {
            let open = self.act(cx, |v, _, cx| v.models.open_unread_settings(cx));
            self.button("lib-settings-open", p, "Open the file", true, open)
        });
        let text = ui::scroll("lib-unreadable-scroll", p, div().child(incoming::wrap(&format!("{said}{}", self.not_opened(cx)))));
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .items_start()
            .gap(u(8.))
            .child(ui::marked(p, Tone::Trouble, div().flex_1().min_w_0().child(text)).w_full().selector(|| "lib-unreadable".into()))
            .child(div().flex().flex_none().gap(u(6.)).children(open).child(self.button(
                "lib-read-again",
                p,
                "Try again",
                !self.library.read(cx).busy(),
                again,
            )))
    }

    /// Why Luna's settings file did not open, after what tells of the file.
    pub(crate) fn not_opened(&self, cx: &App) -> String {
        self.models.core.read(cx).settings_open_failed().map_or(String::new(), |why| format!(" The file did not open: {why}"))
    }

    /// What holds for the whole library, over whichever view is up.
    fn banners(&self, o: &Overview, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let library = self.library.read(cx);
        let busy = library.busy();
        let native = !self.models.host.session_paths().is_guest();
        let line = || div().flex().flex_none().flex_wrap().items_center().gap(u(6.));
        let mut out = Vec::new();
        if let Some(problem) = &o.source_problem {
            let said = self.scope_host.session_paths().display_message(problem);
            // The way out is in the words, so they wrap, and scroll past
            // what a small window can spare, five lines of them.
            let not_opened = if o.settings_unread { self.not_opened(cx) } else { String::new() };
            let text = incoming::wrap(&format!("{said}{not_opened}"));
            let text = div().child(text).debug_selector(|| "lib-source-problem-text".into());
            let text = div().flex_1().min_w_0().child(ui::scroll("lib-source-problem-scroll", p, div().max_h(u(95.)).child(text)));
            let text = ui::marked(p, Tone::Trouble, text).flex_1().min_w(u(240.)).debug_selector(|| "lib-source-problem".into());
            // A pass finishes a write that was cut short, or looks again.
            let again = self.act(cx, |v, _, cx| v.library.update(cx, |l, cx| l.sync_now(cx)));
            out.push(
                line()
                    .items_start()
                    .child(text)
                    .when(o.settings_unread && crate::banner::settings_opens(&self.models, cx), |d| {
                        let open = self.act(cx, |v, _, cx| v.models.open_unread_settings(cx));
                        d.child(self.button("lib-settings-open", p, "Open the file", true, open))
                    })
                    .child(self.button("lib-try-again", p, "Try again", !busy, again))
                    .when(!o.unfinished_write && !o.settings_unread && native, |d| {
                        d.child(self.button("lib-source-change", p, "Choose another…", !busy, self.act(cx, Self::pick_source))).when(
                            !o.is_default,
                            |d| {
                                let back = self.act(cx, |v, window, cx| v.guard(Next::Source(String::new()), window, cx));
                                d.child(self.button("lib-source-default", p, "Use Luna's default", !busy, back))
                            },
                        )
                    })
                    .into_any_element(),
            );
        }
        if let Some(pending) = o.removal_confirmation.clone().filter(|_| native) {
            let label = if pending.replacement { "Replace them…" } else { "Take them out…" };
            let text = div().flex_1().min_w_0().child(incoming::wrap(pending.first_line())).debug_selector(|| "lib-paused-message".into());
            out.push(
                line()
                    .child(ui::marked(p, Tone::Attention, text).flex_1().min_w(u(240.)))
                    .child(self.button(
                        "lib-confirm-layout",
                        p,
                        label,
                        !busy,
                        self.act(cx, move |v, _, cx| {
                            v.ask = Some(Ask::Layout(pending.clone()));
                            cx.notify();
                        }),
                    ))
                    .into_any_element(),
            );
        }
        if !o.found && o.source_problem.is_none() {
            let text = "The library's folder is not there yet. The first skill or instructions you write make it.";
            out.push(ui::note(p, text).flex_none().into_any_element());
        }
        let failed = match &library.sync {
            SyncState::Failed(why) if o.source_problem.as_ref() != Some(why) && !o.settings_unread => Some(why),
            _ => None,
        };
        // A dialog says it itself while it is up.
        let error = library.error.iter().filter(|_| !o.settings_unread);
        for error in error.chain(failed.filter(|f| library.error.as_ref() != Some(f))).filter(|_| self.creation.is_none()) {
            let text = self.scope_host.session_paths().display_message(error).into_owned();
            out.push(
                ui::alert(p, Tone::Trouble, incoming::wrap(&text)).flex_none().debug_selector(|| "lib-error".into()).into_any_element(),
            );
        }
        if let Some(d) = &self.offer {
            let restore = d.clone();
            let text = format!("{} has text you did not save before the window went.", visible(d.entry.name()));
            out.push(
                line()
                    .child(div().flex_1().min_w(u(240.)).child(ui::alert(p, Tone::Attention, text)))
                    .child(self.button(
                        "lib-draft-restore",
                        p,
                        "Restore",
                        !busy,
                        self.act(cx, move |v, window, cx| v.guard(Next::Restore(restore.clone()), window, cx)),
                    ))
                    .child(self.button("lib-draft-drop", p, "Throw away", true, self.act(cx, |v, _, cx| v.drop_offer(cx))))
                    .into_any_element(),
            );
        }
        out
    }

    /// The list, and the page of what is picked in it.
    fn everything(&self, shown: &Shown, narrow: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let paged = self.opened && self.selected.is_some();
        div().flex().flex_col().flex_1().min_h_0().gap(u(8.)).when(!narrow || !paged, |d| d.child(self.bar(shown, narrow, p, cx))).child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .gap(u(10.))
                .when(!narrow || !paged, |d| d.child(self.list(shown, narrow, p, cx)))
                .when(!narrow || paged, |d| d.child(self.page(shown, narrow, p, cx))),
        )
    }

    fn bar(&self, shown: &Shown, narrow: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let all = ("All".into(), self.group.is_none(), self.act(cx, |v, window, cx| v.pick_group(None, window, cx)));
        let groups = Group::ALL.map(|g| {
            let n = shown.group(g).count();
            let label = if narrow || n == 0 { g.label().into() } else { format!("{} {n}", g.label()).into() };
            (label, self.group == Some(g), self.act(cx, move |v, window, cx| v.pick_group(Some(g), window, cx)))
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(8.))
            .child(Self::segments(p, "lib-kind", std::iter::once(all).chain(groups), true))
            .child(div().flex_1())
            .child(ui::field(p, &self.find, true).w(u(if narrow { 90. } else { 150. })).flex_shrink(1.).selector(|| "lib-find".into()))
            .child(self.menu_button("lib-new", "New", (true, true), 170., || self.new_menu(&shown.world.pc, cx), p, cx))
    }

    fn new_menu(&self, o: &Overview, cx: &Context<Self>) -> Vec<Line> {
        let able = !self.library.read(cx).busy() && o.source_problem.is_none();
        let item = |item: MenuItem| Line::Item(item.keyboard());
        let hooks = self.hooks.read(cx);
        let broken = !hooks.loading() && !hooks.sources.is_empty() && !hooks.sources.iter().any(Source::can_add);
        let no_room = broken.then(|| "no readable file".into());
        vec![
            item(self.item("lib-new-skill", "Skill…", cx, |v, w, cx| v.start_creation(true, w, cx)).enabled(able)),
            item(self.item("lib-new-ins", "Instructions…", cx, |v, w, cx| v.start_creation(false, w, cx)).enabled(able)),
            item(self.item("lib-new-hook", "Hook…", cx, |v, w, cx| v.add_hook(w, cx)).enabled(hooks.can_add()).hint(no_room)),
            item(
                self.item("lib-new-shared-hook", "Shared hook…", cx, |v, w, cx| v.add_shared(w, cx))
                    .enabled(self.shared.read(cx).ready() && self.shared.read(cx).here()),
            ),
        ]
    }

    fn list(&self, shown: &Shown, narrow: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let find = self.find.read(cx).value().trim().to_lowercase();
        let found = |row: &&Row| find.is_empty() || [&row.name, &row.also].iter().any(|t| t.to_lowercase().contains(&find));
        let quiet = |text: String| div().flex_none().px(u(12.)).py(u(3.)).text_color(p.text_dim).child(text);
        let mut col = div();
        for g in Group::ALL.into_iter().filter(|g| self.group.is_none_or(|x| x == *g)) {
            col = col.child(match self.group {
                None => ui::list::heading(p, g.label()),
                Some(_) => quiet(g.what().into()),
            });
            let mut any = false;
            for row in shown.group(g).filter(found) {
                any = true;
                let sel = row.sel.clone();
                let chosen = self.selected.as_ref() == Some(&sel);
                let pick = self.act(cx, move |v, window, cx| v.select(sel.clone(), window, cx));
                col = col.child(self.list_row(&row.id, &row.name, &row.short, row.badge, chosen, p, cx, pick));
            }
            if !any {
                let shared = self.shared.read(cx);
                let waits = shared.here() && shared.listing.is_none() && shared.unread.is_none();
                let reading = g == Group::Hooks && (waits || self.hooks.read(cx).loading());
                let away = g != Group::Hooks && shown.world.pc.source_problem.is_some();
                let text = if reading {
                    "Reading…"
                } else if away {
                    "Not read"
                } else if find.is_empty() {
                    "None yet"
                } else {
                    "Nothing found"
                };
                col = col.child(quiet(text.into()));
            }
            if g == Group::Hooks {
                col = col.children(self.unread_lines("lib-hooks", shown, "hooks are not listed", p, cx).map(|d| d.px(u(12.)).py(u(3.))));
                if let Some(why) = &self.shared.read(cx).unread {
                    let text = format!("Shared hooks are not listed: {}", visible(why));
                    let text = div().flex_1().min_w_0().child(incoming::wrap(&text));
                    col = col.child(ui::marked(p, Tone::Trouble, text).flex_none().px(u(12.)).py(u(3.)));
                }
                for source in &self.hooks.read(cx).sources {
                    for (i, trouble) in source.troubles().into_iter().enumerate() {
                        let text = format!("{}: {}", source.owner.named(), trouble.text);
                        let way = self.file_way(&format!("lib-unlisted-{}-{i}", source.owner.named()), source, &trouble, p, cx);
                        let way = way.map(|way| div().flex().pt(u(3.)).child(way));
                        col = col.child(
                            ui::marked(p, trouble.tone, div().flex_1().min_w_0().child(incoming::wrap(&text)).children(way))
                                .flex_none()
                                .px(u(12.))
                                .py(u(3.))
                                .debug_selector(|| "lib-hooks-unlisted".into()),
                        );
                    }
                }
            }
        }
        self.source_list("lib-list", p, col, &self.list_scroll, narrow)
    }

    /// A line for each environment that does not answer, with Start where
    /// that helps: "ci is stopped, so its hooks are not listed."
    fn unread_lines<'a>(
        &'a self,
        id: &'a str,
        shown: &'a Shown,
        what: &'a str,
        p: &'a Palette,
        cx: &'a Context<Self>,
    ) -> impl Iterator<Item = Div> + 'a {
        shown.unread.iter().map(move |env| {
            let name = visible(&env.name);
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap_x(u(10.))
                .child(ui::note(p, format!("{name} {}, so its {what}.", env.why)).min_w_0())
                .children(self.way_in(&format!("{id}-start-{}", env.name), env, p, cx))
        })
    }

    /// What brings an environment that cannot be asked back, if a click can.
    fn way_in(&self, id: &str, env: &Unread, p: &Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let models = env.models.clone();
        if env.why == places::SILENT {
            let target = models.host.binding().target;
            let again = self.act(cx, move |v, _, cx| v.read_guest(&target, cx));
            return Some(self.link(id, p, "Try again", true, again).into_any_element());
        }
        if way_in(&models, cx) == Some(WayIn::Open) {
            let name = env.name.clone();
            let open = self.act(cx, move |_, window, cx| {
                let name = name.clone();
                window.defer(cx, move |window, cx| crate::panels::open_environment(Some(name), window, cx));
            });
            return Some(self.link(id, p, format!("Open {}", visible(&env.name)), true, open).into_any_element());
        }
        if !env.stopped() {
            return None;
        }
        let (text, enabled) = match &models.workspace.read(cx).environment_start {
            start if start.pending() => ("Starting…".to_owned(), false),
            _ => (format!("Start {}", visible(&env.name)), true),
        };
        let start: OnClick = Rc::new(move |_, cx| start_environment(models.clone(), cx, |_| true));
        Some(self.link(id, p, text, enabled, start).into_any_element())
    }

    /// Nothing written yet: what there is to write.
    fn empty(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let kinds: [(&str, &str, &str, bool, OnClick); 3] = [
            (
                "lib-empty-ins",
                "Instructions",
                "Text every session reads when it starts. Example: which language to answer in.",
                true,
                self.act(cx, |v, w, cx| v.start_creation(false, w, cx)),
            ),
            (
                "lib-empty-skill",
                "Skill",
                "A folder with know-how for one kind of work. Example: how you cut a release.",
                true,
                self.act(cx, |v, w, cx| v.start_creation(true, w, cx)),
            ),
            (
                "lib-empty-hook",
                "Hook",
                "A command the CLI runs on an event. Example: check a command before it runs.",
                self.hooks.read(cx).can_add(),
                self.act(cx, |v, w, cx| v.add_hook(w, cx)),
            ),
        ];
        let mut card = ui::card(p);
        for (i, (id, name, what, enabled, new)) in kinds.into_iter().enumerate() {
            let button = if i == 0 { self.primary(id, p, "New…", enabled, new) } else { self.button(id, p, "New…", enabled, new) };
            card = card.when(i > 0, |d| d.child(ui::fade(p))).child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(10.))
                    .p(u(4.))
                    .child(div().flex_1().min_w_0().child(div().font_weight(FontWeight::BOLD).child(name)).child(ui::note(p, what)))
                    .child(button),
            );
        }
        let choose = self.act(cx, Self::pick_source);
        let body = div()
            .flex()
            .flex_col()
            .gap(u(8.))
            .w_full()
            .max_w(u(640.))
            .child(div().text_size(u(16.)).font_weight(FontWeight::BOLD).child("Your library is empty"))
            .child(ui::note(p, "Write something once here and Luna gives it to the accounts you choose."))
            .child(card)
            .child(div().flex().flex_wrap().gap_x(u(8.)).child(ui::note(p, "Have a library already?").min_w_0()).child(self.link(
                "lib-empty-choose",
                p,
                "Choose its folder",
                !self.models.host.session_paths().is_guest(),
                choose,
            )))
            .child(div().child(self.link(
                "lib-empty-luna",
                p,
                "Read what Luna itself tells a session",
                true,
                self.act(cx, |v, w, cx| {
                    v.pick_group(Some(Group::Luna), w, cx);
                }),
            )));
        div().flex_1().min_h_0().child(ui::scroll("lib-empty", p, div().size_full().flex().flex_col().items_center().p(u(12.)).child(body)))
    }

    /// The one window over the panel, if any.
    fn over(&self, shown: Option<&Shown>, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        if let Some(ask) = &self.ask {
            return Some(self.question(ask, p, cx));
        }
        if let Some(over) = self.hook_over(p, cx).or_else(|| self.shared_over(p, cx)) {
            return Some(over);
        }
        if let Some(browser) = self.folder_browser_sheet(p, cx) {
            return Some(browser);
        }
        if let Some((entry, field)) = &self.renaming {
            return Some(self.rename_dialog(entry, field, p, cx));
        }
        let shown = shown?;
        if let Some(creation) = &self.creation {
            return Some(self.creation_dialog(creation, shown, p, cx));
        }
        self.sheet.map(|sheet| match sheet {
            Sheet::Problems => self.problems_dialog(shown, p, cx),
            Sheet::Folders => self.folders_dialog(shown, p, cx),
        })
    }

    fn close_sheet(&self, cx: &Context<Self>) -> OnClick {
        self.act(cx, |v, _, cx| {
            v.sheet = None;
            cx.notify();
        })
    }

    fn problems_dialog(&self, shown: &Shown, p: &Palette, cx: &Context<Self>) -> Div {
        let paths = self.scope_host.session_paths();
        let mut card = ui::card(p);
        for (i, problem) in shown.problems.iter().enumerate() {
            let text = div().child(incoming::wrap(&paths.display_message(&problem.text))).text_color(p.text_dim);
            let open = problem.open.clone().map(|sel| {
                let open = self.act(cx, move |v, window, cx| {
                    v.sheet = None;
                    v.select(sel.clone(), window, cx);
                });
                self.link(format!("lib-problem-open-{i}"), p, "Open", true, open)
            });
            let selector = format!("lib-layout-problem-{i}");
            card = card.when(i > 0, |d| d.child(ui::fade(p))).child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(10.))
                    .p(u(4.))
                    .debug_selector(move || selector.clone())
                    .child(div().flex_1().min_w_0().child(div().font_weight(FontWeight::BOLD).child(problem.name.clone())).child(text))
                    .children(open),
            );
        }
        if shown.problems.is_empty() {
            card = card.child(ui::note(p, "Nothing to fix."));
        }
        let close = self.close_sheet(cx);
        let foot = div().child(self.primary("lib-problems-close", p, "Close", true, close.clone()));
        self.dialog("lib-problem-list", "To fix", 640., div().child(card), foot, close, p)
    }

    fn question(&self, ask: &Ask, p: &Palette, cx: &Context<Self>) -> Div {
        let (title, lines, yes) = match ask {
            Ask::Delete(entry) => (
                format!("Delete {}?", visible(entry.name())),
                vec![
                    "Sessions that get it now no longer get it from their next start.".to_owned(),
                    match entry {
                        Entry::Skill(_) => {
                            "Its copies are taken out of the accounts and folders. One that was changed there goes to the backups first."
                                .into()
                        }
                        _ => "Accounts that read it get the file of the next wider choice, or none. A copy changed there stays.".to_owned(),
                    },
                    "Luna keeps it in its backups for 30 days.".into(),
                ],
                "Delete",
            ),
            Ask::Reset(n) => (
                "Go back to Luna's version?".into(),
                vec![format!(
                    "Your version of {} moves to Luna's backups, kept for 30 days. Sessions read Luna's own from then on.",
                    visible(n)
                )],
                "Go back",
            ),
            Ask::Layout(pending) if pending.replacement => {
                ("Replace what the accounts have?".into(), Self::layout_question(pending), "Replace")
            }
            Ask::Layout(pending) => ("Take the copies out?".into(), Self::layout_question(pending), "Take them out"),
            Ask::Discard(_) => {
                let name = self.editor.as_ref().map(|e| visible(e.read(cx).entry.name())).unwrap_or_default();
                ("Save your text?".into(), vec![format!("{name} has changes you did not save.")], "Throw away")
            }
            Ask::DropHook(_) => {
                ("Throw away what you typed?".into(), vec!["The form of the hook closes, and nothing of it is saved.".into()], "Throw away")
            }
            Ask::Audience(_, _, summary) => {
                ("Change who gets these instructions?".into(), summary.lines().map(Into::into).collect(), "Change")
            }
            Ask::AudienceRefused(why) => ("These sessions cannot be chosen".into(), why.lines().map(Into::into).collect(), "Close"),
            Ask::Folder { shown, skills, .. } => ("Remove this folder?".into(), Self::folder_question(shown, skills), "Remove"),
        };
        let no = self.act(cx, |v, window, cx| {
            v.stay(window, cx);
        });
        let on_yes = self.act(cx, |v, window, cx| v.yes(window, cx));
        let danger = matches!(ask, Ask::Delete(_) | Ask::Folder { .. }) || matches!(ask, Ask::Layout(p) if !p.replacement);
        let answer = match ask {
            Ask::Discard(_) => self.button("lib-ask-yes", p, yes, true, on_yes),
            _ if danger => ui::Button::new("lib-ask-yes", yes).danger().on_click_rc(on_yes).render(p).focusable().tab_stop(true),
            _ => self.primary("lib-ask-yes", p, yes, true, on_yes),
        };
        let library = self.library.read(cx);
        let saves = !library.busy() && library.overview.as_ref().is_some_and(|o| o.source_problem.is_none());
        let foot = div()
            .when(!matches!(ask, Ask::AudienceRefused(_)), |d| d.child(self.button("lib-ask-no", p, "Cancel", true, no.clone())))
            .child(answer)
            .when(matches!(ask, Ask::Discard(_)), |d| {
                d.child(self.primary("lib-ask-save", p, "Save", saves, self.act(cx, |v, _, cx| v.save_and_go(cx))))
            });
        let body = div().children(lines.into_iter().map(|line| div().flex_none().child(incoming::wrap(&line))));
        self.dialog("lib-ask", &title, 520., body, foot, no, p)
    }
}

/// The driver's lines and Accounts' and the shots' ways in.
impl LibraryPanel {
    /// What the question before a folder goes says, while it is up.
    #[cfg(test)]
    pub(crate) fn asked_of_folder(&self) -> Option<Vec<String>> {
        match &self.ask {
            Some(Ask::Folder { shown, skills, .. }) => Some(Self::folder_question(shown, skills)),
            _ => None,
        }
    }

    /// What the core says of the copies, a line at a time, and what becomes
    /// of those changed since Luna made them (library/pass.rs of the core).
    fn layout_question(pending: &super::RemovalConfirmation) -> Vec<String> {
        let changed = if pending.replacement {
            "A copy changed in an account goes to Luna's backups first. Changed instructions the folder has nothing for stay as they are."
        } else {
            "A skill copy changed in an account goes to Luna's backups first. Instructions changed there stay as they are."
        };
        pending.message.lines().map(str::to_owned).chain([changed.to_owned()]).collect()
    }

    pub(crate) fn show_layout_problems(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        self.sheet = Some(Sheet::Problems);
        cx.notify();
    }
}

/// What the driver's lines and the tests do as a click would.
#[cfg(any(test, luna_test, feature = "shots"))]
impl LibraryPanel {
    pub(crate) fn demo_split(&mut self, cx: &mut Context<Self>) {
        self.editor_view = EditorView::Split;
        cx.notify();
    }

    /// The question before a layout that takes copies out or replaces them.
    pub(crate) fn drive_layout_question(&mut self, cx: &mut Context<Self>) -> bool {
        let pending = self.library.read(cx).overview.as_ref().and_then(|o| o.removal_confirmation.clone());
        self.ask = pending.map(Ask::Layout);
        cx.notify();
        self.ask.is_some()
    }

    /// What the page of the hook that is up says of it: its sentence, a line for
    /// each account that has it, and what the last change came to. Empty with
    /// no hook's page up.
    pub(crate) fn hook_told(&self, cx: &App) -> Vec<String> {
        match &self.selected {
            Some(Sel::Hook(key)) => {
                let hooks = self.hooks.read(cx);
                let Some(hook) = hooks.entries().into_iter().find(|h| h.key == *key) else { return Vec::new() };
                let copies = hook.copies.iter().map(|c| format!("{}: {:?}", c.owner.named(), c.standing));
                std::iter::once(hook.sentence().text).chain(copies).chain(hooks.error.clone()).collect()
            }
            Some(Sel::Shared(name)) => {
                let shared = self.shared.read(cx);
                let Some(hook) = shared.hook(name) else { return Vec::new() };
                let line = |at: String, told: super::shared::Told| format!("{at}: {}", [vec![told.word], told.notes].concat().join(" "));
                let here = hook.accounts.iter().map(|on| line(on.account.clone(), hook.told(on)));
                let away = shared.away(hook).map(|(on, place, told)| line(format!("{} in {}", on.account, place.name), told));
                std::iter::once(shared.sentence(hook).text)
                    .chain(hook.trouble())
                    .chain(here)
                    .chain(away)
                    .chain(shared.said.iter().map(|(at, said)| format!("{at}: {said}")))
                    .chain(shared.error.iter().map(|(_, why)| why.clone()))
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// The page, or the dialog over it, at its end.
    pub(crate) fn drive_page_end(&mut self, cx: &mut Context<Self>) -> bool {
        self.page_scroll.scroll_to_bottom();
        self.session_scroll.scroll_to_bottom();
        cx.notify();
        true
    }

    /// One group of the list by its key, or `all`; `folders`: the dialog.
    pub(crate) fn drive_group(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if key == "folders" {
            self.sheet = Some(Sheet::Folders);
            cx.notify();
            return true;
        }
        // The question before the first folder with choices goes.
        if key == "folder-remove" {
            let overview = self.library.read(cx).overview.as_ref();
            let folder = overview.and_then(|o| o.folders.iter().find(|f| !f.skills.is_empty()));
            let Some((path, skills)) = folder.map(|f| (f.path.clone(), f.skills.keys().cloned().collect())) else { return false };
            let shown = self.scope_host.session_paths().full_display(&path).into_owned();
            self.sheet = Some(Sheet::Folders);
            self.ask = Some(Ask::Folder { at: (None, path), shown, skills });
            cx.notify();
            return true;
        }
        let group = Group::ALL.into_iter().find(|g| g.key() == key);
        if group.is_none() && key != "all" {
            return false;
        }
        self.pick_group(group, window, cx);
        true
    }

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

    /// A question is up.
    pub fn asking(&self) -> bool {
        self.ask.is_some()
    }

    /// Delete… on the entry picked, as its button does.
    pub fn ask_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = self.selected.as_ref().and_then(Sel::entry) {
            self.guard(Next::Delete(entry), window, cx);
        }
    }

    /// What the question on an audience says.
    pub fn audience_question(&self) -> Option<String> {
        if let Some(Ask::Audience(_, _, summary)) = &self.ask { Some(summary.clone()) } else { None }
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

    /// The sentence of the page that is up.
    pub fn sentence(&self, cx: &App) -> String {
        self.shown(cx).and_then(|s| self.said_of(&s, cx)).map(|s| s.text).unwrap_or_default()
    }

    /// The environments that cannot be asked, and why.
    pub fn unread_envs(&self, cx: &App) -> Vec<(String, &'static str)> {
        self.unread(cx).into_iter().map(|e| (e.name, e.why)).collect()
    }

    /// The list's rows: a name and what is said beside it.
    pub fn listed(&self, cx: &App) -> Vec<(String, String)> {
        self.shown(cx).iter().flat_map(|s| s.rows.iter().map(|r| (r.name.clone(), r.short.clone()))).collect()
    }

    /// What to fix, each a name and a text.
    pub fn to_fix(&self, cx: &App) -> Vec<(String, String)> {
        self.shown(cx).iter().flat_map(|s| s.problems.iter().map(|p| (p.name.clone(), p.text.clone()))).collect()
    }
}

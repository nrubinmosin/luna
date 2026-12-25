//! The Accounts panel: the list of every account in every place, each with a
//! line on how it stands, and the page of the one chosen (page.rs). In a
//! narrow window one of the two is up at a time. What a place holds, and the
//! windows an action of its opens, are the place's (place.rs); which page is
//! up, the menus, the form of a new account and the question before another
//! accounts folder are the panel's.

use super::page::{Draw, usage_color};
use super::place::{LimitsState, Moved, Place};
use super::state::standing;
use super::{Account, root_question};
use crate::environments::{WayIn, start_environment, way_in};
use crate::identity::Target;
use crate::kit::{self as ui, Button, Confirm, DropItem, Dropdown, Line, MenuItem, OnClick, Segment, Segmented, Tipped, Tone};
use crate::library::AccountRef;
use crate::models::Models;
use crate::panels::{PanelLayer, Provider};
use crate::scale::u;
use crate::selector::Selector;
use crate::theme::Palette;
use crate::{Targets, TargetsChanged};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Context, Div, Entity, EntityId, FocusHandle, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Render, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement, Styled, Subscription, Task, WeakEntity, Window, div,
};
use gpui_component::input::{InputEvent, InputState};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

/// How often the panel looks whether a limit has started over.
const LOOK_EVERY: Duration = Duration::from_secs(20);
/// Below it the list and the page take turns.
const NARROW: f32 = 800.;
/// More places than this are a menu in the form of a new account.
const PLACES_SIDE_BY_SIDE: usize = 4;

/// The page chosen.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Sel {
    Account(Target, Provider, String),
    /// What the accounts of a CLI in a place share.
    Shared(Target, Provider),
    /// A name kept from helpers that no account here has.
    Closed(Provider, String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Menu {
    More,
    Folder,
    /// Whose settings the accounts of a CLI copy.
    Parent(Provider),
    /// The place of the new account.
    Where,
}

impl Menu {
    pub fn id(self) -> &'static str {
        match self {
            Menu::More => "accounts-more",
            Menu::Folder => "accounts-root",
            Menu::Parent(Provider::Claude) => "accounts-parent-claude",
            Menu::Parent(Provider::Codex) => "accounts-parent-codex",
            Menu::Where => "accounts-add-where",
        }
    }
}

/// Whether the page chosen can be drawn.
enum Stands {
    Here,
    /// Its place is not read now.
    Unread,
    Gone,
}

/// The form of a new account.
struct Adding {
    /// Told apart by it, and alive as long as the form is up.
    form: Rc<()>,
    provider: Provider,
    at: Target,
    /// The place it was asked for, which takes none now.
    not_at: Option<String>,
    name: Entity<InputState>,
    problem: Option<String>,
    /// The core is making it.
    busy: bool,
    _sub: Subscription,
}

/// What came, or is still to come, of something asked where the person no
/// longer is: a line over the list until it is put away.
struct Late {
    /// The page it is of; None: the panel as a whole.
    of: Option<Sel>,
    tone: Tone,
    text: String,
}

pub struct AccountsPanel {
    models: Models,
    layer: WeakEntity<PanelLayer>,
    /// In the order of the board's, This PC first.
    pub(super) places: Vec<(String, Entity<Place>)>,
    followed: HashMap<EntityId, [Subscription; 2]>,
    pub(super) chosen: Option<Sel>,
    /// The place the panel is on: a page chosen is of it, and with none
    /// chosen the page says how it is there.
    at: Target,
    /// As it was last drawn: the list and the page take turns.
    narrow: bool,
    /// In a narrow window: the page is up, not the list.
    opened: bool,
    pub(super) menu: Option<Menu>,
    adding: Option<Adding>,
    late: Vec<Late>,
    /// The account another screen brought the person for, until it is seen
    /// here.
    wanted: Option<Sel>,
    /// How many limits have started over since they were read.
    over: usize,
    /// The question before another accounts folder; `true`, Luna's own.
    asking_root: Option<bool>,
    focus: FocusHandle,
    rows: RefCell<HashMap<String, FocusHandle>>,
    list_scroll: ScrollHandle,
    page_scroll: ScrollHandle,
    _subs: Vec<Subscription>,
    _look: Task<()>,
}

/// Why a new account cannot have this name; the core refuses the same.
fn name_problem(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("Give the account a name.");
    }
    if name.len() > 64 {
        return Some("That name is too long.");
    }
    let held = |c: char| matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control();
    (name.chars().any(held) || name.ends_with('.')).then_some("A name cannot hold \\ / : * ? \" < > | or end in a dot.")
}

fn provider_dir(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "anthropic",
        Provider::Codex => "openai",
    }
}

impl AccountsPanel {
    pub fn new(models: Models, layer: WeakEntity<PanelLayer>, _: &mut Window, cx: &mut Context<Self>) -> AccountsPanel {
        let look = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK_EVERY).await;
                if this.update(cx, |v, cx| v.look(cx)).is_err() {
                    return;
                }
            }
        });
        let subs = vec![
            cx.observe(&models.shell, |_, _, cx| cx.notify()),
            cx.subscribe(&models.shell, |v, _, _: &TargetsChanged, cx| {
                v.follow_places(cx);
                cx.notify();
            }),
        ];
        let at = models.host.binding().target;
        let mut panel = AccountsPanel {
            models,
            layer,
            places: Vec::new(),
            followed: HashMap::new(),
            chosen: None,
            at,
            narrow: false,
            opened: false,
            menu: None,
            adding: None,
            late: Vec::new(),
            wanted: None,
            over: 0,
            asking_root: None,
            focus: cx.focus_handle(),
            rows: Default::default(),
            list_scroll: ScrollHandle::new(),
            page_scroll: ScrollHandle::new(),
            _subs: subs,
            _look: look,
        };
        panel.follow_places(cx);
        panel.settle(cx);
        panel
    }

    pub(super) fn act(&self, cx: &Context<Self>, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> OnClick {
        let this = cx.weak_entity();
        Rc::new(move |window, cx| {
            let _ = this.update(cx, |v, cx| f(v, window, cx));
        })
    }

    /// Drawn again once a limit has started over: its numbers are of before.
    fn look(&mut self, cx: &mut Context<Self>) {
        let over = |(_, place): &(String, Entity<Place>)| {
            let place = place.read(cx);
            let now = place.models.status.read(cx).clock_ms();
            let windows = place.limits.values().filter_map(|state| if let LimitsState::Got(l) = state { Some(&l.windows) } else { None });
            windows.flatten().filter(|w| w.started_over(now)).count()
        };
        let over = self.places.iter().map(over).sum();
        if std::mem::replace(&mut self.over, over) != over {
            cx.notify();
        }
    }

    /// One `Place` for each place there is, kept while its models are the
    /// same: an environment attached anew is another.
    fn follow_places(&mut self, cx: &mut Context<Self>) {
        let targets = cx.global::<Targets>().0.clone();
        let same = |(name, place): &(String, Entity<Place>), (other, models): &(String, Models)| {
            name == other && place.read(cx).belongs_to(models)
        };
        if targets.len() == self.places.len() && self.places.iter().zip(&targets).all(|(held, there)| same(held, there)) {
            return;
        }
        let mut old = std::mem::take(&mut self.places);
        for (name, models) in targets {
            let held = old.iter().position(|(_, place)| place.read(cx).belongs_to(&models));
            let place = held.map(|i| old.swap_remove(i).1).unwrap_or_else(|| self.follow(models, cx));
            self.places.push((name, place));
        }
        for (_, gone) in old {
            self.followed.remove(&gone.entity_id());
            // Nothing more comes from it.
            let of = gone.read(cx).target();
            self.late.retain(|late| late.tone != Tone::Working || !matches!(&late.of, Some(Sel::Account(at, ..)) if *at == of));
            gone.update(cx, |place, cx| place.cancel_login(cx));
        }
        if self.adding.as_ref().is_some_and(|adding| self.place_at(&adding.at, cx).is_none()) {
            self.adding = None;
        }
        self.settle(cx);
    }

    fn follow(&mut self, models: Models, cx: &mut Context<Self>) -> Entity<Place> {
        let focus = self.focus.clone();
        let place = cx.new(|cx| Place::new(models, focus, cx));
        place.update(cx, |place, _| {
            place.page_is(self.chosen.clone());
            place.page_up(self.page_up());
        });
        let subs = [
            cx.observe(&place, |v, _, cx| {
                v.settle(cx);
                cx.notify();
            }),
            cx.subscribe(&place, |v, place, moved: &Moved, cx| v.moved(&place, moved, cx)),
        ];
        self.followed.insert(place.entity_id(), subs);
        place
    }

    fn place_at(&self, target: &Target, cx: &App) -> Option<&(String, Entity<Place>)> {
        self.places.iter().find(|(_, place)| place.read(cx).target() == *target)
    }

    /// This PC's.
    pub(super) fn native(&self, cx: &App) -> Option<&Entity<Place>> {
        self.place_at(&Target::ThisPc, cx).map(|(_, place)| place)
    }

    /// The place the panel is on.
    pub(crate) fn place(&self, cx: &App) -> Option<&Entity<Place>> {
        self.place_at(&self.at, cx).map(|(_, place)| place)
    }

    /// The names kept from helpers that no account listed has: such a rule
    /// can outlive the folder, or move to a name no place has yet. None while
    /// This PC's are not listed: any name could be one of them.
    pub(crate) fn closed(&self, cx: &App) -> Vec<(Provider, String)> {
        let pc = self.native(cx).map(|pc| pc.read(cx)).filter(|pc| pc.listed(cx).is_some());
        let blocked = pc.and_then(|pc| pc.blocked.clone()).unwrap_or_default();
        let named = |provider: Provider, name: &str| {
            let listed = |(_, place): &(String, Entity<Place>)| {
                place.read(cx).listed(cx).is_some_and(|list| list.iter().any(|a| a.provider == provider && a.name == name))
            };
            self.places.iter().any(listed)
        };
        let names = blocked.iter().filter_map(|key| {
            let (kind, name) = key.split_once('/')?;
            let provider = Provider::ALL.into_iter().find(|p| p.key() == kind)?;
            (!named(provider, name)).then(|| (provider, name.to_owned()))
        });
        names.collect()
    }

    fn account(&self, sel: &Sel, cx: &App) -> Option<(Entity<Place>, Account)> {
        let Sel::Account(target, provider, name) = sel else { return None };
        let (_, place) = self.place_at(target, cx)?;
        let account = place.read(cx).listed(cx)?.iter().find(|a| a.provider == *provider && a.name == *name)?.clone();
        Some((place.clone(), account))
    }

    fn stands(&self, sel: &Sel, cx: &App) -> Stands {
        let of = |target: &Target, found: &dyn Fn(&[Account]) -> bool| {
            let Some((_, place)) = self.place_at(target, cx) else { return Stands::Gone };
            let place = place.read(cx);
            match place.listed(cx) {
                Some(list) if found(list) => Stands::Here,
                // A new one, or a new name, comes with the list on its way.
                Some(_) if !place.listing() => Stands::Gone,
                _ => Stands::Unread,
            }
        };
        match sel {
            Sel::Account(target, provider, name) => of(target, &|list| list.iter().any(|a| a.provider == *provider && a.name == *name)),
            Sel::Shared(target, provider) => of(target, &|list| list.iter().filter(|a| a.provider == *provider).count() > 1),
            Sel::Closed(provider, name) => match self.native(cx) {
                Some(pc) if pc.read(cx).blocked.is_none() || pc.read(cx).listed(cx).is_none() => Stands::Unread,
                _ if self.closed(cx).contains(&(*provider, name.clone())) => Stands::Here,
                _ => Stands::Gone,
            },
        }
    }

    /// Puts the page `sel` up; what each place said was of the one before.
    fn choose(&mut self, sel: Option<Sel>, cx: &mut Context<Self>) {
        if self.chosen != sel {
            for (_, place) in &self.places {
                place.update(cx, |place, _| place.page_is(sel.clone()));
            }
            self.chosen = sel;
        }
    }

    fn page_up(&self) -> bool {
        !self.narrow || self.opened
    }

    /// In a narrow window puts the page up, or the list. What comes for a
    /// page that cannot be seen is said over the list.
    fn open(&mut self, opened: bool, cx: &mut Context<Self>) {
        self.opened = opened;
        let up = self.page_up();
        for (_, place) in &self.places {
            place.update(cx, |place, _| place.page_up(up));
        }
    }

    /// Keeps a page chosen. What was chosen stays while its place is not
    /// read; gone, the first account of the same place comes. Never another
    /// place's: the panel does not move away from where a person opened it.
    fn settle(&mut self, cx: &mut Context<Self>) {
        if self.place_at(&self.at, cx).is_none() {
            self.at = Target::ThisPc;
        }
        if let Some(sel) = &self.chosen {
            match self.stands(sel, cx) {
                Stands::Here => {
                    self.wanted = None;
                    return self.read_details(false, cx);
                }
                Stands::Unread => return,
                Stands::Gone => {}
            }
            if self.wanted.take() == self.chosen {
                let name = self.chosen.as_ref().map(|sel| self.named(sel, cx)).unwrap_or_default();
                let why = "it was renamed or deleted, or its environment is not connected";
                self.say_late(None, Tone::Attention, format!("{name} is not here now: {why}. Choose the account to edit."));
            }
            self.choose(None, cx);
            self.menu = None;
            // A narrow window shows the list again.
            self.open(false, cx);
        }
        let first = self.place(cx).and_then(|place| {
            let place = place.read(cx);
            place.listed(cx)?.first().map(|a| Sel::Account(place.target(), a.provider, a.name.clone()))
        });
        if first.is_some() {
            self.choose(first, cx);
            self.page_scroll.set_offset(Default::default());
            self.read_details(false, cx);
        }
    }

    fn read_details(&mut self, again: bool, cx: &mut Context<Self>) {
        if let Some((place, account)) = self.chosen.as_ref().and_then(|sel| self.account(sel, cx)) {
            place.update(cx, |place, cx| place.read_details(&account, again, cx));
        }
    }

    pub(super) fn show(&mut self, sel: Sel, cx: &mut Context<Self>) {
        if let Sel::Account(target, ..) | Sel::Shared(target, _) = &sel {
            self.at = target.clone();
        }
        self.choose(Some(sel), cx);
        self.open(true, cx);
        self.menu = None;
        self.page_scroll.set_offset(Default::default());
        self.read_details(true, cx);
        cx.notify();
    }

    pub(super) fn back_to_list(&mut self, cx: &mut Context<Self>) {
        self.open(false, cx);
        self.menu = None;
    }

    /// A chat changed Luna's settings: which accounts helpers may use is one,
    /// This PC's for every place.
    pub(crate) fn settings_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(pc) = self.native(cx).cloned() {
            pc.update(cx, |pc, cx| pc.load_blocked(cx));
        }
    }

    /// The panel on the place `target`, from another screen. A window of an
    /// action keeps it where it is.
    pub(crate) fn go(&mut self, target: Target, cx: &mut Context<Self>) {
        if self.at == target || self.covered(cx) || self.place_at(&target, cx).is_none() {
            return;
        }
        self.at = target;
        self.choose(None, cx);
        self.menu = None;
        self.open(false, cx);
        self.settle(cx);
        cx.notify();
    }

    /// One account's page, from another screen. Where its place is not
    /// connected or no longer has it, that is said: the page that is up then is
    /// another account's.
    pub(crate) fn show_account(&mut self, target: Target, account: &AccountRef, cx: &mut Context<Self>) {
        let sel = Sel::Account(target, account.provider, account.name.clone());
        self.wanted = Some(sel.clone());
        self.show(sel, cx);
        self.settle(cx);
    }

    fn moved(&mut self, place: &Entity<Place>, moved: &Moved, cx: &mut Context<Self>) {
        let target = place.read(cx).target();
        match moved {
            Moved::Added { form, provider, name } => {
                let sel = Sel::Account(target, *provider, name.clone());
                if self.adding.as_ref().is_some_and(|adding| Rc::downgrade(&adding.form).ptr_eq(form)) {
                    self.adding = None;
                    self.show(sel, cx);
                } else {
                    let text = format!("{} was added. Sign in on its page.", self.named(&sel, cx));
                    self.say_late(Some(sel), Tone::Done, text);
                }
            }
            Moved::NotAdded { form, provider, name, why } => {
                match self.adding.as_mut().filter(|adding| Rc::downgrade(&adding.form).ptr_eq(form)) {
                    Some(adding) => (adding.busy, adding.problem) = (false, Some(why.clone())),
                    None => {
                        let sel = Sel::Account(target, *provider, name.clone());
                        let text = format!("{} was not added: {}", self.named(&sel, cx), Self::displayed(place, why, cx));
                        self.say_late(Some(sel), Tone::Trouble, text);
                    }
                }
            }
            Moved::Renamed { provider, from, to } => {
                if self.chosen == Some(Sel::Account(target.clone(), *provider, from.clone())) {
                    self.choose(Some(Sel::Account(target, *provider, to.clone())), cx);
                }
            }
            Moved::Late { of, told } => {
                let who = match of {
                    Some(sel) => self.named(sel, cx),
                    None => self.place_at(&target, cx).map(|(name, _)| name.clone()).unwrap_or_default(),
                };
                let (tone, text) = match told {
                    Ok(said) => (Tone::Done, said),
                    Err(why) => (Tone::Trouble, why),
                };
                self.say_late(of.clone(), tone, format!("{who}: {}", Self::displayed(place, text, cx)));
            }
            Moved::RootStays(why) => {
                self.say_late(None, Tone::Trouble, format!("The accounts folder stays the one it was: {why}"));
            }
        }
        cx.notify();
    }

    /// A page's name in a line that stands on another: the place too, where
    /// there are several.
    fn named(&self, sel: &Sel, cx: &App) -> String {
        let (name, at) = match sel {
            Sel::Account(at, provider, name) => (format!("{}/{name}", provider.key()), Some(at)),
            Sel::Shared(at, cli) => (format!("Shared settings, {}", cli.label()), Some(at)),
            Sel::Closed(provider, name) => (format!("{}/{name}", provider.key()), None),
        };
        match at.filter(|_| self.places.len() > 1).and_then(|at| self.place_at(at, cx)) {
            Some((place, _)) => format!("{name} on {place}"),
            None => name,
        }
    }

    fn displayed(place: &Entity<Place>, text: &str, cx: &App) -> String {
        place.read(cx).models.host.session_paths().display_message(text).into_owned()
    }

    /// One line for each page: the newest.
    fn say_late(&mut self, of: Option<Sel>, tone: Tone, text: String) {
        self.late.retain(|late| late.of != of);
        self.late.push(Late { of, tone, text });
    }

    /// Closes the form of a new account; whether it was up. One the core is
    /// making goes on.
    fn leave_form(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(adding) = self.adding.take() else { return false };
        if adding.busy {
            let sel = Sel::Account(adding.at.clone(), adding.provider, adding.name.read(cx).value().trim().to_owned());
            let text = format!("Luna is still adding {}. It comes into the list once it is made.", self.named(&sel, cx));
            self.say_late(Some(sel), Tone::Working, text);
        }
        true
    }

    /// The place these models are of.
    pub(crate) fn place_of(&self, models: &Models, cx: &App) -> Option<Entity<Place>> {
        self.places.iter().find(|(_, place)| place.read(cx).belongs_to(models)).map(|(_, place)| place.clone())
    }

    // ------------------------------------------------------ over the panel

    /// Whether a window or a question is over the panel.
    fn covered(&self, cx: &App) -> bool {
        self.adding.is_some() || self.asking_root.is_some() || self.places.iter().any(|(_, place)| place.read(cx).covered())
    }

    /// Esc and the close box: what is over the panel goes first.
    pub(crate) fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        cx.notify();
        if self.menu.take().is_some() {
            self.focus.focus(window, cx);
            return false;
        }
        // The last one drawn is on top: a place's over the panel's own.
        let top = self.places.iter().rev().find(|(_, place)| place.read(cx).covered()).map(|(_, place)| place.clone());
        if let Some(place) = top {
            return place.update(cx, |place, cx| place.may_close(window, cx));
        }
        if self.leave_form(cx) || self.asking_root.take().is_some() {
            self.focus.focus(window, cx);
            return false;
        }
        true
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let _ = self.layer.update(cx, |l, cx| l.close(cx));
    }

    /// Whether a sign-in terminal has the keyboard: Esc is then the CLI's,
    /// not this window's.
    pub(crate) fn login_has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.places.iter().any(|(_, place)| place.read(cx).login_has_keyboard(window, cx))
    }

    /// Whether some place can take a new account.
    pub(super) fn can_add(&self, cx: &App) -> bool {
        self.places.iter().any(|(_, place)| place.read(cx).can_add(cx))
    }

    /// The form of a new account, over the panel.
    pub(crate) fn ask_add(&mut self, provider: Option<Provider>, at: Option<Target>, window: &mut Window, cx: &mut Context<Self>) {
        let asked = at.unwrap_or_else(|| self.at.clone());
        let takes = |(_, place): &&(String, Entity<Place>)| place.read(cx).can_add(cx);
        let Some(at) = self.place_at(&asked, cx).filter(takes).or_else(|| self.places.iter().find(takes)) else { return };
        if self.covered(cx) {
            return;
        }
        let at = at.1.read(cx).target();
        let not_at = self.place_at(&asked, cx).filter(|_| asked != at).map(|(name, _)| name.clone());
        let provider = provider.unwrap_or(match &self.chosen {
            Some(Sel::Account(_, provider, _) | Sel::Shared(_, provider)) => *provider,
            _ => Provider::Claude,
        });
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Your own word for it, such as work"));
        let sub = cx.subscribe_in(&name, window, |v, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => v.add(window, cx),
            InputEvent::Change => {
                if let Some(adding) = &mut v.adding {
                    adding.problem = None;
                }
                cx.notify();
            }
            _ => {}
        });
        name.update(cx, |field, cx| field.focus(window, cx));
        self.menu = None;
        self.adding = Some(Adding { form: Rc::new(()), provider, at, not_at, name, problem: None, busy: false, _sub: sub });
        cx.notify();
    }

    /// Adds the account the form names, and opens its sign-in.
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(adding) = self.adding.as_ref().filter(|adding| !adding.busy) else { return };
        let name = adding.name.read(cx).value().trim().to_owned();
        let (form, provider) = (adding.form.clone(), adding.provider);
        let place = self.place_at(&adding.at, cx).map(|(_, place)| place.clone());
        let asked = match (name_problem(&name), place) {
            (Some(why), _) => Err(why.to_owned()),
            (None, Some(place)) => place.update(cx, |place, cx| place.create(&form, provider, &name, window, cx)),
            (None, None) => Err("This environment was removed.".into()),
        };
        let Some(adding) = &mut self.adding else { return };
        adding.busy = asked.is_ok();
        adding.problem = asked.err();
        if adding.problem.is_some() {
            // The button has the focus after a click: back to the name.
            adding.name.update(cx, |field, cx| field.focus(window, cx));
        }
        cx.notify();
    }

    /// The question before another accounts folder; `own`, Luna's.
    pub(super) fn question_up(&mut self, own: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.asking_root = Some(own);
        cx.notify();
    }

    /// The yes to it.
    fn answer_root(&mut self, own: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.asking_root = None;
        self.focus.focus(window, cx);
        if let Some(pc) = self.native(cx).cloned() {
            pc.update(cx, |pc, cx| if own { pc.set_root(String::new(), cx) } else { pc.change_root(window, cx) });
        }
        cx.notify();
    }

    // ------------------------------------------------------------- drawing

    /// `words`, its two lines: the name and how it stands.
    fn row(
        &self,
        id: String,
        sel: Sel,
        words: (String, String),
        beside: Option<AnyElement>,
        d: &Draw<'_>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (name, line) = words;
        let chosen = self.chosen.as_ref() == Some(&sel);
        let focus = self.rows.borrow_mut().entry(id.clone()).or_insert_with(|| cx.focus_handle().tab_stop(true)).clone();
        let selector = id.clone();
        ui::list::row_for(d.p, chosen, &focus)
            .h(u(41.))
            .child(ui::list::two_lines(d.p, chosen, name.clone(), beside, line.clone()))
            .id(SharedString::from(id))
            .selector(move || selector.clone())
            .when(d.free, |of| of.track_focus(&focus))
            .tip(d.tips, d.p, vec![name.into(), line.into()])
            .on_click(cx.listener(move |v, _, _, cx| v.show(sel.clone(), cx)))
    }

    fn account_row(&self, id: String, place: &Place, a: &Account, d: &Draw<'_>, cx: &Context<Self>) -> Stateful<Div> {
        let is = standing(a, place.limits.get(&a.path), place.models.status.read(cx).clock_ms());
        let beside = if is.marked {
            Some(ui::badge(d.p, Some(d.p.error), "!").into_any_element())
        } else {
            is.used
                .map(|used| div().flex().flex_none().w(u(46.)).child(ui::meter(d.p, Some(used), usage_color(d.p, used))).into_any_element())
        };
        self.row(id, Sel::Account(place.target(), a.provider, a.name.clone()), (a.full(), is.line), beside, d, cx)
    }

    fn shared_row(&self, id: String, place: &Place, cli: Provider, d: &Draw<'_>, cx: &Context<Self>) -> Stateful<Div> {
        let line = match &place.sync {
            Some(_) => match place.source(cli) {
                Some((from, true)) => format!("off: {}/{from} is gone", cli.key()),
                Some((from, false)) => format!("the others copy {}/{from}", cli.key()),
                None => "off: each has its own".into(),
            },
            None if place.sync_error.is_some() => "not read".into(),
            None => "reading…".into(),
        };
        self.row(id, Sel::Shared(place.target(), cli), (format!("Shared settings, {}", cli.label()), line), None, d, cx)
    }

    /// Why a place's accounts are not listed, for its heading; None while
    /// they are.
    fn away(&self, place: &Place, cx: &App) -> Option<String> {
        if let Some(why) = place.unread(cx) {
            return Some(why);
        }
        if place.is_up(cx) {
            return match (&place.accounts, &place.list_error) {
                (Some(_), _) => None,
                (None, Some(_)) => Some("They cannot be listed.".into()),
                (None, None) => Some("Reading them…".into()),
            };
        }
        let core = place.models.core.read(cx);
        Some(match core.link().state {
            crate::dto::LinkState::Stopped if place.models.workspace.read(cx).environment_start.pending() => "Starting…".into(),
            crate::dto::LinkState::Stopped => "Its accounts show once it runs.".into(),
            _ => format!("{}. Its accounts show once it is connected.", crate::link_label(&place.models, cx).trim_end_matches('…')),
        })
    }

    /// Start for a stopped environment, its page for one in trouble.
    fn way_in(&self, id: &str, name: &str, place: &Place, d: &Draw<'_>, cx: &Context<Self>) -> Option<Stateful<Div>> {
        if place.native() {
            return None;
        }
        Some(match way_in(&place.models, cx)? {
            WayIn::Start => {
                let models = place.models.clone();
                let start: OnClick = Rc::new(move |_, cx| start_environment(models.clone(), cx, |_| true));
                d.link(&format!("{id}-start"), "Start", start)
            }
            WayIn::Open => d.link(&format!("{id}-open"), "Open", self.to_environment(name, cx)),
        })
    }

    fn list(&self, d: &Draw<'_>, cx: &Context<Self>) -> Div {
        let mut col = div().size_full().flex().flex_col().py(u(4.));
        let hint = |text: String| div().flex_none().px(u(12.)).pb(u(4.)).text_color(d.p.text_dim).child(text);
        for (at, (name, place)) in self.places.iter().enumerate() {
            let place = place.read(cx);
            let accounts = place.listed(cx).unwrap_or_default();
            let way = self.way_in(&format!("accounts-place-{at}"), name, place, d, cx);
            if self.places.len() > 1 || accounts.is_empty() {
                // A long name gives way to what stands beside it.
                let of = ui::list::heading(d.p, name.clone()).flex_initial().min_w_0().pr(u(4.));
                let way = way.map(|way| div().flex_none().pb(u(2.)).text_size(u(12.)).font_weight(FontWeight::BOLD).child(way));
                col = col.child(div().flex().flex_none().items_end().pr(u(12.)).child(of).children(way));
            }
            if let Some(why) = self.away(place, cx) {
                col = col.child(hint(why));
                continue;
            }
            if accounts.is_empty() {
                col = col.child(hint("No accounts yet.".into()));
            }
            for (i, a) in accounts.iter().enumerate() {
                col = col.child(self.account_row(format!("accounts-row-{at}-{i}"), place, a, d, cx));
            }
            for cli in Provider::ALL {
                if accounts.iter().filter(|a| a.provider == cli).count() > 1 {
                    col = col.child(self.shared_row(format!("accounts-shared-{at}-{}", cli.key()), place, cli, d, cx));
                }
            }
        }
        let closed = self.closed(cx);
        if !closed.is_empty() {
            col = col.child(ui::list::heading(d.p, "Names without an account"));
        }
        for (i, (provider, name)) in closed.into_iter().enumerate() {
            let full = format!("{}/{name}", provider.key());
            let line = "kept from helpers".to_owned();
            col = col.child(self.row(format!("accounts-closed-{i}"), Sel::Closed(provider, name), (full, line), None, d, cx));
        }
        let list = ui::inset(d.p, ui::scroll("accounts-list", d.p, col).tracked(&self.list_scroll)).flex_none();
        if d.narrow { list.w_full() } else { list.w(u(278.)) }
    }

    /// The place the panel is on, where it has no account to show: why, and
    /// what helps.
    fn place_page(&self, d: &Draw<'_>, cx: &Context<Self>) -> Vec<AnyElement> {
        let (name, entity) = match &self.chosen {
            Some(Sel::Account(target, ..) | Sel::Shared(target, _)) => self.place_at(target, cx),
            Some(Sel::Closed(..)) => self.place_at(&Target::ThisPc, cx),
            None => self.place_at(&self.at, cx),
        }
        .map(|(name, place)| (name.clone(), place.clone()))
        .unzip();
        let (Some(name), Some(entity)) = (name, entity) else { return Vec::new() };
        let place = entity.read(cx);
        let title = match &self.chosen {
            Some(Sel::Account(_, provider, account)) => format!("{}/{account}", provider.key()),
            Some(Sel::Shared(_, cli)) => format!("Shared settings, {}", cli.label()),
            Some(Sel::Closed(provider, account)) => format!("{}/{account}", provider.key()),
            None => name.clone(),
        };
        let mut out = vec![self.head(title, None, None, d, cx).into_any_element()];
        match self.away(place, cx) {
            Some(why) => {
                let way = self.way_in("accounts-place", &name, place, d, cx);
                let why = if self.chosen.is_some() && self.places.len() > 1 { format!("{name}: {why}") } else { why };
                let open = crate::banner::settings_opens(&place.models, cx).then(|| {
                    let open = place.act(|place, _, cx| place.models.open_unread_settings(cx));
                    d.button(Button::new("accounts-settings-open", "Open the file").small(), true, open)
                });
                let row = div().flex().flex_none().flex_wrap().items_center().gap(u(8.)).child(ui::note(d.p, why)).children(open);
                let row = row.children(way);
                out.push(row.selector(|| "accounts-away".into()).into_any_element());
            }
            None if self.chosen.is_some() => out.push(ui::note(d.p, "Reading it…").into_any_element()),
            None => {
                let to = place.target();
                let add = self.act(cx, move |v, window, cx| v.ask_add(None, Some(to.clone()), window, cx));
                let add = d.button(Button::new("accounts-place-add", "Add account…").gel(), place.can_add(cx), add);
                out.push(ui::note(d.p, format!("No accounts on {name} yet. An account is signed in where it runs.")).into_any_element());
                out.push(div().flex().flex_none().child(add).into_any_element());
            }
        }
        out
    }

    fn page(&self, d: &Draw<'_>, cx: &Context<Self>) -> Stateful<Div> {
        let here = self.chosen.as_ref().filter(|sel| matches!(self.stands(sel, cx), Stands::Here));
        let parts = match here {
            Some(Sel::Account(target, provider, name)) => {
                let held = self.place_at(target, cx).and_then(|(of, place)| {
                    let account = place.read(cx).listed(cx)?.iter().find(|a| a.provider == *provider && a.name == *name)?;
                    Some(self.account_page(of, place, account, d, cx))
                });
                held.unwrap_or_default()
            }
            Some(Sel::Shared(target, cli)) => {
                self.place_at(target, cx).map(|(of, place)| self.shared_page(of, place, *cli, d, cx)).unwrap_or_default()
            }
            Some(Sel::Closed(provider, name)) => self.closed_page(*provider, name, d, cx),
            None => self.place_page(d, cx),
        };
        let area = div().size_full().flex().flex_col().gap(u(8.)).px(u(4.)).pb(u(4.)).children(parts);
        // A menu is drawn over the scrolled page and would stay where it was.
        let menu_up = self.menu.is_some();
        let dismiss = self.act(cx, |v, _, cx| {
            v.menu = None;
            cx.notify();
        });
        div()
            .id("accounts-page-body")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .on_scroll(move |_, window, cx| {
                if menu_up {
                    dismiss(window, cx);
                }
            })
            .child(ui::scroll("accounts-page", d.p, area).tracked(&self.page_scroll))
    }

    /// What is wrong with the accounts of a place as a whole.
    fn overs(&self, d: &Draw<'_>, cx: &Context<Self>) -> Vec<Div> {
        let mut lines = Vec::new();
        for (at, (name, entity)) in self.places.iter().enumerate() {
            let place = entity.read(cx);
            let listed = place.list_error.is_none();
            let Some(why) =
                place.list_error.as_ref().or(place.root_error.as_ref()).filter(|_| place.is_up(cx) && place.unread(cx).is_none())
            else {
                continue;
            };
            let paths = place.models.host.session_paths();
            let what = if listed {
                "Luna cannot tell which folder the accounts are in.".into()
            } else if self.places.len() > 1 {
                format!("Luna cannot read the accounts on {name}.")
            } else {
                "Luna cannot read the accounts.".into()
            };
            let again = place.act(|place, _, cx| place.read_again(cx));
            let again = d.button(Button::new(format!("accounts-again-{at}"), "Try again").small(), true, again);
            let other = place.native().then(|| {
                let ask = self.act(cx, |v, window, cx| v.question_up(false, window, cx));
                d.button(Button::new("accounts-over-root", "Choose another…").small(), place.can_change_root(cx), ask)
            });
            let words = div().flex_1().min_w(u(200.)).child(format!("{what} {}", paths.display_message(why)));
            let line = div().flex().flex_wrap().items_center().gap(u(8.)).child(words).child(again).children(other);
            lines.push(ui::alert_content(d.p, Tone::Trouble, line).flex_none().selector(move || format!("accounts-over-{at}")));
        }
        lines
    }

    /// What came of things asked on pages that are no longer up.
    fn lates(&self, d: &Draw<'_>, cx: &Context<Self>) -> Vec<Div> {
        let line = |(at, late): (usize, &Late)| {
            let of = late.of.clone();
            let away = self.act(cx, move |v, _, cx| {
                v.late.retain(|late| late.of != of);
                cx.notify();
            });
            let away = d.button(Button::new(format!("accounts-late-{at}-ok"), "OK").small(), true, away);
            let words = div().flex_1().min_w(u(200.)).child(late.text.clone());
            let line = div().flex().flex_wrap().items_center().gap(u(8.)).child(words).child(away);
            ui::alert_content(d.p, late.tone, line).flex_none().selector(move || format!("accounts-late-{at}"))
        };
        self.late.iter().enumerate().map(line).collect()
    }

    /// Add account… and the accounts folder, in the title bar.
    fn controls(&self, some: bool, d: &Draw<'_>, cx: &Context<Self>) -> Div {
        let row = div().flex().flex_1().justify_end().gap(u(6.));
        let row = row.when(some, |row| {
            let add = self.act(cx, |v, window, cx| v.ask_add(None, None, window, cx));
            row.child(d.button(Button::new("accounts-add", "Add account…").gel(), self.can_add(cx), add))
        });
        let Some(pc) = self.native(cx).map(|pc| pc.read(cx)).filter(|pc| pc.is_up(cx) && pc.unread(cx).is_none()) else { return row };
        let ready = pc.can_change_root(cx);
        let path = pc
            .root
            .as_ref()
            .map_or_else(|| if pc.root_error.is_some() { "Not known" } else { "Reading it…" }.to_owned(), |r| r.path.clone());
        let ask = |own| self.act(cx, move |v, window, cx| v.question_up(own, window, cx));
        let own = pc.root.as_ref().is_some_and(|r| !r.is_default);
        let lines = vec![
            Line::Item(MenuItem::information("accounts-root-path", path.clone()).truncate(d.tips, vec![path.into()])),
            Line::Rule,
            Line::Item(MenuItem::new("accounts-root-change", "Choose another…", ask(false)).enabled(ready).keyboard()),
            Line::Item(MenuItem::new("accounts-root-default", "Use Luna's own", ask(true)).enabled(ready && own).keyboard()),
        ];
        row.child(self.menu_button(Menu::Folder, if d.narrow { "Folder" } else { "Accounts folder" }, lines, u(280.), d, cx))
    }

    fn root_sheet(&self, own: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let (title, body, yes) = root_question(own, self.native(cx).and_then(|pc| pc.read(cx).root.as_ref()));
        let on_yes = self.act(cx, move |v, window, cx| v.answer_root(own, window, cx));
        let on_no = self.act(cx, |v, window, cx| {
            v.asking_root = None;
            v.focus.focus(window, cx);
            cx.notify();
        });
        Confirm { title: title.into(), body: body.into(), yes: yes.into(), danger: false, on_yes: Some(on_yes), on_no }
            .render(p, "accounts-root-ask")
    }

    fn add_sheet(&self, adding: &Adding, p: &Palette, tips: bool, cx: &Context<Self>) -> Div {
        let free = !adding.busy;
        let cli = Provider::ALL.into_iter().fold(Segmented::new().keyboard().enabled(free), |row, provider| {
            row.segment(Segment {
                id: format!("accounts-add-{}", provider.key()),
                label: provider.label().into(),
                on: provider == adding.provider,
                tip: None,
                on_click: self.act(cx, move |v, _, cx| {
                    if let Some(adding) = &mut v.adding {
                        (adding.provider, adding.problem) = (provider, None);
                    }
                    cx.notify();
                }),
            })
        });
        let field = |label: &'static str, control: AnyElement| {
            let label = div().flex_none().w(u(50.)).font_weight(FontWeight::BOLD).child(label);
            div().flex().items_center().gap(u(10.)).child(label).child(control)
        };
        let name = div().flex_1().min_w_0().child(ui::field(p, &adding.name, free).selector(|| "accounts-add-name".into()));
        let not_at = adding.not_at.as_ref().map(|asked| {
            let at = self.place_at(&adding.at, cx).map(|(name, _)| name.as_str()).unwrap_or_default();
            let words = format!("{asked} cannot take a new account now, so this one goes to {at}.");
            ui::marked(p, Tone::Attention, div().selector(|| "accounts-add-not-at".into()).child(words))
        });
        let under = match &adding.problem {
            Some(why) => ui::alert(p, Tone::Trouble, why.clone()).selector(|| "accounts-add-problem".into()),
            None => ui::note(p, self.folder_of(adding, cx)),
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(u(8.))
            .children(not_at)
            .child(field("For", cli.render(p, tips).into_any_element()))
            .children((self.places.len() > 1).then(|| field("Where", self.wheres(adding, free, p, tips, cx))))
            .child(field("Name", name.into_any_element()))
            .child(under);
        let close = self.act(cx, |v, window, cx| {
            v.leave_form(cx);
            v.focus.focus(window, cx);
            cx.notify();
        });
        let cancel = Button::new("accounts-add-cancel", "Cancel").on_click_rc(close.clone()).render(p).focusable().tab_stop(true);
        let words = if adding.busy { "Adding…" } else { "Add and sign in" };
        let ok = Button::new("accounts-add-ok", words).gel().enabled(free).on_click_rc(self.act(cx, |v, window, cx| v.add(window, cx)));
        let ok = ok.render(p).when(free, |ok| ok.focusable().tab_stop(true));
        ui::sheet(
            p,
            "accounts-add-sheet",
            "Add an account",
            u(490.),
            close,
            body,
            div().flex().justify_end().gap(u(6.)).child(cancel).child(ok),
        )
    }

    /// Where the new account's folder will be, as far as Luna knows.
    fn folder_of(&self, adding: &Adding, cx: &App) -> String {
        let name = adding.name.read(cx).value().trim().to_owned();
        let place = self.place_at(&adding.at, cx);
        match place.and_then(|(_, place)| place.read(cx).root.clone()) {
            Some(root) => {
                let name = if name.is_empty() { "<name>" } else { &name };
                let path = std::path::Path::new(&root.path).join(provider_dir(adding.provider)).join(name);
                format!("Luna makes the folder {} for it. Next you sign in.", path.display())
            }
            None => "Luna makes a folder for it there. Next you sign in.".into(),
        }
    }

    /// The places a new account can be in.
    fn wheres(&self, adding: &Adding, free: bool, p: &Palette, tips: bool, cx: &Context<Self>) -> AnyElement {
        let places = self.places.iter().map(|(name, place)| {
            let place = place.read(cx);
            (name.clone(), place.target(), place.can_add(cx))
        });
        let pick = |target: Target| {
            self.act(cx, move |v, _, cx| {
                v.menu = None;
                if let Some(adding) = &mut v.adding {
                    (adding.at, adding.not_at, adding.problem) = (target.clone(), None, None);
                }
                cx.notify();
            })
        };
        // Only those that can take one now.
        let places: Vec<_> = places.filter(|(_, target, can)| *can || *target == adding.at).collect();
        if places.len() <= PLACES_SIDE_BY_SIDE {
            let row = places.into_iter().enumerate().fold(Segmented::new().keyboard().enabled(free), |row, (i, (name, target, _))| {
                row.segment(Segment {
                    id: format!("accounts-add-where-{i}"),
                    label: name.into(),
                    on: target == adding.at,
                    tip: None,
                    on_click: pick(target),
                })
            });
            return row.render(p, tips).into_any_element();
        }
        let face = places.iter().find(|(_, target, _)| *target == adding.at).map(|(name, ..)| name.clone()).unwrap_or_default();
        let set = |menu: Option<Menu>| {
            self.act(cx, move |v, _, cx| {
                v.menu = menu.filter(|menu| v.menu != Some(*menu));
                cx.notify();
            })
        };
        let items = places.into_iter().map(|(name, target, _)| DropItem {
            label: name.into(),
            chosen: target == adding.at,
            enabled: true,
            group: None,
            pick: pick(target),
        });
        let dropdown = Dropdown {
            id: Menu::Where.id().into(),
            face: face.into(),
            open: free && self.menu == Some(Menu::Where),
            enabled: free,
            width: u(220.),
            items: items.collect(),
            on_toggle: set(Some(Menu::Where)),
            on_close: set(None),
        };
        dropdown.render_fitted(p, u(280.), tips).when(free, |of| of.focusable().tab_stop(true)).into_any_element()
    }

    // -------------------------------------------------------------- driver

    /// `accounts-target <place>`, and what the clicks on the place's `n`th
    /// account do: `account|signin|rename|delete|edit-account|hooks <n>`,
    /// `paste-settings <n>|...` (place/paste.rs); `account-shared
    /// claude|codex`, `account-closed <cli>/<name>`, `adding [<cli> [name]]`,
    /// `add-account <cli> <name>`, `accounts-copy claude|codex`, `accounts-menu more|folder|parent|where`,
    /// `accounts-root own|other`, `untrust <n>`, the `n`th folder on the page
    /// up, `rename-to <name>`, `yes`, and `config
    /// <verb> …` (editor.rs).
    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn drive(&mut self, verb: &str, rest: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (first, more) = rest.split_once(' ').unwrap_or((rest, ""));
        let cli = |key: &str| Provider::ALL.into_iter().find(|p| p.key() == key);
        if verb == "accounts-target" {
            let to = self.places.iter().find(|(name, _)| name == rest).map(|(_, place)| place.read(cx).target());
            return to.map(|to| self.go(to, cx)).is_some();
        }
        let Some(place) = self.place(cx).cloned() else { return false };
        let nth = || {
            let i = first.parse::<usize>().ok()?;
            let place = place.read(cx);
            Some((
                i,
                Sel::Account(place.target(), place.accounts.as_ref()?.get(i)?.provider, place.accounts.as_ref()?.get(i)?.name.clone()),
            ))
        };
        match verb {
            "account" | "signin" | "rename" | "delete" | "edit-account" | "hooks" => {
                let Some((i, sel)) = nth() else { return false };
                self.show(sel, cx);
                place.update(cx, |place, cx| match verb {
                    "signin" => place.sign_in_nth(i, window, cx),
                    "rename" => place.rename_nth(i, window, cx),
                    "delete" => place.ask_delete(i, cx),
                    "edit-account" => place.edit_nth(i, window, cx),
                    "hooks" => {
                        place.hooks_nth(i, window, cx);
                    }
                    _ => {}
                });
            }
            "paste-settings" => {
                if let Some((_, sel)) = nth() {
                    self.show(sel, cx);
                }
                return place.update(cx, |place, cx| place.paste_drive(rest, window, cx));
            }
            "account-shared" => {
                let Some(cli) = cli(first) else { return false };
                self.show(Sel::Shared(self.at.clone(), cli), cx);
            }
            "account-closed" => {
                let Some((cli, name)) = first.split_once('/').and_then(|(key, name)| Some((cli(key)?, name))) else { return false };
                self.show(Sel::Closed(cli, name.to_owned()), cx);
            }
            "accounts-copy" => {
                let Some(cli) = cli(first) else { return false };
                place.update(cx, |place, cx| place.ask_sync(cli, cx));
            }
            "adding" | "add-account" => {
                self.ask_add(cli(first), None, window, cx);
                let Some(name) = self.adding.as_ref().map(|adding| adding.name.clone()) else { return false };
                name.update(cx, |name, cx| name.set_value(more.to_owned(), window, cx));
                if verb == "add-account" {
                    self.add(window, cx);
                }
            }
            "accounts-menu" => {
                self.menu = match (first, &self.chosen) {
                    ("more", _) => Some(Menu::More),
                    ("folder", _) => Some(Menu::Folder),
                    ("where", _) => Some(Menu::Where),
                    ("parent", Some(Sel::Shared(_, cli))) => Some(Menu::Parent(*cli)),
                    _ => return false,
                };
                cx.notify();
            }
            "accounts-root" => self.question_up(first == "own", window, cx),
            "untrust" => {
                let Some((place, account)) = self.chosen.as_ref().and_then(|sel| self.account(sel, cx)) else { return false };
                return first.parse().is_ok_and(|n| place.update(cx, |place, cx| place.untrust_nth(&account, n, cx)));
            }
            "rename-to" => place.update(cx, |place, cx| place.rename_to(rest, window, cx)),
            "yes" => match self.asking_root {
                Some(own) => self.answer_root(own, window, cx),
                None => place.update(cx, |place, cx| place.answer_yes(cx)),
            },
            "config" => return place.update(cx, |place, cx| place.editor_drive(first, more, window, cx)),
            _ => return false,
        }
        true
    }

    /// A sign-in's session and its phase, for the driver's `panels`.
    #[cfg(luna_test)]
    pub(crate) fn login_state(&self, cx: &App) -> Option<String> {
        self.places.iter().find_map(|(_, place)| place.read(cx).login_state(cx))
    }

    #[cfg(luna_test)]
    pub(crate) fn account_state(&self, cx: &App) -> String {
        self.place(cx).map_or_else(|| "target Removed accounts [] rename-ready false".into(), |place| place.read(cx).account_state(cx))
    }

    /// The page up, for the tests: its account, or what else it is.
    #[cfg(test)]
    pub(crate) fn shown(&self) -> Option<String> {
        self.chosen.as_ref().map(|sel| match sel {
            Sel::Account(_, provider, name) => format!("{}/{name}", provider.key()),
            Sel::Shared(_, cli) => format!("shared {}", cli.key()),
            Sel::Closed(provider, name) => format!("closed {}/{name}", provider.key()),
        })
    }

    /// The new account's name field, while its form is up.
    #[cfg(test)]
    pub(crate) fn add_field(&self) -> Option<Entity<InputState>> {
        self.adding.as_ref().map(|adding| adding.name.clone())
    }

    /// The lines of what came too late for its page.
    #[cfg(test)]
    pub(crate) fn lates_said(&self) -> Vec<&str> {
        self.late.iter().map(|late| late.text.as_str()).collect()
    }

    /// The page up, by its account's name and place.
    #[cfg(test)]
    pub(crate) fn page_named(&self, cx: &App) -> Option<String> {
        self.chosen.as_ref().map(|sel| self.named(sel, cx))
    }

    /// What the form of a new account says went wrong.
    #[cfg(test)]
    pub(crate) fn add_problem(&self) -> Option<&str> {
        self.adding.as_ref()?.problem.as_deref()
    }
}

impl Render for AccountsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.models.shell.read(cx).palette();
        let narrow = crate::scale::width(window) < NARROW;
        if std::mem::replace(&mut self.narrow, narrow) != narrow {
            self.open(self.opened, cx);
        }
        let d = Draw { p: &p, tips: ui::tips_on(window), narrow, free: !self.covered(cx) };
        let close = self.act(cx, |v, window, cx| {
            if v.may_close(window, cx) {
                v.close(cx);
            }
        });
        // None anywhere, and none of a place that could not be read.
        let none =
            self.places.iter().all(|(_, place)| place.read(cx).listed(cx).is_some_and(<[_]>::is_empty)) && self.closed(cx).is_empty();
        let body = div().flex().flex_col().flex_1().min_h_0().p(u(if d.narrow { 8. } else { 10. })).gap(u(8.));
        let body = body.children(self.overs(&d, cx)).children(self.lates(&d, cx));
        let body = if none {
            let area = div().size_full().flex().flex_col().items_center().p(u(16.)).child(self.first(&d, cx));
            body.child(div().flex_1().min_h_0().child(ui::scroll("accounts-first-scroll", &p, area)))
        } else {
            body.child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(u(10.))
                    .when(!d.narrow || !self.opened, |of| of.child(self.list(&d, cx)))
                    .when(!d.narrow || self.opened, |of| of.child(self.page(&d, cx))),
            )
        };
        let mut over = Vec::new();
        over.extend(self.asking_root.map(|own| self.root_sheet(own, &p, cx).into_any_element()));
        over.extend(self.adding.as_ref().map(|adding| self.add_sheet(adding, &p, d.tips, cx).into_any_element()));
        for (_, place) in &self.places {
            over.extend(place.read(cx).overlays(&p, cx));
        }
        ui::frame_with_controls(&p, "accounts", "Accounts", u(1240.), close, body, self.controls(!none, &d, cx))
            .h(u(1080.))
            .relative()
            .track_focus(&self.focus)
            .children(over)
    }
}

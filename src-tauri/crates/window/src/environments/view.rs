//! The Environments panel: the list of them, each with a line on how it
//! stands, and the page of the one chosen. In a narrow window one of the two
//! is up at a time.
use super::state::{self, Act, Seen, Standing, Tone};
use super::store::{Docker, Store, forget_done, guest};
use super::{Doing, Environment, EnvironmentWork, Intent};
use crate::dialogs::environment as asks;
use crate::host::Attachment;
use crate::identity::{MAX_ENVIRONMENT_NAME, Target};
use crate::kit::{self as ui, Button, Line, MenuItem, OnClick, Tipped};
use crate::models::Models;
use crate::panels::{self, Panel, PanelLayer, Provider, ask, cmd};
use crate::scale::u;
use crate::selector::Selector;
use crate::settings::CliVersions;
use crate::status::vitals::provider_key;
use crate::theme::Palette;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Context, Div, Entity, FocusHandle, FontWeight, HighlightStyle, InteractiveElement, IntoElement,
    ParentElement, Render, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement, Styled, StyledText, Subscription, WeakEntity,
    Window, anchored, deferred, div, relative,
};
use gpui_component::input::{InputEvent, InputState};
use serde_json::json;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Below it the list and the page take turns.
const NARROW: f32 = 800.;
const MORE: &str = "environment-more";
const FOLDERS: &str = "Containers started from it can read these without asking. Writing needs your yes each time. Luna refuses your profile, whole \
     drives, its own data and the accounts' folders.";
const NOT_MOUNTED: &str = "The folders are not mounted into the environment itself. Paste or drop files into a chat to copy them in. If Docker \
     Desktop limits file sharing, allow the folders there too.";

/// What a running environment told of itself, for its page.
struct Holds {
    scope: Attachment,
    clis: [Option<String>; 2],
    trusted: Option<Vec<String>>,
    _sub: Subscription,
}

pub struct EnvironmentsPanel {
    pub(super) models: Models,
    layer: WeakEntity<PanelLayer>,
    pub(crate) store: Entity<Store>,
    pub(crate) focus: FocusHandle,
    /// By name: one that is being made has no ID yet, and keeps its page as
    /// it gets one.
    chosen: Option<String>,
    /// In a narrow window: the page is up, not the list.
    opened: bool,
    /// The name asked for where there is none yet.
    name: Entity<InputState>,
    problem: Option<String>,
    more: bool,
    holds: HashMap<String, Holds>,
    rows: RefCell<HashMap<String, FocusHandle>>,
    list_scroll: ScrollHandle,
    page_scroll: ScrollHandle,
    tips: bool,
    _subs: Vec<Subscription>,
}

/// One of the list.
struct Entry {
    name: String,
    /// None for one that is being made, or was not.
    id: Option<String>,
    is: Standing,
    /// The update it offers, for the button drawn for it.
    intent: Option<Intent>,
}

impl EnvironmentsPanel {
    pub fn new(models: Models, layer: WeakEntity<PanelLayer>, window: &mut Window, cx: &mut Context<Self>) -> EnvironmentsPanel {
        models.core.update(cx, |core, _| forget_done(core));
        let store = cx.new(|cx| Store::new(models.clone(), true, cx));
        let name = asks::name_field(window, cx);
        let subs = vec![
            cx.observe(&models.shell, |_, _, cx| cx.notify()),
            cx.observe(&store, |v, _, cx| v.changed(cx)),
            cx.subscribe_in(&name, window, |v, _, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } => v.create_first(cx),
                InputEvent::Change => {
                    v.problem = None;
                    cx.notify();
                }
                _ => {}
            }),
        ];
        let mut panel = EnvironmentsPanel {
            models,
            layer,
            store,
            focus: cx.focus_handle(),
            chosen: None,
            opened: false,
            name,
            problem: None,
            more: false,
            holds: HashMap::new(),
            rows: Default::default(),
            list_scroll: ScrollHandle::new(),
            page_scroll: ScrollHandle::new(),
            tips: false,
            _subs: subs,
        };
        panel.changed(cx);
        panel
    }

    fn act(&self, cx: &Context<Self>, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> OnClick {
        let this = cx.weak_entity();
        Rc::new(move |window, cx| {
            let _ = this.update(cx, |v, cx| f(v, window, cx));
        })
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.read_holds(cx);
        cx.notify();
    }

    /// Asks each environment that is up for what its page shows, once a
    /// connection.
    fn read_holds(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<_> = self.store.read(cx).rows().iter().map(|row| row.id.clone()).collect();
        self.holds.retain(|id, holds| ids.contains(id) && holds.scope.ensure_current().is_ok());
        for id in ids {
            let Some(guest) = guest(&id, cx).filter(|guest| guest.core.read(cx).link().state == crate::dto::LinkState::Up) else {
                continue;
            };
            let scope = Attachment::capture(&guest.host);
            if scope.ensure_current().is_err() || self.holds.get(&id).is_some_and(|holds| holds.scope.same(&scope)) {
                continue;
            }
            // Its accounts are the workspace's.
            let sub = cx.observe(&guest.workspace, |_, _, cx| cx.notify());
            self.holds.insert(id.clone(), Holds { scope: scope.clone(), clis: [None, None], trusted: None, _sub: sub });
            self.read_versions(&id, scope.clone(), cx);
            let trusted = ask::<Vec<String>>(&scope, cmd::CODEX_TRUSTED_ROOTS, json!({}));
            cx.spawn(async move |this, cx| {
                let trusted = trusted.await.ok();
                let _ = this.update(cx, |v, cx| {
                    if let Some(holds) = v.holds.get_mut(&id).filter(|holds| holds.scope.same(&scope)) {
                        holds.trusted = trusted;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    fn read_versions(&self, id: &str, scope: Attachment, cx: &mut Context<Self>) {
        for (i, provider) in Provider::ALL.into_iter().enumerate() {
            let answer = ask::<Option<CliVersions>>(&scope, cmd::CLI_VERSIONS, json!({ "provider": provider }));
            let (id, scope) = (id.to_owned(), scope.clone());
            cx.spawn(async move |this, cx| {
                let version = answer.await.ok().flatten().and_then(|versions| versions.current().map(|row| row.version.clone()));
                let _ = this.update(cx, |v, cx| {
                    if let Some(holds) = v.holds.get_mut(&id).filter(|holds| holds.scope.same(&scope)) {
                        holds.clis[i] = version;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    /// The versions of the CLIs moved in an environment.
    pub(crate) fn versions_moved(&mut self, models: &Models, cx: &mut Context<Self>) {
        if let Target::Docker(id) = models.host.binding().target
            && let Some(holds) = self.holds.get(id.as_str())
        {
            self.read_versions(id.as_str(), holds.scope.clone(), cx);
        }
    }

    /// Esc and the close box: an open menu goes first.
    pub(crate) fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        let go = !std::mem::take(&mut self.more);
        cx.notify();
        go
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let _ = self.layer.update(cx, |l, cx| l.close(cx));
    }

    /// The page of the environment called `name`.
    pub(crate) fn show(&mut self, name: &str, cx: &mut Context<Self>) {
        self.chosen = Some(name.to_owned());
        self.opened = true;
        self.more = false;
        self.page_scroll.set_offset(Default::default());
        cx.notify();
    }

    fn standing(&self, row: &Environment, cx: &App) -> Standing {
        let store = self.store.read(cx);
        let core = self.models.core.read(cx);
        let guest = guest(&row.id, cx);
        let start = guest.as_ref().map(|guest| &guest.workspace.read(cx).environment_start);
        let recorded = store.recorded(&row.id, cx);
        let not_made = store.not_made(cx).filter(|(name, _)| *name == row.name);
        let failed = match core.environment_work.get(&row.id) {
            Some(EnvironmentWork::Failed { reason, command, .. }) => Some((reason.as_str(), Some(*command))),
            Some(_) => None,
            None => recorded.and_then(|entry| Some((entry.result.as_ref()?.as_ref().err()?.as_str(), None))),
        };
        let failed = failed.or_else(|| not_made.as_ref().map(|(_, why)| (why.as_str(), Some(cmd::ENVIRONMENT_CREATE))));
        let starting = start.is_some_and(|start| start.pending());
        let doing = store.pending(&row.id, cx).or(starting.then_some(Doing::Starting));
        let link = guest.as_ref().map(|guest| guest.core.read(cx).link());
        let control = match store.delivery.get(&row.id) {
            Some(change) => change.error.as_deref(),
            None => row.control_error.as_deref(),
        };
        let mut is = state::standing(&Seen {
            row,
            revision: store.revision(),
            docker: &store.docker(),
            doing,
            at: recorded.filter(|entry| entry.result.is_none()).and_then(|entry| entry.phase.at()),
            failed,
            start_failed: match start {
                Some(crate::workspace::EnvironmentStart::Failed(why)) => Some(why),
                _ => None,
            },
            link,
            control,
            accounts: guest.as_ref().and_then(|guest| guest.workspace.read(cx).accounts()).map(<[_]>::len),
            held: guest.as_ref().is_some_and(|guest| guest.workspace.read(cx).frozen()),
        });
        if let Some((_, why)) = store.error.as_ref().filter(|(id, _)| *id == row.id) {
            is.why.push(why.clone());
        }
        is
    }

    /// The list: every environment there is, and the one that is being made
    /// or was not, while it has no row of its own.
    fn entries(&self, cx: &App) -> Vec<Entry> {
        let store = self.store.read(cx);
        let listed = |row: &Environment| Entry {
            name: row.name.clone(),
            id: Some(row.id.clone()),
            is: self.standing(row, cx),
            intent: row.intent(store.revision()),
        };
        let mut entries: Vec<_> = store.rows().iter().map(listed).collect();
        if let Some(name) = store.making(cx).filter(|name| store.named(name).is_none()) {
            entries.push(Entry { name, id: None, is: state::being_made(), intent: None });
        } else if let Some((name, why, looked)) = store.left_nothing(cx) {
            entries.push(Entry { name, id: None, is: state::not_made(why, looked), intent: None });
        }
        entries
    }

    /// Makes one called `name`, or says why not.
    fn make(&mut self, name: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let named = |b: u8| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-');
        if name.is_empty() {
            return Err("Give it a name.".into());
        }
        if !name.as_bytes()[0].is_ascii_lowercase() || !name.bytes().all(named) {
            return Err("Use small letters a to z, digits and hyphens, a letter first.".into());
        }
        if name.len() > MAX_ENVIRONMENT_NAME {
            return Err("That name is too long.".into());
        }
        let store = self.store.read(cx);
        if store.named(name).is_some() {
            return Err(format!("{name} is there already."));
        }
        if let Some(why) = store.cannot_make(cx) {
            return Err(why);
        }
        self.store.update(cx, |store, cx| store.create(name, cx));
        self.show(name, cx);
        Ok(())
    }

    fn create_first(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        self.problem = self.make(&name, cx).err();
        cx.notify();
    }

    fn ask_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let make = Rc::new(move |name: &str, cx: &mut App| {
            this.update(cx, |v, cx| v.make(name, cx)).unwrap_or_else(|_| Err("Environments was closed meanwhile.".into()))
        });
        // The dialog's layer may be the one this click came through.
        window.defer(cx, move |window, cx| asks::new(make, window, cx));
    }

    fn click(&self, act: Act, entry: &Entry, cx: &Context<Self>) -> OnClick {
        let (name, id, intent) = (entry.name.clone(), entry.id.clone(), entry.intent.clone());
        self.act(cx, move |v, window, cx| v.run(act, &name, id.as_deref(), intent.clone(), window, cx))
    }

    fn run(&mut self, act: Act, name: &str, id: Option<&str>, intent: Option<Intent>, window: &mut Window, cx: &mut Context<Self>) {
        self.more = false;
        cx.notify();
        match act {
            Act::Make => {
                self.store.update(cx, |store, cx| store.create(name, cx));
                return;
            }
            Act::Drop => return self.store.update(cx, |store, cx| store.drop_making(name, cx)),
            Act::Look => return self.store.update(cx, |store, cx| store.refresh(cx)),
            _ => {}
        }
        let Some(id) = id else { return };
        match act {
            Act::AddAccount => {
                if let Some(guest) = guest(id, cx) {
                    window.defer(cx, move |window, cx| panels::open_for(Panel::Accounts, guest, window, cx));
                }
            }
            Act::Terminal => self.store.update(cx, |store, cx| store.open_terminal(id, cx)),
            Act::Connect => {
                self.store.update(cx, |store, cx| store.attach(id, cx));
            }
            Act::Update | Act::FinishUpdate => {
                if let Some(intent) = intent.filter(|(command, _)| act.command() == Some(command)) {
                    self.store.update(cx, |store, cx| store.maintain(id, intent, window, cx));
                }
            }
            _ => {
                if let Some(command) = act.command() {
                    self.store.update(cx, |store, cx| store.lifecycle(id, command, window, cx));
                }
            }
        }
    }

    // ------------------------------------------------------------- drawing

    fn button(&self, button: Button, enabled: bool, f: OnClick, p: &Palette) -> Stateful<Div> {
        button.enabled(enabled).on_click_rc(f).render(p).when(enabled, |d| d.focusable().tab_stop(true))
    }

    fn link(&self, id: &'static str, label: &'static str, f: OnClick, p: &Palette) -> Stateful<Div> {
        ui::link(id, p, label, true, f).focusable().tab_stop(true)
    }

    fn act_button(&self, act: Act, main: bool, entry: &Entry, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let label = if main { entry.is.main_label().unwrap_or(act.label()) } else { act.label() };
        let button = Button::new(format!("environment-{}", act.key()), label);
        let button = match (main, act) {
            (true, Act::Remove | Act::Forget) => button.danger(),
            (true, _) => button.gel(),
            _ => button,
        };
        let blocked = self.blocked(act, entry, cx);
        let click = self.click(act, entry, cx);
        self.button(button, blocked.is_none(), click, p).tip(
            self.tips && blocked.is_some(),
            p,
            blocked.into_iter().map(SharedString::from).collect(),
        )
    }

    /// Why a button takes no click now.
    fn blocked(&self, act: Act, entry: &Entry, cx: &App) -> Option<String> {
        let store = self.store.read(cx);
        if act == Act::Make {
            return store.cannot_make(cx);
        }
        let row = entry.id.as_deref().and_then(|id| store.row(id))?;
        // What Luna forgets it does not have to look at.
        let forget = act == Act::Forget && row.status == "Engine unavailable" && store.pending(&row.id, cx).is_none();
        (!entry.is.ready && !act.any_time() && !forget).then(|| {
            if row.retry_status() { "Luna is still looking how it is.".into() } else { "Something else is being done to it.".into() }
        })
    }

    fn list(&self, entries: &[Entry], narrow: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let mut col = div().size_full().flex().flex_col().py(u(4.));
        for (i, entry) in entries.iter().enumerate() {
            let chosen = self.chosen.as_deref() == Some(entry.name.as_str());
            let focus = self.rows.borrow_mut().entry(entry.name.clone()).or_insert_with(|| cx.focus_handle().tab_stop(true)).clone();
            let line = entry.is.line();
            let name = entry.name.clone();
            let fill = if entry.is.tone == Tone::Trouble { p.error } else { p.attention };
            let words = div()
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
                        .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::BOLD).child(name.clone()))
                        .children(entry.is.marked().then(|| ui::badge(p, Some(fill), "!"))),
                )
                .child(div().truncate().font_weight(FontWeight::NORMAL).when(!chosen, |d| d.text_color(p.text_dim)).child(line.clone()));
            let id = format!("environment-row-{i}");
            let selector = id.clone();
            col = col.child(
                ui::list::row_for(p, chosen, &focus)
                    .h(u(41.))
                    .child(words)
                    .id(SharedString::from(id))
                    .selector(move || selector.clone())
                    .track_focus(&focus)
                    .tip(self.tips, p, vec![name.clone().into(), line.into()])
                    .on_click(cx.listener(move |v, _, _, cx| v.show(&name, cx))),
            );
        }
        let list = ui::inset(p, ui::scroll("environments-list", p, col).tracked(&self.list_scroll)).flex_none();
        if narrow { list.w_full() } else { list.w(u(278.)) }
    }

    /// The sentence, its name in bold.
    fn say(&self, entry: &Entry, narrow: bool, p: &Palette) -> Div {
        let (before, after) = entry.is.say;
        let text = format!("{before}{}{after}", entry.name);
        let strong = HighlightStyle { color: Some(p.accent()), font_weight: Some(FontWeight::BOLD), ..Default::default() };
        let name = before.len()..before.len() + entry.name.len();
        div()
            .flex_none()
            .selector(|| "environment-say".into())
            .text_size(u(if narrow { 14. } else { 15. }))
            .line_height(relative(1.45))
            .child(StyledText::new(text).with_highlights([(name, strong)]))
    }

    fn head(&self, entry: &Entry, narrow: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let back = self.act(cx, |v, _, cx| {
            v.opened = false;
            v.more = false;
            cx.notify();
        });
        let is = &entry.is;
        let making =
            is.tone == Tone::Busy && entry.id.as_deref().is_none_or(|id| self.store.read(cx).pending(id, cx) == Some(Doing::Making));
        let cancel = self.store.read(cx).making_step(cx).1.filter(|_| making).map(|serial| {
            let click = self.act(cx, move |v, _, cx| v.store.update(cx, |store, cx| store.cancel_create(serial, cx)));
            self.button(Button::new("environment-cancel-create", "Cancel the download"), true, click, p)
        });
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(u(8.))
            .min_h(u(26.))
            .when(narrow, |d| d.child(self.button(Button::new("environment-back", "‹ List"), true, back, p)))
            .child(
                div()
                    .id("environment-title")
                    .flex_1()
                    .min_w(u(80.))
                    .truncate()
                    .text_size(u(14.))
                    .font_weight(FontWeight::BOLD)
                    .child(entry.name.clone())
                    .tip(self.tips, p, vec![entry.name.clone().into()]),
            )
            .children(is.main.map(|act| self.act_button(act, true, entry, p, cx)))
            .children(cancel)
            .children(is.beside.iter().map(|act| self.act_button(*act, false, entry, p, cx)))
            .when(!is.more.is_empty(), |d| d.child(self.more_button(entry, p, cx)))
    }

    fn more_button(&self, entry: &Entry, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let gel = if self.more { ui::Gel::primary(p) } else { ui::Gel::neutral(p) };
        let label = div().flex().items_center().gap(u(2.)).child("More").child(ui::caret(self.more, gel.text, true));
        let toggle = self.act(cx, |v, _, cx| {
            v.more = !v.more;
            cx.notify();
        });
        let list = self.more.then(|| {
            let lines = entry.is.more.iter().map(|&act| {
                let blocked = self.blocked(act, entry, cx);
                let item = MenuItem::new(format!("environment-{}", act.key()), act.label(), self.click(act, entry, cx))
                    .danger(true)
                    .enabled(blocked.is_none());
                Line::Item(item.keyboard())
            });
            let list = ui::menu(&format!("{MORE}-list"), p, u(140.), lines.collect()).on_mouse_down_out(cx.listener(|v, _, _, cx| {
                v.more = false;
                cx.notify();
            }));
            let hung = anchored().snap_to_window_with_margin(u(8.)).anchor(gpui::Anchor::TopRight).child(list);
            div().absolute().top(u(ui::H + 5.)).right_0().child(deferred(hung).with_priority(1))
        });
        self.button(Button::new(MORE, label).on(self.more), true, toggle, p).relative().children(list)
    }

    /// A card's row: its name, what there is of it, and a way on.
    fn held(&self, label: &str, content: impl IntoElement, end: Option<AnyElement>, first: bool, narrow: bool, p: &Palette) -> Div {
        div().flex().flex_col().flex_none().when(!first, |d| d.child(ui::fade(p))).child(
            div()
                .flex()
                .items_start()
                .gap(u(10.))
                .px(u(6.))
                .py(u(5.))
                .child(div().flex_none().w(u(if narrow { 110. } else { 190. })).font_weight(FontWeight::BOLD).child(label.to_owned()))
                .child(div().flex_1().min_w_0().child(content))
                .children(end),
        )
    }

    fn card(p: &Palette, title: &'static str) -> Div {
        ui::card(p).child(div().px(u(6.)).pb(u(2.)).font_weight(FontWeight::BOLD).text_size(u(13.)).child(title))
    }

    fn making(&self, narrow: bool, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        const STEPS: [(&str, &str); 3] =
            [("Download its image", "Large the first time: it can take some minutes."), ("Make the environment", ""), ("Start it", "")];
        let store = self.store.read(cx);
        let (at, _) = store.making_step(cx);
        let (canceling, error) = store.canceling(cx);
        let steps = STEPS.into_iter().enumerate().map(|(i, (what, hint))| {
            let (hint, stands) = match i.cmp(&at) {
                std::cmp::Ordering::Less => ("", "done"),
                std::cmp::Ordering::Equal if canceling => ("The download is being canceled.", "now"),
                std::cmp::Ordering::Equal => (hint, "now"),
                std::cmp::Ordering::Greater => ("", "next"),
            };
            let stands = div()
                .flex_none()
                .map(|d| if stands == "now" { d.font_weight(FontWeight::BOLD) } else { d.text_color(p.text_dim) })
                .child(stands)
                .into_any_element();
            self.held(what, div().text_color(p.text_dim).child(hint), Some(stands), i == 0, narrow, p)
        });
        let card = ui::card(p).children(steps).selector(|| "environment-steps".into()).into_any_element();
        let error = error.map(|why| {
            ui::alert(p, ui::Tone::Trouble, format!("The download was not canceled. {why}"))
                .selector(|| "environment-cancel-error".into())
                .into_any_element()
        });
        std::iter::once(card).chain(error).collect()
    }

    /// Settings, on one of its sections.
    fn to_settings(&self, page: crate::settings::Page, cx: &Context<Self>) -> OnClick {
        self.act(cx, move |_, window, cx| window.defer(cx, move |window, cx| panels::open_settings(page, window, cx)))
    }

    fn holds(&self, row: &Environment, narrow: bool, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let guest = guest(&row.id, cx)?;
        let accounts = guest.workspace.read(cx).accounts();
        let usage = guest.status.read(cx);
        let names = accounts.map(|accounts| {
            let names = accounts.iter().map(|a| {
                let out = usage.accounts().iter().any(|u| u.provider == a.provider && u.name == a.name && u.signed_out());
                format!("{}/{}{}", provider_key(a.provider), a.name, if out { " (not signed in)" } else { "" })
            });
            names.collect::<Vec<_>>().join(", ")
        });
        let any = names.as_ref().is_some_and(|names| !names.is_empty());
        let names = match names {
            None => "Reading them…".to_owned(),
            Some(names) if names.is_empty() => "None yet.".to_owned(),
            Some(names) => names,
        };
        let there = guest.clone();
        let accounts = self.act(cx, move |_, window, cx| {
            let there = there.clone();
            window.defer(cx, move |window, cx| panels::open_for(Panel::Accounts, there, window, cx));
        });
        let held = self.holds.get(&row.id);
        let clis = match held.map(|held| &held.clis) {
            Some([Some(claude), Some(codex)]) => format!("{claude} and {codex}"),
            Some([Some(claude), None]) => format!("Claude Code {claude}. Codex is not known yet."),
            Some([None, Some(codex)]) => format!("Codex {codex}. Claude Code is not known yet."),
            _ => "Not known yet.".into(),
        };
        let trusted = match held.and_then(|held| held.trusted.as_ref()) {
            None => "Not known yet.".to_owned(),
            Some(roots) if roots.is_empty() => "None.".to_owned(),
            Some(roots) => {
                let paths = guest.host.session_paths();
                roots.iter().map(|root| paths.display(root).into_owned()).collect::<Vec<_>>().join(", ")
            }
        };
        let (sent, behind) = state::delivered(self.store.read(cx).delivered(&row.id));
        let sent = if behind { ui::marked(p, ui::Tone::Attention, div().child(sent)) } else { div().child(sent) };
        let end = |link: Stateful<Div>| Some(link.into_any_element());
        let page = crate::settings::Page::Updates;
        Some(
            Self::card(p, "What it holds")
                .selector(|| "environment-holds".into())
                .child(self.held(
                    "Accounts",
                    names,
                    any.then(|| self.link("environment-open-accounts", "Open Accounts", accounts, p).into_any_element()),
                    true,
                    narrow,
                    p,
                ))
                .child(self.held(
                    "Claude Code and Codex",
                    clis,
                    end(self.link("environment-open-updates", "Open Updates", self.to_settings(page, cx), p)),
                    false,
                    narrow,
                    p,
                ))
                .child(self.held(
                    "Folders Codex trusts",
                    trusted,
                    end(self.link(
                        "environment-open-trusted",
                        "Open Trusted folders",
                        self.to_settings(crate::settings::Page::Agents, cx),
                        p,
                    )),
                    false,
                    narrow,
                    p,
                ))
                .child(self.held("Settings and Library from This PC", sent, None, false, narrow, p)),
        )
    }

    /// What it was given can be taken back however it stands, unless
    /// something is being done to it: that ends by itself.
    fn take_back(&self, id: String, row: &Environment, f: OnClick, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let free = self.store.read(cx).pending(&row.id, cx).is_none();
        let label = if id.starts_with("environment-network") { "Take back" } else { "Remove" };
        self.button(Button::new(id, label).small(), free, f, p).tip(
            self.tips && !free,
            p,
            vec!["Something else is being done to it.".into()],
        )
    }

    fn folders(&self, row: &Environment, p: &Palette, is: &Standing, cx: &Context<Self>) -> Option<Div> {
        let folders = row.host_read.as_ref().filter(|folders| is.grants || !folders.is_empty())?;
        let id = row.id.clone();
        let add = self.act(cx, move |v, window, cx| v.store.update(cx, |store, cx| store.add_folder(id.clone(), window, cx)));
        let mut card = Self::card(p, "Folders of This PC it may read").selector(|| "environment-folders".into());
        for (i, folder) in folders.iter().enumerate() {
            let (id, path) = (row.id.clone(), folder.clone());
            let remove = self.act(cx, move |v, _, cx| v.store.update(cx, |store, cx| store.remove_folder(id.clone(), path.clone(), cx)));
            let path = ui::path_text(p, folder.clone()).flex_1().id(SharedString::from(format!("environment-folder-{i}")));
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(10.))
                    .px(u(6.))
                    .child(path.tip(self.tips, p, vec![folder.clone().into()]))
                    .child(self.take_back(format!("environment-folder-remove-{i}"), row, remove, p, cx)),
            );
        }
        let what = div().id("environment-folders-hint").px(u(6.)).text_color(p.text_dim).child(FOLDERS);
        let add = is.grants.then(|| {
            let button = self.button(Button::new("environment-folder-add", "Add a folder…").small(), is.ready, add, p);
            div().flex().px(u(6.)).pt(u(2.)).child(button)
        });
        Some(card.child(what.tip(self.tips, p, vec![NOT_MOUNTED.into()])).children(add))
    }

    fn networks(&self, row: &Environment, p: &Palette, is: &Standing, cx: &Context<Self>) -> Option<Div> {
        let networks = row.network_joins.as_ref().filter(|networks| is.grants || !networks.is_empty())?;
        let mut card = Self::card(p, "Docker networks it may join").selector(|| "environment-networks".into());
        for (i, network) in networks.iter().enumerate() {
            let (id, key) = (row.id.clone(), network.id.clone());
            let short: String = network.id.chars().take(12).collect();
            let back = self.act(cx, move |v, _, cx| v.store.update(cx, |store, cx| store.take_back_network(id.clone(), key.clone(), cx)));
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(10.))
                    .px(u(6.))
                    .child(
                        div()
                            .id(SharedString::from(format!("environment-network-{i}")))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(network.name.clone())
                            .tip(self.tips, p, vec![network.name.clone().into(), short.into()]),
                    )
                    .child(self.take_back(format!("environment-network-back-{i}"), row, back, p, cx)),
            );
        }
        let none = networks.is_empty().then(|| div().px(u(6.)).text_color(p.text_dim).child("None. It asks when it needs one."));
        Some(card.children(none))
    }

    fn page(&self, entry: Option<&Entry>, narrow: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let mut area = div().size_full().flex().flex_col().gap(u(8.)).px(u(4.)).pb(u(4.));
        if let Some(entry) = entry {
            let is = &entry.is;
            let row = entry.id.as_deref().and_then(|id| store.row(id));
            let making = is.tone == Tone::Busy && row.is_none_or(|row| store.pending(&row.id, cx) == Some(Doing::Making));
            let why = is.why.iter().enumerate().map(|(i, why)| {
                let tone = if is.tone == Tone::Busy { ui::Tone::Working } else { ui::Tone::Trouble };
                ui::alert(p, tone, why.clone()).flex_none().selector(move || format!("environment-why-{i}"))
            });
            let done = row.and_then(|row| match self.models.core.read(cx).environment_work.get(&row.id) {
                Some(EnvironmentWork::Done(Some(message))) if is.tone != Tone::Busy => Some(message.clone()),
                _ => None,
            });
            area = area
                .child(self.head(entry, narrow, p, cx))
                .child(self.say(entry, narrow, p))
                .when(!is.hint.is_empty(), |d| {
                    d.child(div().flex_none().text_color(p.text_dim).child(is.hint).selector(|| "environment-hint".into()))
                })
                .children(done.map(|message| ui::alert(p, ui::Tone::Done, message).flex_none().selector(|| "environment-done".into())))
                .children(why);
            if making {
                area = area.children(self.making(narrow, p, cx));
            }
            if let Some(row) = row {
                area = area.children(is.on.then(|| self.holds(row, narrow, p, cx)).flatten());
                area = area.children(self.folders(row, p, is, cx)).children(self.networks(row, p, is, cx));
            }
        }
        div().flex_1().min_w_0().min_h_0().child(ui::scroll("environments-page", p, area).tracked(&self.page_scroll))
    }

    /// A line over the panel: what is wrong with all of them, and a button.
    fn over(&self, id: &'static str, title: &'static str, why: &str, tone: ui::Tone, again: Option<Stateful<Div>>, p: &Palette) -> Div {
        let words = div().flex_1().min_w(u(200.)).child(if why.is_empty() { title.to_owned() } else { format!("{title} {why}") });
        let line = div().flex().flex_wrap().items_center().gap(u(8.)).child(words).children(again);
        ui::alert_content(p, tone, line).flex_none().selector(move || id.into())
    }

    fn overs(&self, p: &Palette, cx: &Context<Self>) -> Vec<Div> {
        let store = self.store.read(cx);
        let again = |id: &'static str, label: &'static str, f: fn(&mut Store, &mut Context<Store>)| {
            let click = self.act(cx, move |v, _, cx| v.store.update(cx, f));
            Some(self.button(Button::new(id, label).small(), true, click, p))
        };
        let mut lines = Vec::new();
        if let Some(why) = &store.unread {
            let button = again("environment-list-again", "Check again", Store::refresh);
            lines.push(self.over("environment-unread", "Luna cannot read its list of environments.", why, ui::Tone::Trouble, button, p));
            return lines;
        }
        let look = |label| again("environment-status-retry", label, Store::refresh);
        match store.docker() {
            Docker::Down(why) => {
                let title = "Docker Desktop does not answer. Start it if it is not running. Luna looks again by itself.";
                lines.push(self.over("environment-docker", title, &why, ui::Tone::Trouble, look("Check now"), p));
            }
            Docker::Waiting => {
                let title = "Docker Desktop does not answer yet. It may still be starting. Luna looks again by itself.";
                lines.push(self.over("environment-docker", title, "", ui::Tone::Working, look("Check now"), p));
            }
            Docker::Unknown | Docker::Up => {}
        }
        let Some(list) = &store.list else { return lines };
        let button = || again("environment-update-retry", "Check again", Store::check_offers);
        if let Some(why) = &list.update_error {
            let title = "Luna could not look for updates.";
            lines.push(self.over("environment-update-error", title, why, ui::Tone::Attention, button(), p));
        } else if list.update_busy {
            let title = "Luna could not look for updates while another environment is at work.";
            lines.push(self.over("environment-update-busy", title, "", ui::Tone::Attention, button(), p));
        }
        lines
    }

    /// None yet: what one is, and its name.
    fn first(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let why = self.store.read(cx).cannot_make(cx);
        let create = self.act(cx, |v, _, cx| v.create_first(cx));
        let button = self.button(Button::new("environment-create", "Create").gel(), why.is_none(), create, p).tip(
            self.tips && why.is_some(),
            p,
            why.into_iter().map(SharedString::from).collect(),
        );
        let field = div()
            .flex()
            .items_center()
            .gap(u(10.))
            .child(div().flex_none().font_weight(FontWeight::BOLD).child("Name"))
            .child(ui::field(p, &self.name, true).flex_1().selector(|| "environment-name".into()));
        let problem = self.problem.clone().map(|why| ui::alert(p, ui::Tone::Trouble, why).selector(|| "environment-new-problem".into()));
        let card = ui::card(p).gap(u(8.)).child(field).children(problem).child(div().flex().justify_end().child(button));
        let column = div()
            .flex()
            .flex_col()
            .gap(u(10.))
            .w_full()
            .max_w(u(520.))
            .child(div().text_size(u(16.)).font_weight(FontWeight::BOLD).child("No environments yet"))
            .child(div().child(asks::WHAT))
            .child(card)
            .child(ui::note(p, asks::FIRST))
            .child(ui::note(p, "Needs Docker Desktop, installed for all users of this PC."));
        let area = div().size_full().flex().flex_col().items_center().p(u(16.)).child(column);
        div().flex_1().min_h_0().child(ui::scroll("environments-first", p, area)).selector(|| "environments-first".into())
    }

    fn controls(&self, some: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let row = div().flex().flex_1().justify_end();
        if !some {
            return row;
        }
        let why = self.store.read(cx).cannot_make(cx);
        let click = self.act(cx, |v, window, cx| v.ask_name(window, cx));
        let button = self.button(Button::new("environments-new", "New environment…"), why.is_none(), click, p);
        row.child(button.tip(self.tips && why.is_some(), p, why.into_iter().map(SharedString::from).collect()))
    }

    // -------------------------------------------------------------- driver

    /// `environment create|start|stop|remove|forget|update|recover|attach|
    /// show|state <name>`, each doing what its button does.
    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn drive(&mut self, rest: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (action, name) = rest.split_once(' ').unwrap_or((rest, ""));
        let id = self.store.read(cx).named(name).map(|row| row.id.clone());
        let act = match action {
            "create" => {
                if let Err(why) = self.make(name, cx) {
                    log::warn!("drive: environment create: {why}");
                }
                return true;
            }
            "new" => {
                self.ask_name(window, cx);
                return true;
            }
            "show" => {
                self.show(name, cx);
                return true;
            }
            "more" => {
                self.show(name, cx);
                self.more = true;
                return true;
            }
            "state" => {
                let core = self.models.core.read(cx);
                let store = self.store.read(cx);
                let said: Vec<_> = self.entries(cx).into_iter().map(|e| (e.name, e.is.line(), e.is.main, e.is.why)).collect();
                let (link, work) = (core.link().state, &core.environment_work);
                let (error, unread) = (&store.error, &store.unread);
                log::warn!("drive: environment {:?} {link:?} error {error:?} unread {unread:?} work {work:?} said {said:?}", store.list);
                return true;
            }
            "start" => Act::Start,
            "stop" => Act::Stop,
            "remove" => Act::Remove,
            "forget" => Act::Forget,
            "update" => Act::Update,
            "recover" => Act::FinishUpdate,
            // The live test asks for the link again while it is up, which no
            // button does.
            "attach" => {
                self.show(name, cx);
                if !id.is_some_and(|id| self.store.update(cx, |store, cx| store.attach(&id, cx))) {
                    log::warn!("drive: environment attach is not offered for {name}");
                }
                return true;
            }
            _ => return false,
        };
        // A page's button is there only where the page is.
        let offered = self.entries(cx).into_iter().find(|entry| {
            let is = &entry.is;
            entry.name == name
                && (is.main == Some(act) || is.beside.contains(&act) || is.more.contains(&act))
                && self.blocked(act, entry, cx).is_none()
        });
        if let Some(entry) = offered {
            self.show(name, cx);
            self.run(act, name, id.as_deref(), entry.intent, window, cx);
        } else {
            log::warn!("drive: environment {action} is not offered for {name}");
        }
        true
    }

    /// The page's sentence and what it says went wrong, for the tests.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn said(&self, name: &str, cx: &App) -> Option<(String, Vec<String>)> {
        let entry = self.entries(cx).into_iter().find(|entry| entry.name == name)?;
        let (before, after) = entry.is.say;
        Some((format!("{before}{name}{after}"), entry.is.why))
    }
}

impl Render for EnvironmentsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.tips = ui::tips_on(window);
        let narrow = crate::scale::width(window) < NARROW;
        let p = self.models.shell.read(cx).palette();
        let entries = self.entries(cx);
        if !entries.iter().any(|entry| Some(&entry.name) == self.chosen.as_ref()) {
            // Whatever was chosen went; a narrow window shows the list again.
            self.opened &= self.chosen.is_none() || self.store.read(cx).list.is_none();
            if self.store.read(cx).list.is_some() {
                self.chosen = entries.first().map(|entry| entry.name.clone());
                self.more = false;
            }
        }
        let entry = entries.iter().find(|entry| Some(&entry.name) == self.chosen.as_ref());
        let close = self.act(cx, |v, _, cx| {
            if v.may_close(cx) {
                v.close(cx);
            }
        });
        let store = self.store.read(cx);
        let body = div().flex().flex_col().flex_1().min_h_0().p(u(if narrow { 8. } else { 10. })).gap(u(8.)).children(self.overs(&p, cx));
        let body = if store.unread.is_some() && entries.is_empty() {
            body.child(ui::note(&p, "What you have in Docker is not touched. It shows here once the list can be read."))
        } else if store.list.is_none() && entries.is_empty() {
            body.child(ui::note(&p, "Reading the environments…"))
        } else if entries.is_empty() {
            body.child(self.first(&p, cx))
        } else {
            body.child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(u(10.))
                    .when(!narrow || !self.opened, |d| d.child(self.list(&entries, narrow, &p, cx)))
                    .when(!narrow || self.opened, |d| d.child(self.page(entry, narrow, &p, cx))),
            )
        };
        let controls = self.controls(!entries.is_empty() && store.unread.is_none(), &p, cx);
        ui::frame_with_controls(&p, "environments", "Environments", u(1240.), close, body, controls)
            .h(u(1080.))
            .relative()
            .track_focus(&self.focus)
    }
}

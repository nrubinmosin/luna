//! The pages of Accounts: one account, the settings a place's accounts
//! share, and a name that is kept from helpers with no account of it here.

use super::place::{LimitsState, Place, Read};
use super::state::{CLOSE, NEARLY_GONE, Standing, company, copied, percent, standing};
use super::view::{AccountsPanel, Menu, Sel};
use super::{Account, Limits, UsageWindow, badge, label};
use crate::account_copy;
use crate::account_hooks::{Hook, HookFile, Review, name_of};
use crate::dto::ClaudeWithout;
use crate::kit::text::visible;
use crate::kit::{self as ui, Button, DropItem, Dropdown, Line, MenuItem, OnClick, Tipped, Tone};
use crate::library::cap;
use crate::panels::{self, Provider};
use crate::scale::u;
use crate::selector::Selector;
use crate::theme::Palette;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Context, Div, Entity, FontWeight, HighlightStyle, InteractiveElement, IntoElement, ParentElement, SharedString, Stateful,
    StatefulInteractiveElement, Styled, StyledText, anchored, deferred, div, relative,
};

/// What a page is drawn with.
pub(super) struct Draw<'a> {
    pub p: &'a Palette,
    pub tips: bool,
    pub narrow: bool,
    /// Nothing is over the panel: the keyboard goes round its controls.
    pub free: bool,
}

impl Draw<'_> {
    /// `control` as a stop of the keyboard's, while it takes a click.
    pub fn stop(&self, control: Stateful<Div>, enabled: bool) -> Stateful<Div> {
        if enabled && self.free { control.focusable().tab_stop(true) } else { control }
    }

    pub fn button(&self, button: Button, enabled: bool, f: OnClick) -> Stateful<Div> {
        self.stop(button.enabled(enabled).on_click_rc(f).render(self.p), enabled)
    }

    pub fn link(&self, id: &str, label: impl Into<SharedString>, f: OnClick) -> Stateful<Div> {
        self.stop(ui::link(id, self.p, label.into(), true, f), true)
    }

    /// A line of a page in the dim text.
    pub fn hint(&self, text: impl IntoElement) -> Div {
        div().min_w_0().text_color(self.p.text_dim).child(text)
    }
}

/// A list this long leads to where the rest is.
const HOOKS_SHOWN: usize = 6;

/// The settings file of a CLI's account.
fn file(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "settings.json",
        Provider::Codex => "config.toml",
    }
}

pub(super) fn usage_color(p: &Palette, used: f32) -> gpui::Hsla {
    match percent(used) {
        pct if pct >= NEARLY_GONE => p.error,
        pct if pct >= CLOSE => p.attention,
        _ => p.ok,
    }
}

/// One usage window: what it is, a meter, how full, and when it starts over,
/// as the clock time it falls on. How full is not known of one that has
/// started over since.
fn limit_row(i: usize, w: &UsageWindow, d: &Draw<'_>, now_ms: u64) -> Div {
    let p = d.p;
    let used = (!w.started_over(now_ms)).then_some(w.used);
    let over = if used.is_some() { "starts" } else { "started" };
    let over = w.resets_at.as_deref().and_then(panels::local_reset).map(|t| format!("{over} over {t}")).unwrap_or_default();
    let percent = used.map(|used| format!("{}%", percent(used))).unwrap_or_default();
    div()
        .flex()
        .items_center()
        .gap(u(8.))
        .px(u(10.))
        .child(label(format!("accounts-limit-{i}-name"), p, w.label.clone(), false, d.tips).flex_none().w(u(110.)))
        .child(ui::meter(p, used, usage_color(p, w.used)))
        .child(div().w(u(40.)).flex_none().text_right().font_weight(FontWeight::BOLD).child(percent))
        .child(label(format!("accounts-limit-{i}-over"), p, over, false, d.tips).flex_none().w(u(206.)).text_color(p.text_dim))
}

fn card(d: &Draw<'_>, title: &'static str, right: Option<AnyElement>) -> Div {
    let title = div().flex_1().min_w_0().truncate().font_weight(FontWeight::BOLD).text_size(u(13.)).child(title);
    let head = div().flex().flex_none().items_center().gap(u(8.)).min_h(u(22.)).px(u(10.)).pb(u(2.)).child(title).children(right);
    ui::card(d.p).child(head)
}

/// A line of a card: what it is, what there is to say of it, and what to do.
fn line(d: &Draw<'_>, what: impl IntoElement, says: Option<Div>, end: Option<AnyElement>, first: bool) -> Div {
    let words = div().flex().flex_col().flex_1().min_w_0().child(what).children(says);
    let row = div().flex().items_center().gap(u(10.)).px(u(10.)).py(u(4.)).child(words).children(end);
    div().flex().flex_col().flex_none().when(!first, |of| of.child(ui::fade(d.p))).child(row)
}

fn pad(content: impl IntoElement) -> Div {
    div().px(u(10.)).pb(u(2.)).child(content)
}

/// `text`, `name` in it bold, as the sentence at the top of a page.
fn sentence(d: &Draw<'_>, before: &str, name: &str, after: &str) -> Div {
    let strong = HighlightStyle { color: Some(d.p.accent()), font_weight: Some(FontWeight::BOLD), ..Default::default() };
    let text = StyledText::new(format!("{before}{name}{after}")).with_highlights([(before.len()..before.len() + name.len(), strong)]);
    div()
        .flex_none()
        .selector(|| "accounts-say".into())
        .text_size(u(if d.narrow { 14. } else { 15. }))
        .line_height(relative(1.45))
        .child(text)
}

/// Why the hooks listed are not all, or not run, and the file to look at.
fn hooks_trouble(files: &[crate::account_hooks::FileHooks]) -> Vec<(String, Option<HookFile>)> {
    let mut out = Vec::new();
    for f in files {
        let name = f.file.name();
        if let Some(why) = &f.error {
            out.push((if why.contains(name) { visible(why) } else { format!("{name}: {}", visible(why)) }, Some(f.file)));
        }
        if f.off {
            out.push((format!("{name} turns every hook off."), None));
        }
        if let Some(why) = f.not_loaded.as_ref().filter(|_| !f.hooks.is_empty()) {
            out.push((format!("Codex loads no hook from {name}: {}.", visible(why)), None));
        }
        if f.cut {
            out.push((format!("{name} has more hooks than Luna lists."), Some(f.file)));
        }
    }
    out
}

/// When a hook runs, and whose it is where it is not the account's own.
fn hook_when(h: &Hook) -> String {
    let when = crate::library::event_when(&h.at.event);
    let when = match h.matcher.as_deref().filter(|m| !m.is_empty() && *m != "*") {
        Some(matcher) => format!("Runs {when}: {}.", visible(matcher)),
        None => format!("Runs {when}."),
    };
    if h.library.is_some() { format!("From the Library. {when}") } else { when }
}

fn hook_says(h: &Hook, d: &Draw<'_>) -> Div {
    let trouble = if h.missing.is_some() {
        Some((Tone::Trouble, "Its script is missing, so it does nothing."))
    } else {
        match h.review {
            Some(Review::Needed) => Some((Tone::Attention, "Codex waits for your review before it runs.")),
            Some(Review::Off) => Some((Tone::Attention, "Turned off in Codex.")),
            None => None,
        }
    };
    match trouble {
        Some((tone, why)) => ui::marked(d.p, tone, why),
        None => d.hint(div().truncate().child(hook_when(h))),
    }
}

impl AccountsPanel {
    /// A page's first line: back to the list in a narrow window, its name,
    /// and what is beside it.
    pub(super) fn head(&self, title: String, beside: Option<Div>, end: Option<Stateful<Div>>, d: &Draw<'_>, cx: &Context<Self>) -> Div {
        let back = d.narrow.then(|| {
            let back = self.act(cx, |v, _, cx| {
                v.back_to_list(cx);
                cx.notify();
            });
            d.button(Button::new("accounts-back", "‹ List"), true, back)
        });
        let title = label("accounts-title", d.p, title, false, d.tips).text_size(u(14.)).font_weight(FontWeight::BOLD);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(8.))
            .min_h(u(26.))
            .children(back)
            .child(title)
            .children(beside)
            .child(div().flex_1())
            .children(end)
    }

    /// An action of a place's own, on nothing but the core it was drawn for.
    fn on(place: &Place, f: impl Fn(&mut Place, &mut gpui::Window, &mut Context<Place>) + 'static) -> OnClick {
        place.act_on_display(f)
    }

    fn to_page(&self, sel: Sel, cx: &Context<Self>) -> OnClick {
        self.act(cx, move |v, _, cx| v.show(sel.clone(), cx))
    }

    pub(super) fn to_environment(&self, name: &str, cx: &Context<Self>) -> OnClick {
        let to = name.to_owned();
        // Its page comes in this panel's place, once this handler is over.
        self.act(cx, move |_, window, cx| {
            let to = to.clone();
            window.defer(cx, move |window, cx| panels::open_environment(Some(to), window, cx));
        })
    }

    /// What went wrong, and what the last action came to.
    fn told(&self, place: &Place, d: &Draw<'_>, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let paths = place.models.host.session_paths();
        if let Some(why) = &place.error {
            let alert = ui::alert(d.p, Tone::Trouble, paths.display_message(why).into_owned()).flex_none();
            let full = vec![paths.full_display(why).into_owned().into()];
            out.push(
                alert
                    .selector(|| "accounts-error".into())
                    .id("accounts-error")
                    .tip(d.tips && paths.is_guest(), d.p, full)
                    .into_any_element(),
            );
        }
        // The helpers' switch is This PC's, on every place's page.
        if !place.native()
            && let Some(why) = self.native(cx).and_then(|pc| pc.read(cx).error.clone())
        {
            out.push(ui::alert(d.p, Tone::Trouble, why).flex_none().into_any_element());
        }
        if let Some(said) = &place.said {
            out.push(ui::alert(d.p, Tone::Done, said.clone()).flex_none().selector(|| "accounts-said".into()).into_any_element());
        }
        out
    }

    pub(super) fn account_page(&self, name: &str, place: &Entity<Place>, a: &Account, d: &Draw<'_>, cx: &Context<Self>) -> Vec<AnyElement> {
        let place = place.read(cx);
        let state = place.limits.get(&a.path);
        let is = standing(a, state, place.models.status.read(cx).clock_ms());
        let mut out = vec![
            self.head(a.full(), Some(badge(d.p, a.provider)), Some(self.more(place, a, d, cx)), d, cx).into_any_element(),
            sentence(d, &is.say.0, &a.full(), &is.say.1).into_any_element(),
        ];
        out.extend(self.told(place, d, cx));
        out.extend(self.under_sentence(name, place, a, &is, d, cx).map(IntoElement::into_any_element));
        if let Some(LimitsState::Got(l)) = state
            && let Some(why) = l.refresh_error.as_ref().filter(|_| !l.signed_in)
        {
            let words = div().selector(|| "accounts-signin-ended".into()).child(format!("Its last sign-in ended: {why}"));
            out.push(ui::marked(d.p, Tone::Trouble, words).flex_none().into_any_element());
        }
        out.extend(self.offer(place, a, d).map(IntoElement::into_any_element));
        out.extend(self.limits(place, a, state, d, cx).map(IntoElement::into_any_element));
        out.push(self.helpers(place, a, d, cx).into_any_element());
        out.push(self.settings(place, a, d, cx).into_any_element());
        out.push(self.hooks(place, a, d).into_any_element());
        out.push(self.trusted(name, place, a, d, cx).into_any_element());
        let paths = place.models.host.session_paths();
        let folder = div().flex().min_w_0().gap(u(4.)).child(div().flex_none().text_color(d.p.text_dim).child("Its folder:"));
        out.push(folder.child(super::path_label("accounts-folder-path", d.p, paths, &a.path, d.tips)).flex_none().into_any_element());
        out
    }

    /// The main button and what it leads to, or who is signed in; and where
    /// the account is, when that is not This PC.
    fn under_sentence(&self, name: &str, place: &Place, a: &Account, is: &Standing, d: &Draw<'_>, cx: &Context<Self>) -> Option<Div> {
        let env = (!place.native()).then(|| {
            let env = d.link("accounts-environment", name.to_owned(), self.to_environment(name, cx));
            div().flex().flex_none().gap(u(4.)).child(d.hint("in")).child(env)
        });
        let row = div().flex().flex_none().flex_wrap().items_center().gap(u(8.));
        if let Some((what, hint)) = &is.main {
            let to = a.clone();
            let sign_in = Self::on(place, move |v, window, cx| v.sign_in(to.clone(), window, cx));
            let button = Button::new("accounts-signin", *what);
            // Where nothing says that it is signed out, it is no main button.
            let button = if is.marked { button.gel() } else { button };
            let seen = a.blocked.as_ref().and_then(|block| panels::local_time(block.last_seen_at_ms));
            let seen = seen.map(|at| format!(" Last refused {at}."));
            let hint = d.hint(format!("{hint}{}", seen.unwrap_or_default())).flex_1().min_w(u(200.));
            return Some(row.child(d.button(button, place.can_sign_in(), sign_in)).child(hint).children(env));
        }
        let limits = match place.limits.get(&a.path) {
            Some(LimitsState::Got(l)) => Some(l),
            _ => None,
        };
        let who = limits.map(|l| [l.plan.as_ref().map(|plan| format!("{plan} plan")), l.email.clone()]);
        let who = who.into_iter().flatten().flatten().collect::<Vec<_>>().join(", ");
        if who.is_empty() && env.is_none() {
            return None;
        }
        let who = (!who.is_empty()).then(|| d.hint(div().truncate().child(who)));
        Some(row.gap(u(6.)).children(who).children(env))
    }

    fn more(&self, place: &Place, a: &Account, d: &Draw<'_>, cx: &Context<Self>) -> Stateful<Div> {
        let (rename, delete) = (a.clone(), a.clone());
        let free = place.free();
        let rename = self.then(cx, Self::on(place, move |v, window, cx| v.start_rename(rename.clone(), window, cx)));
        let delete = self.then(cx, Self::on(place, move |v, _, cx| v.ask_delete_of(delete.clone(), cx)));
        let lines = vec![
            Line::Item(MenuItem::new("accounts-rename", "Rename…", rename).enabled(free).keyboard()),
            Line::Item(MenuItem::new("accounts-delete", "Delete…", delete).danger(true).enabled(free).keyboard()),
        ];
        self.menu_button(Menu::More, "More", lines, u(140.), d, cx)
    }

    /// `f`, the menu it was picked from closed.
    pub(super) fn then(&self, cx: &Context<Self>, f: OnClick) -> OnClick {
        self.act(cx, move |v, window, cx| {
            v.menu = None;
            cx.notify();
            // The handler reads what this closes over; it is this view's turn
            // until it is over.
            let f = f.clone();
            window.defer(cx, move |window, cx| f(window, cx));
        })
    }

    pub(super) fn menu_button(
        &self,
        menu: Menu,
        words: &'static str,
        lines: Vec<Line>,
        width: gpui::Pixels,
        d: &Draw<'_>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let open = self.menu == Some(menu);
        let gel = if open { ui::Gel::primary(d.p) } else { ui::Gel::neutral(d.p) };
        let face = div().flex().items_center().gap(u(2.)).child(words).child(ui::caret(open, gel.text, true));
        let toggle = self.act(cx, move |v, _, cx| {
            v.menu = if v.menu == Some(menu) { None } else { Some(menu) };
            cx.notify();
        });
        let list = open.then(|| {
            let list = ui::menu(&format!("{}-list", menu.id()), d.p, width, lines).on_mouse_down_out(cx.listener(|v, _, _, cx| {
                v.menu = None;
                cx.notify();
            }));
            let hung = anchored().snap_to_window_with_margin(u(8.)).anchor(gpui::Anchor::TopRight).child(list);
            div().absolute().top(u(ui::H + 5.)).right_0().child(deferred(hung).with_priority(1))
        });
        d.button(Button::new(menu.id(), face).on(open), true, toggle).relative().children(list)
    }

    /// After a first sign-in in an environment, once: its settings can be
    /// those of an account on This PC.
    fn offer(&self, place: &Place, a: &Account, d: &Draw<'_>) -> Option<Div> {
        place.paste_offer.as_ref().filter(|of| of.path == a.path)?;
        let to = a.clone();
        let open = Self::on(place, move |v, window, cx| v.open_paste(to.clone(), window, cx));
        let dismiss = place.act(|v, _, cx| {
            v.paste_offer = None;
            cx.notify();
        });
        let words = format!("Copy the {} settings of an account on This PC?", a.provider.label());
        let line = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(u(8.))
            .child(div().flex_1().min_w(u(200.)).child(words))
            .child(d.button(Button::new("paste-offer-open", "Choose…").small(), true, open))
            .child(d.button(Button::new("paste-offer-dismiss", "Not now").small(), true, dismiss));
        Some(ui::alert_content(d.p, Tone::Working, line).flex_none().selector(|| "paste-offer".into()))
    }

    fn limits(&self, place: &Place, a: &Account, state: Option<&LimitsState>, d: &Draw<'_>, cx: &Context<Self>) -> Option<Div> {
        let got = match state? {
            LimitsState::Got(l) => Some(l),
            _ => None,
        };
        if got.is_some_and(|l| !l.signed_in) {
            return None;
        }
        let refreshing = place.refreshing(&a.path);
        let of = a.clone();
        let refresh = Self::on(place, move |v, _, cx| v.ask_limits(&of, true, cx));
        let blocks = self.native(cx).map(|pc| pc.read(cx).act_on_display(|v, _, cx| v.load_blocked(cx)));
        let refresh: OnClick = std::rc::Rc::new(move |window, cx| {
            refresh(window, cx);
            // Who may use it can have been changed elsewhere too.
            if let Some(blocks) = &blocks {
                blocks(window, cx);
            }
        });
        let button = Button::new("accounts-refresh", if refreshing { "Refreshing…" } else { "Refresh" }).small();
        let read = got.and_then(|l| l.fetched_at_ms).and_then(panels::millis).and_then(panels::local_time);
        let read = read.map(|at| d.hint(format!("read {at}")));
        let end = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(8.))
            .children(read)
            .child(d.button(button, place.free() && !refreshing, refresh))
            .into_any_element();
        let card = card(d, "Limits", Some(end)).selector(|| "accounts-limits".into());
        Some(match state? {
            LimitsState::Loading => card.child(pad(d.hint("Reading them…"))),
            LimitsState::Failed(why) => card.child(pad(ui::marked(d.p, Tone::Trouble, div().child(format!("Not read: {why}"))))),
            LimitsState::Got(l) => self.windows(card, l, company(a.provider), place.models.status.read(cx).clock_ms(), d),
        })
    }

    fn windows(&self, card: Div, l: &Limits, who: &str, now_ms: u64, d: &Draw<'_>) -> Div {
        let card = card.when(l.have_usage, |card| card.children(l.windows.iter().enumerate().map(|(i, w)| limit_row(i, w, d, now_ms))));
        let none = l.usage_note(who).map(|why| pad(ui::marked(d.p, Tone::Attention, div().child(why))));
        let error = l.refresh_error.as_ref().map(|why| pad(ui::marked(d.p, Tone::Trouble, div().child(why.clone()))));
        card.children(none).children(error)
    }

    fn helpers(&self, place: &Place, a: &Account, d: &Draw<'_>, cx: &Context<Self>) -> Div {
        let pc = self.native(cx).map(|pc| pc.read(cx));
        let (provider, name) = (a.provider, a.name.clone());
        let may = pc.is_none_or(|pc| pc.may_use(provider, &name));
        let ready = place.free() && pc.is_some_and(|pc| pc.free() && pc.is_up(cx) && pc.blocked.is_some());
        let says = match pc.and_then(|pc| pc.blocked_error.as_ref()) {
            Some(why) => format!("Luna could not read who may use it: {why}"),
            None if self.places.len() > 1 => "Your own chats always can. Goes by name, so it holds in every place.".into(),
            None => "Your own chats always can.".into(),
        };
        let flip = match pc {
            Some(pc) => Self::on(pc, move |v, _, cx| v.set_access(provider, &name, !v.may_use(provider, &name), cx)),
            None => std::rc::Rc::new(|_: &mut gpui::Window, _: &mut gpui::App| {}) as OnClick,
        };
        let switch = d.stop(ui::switch("accounts-helpers", d.p, may, ready, flip), ready);
        ui::card(d.p).child(ui::setting_row("accounts-helpers-row", d.p, d.tips, "Helpers and leads may use it", says, switch))
    }

    /// Whether the account's settings are its own, and where they are
    /// changed.
    fn settings(&self, place: &Place, a: &Account, d: &Draw<'_>, cx: &Context<Self>) -> Div {
        let from = place.source(a.provider);
        let says = match &place.sync {
            None if place.sync_error.is_some() => "Luna could not read whether it is shared.".to_owned(),
            None => "Reading whether it is shared…".to_owned(),
            Some(sync) => copied(a, from, sync.on_start),
        };
        let open = from.filter(|(from, gone)| *from != a.name && !gone).map(|(from, _)| {
            let to = Sel::Account(place.target(), a.provider, from.to_owned());
            d.link("accounts-open-parent", format!("Open {}/{from}", a.provider.key()), self.to_page(to, cx))
        });
        let (edit, paste) = (a.clone(), a.clone());
        let edit = Self::on(place, move |v, window, cx| v.open_editor(edit.clone(), window, cx));
        let paste = Self::on(place, move |v, window, cx| v.open_paste(paste.clone(), window, cx));
        let edit = d.button(Button::new("accounts-edit", "Edit…"), place.free(), edit);
        let paste = d.button(Button::new("accounts-paste", "Choose…"), place.free(), paste);
        let end = div().flex().items_center().gap(u(8.)).children(open.filter(|_| !d.narrow)).child(edit);
        card(d, "Settings", None).child(ui::setting_row("accounts-file", d.p, d.tips, file(a.provider), says, end)).child(
            ui::next_setting_row(
                "accounts-paste-row",
                d.p,
                d.tips,
                "Copy from another account",
                "Once, and only the settings you tick.",
                paste,
            ),
        )
    }

    fn hooks(&self, place: &Place, a: &Account, d: &Draw<'_>) -> Div {
        let (open, add) = (a.clone(), a.clone());
        let open = Self::on(place, move |v, window, cx| v.open_hooks(open.clone(), false, window, cx));
        let add = Self::on(place, move |v, window, cx| v.open_hooks(add.clone(), true, window, cx));
        let held = place.hooks.get(&a.path);
        let hooks: Vec<&Hook> = match held {
            Some(Read::Got(files)) => files.iter().flat_map(|f| &f.hooks).collect(),
            _ => Vec::new(),
        };
        let trouble = match held {
            Some(Read::Got(files)) => hooks_trouble(files),
            Some(Read::Failed(why)) => vec![(format!("Luna could not read them: {why}"), None)],
            _ => Vec::new(),
        };
        let lead = !hooks.is_empty() || !trouble.is_empty();
        let end = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(8.))
            .children(lead.then(|| d.link("accounts-hooks", "Open in Library", open)))
            .child(d.button(Button::new("accounts-hook-add", "Add…").small(), place.free(), add))
            .into_any_element();
        let mut card = card(d, "Hooks", Some(end)).selector(|| "accounts-hooks-card".into());
        for (i, h) in hooks.iter().take(HOOKS_SHOWN).enumerate() {
            let name = h.library.as_deref().map(visible).unwrap_or_else(|| name_of(&h.kind, &h.runs));
            let what = label(format!("accounts-hook-{i}"), d.p, name, false, d.tips).font_weight(FontWeight::BOLD);
            card = card.child(line(d, what, Some(hook_says(h, d)), None, i == 0));
        }
        if hooks.len() > HOOKS_SHOWN {
            card = card.child(pad(d.hint(format!("And {} more, in Library.", hooks.len() - HOOKS_SHOWN))));
        }
        // The person's editor opens no file of an environment.
        card = card.children(trouble.iter().enumerate().map(|(i, (why, file))| {
            let open = file.filter(|_| place.native()).map(|file| {
                let of = a.clone();
                let open = Self::on(place, move |v, _, cx| v.open_file(&of, file.name(), cx));
                d.button(Button::new(format!("accounts-hooks-open-{i}"), "Open the file").small(), true, open)
            });
            let words = ui::marked(d.p, Tone::Trouble, div().child(why.clone())).flex_1().min_w(u(200.));
            pad(div().flex().flex_wrap().items_center().gap(u(8.)).child(words).children(open))
        }));
        match held {
            None | Some(Read::Reading) => card.child(pad(d.hint("Reading them…"))),
            _ if !lead => card.child(pad(d.hint("None. A hook runs a command of yours when something happens in a session."))),
            _ => card,
        }
    }

    fn trusted(&self, name: &str, place: &Place, a: &Account, d: &Draw<'_>, cx: &Context<Self>) -> Div {
        match a.provider {
            Provider::Claude => self.trusted_claude(name, place, a, d, cx),
            Provider::Codex => self.trusted_codex(place, d, cx),
        }
    }

    fn trusted_claude(&self, name: &str, place: &Place, a: &Account, d: &Draw<'_>, cx: &Context<Self>) -> Div {
        let paths = place.models.host.session_paths();
        let held = place.trusted.get(&a.path);
        let some = matches!(held, Some(Read::Got(folders)) if !folders.is_empty());
        let says = some.then(|| d.hint("works here without asking first").flex_none().into_any_element());
        let card = card(d, "Trusted folders", says).selector(|| "accounts-trusted".into());
        let folders = match held {
            None | Some(Read::Reading) => return card.child(pad(d.hint("Reading them…"))),
            // The core there has no such command yet.
            Some(Read::Failed(why)) if why.contains("has no command") && !place.native() => {
                let link = d.link("accounts-trusted-environment", format!("Open {name}"), self.to_environment(name, cx));
                let words = d.hint("The Luna in this environment is older and cannot list them. Update it to see them.").flex_1();
                return card.child(pad(div().flex().items_center().gap(u(8.)).child(words).child(link)));
            }
            Some(Read::Failed(why)) => {
                let why = format!("Luna could not read them: {}", paths.display_message(why));
                return card.child(pad(ui::marked(d.p, Tone::Trouble, div().child(why))));
            }
            Some(Read::Got(folders)) if folders.is_empty() => {
                return card.child(pad(d.hint("None. Claude Code asks in each new folder, or tick it in New chat.")));
            }
            Some(Read::Got(folders)) => folders,
        };
        let busy = place.untrusting.as_ref();
        card.children(folders.iter().enumerate().map(|(i, folder)| {
            let (of, to) = (a.clone(), folder.clone());
            let remove = Self::on(place, move |v, _, cx| v.untrust(&of, to.clone(), cx));
            let going = busy.is_some_and(|(path, going)| *path == a.path && *going == folder.folder);
            let button = Button::new(format!("accounts-untrust-{i}"), if going { "Removing…" } else { "Remove" }).small();
            let without = match &folder.without {
                ClaudeWithout::Asks => None,
                ClaudeWithout::Through(through) => {
                    let through = paths.native(through);
                    Some((format!("Also trusted through {}.", paths.display(&through)), Some(paths.full_display(&through).into_owned())))
                }
                ClaudeWithout::Unknown => Some(("Claude Code may still trust it without this.".into(), None)),
                ClaudeWithout::Unused => Some(("Claude Code does not use this one.".into(), None)),
            };
            let without = without.map(|(says, full)| {
                let says = d.hint(div().truncate().child(says)).id(SharedString::from(format!("accounts-without-{i}")));
                says.tip(d.tips && full.is_some(), d.p, full.into_iter().map(Into::into).collect())
            });
            let path =
                ui::target_path(d.p, paths, &folder.folder).text_color(d.p.text).id(SharedString::from(format!("accounts-trusted-{i}")));
            let path = path.tip(d.tips, d.p, vec![paths.full_display(&folder.folder).into_owned().into()]);
            let end = d.button(button, place.free() && busy.is_none(), remove).into_any_element();
            line(d, path, without.map(|says| div().child(says)), Some(end), i == 0)
        }))
    }

    fn trusted_codex(&self, place: &Place, d: &Draw<'_>, cx: &Context<Self>) -> Div {
        let paths = place.models.host.session_paths();
        let roots = match &place.codex_roots {
            None | Some(Read::Reading) => "Reading them…".to_owned(),
            Some(Read::Failed(why)) => format!("Luna could not read them: {}", paths.display_message(why)),
            Some(Read::Got(roots)) if roots.is_empty() => "None. Codex asks in each new project.".to_owned(),
            Some(Read::Got(roots)) => roots.iter().map(|root| paths.display(root).into_owned()).collect::<Vec<_>>().join(", "),
        };
        let open = self.act(cx, |_, window, cx| {
            window.defer(cx, |window, cx| panels::open_settings(crate::settings::Page::Trust, window, cx));
        });
        let open = d.link("accounts-open-trusted", "Open in Settings", open);
        card(d, "Trusted folders", None).selector(|| "accounts-trusted".into()).child(ui::setting_row(
            "accounts-roots",
            d.p,
            d.tips,
            "Set once for all Codex accounts here",
            roots,
            open,
        ))
    }

    // ------------------------------------------------- shared settings

    /// The settings file the accounts of a CLI in a place copy, if any.
    pub(super) fn shared_page(
        &self,
        name: &str,
        entity: &Entity<Place>,
        cli: Provider,
        d: &Draw<'_>,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let place = entity.read(cx);
        let here = if self.places.len() > 1 { format!(" on {name}") } else { String::new() };
        let mine: Vec<Account> = place.accounts.iter().flatten().filter(|a| a.provider == cli).cloned().collect();
        let mut out = vec![self.head(format!("Shared settings, {}", cli.label()), None, None, d, cx).into_any_element()];
        let Some(sync) = &place.sync else {
            out.extend(self.told(place, d, cx));
            out.push(match &place.sync_error {
                Some(why) => ui::alert(d.p, Tone::Trouble, format!("Luna could not read what they share: {why}")).into_any_element(),
                None => ui::note(d.p, "Reading what they share…").into_any_element(),
            });
            return out;
        };
        let (from, gone) = place.source(cli).unzip();
        let gone = gone == Some(true);
        let from = from.map(str::to_owned);
        let says = match &from {
            Some(from) if gone => {
                format!("{}/{from}{here}, whose settings the others copied, is gone. Each keeps what it has. Copy", cli.key())
            }
            Some(_) => format!("The other {} accounts{here} copy", cli.label()),
            None => format!("Every {} account{here} has settings of its own. Copy", cli.label()),
        };
        let choose = self.chooser(entity, &mine, cli, (from.as_deref(), gone), d, cx);
        out.push(
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap(u(8.))
                .text_size(u(if d.narrow { 14. } else { 15. }))
                .child(div().max_w_full().selector(|| "accounts-say".into()).child(says))
                .child(div().text_size(u(12.)).child(choose))
                .into_any_element(),
        );
        out.push(
            ui::note(
                d.p,
                format!(
                    "Copied: {}. {} stay each account's own.",
                    match cli {
                        Provider::Claude => "settings.json",
                        Provider::Codex => "config.toml, to the accounts whose own can be read",
                    },
                    cap(&account_copy::listed(account_copy::stays(cli), cli)),
                ),
            )
            .flex_none()
            .into_any_element(),
        );
        out.extend(self.told(place, d, cx));
        let Some(from) = from.filter(|_| !gone) else { return out };
        let on = sync.on_start;
        let ready = place.free() && place.syncing.is_none();
        let every = Self::on(place, move |v, _, cx| v.set_sync_on_start(!on, cx));
        let every = d.stop(ui::switch("accounts-sync-on-start", d.p, on, ready, every), ready);
        let now = Self::on(place, move |v, _, cx| v.ask_sync(cli, cx));
        let copying = place.syncing == Some(cli);
        let now = d.button(Button::new("accounts-sync", if copying { "Copying…" } else { "Copy now…" }), ready, now);
        let note = place.sync_note.get(&cli).cloned();
        let note = note.unwrap_or_else(|| "It replaces the settings the other accounts have, those only they have too.".into());
        let card_of = ui::card(d.p)
            .child(ui::setting_row(
                "accounts-every",
                d.p,
                d.tips,
                "Copy at every start",
                "What you change in a copy is then replaced. One choice for Claude Code and Codex.",
                every,
            ))
            .child(ui::next_setting_row("accounts-now", d.p, d.tips, "Copy now", note, now));
        out.push(card_of.into_any_element());
        let others = mine.iter().filter(|a| a.name != from).enumerate().map(|(i, a)| {
            let to = Sel::Account(place.target(), a.provider, a.name.clone());
            let out = matches!(place.limits.get(&a.path), Some(LimitsState::Got(l)) if !l.signed_in);
            let open = d.link(&format!("accounts-copy-{i}"), "Open", self.to_page(to, cx)).into_any_element();
            let what = label(format!("accounts-copy-{i}-name"), d.p, a.full(), false, d.tips).font_weight(FontWeight::BOLD);
            line(d, what, out.then(|| d.hint("not signed in, copied all the same")), Some(open), i == 0)
        });
        out.push(card(d, "Who copies", None).children(others).into_any_element());
        out
    }

    fn chooser(
        &self,
        entity: &Entity<Place>,
        mine: &[Account],
        cli: Provider,
        (from, gone): (Option<&str>, bool),
        d: &Draw<'_>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let place = entity.read(cx);
        let ready = place.free() && place.syncing.is_none();
        let menu = Menu::Parent(cli);
        let item = |label: String, chosen: bool, parent: Option<String>| DropItem {
            label: label.into(),
            chosen,
            enabled: true,
            group: None,
            pick: self.then(cx, Self::on(place, move |v, _, cx| v.set_parent(cli, parent.clone(), cx))),
        };
        let mut items = vec![item("No account: each keeps its own".into(), from.is_none(), None)];
        items.extend(mine.iter().map(|a| item(a.full(), from == Some(a.name.as_str()), Some(a.name.clone()))));
        let face = from.filter(|_| !gone).map_or("no account".to_owned(), |from| format!("{}/{from}", cli.key()));
        let dropdown = Dropdown {
            id: menu.id().into(),
            face: face.into(),
            open: self.menu == Some(menu) && ready,
            enabled: ready,
            width: u(170.),
            items,
            on_toggle: self.act(cx, move |v, _, cx| {
                v.menu = if v.menu == Some(menu) { None } else { Some(menu) };
                cx.notify();
            }),
            on_close: self.act(cx, |v, _, cx| {
                v.menu = None;
                cx.notify();
            }),
        };
        d.stop(dropdown.render_fitted(d.p, u(280.), d.tips), ready)
    }

    // --------------------------------------------- a name, no account

    pub(super) fn closed_page(&self, provider: Provider, name: &str, d: &Draw<'_>, cx: &Context<Self>) -> Vec<AnyElement> {
        let full = format!("{}/{name}", provider.key());
        let mut out = vec![
            self.head(full.clone(), None, None, d, cx).into_any_element(),
            sentence(d, "No account listed here is called ", &full, ", but helpers and leads are still kept from that name.")
                .into_any_element(),
        ];
        let hint = if self.places.len() > 1 {
            "It would hold for a new account of that name, in every place."
        } else {
            "It would hold for a new account of that name."
        };
        out.push(ui::note(d.p, hint).flex_none().into_any_element());
        let unseen = self.unseen(cx);
        if !unseen.is_empty() {
            let text = format!("Luna does not see the accounts of {} now: one there may have the name.", unseen.join(", "));
            out.push(ui::note(d.p, text).flex_none().into_any_element());
        }
        let Some(pc) = self.native(cx) else { return out };
        let pc = pc.read(cx);
        out.extend(self.told(pc, d, cx));
        let name = name.to_owned();
        let clear = Self::on(pc, move |v, _, cx| v.set_access(provider, &name, true, cx));
        let button = Button::new("accounts-unblock", "Let them use the name");
        out.push(div().flex().flex_none().child(d.button(button, pc.free() && pc.is_up(cx), clear)).into_any_element());
        out
    }

    // -------------------------------------------------------- none yet

    /// No account anywhere: what one is, and the two ways to start.
    pub(super) fn first(&self, d: &Draw<'_>, cx: &Context<Self>) -> Div {
        let rows = Provider::ALL.into_iter().enumerate().map(|(i, provider)| {
            let what = match provider {
                Provider::Claude => "For a Claude subscription or an Anthropic Console account.",
                Provider::Codex => "For a ChatGPT plan or an OpenAI API account.",
            };
            let add = self.act(cx, move |v, window, cx| v.ask_add(Some(provider), None, window, cx));
            let button = d.button(Button::new(format!("accounts-first-{}", provider.key()), "Add account…").gel(), self.can_add(cx), add);
            let id = format!("accounts-first-row-{i}");
            if i == 0 {
                ui::setting_row(&id, d.p, d.tips, provider.label(), what, button)
            } else {
                ui::next_setting_row(&id, d.p, d.tips, provider.label(), what, button)
            }
        });
        let folder = self.act(cx, |v, window, cx| v.question_up(false, window, cx));
        let can_move = self.native(cx).is_some_and(|pc| pc.read(cx).can_change_root(cx) && pc.read(cx).is_up(cx));
        let folder = can_move.then(|| {
            let words = d.hint("Signed in elsewhere on this PC already? Point Luna to that folder:");
            div().flex().flex_wrap().gap(u(4.)).child(words).child(d.link("accounts-first-folder", "Accounts folder…", folder))
        });
        div()
            .flex()
            .flex_col()
            .gap(u(10.))
            .w_full()
            .max_w(u(520.))
            .selector(|| "accounts-first".into())
            .child(div().text_size(u(16.)).font_weight(FontWeight::BOLD).child("No accounts yet"))
            .child(div().child(
                "An account is one sign-in to Claude Code or Codex. Every chat runs on one. Add as many as you have, and choose per chat.",
            ))
            .child(ui::card(d.p).children(rows))
            .children(folder)
    }

    /// The places whose accounts are not known now.
    fn unseen(&self, cx: &Context<Self>) -> Vec<String> {
        self.places.iter().filter(|(_, place)| place.read(cx).listed(cx).is_none()).map(|(name, _)| name.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hook_says_when_it_runs_and_that_the_library_gave_it() {
        let hook = |more: serde_json::Value| {
            let mut hook = serde_json::json!({
                "at": { "event": "PreToolUse", "group": 0, "handler": 0 }, "matcher": "Bash", "kind": "command", "runs": "a.sh",
                "runsKey": null, "timeout": null, "fields": [], "editable": true, "removable": true, "missing": null, "review": null
            });
            hook.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            hook_when(&serde_json::from_value(hook).unwrap())
        };
        assert_eq!(hook(serde_json::json!({})), "Runs before a tool runs: Bash.");
        assert_eq!(hook(serde_json::json!({ "matcher": "*" })), "Runs before a tool runs.");
        assert_eq!(hook(serde_json::json!({ "library": "no-force-push" })), "From the Library. Runs before a tool runs: Bash.");
    }
}

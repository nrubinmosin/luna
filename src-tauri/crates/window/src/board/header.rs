//! A pane's responsive title bar and its overflow menu.

use super::{Board, DIVIDER, MenuAt, Splits};
use crate::carry::{self, apart};
use crate::chat_ids::ChatId;
use crate::dialogs::rows::HelperCounts;
use crate::font::FAMILY;
use crate::host::cmd;
use crate::kit::{
    Button, Gel, H, H_PILL, Line, MenuItem, PANE_MENU_ROW_H, PILL_PAD, R, Tipped, capsule_gel, capsule_soft, field, flat_key_target, head,
    helper_pills, key_target, menu_with_scroll, status_chip, status_dot, tab_controls,
};
use crate::scale::{self, u};
use crate::selector::Selector;
use crate::state::WindowState;
use crate::theme::Palette;
use crate::workspace::{CLEAR_QUESTION, CLEAR_QUESTION_TIP, Live};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Bounds, Context, Div, Font, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, Pixels, SharedString, StatefulInteractiveElement, Styled, Window, canvas, deferred, div, font, px,
};
use serde::Deserialize;
use serde_json::json;
use std::rc::Rc;

const BAR_H: f32 = 30.;
const MENU_MARGIN: f32 = 4.;
pub(crate) const FOLDER_MAX: f32 = 180.;
/// A helpers' pill's share of the bar (`Detail::cap`).
const HELPERS_CAP: f32 = 128.;

#[derive(Deserialize)]
struct Repository {
    path: String,
    name: String,
    worktree: bool,
}

#[derive(Deserialize)]
struct OpenedFolder {
    folder: Repository,
    error: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct FolderKey {
    id: String,
    saved: String,
    reported: Option<String>,
}

impl FolderKey {
    fn for_chat(state: &WindowState, id: &str) -> Option<Self> {
        let chat = state.find(id)?;
        let saved = &state.folder_of(id)?.path;
        (!saved.is_empty()).then(|| Self { id: id.into(), saved: saved.clone(), reported: chat.worktree_path.clone() })
    }
}

#[derive(Default)]
pub(super) struct Lookup {
    /// Outer None is unresolved. Inner None is a host refusal.
    answer: Option<Option<Repository>>,
    looking_up: bool,
    opening: bool,
    /// Retry after a save only when the query raced a pending state write.
    retry_after: Option<u64>,
}

const LOOKUPS: usize = 2;
#[derive(Clone, Copy)]
pub(super) struct BarLook {
    pub width: f32,
    pub peek: bool,
}

impl BarLook {
    fn compact(self) -> bool {
        self.width <= 760.
    }

    fn tight(self) -> bool {
        self.width < 340.
    }

    /// Where every pill is short of room: its ends and the gaps give some up
    /// before its text does.
    fn narrow(self) -> bool {
        self.width <= 420.
    }

    fn trim(self, pill: Div) -> Div {
        pill.when(self.narrow(), |d| d.px(u(6.)))
    }

    /// How wide a pill with all of `label` is, a pixel over: laid out again at
    /// its own width, the text must not be cut.
    fn pill_width(self, label: &str, cx: &App) -> Pixels {
        let ts = cx.text_system();
        let font = ts.resolve_font(&Font { weight: FontWeight::BOLD, ..font(FAMILY) });
        let words: Pixels = label.chars().map(|c| ts.layout_width(font, scale::text(), c)).sum();
        words + u(if self.narrow() { 12. } else { 2. * PILL_PAD }) + px(1.)
    }

    fn shows(self, key: &str, renaming: bool) -> bool {
        if renaming {
            return false;
        }
        match key {
            "effort" | "ctx" => self.width > 700.,
            "unseat" => self.width > 520.,
            "model" => self.width > 420.,
            "draft" => self.width >= 300.,
            "folder" | "account" => self.width >= 260.,
            _ => true,
        }
    }
}

/// One reading on the bar. `cap` is the share it is given before the others:
/// what the bar has left over goes to those longer than theirs, so that one
/// is cut only where the bar has no room for it.
struct Detail<'a> {
    key: &'static str,
    title: &'static str,
    label: &'a str,
    tip: Vec<SharedString>,
    gel: Gel,
    cap: f32,
}

fn text(label: &str) -> Div {
    div().min_w_0().truncate().child(label.replace(['\n', '\r', '\t'], " "))
}

/// This is the size and position of the bar as last laid out, so an open
/// menu can use the side with room and keep its last action reachable.
fn menu_side(bar: Bounds<Pixels>, window: Pixels, want: Pixels) -> (bool, Pixels) {
    let below = window - bar.bottom() - u(MENU_MARGIN);
    let above = bar.top() - u(MENU_MARGIN);
    if want <= below || below >= above { (false, below.max(px(0.))) } else { (true, above.max(px(0.))) }
}

/// At rest, end a scrolling menu between rows so its bottom edge leaves
/// the next label whole.
fn menu_height(lines: &[Line], room: Pixels) -> Pixels {
    let mut height = u(8.);
    for line in lines {
        let next = height + if matches!(line, Line::Rule) { u(8.) + px(1.) } else { u(PANE_MENU_ROW_H) };
        if next > room {
            break;
        }
        height = next;
    }
    height.min(room)
}

impl Board {
    /// Once the board has been drawn, use the measured content width and
    /// the very same column share as the layout, including during drags.
    pub(super) fn pane_width(&self, state: &WindowState, splits: Splits, pane: Option<usize>, window: &Window) -> f32 {
        let inner = self.inner.get().map_or_else(
            || {
                let sidebar = crate::sidebar::layout_width(state.sidebar.pinned);
                scale::width(window) - 2. - sidebar - 8.
            },
            |size| f32::from(size.width) / scale::current(),
        );
        let Some(i) = pane else {
            // The peek spans the board's padding, inside its own border.
            return inner + 8. - 4.;
        };
        if state.layout() == 1 {
            return inner;
        }
        let left = i == 0 || (state.layout() == 4 && i == 2);
        (inner - DIVIDER) * if left { splits.col } else { 1. - splits.col }
    }

    pub(super) fn look_up_repositories(&mut self, state: &WindowState, cx: &mut Context<Self>) {
        if self.models.host.session_paths().is_guest() {
            self.repositories.clear();
            return;
        }
        let folders = state.shown().into_iter().filter_map(|p| FolderKey::for_chat(state, p.local()?)).collect::<Vec<_>>();
        let workspace = self.workspace().read(cx);
        let saved = workspace.saved_sequence();
        let retry_after = (!workspace.saved_all()).then_some(saved);
        self.repositories.retain(|key, lookup| {
            lookup.looking_up || lookup.opening || (folders.contains(key) && lookup.retry_after.is_none_or(|seq| saved <= seq))
        });
        let pending = self.repositories.values().filter(|lookup| lookup.looking_up).count();
        let start = folders
            .into_iter()
            .filter(|key| !self.repositories.contains_key(key))
            .take(LOOKUPS.saturating_sub(pending))
            .collect::<Vec<_>>();
        for key in start {
            self.repositories.insert(key.clone(), Lookup { looking_up: true, retry_after, ..Lookup::default() });
            let answer = self.models.host.call(cmd::PANE_REPOSITORY, json!({ "id": key.id }));
            cx.spawn(async move |board, cx| {
                let repo = answer.await.ok().and_then(|v| serde_json::from_value::<Repository>(v).ok());
                let _ = board.update(cx, |this, cx| {
                    if let Some(slot) = this.repositories.get_mut(&key) {
                        slot.looking_up = false;
                        if !slot.opening && slot.answer.is_none() {
                            slot.answer = Some(repo);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn open_launch_folder(&mut self, key: FolderKey, shown: Option<String>, cx: &mut Context<Self>) {
        if self.models.host.session_paths().is_guest() {
            return;
        }
        let slot = self.repositories.entry(key.clone()).or_default();
        if slot.opening {
            return;
        }
        slot.opening = true;
        let scope = crate::host::Attachment::capture(&self.models.host);
        self.workspace().update(cx, crate::workspace::Workspace::flush_now);
        let answer = scope.call(cmd::OPEN_PANE_FOLDER, json!({ "id": key.id }));
        cx.spawn(async move |board, cx| {
            let result = answer.await.and_then(|v| serde_json::from_value::<OpenedFolder>(v).map_err(|why| why.to_string()));
            let _ = board.update(cx, |this, cx| {
                let slot = this.repositories.entry(key).or_default();
                slot.opening = false;
                let notice = match result {
                    Ok(OpenedFolder { folder, error }) => {
                        let changed = shown.is_some_and(|path| path != folder.path);
                        let notice = error
                            .map(|why| ("Could not open the launch folder", why))
                            .or_else(|| changed.then(|| ("Launch folder changed", format!("Opened {}", folder.path))));
                        slot.answer = Some(Some(folder));
                        slot.retry_after = None;
                        notice
                    }
                    Err(why) => {
                        if !slot.looking_up {
                            slot.answer.get_or_insert(None);
                        }
                        Some(("Could not open the launch folder", why))
                    }
                };
                if let Some((title, body)) = notice {
                    this.workspace().update(cx, |w, cx| w.on_notice(title.into(), body, None, cx));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn helpers(
        &self,
        p: &Palette,
        bar: (&str, BarLook),
        source: (&super::Place, &crate::Models),
        counts: HelperCounts,
        tab_stops: bool,
        cx: &App,
    ) -> Vec<AnyElement> {
        let (key, look) = bar;
        let (place, owner) = source;
        let (working, waiting) = counts.labels(look.compact());
        let (working_tip, waiting_tip) = counts.labels(false);
        let whole = [Some(&working), waiting.as_ref()].map(|label| label.map_or(px(0.), |label| look.pill_width(label, cx)));
        let (working, waiting) = helper_pills(p, text(&working), waiting.as_deref().map(text));
        [("helpers", (counts.working > 0).then_some((working, working_tip))), ("helpers-waiting", waiting.zip(waiting_tip))]
            .into_iter()
            .zip(whole)
            .filter_map(|((suffix, pill), whole)| pill.map(|(face, tip)| (suffix, face, tip, whole)))
            .map(|(suffix, face, tip, whole)| {
                let selector = format!("{key}-{suffix}");
                let anchor = if suffix == "helpers" { key.to_owned() } else { format!("{key}-waiting") };
                let opener = crate::dialogs::pane_opener(&anchor, place);
                let place = place.clone();
                let owner = owner.clone();
                apart(look.trim(face), &self.carry)
                    .flex_grow(1.)
                    .flex_basis(whole.min(u(HELPERS_CAP)))
                    .max_w(whole)
                    .id(SharedString::from(selector.clone()))
                    .selector(move || selector.clone())
                    .cursor_pointer()
                    .map(|control| key_target(control, p, H_PILL / 2.).tab_stop(tab_stops))
                    .tip(self.tips, p, vec![tip.into()])
                    .child(crate::dialogs::opener(crate::dialogs::BOARD, opener.clone()))
                    .on_click(move |_, window, cx| {
                        crate::dialogs::helpers_from_pane(owner.clone(), place.id(), &opener, suffix == "helpers-waiting", window, cx);
                    })
                    .into_any_element()
            })
            .collect()
    }

    pub(super) fn title_bar(
        &self,
        p: &Palette,
        state: &WindowState,
        at: MenuAt,
        place: &super::Place,
        look: BarLook,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(owner) = self.owner(place, cx) else {
            return div().text_color(p.text_dim).child("Environment unavailable").into_any_element();
        };
        let ws = owner.workspace.read(cx);
        let id = place.id();
        let Some(chat) = ws.state.find(id).cloned() else {
            return div().text_color(p.text_dim).child("Waiting for the chat list…").into_any_element();
        };
        let live: Live = ws.live(id);
        let status = ws.shown_status(&chat, cx);
        let counts = ws.helper_counts(Some(id));
        let key = match (at, look.peek) {
            (MenuAt::Pane(i), false) => format!("pane-{}", i + 1),
            _ => "peek".into(),
        };
        let editor = self.renaming.as_ref().filter(|r| r.chat == id && r.workspace == owner.workspace);
        let renaming = editor.is_some();
        let tab_stops = look.peek || state.peek.is_none();
        let target = cx
            .try_global::<crate::Targets>()
            .filter(|targets| targets.0.len() > 1)
            .and_then(|targets| targets.0.iter().find(|(_, m)| m.workspace == owner.workspace))
            .map(|(target, _)| target);
        // Allow for the label before deciding which details fit on the bar.
        let look = BarLook { width: look.width - if target.is_some() { 112. } else { 0. }, ..look };
        // The name being typed takes the room of the helpers' words.
        let pills_look = BarLook { width: if renaming { look.width.min(760.) } else { look.width }, ..look };
        let title = target.map_or_else(|| chat.name.clone(), |t| format!("{t} · {}", chat.name));
        let name = match editor {
            Some(r) => {
                div().debug_selector(|| format!("{key}-rename")).flex_1().min_w(u(40.)).child(field(p, &r.input, true)).into_any_element()
            }
            None => text(&title)
                .flex_shrink(2.)
                .min_w(u(20.))
                .max_w(u(240.))
                .font_weight(FontWeight::BOLD)
                .debug_selector(|| format!("{key}-name"))
                .id(SharedString::from(format!("{key}-name")))
                .tip(self.tips, p, vec![title.into()])
                .into_any_element(),
        };

        let folder = FolderKey::for_chat(&ws.state, id);
        let paths = owner.host.session_paths();
        let guest_path = folder.as_ref().filter(|_| paths.is_guest()).map(|key| live.cwd.as_deref().unwrap_or(&key.saved));
        let guest_label = guest_path.map(|path| paths.display(path));
        let folder_label = folder.as_ref().map(|key| {
            if paths.is_guest() {
                return (
                    guest_label.as_deref().unwrap_or_default(),
                    guest_path,
                    key.reported.is_some() && key.reported.as_deref() == guest_path,
                );
            }
            match self.repositories.get(key).and_then(|lookup| lookup.answer.as_ref()) {
                Some(Some(repo)) => (repo.name.as_str(), Some(repo.path.as_str()), repo.worktree),
                Some(None) => ("Launch folder unavailable", None, false),
                None => ("Resolving folder…", None, false),
            }
        });
        let context = live.context.map(|c| format!("{:.0}%", (c * 100.).clamp(0., 100.))).unwrap_or_default();
        let context_text = if context.is_empty() { String::new() } else { format!("ctx {context}") };
        let account_gel = match chat.provider {
            crate::Provider::Claude => Gel::claude(p),
            crate::Provider::Codex => Gel::codex(p),
        };
        let neutral = Gel::neutral(p);
        let details = [
            Detail { key: "model", title: "Model", label: chat.pane_model(), tip: vec![chat.pane_model().into()], gel: neutral, cap: 110. },
            Detail { key: "effort", title: "Effort", label: &chat.effort, tip: vec![chat.effort.clone().into()], gel: neutral, cap: 82. },
            Detail {
                key: "account",
                title: "Account",
                label: &chat.account,
                tip: vec![chat.account.clone().into()],
                gel: account_gel,
                cap: 120.,
            },
            Detail {
                key: "ctx",
                title: "Context",
                label: &context_text,
                tip: ctx_tip(live.context_auto_compact, live.to_compact),
                gel: neutral,
                cap: 80.,
            },
        ];
        let detail_pills = details.iter().filter(|d| !d.label.is_empty() && look.shows(d.key, renaming)).map(|d| {
            let selector = format!("{key}-{}", d.key);
            let whole = look.pill_width(d.label, cx);
            look.trim(if d.key == "ctx" { capsule_soft(p, text(d.label)) } else { capsule_gel(d.gel, false, text(d.label)) })
                .flex_grow(1.)
                .flex_shrink(1.)
                .flex_basis(whole.min(u(d.cap)))
                .min_w(u(30.))
                .max_w(whole)
                .id(SharedString::from(selector.clone()))
                .debug_selector(|| selector.clone())
                .tip(self.tips, p, d.tip.clone())
        });
        let folder_pill =
            folder_label.zip(folder.as_ref()).filter(|_| look.shows("folder", renaming)).map(|((label, path, worktree), folder_key)| {
                let selector = format!("{key}-folder");
                let icon = div()
                    .relative()
                    .flex_none()
                    .w(u(11.))
                    .h(u(7.))
                    .mt(u(2.))
                    .rounded(u(1.))
                    .bg(neutral.text)
                    .child(div().absolute().top(u(-2.)).left_0().w(u(5.)).h(u(3.)).rounded(u(1.)).bg(neutral.text));
                let content = div()
                    .flex()
                    .min_w_0()
                    .gap(u(4.))
                    .items_center()
                    .child(icon)
                    .child(text(label).when(paths.is_guest(), |d| d.text_ellipsis_start()))
                    .children(worktree.then(|| div().flex_none().text_size(u(13.)).child("⎇")));
                let key = folder_key.clone();
                let shown = path.map(str::to_owned);
                // A new target retires the old tooltip without resetting the button's focus.
                let tip_id = SharedString::from(format!("folder-tip:{label}\n{}", path.unwrap_or_default()));
                let tips = std::iter::once(label.into()).chain(path.map(|path| paths.full_display(path).into_owned().into())).collect();
                let tip = div().id(tip_id).absolute().inset_0().tip(self.tips, p, tips);
                apart(look.trim(capsule_gel(neutral, true, content)), &self.carry)
                    .flex_shrink(1.)
                    .min_w(u(if worktree { 46. } else { 32. }))
                    .max_w(u(FOLDER_MAX))
                    .id(SharedString::from(selector.clone()))
                    .selector(move || selector.clone())
                    .child(tip)
                    .when(!paths.is_guest(), |d| {
                        d.cursor_pointer()
                            .map(|control| key_target(control, p, H_PILL / 2.).tab_stop(tab_stops))
                            .on_click(cx.listener(move |b, _, _, cx| b.open_launch_folder(key.clone(), shown.clone(), cx)))
                    })
            });
        let control = |suffix: &str| {
            let key = format!("{key}-{suffix}");
            apart(div(), &self.carry).flex_none().id(SharedString::from(key.clone())).selector(move || key.clone()).cursor_pointer()
        };
        let draft = live.draft_tag().map(|tag| tag.replace(" · ", ", "));
        let show_minimize = matches!(at, MenuAt::Pane(_)) && look.shows("unseat", renaming);
        let show_close = matches!(at, MenuAt::Pane(_));
        let (button_w, gap, pad) = if look.width < 190. { (18., 3., 4.) } else { (H, if look.narrow() { 3. } else { 5. }, 5.) };
        let from = match at {
            MenuAt::Pane(i) if !look.peek => Some(i),
            _ => None,
        };
        let mut bar = div()
            .id(SharedString::from(format!("{key}-bar")))
            .tab_group()
            .on_key_down(tab_controls)
            .relative()
            .flex()
            .flex_none()
            .min_w_0()
            .items_center()
            .gap(u(gap))
            .px(u(pad))
            .h(u(BAR_H))
            .mb(u(4.))
            .rounded(u(6.))
            .bg(head(p))
            .text_color(p.text)
            // Taken by the mouse to another pane; the peek stands in none.
            .when_some(from.filter(|_| !renaming), |bar, pane| {
                let (carry, chat) = (self.carry.clone(), place.clone());
                bar.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                        let keyboard = window.focused(cx);
                        let state = &this.workspace().read(cx).state;
                        let (board, layout) = (state.board, state.layout());
                        carry.update(cx, |c, _| c.press(&chat, Some(pane), (board, layout), e.position, keyboard));
                    }),
                )
                .when(self.carry.read(cx).carried() == Some(place), |bar| bar.opacity(carry::TAKEN))
            })
            .child(if look.tight() {
                status_dot(p, status)
                    .id(SharedString::from(format!("{key}-status")))
                    .tip(self.tips, p, vec![status.word().into()])
                    .into_any_element()
            } else {
                look.trim(status_chip(p, status)).into_any_element()
            })
            .children(live.question_tag(look.narrow()).filter(|_| look.shows("question", renaming)).map(|label| {
                let selector = format!("{key}-question");
                look.trim(capsule_gel(Gel::attention(p), false, text(&label)))
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .tip(self.tips, p, live.question_tip().into_iter().collect())
            }))
            .children(draft.as_ref().filter(|_| look.shows("draft", renaming)).map(|label| {
                let gel = Gel::attention(p);
                look.trim(capsule_gel(gel, false, text(label)))
                    .flex_shrink(1.)
                    .min_w(u(30.))
                    .max_w(u(82.))
                    .id(SharedString::from(format!("{key}-draft")))
                    .tip(self.tips, p, live.draft_tip())
            }))
            .child(name)
            .children(self.helpers(p, (&key, pills_look), (place, &owner), counts, tab_stops, cx))
            .children(folder_pill)
            .children(detail_pills)
            .child(
                key_target(control("menu"), p, R)
                    .ml_auto()
                    .tab_stop(tab_stops)
                    .tip(self.tips, p, vec!["Pane menu".into()])
                    .on_click(cx.listener(move |this, click: &gpui::ClickEvent, window, cx| {
                        if this.menu == Some(at) {
                            this.menu = None;
                            this.menu_return = None;
                        } else {
                            this.menu = Some(at);
                            this.menu_return = window.focused(cx);
                            this.menu_scroll.set_offset(gpui::point(px(0.), px(0.)));
                            if click.is_keyboard() {
                                window.focus(&this.menu_first, cx);
                            }
                        }
                        cx.notify();
                    }))
                    .child(Button::new("", "…").w(u(button_w)).face(p)),
            );
        if let (MenuAt::Pane(i), true) = (at, show_minimize) {
            bar = bar.child(
                flat_key_target(control("unseat"), p, R)
                    .tab_stop(tab_stops)
                    .tip(self.tips, p, vec!["Minimize (take off the board)".into()])
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.workspace().update(cx, |w, cx| w.unseat(i, cx));
                    }))
                    .child(Button::new("", "–").flat().w(u(button_w)).face(p)),
            );
        }
        if show_close {
            let id = place.clone();
            bar = bar.child(
                flat_key_target(control("delete"), p, R)
                    .tab_stop(tab_stops)
                    .tip(self.tips, p, vec!["Close chat".into()])
                    .on_click(cx.listener(move |b, _, window, cx| b.ask_delete(&id, window, cx)))
                    .child(Button::new("", "✕").flat().w(u(button_w)).face(p)),
            );
        }
        if self.menu != Some(at) || (!look.peek && state.peek.is_some()) {
            return bar.into_any_element();
        }

        let inset = u(pad + (button_w + 2. + gap) * (usize::from(show_minimize) + usize::from(show_close)) as f32);
        let menu_bar = self.menu_bar.get();
        let width = menu_bar.map_or(u(160.), |(bar, _)| (bar.right() - inset - u(MENU_MARGIN)).min(u(260.)));
        let mut lines = Vec::new();
        for d in details.iter().filter(|d| !d.label.is_empty() && !look.shows(d.key, renaming)) {
            let label = if d.key == "ctx" { &context } else { d.label };
            let title = format!("{}  {label}", d.title);
            let mut tips = vec![title.clone().into()];
            if d.key == "ctx" {
                tips.extend(d.tip.iter().cloned());
            }
            lines.push(Line::Item(MenuItem::information(format!("menu-{}", d.key), title).truncate(self.tips, tips)));
        }
        if let Some(((label, path, worktree), key)) = folder_label.zip(folder.as_ref()).filter(|_| !look.shows("folder", renaming)) {
            let tips = std::iter::once(label.into()).chain(path.map(|path| paths.full_display(path).into_owned().into())).collect();
            let icon = if worktree { " ⎇" } else { "" };
            if paths.is_guest() {
                lines.push(Line::Item(MenuItem::information("menu-folder", format!("Folder  {label}{icon}")).truncate(self.tips, tips)));
            } else {
                let key = key.clone();
                let shown = path.map(str::to_owned);
                let row = format!("Open folder  {label}{icon}");
                lines.push(self.action("folder", row, tips, cx, move |b, _, cx| b.open_launch_folder(key.clone(), shown.clone(), cx)));
            }
        }
        if let Some(draft) = draft.filter(|_| !look.shows("draft", renaming)) {
            lines.push(Line::Item(MenuItem::information("menu-draft", draft).truncate(self.tips, live.draft_tip())));
        }
        if let (MenuAt::Pane(i), false) = (at, show_minimize) {
            lines.push(
                self.action("unseat", "Minimize".into(), vec![], cx, move |b, _, cx| b.workspace().update(cx, |w, cx| w.unseat(i, cx))),
            );
        }
        if !lines.is_empty() {
            lines.push(Line::Rule);
        }
        if let Some(path) = guest_path.filter(|path| !path.chars().any(char::is_control)).map(str::to_owned) {
            let host = owner.host.clone();
            let tip = paths.full_display(&path).into_owned().into();
            lines.push(self.action("copy-folder", "Copy folder path".into(), vec![tip], cx, move |_, _, cx| {
                let written = host.write_clipboard_text(path.clone());
                cx.background_spawn(async move {
                    if let Err(e) = written.await {
                        log::warn!("copy the folder path: {e}");
                    }
                })
                .detach();
            }));
        }
        for id in [ChatId::Luna, ChatId::Session] {
            let (key, label) = id.item();
            let copied = place.clone();
            let item = self.action_item(key, label.into(), cx, move |b, _, cx| {
                if let Some(owner) = b.owner(&copied, cx) {
                    id.copy(&owner, &copied, cx);
                }
            });
            lines.push(Line::Item(id.decorate(item, &chat, self.tips, width >= u(208.))));
        }
        if live.question.is_some() {
            let asked = place.id().to_owned();
            let ws = owner.workspace.clone();
            lines.push(self.action("clear-question", CLEAR_QUESTION.into(), vec![CLEAR_QUESTION_TIP.into()], cx, move |_, _, cx| {
                ws.update(cx, |w, cx| w.clear_question(&asked, cx))
            }));
        }
        let session = place.clone();
        lines.push(self.action("properties", "Properties…".into(), vec![], cx, move |_, window, cx| {
            crate::panels::properties_from_pane(owner.clone(), session.id(), window, cx);
        }));
        let renamed = place.clone();
        lines.push(self.action("rename", "Rename…".into(), vec![], cx, move |b, window, cx| b.start_rename(&renamed, window, cx)));
        let deleted = place.clone();
        lines.push(self.action("delete", "Delete…".into(), vec![], cx, move |b, window, cx| b.ask_delete(&deleted, window, cx)));
        let layout = state.layout();
        if at == MenuAt::Peek || layout > 1 {
            lines.push(Line::Rule);
        }
        match at {
            MenuAt::Pane(i) => {
                for n in (0..layout).filter(|n| *n != i) {
                    let chat = place.clone();
                    lines.push(self.action(&format!("move-{}", n + 1), format!("Move to pane {}", n + 1), vec![], cx, move |b, _, cx| {
                        b.workspace().update(cx, |w, cx| w.put(n, &chat, cx))
                    }));
                }
                for n in (0..layout).filter(|n| *n != i) {
                    lines.push(self.action(
                        &format!("swap-{}", n + 1),
                        format!("Swap with pane {}", n + 1),
                        vec![],
                        cx,
                        move |b, _, cx| b.workspace().update(cx, |w, cx| w.swap(i, n, cx)),
                    ));
                }
            }
            MenuAt::Peek => {
                for n in 0..layout {
                    let chat = place.clone();
                    lines.push(self.action(&format!("put-{}", n + 1), format!("Put in pane {}", n + 1), vec![], cx, move |b, _, cx| {
                        b.workspace().update(cx, |w, cx| w.put(n, &chat, cx))
                    }));
                }
            }
        }
        let (laid, board) = (self.menu_bar.clone(), cx.entity().downgrade());
        let where_bar = canvas(
            move |bounds, window, cx| {
                let now = Some((bounds, window.viewport_size().height));
                if laid.replace(now) != now {
                    cx.defer(move |cx| {
                        let _ = board.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();
        let want = menu_height(&lines, px(f32::INFINITY));
        let (above, room) = menu_bar.map_or((false, want), |(bar, window)| menu_side(bar, window, want));
        let height = menu_height(&lines, room);
        let popup = menu_with_scroll("pane-menu", p, width, lines, Some((&self.menu_scroll, &self.menu_first)))
            .w(width)
            .absolute()
            .when(above, |d| d.bottom(u(BAR_H + 1.)))
            .when(!above, |d| d.top(u(BAR_H + 1.)))
            .right(inset)
            .max_h(height)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                this.menu_return = None;
                cx.notify();
            }));
        bar.child(where_bar).child(deferred(popup).with_priority(1)).into_any_element()
    }

    fn action(
        &self,
        key: &str,
        label: String,
        tips: Vec<SharedString>,
        cx: &mut Context<Self>,
        run: impl Fn(&mut Board, &mut Window, &mut Context<Board>) + 'static,
    ) -> Line {
        Line::Item(self.action_item(key, label, cx, run).truncate(self.tips, tips))
    }

    fn action_item(
        &self,
        key: &str,
        label: String,
        cx: &mut Context<Self>,
        run: impl Fn(&mut Board, &mut Window, &mut Context<Board>) + 'static,
    ) -> MenuItem {
        let board = cx.entity().downgrade();
        MenuItem::new(
            format!("menu-{key}"),
            label,
            Rc::new(move |window, cx| {
                let _ = board.update(cx, |this, cx| {
                    this.menu = None;
                    if let Some(opener) = this.menu_return.take() {
                        window.focus(&opener, cx);
                    }
                    run(this, window, cx);
                    cx.notify();
                });
            }),
        )
        .danger(key == "delete")
        .keyboard()
    }
}

/// The context meter's denominator and, when known, remaining tokens.
pub(crate) fn ctx_tip(auto_compact: bool, to_compact: Option<u64>) -> Vec<SharedString> {
    let basis = if auto_compact { "Share of auto-compaction limit" } else { "Share of model window" };
    let mut lines = vec![basis.into()];
    if let Some(tokens) = to_compact {
        lines.push(format!("~{}k tokens to auto-compaction (estimated)", tokens / 1000).into());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    #[test]
    fn a_menu_opens_on_the_side_with_room() {
        let bar = |y| Bounds::new(point(px(0.), px(y)), size(px(300.), px(BAR_H)));
        assert_eq!(menu_side(bar(30.), px(600.), px(200.)), (false, px(536.)));
        assert_eq!(menu_side(bar(330.), px(600.), px(300.)), (true, px(326.)));
        assert_eq!(menu_side(bar(200.), px(400.), px(300.)), (true, px(196.)));
        assert_eq!(menu_side(bar(100.), px(400.), px(300.)), (false, px(266.)));
    }

    #[test]
    fn a_scrolling_pane_menu_ends_between_rows_at_rest() {
        let info = || Line::Item(MenuItem::information("row", "Model"));
        let lines = [info(), Line::Rule, info(), info()];
        assert_eq!(menu_height(&lines, u(70.)), u(53.));
        assert_eq!(menu_height(&lines, u(200.)), u(71.));
    }

    #[test]
    fn pane_details_shed_in_order_at_the_widths_of_the_pane() {
        let look = |width| BarLook { width, peek: false };
        for (width, compact, hidden) in [
            (920., false, vec![]),
            (760., true, vec![]),
            (700., true, vec!["effort", "ctx"]),
            (520., true, vec!["effort", "ctx", "unseat"]),
            (380., true, vec!["effort", "ctx", "unseat", "model"]),
            (160., true, vec!["effort", "ctx", "unseat", "model", "folder", "account"]),
        ] {
            assert_eq!(look(width).compact(), compact);
            let actual: Vec<_> = ["effort", "ctx", "unseat", "model", "folder", "account"]
                .into_iter()
                .filter(|key| !look(width).shows(key, false))
                .collect();
            assert_eq!(actual, hidden);
        }
    }
}

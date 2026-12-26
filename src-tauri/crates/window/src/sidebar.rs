//! The board's chats, by target and folder. The same pin holds the list beside the
//! board or leaves a strip that opens over it under the pointer.

use crate::carry::{self, Carry, apart};
use crate::chat_ids::ChatId;
use crate::dto::LinkState;
use crate::identity::Target;
use crate::kit::paint::source_list_shadow;
use crate::kit::{Button, Line, MenuItem, Pick, R_CARD, Tipped, badge, dot, face, field, list, menu, row_dot, selected_text, tips_on};
use crate::models::Models;
use crate::state::Place;
mod groups;
use crate::motion::{self, EASE_OUT};
use crate::rename::Renaming;
use crate::scale::u;
use crate::selector::Selector;
use crate::state::{Chat, Folder, board_label};
use crate::theme::{Palette, gb};
use crate::workspace::{Live, Workspace};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, Bounds, Context, Div, Entity, FocusHandle, FontWeight, HoverListenerMode, InteractiveElement, IntoElement,
    KeyDownEvent, Modifiers, MouseButton, ParentElement, PathBuilder, Pixels, Point, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Window, anchored, canvas, deferred, div, point, px, rgb,
};
use groups::{Group, OFFLINE, connected, key};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

const STRIP: f32 = 26.;
const WIDTH: f32 = 232.;
const INSET: f32 = 6.;
const SLIDE: Duration = Duration::from_millis(150);

pub(crate) const MENU_CONTEXT: &str = "LunaSidebarMenu";

/// The space reserved beside the board even while the unpinned list is open.
pub(crate) fn layout_width(pinned: bool) -> f32 {
    (if pinned { WIDTH } else { STRIP }) + 2. * INSET
}

fn chat_tip(chat: &Chat, live: &Live) -> Vec<SharedString> {
    let title = if chat.account.is_empty() { chat.name.clone() } else { format!("{} · {}", chat.name, chat.account) };
    let mut lines = vec![title.into()];
    lines.extend(live.question_tip());
    lines.extend(live.draft_tip());
    lines
}

struct Slide {
    from: f32,
    open: bool,
    start: Instant,
}

impl Slide {
    fn fraction(&self, now: Instant) -> f32 {
        let t = now.duration_since(self.start).as_secs_f32() / SLIDE.as_secs_f32();
        let to = if self.open { 1. } else { 0. };
        self.from + (to - self.from) * EASE_OUT.at(t)
    }
}

struct RowMenu {
    chat: Place,
    at: Point<Pixels>,
    keyboard: Option<KeyboardMenu>,
}

struct KeyboardMenu {
    restore: FocusHandle,
    items: Vec<(RowAction, FocusHandle)>,
}

impl KeyboardMenu {
    fn stop(&self, action: RowAction) -> Option<FocusHandle> {
        self.items.iter().find(|(key, _)| *key == action).map(|(_, focus)| focus.clone())
    }
}

#[derive(Clone)]
struct RowFocus {
    row: FocusHandle,
    rename: FocusHandle,
    delete: FocusHandle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowAction {
    ClearQuestion,
    Properties,
    Rename,
    Copy(ChatId),
    /// To this pane of the board on screen.
    Pane(usize),
    /// To a pane the board gets for it.
    AddPane,
    Delete,
}

/// What of a chat its row's menu goes by.
#[derive(Clone, Copy)]
struct Offers {
    online: bool,
    has_session: bool,
    /// It has a question standing, without which there is no item to clear it.
    asks: bool,
    /// The panes of the board on screen, and the one the chat stands in.
    panes: usize,
    pane: Option<usize>,
}

impl RowAction {
    /// In the order the menu shows them.
    const MENU: [Self; 11] = [
        Self::ClearQuestion,
        Self::Properties,
        Self::Rename,
        Self::Copy(ChatId::Luna),
        Self::Copy(ChatId::Session),
        Self::Pane(0),
        Self::Pane(1),
        Self::Pane(2),
        Self::Pane(3),
        Self::AddPane,
        Self::Delete,
    ];

    /// One of the row of panes, a single stop for Up and Down.
    fn places(self) -> bool {
        matches!(self, Self::Pane(_) | Self::AddPane)
    }

    fn needs_link(self) -> bool {
        matches!(self, Self::ClearQuestion | Self::Properties | Self::Delete)
    }

    fn enabled(self, o: Offers) -> bool {
        (o.online || !self.needs_link())
            && match self {
                Self::Copy(ChatId::Session) => o.has_session,
                Self::ClearQuestion => o.asks,
                Self::Pane(n) => n < o.panes && o.pane != Some(n),
                Self::AddPane => o.panes < 4,
                _ => true,
            }
    }

    fn item(self) -> (&'static str, &'static str) {
        match self {
            Self::ClearQuestion => ("clear-question", crate::workspace::CLEAR_QUESTION),
            Self::Properties => ("properties", "Properties…"),
            Self::Rename => ("rename", "Rename…"),
            Self::Copy(id) => id.item(),
            Self::Pane(n) => [("pane-1", "1"), ("pane-2", "2"), ("pane-3", "3"), ("pane-4", "4")][n],
            Self::AddPane => ("pane-add", "+"),
            Self::Delete => ("delete", "Delete…"),
        }
    }
}

pub struct Sidebar {
    models: Models,
    carry: Entity<Carry>,
    pub(crate) renaming: Option<Renaming>,
    pub(crate) renders: usize,
    over: bool,
    slide: Option<Slide>,
    hovered_row: Option<Place>,
    menu: Option<RowMenu>,
    tips: bool,
    focus: FocusHandle,
    pin: FocusHandle,
    rows: HashMap<Place, RowFocus>,
    tab_stops: bool,
    scroll: ScrollHandle,
    #[cfg(any(test, feature = "shots"))]
    demo_open: bool,
    #[cfg(all(feature = "shots", not(test)))]
    demo_width: Option<f32>,
}

impl Sidebar {
    pub fn new(models: Models, carry: Entity<Carry>, cx: &mut Context<Self>) -> Sidebar {
        cx.observe(&carry, |this, carry, cx| {
            // A chat taken out of a list open over the board: the list goes
            // back, off the pane it covers. The moves are the carry's, so it
            // does not hear of the pointer leaving.
            if carry.read(cx).over().is_some() {
                this.over = false;
                this.hovered_row = None;
            }
            cx.notify();
        })
        .detach();
        cx.subscribe(&models.shell, |_, _, _: &crate::TargetsChanged, cx| cx.notify()).detach();
        cx.observe(&models.core, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.workspace, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.shell, |_, _, cx| cx.notify()).detach();
        Sidebar {
            models,
            carry,
            renaming: None,
            renders: 0,
            over: false,
            slide: None,
            hovered_row: None,
            menu: None,
            tips: true,
            focus: cx.focus_handle(),
            pin: cx.focus_handle(),
            rows: HashMap::new(),
            tab_stops: false,
            scroll: ScrollHandle::new(),
            #[cfg(any(test, feature = "shots"))]
            demo_open: false,
            #[cfg(all(feature = "shots", not(test)))]
            demo_width: None,
        }
    }

    fn workspace(&self) -> &Entity<Workspace> {
        &self.models.workspace
    }

    pub(crate) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(menu) = self.menu.take() else { return false };
        if let Some(keys) = menu.keyboard
            && keys.items.iter().any(|(_, focus)| focus.is_focused(window))
        {
            keys.restore.focus(window, cx);
        }
        cx.notify();
        true
    }

    pub(crate) fn open_menu(&mut self, chat: impl Into<Place>, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.menu = Some(RowMenu { chat: chat.into(), at, keyboard: None });
        cx.notify();
    }

    #[cfg(any(test, feature = "shots"))]
    pub(crate) fn demo_expand(&mut self, cx: &mut Context<Self>) {
        self.demo_open = true;
        cx.notify();
    }

    #[cfg(all(feature = "shots", not(test)))]
    pub(crate) fn demo_width(&mut self, width: f32, cx: &mut Context<Self>) {
        self.demo_width = Some(width);
        cx.notify();
    }

    fn expanded_width(&self) -> f32 {
        #[cfg(all(feature = "shots", not(test)))]
        if let Some(width) = self.demo_width {
            return width;
        }
        WIDTH
    }

    pub(crate) fn reserved_width(&self, pinned: bool) -> f32 {
        if pinned { self.expanded_width() + 2. * INSET } else { layout_width(false) }
    }

    #[cfg(any(test, feature = "shots"))]
    pub(crate) fn demo_bottom_menu(&mut self, chat: &str, window: &Window, cx: &mut Context<Self>) {
        self.scroll.set_offset(point(px(0.), -self.scroll.max_offset().y));
        self.open_menu(chat, point(u(172.), self.scroll.bounds().bottom() - u(11.)), cx);
        // The fit test and shots both call this after the fixture's first layout.
        debug_assert!(self.scroll.bounds().bottom() <= window.viewport_size().height);
    }

    pub(crate) fn focus_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(window, cx);
        if self.focus.contains_focused(window, cx) {
            self.models.home.focus(window, cx);
            self.workspace().update(cx, |ws, cx| {
                ws.focus_home(cx);
                cx.notify();
            });
        } else {
            self.pin.focus(window, cx);
        }
        cx.notify();
    }

    fn open_from_keyboard(&mut self, id: &Place, at: Point<Pixels>, restore: FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        let Some(offers) = self.offers(id, cx) else { return };
        let items: Vec<_> = RowAction::MENU.into_iter().map(|action| (action, cx.focus_handle())).collect();
        if let Some((_, focus)) = items.iter().find(|(action, _)| action.enabled(offers)) {
            focus.focus(window, cx);
        }
        self.menu = Some(RowMenu { chat: id.to_owned(), at, keyboard: Some(KeyboardMenu { restore, items }) });
        cx.notify();
    }

    fn offers(&self, place: &Place, cx: &App) -> Option<Offers> {
        let owner = crate::target_models(&place.target(), cx)?;
        let ws = owner.workspace.read(cx);
        let board = &self.workspace().read(cx).state;
        Some(Offers {
            online: connected(&owner, cx),
            has_session: ws.state.find(place.id()).is_some_and(|chat| chat.session_id.is_some()),
            asks: ws.asks(place.id()),
            panes: board.layout(),
            pane: board.pane_of(place),
        })
    }

    fn navigate(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        let tabs = key == "tab" && (mods == Modifiers::none() || mods == Modifiers { shift: true, ..Modifiers::none() });
        let arrows = (key == "up" || key == "down") && mods == Modifiers::none();
        let sideways = (key == "left" || key == "right") && mods == Modifiers::none();
        if let Some((place, menu)) = self.menu.as_ref().and_then(|menu| menu.keyboard.as_ref().map(|keys| (&menu.chat, keys)))
            && (tabs || arrows || sideways)
        {
            let Some(offers) = self.offers(place, cx) else { return };
            let items: Vec<_> = menu.items.iter().filter(|(action, _)| action.enabled(offers)).collect();
            let i = items.iter().position(|(_, focus)| focus.is_focused(window)).unwrap_or(0);
            // Left and Right go along the row of panes; the other keys
            // take that row as one item.
            let stops: Vec<usize> = if sideways {
                if !items[i].0.places() {
                    return;
                }
                (0..items.len()).filter(|&n| items[n].0.places()).collect()
            } else {
                (0..items.len()).filter(|&n| n == 0 || !(items[n].0.places() && items[n - 1].0.places())).collect()
            };
            let len = stops.len();
            let at = stops.iter().rposition(|&n| n <= i).unwrap_or(0);
            let next = if mods.shift || key == "up" || key == "left" { (at + len - 1) % len } else { (at + 1) % len };
            items[stops[next]].1.focus(window, cx);
        } else if tabs {
            if mods.shift {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
        } else {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    /// Esc while a name is being edited: let it go and give focus back.
    pub fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(r) = self.renaming.take() else { return false };
        r.give_back(window, cx);
        cx.notify();
        true
    }

    pub(crate) fn rename(&mut self, place: impl Into<Place>, window: &mut Window, cx: &mut Context<Self>) {
        let place = place.into();
        let Some(owner) = crate::target_models(&place.target(), cx) else { return };
        let id = place.id();
        let ws = owner.workspace;
        let Some(name) = ws.read(cx).state.find(id).map(|c| c.name.clone()) else { return };
        self.renaming = Some(Renaming::start(id, &name, ws, self.models.home.clone(), |s: &mut Sidebar| &mut s.renaming, window, cx));
        cx.notify();
    }

    fn act(&mut self, action: RowAction, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(window, cx);
        let Some(owner) = crate::target_models(&place.target(), cx) else { return };
        if !owner.host.attachment_current() || (action.needs_link() && !connected(&owner, cx)) {
            return;
        }
        let id = place.id();
        match action {
            RowAction::ClearQuestion => owner.workspace.update(cx, |w, cx| w.clear_question(id, cx)),
            RowAction::Properties => crate::panels::properties_from_pane(owner, id, window, cx),
            RowAction::Rename => self.rename(place, window, cx),
            RowAction::Copy(id) => id.copy(&owner, place, cx),
            // The board is this window's, whichever target the chat is of.
            RowAction::Pane(n) => self.workspace().update(cx, |w, cx| w.send(n, place.clone(), cx)),
            RowAction::AddPane => self.workspace().update(cx, |w, cx| w.add_pane(place.clone(), cx)),
            RowAction::Delete => {
                let seam = owner.workspace.read(cx).seams.delete_chat.clone();
                match seam {
                    Some(seam) => seam(id.to_owned(), window, cx),
                    None => log::warn!("delete chat: the delete dialog is not in this build yet"),
                }
            }
        }
    }

    /// The menu's panes of the board on screen, each a button that sends the
    /// chat there, and "+", a pane more for it.
    fn panes_line(&self, menu_at: &RowMenu, offers: Offers, cx: &mut Context<Self>) -> Line {
        let state = &self.workspace().read(cx).state;
        let actions = (0..offers.panes).map(RowAction::Pane).chain((offers.panes < 4).then_some(RowAction::AddPane));
        let picks = actions.map(|action| {
            let (key, label) = action.item();
            let says = match action {
                RowAction::Pane(n) => {
                    let to = n + 1;
                    match (offers.pane, state.seat(n).is_some()) {
                        (Some(at), _) if at == n => format!("In pane {to} now"),
                        (Some(_), true) => format!("Swap with pane {to}"),
                        (Some(_), false) => format!("Move to pane {to}"),
                        (None, true) => format!("Put in pane {to}. The chat there leaves the board and runs on"),
                        (None, false) => format!("Put in pane {to}"),
                    }
                }
                _ => "Add a pane and put the chat there".to_owned(),
            };
            let (sidebar, chat) = (cx.entity().downgrade(), menu_at.chat.clone());
            Pick {
                id: format!("sidebar-menu-{key}"),
                label: label.into(),
                on: matches!(action, RowAction::Pane(n) if offers.pane == Some(n)),
                tip: self.tips.then(|| says.into()),
                focus: menu_at.keyboard.as_ref().and_then(|keys| keys.stop(action)),
                on_click: Rc::new(move |window, cx| {
                    let _ = sidebar.update(cx, |this, cx| this.act(action, &chat, window, cx));
                }),
            }
        });
        Line::Picks("Pane".into(), picks.collect())
    }

    fn menu(&self, p: &Palette, menu_at: &RowMenu, chat: &Chat, cx: &mut Context<Self>) -> AnyElement {
        let offers =
            self.offers(&menu_at.chat, cx).unwrap_or(Offers { online: false, has_session: false, asks: false, panes: 1, pane: None });
        let Offers { online, asks, .. } = offers;
        let item = |action: RowAction| {
            let enabled = action.enabled(offers);
            let (key, label) = action.item();
            let id = menu_at.chat.clone();
            let sidebar = cx.entity().downgrade();
            let item = MenuItem::new(
                format!("sidebar-menu-{key}"),
                label,
                Rc::new(move |window, cx| {
                    let _ = sidebar.update(cx, |this, cx| this.act(action, &id, window, cx));
                }),
            )
            .enabled(enabled)
            .hint((!online && action.needs_link()).then(|| OFFLINE.into()))
            .with_focus(menu_at.keyboard.as_ref().filter(|_| enabled).and_then(|keys| keys.stop(action)))
            .danger(matches!(action, RowAction::Delete));
            Line::Item(match action {
                RowAction::Copy(id) => id.decorate(item, chat, self.tips, true),
                _ => item,
            })
        };
        let mut lines = vec![
            item(RowAction::Properties),
            item(RowAction::Rename),
            item(RowAction::Copy(ChatId::Luna)),
            item(RowAction::Copy(ChatId::Session)),
            Line::Rule,
            self.panes_line(menu_at, offers, cx),
            Line::Rule,
            item(RowAction::Delete),
        ];
        if asks {
            lines.insert(0, item(RowAction::ClearQuestion));
        }
        let width = u(208.);
        div()
            .absolute()
            .top_0()
            .left_0()
            .child(
                deferred(
                    anchored().position(menu_at.at).snap_to_window_with_margin(u(4.)).child(
                        menu("sidebar-menu", p, width, lines)
                            .w(width)
                            .when(menu_at.keyboard.is_some(), |menu| menu.key_context(MENU_CONTEXT))
                            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                                this.close_menu(window, cx);
                            })),
                    ),
                )
                .with_priority(1),
            )
            .into_any_element()
    }

    fn row_action(&self, p: &Palette, action: RowAction, chat: &Place, selected: bool, cx: &mut Context<Self>) -> AnyElement {
        let (key, label) = action.item();
        let (glyph, danger) = match action {
            RowAction::Delete => (Glyph::Delete, true),
            _ => (Glyph::Rename, false),
        };
        let id = chat.to_owned();
        let selector = groups::key(&id.target(), format!("row-{key}-{}", id.id()));
        let enabled = !danger || crate::target_models(&id.target(), cx).is_some_and(|m| connected(&m, cx));
        let controls = &self.rows[chat];
        let focus = if danger { &controls.delete } else { &controls.rename };
        let fg = if selected { selected_text(p) } else { p.text };
        let hover = if selected { fg.opacity(0.2) } else { p.frame.opacity(0.22) };
        let red = rgb(gb::NEUTRAL_RED);
        apart(div(), &self.carry)
            .id(SharedString::from(format!("row-{key}")))
            .selector(move || selector.clone())
            .track_focus(focus)
            .focus_visible(|s| s.bg(hover).border_1().border_color(p.info))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(u(18.))
            .rounded(u(5.))
            .cursor_pointer()
            .text_color(fg)
            .hover(move |s| if danger { s.bg(red).text_color(rgb(gb::LIGHT0)) } else { s.bg(hover) })
            .when(!enabled, |d| d.opacity(0.45))
            .tip(self.tips, p, vec![if enabled { label } else { OFFLINE }.into()])
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.act(action, &id, window, cx);
            }))
            .child(icon(glyph))
            .into_any_element()
    }

    fn row(&self, p: &Palette, group: &Group, chat: &Chat, number: Option<usize>, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let ws = group.models.workspace.read(cx);
        let state = ws.boards(cx);
        let seat = ws.place(&chat.id, cx);
        let live = ws.live(&chat.id);
        let status = ws.shown_status(chat, cx);
        let active = state.home_chat() == Some(&seat);
        // A board of panes numbers them; a board of one, the list.
        let (shown_as, on_screen) = if state.layout() > 1 {
            (state.pane_of(&seat).map(|i| i + 1), state.pane_of(&seat).is_some())
        } else {
            (number.filter(|n| *n <= 9), state.seat(0) == Some(&seat))
        };
        let place = Place::new(&group.target, &chat.id);
        let id = place.clone();
        let focus = &self.rows[&id].row;
        let focused = window.last_input_was_keyboard() && focus.contains_focused(window, cx);
        let editing = self.renaming.as_ref().filter(|r| r.workspace == group.models.workspace && r.chat == chat.id);
        let has_menu = self.menu.as_ref().is_some_and(|m| m.chat == id);
        let actions = editing.is_none() && (active || focused || self.hovered_row.as_ref() == Some(&id) || has_menu);
        let name = match editing {
            Some(r) => div().selector(|| "rename-input".into()).flex_1().min_w_0().child(field(p, &r.input, true).h(u(18.))),
            None => div().flex_1().min_w_0().truncate().child(SharedString::from(chat.name.clone())),
        };
        let draft = live.row_draft_tag();
        let lines = chat_tip(chat, &live);
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let measure = {
            let bounds = bounds.clone();
            let scroll = self.scroll.clone();
            canvas(
                move |row, window, _| {
                    bounds.set(row);
                    if focused {
                        let view = scroll.bounds();
                        let delta =
                            if row.top() < view.top() { view.top() - row.top() } else { (view.bottom() - row.bottom()).min(px(0.)) };
                        if delta != px(0.) {
                            let offset = scroll.offset();
                            scroll.set_offset(point(offset.x, offset.y + delta));
                            window.request_animation_frame();
                        }
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0()
        };
        let ws_entity = group.models.workspace.clone();
        let row_id = key(&group.target, format!("row-{}", chat.id));
        list::row_for(p, active, focus)
            .when(has_menu && !active, |d| d.bg(p.raise).rounded(u(5.)))
            .id(SharedString::from(row_id.clone()))
            .selector(move || row_id.clone())
            .track_focus(focus)
            .gap(u(4.))
            .px(u(7.))
            .h(u(22.))
            .on_click({
                let id = id.clone();
                move |_, _, cx| ws_entity.update(cx, |w, cx| w.show_chat(id.id(), cx))
            })
            .on_key_down(cx.listener({
                let id = id.clone();
                let focus = focus.clone();
                move |this, ev: &KeyDownEvent, window, cx| {
                    if !focus.is_focused(window) {
                        return;
                    }
                    let mods = ev.keystroke.modifiers;
                    let key = ev.keystroke.key.as_str();
                    if (key == "menu" && mods == Modifiers::none())
                        || (key == "f10" && mods == (Modifiers { shift: true, ..Modifiers::none() }))
                    {
                        let row = bounds.get();
                        this.open_from_keyboard(&id, point(row.center().x, row.bottom()), focus.clone(), window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    let action = match key {
                        "f2" if mods == Modifiers::none() => RowAction::Rename,
                        "delete" if mods == Modifiers::none() => RowAction::Delete,
                        _ => return,
                    };
                    window.prevent_default();
                    cx.stop_propagation();
                    this.act(action, &id, window, cx);
                }
            }))
            .when(editing.is_none(), |row| {
                let (carry, chat) = (self.carry.clone(), place.clone());
                row.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                        let keyboard = window.focused(cx);
                        let state = &this.workspace().read(cx).state;
                        let (board, layout) = (state.board, state.layout());
                        carry.update(cx, |c, _| c.press(&chat, None, (board, layout), e.position, keyboard));
                    }),
                )
            })
            .when(self.carry.read(cx).carried() == Some(&place), |row| row.opacity(carry::TAKEN))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener({
                    let id = id.clone();
                    move |this, e: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_menu(&id, e.position, cx);
                    }
                }),
            )
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if *over {
                    this.hovered_row = Some(id.clone());
                } else if this.hovered_row.as_ref() == Some(&id) {
                    this.hovered_row = None;
                } else {
                    return;
                }
                cx.notify();
            }))
            .tip(self.tips, p, lines)
            .child(measure)
            .child(row_dot(p, status, active))
            .child(name)
            .children(live.question_tag(true).map(|tag| {
                let selector = key(&group.target, format!("sidebar-question-{}", chat.id));
                badge(p, Some(p.attention), tag).debug_selector(move || selector.clone())
            }))
            .children(draft.map(|tag| {
                let width = if live.prompt_hidden { 78. } else { 60. };
                badge(p, Some(p.attention), div().max_w(u(width)).truncate().child(tag))
            }))
            .children(shown_as.map(|n| badge(p, on_screen.then_some(p.info), n.to_string())))
            .when(actions, |row| {
                row.child(self.row_action(p, RowAction::Rename, &place, active, cx)).child(self.row_action(
                    p,
                    RowAction::Delete,
                    &place,
                    active,
                    cx,
                ))
            })
            .when(!actions && editing.is_none() && !chat.account.is_empty(), |row| {
                let label = key(&group.target, format!("sidebar-account-{}", chat.id));
                row.child(
                    div()
                        .debug_selector(move || label.clone())
                        .min_w_0()
                        .flex_shrink(1.)
                        .truncate()
                        .text_color(p.text_dim)
                        .child(SharedString::from(chat.account.clone())),
                )
            })
            .into_any_element()
    }

    fn section(&self, p: &Palette, folder: &Folder, chats: &[Chat], group: &Group, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let ws = group.models.workspace.clone();
        let paths = group.models.host.session_paths();
        let folder_id = folder.id.clone();
        let label = key(&group.target, format!("folder-{folder_id}"));
        let new_here = {
            let path = folder.path.clone();
            let id = format!("{label}-new");
            let owner = group.models.clone();
            let online = connected(&owner, cx);
            div()
                .id(SharedString::from(id.clone()))
                .selector(move || id)
                .flex_none()
                .when(!online, |d| d.opacity(0.45))
                .tip(self.tips, p, vec![if online { "New chat in this folder" } else { OFFLINE }.into()])
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    if connected(&owner, cx) {
                        crate::dialogs::new_chat_for(owner.clone(), Some(path.clone()), window, cx);
                    }
                })
                .child(face(p, "+"))
        };
        let head = div()
            .id(SharedString::from(label.clone()))
            .selector(move || label.clone())
            .flex()
            .flex_none()
            .items_center()
            .gap(u(6.))
            .mx(u(2.))
            .px(u(7.))
            .h(u(22.))
            .mt(u(4.))
            .text_color(p.text_dim)
            .on_click(move |_, _, cx| ws.update(cx, |w, cx| w.toggle_folder(&folder_id, cx)))
            .tip(self.tips, p, vec![paths.full_display(&folder.path).into_owned().into()])
            .child(div().w(u(10.)).flex_none().child(if folder.open { "▾" } else { "▸" }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(paths.is_guest(), |d| d.text_ellipsis_start())
                    .font_weight(FontWeight::BOLD)
                    .child(if paths.is_guest() { paths.display(&folder.path).into_owned() } else { paths.leaf(&folder.path).to_owned() }),
            )
            .child(div().flex_none().child(chats.len().to_string()))
            .child(new_here);
        let rows: Vec<AnyElement> = if folder.open {
            chats.iter().map(|c| self.row(p, group, c, group.numbers.get(&c.id).copied(), window, cx)).collect()
        } else {
            Vec::new()
        };
        div().flex().flex_col().flex_none().child(head).children(rows).into_any_element()
    }

    fn strip(&self, p: &Palette, groups: &[Group], cx: &App) -> impl IntoElement {
        let active = self.workspace().read(cx).state.home_chat();
        let mut rows = Vec::new();
        for group in groups {
            let ws = group.models.workspace.read(cx);
            for (_, chats) in &group.folders {
                if !rows.is_empty() {
                    rows.push(div().flex_none().w(u(12.)).h(u(2.)).my(u(2.)).rounded(u(1.)).bg(p.text_dim.opacity(0.4)).into_any_element());
                }
                for chat in chats {
                    let id = chat.id.clone();
                    let ws_entity = group.models.workspace.clone();
                    let selector = key(&group.target, format!("strip-{id}"));
                    let selected = active == Some(&Place::new(&group.target, &id));
                    let live = ws.live(&id);
                    let status = ws.shown_status(chat, cx);
                    let mut lines = chat_tip(chat, &live);
                    lines.insert(0, format!("{} · {}", group.name, crate::link_label(&group.models, cx)).into());
                    rows.push(
                        list::row(p, selected)
                            .id(SharedString::from(selector.clone()))
                            .selector(move || selector.clone())
                            .w(u(20.))
                            .h(u(20.))
                            .mx_0()
                            .px_0()
                            .justify_center()
                            .tip(self.tips, p, lines)
                            .on_click(move |_, _, cx| ws_entity.update(cx, |w, cx| w.show_chat(&id, cx)))
                            .child(row_dot(p, status, selected))
                            // Beside a dot that says the chat works.
                            .when(live.question.is_some() && status != crate::state::Status::Waiting, |row| {
                                let selector = key(&group.target, format!("strip-question-{}", chat.id));
                                let mark = dot(p, p.attention, 6.).debug_selector(move || selector.clone());
                                row.relative().child(div().absolute().top(u(1.)).right(u(1.)).child(mark))
                            })
                            .into_any_element(),
                    );
                }
            }
        }
        div().id("sidebar-strip").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().items_center().gap(u(3.)).children(rows)
    }

    fn progress(&mut self, pinned: bool, window: &Window, cx: &App) -> f32 {
        let now = Instant::now();
        if pinned {
            self.slide = Some(Slide { from: 1., open: true, start: now });
            return 1.;
        }
        let keyboard = window.last_input_was_keyboard() && self.focus.contains_focused(window, cx);
        let open = (self.over && self.tips) || keyboard || self.renaming.is_some() || self.menu.is_some();
        #[cfg(any(test, feature = "shots"))]
        let open = open || self.demo_open;
        if self.slide.as_ref().is_none_or(|s| s.open != open) {
            let from = self.slide.as_ref().map_or(0., |s| s.fraction(now));
            self.slide = Some(Slide { from, open, start: now });
        }
        let slide = self.slide.as_ref().expect("the strip has a slide");
        let to = if open { 1. } else { 0. };
        if motion::still(cx) || now.duration_since(slide.start) >= SLIDE || slide.from == to {
            return to;
        }
        window.request_animation_frame();
        slide.fraction(now)
    }

    fn update_tab_stops(&mut self, window: &Window, cx: &App) {
        let enabled = self.focus.contains_focused(window, cx);
        if self.tab_stops == enabled {
            return;
        }
        // F6 enters the sidebar. Its tab stops stay out of the window's
        // order while a panel, a dialog, or the board has the keyboard.
        self.tab_stops = enabled;
        self.pin = self.pin.clone().tab_stop(enabled);
        for row in self.rows.values_mut() {
            row.row = row.row.clone().tab_stop(enabled);
            row.rename = row.rename.clone().tab_stop(enabled);
            row.delete = row.delete.clone().tab_stop(enabled);
        }
    }
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _activity = crate::diagnostics::doing(crate::diagnostics::Activity::RenderSidebar);
        self.renders += 1;
        self.update_tab_stops(window, cx);
        self.tips = tips_on(window);
        if !self.tips {
            self.over = false;
            self.hovered_row = None;
        }
        let p = self.models.shell.read(cx).palette();
        let state = &self.workspace().read(cx).state;
        let board = state.board;
        let pinned = state.sidebar.pinned;
        let groups = Group::all(board, cx);
        let headings = groups.len() > 1;
        let mut visible = std::collections::HashSet::new();
        for group in &groups {
            if group.folded && headings {
                continue;
            }
            for chat in group.folders.iter().filter(|(f, _)| f.open).flat_map(|(_, chats)| chats) {
                let place = Place::new(&group.target, &chat.id);
                visible.insert(place.clone());
                self.rows.entry(place).or_insert_with(|| RowFocus {
                    row: cx.focus_handle().tab_stop(self.tab_stops),
                    rename: cx.focus_handle().tab_stop(self.tab_stops),
                    delete: cx.focus_handle().tab_stop(self.tab_stops),
                });
            }
        }
        self.rows.retain(|place, _| visible.contains(place));
        if self.menu.as_ref().is_some_and(|m| !visible.contains(&m.chat)) {
            self.menu = None;
        }
        let progress = self.progress(pinned, window, cx);
        let width = STRIP + (self.expanded_width() - STRIP) * progress;
        // The narrow rendering stays legible at the beginning and end of
        // the slide, before there is room for the full list and its buttons.
        let full = width >= 200.;
        let pin_tip = if pinned { "Unpin the sidebar" } else { "Pin the sidebar open" };
        let pin = Button::new("sidebar-pin", icon(Glyph::Pin))
            .on(pinned)
            .w(u(22.))
            .on_click({
                let ws = crate::workspace::preferences(self.workspace(), cx);
                move |_, cx| ws.update(cx, |w, cx| w.toggle_sidebar(cx))
            })
            .render(&p)
            .track_focus(&self.pin)
            .tip(self.tips, &p, vec![pin_tip.into()]);
        let ready = crate::focused_models(cx).is_some();
        let header = div().flex().flex_none().items_center().h(u(28.)).gap(u(4.)).pl(u(2.)).pr(u(2.)).child(pin).when(full, |d| {
            d.pr(u(4.)).child(
                div()
                    .id("new-chat")
                    .selector(|| "new-chat".into())
                    .flex_1()
                    .min_w_0()
                    .when(!ready, |d| d.opacity(0.45))
                    .tip(self.tips, &p, vec![if ready { "New chat" } else { OFFLINE }.into()])
                    .on_click({
                        let ws = self.workspace().clone();
                        move |_, window, cx| {
                            if crate::focused_models(cx).is_none() {
                                return;
                            }
                            let seam = ws.read(cx).seams.new_chat.clone();
                            match seam {
                                Some(seam) => seam(window, cx),
                                None => log::warn!("new chat: the new-chat dialog is not in this build yet"),
                            }
                        }
                    })
                    .child(Button::new("", "+ New chat").face(&p)),
            )
        });
        let body = if full {
            let mut sections = Vec::new();
            let mut chats = 0;
            let mut helpers = 0;
            for group in &groups {
                chats += group.folders.iter().map(|(_, chats)| chats.len()).sum::<usize>();
                helpers += group.models.workspace.read(cx).sidebar_helper_count(board, cx);
                if headings {
                    sections.push(self.group_header(&p, group, cx));
                    if group.folded {
                        continue;
                    }
                }
                let workspace = &group.models.workspace;
                if workspace.read(cx).read_failed() && matches!(group.target, Target::Docker(_)) {
                    let ws = workspace.clone();
                    let retry = key(&group.target, "group-retry".into());
                    sections.push(
                        div()
                            .px(u(6.))
                            .py(u(4.))
                            .flex()
                            .items_center()
                            .gap(u(4.))
                            .child(div().min_w_0().flex_1().child("Could not read chats."))
                            .child(
                                Button::new(retry, "Retry")
                                    .small()
                                    .enabled(!ws.read(cx).frozen())
                                    .on_click(move |_, cx| ws.update(cx, |w, cx| w.retry("read", cx)))
                                    .render(&p),
                            )
                            .into_any_element(),
                    );
                } else if group.folders.is_empty() {
                    sections.push(
                        div()
                            .p(u(8.))
                            .text_color(p.text_dim)
                            .child(format!("No chats on board {} yet.", board_label(board)))
                            .into_any_element(),
                    );
                }
                for (folder, chats) in &group.folders {
                    sections.push(self.section(&p, folder, chats, group, window, cx));
                }
            }
            let mut summary = format!("{chats} {}", if chats == 1 { "chat" } else { "chats" });
            if helpers > 0 {
                summary.push_str(&format!(" · {helpers} {}", if helpers == 1 { "helper" } else { "helpers" }));
            }
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    crate::kit::scroll("chat-list", &p, div().flex_1().min_h_0().flex().flex_col().children(sections))
                        .tracked(&self.scroll)
                        .gutter_on_overflow(),
                )
                .when(chats > 0, |d| {
                    d.child(div().flex_none().px(u(10.)).py(u(6.)).text_right().text_color(p.text_dim).truncate().child(summary))
                })
                .into_any_element()
        } else {
            div().w(u(STRIP)).flex_1().min_h_0().flex().flex_col().child(self.strip(&p, &groups, cx)).into_any_element()
        };

        // This topmost nonblocking hitbox sees the scrollbar too. It leaves
        // the controls below it to take clicks and wheel events.
        let hover = div()
            .id("sidebar-hover")
            .absolute()
            .inset_0()
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                this.over = *over;
                if !over {
                    this.hovered_row = None;
                }
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, _, window, cx| {
                if !this.over && tips_on(window) {
                    this.over = true;
                    cx.notify();
                }
            }));
        let shadow = if pinned { 0. } else { progress };
        let frame = div()
            .id("sidebar")
            .selector(|| "sidebar-frame".into())
            .absolute()
            .top(u(INSET))
            .bottom(u(4.))
            .left(u(INSET))
            .w(u(width))
            .occlude()
            .bg(p.board)
            .text_size(u(13.))
            .rounded(u(R_CARD))
            .shadow(source_list_shadow(&p, shadow))
            .child(div().size_full().flex().flex_col().overflow_hidden().rounded(u(R_CARD)).child(header).child(body))
            .child(hover);
        let row_menu = self.menu.as_ref().and_then(|m| {
            let owner = crate::target_models(&m.chat.target(), cx)?;
            let chat = owner.workspace.read(cx).state.find(m.chat.id())?.clone();
            Some(self.menu(&p, m, &chat, cx))
        });
        div()
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .tab_group()
            .on_key_down(cx.listener(Self::navigate))
            .child(frame)
            .children(row_menu)
    }
}

enum Glyph {
    Pin,
    Rename,
    Delete,
}

fn icon(glyph: Glyph) -> Div {
    let size = if matches!(glyph, Glyph::Pin) { 12. } else { 15. };
    div().size(u(size)).child(
        canvas(
            |_, _, _| {},
            move |b, _, window, _| {
                let mut path = match glyph {
                    Glyph::Pin => PathBuilder::fill(),
                    _ => PathBuilder::stroke(u(1.2)),
                };
                let at = |(x, y)| point(b.center().x + u((x - 6.) * size / 12.), b.center().y + u((y - 6.) * size / 12.));
                let mut trace = |points: &[(f32, f32)]| {
                    if let Some((&first, rest)) = points.split_first() {
                        path.move_to(at(first));
                        for &next in rest {
                            path.line_to(at(next));
                        }
                    }
                };
                match glyph {
                    Glyph::Pin => {
                        trace(&[
                            (4., 1.),
                            (8., 1.),
                            (8., 2.2),
                            (7., 3.3),
                            (7., 5.5),
                            (9., 7.),
                            (9., 8.),
                            (6.5, 8.),
                            (6.5, 11.),
                            (5.5, 11.),
                            (5.5, 8.),
                            (3., 8.),
                            (3., 7.),
                            (5., 5.5),
                            (5., 3.3),
                            (4., 2.2),
                        ]);
                        path.close();
                    }
                    Glyph::Rename => {
                        trace(&[(2., 10.), (2.6, 7.6), (8.2, 2.), (10., 3.8), (4.4, 9.4)]);
                        path.close();
                        path.move_to(at((7., 3.2)));
                        path.line_to(at((8.8, 5.)));
                    }
                    Glyph::Delete => {
                        trace(&[(2., 3.5), (10., 3.5)]);
                        trace(&[(4.7, 3.5), (4.7, 1.9), (7.3, 1.9), (7.3, 3.5)]);
                        trace(&[(3.1, 3.5), (3.8, 10.1), (8.2, 10.1), (8.9, 3.5)]);
                        trace(&[(5., 5.3), (5.3, 8.5)]);
                        trace(&[(7., 5.3), (6.7, 8.5)]);
                    }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, window.text_style().color);
                }
            },
        )
        .size_full(),
    )
}
#[cfg(test)]
mod tests {
    use gpui::SharedString;
    #[test]
    fn reversing_a_sidebar_slide_starts_at_its_current_width() {
        use super::{SLIDE, Slide};
        use std::time::Instant;

        let start = Instant::now();
        let opening = Slide { from: 0., open: true, start };
        let turn = start + SLIDE / 2;
        let fraction = opening.fraction(turn);
        assert!(fraction > 0.5 && fraction < 1.);
        let closing = Slide { from: fraction, open: false, start: turn };
        assert_eq!(closing.fraction(turn), fraction);
        assert_eq!(closing.fraction(turn + SLIDE), 0.);
    }

    #[test]
    fn a_chats_tooltip_shows_its_name_account_and_draft() {
        use crate::workspace::Live;
        let state = crate::demo::chats_state(1, true);
        let chat = state.find("c-parser").expect("the fixture's chat");
        let title = format!("{} · {}", chat.name, chat.account);
        let live = Live { draft: true, ..Default::default() };
        assert_eq!(super::chat_tip(chat, &live), [SharedString::from(title), "draft".into()]);
        let hidden = Live { held: 2, prompt_hidden: true, ..Default::default() };
        let tip = super::chat_tip(chat, &hidden);
        assert_eq!(tip[1].as_ref(), "2 held · prompt not visible");
        assert!(tip[2].contains("press Esc"));
    }
}

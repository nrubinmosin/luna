//! The dialog as it is drawn (docs/design/screens-clarity): the sentence that
//! says what the chat will be, what is in the way of it, the place, the
//! folders and the accounts side by side, and a card with a line for each
//! setting, where its value comes from at the end of it.

use super::super::choice::{
    self, CLAUDE_MODES, CODEX_APPROVALS, CODEX_EFFORTS, CODEX_REVIEWERS, CODEX_SANDBOXES, FULL_ACCESS, READ_ONLY, Values,
};
use super::super::create::FolderTrust;
use super::say::{self, Facts, Level, Model, Modes, Sandbox};
use super::{Account, FolderRow, NewChat, Stage};
use crate::dto::{ClaudeTrust, CodexOwnSandbox};
use crate::kit::{self as ui, Button, Dropdown, Gel, Line, MenuItem, Segment, Segmented, Tipped, Tone};
use crate::panels::{self, Panel};
use crate::scale::u;
use crate::selector::Selector;
use crate::term::paste::Provider;
use crate::theme::Palette;
use crate::workspace::provider_label;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, Context, Div, FontWeight, HighlightStyle, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    Stateful, StatefulInteractiveElement, Styled, StyledText, Window, anchored, canvas, deferred, div, px,
};
use std::ops::Range;

/// Narrower than this, a setting's source goes under its control, and the
/// lists keep a height of their own, since the page scrolls anyway.
const COMPACT_BELOW: f32 = 800.;
/// The places a row of segments has room for; more are a list to open.
const PLACES_IN_A_ROW: usize = 4;

/// The parts of the page (`NewChat::spot`).
pub(super) const PLACE: &str = "newchat-at-place";
pub(super) const FOLDER: &str = "newchat-at-folder";
const ACCOUNT: &str = "newchat-at-account";
const MODEL: &str = "newchat-at-model";
const EFFORT: &str = "newchat-at-effort";
const PERM: &str = "newchat-at-perm";
const SANDBOX: &str = "newchat-at-sandbox";
const APPROVAL: &str = "newchat-at-approval";
const REVIEWER: &str = "newchat-at-reviewer";
const WORKTREE: &str = "newchat-at-worktree";
const TOOLS: &str = "newchat-at-tools";

/// The part a setting's or the places' control stands in.
pub(in crate::dialogs) fn spot_of(field: &str) -> &'static str {
    match field {
        "target" => PLACE,
        "model" => MODEL,
        "effort" => EFFORT,
        "perm" => PERM,
        "approval" => APPROVAL,
        "reviewer" => REVIEWER,
        _ => SANDBOX,
    }
}

/// What a setting's value is said to mean.
fn meaning(values: Values, value: &str) -> &'static str {
    values.iter().find(|(v, _)| *v == value).map_or("", |(_, says)| says)
}

/// A name of a person's, short enough for a control.
pub(super) fn short(name: &str, most: usize) -> String {
    if name.chars().count() <= most { name.to_owned() } else { name.chars().take(most - 1).chain(['…']).collect() }
}

impl Render for NewChat {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.models.shell.read(cx).palette();
        let tips = ui::tips_on(window);
        let compact = crate::scale::width(window) < COMPACT_BELOW;
        let ready = self.stage == Stage::Ready && self.connected(cx);
        let none_yet = ready && self.models.workspace.read(cx).accounts().is_some_and(<[_]>::is_empty);
        if ready {
            self.scroll_to_folder(cx);
        }
        let mut body = div().flex().flex_col().min_h_0().gap(u(8.)).pt(u(10.)).pb(u(6.)).pl(u(12.));
        let unread = self.settings_unread.as_ref().filter(|_| ready);
        let full = ready && !none_yet && unread.is_none();
        if full {
            body = body
                .flex_1()
                .child(self.sentence(&p, cx))
                .children(self.alerts(&p, tips, cx))
                .children(self.places(&p, tips, cx))
                .child(self.lists(&p, tips, compact, window, cx))
                .child(self.settings_card(&p, tips, compact, cx));
        } else {
            body = body.children(self.places(&p, tips, cx));
            body = if let Some(said) = unread {
                let opens = crate::banner::settings_opens(&self.models, cx);
                let open =
                    opens.then(|| self.way(&p, cx, "newchat-settings-open", "Open the file", |v, _, cx| v.models.open_unread_settings(cx)));
                body.child(self.alert(&p, Tone::Trouble, "newchat-settings-unread", said.clone(), open.into_iter().collect()))
            } else if none_yet {
                body.child(self.no_accounts(&p, cx))
            } else {
                body.children(self.waiting(&p, cx))
            };
        }
        let scroll = ui::scroll("newchat-scroll", &p, body).tracked(&self.body_scroll);
        let close = self.act(cx, |v, window, cx| {
            if !v.creating {
                v.close(window, cx);
            }
        });
        let foot = self.foot(&p, full, cx);
        let frame = ui::frame_with_close_focus(
            &p,
            "newchat",
            "New chat",
            u(900.),
            close,
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                // A turn of the wheel takes an open list's control from under it.
                .on_scroll(cx.listener(|v, _, _, cx| {
                    if v.menu.take().is_some() {
                        cx.notify();
                    }
                }))
                .child(scroll)
                .child(ui::fade(&p))
                .child(foot),
            &self.keys.control("newchat-close", cx),
        );
        frame.relative().when(full, |d| d.h_full()).children(self.browser_over(&p, cx))
    }
}

impl NewChat {
    // ------------------------------------------------------------ the page

    /// What the chat will be, in words, and which of them stand out. None
    /// with no account chosen.
    pub(in crate::dialogs) fn said(&self, cx: &App) -> Option<(String, Vec<Range<usize>>)> {
        let cli = self.provider();
        let account = self.account.as_ref()?;
        let paths = self.models.host.session_paths();
        let folder = (!self.folder.is_empty()).then(|| paths.full_display(&super::split(paths, &self.folder).0).into_owned());
        let place = paths.is_guest().then(|| crate::target_name(self.origin.target(), cx)).flatten();
        let unread = self.unread_file().is_some();
        let set = |field: &str| self.in_force(field);
        let word = |field: &str| set(field).map(|s| s.value);
        let (effort, perm) = (word("effort"), word("perm"));
        let (sandbox, approval, reviewer) = (set("sandbox"), word("approval"), word("reviewer"));
        let runs = self.settings_ready().then(|| {
            let model = match set("model") {
                Some(_) if self.unlisted() => Model::Asks(self.model_name()),
                Some(_) => Model::Runs(self.model_name()),
                None => Model::Unsaid,
            };
            let modes = match cli {
                Provider::Claude => Modes::Claude { mode: perm.as_deref(), allows: unread || self.claude.said.allow_rules != Some(false) },
                Provider::Codex => Modes::Codex {
                    sandbox: sandbox
                        .as_ref()
                        .map(|set| Sandbox::of(set, self.codex.picked.network, self.codex.said.workspace_write.filter(|_| !unread))),
                    approval: approval.as_deref(),
                    reviewer: reviewer.as_deref(),
                    allows: unread || self.codex.said.allow_rules != Some(false),
                    trust_open: self.codex.said.trust_open,
                    blocked: self.sandbox_blocked(),
                },
            };
            (model, effort.as_deref(), modes)
        });
        let account = Self::full_name(account);
        let facts = Facts { account: &account, folder: folder.as_deref(), place, worktree: self.worktree_on(), runs, unread, cli };
        Some(say::sentence(&facts).text())
    }

    fn sentence(&self, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let Some((text, bold)) = self.said(cx) else {
            return ui::note(p, "Choose an account for the chat.").text_size(u(15.)).into_any_element();
        };
        let strong = HighlightStyle { font_weight: Some(FontWeight::BOLD), color: Some(p.text), ..HighlightStyle::default() };
        div()
            .id("newchat-say")
            .selector(|| "newchat-say".into())
            .flex_none()
            // Said in full once the settings and the folder are read: until
            // then it keeps its height, and the lists under it their place.
            .when_some(self.said_height.get().filter(|_| self.reads()), |d, height| d.min_h(height))
            .relative()
            .child(
                canvas(
                    {
                        let height = self.said_height.clone();
                        move |bounds, _, _| height.set(Some(bounds.size.height))
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .text_size(u(15.))
            .line_height(u(22.))
            .text_color(p.text_dim)
            .child(StyledText::new(text).with_highlights(bold.into_iter().map(|range| (range, strong))))
            .into_any_element()
    }

    /// A line in the way of the chat, with what can be done about it.
    fn alert(&self, p: &Palette, tone: Tone, id: &'static str, text: impl Into<SharedString>, ways: Vec<Stateful<Div>>) -> Stateful<Div> {
        let words = div().flex_1().min_w(u(200.)).child(text.into());
        let line = div().flex().flex_wrap().items_center().gap(u(8.)).child(words).children(ways);
        ui::alert_content(p, tone, line).flex_none().id(id).selector(move || id.into())
    }

    /// A small button in such a line.
    fn way(
        &self,
        p: &Palette,
        cx: &Context<Self>,
        id: &'static str,
        label: impl Into<SharedString>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        self.stop(id, Button::new(id, label.into()).small().on_click_rc(self.act(cx, f)).render(p), cx)
    }

    fn alerts(&self, p: &Palette, tips: bool, cx: &Context<Self>) -> Vec<AnyElement> {
        let paths = self.models.host.session_paths();
        let tip_path =
            |line: Stateful<Div>, text: &str| line.tip(tips && paths.is_guest(), p, vec![paths.full_display(text).into_owned().into()]);
        let mut out = Vec::new();
        if let Some(e) = &self.error {
            let line =
                self.alert(p, Tone::Trouble, "newchat-error", format!("The chat was not made: {}", paths.display_message(e)), vec![]);
            out.push(tip_path(line, e));
        }
        if let Some(wait) = &self.list_wait {
            out.push(self.alert(p, Tone::Working, "newchat-loading", wait.clone(), vec![]));
        }
        if let Some(why) = self.check().and_then(|c| c.refusal.as_ref()) {
            let empty = self.folder_rows(cx).iter().any(|row| row.chats == 0 && paths.same(&row.path, &self.folder));
            let forget = empty.then(|| {
                self.way(p, cx, "newchat-forget", "Forget it", |v, window, cx| {
                    let folder = v.folder.clone();
                    v.forget(&folder, cx);
                    v.back_to(FOLDER, window, cx);
                })
            });
            let line =
                self.alert(p, Tone::Trouble, "newchat-refusal", paths.display_message(why).into_owned(), forget.into_iter().collect());
            out.push(tip_path(line, why));
        }
        let Some(account) = &self.account else { return out.into_iter().map(IntoElement::into_any_element).collect() };
        let (name, cli) = (Self::full_name(account), provider_label(account.provider));
        let status = self.models.status.read(cx);
        if status.signed_out(account.provider, &account.name) {
            let sign_in = self.way(p, cx, "newchat-signin", "Sign in", |v, window, cx| v.leave_for(Panel::Accounts, window, cx));
            let text = format!("{name} is not signed in. The chat would open on {cli}'s own sign-in.");
            out.push(self.alert(p, Tone::Attention, "newchat-signed-out", text, vec![sign_in]));
        } else if let Some(spent) = status
            .accounts()
            .iter()
            .find(|u| u.provider == account.provider && u.name == account.name)
            .and_then(|u| say::spent(u, status.clock_ms()))
        {
            out.push(self.alert(p, Tone::Attention, "newchat-spent", format!("{name} {spent}"), vec![]));
        }
        if self.trust_needed() {
            let ways = vec![
                self.way(p, cx, "newchat-trust-it", "Trust it", |v, window, cx| {
                    v.tick_trust(cx);
                    v.back_to(FOLDER, window, cx);
                }),
                self.way(p, cx, "newchat-no-worktree", "No worktree", |v, window, cx| {
                    v.worktree = false;
                    v.back_to(WORKTREE, window, cx);
                    cx.notify();
                }),
            ];
            let folder = short(&paths.full_display(&super::split(paths, &self.folder).0), 40);
            let how = if self.folder_trust().is_some_and(FolderTrust::unknown) {
                format!("Luna cannot tell whether {name} trusts {folder}.")
            } else {
                format!("{name} does not trust {folder} yet.")
            };
            let text = format!("{how} A worktree needs that first: {cli} cannot ask in one it makes.");
            out.push(self.alert(p, Tone::Attention, "newchat-needs-trust", text, ways));
        }
        if let Some(file) = self.unread_file() {
            let file = paths.display_message(file).into_owned();
            let text = format!("Luna cannot read {file}, so what it sets is not shown. {cli} goes by it for all you do not pick here.");
            out.push(self.alert(p, Tone::Trouble, "newchat-unread", text, vec![]));
        }
        if self.unlisted() {
            let model = self.shown_for("model").unwrap_or_default();
            let text = format!("{model} is not in {cli}'s list for {name}. {cli} may refuse it or run another in its place.");
            out.push(self.alert(p, Tone::Attention, "newchat-model-unlisted", text, vec![]));
        }
        if self.sandbox_blocked() {
            let place = crate::target_name(self.origin.target(), cx).unwrap_or("this environment").to_owned();
            let ways = vec![self.way(p, cx, "newchat-no-sandbox", "Use no sandbox", |v, window, cx| {
                v.pick("sandbox", Some(FULL_ACCESS), cx);
                v.back_to(SANDBOX, window, cx);
            })];
            let text = format!("Docker blocks Codex's sandbox in {place}. Only {FULL_ACCESS} can run there.");
            out.push(self.alert(p, Tone::Attention, "newchat-sandbox-blocked", text, ways));
        }
        out.into_iter().map(IntoElement::into_any_element).collect()
    }

    /// The folders and the accounts, each with a line under its list about the
    /// one chosen. They take the height left, not that of their rows, which
    /// scroll inside them. While another folder or account is read the rows
    /// under them may be shorter for a moment: the lists do not grow into
    /// that, which would cut off how far they are scrolled.
    fn lists(&self, p: &Palette, tips: bool, compact: bool, window: &Window, cx: &Context<Self>) -> Div {
        let reads = self.reads();
        let height = self.lists_height.clone();
        let measure = canvas(
            move |bounds, _, _| {
                if !reads {
                    height.set(Some(bounds.size.height));
                }
            },
            |_, _, _, _| {},
        );
        div()
            .relative()
            .flex()
            .when_some(self.lists_height.get().filter(|_| reads && !compact), |d, height| d.max_h(height))
            .child(measure.absolute().inset_0())
            .gap(u(if compact { 8. } else { 12. }))
            .map(|d| if compact { d.flex_none().h(u(162.)) } else { d.flex_grow(1.).flex_shrink_0().flex_basis(px(0.)).min_h(u(176.)) })
            .child(self.spot(FOLDER, self.folders(p, tips, compact, window, cx), cx))
            .child(self.spot(ACCOUNT, self.accounts_list(p, tips, compact, window, cx), cx))
    }

    fn list_head(&self, p: &Palette, title: &'static str, button: Stateful<Div>) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(u(26.))
            .px(u(2.))
            .text_color(p.text)
            .child(div().font_weight(FontWeight::BOLD).child(title))
            .child(button)
    }

    fn list_well(p: &Palette) -> Div {
        div().flex().flex_col().flex_1().min_h_0().py(u(3.)).rounded(u(ui::R_WELL)).bg(p.well).shadow(ui::sunk(p))
    }

    fn folders(&self, p: &Palette, tips: bool, compact: bool, window: &Window, cx: &Context<Self>) -> Div {
        let paths = self.models.host.session_paths();
        let rows = self.folder_rows(cx);
        let chosen = rows.iter().position(|row| paths.same(&row.path, &self.folder));
        let stop = self.keys.stop_row("newchat-folder", rows.len(), chosen, window);
        let mut list = Self::list_well(p);
        if rows.is_empty() {
            list = list.child(ui::note(p, "No folders yet. Browse to one to work in.").px(u(12.)).py(u(4.)));
        }
        for (i, row) in rows.into_iter().enumerate() {
            list = list.child(self.folder_row(p, tips, i, row, chosen == Some(i), stop == i, compact, cx));
        }
        let browse = Button::new("newchat-browse", "Browse…").small().on_click_rc(self.act(cx, Self::pick_folder)).render(p);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(self.list_head(p, "Folder", self.stop("newchat-browse", browse, cx)))
            .child(ui::scroll("newchat-folders", p, list).tracked(&self.folder_scroll))
            .child(self.trust_line(p, tips, compact, cx))
    }

    #[allow(clippy::too_many_arguments)]
    fn folder_row(
        &self,
        p: &Palette,
        tips: bool,
        i: usize,
        row: FolderRow,
        on: bool,
        stop: bool,
        compact: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let FolderRow { name, place, path, chats } = row;
        let paths = self.models.host.session_paths();
        let id = format!("newchat-folder-{i}");
        let (sel, x_id) = (id.clone(), format!("{id}-x"));
        let focus = self.keys.control(&id, cx).tab_stop(stop);
        let (pick, gone) = (path.clone(), path.clone());
        let x = (chats == 0).then(|| {
            let (sel, focus) = (x_id.clone(), self.keys.control(&x_id, cx).tab_stop(stop));
            let forget = self.act(cx, move |v, window, cx| {
                v.forget(&gone, cx);
                v.back_to(FOLDER, window, cx);
            });
            use crate::kit::Ringed;
            div()
                .id(SharedString::from(x_id))
                .selector(move || sel.clone())
                .relative()
                .flex_none()
                .px(u(4.))
                .ring_inside(p, ui::R)
                .track_focus(&focus)
                .tip(tips, p, vec![format!("Take {name} off this list. The folder stays.").into()])
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    forget(window, cx);
                })
                .child("✕")
        });
        let choose = self.act(cx, move |v, _, cx| {
            v.folder_picked = true;
            v.choose_folder(&pick, cx);
            v.show_folder = 0;
        });
        ui::list::row_for(p, on, &focus)
            .id(SharedString::from(id))
            .selector(move || sel.clone())
            .track_focus(&focus)
            .tip(tips, p, vec![paths.full_display(&path).into_owned().into()])
            .on_click(move |_, window, cx| choose(window, cx))
            .child(div().relative().flex_shrink(1.).min_w(u(40.)).truncate().font_weight(FontWeight::BOLD).child(name))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .flex_shrink(4.)
                    .min_w_0()
                    .truncate()
                    .text_ellipsis_start()
                    .font_weight(FontWeight::NORMAL)
                    .when(!on, |d| d.text_color(p.text_dim))
                    .child(place),
            )
            .children((chats > 0 && !compact).then(|| {
                let words = if chats == 1 { "1 chat".to_owned() } else { format!("{chats} chats") };
                div().relative().flex_none().font_weight(FontWeight::NORMAL).when(!on, |d| d.text_color(p.text_dim)).child(words)
            }))
            .children(x)
    }

    /// Under the folders: whether the account trusts the one chosen, or the
    /// box that says so for it.
    fn trust_line(&self, p: &Palette, tips: bool, compact: bool, cx: &Context<Self>) -> Div {
        let line =
            div().flex().flex_none().items_center().gap(u(8.)).min_h(u(24.)).px(u(4.)).pt(u(3.)).whitespace_nowrap().overflow_hidden();
        let (Some(account), false, Some(trusted)) = (&self.account, self.folder.is_empty(), self.trusted()) else { return line };
        let paths = self.models.host.session_paths();
        let name = Self::full_name(account);
        let codex = account.provider == Provider::Codex;
        if self.trust_unread {
            return line.child(ui::note(p, "Luna could not tell whether this folder is trusted.").truncate());
        }
        if trusted {
            if let Some(FolderTrust::Claude(ClaudeTrust::Through(above))) = self.folder_trust() {
                let above = &paths.native(above);
                let note = ui::note(p, format!("{name} trusts this folder through {}.", paths.display(above)));
                let note = note.flex_1().min_w_0().truncate().selector(|| "newchat-trust-through".into());
                return line.child(note.id("newchat-trust-through").tip(tips, p, vec![paths.full_display(above).into_owned().into()]));
            }
            let who = if codex { "Codex".to_owned() } else { name };
            return line.child(ui::note(p, format!("{who} trusts this folder.")).truncate());
        }
        if codex && self.trust_project().is_none() {
            return line.child(ui::note(p, "Codex asks in the chat whether to trust this folder.").truncate());
        }
        let (label, kept) = if codex {
            (
                "Trust it for this chat".to_owned(),
                "Luna remembers this choice until the chat is deleted. Leave it unticked to decide in Codex.",
            )
        } else {
            (
                format!("Trust it on {}", short(&name, 28)),
                "Claude Code remembers this choice for the account. Leave it unticked to decide in the chat.",
            )
        };
        let tick = ui::check("newchat-trust", p, label, self.trust_it(), true, self.act(cx, |v, _, cx| v.tick_trust(cx)));
        let line = line.child(self.stop("newchat-trust", tick, cx).tip(tips, p, vec![kept.into()]));
        // Codex trusts a whole project, which may be above the folder.
        match self.trust_project().filter(|project| !paths.same(&project.key, &self.folder)) {
            Some(project) => line.child(
                ui::note(p, format!("Project folder: {}", paths.display(&project.key)))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .id("newchat-trust-project")
                    .tip(tips, p, vec![paths.full_display(&project.key).into_owned().into()]),
            ),
            None => {
                let unknown = self.folder_trust().is_some_and(FolderTrust::unknown);
                let otherwise = if unknown { "it may be trusted already" } else { "otherwise it asks in the chat" };
                line.children((!compact).then(|| ui::note(p, otherwise).truncate()))
            }
        }
    }

    fn accounts_list(&self, p: &Palette, tips: bool, compact: bool, window: &Window, cx: &Context<Self>) -> Div {
        let accounts = self.models.workspace.read(cx).accounts();
        let status = self.models.status.read(cx);
        let now = status.clock_ms();
        let usage = |a: &Account| status.accounts().iter().find(|u| u.provider == a.provider && u.name == a.name);
        let mut list = Self::list_well(p);
        if accounts.is_none() {
            list = list.child(ui::note(p, "Reading the accounts…").px(u(12.)).py(u(4.)));
        }
        let accounts = accounts.unwrap_or_default();
        let chosen = accounts.iter().position(|a| self.account.as_ref() == Some(a));
        let stop = self.keys.stop_row("newchat-account", accounts.len(), chosen, window);
        for (i, a) in accounts.iter().enumerate() {
            let on = chosen == Some(i);
            let id = format!("newchat-account-{i}");
            let sel = id.clone();
            let focus = self.keys.control(&id, cx).tab_stop(stop == i);
            let gel = if a.provider == Provider::Claude { Gel::claude(p) } else { Gel::codex(p) };
            let (level, words) = say::used(usage(a), now, compact);
            let whole = Some(say::used(usage(a), now, false).1).filter(|whole| compact && !whole.is_empty());
            let dot = match level {
                Level::Quiet => None,
                Level::Near => Some(p.attention),
                Level::Out => Some(p.error),
            };
            let words = div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(u(5.))
                .font_weight(FontWeight::NORMAL)
                .when(!on && dot.is_none(), |d| d.text_color(p.text_dim))
                .children(dot.map(|fill| if on { ui::dot_on_gel(fill, 8.) } else { ui::dot(p, fill, 8.) }))
                .child(words);
            let pick = {
                let a = a.clone();
                self.act(cx, move |v, _, cx| v.choose_account(a.clone(), cx))
            };
            list = list.child(
                ui::list::row_for(p, on, &focus)
                    .id(SharedString::from(id))
                    .selector(move || sel.clone())
                    .track_focus(&focus)
                    .tip(
                        tips,
                        p,
                        [
                            Some(format!("{} · {}", provider_label(a.provider), a.name)),
                            whole,
                            usage(a).and_then(|u| u.refusal()).map(|r| r.0),
                        ]
                        .into_iter()
                        .flatten()
                        .map(Into::into)
                        .collect(),
                    )
                    .on_click(move |_, window, cx| pick(window, cx))
                    .child(ui::capsule_gel(gel, false, provider_label(a.provider)).relative().flex_none().w(u(90.)).justify_center())
                    .child(div().relative().flex_1().min_w(u(40.)).truncate().font_weight(FontWeight::BOLD).child(a.name.clone()))
                    .child(words),
            );
        }
        let add = Button::new("newchat-add-account", "Add account…")
            .small()
            .on_click_rc(self.act(cx, |v, window, cx| v.leave_for(Panel::Accounts, window, cx)))
            .render(p);
        // A refusal says more than when an old figure starts over, and is said
        // short: its whole sentence does not fit under the list.
        let chosen = self.account.as_ref().and_then(usage);
        let under = chosen
            .and_then(|u| match u.refusal() {
                Some((full, short)) => Some((short, full)),
                None => say::starts_over(u, now).map(|(full, short)| (if compact { short } else { full.clone() }, full)),
            })
            .map(|(shown, full)| ui::note(p, shown).truncate().id("newchat-limit").tip(tips, p, vec![full.into()]));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(self.list_head(p, "Account", self.stop("newchat-add-account", add, cx)))
            .child(ui::scroll("newchat-accounts", p, list).tracked(&self.account_scroll))
            .child(div().flex().flex_none().items_center().min_h(u(24.)).px(u(4.)).pt(u(3.)).children(under))
    }

    // -------------------------------------------------------- the settings

    fn settings_card(&self, p: &Palette, tips: bool, compact: bool, cx: &Context<Self>) -> Div {
        let mut rows = vec![self.model_row(p, tips, compact, cx), self.effort_row(p, tips, compact, cx)];
        match self.provider() {
            Provider::Claude => {
                rows.push(self.mode_row(p, tips, compact, cx, "perm", "Permissions", CLAUDE_MODES, None));
            }
            Provider::Codex => {
                rows.push(self.mode_row(p, tips, compact, cx, "sandbox", "Sandbox", CODEX_SANDBOXES, self.sandbox_more(p, cx)));
                rows.push(self.mode_row(p, tips, compact, cx, "approval", "Asking", CODEX_APPROVALS, None));
                rows.push(self.mode_row(p, tips, compact, cx, "reviewer", "Who answers", CODEX_REVIEWERS, None));
            }
        }
        rows.push(self.worktree_row(p, compact, cx));
        rows.push(self.tools_row(p, compact, cx));
        let mut card = ui::card(p).gap_0().px(u(2.)).py(u(2.));
        for (i, row) in rows.into_iter().enumerate() {
            card = card.children((i > 0).then(|| ui::fade(p))).child(row);
        }
        card
    }

    /// One setting: what it is, its control, and at the end where its value
    /// comes from or the way back from one picked here.
    fn row(&self, spot: &'static str, compact: bool, label: &'static str, control: Div, source: AnyElement, cx: &Context<Self>) -> Div {
        let label = div().flex_none().w(u(if compact { 92. } else { 104. })).font_weight(FontWeight::BOLD).child(label);
        let control = control.flex().flex_1().min_w_0().flex_wrap().items_center().gap_x(u(12.)).gap_y(u(4.));
        let row = div().flex().items_center().gap(u(8.)).min_h(u(31.)).px(u(10.)).py(u(3.)).child(label);
        let row = if compact {
            row.child(div().flex().flex_col().flex_1().min_w_0().gap(u(2.)).child(control).child(source))
        } else {
            row.child(control).child(div().flex().flex_none().max_w(u(280.)).justify_end().child(source))
        };
        self.spot(spot, row, cx)
    }

    /// The end of a setting's row. `offered`: the control shows the files'
    /// value itself.
    fn source(&self, p: &Palette, tips: bool, compact: bool, cx: &Context<Self>, field: &'static str, offered: bool) -> AnyElement {
        let said = self.said_for(field);
        let provider = self.provider();
        if self.picked_for(field).is_some() {
            let to = said.as_ref().map_or_else(|| self.unset(field), |s| s.value.clone());
            let back = self.act(cx, move |v, window, cx| {
                v.pick(field, None, cx);
                v.back_to(spot_of(field), window, cx);
            });
            let id = format!("newchat-back-{field}");
            // A long value wraps rather than push the control away.
            let link = ui::link(id.clone(), p, format!("Back to {to}"), true, back).flex_shrink(1.).min_w_0().whitespace_normal();
            return self.just_here(p, compact, vec![self.stop(&id, link, cx)]);
        }
        let full = match &said {
            Some(s) => choice::said_line(provider, s, offered),
            None => self.unsaid_line(field),
        };
        let line = match &said {
            Some(s) => choice::said_short(provider, field, s, offered).unwrap_or_else(|| format!("where {} starts", self.model_name())),
            None => full.clone(),
        };
        ui::note(p, line)
            .when(!compact, |d| d.text_right())
            .id(SharedString::from(format!("newchat-from-{field}")))
            .tip(tips && self.settings_ready(), p, vec![full.into()])
            .into_any_element()
    }

    /// A value of this chat's alone, and the ways from there.
    fn just_here(&self, p: &Palette, compact: bool, ways: Vec<Stateful<Div>>) -> AnyElement {
        div()
            .flex()
            .flex_wrap()
            .when(!compact, |d| d.justify_end())
            .gap_x(u(10.))
            .child(ui::note(p, "Just for this chat").flex_none())
            .children(ways)
            .into_any_element()
    }

    /// A setting's face, and its list while that is open. The list is drawn
    /// over the page, and closes on a press outside both.
    fn menu(
        &self,
        p: &Palette,
        cx: &Context<Self>,
        field: &'static str,
        face: String,
        width: f32,
        lines: impl FnOnce() -> Vec<Line>,
    ) -> Div {
        let id = format!("newchat-{field}");
        let open = self.menu == Some(field);
        let toggle = self.act(cx, move |v, window, cx| {
            v.menu = if v.menu == Some(field) { None } else { Some(field) };
            if v.menu.is_some() && v.keys.by_key {
                v.keys.menu_first.focus(window, cx);
            }
            cx.notify();
        });
        let shown = Dropdown {
            id: id.clone(),
            face: face.into(),
            open: false,
            enabled: true,
            width: u(width),
            items: Vec::new(),
            on_toggle: toggle.clone(),
            on_close: toggle,
        };
        let shown = self.spot(face_of(field), div().child(self.stop(&id, shown.render(p), cx)), cx);
        let list = open.then(|| {
            let this = cx.weak_entity();
            let list = ui::menu_with_scroll(
                &format!("{id}-list"),
                p,
                u(width.max(240.)),
                lines(),
                Some((&self.keys.menu_scroll, &self.keys.menu_first)),
            )
            .on_mouse_down_out(move |e, _, cx| {
                let _ = this.update(cx, |v, cx| {
                    // On its face the press is a click there, which closes it.
                    if v.menu == Some(field) && !v.place_of(face_of(field)).is_some_and(|face| face.contains(&e.position)) {
                        v.menu = None;
                        cx.notify();
                    }
                });
            });
            let list = div().track_focus(&self.keys.menu).child(list);
            div()
                .absolute()
                .top(u(ui::H + 5.))
                .left_0()
                .child(deferred(anchored().snap_to_window_with_margin(u(8.)).child(list)).with_priority(1))
        });
        div().relative().flex_none().child(shown).children(list)
    }

    /// The name the model the chat runs on goes by: the CLI's own for one it
    /// lists by its full id, else as the file or the pick has it.
    pub(super) fn model_name(&self) -> String {
        let Some(model) = self.shown_for("model") else { return self.unset("model") };
        match self.provider() {
            Provider::Claude => {
                let listed = choice::listed_claude(&model, self.claude_models.as_deref().unwrap_or_default());
                listed.map(|m| if model.ends_with("[1m]") { format!("{} [1m]", m.display_name) } else { m.display_name.clone() })
            }
            Provider::Codex => self.codex_models.iter().flatten().find(|m| m.slug == model).map(|m| m.display_name.clone()),
        }
        .unwrap_or(model)
    }

    /// The model the chat would run on is not among those its CLI lists, so
    /// the CLI may run another.
    pub(in crate::dialogs) fn unlisted(&self) -> bool {
        self.shown_for("model").is_some_and(|model| match self.provider() {
            Provider::Claude => choice::unlisted_claude(&model, self.claude_models.as_deref().unwrap_or_default()),
            Provider::Codex => choice::unlisted_codex(&model, self.codex_models.as_deref().unwrap_or_default()),
        })
    }

    /// The model Codex may ask to go to instead, by its name.
    fn successor(&self) -> Option<String> {
        let model = self.shown_for("model").filter(|_| self.provider() == Provider::Codex)?;
        let listed = |slug: &str| self.codex_models.iter().flatten().find(|m| m.slug == slug);
        let next = listed(&model)?.upgrade.as_deref()?;
        Some(listed(next)?.display_name.clone())
    }

    fn model_row(&self, p: &Palette, tips: bool, compact: bool, cx: &Context<Self>) -> Div {
        let picked = self.picked_for("model");
        let lines = || {
            let mut out = Vec::new();
            let mut under = None;
            for (i, entry) in self.model_entries().into_iter().enumerate() {
                if let Some(group) = entry.group.filter(|_| entry.group != under) {
                    out.push(Line::Heading(group.into(), Some(format!("newchat-model-group-{i}"))));
                }
                under = entry.group;
                let (chosen, value) = (entry.value.as_deref() == picked, entry.value);
                let pick = self.act(cx, move |v, window, cx| {
                    v.pick("model", value.as_deref(), cx);
                    v.back_to(MODEL, window, cx);
                });
                out.push(Line::Item(MenuItem::new(format!("newchat-model-{i}"), entry.label, pick).ticked(chosen).keyboard()));
            }
            out
        };
        let (cli, listed) = match self.provider() {
            Provider::Claude => ("Claude Code", self.claude_models.as_ref().map(Vec::is_empty)),
            Provider::Codex => ("Codex", self.codex_models.as_ref().map(Vec::is_empty)),
        };
        let more = match listed {
            None => Some(format!("Asking {cli} for its models…")),
            Some(true) => Some(format!("{cli} gave no model list.")),
            Some(false) => self.successor().map(|next| format!("Codex may offer {next} instead as the chat starts.")),
        };
        let control = div()
            .child(self.menu(p, cx, "model", self.model_name(), 220., lines))
            .children(more.map(|line| ui::note(p, line).selector(|| "newchat-model-note".into())));
        self.row(MODEL, compact, "Model", control, self.source(p, tips, compact, cx, "model", true), cx)
    }

    fn effort_row(&self, p: &Palette, tips: bool, compact: bool, cx: &Context<Self>) -> Div {
        let model = self.shown_for("model");
        let mut levels = match self.provider() {
            Provider::Claude => choice::efforts_for(model.as_deref(), self.claude_models.as_deref().unwrap_or_default()),
            Provider::Codex => match self.codex_models.iter().flatten().find(|m| Some(&m.slug) == model.as_ref()) {
                Some(m) if !m.efforts.is_empty() => m.efforts.clone(),
                _ => CODEX_EFFORTS.iter().map(|e| (*e).to_owned()).collect(),
            },
        };
        let shown = self.shown_for("effort").unwrap_or_default();
        // One picked on another model stays, on one that takes none too: it is
        // what goes, and what can be put back.
        if !shown.is_empty() && !levels.contains(&shown) {
            levels.push(shown.clone());
        }
        if levels.is_empty() {
            let line = ui::note(p, format!("{} takes no effort level.", self.model_name()));
            return self.row(EFFORT, compact, "Effort", div().child(line), div().into_any_element(), cx);
        }
        let mut hints = self.effort_hints();
        let mut row = Segmented::new().keyboard().again();
        for (i, level) in levels.into_iter().enumerate() {
            let on = level == shown;
            let tip = hints.remove(&level).map(|hint| vec![hint.into()]);
            let label = SharedString::from(level.clone());
            // The one shown takes the keyboard too, and stays as it came:
            // what the files say does not turn into a pick by a click on it.
            let on_click = self.act(cx, move |v, _, cx| {
                if !on {
                    v.pick("effort", Some(&level), cx);
                }
            });
            row = row.segment(Segment { id: format!("newchat-effort-{i}"), label, on, tip, on_click });
        }
        let control = div().child(row.render(p, tips).flex_shrink(1.).min_w_0());
        self.row(EFFORT, compact, "Effort", control, self.source(p, tips, compact, cx, "effort", true), cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn mode_row(
        &self,
        p: &Palette,
        tips: bool,
        compact: bool,
        cx: &Context<Self>,
        field: &'static str,
        label: &'static str,
        values: Values,
        more: Option<AnyElement>,
    ) -> Div {
        let shown = self.shown_for(field);
        let blocked = |value: &str| field == "sandbox" && self.codex_sandbox_unavailable && value != FULL_ACCESS;
        let lines = || {
            values
                .iter()
                .map(|&(value, says)| {
                    let pick = self.act(cx, move |v, window, cx| {
                        v.pick(field, Some(value), cx);
                        v.back_to(spot_of(field), window, cx);
                    });
                    let hint = if blocked(value) { "Docker blocks it here" } else { says };
                    let item = MenuItem::new(format!("newchat-{field}-{value}"), value, pick)
                        .hint(Some(hint.into()))
                        .ticked(shown.as_deref() == Some(value))
                        .enabled(!blocked(value));
                    Line::Item(item.keyboard())
                })
                .collect()
        };
        let offered = shown.as_deref().is_some_and(|shown| values.iter().any(|(v, _)| *v == shown));
        let face = shown.clone().unwrap_or_else(|| match self.said_for(field) {
            // Set under another key, which the row's end names.
            Some(_) => "as the file has it".to_owned(),
            None => self.unset(field),
        });
        let says = shown.as_deref().map(|shown| meaning(values, shown)).filter(|says| !says.is_empty());
        let control = div().child(self.menu(p, cx, field, face, 190., lines)).children(says.map(|says| ui::note(p, says))).children(more);
        self.row(spot_of(field), compact, label, control, self.source(p, tips, compact, cx, field, offered), cx)
    }

    /// Docker keeps the chat from running in the sandbox it would have.
    pub(super) fn sandbox_blocked(&self) -> bool {
        self.codex_sandbox_unavailable
            && self.provider() == Provider::Codex
            && self.settings_ready()
            && choice::codex_sandbox_blocked(&self.codex.picked, self.codex.said.own_sandbox)
    }

    /// What goes with the sandbox: its network, and in an environment what
    /// Codex's own files come to where nothing is picked.
    fn sandbox_more(&self, p: &Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let picked = &self.codex.picked;
        if picked.sandbox.as_deref() == Some(READ_ONLY) {
            let on = picked.network;
            let flip = self.act(cx, move |v, _, cx| v.pick_network(!on, cx));
            let tick = ui::check("newchat-network", p, "Commands reach the network", on, true, flip);
            let line = div().flex().items_center().gap(u(8.)).child(self.stop("newchat-network", tick, cx));
            return Some(line.child(ui::note(p, "network.enabled")).into_any_element());
        }
        let own = self.codex_sandbox_unavailable && picked.sandbox.is_none() && self.settings_ready();
        let line = match self.codex.said.own_sandbox {
            CodexOwnSandbox::FullAccess => "Codex's config.toml gives full access here.",
            CodexOwnSandbox::Unknown => "Luna cannot tell whether Codex would run in its sandbox here, which Docker blocks.",
            CodexOwnSandbox::Sandboxed => return None,
        };
        own.then(|| ui::note(p, line).into_any_element())
    }

    /// Where a box of Luna's stands against how it starts in the folder.
    fn box_source(&self, p: &Palette, compact: bool, which: &'static str, cx: &Context<Self>) -> AnyElement {
        if self.folder.is_empty() {
            return div().into_any_element();
        }
        let paths = self.models.host.session_paths();
        let folder = short(&paths.full_display(&super::split(paths, &self.folder).0), 24);
        if !self.flipped(which, cx) {
            let line = if self.kept_here(cx) { format!("as kept for {folder}") } else { "as in Settings".to_owned() };
            return ui::note(p, line).into_any_element();
        }
        let spot = if which == "tools" { TOOLS } else { WORKTREE };
        let way = |id: String, label: String, f: fn(&mut Self, &str, &mut Context<Self>)| {
            let click = self.act(cx, move |v, window, cx| {
                f(v, which, cx);
                v.back_to(spot, window, cx);
            });
            self.stop(&id, ui::link(id.clone(), p, label, true, click), cx)
        };
        let ways = vec![
            way(format!("newchat-back-{which}"), "Back".into(), Self::box_back),
            way(format!("newchat-keep-{which}"), format!("Keep for {folder}"), Self::keep_box),
        ];
        self.just_here(p, compact, ways)
    }

    fn worktree_row(&self, p: &Palette, compact: bool, cx: &Context<Self>) -> Div {
        let paths = self.models.host.session_paths();
        let nothing = || div().into_any_element();
        let (control, source) = if self.folder.is_empty() {
            (ui::note(p, "Depends on the folder."), nothing())
        } else if self.worktree_shown() {
            let flip = self.act(cx, |v, _, cx| {
                v.worktree = !v.worktree;
                cx.notify();
            });
            let tick = ui::check("newchat-worktree", p, "A copy of the files, for this chat alone", self.worktree, true, flip);
            (div().child(self.stop("newchat-worktree", tick, cx)), self.box_source(p, compact, "worktree", cx))
        } else if self.check().is_some_and(|c| c.refusal.is_none()) {
            let name = short(&paths.full_display(&super::split(paths, &self.folder).0), 40);
            (ui::note(p, format!("{name} is not in git: the chat works in the folder itself.")), nothing())
        } else {
            (div(), nothing())
        };
        self.row(WORKTREE, compact, "Git worktree", div().child(control), source, cx)
    }

    fn tools_row(&self, p: &Palette, compact: bool, cx: &Context<Self>) -> Div {
        let flip = self.act(cx, |v, _, cx| {
            v.tools = !v.tools;
            cx.notify();
        });
        let tick = ui::check("newchat-tools", p, "Can start helpers", self.tools, true, flip);
        let control = div()
            .child(self.stop("newchat-tools", tick, cx))
            .children((!compact).then(|| ui::note(p, "costs about 2,500 tokens per request")));
        self.row(TOOLS, compact, "Luna tools", control, self.box_source(p, compact, "tools", cx), cx)
    }

    // ----------------------------------------------------------- the places

    /// The place's name and, where it is not running, how it stands.
    fn place_label(name: &str, models: &crate::models::Models, cx: &App) -> String {
        let core = models.core.read(cx);
        let stands = if let Some(status) = core.expected_shutdown {
            status.trim_end_matches(['.', '…']).to_lowercase()
        } else if models.workspace.read(cx).environment_start.pending() {
            "starting".to_owned()
        } else if core.link().state == crate::dto::LinkState::Up {
            return name.to_owned();
        } else {
            crate::link_label(models, cx).trim_end_matches('…').to_lowercase()
        };
        format!("{name} · {stands}")
    }

    fn places(&self, p: &Palette, tips: bool, cx: &Context<Self>) -> Option<Div> {
        let targets = &cx.global::<crate::Targets>().0;
        if targets.len() == 1 && self.origin.target() == &crate::identity::Target::ThisPc {
            return None;
        }
        let choose = |models: &crate::models::Models| {
            let models = models.clone();
            self.act(cx, move |v, window, cx| v.choose_target(models.clone(), window, cx))
        };
        let chosen = |models: &crate::models::Models| models.workspace == self.models.workspace;
        let control = if targets.len() > PLACES_IN_A_ROW {
            let face =
                targets.iter().find(|(_, m)| chosen(m)).map_or_else(|| "Removed".to_owned(), |(name, m)| Self::place_label(name, m, cx));
            self.menu(p, cx, "target", face, 260., || {
                let item = |(i, (name, m)): (usize, &(String, crate::models::Models))| {
                    let label = Self::place_label(&short(name, 48), m, cx);
                    Line::Item(MenuItem::new(format!("newchat-target-{i}"), label, choose(m)).ticked(chosen(m)).keyboard())
                };
                targets.iter().enumerate().map(item).collect()
            })
        } else {
            let stops = (0..targets.len()).map(|i| self.keys.control(&format!("newchat-target-{i}"), cx)).collect();
            let mut row = Segmented::new().keyboard().tracked(stops).again().enabled(!self.creating);
            for (i, (name, models)) in targets.iter().enumerate() {
                row = row.segment(Segment {
                    id: format!("newchat-target-{i}"),
                    label: Self::place_label(&short(name, 24), models, cx).into(),
                    on: chosen(models),
                    tip: Some(vec![name.clone().into()]),
                    on_click: choose(models),
                });
            }
            row.render(p, tips).flex_shrink(1.).min_w_0()
        };
        let row = div().flex().flex_none().items_center().gap(u(10.)).child(div().flex_none().font_weight(FontWeight::BOLD).child("Where"));
        Some(self.spot(PLACE, row.child(control), cx))
    }

    /// The control that shows the chosen place.
    pub(super) fn place_control(&self, cx: &App) -> String {
        let targets = &cx.global::<crate::Targets>().0;
        let chosen = targets.iter().position(|(_, models)| models.workspace == self.models.workspace);
        match chosen.filter(|_| targets.len() <= PLACES_IN_A_ROW) {
            Some(at) => format!("newchat-target-{at}"),
            None => "newchat-target".to_owned(),
        }
    }

    /// The middle of a page with nothing to choose yet.
    fn blank(&self, p: &Palette, id: &'static str, line: String, under: Option<String>, way: Option<Stateful<Div>>) -> Stateful<Div> {
        div()
            .id(id)
            .selector(move || id.into())
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .justify_center()
            .text_center()
            .gap(u(10.))
            .min_h(u(150.))
            .px(u(12.))
            .child(div().text_size(u(15.)).child(line))
            .children(under.map(|line| ui::note(p, line)))
            .children(way)
    }

    /// The page while the place has no core to ask: how it stands, and what
    /// can be done about it.
    fn waiting(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        use crate::dto::LinkState;
        use crate::workspace::EnvironmentStart;
        const ELSEWHERE: &str = "You can choose another place meanwhile.";
        let Some(name) = crate::target_name(self.origin.target(), cx) else {
            let line = "This environment was removed. Choose another place.";
            return vec![self.alert(p, Tone::Trouble, "newchat-removed", line, vec![]).into_any_element()];
        };
        let core = self.models.core.read(cx);
        let link = core.link();
        let environment = self.models.host.session_paths().is_guest() || matches!(self.origin.target(), crate::identity::Target::Docker(_));
        if let Some(status) = core.expected_shutdown {
            return vec![self.blank(p, "newchat-waiting", format!("{name} · {status}"), None, None).into_any_element()];
        }
        let short_name = short(name, 24);
        let start = |id: &'static str, label: String| {
            let click = self.act(cx, |v, _, cx| v.start_place(cx));
            self.stop(id, ui::primary(id, p, label, true, click), cx)
        };
        let open = || {
            self.way(p, cx, "newchat-open-place", format!("Open {short_name}"), |v, window, cx| {
                v.leave_for(Panel::Environments, window, cx);
            })
        };
        match &self.models.workspace.read(cx).environment_start {
            EnvironmentStart::Starting | EnvironmentStart::Attaching { .. } => {
                let under = format!("This takes up to a minute, and goes on if you cancel. {ELSEWHERE}");
                vec![self.blank(p, "newchat-starting", format!("{name} is starting…"), Some(under), None).into_any_element()]
            }
            EnvironmentStart::Failed(why) if link.state != LinkState::Starting => {
                let mut ways = Vec::new();
                if link.state == LinkState::Stopped {
                    ways.push(self.way(p, cx, "newchat-start", "Try again", |v, _, cx| v.start_place(cx)));
                }
                ways.push(open());
                vec![
                    self.alert(p, Tone::Trouble, "newchat-start-failed", format!("{name} did not start. {why}"), ways).into_any_element(),
                    self.blank(p, "newchat-waiting", "No chat was made.".into(), Some("You can choose another place.".into()), None)
                        .into_any_element(),
                ]
            }
            _ if link.state == LinkState::Stopped => {
                let under = "Its folders and accounts show once it runs.".to_owned();
                let start = start("newchat-start", format!("Start {short_name}"));
                vec![self.blank(p, "newchat-stopped", format!("{name} is stopped."), Some(under), Some(start)).into_any_element()]
            }
            _ if environment && link.state != LinkState::Starting => {
                let status = crate::link_label(&self.models, cx).to_lowercase();
                let why = link.error.as_ref().map_or_else(|| format!("{name}: {status}."), |e| format!("{name}: {status}. {e}"));
                vec![
                    self.alert(p, Tone::Attention, "newchat-place-trouble", why, vec![open()]).into_any_element(),
                    self.blank(p, "newchat-waiting", "No chat can start there now.".into(), Some(ELSEWHERE.into()), None)
                        .into_any_element(),
                ]
            }
            _ => vec![self.blank(p, "newchat-waiting", self.connection_hint(name, cx), None, None).into_any_element()],
        }
    }

    fn no_accounts(&self, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let name = crate::target_name(self.origin.target(), cx).filter(|_| self.models.host.session_paths().is_guest());
        let whose = name.map_or_else(|| "You have".to_owned(), |name| format!("{name} has"));
        let add = self.act(cx, |v, window, cx| v.leave_for(Panel::Accounts, window, cx));
        let add = self.stop("newchat-add-account", ui::primary("newchat-add-account", p, "Add an account", true, add), cx);
        let line = format!("A chat runs on an account of Claude Code or Codex. {whose} none yet.");
        self.blank(p, "newchat-no-accounts", line, None, Some(add)).into_any_element()
    }

    /// Goes to where something is handled: Accounts of this place, or its
    /// page in Environments. The dialog comes back, with all that was picked,
    /// as that panel goes.
    fn leave_for(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        if self.creating {
            return;
        }
        self.menu = None;
        let (models, layer, me) = (self.models.clone(), self.layer.clone(), cx.entity());
        window.defer(cx, move |window, cx| {
            let _ = layer.update(cx, |l, cx| l.park(me, window, cx));
            match panel {
                Panel::Environments => {
                    let name = crate::target_name(&models.host.binding().target, cx).map(str::to_owned);
                    panels::open_environment(name, window, cx);
                }
                _ => panels::open_for(panel, models, window, cx),
            }
            // One in the way that would not go.
            if !panels::up(panel, cx) {
                let _ = layer.update(cx, |l, cx| l.unpark(window, cx));
            }
        });
    }

    // ------------------------------------------------------------- the foot

    /// What the chat still needs, beside the button that is off for it.
    fn wants(&self) -> Option<&'static str> {
        let refused = self.check().is_some_and(|c| c.refusal.is_some());
        let blocked = self.sandbox_blocked();
        match () {
            () if self.creating || self.can_create() => None,
            () if self.folder.is_empty() => Some("Choose a folder."),
            () if self.account.is_none() => Some("Choose an account."),
            () if self.list_wait.is_some() => Some("The chat list has to come first."),
            () if refused => Some("Choose another folder."),
            () if self.trust_needed() => Some("Trust the folder, or do without the worktree."),
            () if blocked => Some("Choose danger-full-access for the sandbox."),
            () => Some("Reading the settings…"),
        }
    }

    fn foot(&self, p: &Palette, full: bool, cx: &Context<Self>) -> Div {
        let why = full.then(|| self.wants()).flatten();
        let folder = full && self.folder.is_empty();
        let cancel = self.act(cx, |v, window, cx| v.close(window, cx));
        let cancel = ui::button("newchat-cancel", p, "Cancel", !self.creating, cancel);
        let can = full && self.can_create();
        let label = if self.creating { "Starting…" } else { "Start chat" };
        let start = ui::primary("newchat-create", p, label, can, self.act(cx, |v, window, cx| v.create(window, cx)));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(8.))
            .px(u(12.))
            .py(u(8.))
            .child(div().flex_1().min_w_0().children(why.map(|why| {
                ui::note(p, why).selector(move || if folder { "newchat-choose-folder".into() } else { "newchat-wants".into() })
            })))
            .child(if self.creating { cancel } else { self.stop("newchat-cancel", cancel, cx) })
            .child(if can { self.stop("newchat-create", start, cx) } else { start })
    }

    /// The folder browser of an environment, over the dialog.
    fn browser_over(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let (browser, _) = self.browser.as_ref()?;
        let name = crate::target_name(self.origin.target(), cx).unwrap_or("the environment");
        let close = self.act(cx, |v, window, cx| v.close_browser(window, cx));
        let frame = ui::frame_with_close_focus(
            p,
            "newchat-browser",
            format!("Choose a folder in {name}"),
            u(620.),
            close,
            div().p(u(12.)).child(browser.clone()),
            &self.keys.control("newchat-browser-close", cx),
        );
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .p(u(12.))
                .rounded(u(ui::R_FRAME))
                .bg(ui::scrim(p))
                .occlude()
                .child(frame.track_focus(&self.keys.browser)),
        )
    }
}

/// The part that is a drop-down's face alone: a press there is a click on it.
fn face_of(field: &str) -> &'static str {
    match field {
        "target" => "newchat-face-place",
        "model" => "newchat-face-model",
        "perm" => "newchat-face-perm",
        "approval" => "newchat-face-approval",
        "reviewer" => "newchat-face-reviewer",
        _ => "newchat-face-sandbox",
    }
}

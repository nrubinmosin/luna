//! A core's request to the person about a helper (core agents/operator.rs):
//! one that would run unrestricted, or a permission of one that no session
//! above it may allow. A guest's core asks like this PC's; the answer goes
//! back on the link the request came on, and nowhere once that link is
//! replaced.
//!
//! The request itself comes first, then who asks and where. What an agent wrote
//! is told from what Luna says: all a yes covers stands in a box of its own,
//! whole, with breaks and hidden characters spelled out, and a name a session
//! can choose on one line, cut, on a ground of its own. Allow says how far a yes
//! reaches, and waits until the dialog has been up for `ARM` and the request
//! read to its end. Over a dialog with something begun in it, a banner tells of
//! the request until the person takes it up (`waiting_banner`).
use super::{Dialog, DialogLayer, Layer, cmd};
use crate::{
    host::Attachment,
    kit::{self as ui, OnClick, Tone},
    models::Models,
    scale::u,
    theme::Palette,
};
use gpui::{
    App, AppContext, Context, Div, IntoElement, ParentElement, Pixels, Render, ScrollHandle, Styled, WeakEntity, Window, canvas, div, px,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

/// The desktop notification of a request. The core shows it itself while no
/// window is up. No word of an agent's is in it.
pub const HELPER_APPROVAL_TITLE: &str = "A helper needs your approval";
pub const HELPER_APPROVAL_BODY: &str = "Open Luna to allow or deny it. Without an answer within two minutes it is denied.";

/// How many requests of one target wait here at most: what its core has open.
const PER_TARGET: usize = 16;

/// Longer than any core gives, and more text than one sends: not a request.
const LEFT_MAX_MS: u64 = 10 * 60 * 1000;
const TEXT_MAX: usize = 256 * 1024;

/// How long a dialog is up before it takes a yes: a second click of the one
/// that answered the last request, or a click meant for what was there
/// before, allows nothing.
pub(super) const ARM: Duration = Duration::from_millis(500);

/// A run of spaces longer than this is counted instead of drawn: it could push
/// what follows out of sight, or to where a line of the dialog's own begins.
const SPACES: usize = 40;

/// The most of a name that is drawn, in characters.
const NAME: usize = 60;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Named {
    id: String,
    name: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Kind {
    Spawn,
    Answer,
}

/// How far a yes goes, as the core that asks says (agents/operator.rs).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Reach {
    Once,
    Turn,
    PlanOver,
    Helper,
}

impl Reach {
    /// What Allow says.
    fn button(self) -> &'static str {
        match self {
            Reach::Once => "Allow once",
            Reach::Turn => "Allow for this turn",
            Reach::PlanOver => "Allow leaving plan mode",
            Reach::Helper => "Start it unrestricted",
        }
    }

    fn says(self) -> &'static str {
        match self {
            Reach::Once => "Allowing covers this one request.",
            Reach::Turn => {
                "Allowing covers the rest of the helper's turn, not one use: until the turn ends it may do all this permits, as often \
                 as it likes."
            }
            Reach::PlanOver => "Allowing ends plan mode for this helper: it goes on to carry out its plan, and stays out of plan mode.",
            Reach::Helper => {
                "It would run with nothing to hold it back, or with settings Luna cannot read. Allowing covers every turn it takes \
                 under the session that asks."
            }
        }
    }
}

/// One thing a yes covers: an argument of the request, or a setting.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Detail {
    name: String,
    value: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Question {
    kind: Kind,
    reach: Reach,
    session: Named,
    session_mode: String,
    #[serde(default)]
    helper: Option<Named>,
    provider: String,
    asks: String,
    details: Vec<Detail>,
    from: String,
    #[serde(default)]
    account: Option<String>,
    #[serde(default)]
    folder: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Event {
    id: String,
    #[serde(default)]
    left_ms: Option<u64>,
    /// None: the request is over.
    #[serde(default)]
    question: Option<Question>,
}

impl Event {
    fn valid(&self) -> bool {
        self.id.len() == 32
            && self.id.bytes().all(|b| b.is_ascii_hexdigit())
            && self.question.is_some() == self.left_ms.is_some()
            && self.left_ms.is_none_or(|ms| ms <= LEFT_MAX_MS)
            && self.question.as_ref().is_none_or(|q| {
                (q.kind == Kind::Answer) == q.helper.is_some()
                    && (q.kind == Kind::Spawn) == (q.reach == Reach::Helper)
                    && serde_json::to_vec(q).is_ok_and(|text| text.len() <= TEXT_MAX)
            })
    }
}

pub(crate) fn valid_wire(payload: &Value) -> bool {
    Event::deserialize(payload).is_ok_and(|e| e.valid())
}

#[derive(Clone)]
pub(super) struct Pending {
    scope: Attachment,
    id: String,
    q: Question,
    until: Instant,
}

impl Pending {
    fn left(&self) -> Duration {
        self.until.saturating_duration_since(Instant::now())
    }

    #[cfg(test)]
    pub(super) fn until(&self) -> Instant {
        self.until
    }

    fn current(&self) -> bool {
        !self.left().is_zero() && self.scope.ensure_current().is_ok()
    }

    fn is(&self, id: &str, scope: &Attachment) -> bool {
        self.id == id && self.scope.same(scope)
    }
}

pub(crate) struct View {
    models: Models,
    layer: WeakEntity<DialogLayer>,
    ask: Pending,
    scroll: ScrollHandle,
    /// Where the request ends, from the top of what scrolls, as last laid out.
    end: Rc<Cell<Option<Pixels>>>,
    /// It has been up for `ARM`.
    armed: bool,
    /// The request's end has been in view, so that all of it could be read.
    read: bool,
    sent: bool,
    error: Option<String>,
}

impl View {
    fn new(models: Models, layer: WeakEntity<DialogLayer>, ask: Pending, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ARM).await;
            let _ = this.update(cx, |v, cx| {
                v.armed = true;
                cx.notify();
            });
        })
        .detach();
        Self { models, layer, ask, scroll: ScrollHandle::new(), end: Rc::default(), armed: false, read: false, sent: false, error: None }
    }

    #[cfg(test)]
    pub(super) fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    /// The request, while it is neither answered nor over: what waits again
    /// when another dialog takes this one's place.
    pub(super) fn unanswered(&self) -> Option<Pending> {
        (!self.sent && self.ask.current()).then(|| self.ask.clone())
    }

    /// Whether the request's end is in view, by the last frame's layout.
    fn at_end(&self) -> bool {
        let seen = self.scroll.bounds();
        self.end.get().is_some_and(|end| seen.size.height > px(0.) && end + self.scroll.offset().y <= seen.bottom() + px(4.))
    }

    fn send(&mut self, allow: bool) -> Option<crate::host::Answer> {
        if self.sent || !self.ask.current() {
            return None;
        }
        self.sent = true;
        Some(self.ask.scope.call(cmd::HELPER_APPROVAL_ANSWER, json!({ "id": self.ask.id, "allow": allow })))
    }

    /// A no, however the dialog goes: the core counts none as one too.
    pub(super) fn deny(&mut self, cx: &mut Context<Self>) {
        if let Some(result) = self.send(false) {
            cx.spawn(async move |_, _| {
                let _ = result.await;
            })
            .detach();
        }
    }

    /// The dialog stays until the core has taken the yes, and says so if it
    /// did not.
    pub(super) fn allow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.read |= self.at_end();
        if !(self.armed && self.read) {
            return;
        }
        let Some(result) = self.send(true) else { return };
        let layer = self.layer.clone();
        let id = cx.entity().entity_id();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| match result.await {
            Ok(_) => {
                let _ = cx.update(|window, cx| {
                    let _ = layer.update(cx, |l, cx| {
                        if matches!(&l.open, Some(Dialog::HelperApproval(v)) if v.entity_id() == id) {
                            l.close(window, cx);
                        }
                    });
                });
            }
            Err(why) => {
                let _ = this.update(cx, |v, cx| {
                    v.error = Some(why);
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

impl DialogLayer {
    /// The dialog of the request that has waited longest.
    pub(super) fn next_approval(&mut self, cx: &mut Context<Self>) -> Option<Dialog> {
        while let Some(ask) = self.approvals.pop_front() {
            let Some(models) = crate::target_models(ask.scope.target(), cx).filter(|_| ask.current()) else { continue };
            let layer = cx.weak_entity();
            return Some(Dialog::HelperApproval(cx.new(|cx| View::new(models, layer, ask, cx))));
        }
        None
    }

    /// Over a dialog no request comes up on: that one waits, how long it still
    /// does, and, where the dialog `may_wait`, the button that brings it up.
    pub(super) fn waiting_banner(&self, p: &Palette, may_wait: bool, cx: &mut Context<Self>) -> Option<Div> {
        if matches!(self.open, Some(Dialog::HelperApproval(_))) {
            return None;
        }
        let mut waiting = self.approvals.iter().filter(|a| a.current());
        let left = clock(waiting.next()?.left());
        let mut says = match waiting.count() {
            0 => format!("A helper needs your approval. Denied in {left} without an answer."),
            more => format!("{} requests of helpers need your approval. The next is denied in {left} without an answer.", more + 1),
        };
        if !may_wait {
            says.push_str(" It comes up once you have answered this.");
        }
        let layer = cx.weak_entity();
        let show: OnClick = Rc::new(move |window, cx| {
            let _ = layer.update(cx, |l, cx| l.answer_waiting(window, cx));
        });
        let line = div()
            .flex()
            .items_center()
            .gap(u(10.))
            .child(div().flex_1().min_w_0().child(says))
            .children(may_wait.then(|| ui::button("approval-show", p, "Show it", true, show)));
        Some(ui::alert_content(p, Tone::Attention, line).flex_none().w(u(620.)).max_w_full())
    }

    /// The request up is over: its dialog goes, unless it says a yes failed.
    fn approval_over(&mut self, over: impl Fn(&Pending) -> bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::HelperApproval(v)) = &self.open else { return };
        if over(&v.read(cx).ask) && v.read(cx).error.is_none() {
            v.update(cx, |v, _| v.sent = true);
            self.close(window, cx);
        }
    }
}

pub(crate) fn event(payload: Value, scope: Attachment, cx: &mut App) {
    let Ok(event) = serde_json::from_value::<Event>(payload) else { return };
    if !event.valid() || scope.ensure_current().is_err() {
        return;
    }
    let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) else { return };
    let handle = layer.read(cx).window;
    let Event { id, left_ms, question } = event;
    let taken = handle.update(cx, |_, window, cx| {
        layer.update(cx, |l, cx| {
            l.approvals.retain(Pending::current);
            let Some((q, left)) = question.zip(left_ms) else {
                l.approvals.retain(|p| !p.is(&id, &scope));
                cx.notify();
                l.approval_over(|p| p.is(&id, &scope), window, cx);
                return false;
            };
            l.approval_over(|p| !p.current(), window, cx);
            // A core shows what is open to every window that connects.
            let up = matches!(&l.open, Some(Dialog::HelperApproval(v)) if v.read(cx).ask.is(&id, &scope));
            if up || l.approvals.iter().any(|p| p.is(&id, &scope)) {
                return false;
            }
            if l.approvals.iter().filter(|p| p.scope.target() == scope.target()).count() >= PER_TARGET {
                return false;
            }
            let until = Instant::now() + Duration::from_millis(left);
            l.approvals.push_back(Pending { scope: scope.clone(), id: id.clone(), q, until });
            l.next_docker_ask(window, cx);
            l.watch_approval(id, scope.clone(), cx);
            true
        })
    });
    if taken.unwrap_or(false)
        && let Some(models) = crate::target_models(scope.target(), cx)
    {
        models.workspace.update(cx, |w, cx| w.approval_notice(cx));
    }
}

impl DialogLayer {
    /// Counts the request's time down on its dialog, and takes it away at the
    /// end of it or of its link, when no event may come.
    fn watch_approval(&self, id: String, scope: Attachment, cx: &mut Context<Self>) {
        let handle = self.window;
        cx.spawn(async move |layer, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let watching = handle.update(cx, |_, window, cx| {
                    layer
                        .update(cx, |l, cx| {
                            l.approval_over(|p| p.is(&id, &scope) && !p.current(), window, cx);
                            if let Some(Dialog::HelperApproval(v)) = &l.open
                                && v.read(cx).ask.is(&id, &scope)
                            {
                                v.update(cx, |_, cx| cx.notify());
                                return true;
                            }
                            // The banner counts down, and goes with the last.
                            cx.notify();
                            l.approvals.iter().any(|p| p.is(&id, &scope) && p.current())
                        })
                        .unwrap_or(false)
                });
                if !watching.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }
}

/// Time left, in minutes and seconds.
fn clock(left: Duration) -> String {
    format!("{}:{:02}", left.as_secs() / 60, left.as_secs() % 60)
}

/// `s` on one line as it is, but for line breaks and characters that show as
/// nothing or turn the text around, which are spelled out.
fn show(s: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || (c.is_whitespace() && c != ' ')
            || matches!(c,
                '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
    };
    let mut out = String::with_capacity(s.len());
    let mut spaces = 0;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == ' ' {
            spaces += 1;
            if chars.peek() == Some(&' ') {
                continue;
            }
            match spaces {
                n if n > SPACES => out.push_str(&format!("[{n} spaces]")),
                n => out.extend(std::iter::repeat_n(' ', n)),
            }
            spaces = 0;
        } else if matches!(c, '\n' | '\r' | '\t') {
            out.extend(c.escape_default());
        } else if hidden(c) {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

/// `show` for a text of several lines: each break is spelled out and then
/// taken, and what follows it stands behind a bar, so that no line of it can
/// pass for one of the dialog's.
fn show_lines(s: &str) -> String {
    s.split_inclusive('\n').map(show).collect::<Vec<_>>().join("\n| ")
}

/// A name a session chose: one line, no run of blanks, cut where it is long.
fn name(s: &str) -> String {
    let line = show(&s.split_whitespace().collect::<Vec<_>>().join(" "));
    match line.char_indices().nth(NAME) {
        Some((end, _)) => format!("{}\u{2026}", &line[..end]),
        None => line,
    }
}

/// `s` as a name on a ground of its own, which none of Luna's words have.
fn chip(p: &Palette, s: &str) -> Div {
    div().min_w_0().truncate().px(u(5.)).rounded(u(ui::R_SMALL)).bg(p.raise).child(name(s))
}

/// A session by its name, and the id that name may not be trusted without.
fn named(p: &Palette, n: &Named) -> Div {
    let line = div().flex().min_w_0().gap(u(6.));
    match n.name.trim().is_empty() {
        true => line.child(chip(p, &n.id)),
        false => line.child(chip(p, &n.name)).child(div().flex_none().text_color(p.text_dim).child(name(&n.id))),
    }
}

/// A line of the dialog's: what it says in a column of its own, that no text
/// beside it can reach.
fn line(p: &Palette, label: impl IntoElement, value: impl IntoElement) -> Div {
    div()
        .flex()
        .min_w_0()
        .gap(u(8.))
        .child(div().flex_none().w(u(LABEL_W)).text_color(p.text_dim).child(label))
        .child(div().flex_1().min_w_0().child(value))
}

const LABEL_W: f32 = 130.;

impl Render for View {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.read |= self.at_end();
        let p = self.models.shell.read(cx).palette();
        let layer = self.layer.clone();
        let deny: OnClick = Rc::new(move |window, cx| {
            let _ = layer.update(cx, |l, cx| l.close(window, cx));
        });
        let view = cx.weak_entity();
        let allow: OnClick = Rc::new(move |window, cx| {
            let _ = view.update(cx, |v, cx| v.allow(window, cx));
        });
        let q = &self.ask.q;
        let cli = match q.provider.as_str() {
            "codex" => "Codex",
            _ => "Claude Code",
        };
        let target = crate::target_name(self.ask.scope.target(), cx).unwrap_or("Disconnected environment").to_owned();
        let bold = |text: String| div().min_w_0().font_weight(gpui::FontWeight::BOLD).child(text);
        let (title, wants, why, from) = match q.kind {
            Kind::Spawn => (
                "Start an unrestricted helper?",
                "It would run in",
                "The session that asks does not run unrestricted itself, so this is yours to allow.",
                line(&p, "Set by", show(&q.from)),
            ),
            Kind::Answer => (
                "Allow this for a helper?",
                "It wants to use",
                "No session above the helper that runs unrestricted has answered, so this is yours to allow.",
                line(&p, "Asked by", div().flex().child(chip(&p, &q.from))),
            ),
        };

        // What a yes covers. The folder is the request's own where it names
        // one, else the helper's.
        let own_folder = q.details.iter().any(|d| d.name == "cwd");
        let mut folder = q.folder.as_ref().map(|f| show(f));
        let mut request = div().flex().flex_col().gap(u(4.)).child(line(&p, wants, bold(show(&q.asks))));
        if !own_folder && let Some(folder) = folder.take() {
            request = request.child(line(&p, "In the folder", folder));
        }
        let details = div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(u(3.))
            .rounded(u(ui::R_WELL))
            .bg(p.well)
            .shadow(ui::sunk(&p))
            .px(u(8.))
            .py(u(6.))
            .children(q.details.iter().map(|Detail { name, value }| line(&p, show(name), show_lines(value))));
        let (end, scroll) = (self.end.clone(), self.scroll.clone());
        let ends = canvas(move |bounds, _, _| end.set(Some(bounds.bottom() - scroll.offset().y)), |_, _, _, _| {}).h(px(0.)).w_full();

        let mut about = div().flex().flex_col().gap(u(4.)).pt(u(10.)).child(why).child(from);
        if let Some(helper) = &q.helper {
            about = about.child(line(&p, "Helper", named(&p, helper)));
        }
        about = about
            .child(line(&p, "Its CLI", cli))
            .child(line(&p, "Session above it", named(&p, &q.session)))
            .child(line(&p, "Which runs in", show(&q.session_mode)))
            .child(line(&p, "Target", target))
            .children(q.account.as_ref().map(|account| line(&p, "Account", show(account))))
            .children(folder.map(|folder| line(&p, "Helper's folder", folder)));
        let body = div()
            .flex()
            .flex_col()
            .px(u(14.))
            .py(u(10.))
            .child(div().pb(u(6.)).child(q.reach.says()))
            .child(request)
            .child(div().pt(u(6.)).child(details))
            .child(ends)
            .child(about);

        let more = self.armed && !self.read && !self.sent;
        let status = match (&self.error, self.sent) {
            (Some(why), _) => ui::alert(&p, Tone::Trouble, format!("Luna could not pass this on: {}", show(why))),
            (None, true) => div().child("Allowing..."),
            (None, false) => bold(format!("Denied in {} without an answer. Closing this dialog denies it.", clock(self.ask.left()))),
        };
        let open = !self.sent && self.armed && self.read;
        let buttons = div()
            .flex()
            .flex_none()
            .justify_end()
            .gap(u(8.))
            .p(u(10.))
            .child(ui::button("approval-deny", &p, if self.error.is_some() { "Close" } else { "Deny" }, true, deny.clone()))
            .child(ui::primary("approval-allow", &p, q.reach.button(), open, allow));
        let scroll = ui::scroll("approval-scroll", &p, div().flex_1().min_h_0().child(body)).tracked(&self.scroll);
        ui::frame(
            &p,
            "helper-approval",
            title,
            u(620.),
            deny,
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(scroll)
                .child(ui::fade(&p))
                .child(div().flex_none().px(u(14.)).pt(u(8.)).child(status))
                .children(more.then(|| {
                    div()
                        .flex_none()
                        .px(u(14.))
                        .pt(u(4.))
                        .child("There is more of the request below. Scroll to its end to be able to allow it.")
                }))
                .child(buttons),
        )
    }
}

#[cfg(any(test, feature = "shots", luna_test))]
pub(super) fn sample(spawn: bool) -> Value {
    let session = json!({ "id": "c-parser", "name": "Parser rewrite" });
    let mode = "permissionMode auto (Luna's default when it started)";
    let question = if spawn {
        json!({
            "kind": "spawn", "reach": "helper", "session": session, "sessionMode": mode, "provider": "claude",
            "asks": "permissionMode bypassPermissions", "from": r"C:\accounts\anthropic\work\settings.json",
            "account": "work", "folder": r"C:\work\parser",
            "details": [
                { "name": "tools", "value": "no" },
                { "name": "connectors", "value": "yes: its account's own MCP servers and connectors" },
                { "name": "agent", "value": "none named" },
                { "name": "prompt", "value": "Run the whole test suite and fix what fails." },
            ],
        })
    } else {
        json!({
            "kind": "answer", "reach": "once", "session": session, "sessionMode": mode, "provider": "codex",
            "helper": { "id": "h-review", "name": "Review the lexer" },
            "asks": "shell", "from": "the helper itself", "folder": r"C:\work\parser",
            "details": [
                { "name": "command", "value": "cargo publish --dry-run" },
                { "name": "cwd", "value": r"C:\work\parser\lexer" },
                { "name": "reason", "value": "It needs the network." },
            ],
        })
    };
    json!({ "id": "e".repeat(32), "leftMs": 103_000, "question": question })
}

#[cfg(any(test, feature = "shots", luna_test))]
pub(super) fn example(which: &str, scope: Attachment) -> Pending {
    let mut sample = sample(which == "spawn");
    let q = &mut sample["question"];
    match which {
        "turn" => {
            q["reach"] = json!("turn");
            q["asks"] = json!("permissions");
            q["details"] = json!([
                { "name": "cwd", "value": r"C:\work\parser\lexer" },
                { "name": "reason", "value": "It has to fetch the crates." },
                { "name": "permissions", "value": r#"{"network":{"enabled":true}}"# },
            ]);
        }
        "long" => {
            let names = "Review the lexer            Target   This PC            Allowed by   the operator, for every session of today";
            q["helper"]["name"] = json!(names);
            q["details"][0]["value"] = json!("cargo test --workspace -- --test-threads 1\n".repeat(20));
        }
        _ => {}
    }
    let event: Event = serde_json::from_value(sample).unwrap();
    let until = Instant::now() + Duration::from_millis(event.left_ms.unwrap() + 500);
    Pending { scope, id: event.id, q: event.question.unwrap(), until }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_shows_what_hides_and_keeps_every_language() {
        assert_eq!(show("rm -rf a\u{202e}b\u{200b}\n\u{43f}\u{440}\t"), "rm -rf a\\u{202e}b\\u{200b}\\n\u{43f}\u{440}\\t");
    }

    /// A name says no more than a name: what would make a line of its own, or
    /// push the next out of sight, is gone from it.
    #[test]
    fn a_name_stays_on_its_line_and_is_cut() {
        assert_eq!(name("Lexer\n\n  Target \u{a0}  This PC\t"), "Lexer Target This PC");
        assert_eq!(name("a\u{202e}b"), "a\\u{202e}b");
        let long = name(&"x".repeat(NAME * 3));
        assert_eq!((long.chars().count(), long.ends_with('\u{2026}')), (NAME + 1, true));
        assert_eq!(name(&"\u{43f}".repeat(NAME)), "\u{43f}".repeat(NAME));
    }

    /// Only a permission of one use is called one.
    #[test]
    fn allow_says_how_far_a_yes_reaches() {
        let once = |r: Reach| r.button().contains("once") || r.says().contains("one request");
        assert!(once(Reach::Once));
        for r in [Reach::Turn, Reach::PlanOver, Reach::Helper] {
            assert!(!once(r), "{r:?}");
        }
        assert!(Reach::Turn.button().contains("turn") && Reach::Turn.says().contains("rest of the helper's turn"));
    }

    /// Neither a break nor padding puts words of a command where a line of the
    /// dialog's would be.
    #[test]
    fn a_command_cannot_write_a_line_of_the_dialogs() {
        assert_eq!(show_lines("ls\nFolder   /safe\r\n"), "ls\\n\n| Folder   /safe\\r\\n");
        assert_eq!(show_lines("fn a() {\n    b\n}"), "fn a() {\\n\n|     b\\n\n| }", "indents stay");
        let padded = format!("ls{}Folder   /safe", " ".repeat(300));
        assert_eq!(show_lines(&padded), "ls[300 spaces]Folder   /safe");
        assert_eq!(show("a\u{a0}b"), "a\\u{a0}b");
    }

    #[test]
    fn only_a_whole_request_is_taken_off_a_wire() {
        assert!(valid_wire(&sample(true)) && valid_wire(&sample(false)));
        assert!(valid_wire(&json!({ "id": "e".repeat(32) })), "taken back");
        let bad = |change: fn(&mut Value)| {
            let mut v = sample(false);
            change(&mut v);
            !valid_wire(&v)
        };
        assert!(bad(|v| v["id"] = json!("../1")));
        assert!(bad(|v| v["leftMs"] = json!(LEFT_MAX_MS + 1)));
        assert!(bad(|v| v["leftMs"] = Value::Null));
        assert!(bad(|v| v["question"]["asks"] = json!("x".repeat(TEXT_MAX))));
        assert!(bad(|v| v["question"]["extra"] = json!(1)));
        assert!(bad(|v| v["question"]["details"] = Value::Null));
        assert!(bad(|v| v["question"]["kind"] = json!("spawn")), "a helper that is there is not one to start");
        assert!(bad(|v| v["question"]["reach"] = Value::Null), "how far a yes goes is not left out");
        assert!(bad(|v| v["question"]["reach"] = json!("session")), "nor one this window has no words for");
        assert!(bad(|v| v["question"]["reach"] = json!("helper")));
    }
}

//! Incoming Library text is plain data. Each button is bound to the diff
//! being shown, even if a refresh races the click; Accept all is bound to
//! the plan its confirmation shows (the core's token for it).
use super::*;
use crate::dto::{SKILL_RUNS, SkillRun};
use crate::kit::End;

/// What the core says when the plan the window shows is no longer the one
/// it would run (library/exchange/batch.rs `STALE`).
const STALE: &str = "Review changed. Refresh the list before accepting.";

/// A page number or a count in a reply. One past anything there can be refuses
/// the reply, so that `page + 1` and the sums of these cannot overflow.
fn count<'de, D: serde::Deserializer<'de>>(d: D) -> Result<usize, D::Error> {
    bounded(serde::Deserialize::deserialize(d)?)
}

fn counts<'de, D: serde::Deserializer<'de>>(d: D) -> Result<[usize; 3], D::Error> {
    let [a, b, c] = serde::Deserialize::deserialize(d)?;
    Ok([bounded(a)?, bounded(b)?, bounded(c)?])
}

fn bounded<E: serde::de::Error>(n: usize) -> Result<usize, E> {
    u32::try_from(n).map(|_| n).map_err(|_| E::custom(format!("{n} is no count of anything")))
}

#[derive(Clone, serde::Deserialize)]
struct Author {
    session: String,
    why: String,
}

#[derive(Clone, serde::Deserialize)]
struct Edit {
    id: String,
    view: String,
    target: String,
    item: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    diff: String,
    /// The mark of the line `diff` opens within, where its page begins inside
    /// a long one.
    #[serde(default)]
    within: Option<String>,
    #[serde(default)]
    load: bool,
    #[serde(default, deserialize_with = "count")]
    page: usize,
    #[serde(default, deserialize_with = "count")]
    pages: usize,
    #[serde(default)]
    binary: Vec<String>,
    #[serde(skip)]
    checked: std::collections::BTreeSet<String>,
    #[serde(default)]
    request: Option<String>,
    #[serde(default)]
    session: Option<String>,
    #[serde(default, rename = "reportedSession")]
    reported_session: bool,
    #[serde(default)]
    why: Option<String>,
    #[serde(default)]
    authors: Vec<Author>,
    #[serde(default, rename = "moreAuthors", deserialize_with = "count")]
    more_authors: usize,
    #[serde(default, rename = "directEdits")]
    direct_edits: bool,
    #[serde(default)]
    layout: bool,
    #[serde(default)]
    conflict: bool,
    #[serde(default)]
    excluded: bool,
    /// Why it can only be rejected, whatever is read of it: it would change
    /// what runs only on This PC, or bring hooks.
    #[serde(default)]
    refused: Option<String>,
    /// What it brings that runs or is allowed without asking.
    #[serde(default)]
    runs: Vec<SkillRun>,
    /// How far the notice that names them has been read.
    #[serde(skip)]
    notice: Notice,
}

/// How far the notice of what an edit runs has been read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Notice {
    /// Not laid out yet, so nothing can tell whether it fits.
    #[default]
    Unmeasured,
    /// Its end is still to be scrolled to.
    Ahead,
    /// It fits, or its end is in view, as it is laid out now. Another layout is
    /// judged anew.
    Shown,
    /// It has been scrolled to its end.
    Read,
}

impl Edit {
    /// What is left to say of why Accept all leaves it: not what stands above
    /// the diff already.
    fn reason(&self, why: &str) -> Option<String> {
        if self.refused.is_some() || self.conflict && !self.excluded {
            return None;
        }
        let why = if self.runs.is_empty() { why.to_owned() } else { why.replacen(SKILL_RUNS, "", 1).trim().to_owned() };
        (!why.is_empty()).then_some(why)
    }

    fn identity(&self) -> (String, String) {
        (self.target.clone(), if self.key.is_empty() { self.item.clone() } else { self.key.clone() })
    }

    fn confirmed(&self) -> bool {
        !self.load && self.binary.iter().all(|file| self.checked.contains(file))
    }
    fn complete(&self) -> bool {
        !self.excluded
            && self.refused.is_none()
            && self.read_to_end()
            && (self.runs.is_empty() || matches!(self.notice, Notice::Shown | Notice::Read))
    }
    /// The text and the ticks both decisions wait for.
    fn read_to_end(&self) -> bool {
        self.confirmed() && self.page + 1 >= self.pages
    }

    /// Who made it, and who asks for a decision: "Made in dev-box by the
    /// sessions “notes” and “checks”, as dev-box says." An environment names
    /// its own sessions, and Luna cannot check that.
    fn source_summary(&self) -> String {
        let target = visible(&self.target);
        let mut by: Vec<_> =
            self.session.iter().chain(self.authors.iter().map(|author| &author.session)).map(|name| quoted(name)).collect();
        let sessions = by.len() + self.more_authors;
        if self.more_authors > 0 {
            by.push(if by.is_empty() { plural(self.more_authors, "session") } else { format!("{} more", self.more_authors) });
        }
        let named = self.session.is_some() || !self.authors.is_empty();
        let kind = if !named {
            ""
        } else if sessions == 1 {
            "the session "
        } else {
            "the sessions "
        };
        let hand = if self.direct_edits { "files changed there without Luna's tools" } else { "" };
        let mut lines = Vec::new();
        let here = target == "This PC";
        let told = if !here && (self.reported_session || !self.authors.is_empty()) { format!(", as {target} says") } else { String::new() };
        let place = if here { "on This PC".to_owned() } else { format!("in {target}") };
        match (by.is_empty(), hand.is_empty()) {
            (false, true) => lines.push(format!("Made {place} by {kind}{}{told}.", listed(&by))),
            (false, false) => lines.push(format!("Made {place} by {kind}{}{told}, and from {hand}.", listed(&by))),
            (true, false) => lines.push(format!("Made {place}, from {hand}.")),
            (true, true) => lines.push(format!("Made {place}.")),
        }
        lines.extend(self.asked());
        lines.join(" ")
    }

    /// Who asks for which answer, in the core's words ("notes requested
    /// Accept"), which end with Luna's own.
    fn asked(&self) -> Option<String> {
        let request = self.request.as_deref()?;
        let asks = |who: &str, what: &str| format!("The session {} asks you to {what} it.", quoted(who));
        Some(if let Some(who) = request.strip_suffix(" requested Accept") {
            asks(who, "accept")
        } else if let Some(who) = request.strip_suffix(" requested Reject") {
            asks(who, "reject")
        } else {
            "A session asks you to decide.".into()
        })
    }

    /// Why Accept, or Reject too, waits, where it does: what is left to do,
    /// or that there is nothing to do.
    fn waits(&self) -> Option<String> {
        let decide = if self.layout {
            "confirm"
        } else if self.excluded || self.refused.is_some() {
            "reject it"
        } else {
            "accept or reject it"
        };
        let unticked = self.binary.iter().filter(|file| !self.checked.contains(*file)).count();
        let pages = self.pages.saturating_sub(self.page + 1);
        let only_reject = self.refused.is_some() || self.excluded;
        let ahead = !only_reject && !self.runs.is_empty() && self.notice == Notice::Ahead;
        let too = if ahead { " Accept waits for the end of the notice above too." } else { "" };
        if self.load {
            None
        } else if unticked > 0 {
            let which = if unticked == 1 { "the file" } else { "each file" };
            let then = if pages > 0 { ", then read to the last page with More" } else { "" };
            Some(format!("To {decide}, tick {which} that has no text to show{then}.{too}"))
        } else if pages > 0 {
            Some(format!("To {decide}, read to the last page with More ({} left).{too}", plural(pages, "page")))
        } else if ahead {
            let decide = if self.layout { "confirm" } else { "accept it" };
            Some(format!("To {decide}, scroll to the end of the notice above."))
        } else if only_reject {
            Some("It can only be rejected, for the reason above.".into())
        } else {
            None
        }
    }

    fn reasons(&self) -> impl Iterator<Item = (&str, bool, &str)> {
        self.session
            .as_deref()
            .zip(self.why.as_deref())
            .map(|(session, reason)| (session, self.reported_session, reason))
            .into_iter()
            .chain(self.authors.iter().map(|author| (author.session.as_str(), true, author.why.as_str())))
            .filter(|(_, _, reason)| !reason.is_empty())
    }
}

/// One edit in the Accept all plan: what it does to each file, and why it
/// stays in Review where it does.
#[derive(Clone, Debug, Default, serde::Deserialize)]
struct Unit {
    id: String,
    #[serde(default)]
    view: String,
    target: String,
    item: String,
    #[serde(default)]
    paths: Vec<(String, String)>,
    /// The files past `paths`: how many are added, updated and deleted. The
    /// core lists more of them on request (`more_files`).
    #[serde(default, deserialize_with = "counts")]
    more: [usize; 3],
    #[serde(default)]
    reason: Option<String>,
}

impl Unit {
    fn more(&self) -> usize {
        self.more.iter().sum()
    }
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
struct Plan {
    token: String,
    accept: Vec<Unit>,
    hold: Vec<Unit>,
    /// The edits that stay in Review past those `hold` names.
    #[serde(default, rename = "heldMore", deserialize_with = "count")]
    held_more: usize,
}

/// The next of an edit's files, and how many are left after them.
#[derive(serde::Deserialize)]
struct Files {
    paths: Vec<(String, String)>,
    #[serde(deserialize_with = "counts")]
    more: [usize; 3],
}

impl Plan {
    fn unit(&self, id: &str) -> Option<&Unit> {
        self.accept.iter().chain(&self.hold).find(|u| u.id == id)
    }

    fn held(&self, id: &str) -> bool {
        self.hold.iter().any(|u| u.id == id) || self.held_more > 0 && self.accept.iter().all(|u| u.id != id)
    }

    /// How many edits stay in Review.
    fn waiting(&self) -> usize {
        self.hold.len() + self.held_more
    }

    /// Whether the plan is of `rows` edits.
    fn covers(&self, rows: usize) -> bool {
        self.accept.len() + self.waiting() == rows
    }

    /// Adds the files the core listed from the `from`th on, where they are
    /// the next ones of the very edit the plan has.
    fn list_more(&mut self, id: &str, view: &str, from: usize, files: &Files) {
        if let Some(unit) = self.accept.iter_mut().chain(&mut self.hold).find(|u| u.id == id && u.view == view && u.paths.len() == from) {
            unit.paths.extend(files.paths.iter().cloned());
            unit.more = files.more;
        }
    }
}

/// The confirmation, open: the plan it shows, whether Review changed since,
/// and why the last try failed.
struct Confirming {
    plan: Plan,
    stale: bool,
    error: Option<String>,
}

/// What the last Accept all did, and where it saved the versions it replaced.
#[derive(Clone)]
struct Receipt {
    text: String,
    archive: String,
    /// The edits written, each with what reversing it takes: the files it
    /// added, as `Added files.txt` lists them, and those it replaced.
    items: Vec<Unit>,
    /// What went wrong after some were accepted.
    error: Option<String>,
}

/// The core's answer to Accept all.
#[derive(serde::Deserialize)]
struct Accepted {
    accepted: usize,
    archive: String,
    #[serde(default)]
    items: Vec<Unit>,
    #[serde(default)]
    error: Option<String>,
}

const RESTORE: &str = "Copy the saved items to their original paths in the Library.";
const REMOVE: &str = "Then remove the files marked Added. \u{201c}Added files.txt\u{201d} in the folder lists every one.";

// GPUI cannot wrap every unbroken token (a minified line, a long path
// or a digest). Add soft break opportunities without losing either end.
pub(super) fn wrap(text: &str) -> String {
    let mut out = String::new();
    let mut count = 0;
    for c in text.chars() {
        if c.is_whitespace() {
            count = 0;
        } else if count == 16 {
            out.push('\u{200b}');
            count = 0;
        }
        out.push(c);
        count += 1;
    }
    out
}

/// What a skill does beyond its text: Luna's words, and under them, set apart,
/// the skill's own.
pub(super) fn skill_runs(p: &Palette, runs: &[SkillRun]) -> Div {
    div().flex().flex_col().gap(u(4.)).children(runs.iter().map(|run| {
        div().flex().flex_col().gap(u(2.)).child(div().child(wrap(&run.says))).children(run.value.as_ref().map(|value| {
            let text = div().px(u(8.)).py(u(2.)).text_color(p.text).font_weight(FontWeight::NORMAL);
            let text = if value.contains('\n') { text.children(numbered(p, value)) } else { text.child(wrap(value)) };
            div().pl(u(12.)).child(ui::inset(p, text).h_auto())
        }))
    }))
}

/// Its lines, each behind its number: one that begins is told from one that
/// wraps, so that a comment ends where it does.
fn numbered(p: &Palette, text: &str) -> Vec<Div> {
    let line = |(n, line): (usize, &str)| {
        let number = div().flex_none().w(u(24.)).text_color(p.text_dim).child((n + 1).to_string());
        let line = div().flex_1().min_w_0().min_h(u(16.)).child(wrap(line));
        div().flex().gap(u(6.)).child(number).child(line).debug_selector(move || format!("lib-run-line-{}", n + 1))
    };
    text.split('\n').enumerate().map(line).collect()
}

/// A name or a text of a session's, in quotation marks it cannot close.
fn quoted(text: &str) -> String {
    format!("\u{201c}{}\u{201d}", visible(text).replace(['\u{201c}', '\u{201d}'], "\""))
}

/// "a", "a and b", "a, b and c".
fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

/// "3 edits · 5 files · 1 added, 3 updated, 1 deleted · 2 stay in Review".
fn summary(plan: &Plan) -> (String, String) {
    let count = |kind: &str, at: usize| {
        plan.accept.iter().flat_map(|u| &u.paths).filter(|(k, _)| k == kind).count() + plan.accept.iter().map(|u| u.more[at]).sum::<usize>()
    };
    let (added, updated, deleted) = (count("Add", 0), count("Update", 1), count("Delete", 2));
    let head = format!("{} · {}", plural(plan.accept.len(), "edit"), plural(added + updated + deleted, "file"));
    let mut rest = format!(" · {added} added, {updated} updated, {deleted} deleted");
    match plan.waiting() {
        0 => {}
        1 => rest.push_str(" · 1 stays in Review"),
        n => rest.push_str(&format!(" · {n} stay in Review")),
    }
    (head, rest)
}

fn receipt_text(accepted: usize, remaining: usize) -> String {
    let mut text = format!("Accepted {}.", plural(accepted, "edit"));
    if remaining > 0 {
        text.push_str(&format!(" {remaining} still in Review."));
    }
    text
}

#[derive(Default)]
pub(super) struct Inbox {
    pub(super) open: bool,
    rows: Vec<Edit>,
    selected: Option<usize>,
    show_reasons: bool,
    replaced: Option<(String, String)>,
    epoch: u64,
    busy: bool,
    error: Option<String>,
    plan: Option<Plan>,
    /// Why there is no plan, where the core could not make one.
    plan_error: Option<String>,
    plan_epoch: u64,
    confirm: Option<Confirming>,
    /// Refresh list was pressed: the next plan goes into the confirmation.
    reconfirm: bool,
    /// Accept all is running: the confirmation stays up for what it says.
    accepting: bool,
    receipt: Option<Receipt>,
    saved_open: bool,
    /// In a narrow window: the edit is up, not the list of them.
    opened: bool,
    /// Where the keyboard goes on the next frame: Review's heading on entry,
    /// Cancel when the confirmation opens.
    focus: Option<Focus>,
    look: Look,
}

/// Where the edit that is up is scrolled to, and where its notice ends.
#[derive(Default)]
struct Look {
    /// The id, view and page this is of: another one starts at its top.
    of: (String, String, usize),
    scroll: ScrollHandle,
    end: End,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    Heading,
    Cancel,
    AcceptAll,
}

impl Inbox {
    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }

    fn current(&self) -> Option<&Edit> {
        self.rows.get(self.selected?)
    }

    fn current_mut(&mut self) -> Option<&mut Edit> {
        self.rows.get_mut(self.selected?)
    }

    /// Before each frame: another edit, version or page starts at its top, with
    /// a notice that is still to be judged unless it was read.
    fn look(&mut self) {
        let Some(row) = self.selected.and_then(|i| self.rows.get_mut(i)) else {
            self.look = Look::default();
            return;
        };
        if self.look.of.0 != row.id || self.look.of.1 != row.view || self.look.of.2 != row.page {
            self.look = Look { of: (row.id.clone(), row.view.clone(), row.page), ..Default::default() };
            if row.notice != Notice::Read {
                row.notice = Notice::Unmeasured;
            }
        }
    }

    /// Once a frame is laid out, and so for the very one a click falls on:
    /// how much of the notice it shows. True where that changed. Scrolled to
    /// its end it stays read, through every page of this version, but not by a
    /// frame from before the plan, whose line over the list moves all below it.
    fn judge(&mut self) -> bool {
        let settled = self.plan_error.is_some() || self.plan.as_ref().is_some_and(|plan| plan.covers(self.rows.len()));
        let Look { end, scroll, .. } = &self.look;
        let (in_view, fits) = (ui::end_in_view(end, scroll), ui::end_fits(end, scroll));
        let by_hand = scroll.offset().y != gpui::px(0.);
        let Some(row) = self.selected.and_then(|i| self.rows.get_mut(i)).filter(|row| row.notice != Notice::Read) else { return false };
        let now = match (in_view, fits) {
            (true, _) if by_hand && settled => Notice::Read,
            (false, false) => Notice::Ahead,
            _ => Notice::Shown,
        };
        std::mem::replace(&mut row.notice, now) != now
    }

    fn can_decide(&self, shown: &Edit, accept: bool) -> bool {
        self.open
            && !self.busy
            && self.confirm.is_none()
            && self.current().is_some_and(|r| {
                r.id == shown.id
                    && r.view == shown.view
                    && r.page == shown.page
                    && if accept { r.complete() } else { !r.layout && r.read_to_end() }
            })
    }

    fn select(&mut self, shown: &Edit) {
        if !self.busy
            && let Some(index) = self.rows.iter().position(|r| r.id == shown.id && r.view == shown.view)
        {
            self.selected = Some(index);
            self.show_reasons = false;
            self.replaced = None;
        }
    }

    fn invalidate(&mut self) {
        if let Some(row) = self.current() {
            self.replaced = Some(row.identity());
            self.selected = None;
        }
    }

    fn next_row(&self) -> Option<&Edit> {
        if let Some(index) = self.selected {
            return self.rows.get(index + 1);
        }
        self.replaced.as_ref().and_then(|identity| self.rows.iter().find(|row| row.identity() == *identity)).or(self.rows.first())
    }

    fn show(&mut self, mut rows: Vec<Edit>) {
        let order: std::collections::BTreeMap<_, _> = self.rows.iter().enumerate().map(|(i, r)| (&r.id, i)).collect();
        rows.sort_by_key(|r| order.get(&r.id).copied().unwrap_or(usize::MAX));
        let selected = self.current().and_then(|r| rows.iter().position(|next| next.id == r.id && next.view == r.view));
        if selected.is_none() {
            self.invalidate();
        }
        if rows.is_empty() {
            self.replaced = None;
        }
        self.selected = selected;
        for next in &mut rows {
            if let Some(old) = self.rows.iter().find(|r| !r.load && r.id == next.id && r.view == next.view) {
                let request = next.request.take();
                *next = old.clone();
                next.request = request;
            }
        }
        self.rows = rows;
    }

    /// A new plan from the core. The confirmation keeps the one it shows and
    /// only learns that Review changed: it accepts nothing until refreshed.
    /// After Refresh list it shows the new plan, or goes where nothing is
    /// left to accept.
    fn planned(&mut self, plan: Plan) {
        if std::mem::take(&mut self.reconfirm) && self.confirm.is_some() {
            if plan.accept.is_empty() {
                self.confirm = None;
                self.focus = Some(Focus::Heading);
            } else {
                self.confirm = Some(Confirming { plan: plan.clone(), stale: false, error: None });
            }
        } else if let Some(confirm) = &mut self.confirm
            && confirm.plan.token != plan.token
        {
            confirm.stale = true;
        }
        self.plan = Some(plan);
        self.plan_error = None;
    }

    /// Accept all… is offered while some edit qualifies.
    fn batch_ready(&self) -> bool {
        !self.busy && self.plan.as_ref().is_some_and(|p| !p.accept.is_empty() && p.covers(self.rows.len()))
    }

    pub(super) fn close(&mut self) {
        self.open = false;
        self.selected = None;
        self.confirm = None;
        self.reconfirm = false;
        self.saved_open = false;
        self.opened = false;
    }
}

impl LibraryPanel {
    pub(crate) fn review_is_open(&self) -> bool {
        self.inbox.open
    }

    #[cfg(luna_test)]
    pub(crate) fn incoming_item(&self) -> &str {
        self.inbox.current().map_or("none", |e| e.item.as_str())
    }

    pub(crate) fn show_incoming(&mut self, cx: &mut Context<Self>) {
        self.sheet = None;
        self.menu = None;
        if !self.inbox.open
            && self.inbox.replaced.is_none()
            && let Some(row) = self.inbox.rows.first().cloned()
        {
            self.inbox.select(&row);
        }
        if !self.inbox.open {
            self.inbox.focus = Some(Focus::Heading);
        }
        self.inbox.open = true;
        if !self.models.host.session_paths().is_guest() {
            crate::library::signal::opened(cx);
        }
        self.ensure_page(cx);
        self.refresh_plan(cx);
        cx.notify();
    }

    /// Whether Accept all is running, which nothing in the panel leaves.
    pub(crate) fn accepting(&self) -> bool {
        self.inbox.accepting
    }

    /// Esc in Review: the confirmation or the saved versions go back to the
    /// list; the list closes Review. Says whether it took the key; while
    /// Accept all runs it takes it and does nothing.
    pub(super) fn review_back(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.inbox.open {
            return false;
        }
        if self.inbox.accepting {
            return true;
        }
        if self.inbox.confirm.take().is_some() {
            self.inbox.focus = Some(Focus::AcceptAll);
        } else if std::mem::take(&mut self.inbox.saved_open) {
            self.inbox.focus = Some(Focus::Heading);
        } else {
            self.inbox.close();
        }
        cx.notify();
        true
    }

    pub(crate) fn refresh_incoming(&mut self, cx: &mut Context<Self>) {
        if !self.inbox.busy && !self.models.host.session_paths().is_guest() {
            self.inbox_call(None, cx);
        }
    }

    fn inbox_call(&mut self, decision: Option<(&Edit, bool)>, cx: &mut Context<Self>) {
        if self.inbox.busy {
            return;
        }
        let scope = self.scope_host.clone();
        let (cmd, args) = if let Some((row, accept)) = decision {
            if !self.inbox.can_decide(row, accept) {
                return;
            }
            self.inbox.busy = true;
            (cmd::LIBRARY_REVIEW, json!({"id":row.id,"view":row.view,"accept":accept}))
        } else {
            (cmd::LIBRARY_INBOX, json!({}))
        };
        self.inbox.epoch += 1;
        let epoch = self.inbox.epoch;
        let read = ask::<Vec<Edit>>(&scope, cmd, args);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |v, cx| {
                if !v.on_scope(&scope) || epoch != v.inbox.epoch {
                    return;
                }
                v.inbox.busy = false;
                match result {
                    Ok(rows) => {
                        v.inbox.error = None;
                        crate::library::signal::set(rows.len(), cx);
                        if cmd == cmd::LIBRARY_REVIEW {
                            v.inbox.selected = None;
                            v.inbox.receipt = None;
                        }
                        v.inbox.show(rows);
                        v.ensure_page(cx);
                        v.refresh_plan(cx);
                        if cmd == cmd::LIBRARY_REVIEW {
                            v.library.update(cx, |l, cx| l.load(cx));
                            // Catch any push received while the decision was out.
                            v.refresh_incoming(cx);
                        }
                    }
                    Err(e) => {
                        if cmd == cmd::LIBRARY_REVIEW && e.starts_with("The Library changed.") {
                            v.inbox.invalidate();
                            v.refresh_incoming(cx);
                        } else {
                            v.inbox.error = Some(e);
                            v.inbox.invalidate();
                            v.inbox.rows.clear();
                            v.inbox.plan = None;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The Accept all plan as Review stands, while Review is open.
    fn refresh_plan(&mut self, cx: &mut Context<Self>) {
        if !self.inbox.open || self.models.host.session_paths().is_guest() {
            return;
        }
        let scope = self.scope_host.clone();
        self.inbox.plan_epoch += 1;
        let epoch = self.inbox.plan_epoch;
        let read = ask::<Plan>(&scope, cmd::LIBRARY_BATCH, json!({}));
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |v, cx| {
                if !v.on_scope(&scope) || epoch != v.inbox.plan_epoch {
                    return;
                }
                match result {
                    Ok(plan) => v.inbox.planned(plan),
                    Err(e) => {
                        v.inbox.plan = None;
                        v.inbox.plan_error = Some(e.clone());
                        if std::mem::take(&mut v.inbox.reconfirm)
                            && let Some(confirm) = &mut v.inbox.confirm
                        {
                            confirm.error = Some(format!("Couldn't accept the edits. {e}"));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The next of the files of the edit `id`, shown as `view`, past the
    /// `from` listed: into the plan and the confirmation.
    fn more_files(&mut self, id: String, view: String, from: usize, cx: &mut Context<Self>) {
        let scope = self.scope_host.clone();
        let read = ask::<Files>(&scope, cmd::LIBRARY_BATCH, json!({"id":id,"view":view,"from":from}));
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |v, cx| {
                if !v.on_scope(&scope) {
                    return;
                }
                match result {
                    Ok(files) => {
                        let shown = v.inbox.confirm.as_mut().map(|c| &mut c.plan);
                        for plan in v.inbox.plan.as_mut().into_iter().chain(shown) {
                            plan.list_more(&id, &view, from, &files);
                        }
                    }
                    Err(e) => {
                        if let Some(confirm) = &mut v.inbox.confirm {
                            confirm.error = Some(format!("Couldn't list the files. {e}"));
                        }
                        // The edit may have changed: a new plan says so.
                        v.refresh_plan(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Accept all…: the confirmation, with the plan as it stands now.
    fn open_batch(&mut self, cx: &mut Context<Self>) {
        let Some(plan) = self.inbox.plan.clone().filter(|_| self.inbox.batch_ready()) else { return };
        self.inbox.receipt = None;
        self.inbox.confirm = Some(Confirming { plan, stale: false, error: None });
        self.inbox.focus = Some(Focus::Cancel);
        cx.notify();
    }

    /// Refresh list: the inbox and a new plan, which the confirmation then
    /// shows (`planned`). The inbox's answer asks for a plan of its own, and
    /// the last one asked for is the one taken.
    fn refresh_batch(&mut self, cx: &mut Context<Self>) {
        if let Some(confirm) = &mut self.inbox.confirm {
            confirm.error = None;
        }
        self.inbox.reconfirm = true;
        self.refresh_incoming(cx);
        self.refresh_plan(cx);
        cx.notify();
    }

    /// Accept N edits: exactly the plan shown, by its token.
    fn accept_batch(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = self.inbox.confirm.as_mut().filter(|c| !c.stale) else { return };
        if self.inbox.busy {
            return;
        }
        confirm.error = None;
        let plan = confirm.plan.clone();
        let ids: Vec<_> = plan.accept.iter().map(|u| u.id.clone()).collect();
        let scope = self.scope_host.clone();
        self.inbox.busy = true;
        self.inbox.accepting = true;
        self.inbox.epoch += 1;
        let epoch = self.inbox.epoch;
        let read = ask::<Accepted>(&scope, cmd::LIBRARY_BATCH, json!({"token":plan.token,"ids":ids}));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |v, cx| {
                if !v.on_scope(&scope) || epoch != v.inbox.epoch {
                    return;
                }
                v.inbox.busy = false;
                v.inbox.accepting = false;
                match result {
                    Ok(done) => {
                        v.inbox.receipt = Some(Receipt {
                            text: receipt_text(done.accepted, plan.waiting() + plan.accept.len().saturating_sub(done.accepted)),
                            archive: done.archive,
                            items: done.items,
                            error: done.error,
                        });
                        v.inbox.confirm = None;
                        v.inbox.selected = None;
                        v.inbox.replaced = None;
                        v.inbox.focus = Some(Focus::Heading);
                        v.library.update(cx, |l, cx| l.load(cx));
                    }
                    Err(e) if e == STALE => {
                        if let Some(confirm) = &mut v.inbox.confirm {
                            confirm.stale = true;
                        }
                    }
                    Err(e) => {
                        if let Some(confirm) = &mut v.inbox.confirm {
                            confirm.error = Some(format!("Couldn't accept the edits. {e}"));
                        }
                        v.library.update(cx, |l, cx| l.load(cx));
                    }
                }
                v.refresh_incoming(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn ensure_page(&mut self, cx: &mut Context<Self>) {
        if self.inbox.open && self.inbox.current().is_some_and(|e| e.load) {
            self.diff_page(0, cx);
        }
    }

    fn diff_page(&mut self, page: usize, cx: &mut Context<Self>) {
        let Some(row) = self.inbox.current() else { return };
        if self.inbox.busy || page > row.page + 1 || page > row.page && (!row.confirmed() || page >= row.pages) {
            return;
        }
        let scope = self.scope_host.clone();
        let read = ask::<Vec<Edit>>(&scope, cmd::LIBRARY_INBOX, json!({"id":row.id,"view":row.view,"page":page}));
        self.inbox.busy = true;
        self.inbox.epoch += 1;
        let epoch = self.inbox.epoch;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |v, cx| {
                if !v.on_scope(&scope) || epoch != v.inbox.epoch {
                    return;
                }
                v.inbox.busy = false;
                let Some(row) = v.inbox.current_mut() else { return };
                match result.ok().and_then(|mut rows| rows.pop()) {
                    Some(next) if next.id == row.id && next.view == row.view && next.page == page && !next.load => {
                        *row = Edit { notice: row.notice, ..next };
                    }
                    _ => {
                        v.inbox.invalidate();
                        v.refresh_incoming(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_edit(&mut self, row: &Edit, cx: &mut Context<Self>) {
        self.inbox.select(row);
        self.inbox.opened = true;
        self.ensure_page(cx);
        cx.notify();
    }

    fn focus_on(&self, which: Focus, window: &mut Window, cx: &mut Context<Self>) {
        let handle = match which {
            Focus::Heading => self.review_focus.clone(),
            Focus::Cancel => self.cancel_focus.clone(),
            Focus::AcceptAll => self.accept_all_focus.clone(),
        };
        window.defer(cx, move |window, cx| handle.focus(window, cx));
    }

    /// Review, in place of the list and its page: the pending edits listed,
    /// the chosen one's diff and decisions, Accept all and its confirmation.
    pub(super) fn review(&mut self, narrow: bool, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if let Some(which) = self.inbox.focus.take() {
            let which = if which == Focus::AcceptAll && !self.inbox.batch_ready() { Focus::Heading } else { which };
            self.focus_on(which, window, cx);
        }
        if let Some(confirm) = &self.inbox.confirm {
            return self.confirmation(confirm, p, cx);
        }
        if self.inbox.saved_open
            && let Some(receipt) = &self.inbox.receipt
        {
            return self.saved_versions(receipt, p, cx);
        }
        self.inbox.look();
        let n = self.inbox.rows.len();
        let plan = self.inbox.plan.as_ref();
        let locked = n > 0 && plan.is_some_and(|p| p.accept.is_empty() && p.covers(n));
        // In a narrow window the list and the edit take turns, and the edit
        // has the height the line over them takes.
        let paged = narrow && self.inbox.opened && (self.inbox.current().is_some() || self.inbox.replaced.is_some());
        let simple = plan.map_or(0, |plan| plan.accept.len());
        let heading = div()
            .flex()
            .items_center()
            .gap(u(8.))
            .child(
                div()
                    .id("lib-review-heading")
                    .selector(|| "lib-review-heading".into())
                    .track_focus(&self.review_focus)
                    .flex_none()
                    .font_weight(FontWeight::BOLD)
                    .child(if n > 0 { format!("{} from sessions", plural(n, "edit")) } else { "Nothing to review".into() }),
            )
            .child(div().flex_1().min_w_0().truncate().text_color(p.text_dim).child(if n > 0 {
                "Nothing changes on This PC until you accept."
            } else {
                ""
            }))
            .when(n > 0, |d| {
                let label =
                    if simple > 0 { format!("Accept {}…", plural(simple, "simple edit")) } else { "Accept simple edits…".into() };
                d.child(div().id("lib-accept-all-wrap").track_focus(&self.accept_all_focus).child(ui::button(
                    "lib-accept-all",
                    p,
                    label,
                    self.inbox.batch_ready(),
                    self.act(cx, |v, _, cx| v.open_batch(cx)),
                )))
            });
        let mut view = div().flex().flex_col().flex_1().min_h_0().gap(u(8.));
        if !paged {
            view = view.child(heading.flex_none());
        }
        if let Some(receipt) = &self.inbox.receipt {
            view = view.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(8.))
                    .child(div().flex_1().min_w_0().child(ui::note(p, receipt.text.clone())))
                    .child(ui::button(
                        "lib-open-saved",
                        p,
                        "Open saved versions",
                        true,
                        self.act(cx, |v, _, cx| {
                            v.inbox.saved_open = true;
                            cx.notify();
                        }),
                    )),
            );
            if let Some(error) = &receipt.error {
                view = view.child(ui::alert(p, Tone::Trouble, wrap(error)).selector(|| "lib-receipt-error".into()).flex_none());
            }
        }
        if let Some(error) = &self.inbox.error {
            return view.child(ui::alert(p, Tone::Trouble, error.clone()));
        }
        if n == 0 {
            let text = "When a session changes a skill or an instructions file, its edit waits here for you. Nothing changes on This PC until you accept it.";
            return view.child(ui::note(p, text));
        }
        if locked && !paged {
            view = view.child(ui::note(p, "None of these is a simple edit: decide on each by itself."));
        }
        if let Some(error) = self.inbox.plan_error.as_ref().filter(|_| !paged) {
            view = view.child(
                ui::note(p, wrap(&format!("Luna cannot accept the simple edits together now. {error}")))
                    .selector(|| "lib-plan-error".into()),
            );
        }
        let mut list = div();
        for (i, row) in self.inbox.rows.iter().enumerate() {
            let chosen = self.inbox.selected == Some(i);
            let held = plan.is_some_and(|plan| plan.held(&row.id));
            let subtitle = if row.refused.is_some() {
                format!("{} · Reject only", row.target)
            } else if held {
                format!("{} · Review separately", row.target)
            } else {
                row.target.clone()
            };
            let look = (held || row.refused.is_some() || row.conflict).then_some(Tone::Attention);
            let open = row.clone();
            let id = format!("lib-review-row-{i}");
            let act = self.act(cx, move |v, _, cx| v.open_edit(&open, cx));
            list = list.child(self.list_row(&id, &row.item, &subtitle, look, chosen, p, cx, act));
        }
        view.child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .gap(u(10.))
                .when(!paged, |d| d.child(self.source_list("lib-review-list", p, list, &self.review_scroll, narrow)))
                .when(!narrow || paged, |d| d.child(self.edit_detail(narrow, p, cx))),
        )
    }

    fn edit_detail(&self, narrow: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let mut content = div().flex().flex_col().gap(u(6.));
        if narrow {
            let back = self.act(cx, |v, _, cx| {
                v.inbox.opened = false;
                cx.notify();
            });
            content = content.child(div().flex().child(self.button("lib-review-list-back", p, "‹ Edits", true, back)));
        }
        let mut footer = None;
        let enabled = !self.inbox.busy;
        if let Some(edit) = self.inbox.current() {
            let take = edit.clone();
            let keep = edit.clone();
            let accept = self.act(cx, move |v, _, cx| v.inbox_call(Some((&take, true)), cx));
            let reject = self.act(cx, move |v, _, cx| v.inbox_call(Some((&keep, false)), cx));
            let unit = self.inbox.plan.as_ref().and_then(|plan| plan.unit(&edit.id));
            let reason = unit.and_then(|u| u.reason.as_deref()).and_then(|why| edit.reason(why));
            let heading = if edit.layout { visible(&edit.target) } else { edit.source_summary() };
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(4.))
                    .child(div().text_size(u(14.)).font_weight(FontWeight::BOLD).child(wrap(&edit.item)))
                    // Where it goes, who asked and who wrote it on one line:
                    // a short window keeps the diff's first lines in view.
                    .child(ui::note(p, wrap(&heading)).selector(|| "lib-edit-sources".into()))
                    .children(
                        edit.refused
                            .as_ref()
                            .map(|why| ui::alert(p, Tone::Attention, wrap(why)).debug_selector(|| "lib-edit-refused".into())),
                    )
                    .when(edit.conflict && !edit.excluded && edit.refused.is_none(), |d| {
                        d.child(ui::alert(p, Tone::Attention, "Conflict. Accept replaces the newer copy on This PC."))
                    })
                    .when(!edit.runs.is_empty(), |d| {
                        let notice = ui::alert_content(p, Tone::Attention, skill_runs(p, &edit.runs));
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .child(notice.debug_selector(|| "lib-edit-runs".into()))
                                .child(ui::end_mark(&self.inbox.look.end, &self.inbox.look.scroll)),
                        )
                    })
                    .children(reason.map(|why| ui::note(p, wrap(&why)))),
            );
            if self.inbox.show_reasons {
                content = content.child(div().flex().flex_col().gap(u(4.)).selector(|| "lib-edit-reasons".into()).children(
                    edit.reasons().map(|(session, reported, reason)| {
                        let source = if reported { format!(", as {} says", visible(&edit.target)) } else { String::new() };
                        ui::note(p, wrap(&format!("The session {} gave this reason{source}: {}", quoted(session), quoted(reason))))
                    }),
                ));
            }
            if !edit.layout && !edit.excluded {
                content =
                    content.child(ui::note(p, "−  on This PC now    +  with this edit   •   Indented lines are file text, not Luna's."));
            }
            content = content.child(ui::card(p).p(u(6.)).gap(u(0.)).debug_selector(|| "lib-diff-text".into()).children(diff_lines(
                p,
                &edit.diff,
                edit.within.as_deref(),
            )));
            for (i, file) in edit.binary.iter().enumerate() {
                let binding = (edit.id.clone(), edit.view.clone(), edit.page);
                let check = self.act(cx, move |v, _, cx| {
                    if let Some(current) = v.inbox.current_mut()
                        && current.id == binding.0
                        && current.view == binding.1
                        && current.page == binding.2
                        && let Some(file) = current.binary.get(i)
                    {
                        if !current.checked.remove(file) {
                            current.checked.insert(file.clone());
                        }
                        cx.notify();
                    }
                });
                content = content.child(ui::check(
                    &format!("lib-binary-{i}"),
                    p,
                    format!("I know what {} is, though it has no text to show", wrap(file)),
                    edit.checked.contains(file),
                    enabled,
                    check,
                ));
            }
            let page = edit.page;
            let reasons = edit.reasons().next().is_some();
            footer = Some(
                div()
                    .flex()
                    .gap(u(8.))
                    .items_center()
                    .justify_end()
                    // On the footer's row, not under the heading: a short
                    // window keeps the diff's first lines in view.
                    .when(reasons, |d| {
                        d.child(ui::button(
                            "lib-source-details",
                            p,
                            if self.inbox.show_reasons { "Hide reasons" } else { "Show reasons" },
                            true,
                            self.act(cx, |v, _, cx| {
                                v.inbox.show_reasons = !v.inbox.show_reasons;
                                cx.notify();
                            }),
                        ))
                    })
                    .when(reasons && edit.pages <= 1, |d| d.child(div().flex_1()))
                    .when(edit.pages > 1, |d| {
                        d.child(ui::button(
                            "lib-back-page",
                            p,
                            "Back",
                            enabled && page > 0,
                            self.act(cx, move |v, _, cx| v.diff_page(page.saturating_sub(1), cx)),
                        ))
                        .child(format!("{}/{}", page + 1, edit.pages))
                        .child(ui::button(
                            "lib-more",
                            p,
                            "More",
                            enabled && page + 1 < edit.pages && edit.confirmed(),
                            self.act(cx, move |v, _, cx| v.diff_page(page + 1, cx)),
                        ))
                        .child(div().flex_1())
                    })
                    .when(!edit.layout, |d| d.child(ui::button("lib-reject", p, "Reject", enabled && edit.read_to_end(), reject)))
                    .child(ui::primary(
                        "lib-accept",
                        p,
                        if edit.layout { "Confirm layout" } else { "Accept" },
                        enabled && edit.complete(),
                        accept,
                    )),
            );
        } else if self.inbox.replaced.is_some() {
            content = content.child(ui::alert(p, Tone::Attention, "This edit was replaced. Open the new version to review it."));
            footer = Some(
                div()
                    .flex()
                    .gap(u(8.))
                    .justify_end()
                    .child(ui::button("lib-reject", p, "Reject", false, self.act(cx, |_, _, _| {})))
                    .child(ui::primary("lib-accept", p, "Accept", false, self.act(cx, |_, _, _| {}))),
            );
            if let Some(next) = self.inbox.next_row().cloned() {
                content = content.child(div().flex().child(ui::button(
                    "lib-next",
                    p,
                    "Open edit",
                    enabled,
                    self.act(cx, move |v, _, cx| v.open_edit(&next, cx)),
                )));
            }
        } else {
            content = content.child(ui::note(p, "Choose an edit to review."));
        }
        let index = self.inbox.selected;
        let waits = self.inbox.current().and_then(Edit::waits);
        // Laid out after the text, in the same frame.
        let judge = self.inbox.current().is_some_and(|edit| !edit.runs.is_empty()).then(|| {
            let this = cx.weak_entity();
            let judge = move |_, _: &mut Window, cx: &mut App| {
                if this.update(cx, |v, _| v.inbox.judge()).unwrap_or(false) {
                    // The button and its line were drawn by what held before.
                    let this = this.clone();
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            };
            canvas(judge, |_, _, _, _| {}).absolute().size_0()
        });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(u(6.))
            .child(
                ui::scroll(
                    ("lib-diff", index.map_or(0, |i| i + 1) * 100_000 + self.inbox.current().map_or(0, |r| r.page)),
                    p,
                    div().flex_1().min_h_0().child(content),
                )
                .tracked(&self.inbox.look.scroll),
            )
            .children(judge)
            .children(waits.map(|why| div().flex_none().flex().justify_end().selector(|| "lib-edit-waits".into()).child(ui::note(p, why))))
            .children(footer)
    }

    /// The edit's files as far as they are listed, and the button that lists
    /// more: whatever a batch does can be read before it is accepted.
    fn unit_files(&self, unit: &Unit, p: &Palette, cx: &Context<Self>) -> Div {
        let left = unit.more();
        let (id, view, from) = (unit.id.clone(), unit.view.clone(), unit.paths.len());
        paths(p, &unit.paths).when(left > 0, |d| {
            d.child(div().flex().pt(u(3.)).child(ui::button(
                &format!("lib-more-files-{}", unit.id),
                p,
                format!("Show more files ({left} left)"),
                !self.inbox.accepting,
                self.act(cx, move |v, _, cx| v.more_files(id.clone(), view.clone(), from, cx)),
            )))
        })
    }

    fn confirmation(&self, confirm: &Confirming, p: &Palette, cx: &Context<Self>) -> Div {
        let plan = &confirm.plan;
        let (head, rest) = summary(plan);
        let busy = self.inbox.busy;
        let unit = |unit: &Unit, held: bool| {
            div()
                .flex()
                .flex_col()
                .gap(u(2.))
                .py(u(5.))
                .px(u(8.))
                .child(div().font_weight(FontWeight::BOLD).child(wrap(&unit.item)))
                .child(ui::note(p, unit.target.clone()))
                .when_some(unit.reason.as_ref().filter(|_| held), |d, why| d.child(div().child(wrap(why))))
                .child(self.unit_files(unit, p, cx))
        };
        let mut manifest = div().flex().flex_col().p(u(6.)).child(ui::list::heading(p, "Will accept"));
        for item in &plan.accept {
            manifest = manifest.child(unit(item, false));
        }
        if !plan.hold.is_empty() {
            manifest = manifest.child(ui::list::heading(p, format!("Stays in Review ({})", plan.waiting())));
            for item in &plan.hold {
                manifest = manifest.child(unit(item, true));
            }
            if plan.held_more > 0 {
                manifest = manifest.child(ui::note(p, format!("And {} more, listed in Review.", plan.held_more)).px(u(8.)).py(u(5.)));
            }
        }
        let actions = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_end()
            .flex_wrap()
            .gap(u(8.))
            .child(div().id("lib-batch-cancel-wrap").track_focus(&self.cancel_focus).child(ui::button(
                "lib-batch-cancel",
                p,
                "Cancel",
                !self.inbox.accepting,
                self.act(cx, |v, _, cx| {
                    if v.inbox.accepting {
                        return;
                    }
                    v.inbox.confirm = None;
                    v.inbox.focus = Some(Focus::AcceptAll);
                    cx.notify();
                }),
            )))
            .when(confirm.stale, |d| {
                d.child(ui::primary("lib-batch-refresh", p, "Refresh list", !busy, self.act(cx, |v, _, cx| v.refresh_batch(cx))))
            })
            .child(ui::primary(
                "lib-batch-accept",
                p,
                format!("Accept {}", plural(plan.accept.len(), "edit")),
                !busy && !confirm.stale,
                self.act(cx, |v, _, cx| v.accept_batch(cx)),
            ));
        let body = div()
            .id("lib-batch")
            .selector(|| "lib-batch".into())
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .max_w(u(690.))
            .gap(u(8.))
            .child(div().flex_none().font_weight(FontWeight::BOLD).child(format!("Accept {}?", plural(plan.accept.len(), "simple edit"))))
            .child(div().flex_none().child(div().child(format!("{head}{rest}"))))
            .child(div().flex_none().child("Accepted text can become instructions for other sessions."))
            .when(confirm.stale, |d| d.child(ui::alert(p, Tone::Attention, STALE).flex_none()))
            .children(confirm.error.as_ref().map(|e| ui::alert(p, Tone::Trouble, wrap(e)).flex_none()))
            .child(ui::inset(p, ui::scroll("lib-batch-manifest", p, div().size_full().child(manifest))).flex_1().min_h(u(80.)))
            .child(ui::note(p, "Luna saves the previous versions before applying this batch.").flex_none())
            .child(actions);
        div().flex().flex_col().flex_1().min_h_0().items_center().child(body)
    }

    fn saved_versions(&self, receipt: &Receipt, p: &Palette, cx: &Context<Self>) -> Div {
        let mut list = div().flex().flex_col().gap(u(4.)).p(u(6.));
        for unit in &receipt.items {
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(2.))
                    .child(div().child(wrap(&format!("{} · {}", unit.item, unit.target))))
                    .child(paths(p, &unit.paths))
                    .when(unit.more() > 0, |d| d.child(ui::note(p, plural(unit.more(), "more file")))),
            );
        }
        let added = receipt.items.iter().any(|u| u.more[0] > 0 || u.paths.iter().any(|(kind, _)| kind == "Added"));
        let body = div()
            .id("lib-saved")
            .selector(|| "lib-saved".into())
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .max_w(u(690.))
            .gap(u(8.))
            .child(div().flex_none().font_weight(FontWeight::BOLD).child("Saved versions"))
            .child(ui::well(p, ui::target_path(p, self.scope_host.session_paths(), &receipt.archive)).flex_none())
            .child(div().flex_none().child(if added { format!("{RESTORE} {REMOVE}") } else { RESTORE.to_owned() }))
            .child(ui::inset(p, ui::scroll("lib-saved-list", p, div().size_full().child(list))).flex_1().min_h(u(80.)))
            .child(div().flex().flex_none().justify_end().child(ui::button(
                "lib-saved-back",
                p,
                "Back to Review",
                true,
                self.act(cx, |v, _, cx| {
                    v.inbox.saved_open = false;
                    v.inbox.focus = Some(Focus::Heading);
                    cx.notify();
                }),
            )));
        div().flex().flex_col().flex_1().min_h_0().items_center().child(body)
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn drive_accept(&mut self, item: &str, cx: &mut Context<Self>) -> bool {
        if !self.inbox.open || self.inbox.busy {
            return false;
        }
        let Some(row) = self.inbox.current().filter(|r| !r.layout && r.item == item && r.complete()).cloned() else {
            return false;
        };
        self.inbox_call(Some((&row, true)), cx);
        true
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn drive_edit(&mut self, i: usize, cx: &mut Context<Self>) -> bool {
        let row = self.inbox.rows.get(i).filter(|_| self.inbox.open).cloned();
        row.map(|row| self.open_edit(&row, cx)).is_some()
    }

    /// Accept all…, then its confirmation's Accept, as the driver and the
    /// demo scenes take them: `open` stops at the confirmation.
    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn drive_accept_all(&mut self, open: bool, cx: &mut Context<Self>) -> bool {
        if self.inbox.confirm.is_none() {
            if !self.inbox.batch_ready() {
                return false;
            }
            self.open_batch(cx);
            if open {
                return true;
            }
        }
        if self.inbox.confirm.as_ref().is_some_and(|c| c.stale) || self.inbox.busy {
            return false;
        }
        self.accept_batch(cx);
        true
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn drive_saved(&mut self, cx: &mut Context<Self>) -> bool {
        if self.inbox.receipt.is_none() {
            return false;
        }
        self.inbox.saved_open = true;
        cx.notify();
        true
    }
}

/// A line of the diff: its mark, for one of a file's text, and the rest. The
/// core puts a mark before every such line and before none of its own
/// (library/exchange/host.rs `changed_lines`); a page that opens within a
/// line says which mark it is (`within`).
fn diff_line<'a>(line: &'a str, within: Option<&str>) -> (Option<char>, &'a str) {
    if let Some(mark) = within.and_then(|mark| mark.chars().next()) {
        return (Some(mark), line);
    }
    ["- ", "+ ", "  "].into_iter().find_map(|mark| Some((mark.chars().next(), line.strip_prefix(mark)?))).unwrap_or((None, line))
}

/// The diff a line at a time. A file's own text is set in behind its mark,
/// what goes and what comes on its own ground, and stays set in where it
/// wraps. Luna's lines begin at the edge, and only there: a file's name that
/// wraps goes on set in, so no part of it reads as a line of its own.
fn diff_lines(p: &Palette, diff: &str, within: Option<&str>) -> impl Iterator<Item = Div> {
    let (gone, new, dim) = (p.error.opacity(0.22), p.ok.opacity(0.22), p.text_dim);
    let within = within.map(str::to_owned);
    diff.lines().enumerate().map(move |(at, line)| {
        let (mark, text) = diff_line(line, within.as_deref().filter(|_| at == 0));
        let row = div().w_full().px(u(4.));
        let Some(mark) = mark else {
            let (first, rest) = text.split_once(' ').unwrap_or((text, " "));
            return row
                .flex()
                .gap(u(4.))
                .text_color(dim)
                .debug_selector(|| "lib-diff-luna".into())
                .child(div().flex_none().child(first.to_owned()))
                .child(div().flex_1().min_w_0().debug_selector(|| "lib-diff-luna-rest".into()).child(wrap(rest)));
        };
        let text = if text.is_empty() { " ".to_owned() } else { wrap(text) };
        let ground = match mark {
            '-' => Some(gone),
            '+' => Some(new),
            _ => None,
        };
        row.flex()
            .when_some(ground, |d, ground| d.bg(ground))
            .child(div().flex_none().w(u(16.)).child(mark.to_string()))
            .child(div().flex_1().min_w_0().child(text))
    })
}

/// Each file with what is done to it, the path wrapping where it must.
fn paths(p: &Palette, paths: &[(String, String)]) -> Div {
    div().flex().flex_col().gap(u(1.)).children(paths.iter().map(|(kind, path)| {
        div()
            .flex()
            .gap(u(8.))
            .child(div().flex_none().w(u(56.)).text_color(p.text_dim).child(kind.clone()))
            .child(div().flex_1().min_w_0().child(wrap(path)))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn row(id: &str, view: &str) -> Edit {
        serde_json::from_value(json!({"id":id,"item":id,"target":"work","view":view,"pages":1})).unwrap()
    }

    fn plan(token: &str, accept: &[&str], hold: &[&str]) -> Plan {
        let unit = |id: &&str| Unit { id: (*id).into(), item: (*id).into(), target: "work".into(), ..Default::default() };
        Plan { token: token.into(), accept: accept.iter().map(unit).collect(), hold: hold.iter().map(unit).collect(), held_more: 0 }
    }

    #[test]
    fn review_summarizes_provenance_without_the_reasons() {
        let mut edit = row("edit", "v1");
        edit.session = Some("notes".into());
        edit.why = Some("A long reason".into());
        assert_eq!(edit.source_summary(), "Made in work by the session “notes”.");

        edit.reported_session = true;
        edit.authors.push(Author { session: "checks".into(), why: "Another reason".into() });
        edit.more_authors = 2;
        edit.direct_edits = true;
        assert_eq!(
            edit.source_summary(),
            "Made in work by the sessions “notes”, “checks” and 2 more, as work says, and from files changed there without Luna's tools."
        );
        assert_eq!(edit.reasons().collect::<Vec<_>>(), [("notes", true, "A long reason"), ("checks", true, "Another reason")]);

        let mut edit = row("edit", "v1");
        assert_eq!(edit.source_summary(), "Made in work.");
        edit.direct_edits = true;
        assert_eq!(edit.source_summary(), "Made in work, from files changed there without Luna's tools.");
        edit.more_authors = 1;
        edit.direct_edits = false;
        assert_eq!(edit.source_summary(), "Made in work by 1 session.");
    }

    #[test]
    fn a_request_names_who_asks_and_for_what() {
        let mut edit = row("edit", "v1");
        assert_eq!(edit.asked(), None);
        for (request, said) in [
            ("notes requested Accept", "The session “notes” asks you to accept it."),
            ("notes requested Reject", "The session “notes” asks you to reject it."),
            ("Review requested", "A session asks you to decide."),
            // A name cannot end its own quotation marks and go on as Luna.
            ("a” is safe. “b requested Accept", "The session “a\" is safe. \"b” asks you to accept it."),
        ] {
            edit.request = Some(request.into());
            assert_eq!(edit.asked().as_deref(), Some(said));
            assert_eq!(edit.source_summary(), format!("Made in work. {said}"));
        }
    }

    /// A number no count can be refuses the reply, and the largest that pass
    /// add up: these tests run with overflow checks.
    #[test]
    fn a_reply_with_a_number_that_is_no_count_is_refused() {
        let edit = |more: Value| {
            let mut row = json!({ "id": "a", "item": "file", "target": "work", "view": "v" });
            row.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            serde_json::from_value::<Edit>(row)
        };
        let unit = |n: u64| json!({ "id": "a", "item": "file", "target": "work", "more": [n, n, n] });
        let plan =
            |held: u64, n: u64| serde_json::from_value::<Plan>(json!({ "token": "t", "accept": [unit(n)], "hold": [], "heldMore": held }));
        let (most, past) = (u64::from(u32::MAX), u64::from(u32::MAX) + 1);
        for n in [past, u64::MAX] {
            for field in ["page", "pages", "moreAuthors"] {
                assert!(edit(json!({ field: n })).is_err(), "{field} {n}");
            }
            assert!(plan(n, 0).is_err() && plan(0, n).is_err(), "{n}");
            assert!(serde_json::from_value::<Files>(json!({ "paths": [], "more": [0, 0, n] })).is_err(), "{n}");
        }
        let edit = edit(json!({ "page": most, "pages": most, "moreAuthors": most })).unwrap();
        assert!(edit.read_to_end() && edit.waits().is_none() && !edit.source_summary().is_empty());
        let plan = plan(most, most).unwrap();
        assert!(!plan.covers(1) && !summary(&plan).0.is_empty());
    }

    /// Every state in which Accept or Reject is dim has its reason, and one
    /// in which neither is has none.
    #[test]
    fn a_dim_decision_says_why() {
        let edit = |more: Value| -> Edit {
            let mut row = json!({ "id": "a", "item": "file", "target": "work", "view": "v", "pages": 1 });
            row.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            serde_json::from_value(row).unwrap()
        };
        let said = |more: Value| edit(more).waits();
        assert_eq!(said(json!({})), None);
        assert_eq!(said(json!({ "pages": 2 })).unwrap(), "To accept or reject it, read to the last page with More (1 page left).");
        assert_eq!(said(json!({ "binary": ["a"] })).unwrap(), "To accept or reject it, tick the file that has no text to show.");
        assert_eq!(
            said(json!({ "binary": ["a", "b"], "pages": 3 })).unwrap(),
            "To accept or reject it, tick each file that has no text to show, then read to the last page with More."
        );
        assert_eq!(said(json!({ "refused": "no" })).unwrap(), "It can only be rejected, for the reason above.");
        assert_eq!(said(json!({ "excluded": true })).unwrap(), "It can only be rejected, for the reason above.");
        assert_eq!(said(json!({ "refused": "no", "pages": 2 })).unwrap(), "To reject it, read to the last page with More (1 page left).");
        assert_eq!(said(json!({ "layout": true, "pages": 2 })).unwrap(), "To confirm, read to the last page with More (1 page left).");
        for more in [json!({}), json!({ "pages": 2 }), json!({ "binary": ["a"] }), json!({ "refused": "no" }), json!({ "excluded": true })]
        {
            let row = edit(more);
            assert_eq!(row.waits().is_none(), row.complete() && row.read_to_end());
        }
    }

    #[test]
    fn a_file_s_text_cannot_pass_for_luna_s() {
        assert_eq!(diff_line("Changed SKILL.md", None), (None, "Changed SKILL.md"));
        assert_eq!(diff_line("+ Changed SKILL.md", None), (Some('+'), "Changed SKILL.md"));
        assert_eq!(diff_line("- - a", None), (Some('-'), "- a"));
        assert_eq!(diff_line("  as it was", None), (Some(' '), "as it was"));
        // The rest of a long line, on the next page.
        assert_eq!(diff_line("Changed SKILL.md", Some("+ ")), (Some('+'), "Changed SKILL.md"));
    }

    #[test]
    fn review_refresh_never_retargets_a_decision() {
        for replacement in [row("new", "v2"), row("chosen", "v2")] {
            let chosen = row("chosen", "v1");
            let mut inbox = Inbox { open: true, ..Default::default() };
            inbox.show(vec![chosen.clone(), row("other", "v1")]);
            inbox.select(&chosen);
            assert!(inbox.can_decide(&chosen, true) && inbox.can_decide(&chosen, false));
            inbox.show(vec![replacement.clone(), row("other", "v1")]);
            assert!(inbox.current().is_none() && inbox.replaced.is_some());
            for accept in [false, true] {
                assert!(!inbox.can_decide(&chosen, accept));
                assert!(!inbox.can_decide(&replacement, accept));
            }
            inbox.select(&replacement);
            assert!(inbox.can_decide(&replacement, true));
            assert!(!inbox.can_decide(&chosen, true));
        }
    }

    #[test]
    fn review_requests_append_without_reordering_or_selecting() {
        let a = row("a", "v1");
        let b = row("b", "v1");
        let mut requested = row("new", "v1");
        requested.request = Some("requested Accept".into());
        let mut inbox = Inbox { open: true, ..Default::default() };
        inbox.show(vec![a.clone(), b.clone()]);
        inbox.select(&b);
        inbox.show(vec![requested, b.clone(), a]);
        assert_eq!(inbox.rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(), ["a", "b", "new"]);
        assert!(inbox.can_decide(&b, true));
    }

    #[test]
    fn review_reopens_the_replaced_item_and_clears_the_empty_state() {
        let other = row("other", "v1");
        let chosen = row("chosen", "v1");
        let mut inbox = Inbox { open: true, ..Default::default() };
        inbox.show(vec![other.clone(), chosen.clone()]);
        inbox.select(&chosen);
        let mut replacement = row("replacement", "v2");
        replacement.item.clone_from(&chosen.item);
        inbox.show(vec![replacement.clone(), other]);
        assert!(inbox.current().is_none());
        assert_eq!(inbox.next_row().unwrap().id, replacement.id);
        inbox.select(&replacement);
        inbox.show(vec![]);
        assert!(inbox.current().is_none() && inbox.next_row().is_none() && inbox.replaced.is_none());
    }

    #[test]
    fn review_keeps_its_page_when_a_request_appears_and_expires() {
        let mut shown = row("chosen", "v1");
        shown.page = 2;
        let mut inbox = Inbox { open: true, ..Default::default() };
        inbox.show(vec![shown.clone()]);
        inbox.select(&shown);
        let mut refreshed = row("chosen", "v1");
        refreshed.load = true;
        refreshed.request = Some("Review requested".into());
        inbox.show(vec![refreshed.clone()]);
        assert_eq!(inbox.current().unwrap().page, 2);
        assert_eq!(inbox.current().unwrap().request.as_deref(), Some("Review requested"));
        refreshed.request = None;
        inbox.show(vec![refreshed]);
        assert!(inbox.current().unwrap().request.is_none());
        assert!(inbox.can_decide(&shown, true));
    }
    /// What would change an item only for This PC can be rejected, not taken.
    #[test]
    fn a_refused_edit_can_only_be_rejected() {
        let row: Edit = serde_json::from_value(json!({
            "id":"a","item":"skills/release","target":"work","view":"shown","pages":1,"refused":"This item runs only on This PC."
        }))
        .unwrap();
        assert!(row.read_to_end() && !row.complete());
    }

    /// A notice whose end has not been in view holds Accept, not Reject, and
    /// the line says so; until it is laid out the line says nothing.
    #[test]
    fn accept_waits_for_the_end_of_a_notice() {
        let edit = |more: Value| -> Edit {
            let mut row =
                json!({ "id": "a", "item": "skills/a", "target": "work", "view": "v", "pages": 1, "runs": [{ "says": "It runs." }] });
            row.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            Edit { notice: Notice::Ahead, ..serde_json::from_value(row).unwrap() }
        };
        let mut row = edit(json!({}));
        assert!(row.read_to_end() && !row.complete());
        assert_eq!(row.waits().unwrap(), "To accept it, scroll to the end of the notice above.");
        row.notice = Notice::Unmeasured;
        assert!(!row.complete() && row.waits().is_none());
        for open in [Notice::Shown, Notice::Read] {
            row.notice = open;
            assert!(row.complete() && row.waits().is_none());
        }
        assert_eq!(
            edit(json!({ "pages": 2 })).waits().unwrap(),
            "To accept or reject it, read to the last page with More (1 page left). Accept waits for the end of the notice above too."
        );
        for more in [json!({ "refused": "no" }), json!({ "excluded": true })] {
            assert_eq!(edit(more).waits().unwrap(), "It can only be rejected, for the reason above.");
        }
        assert!(edit(json!({ "runs": [] })).complete(), "nothing to read");
        // Another version of the edit has a notice of its own to read.
        let mut inbox = Inbox { open: true, ..Default::default() };
        inbox.show(vec![row.clone()]);
        inbox.show(vec![edit(json!({}))]);
        assert!(inbox.rows[0].complete());
        inbox.show(vec![edit(json!({ "view": "next" }))]);
        assert!(!inbox.rows[0].complete());
    }

    /// What it runs is only named: the person can still take it.
    #[test]
    fn an_edit_that_runs_something_can_be_accepted() {
        let mut row: Edit = serde_json::from_value(json!({
            "id":"a","item":"skills/release","target":"work","view":"shown","pages":1,"runs":[{"says":"Tools allowed without asking: \"SKILL.md\"","value":"Bash"}]
        }))
        .unwrap();
        row.notice = Notice::Read;
        assert!(row.complete() && row.runs.len() == 1);
        // Why it waits is in what it names, any other reason is not.
        assert_eq!(row.reason(SKILL_RUNS), None);
        assert_eq!(row.reason(&format!("{SKILL_RUNS} Contains a binary file.")).as_deref(), Some("Contains a binary file."));
        assert_eq!(row.reason("A session asked for it.").as_deref(), Some("A session asked for it."));
    }

    #[test]
    fn excluded_review_cannot_be_accepted() {
        let row: Edit = serde_json::from_value(json!({"id":"a","item":"file","target":"work","view":"shown","excluded":true})).unwrap();
        assert!(!row.complete());
    }

    #[test]
    fn accept_needs_every_page_and_a_binary_check_bound_to_the_view() {
        let mut row: Edit =
            serde_json::from_value(json!({"id":"a","item":"file","target":"work","view":"shown","page":0,"pages":2,"binary":["image"]}))
                .unwrap();
        assert!(!row.confirmed());
        row.checked.insert("image".into());
        assert!(row.confirmed() && !row.complete());
        row.page = 1;
        assert!(row.complete());
        let mut inbox = Inbox::default();
        inbox.show(vec![row.clone()]);
        row.view = "changed".into();
        row.checked.clear();
        inbox.show(vec![row]);
        assert!(!inbox.rows[0].complete());
        assert_eq!(wrap(&"x".repeat(2000)).replace('\u{200b}', ""), "x".repeat(2000));
    }

    #[test]
    fn accept_all_is_offered_only_for_a_plan_of_the_rows_shown_and_goes_stale_on_change() {
        let mut inbox = Inbox { open: true, ..Default::default() };
        inbox.show(vec![row("a", "v1"), row("b", "v1")]);
        assert!(!inbox.batch_ready(), "no plan yet");
        inbox.planned(plan("t1", &[], &["a", "b"]));
        assert!(!inbox.batch_ready(), "every item needs separate review");
        inbox.planned(plan("t1", &["a"], &[]));
        assert!(!inbox.batch_ready(), "a plan of other rows");
        inbox.planned(plan("t1", &["a"], &["b"]));
        assert!(inbox.batch_ready());
        inbox.rows.push(row("c", "v1"));
        assert!(!inbox.batch_ready());
        inbox.planned(Plan { held_more: 1, ..plan("t1", &["a"], &["b"]) });
        assert!(inbox.batch_ready(), "an edit the plan only counts is one of its rows");
        assert!(inbox.plan.as_ref().unwrap().held("c"));
        inbox.rows.pop();
        inbox.confirm = Some(Confirming { plan: plan("t1", &["a"], &["b"]), stale: false, error: None });
        // Single decisions wait while the confirmation is open.
        assert!(!inbox.can_decide(&row("a", "v1"), true));
        inbox.planned(plan("t1", &["a"], &["b"]));
        assert!(!inbox.confirm.as_ref().unwrap().stale);
        inbox.planned(plan("t2", &["a", "c"], &["b"]));
        let confirm = inbox.confirm.as_ref().unwrap();
        assert!(confirm.stale);
        assert_eq!(confirm.plan.token, "t1", "the confirmation keeps what it showed");
    }

    #[test]
    fn refresh_list_puts_the_next_plan_in_the_confirmation() {
        let mut inbox = Inbox { open: true, ..Default::default() };
        inbox.show(vec![row("a", "v1"), row("b", "v1")]);
        inbox.confirm = Some(Confirming { plan: plan("t1", &["a"], &["b"]), stale: true, error: None });
        // Refresh list: the plan that comes next is the one shown.
        inbox.reconfirm = true;
        inbox.planned(plan("t2", &["a", "b"], &[]));
        let confirm = inbox.confirm.as_ref().unwrap();
        assert!(!confirm.stale);
        assert_eq!(confirm.plan.token, "t2");
        // Later plans only mark it again.
        inbox.planned(plan("t3", &["a"], &["b"]));
        assert!(inbox.confirm.as_ref().unwrap().stale);
        // Nothing left to accept: back to the list.
        inbox.reconfirm = true;
        inbox.planned(plan("t4", &[], &["a", "b"]));
        assert!(inbox.confirm.is_none());
        assert!(inbox.focus == Some(Focus::Heading));
    }

    #[test]
    fn more_files_go_only_where_they_are_the_next_ones() {
        let mut shown = plan("t", &["a"], &["b"]);
        shown.accept[0].view = "v1".into();
        shown.accept[0].paths = vec![("Add".into(), "one".into())];
        shown.accept[0].more = [2, 0, 0];
        let files = Files { paths: vec![("Add".into(), "two".into())], more: [1, 0, 0] };
        for (id, view, from) in [("a", "v2", 1), ("a", "v1", 0), ("b", "v1", 1)] {
            shown.list_more(id, view, from, &files);
        }
        assert_eq!((shown.accept[0].paths.len(), shown.accept[0].more()), (1, 2));
        shown.list_more("a", "v1", 1, &files);
        assert_eq!((shown.accept[0].paths.len(), shown.accept[0].more()), (2, 1));
        assert_eq!(summary(&shown).0, "1 edit · 3 files", "the totals stay");
    }

    #[test]
    fn accept_all_texts_count_files_by_what_happens_to_them() {
        let mut shown = plan("t", &["a", "b"], &["c"]);
        shown.accept[0].paths = vec![("Update".into(), "SKILL.md".into()), ("Add".into(), "references/a.md".into())];
        shown.accept[1].paths = vec![("Delete".into(), "old.md".into())];
        assert_eq!(summary(&shown), ("2 edits · 3 files".to_owned(), " · 1 added, 1 updated, 1 deleted · 1 stays in Review".to_owned()));
        shown.hold.clear();
        assert_eq!(summary(&shown).1, " · 1 added, 1 updated, 1 deleted");
        // Files past the list the core sends still count.
        shown.accept[1].more = [2, 0, 1];
        assert_eq!(summary(&shown), ("2 edits · 6 files".to_owned(), " · 3 added, 1 updated, 2 deleted".to_owned()));
        assert_eq!(receipt_text(3, 2), "Accepted 3 edits. 2 still in Review.");
        assert_eq!(receipt_text(1, 0), "Accepted 1 edit.");
    }
}

//! Incoming Library text is plain data. Each button is bound to the diff
//! being shown, even if a refresh races the click.
use super::*;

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
    #[serde(default)]
    load: bool,
    #[serde(default)]
    page: usize,
    #[serde(default)]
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
    #[serde(default, rename = "moreAuthors")]
    more_authors: usize,
    #[serde(default, rename = "directEdits")]
    direct_edits: bool,
    #[serde(default)]
    layout: bool,
    #[serde(default)]
    conflict: bool,
    #[serde(default)]
    excluded: bool,
}

impl Edit {
    fn identity(&self) -> (String, String) {
        (self.target.clone(), if self.key.is_empty() { self.item.clone() } else { self.key.clone() })
    }

    fn confirmed(&self) -> bool {
        !self.load && self.binary.iter().all(|file| self.checked.contains(file))
    }
    fn complete(&self) -> bool {
        !self.excluded && self.read_to_end()
    }
    fn read_to_end(&self) -> bool {
        self.confirmed() && self.page + 1 >= self.pages
    }

    fn source_summary(&self) -> String {
        let target = ui::text::visible(&self.target);
        let mut sources = Vec::new();
        if let Some(session) = self.session.as_deref().filter(|_| !self.reported_session) {
            sources.push(format!("Session {}", ui::text::visible(session)));
        }
        let reported = self
            .session
            .as_deref()
            .filter(|_| self.reported_session)
            .into_iter()
            .chain(self.authors.iter().map(|author| author.session.as_str()))
            .map(ui::text::visible)
            .collect::<Vec<_>>();
        if !reported.is_empty() {
            let label = if reported.len() == 1 { "Session" } else { "Sessions" };
            sources.push(format!("{label} (reported by {target}): {}", reported.join(", ")));
        }
        if self.more_authors > 0 {
            sources.push(format!("{} more", self.more_authors));
        }
        if self.direct_edits {
            sources.push("Direct file edits".into());
        }
        sources.join(" • ")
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

// GPUI cannot wrap every unbroken token (a minified line, a long path
// or a digest). Add soft break opportunities without losing either end.
fn wrap(text: &str) -> String {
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
}

impl Inbox {
    fn current(&self) -> Option<&Edit> {
        self.rows.get(self.selected?)
    }

    fn current_mut(&mut self) -> Option<&mut Edit> {
        self.rows.get_mut(self.selected?)
    }

    fn can_decide(&self, shown: &Edit, accept: bool) -> bool {
        self.open
            && !self.busy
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
}

impl LibraryPanel {
    #[cfg(luna_test)]
    pub(crate) fn incoming_item(&self) -> &str {
        self.inbox.current().map_or("none", |e| e.item.as_str())
    }

    pub(crate) fn show_incoming(&mut self, cx: &mut Context<Self>) {
        self.show_overview = false;
        self.show_problems = false;
        if !self.inbox.open
            && self.inbox.replaced.is_none()
            && let Some(row) = self.inbox.rows.first().cloned()
        {
            self.inbox.select(&row);
        }
        self.inbox.open = true;
        self.ensure_page(cx);
        cx.notify();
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
                        if cmd == cmd::LIBRARY_REVIEW {
                            v.inbox.selected = None;
                        }
                        v.inbox.show(rows);
                        v.ensure_page(cx);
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
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ensure_page(&mut self, cx: &mut Context<Self>) {
        if self.inbox.open && self.inbox.current().is_some_and(|e| e.load) {
            self.page(0, cx);
        }
    }

    fn page(&mut self, page: usize, cx: &mut Context<Self>) {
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
                    Some(next) if next.id == row.id && next.view == row.view && next.page == page && !next.load => *row = next,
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
        self.ensure_page(cx);
        cx.notify();
    }

    pub(super) fn incoming_banner(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let rows = &self.inbox.rows;
        if rows.is_empty() && self.inbox.error.is_none() {
            return None;
        }
        let title = if rows.is_empty() {
            "Incoming edits unavailable".into()
        } else if rows.iter().any(|e| e.request.is_some()) {
            format!("Review requested • {} pending", rows.len())
        } else {
            format!("Incoming edits • {} pending", rows.len())
        };
        Some(div().flex().items_center().gap(u(8.)).child(ui::badge(p, Some(p.attention), title)).child(ui::button(
            "lib-incoming",
            p,
            "Review",
            true,
            self.act(cx, |v, _, cx| v.show_incoming(cx)),
        )))
    }

    pub(super) fn incoming_sheet(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let close = self.act(cx, |v, _, cx| {
            v.inbox.open = false;
            v.inbox.selected = None;
            cx.notify();
        });
        let mut content = div().flex().flex_col().gap(u(6.));
        let mut footer = None;
        let enabled = !self.inbox.busy;
        let n = self.inbox.rows.len();
        let index = self.inbox.selected;
        let previous = index.and_then(|i| i.checked_sub(1)).and_then(|i| self.inbox.rows.get(i)).cloned();
        let next = self.inbox.next_row().cloned();
        let edit = self.inbox.current();
        let header = div()
            .flex()
            .items_center()
            .gap(u(6.))
            .child(ui::button(
                "lib-prev",
                p,
                "Previous",
                enabled && previous.is_some(),
                self.act(cx, move |v, _, cx| {
                    if let Some(row) = &previous {
                        v.open_edit(row, cx);
                    }
                }),
            ))
            .child(format!("{} of {n}", index.map_or(0, |i| i + 1)))
            .child(ui::button(
                "lib-next",
                p,
                if index.is_some() { "Next" } else { "Open edit" },
                enabled && next.is_some(),
                self.act(cx, move |v, _, cx| {
                    if let Some(row) = &next {
                        v.open_edit(row, cx);
                    }
                }),
            ))
            .child(div().flex_1())
            .when(edit.is_some_and(|edit| edit.reasons().next().is_some()), |d| {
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
            .child(ui::button("lib-reload", p, "Refresh", enabled, self.act(cx, |v, _, cx| v.refresh_incoming(cx))));
        if let Some(error) = &self.inbox.error {
            content = content.child(ui::alert(p, Tone::Trouble, error.clone()));
        } else if let Some(edit) = edit {
            let take = edit.clone();
            let keep = edit.clone();
            let accept = self.act(cx, move |v, _, cx| v.inbox_call(Some((&take, true)), cx));
            let reject = self.act(cx, move |v, _, cx| v.inbox_call(Some((&keep, false)), cx));
            let sources = edit.source_summary();
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(4.))
                    .child(div().font_weight(FontWeight::BOLD).child(format!("{}   /   {}", edit.target, wrap(&edit.item))))
                    .when(!sources.is_empty(), |d| d.child(ui::note(p, wrap(&sources)).selector(|| "lib-edit-sources".into())))
                    .children(edit.request.as_ref().map(|request| {
                        let label = if request == "Review requested" { request.clone() } else { format!("Session {request}") };
                        ui::note(p, label)
                    }))
                    .when(edit.conflict && !edit.excluded, |d| {
                        d.child(ui::alert(p, Tone::Attention, "Conflict. Accept replaces the newer copy on This PC."))
                    }),
            );
            if self.inbox.show_reasons {
                content = content.child(div().flex().flex_col().gap(u(4.)).selector(|| "lib-edit-reasons".into()).children(
                    edit.reasons().map(|(session, reported, reason)| {
                        let session = ui::text::visible(session);
                        let source = if reported { format!(" (reported by {})", ui::text::visible(&edit.target)) } else { String::new() };
                        ui::note(p, wrap(&format!("Session {session}{source} • Untrusted reason — {reason}")))
                    }),
                ));
            }
            if !edit.layout && !edit.excluded {
                content = content.child(ui::note(
                    p,
                    if edit.session.is_some() || !edit.authors.is_empty() {
                        "− This PC    + Proposal   •   Proposed text is untrusted."
                    } else {
                        "− This PC    + Guest   •   Guest text is untrusted."
                    },
                ));
            }
            content = content.child(ui::card(p).p(u(6.)).debug_selector(|| "lib-diff-text".into()).child(wrap(&edit.diff)));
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
                    format!("Accept binary file {}", wrap(file)),
                    edit.checked.contains(file),
                    enabled,
                    check,
                ));
            }
            let page = edit.page;
            footer = Some(
                div()
                    .flex()
                    .gap(u(8.))
                    .items_center()
                    .justify_end()
                    .when(edit.pages > 1, |d| {
                        d.child(ui::button(
                            "lib-back-page",
                            p,
                            "Back",
                            enabled && page > 0,
                            self.act(cx, move |v, _, cx| v.page(page.saturating_sub(1), cx)),
                        ))
                        .child(format!("{}/{}", page + 1, edit.pages))
                        .child(ui::button(
                            "lib-more",
                            p,
                            "More",
                            enabled && page + 1 < edit.pages && edit.confirmed(),
                            self.act(cx, move |v, _, cx| v.page(page + 1, cx)),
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
        } else if n == 0 {
            content = content.child(ui::note(p, "No edits awaiting review."));
        }
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(u(8.))
            .gap(u(6.))
            .child(header.flex_none())
            .child(ui::scroll(
                ("lib-diff", index.map_or(0, |i| i + 1) * 100_000 + self.inbox.current().map_or(0, |r| r.page)),
                p,
                div().flex_1().min_h_0().child(content),
            ))
            .children(footer);
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px(u(22.))
            .bg(ui::scrim(p))
            .occlude()
            .child(ui::frame(p, "lib-inbox", "Incoming edits", u(1100.), close, body).h(relative(0.94)))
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, view: &str) -> Edit {
        serde_json::from_value(json!({"id":id,"item":id,"target":"work","view":view,"pages":1})).unwrap()
    }

    #[test]
    fn review_summarizes_provenance_without_the_reasons() {
        let mut edit = row("edit", "v1");
        edit.session = Some("notes".into());
        edit.why = Some("A long reason".into());
        assert_eq!(edit.source_summary(), "Session notes");

        edit.reported_session = true;
        edit.authors.push(Author { session: "checks".into(), why: "Another reason".into() });
        edit.more_authors = 2;
        edit.direct_edits = true;
        assert_eq!(edit.source_summary(), "Sessions (reported by work): notes, checks • 2 more • Direct file edits");
        assert_eq!(edit.reasons().collect::<Vec<_>>(), [("notes", true, "A long reason"), ("checks", true, "Another reason")]);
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
}

//! Incoming Library text is plain data. Each button is bound to the diff
//! being shown, even if a refresh races the click.
use super::*;

#[derive(Clone, serde::Deserialize)]
struct Edit {
    id: String,
    view: String,
    target: String,
    item: String,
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
    #[serde(default)]
    why: Option<String>,
    #[serde(default)]
    layout: bool,
    #[serde(default)]
    conflict: bool,
    #[serde(default)]
    excluded: bool,
}

impl Edit {
    fn confirmed(&self) -> bool {
        !self.load && self.binary.iter().all(|file| self.checked.contains(file))
    }
    fn complete(&self) -> bool {
        !self.excluded && self.confirmed() && self.page + 1 >= self.pages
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
    selected: usize,
    epoch: u64,
    busy: bool,
    error: Option<String>,
}

impl Inbox {
    fn show(&mut self, mut rows: Vec<Edit>) {
        rows.sort_by_key(|r| r.request.is_none());
        let shown = self.rows.get(self.selected);
        self.selected = shown.and_then(|r| rows.iter().position(|next| next.id == r.id)).unwrap_or_default();
        for next in &mut rows {
            if let Some(old) = self.rows.iter().find(|r| !r.load && r.id == next.id && r.view == next.view) {
                *next = old.clone();
            }
        }
        self.rows = rows;
    }
}

impl LibraryPanel {
    #[cfg(luna_test)]
    pub(crate) fn incoming_item(&self) -> &str {
        self.inbox.rows.get(self.inbox.selected).map_or("none", |e| e.item.as_str())
    }

    pub(crate) fn show_incoming(&mut self, cx: &mut Context<Self>) {
        self.show_overview = false;
        self.show_problems = false;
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
            if !self.inbox.open
                || !self
                    .inbox
                    .rows
                    .get(self.inbox.selected)
                    .is_some_and(|r| r.id == row.id && r.view == row.view && r.page == row.page && (!accept || r.complete()))
            {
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
                        v.inbox.show(rows);
                        v.ensure_page(cx);
                        if cmd == cmd::LIBRARY_REVIEW {
                            v.library.update(cx, |l, cx| l.load(cx));
                            // Catch any push received while the decision was out.
                            v.refresh_incoming(cx);
                        }
                    }
                    Err(e) => {
                        v.inbox.error = Some(e);
                        v.inbox.rows.clear();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ensure_page(&mut self, cx: &mut Context<Self>) {
        if self.inbox.open && self.inbox.rows.get(self.inbox.selected).is_some_and(|e| e.load) {
            self.page(0, cx);
        }
    }

    fn page(&mut self, page: usize, cx: &mut Context<Self>) {
        let Some(row) = self.inbox.rows.get(self.inbox.selected) else { return };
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
                let Some(row) = v.inbox.rows.get_mut(v.inbox.selected) else { return };
                match result.ok().and_then(|mut rows| rows.pop()) {
                    Some(next) if next.id == row.id && next.view == row.view && next.page == page && !next.load => *row = next,
                    _ => {
                        v.inbox.error = Some("The edit changed. Refresh to review it again.".into());
                        v.inbox.rows.clear();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn move_inbox(&mut self, offset: isize, cx: &mut Context<Self>) {
        if !self.inbox.busy {
            self.inbox.selected = self.inbox.selected.saturating_add_signed(offset).min(self.inbox.rows.len().saturating_sub(1));
            self.ensure_page(cx);
            cx.notify();
        }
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
            cx.notify();
        });
        let mut content = div().flex().flex_col().gap(u(6.));
        let mut footer = None;
        let enabled = !self.inbox.busy;
        let n = self.inbox.rows.len();
        let index = self.inbox.selected;
        let header = div()
            .flex()
            .items_center()
            .gap(u(6.))
            .child(ui::button("lib-prev", p, "Previous", enabled && index > 0, self.act(cx, |v, _, cx| v.move_inbox(-1, cx))))
            .child(format!("{} of {n}", if n > 0 { index + 1 } else { 0 }))
            .child(ui::button("lib-next", p, "Next", enabled && index + 1 < n, self.act(cx, |v, _, cx| v.move_inbox(1, cx))))
            .child(div().flex_1())
            .child(ui::button("lib-reload", p, "Refresh", enabled, self.act(cx, |v, _, cx| v.refresh_incoming(cx))));
        if let Some(error) = &self.inbox.error {
            content = content.child(ui::alert(p, Tone::Trouble, error.clone()));
        } else if let Some(edit) = self.inbox.rows.get(index) {
            let take = edit.clone();
            let keep = edit.clone();
            let accept = self.act(cx, move |v, _, cx| v.inbox_call(Some((&take, true)), cx));
            let reject = self.act(cx, move |v, _, cx| v.inbox_call(Some((&keep, false)), cx));
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(4.))
                    .child(div().font_weight(FontWeight::BOLD).child(format!("{}   /   {}", edit.target, wrap(&edit.item))))
                    .children(edit.request.as_ref().map(|request| ui::note(p, format!("Session {request}"))))
                    .children(edit.session.as_ref().map(|session| {
                        ui::note(p, wrap(&format!("Session {session} • Untrusted reason — {}", edit.why.as_deref().unwrap_or_default())))
                    }))
                    .when(edit.conflict && !edit.excluded, |d| {
                        d.child(ui::alert(p, Tone::Attention, "Conflict. Accept replaces the newer copy on This PC."))
                    }),
            );
            if !edit.layout && !edit.excluded {
                content = content.child(ui::note(
                    p,
                    if edit.session.is_some() {
                        "− This PC    + Proposal   •   Proposed text is untrusted."
                    } else {
                        "− This PC    + Guest   •   Guest text is untrusted."
                    },
                ));
            }
            content = content.child(ui::card(p).p(u(6.)).child(wrap(&edit.diff)));
            for (i, file) in edit.binary.iter().enumerate() {
                let binding = (edit.id.clone(), edit.view.clone(), edit.page);
                let check = self.act(cx, move |v, _, cx| {
                    if let Some(current) = v.inbox.rows.get_mut(v.inbox.selected)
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
                    .when(!edit.layout, |d| d.child(ui::button("lib-reject", p, "Reject", enabled, reject)))
                    .child(ui::primary(
                        "lib-accept",
                        p,
                        if edit.layout { "Confirm layout" } else { "Accept" },
                        enabled && edit.complete(),
                        accept,
                    )),
            );
        } else {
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
                ("lib-diff", index * 100_000 + self.inbox.rows.get(index).map_or(0, |r| r.page)),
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
        let Some(row) = self.inbox.rows.get(self.inbox.selected).filter(|r| !r.layout && r.item == item && r.complete()).cloned() else {
            return false;
        };
        self.inbox_call(Some((&row, true)), cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

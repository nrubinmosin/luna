use super::*;
use crate::settings_paste::{self as policy, DisplayValue, Key, Platform, Preview, Row, Written};
use crate::{Targets, host::CommandSource, identity::Target};
use std::collections::BTreeSet;

const COMMAND: &str = cmd::ACCOUNT_SETTINGS_PASTE;

struct Group {
    name: String,
    scope: Option<Attachment>,
    accounts: Option<Vec<Account>>,
}

#[derive(Clone)]
struct Source {
    group: String,
    scope: Attachment,
    account: Account,
}

struct Choice {
    key: Key,
    value: Option<DisplayValue>,
    reason: Option<&'static str>,
    warning: bool,
    safe: bool,
    old: Option<DisplayValue>,
    status: &'static str,
    hidden: bool,
    checked: bool,
    available: bool,
}

struct Review {
    source: Source,
    from: Value,
    to: Value,
    revision: String,
    target_revision: Option<String>,
    guarded: bool,
    truncated: bool,
    confirmation: Option<Confirmation>,
    rows: Vec<Choice>,
}

struct Confirmation {
    transfer: Value,
    rows: Vec<Effect>,
}

struct Effect {
    key: Key,
    old: Option<DisplayValue>,
    new: DisplayValue,
    warning: bool,
}

pub(super) struct Paste {
    account: Account,
    scope: Attachment,
    target: String,
    groups: Vec<Group>,
    review: Option<Review>,
    reading: bool,
    saving: bool,
    saved: Option<String>,
    error: Option<String>,
    close: OnClick,
    models: Models,
}

impl Paste {
    pub fn new(models: Models, account: Account, scope: Attachment, close: OnClick, cx: &mut Context<Self>) -> Self {
        let target = crate::target_name(scope.target(), cx).unwrap_or("Target").to_owned();
        let groups: Vec<_> = cx
            .global::<Targets>()
            .0
            .iter()
            .map(|(name, models)| Group {
                name: name.clone(),
                scope: targets::connected(models, cx).then(|| Attachment::capture(&models.host)),
                accounts: None,
            })
            .collect();
        let requests: Vec<_> =
            groups.iter().map(|g| g.scope.as_ref().map(|scope| quiet::<Vec<Account>>(scope, cmd::LIST_ACCOUNTS, json!({})))).collect();
        let provider = account.provider;
        cx.spawn(async move |this, cx| {
            let answers = futures::future::join_all(requests.into_iter().map(|read| async move {
                read?.await.ok().map(|mut list| {
                    list.retain(|a| a.provider == provider);
                    list
                })
            }))
            .await;
            let _ = this.update(cx, |v, cx| {
                for (group, answer) in v.groups.iter_mut().zip(answers) {
                    if answer.is_none() {
                        group.scope = None;
                    }
                    group.accounts = answer;
                }
                cx.notify();
            });
        })
        .detach();
        Self { account, scope, target, groups, review: None, reading: false, saving: false, saved: None, error: None, close, models }
    }

    fn act(&self, cx: &Context<Self>, f: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> OnClick {
        let this = cx.weak_entity();
        Rc::new(move |_, cx| {
            let _ = this.update(cx, &f);
        })
    }

    fn pick(&mut self, source: Source, cx: &mut Context<Self>) {
        if self.reading || self.saving {
            return;
        }
        let target = self.scope.clone();
        let account = self.account.clone();
        self.error = None;
        self.reading = true;
        cx.spawn(async move |this, cx| {
            let result = read_review(source, target, account).await;
            let _ = this.update(cx, |v, cx| {
                v.reading = false;
                match result {
                    Ok(review) => v.review = Some(review),
                    Err(error) => v.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(review) = self.review.as_ref() else { return };
        let from = review.source.scope.clone();
        let to = self.scope.clone();
        self.saving = true;
        self.error = None;
        if let Some(confirmation) = &review.confirmation {
            let args = json!({"action":"apply","transfer":confirmation.transfer});
            let approved: BTreeSet<_> = confirmation.rows.iter().map(|row| row.key.clone()).collect();
            cx.spawn(async move |this, cx| {
                let result = match from.ensure_current() {
                    Ok(()) => quiet::<Written>(&to, COMMAND, args).await,
                    Err(error) => Err(error),
                };
                let _ = this.update(cx, |v, cx| {
                    v.saving = false;
                    match result {
                        Ok(Written::Saved { will_overwrite_on_sync, durability_error, .. }) => {
                            v.review = None;
                            let mut note = String::from("Settings pasted.");
                            if will_overwrite_on_sync {
                                note.push_str(" Parent sync can replace these settings.");
                            }
                            if durability_error.is_some() {
                                note.push_str(" Luna could not confirm the save reached the drive.");
                            }
                            v.saved = Some(note);
                        }
                        Ok(Written::Conflict { .. }) => {
                            v.error = Some("The target settings changed. Go back and open a fresh preview.".into())
                        }
                        Ok(Written::CommentLoss { key }) => {
                            v.error = Some(if approved.contains(&key) {
                                format!("Pasting {} would remove a TOML comment. Edit it by hand.", policy::key_label(&key))
                            } else {
                                "The destination refused the settings paste.".into()
                            });
                        }
                        Err(error) => v.error = Some(error),
                    }
                    cx.notify();
                });
            })
            .detach();
        } else {
            let keys: BTreeSet<_> = review.rows.iter().filter(|row| row.checked && row.available).map(|row| row.key.clone()).collect();
            if keys.is_empty() {
                self.saving = false;
                return;
            }
            let request = json!({
                "action":"select", "account":review.from, "revision":review.revision,
                "keys":keys, "targetPlatform":platform(&to),
            });
            let current = json!({
                "action":"current", "account":review.to, "revision":review.target_revision, "keys":keys,
            });
            let expected = review.target_revision.clone();
            let transfer = json!({
                "account":review.to, "revision":review.target_revision, "keys":keys,
                "sourcePlatform":platform(&from), "sourceGuest":from.session_paths().is_guest(),
            });
            let claude = self.account.provider == Provider::Claude;
            let guarded = review.guarded;
            cx.spawn(async move |this, cx| {
                let result = async {
                    let (text, current) =
                        futures::try_join!(quiet::<String>(&from, COMMAND, request), quiet::<Preview>(&to, COMMAND, current),)?;
                    let old = current_values(current, expected, &keys, claude)?;
                    from.ensure_current()?;
                    to.ensure_current()?;
                    let document = policy::checked_patch(claude, &text, &keys, platform(&from), platform(&to), guarded)?;
                    let view = document.projection();
                    let rows = policy::entries(&view)
                        .0
                        .into_iter()
                        .map(|(key, value)| {
                            let warning = (guarded || policy::suspected(&key, value)) && policy::needs_review(claude, &key, Some(value));
                            Effect { old: old.get(&key).cloned(), new: document.review_text(claude, &key, value), key, warning }
                        })
                        .collect();
                    let mut transfer = transfer;
                    transfer["text"] = text.into();
                    Ok(Confirmation { transfer, rows })
                }
                .await;
                let _ = this.update(cx, |v, cx| {
                    v.saving = false;
                    if let Some(review) = v.review.as_mut() {
                        match result {
                            Ok(confirmation) => review.confirmation = Some(confirmation),
                            Err(error) => v.error = Some(error),
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        if let Some(review) = self.review.as_mut()
            && review.confirmation.is_some()
        {
            review.confirmation = None;
        } else {
            self.review = None;
        }
        self.error = None;
        cx.notify();
    }

    fn set_checks(&mut self, check_safe: bool, cx: &mut Context<Self>) {
        if let Some(review) = self.review.as_mut().filter(|r| r.confirmation.is_none() && !self.saving) {
            for row in &mut review.rows {
                row.checked = check_safe && row.available && !row.hidden && row.safe;
            }
            cx.notify();
        }
    }

    fn saving(&self) -> bool {
        self.saving
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub fn pick_first(&mut self, group_name: Option<&str>, cx: &mut Context<Self>) {
        let source = self.groups.iter().filter(|group| group_name.is_none_or(|name| group.name == name)).find_map(|group| {
            let scope = group.scope.as_ref()?;
            let account = group.accounts.as_ref()?.iter().find(|a| scope.target() != self.scope.target() || a.name != self.account.name)?;
            Some(Source { group: group.name.clone(), scope: scope.clone(), account: account.clone() })
        });
        if let Some(source) = source {
            self.pick(source, cx);
        }
    }

    fn groups(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let mut result = div().flex_1().min_h_0().flex().flex_col().gap(u(8.)).p(u(10.));
        for (i, group) in self.groups.iter().enumerate() {
            let mut rows = ui::card(p).child(div().flex_none().font_weight(FontWeight::BOLD).child(policy::visible(&group.name)));
            match (&group.scope, &group.accounts) {
                (Some(scope), Some(accounts)) if scope.ensure_current().is_ok() => {
                    if accounts.is_empty() {
                        rows = rows.child(ui::note(p, format!("No {} accounts", self.account.provider.label())));
                    }
                    for (n, account) in accounts.iter().enumerate() {
                        let same = scope.target() == self.scope.target() && account.name == self.account.name;
                        let source = Source { group: group.name.clone(), scope: scope.clone(), account: account.clone() };
                        rows = rows.child(ui::button(
                            &format!("paste-source-{i}-{n}"),
                            p,
                            if same {
                                format!("{} · destination", policy::visible(&account.name))
                            } else {
                                policy::visible(&account.name)
                            },
                            !same && !self.reading,
                            self.act(cx, move |v, cx| v.pick(source.clone(), cx)),
                        ));
                    }
                }
                (Some(_), None) => rows = rows.child(ui::note(p, "Reading accounts...")),
                _ => rows = rows.child(ui::button(&format!("paste-unavailable-{i}"), p, "Unavailable", false, Rc::new(|_, _| {}))),
            }
            result = result.child(rows);
        }
        result
    }

    fn rows(&self, review: &Review, p: &Palette, cx: &Context<Self>) -> Div {
        let mut area = div().flex_1().min_h_0().flex().flex_col().gap(u(6.)).p(u(10.));
        if review.guarded {
            area = area.child(ui::alert(p, Tone::Attention,
                "Review changes before copying to This PC. Settings can run commands, change what the CLI is allowed to do, or route its traffic elsewhere.",
            ));
        }
        if let Some(confirmation) = &review.confirmation {
            for row in &confirmation.rows {
                let mut card = ui::card(p).child(div().font_weight(FontWeight::BOLD).child(review_text(&policy::key_label(&row.key))));
                if let Some(old) = &row.old {
                    card = card.child(value_line(p, "Old", old));
                }
                card = card.child(value_line(p, "New", &row.new));
                if row.warning {
                    card = card.child(ui::note(p, "Can affect commands, security, or routing."));
                }
                area = area.child(card);
            }
            return area;
        }
        if !review.rows.is_empty() {
            area = area.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(u(8.))
                    .child(ui::button("paste-check-safe", p, "Check all safe", !self.saving, self.act(cx, |v, cx| v.set_checks(true, cx))))
                    .child(ui::button("paste-clear", p, "Clear", !self.saving, self.act(cx, |v, cx| v.set_checks(false, cx)))),
            );
        }
        if review.truncated {
            area = area.child(ui::note(p, "Only the first 1,024 entries that fit the preview are shown."));
        }
        if review.rows.is_empty() {
            area = area.child(ui::note(p, "This account has no settings to copy."));
        }
        for (i, row) in review.rows.iter().enumerate() {
            let check = self.act(cx, move |v, cx| {
                if !v.saving
                    && let Some(row) = v.review.as_mut().and_then(|r| r.rows.get_mut(i)).filter(|r| r.available)
                {
                    row.checked = !row.checked;
                    cx.notify();
                }
            });
            let mut card = ui::card(p).child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .child(ui::button(
                        &format!("paste-key-{i}"),
                        p,
                        if row.checked { "☑" } else { "☐" },
                        row.available && !self.saving,
                        check,
                    ))
                    .child(div().min_w_0().flex_1().truncate().font_weight(FontWeight::BOLD).child(policy::key_label(&row.key)))
                    .child(ui::note(p, row.status)),
            );
            if let Some(reason) = row.reason {
                card = card.child(ui::note(p, reason));
            } else {
                if let Some(old) = &row.old {
                    card = card.child(value_line(p, "Old", old));
                }
                if let Some(value) = &row.value {
                    card = card.child(value_line(p, "New", value));
                } else if row.hidden {
                    card = card.child(ui::note(p, "Value hidden"));
                }
            }
            if row.warning {
                card = card.child(ui::note(p, "Can affect commands, security, or routing."));
            }
            area = area.child(card);
        }
        area
    }
}

fn value_line(p: &Palette, label: &'static str, value: &DisplayValue) -> Div {
    let mut line = div().min_w_0().flex_1().flex().flex_col().child(review_text(&value.text));
    if let Some(ascii) = &value.ascii {
        line = line.child(ui::note(p, "Contains non-ASCII characters")).child(div().child(review_text(ascii)));
    }
    div().flex().items_start().gap(u(8.)).child(ui::note(p, label)).child(line)
}

fn review_text(text: &str) -> String {
    let mut result = String::new();
    for (i, ch) in text.chars().enumerate() {
        if i > 0 && i % 36 == 0 {
            result.push('\u{200b}');
        }
        result.push(ch);
    }
    result
}

fn platform(scope: &Attachment) -> Platform {
    if scope.session_paths().is_guest() { Platform::Linux } else { Platform::HERE }
}

fn shown(row: &Row) -> Option<&Value> {
    row.value.as_ref().map(|public| &public.data)
}

fn current_values(
    current: Preview,
    expected: Option<String>,
    keys: &BTreeSet<Key>,
    claude: bool,
) -> Result<HashMap<Key, DisplayValue>, String> {
    if current.revision != expected {
        return Err("The target settings changed. Go back and open a fresh preview.".into());
    }
    if current.truncated || current.rows.iter().any(|row| row.unavailable.is_some() || !keys.contains(&row.key)) {
        return Err("The target's current settings could not be reviewed. Open Paste from again.".into());
    }
    Ok(current
        .rows
        .into_iter()
        .map(|row| {
            let value = row.value.map_or_else(DisplayValue::hidden, |value| value.display(claude, &row.key));
            (row.key, value)
        })
        .collect())
}

async fn read_review(source: Source, target: Attachment, account: Account) -> Result<Review, String> {
    let identity = |scope: &Attachment, account: &Account| {
        quiet::<Identity>(scope, cmd::EDIT_ACCOUNT_IDENTITY, json!({"provider":account.provider,"name":account.name}))
    };
    let (from, to) = futures::try_join!(identity(&source.scope, &source.account), identity(&target, &account))?;
    if source.scope.target() == target.target() && from.id == to.id {
        return Err("Choose another account.".into());
    }
    let from = json!({"provider":account.provider,"name":source.account.name,"accountId":from.id});
    let to = json!({"provider":account.provider,"name":account.name,"accountId":to.id});
    let guarded = target.target() == &Target::ThisPc && source.scope.target() != &Target::ThisPc;
    let (source_file, target_file) = futures::try_join!(
        quiet::<Preview>(&source.scope, COMMAND, json!({"action":"preview","account":from,"inbound":guarded})),
        quiet::<Preview>(&target, COMMAND, json!({"action":"preview","account":to})),
    )?;
    let truncated = source_file.truncated || target_file.truncated;
    let claude = account.provider == Provider::Claude;
    let old: HashMap<_, _> = target_file.rows.into_iter().map(|row| (row.key.clone(), row)).collect();
    let rows = source_file
        .rows
        .into_iter()
        .filter(|row| !row.empty_table)
        .map(|row| {
            let key = &row.key;
            let before = old.get(key);
            let value = shown(&row);
            let old_value = before.and_then(shown);
            let hidden = value.is_none_or(|value| policy::initially_hidden(key, value))
                || before.is_some() && old_value.is_none_or(|value| policy::initially_hidden(key, value));
            let shape = old.values().any(|old| {
                (old.key.len() < key.len() && key.starts_with(&old.key) && !old.empty_table)
                    || (key.len() < old.key.len() && old.key.starts_with(key))
                    || (old.key == *key && old.empty_table)
            });
            let reason = policy::key_is_secret(key)
                .then_some(policy::SECRET)
                .or_else(|| policy::private(key, value.unwrap_or(&Value::Null)))
                .or_else(|| row.unavailable.map(policy::Unavailable::reason))
                .or_else(|| before.and_then(|old| old.unavailable.map(policy::Unavailable::reason)))
                .or_else(|| (guarded && value.is_some_and(|value| policy::inbound_refusal(key, value))).then_some(policy::SECRET))
                .or_else(|| old_value.and_then(|before| policy::private(key, before)))
                .or_else(|| shape.then_some("The target has a different setting shape here"))
                .or_else(|| value.and_then(|value| policy::portable(key, value, platform(&source.scope), platform(&target))));
            let unchanged = !hidden && before.is_some_and(|before| before.value == row.value);
            let available = reason.is_none() && !unchanged;
            let safe = !policy::needs_review(claude, key, value);
            let warning = (guarded || hidden) && !safe;
            let status = if reason.is_some() {
                "Unavailable"
            } else if unchanged {
                "Same"
            } else if before.is_none() && target_file.truncated {
                "Unknown"
            } else if before.is_none() {
                "New"
            } else if hidden {
                "Existing"
            } else {
                "Changed"
            };
            Choice {
                old: before
                    .map(|row| row.value.as_ref().map_or_else(DisplayValue::hidden, |value| value.display(claude, key)))
                    .or_else(|| target_file.truncated.then(|| DisplayValue::new("Value unavailable", false))),
                value: row
                    .value
                    .as_ref()
                    .filter(|public| !policy::initially_hidden(key, &public.data))
                    .map(|public| public.display(claude, key)),
                checked: available && !hidden && !guarded,
                key: row.key,
                reason,
                warning,
                safe,
                status,
                hidden,
                available,
            }
        })
        .collect();
    Ok(Review {
        source,
        from,
        to,
        target_revision: target_file.revision,
        revision: source_file.revision.unwrap_or_default(),
        rows,
        guarded,
        truncated,
        confirmation: None,
    })
}

/// Guest replies can carry arbitrary strings. Neither formatting errors nor
/// raw command errors from these reads go to a log or an alert.
fn quiet<T: serde::de::DeserializeOwned + 'static>(scope: &Attachment, command: &'static str, args: Value) -> Answer<T> {
    let answer = scope.command(command, args);
    Box::pin(async move {
        let reply = answer.await.map_err(|error| {
            match error.as_str() {
                error if error == Attachment::CHANGED => Attachment::CHANGED,
                policy::SECRET => policy::SECRET,
                "The account settings file is malformed." => "The account settings file is malformed.",
                "The target settings changed. Go back and open a fresh preview." => {
                    "The target settings changed. Go back and open a fresh preview."
                }
                "The selected settings cannot be copied. Open Paste from again." => {
                    "The selected settings cannot be copied. Open Paste from again."
                }
                "A selected key would replace a target setting of a different shape." => {
                    "A selected key would replace a target setting of a different shape."
                }
                "The source settings changed. Open Paste from again." => "The source settings changed. Open Paste from again.",
                "The settings are too large to copy at once." | "The settings file is larger than 4 MiB" => {
                    "The settings are too large to copy at once."
                }
                "A previous helper exit is unconfirmed" => "A previous helper exit is unconfirmed.",
                e if e.ends_with("is in use: a CLI is still running on it") => {
                    "The target account is busy. Close its CLI sessions and try again."
                }
                "A selected key is not portable. PowerShell." => "A selected setting uses PowerShell.",
                "A selected key is not portable. Windows executable or shell variable." => {
                    "A selected setting uses a Windows executable or shell variable."
                }
                "A selected key is not portable. Windows sandbox table." => "A selected setting uses a Windows sandbox table.",
                "A selected key is not portable. Windows path." => "A selected setting contains a Windows path.",
                "A selected key is not portable. Linux absolute path." => "A selected setting contains an absolute Linux path.",
                "A selected key is not portable. macOS absolute path." => "A selected setting contains an absolute macOS path.",
                "A selected key is not portable. Absolute path from the source machine." => {
                    "A selected setting contains an absolute path from the source machine."
                }
                _ => "Could not complete the settings paste. Check the account and core connection.",
            }
            .to_owned()
        })?;
        serde_json::from_value(reply).map_err(|_| "Could not read the settings paste response. Refresh the environment if needed.".into())
    })
}

impl Render for Paste {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.models.shell.read(cx).palette();
        let title = format!("Paste settings into {} · {}", policy::visible(&self.target), policy::visible(&self.account.name));
        let (header, area) = if let Some(review) = &self.review {
            (
                format!("From {} · {}", policy::visible(&review.source.group), policy::visible(&review.source.account.name)),
                self.rows(review, &p, cx),
            )
        } else if let Some(saved) = &self.saved {
            (saved.clone(), div())
        } else {
            ("Choose a source account".into(), self.groups(&p, cx))
        };
        let scroll = match &self.review {
            Some(review) if review.confirmation.is_some() => "paste-confirmation-scroll",
            Some(_) => "paste-scroll",
            None => "paste-sources-scroll",
        };
        let mut body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(u(6.))
            .p(u(10.))
            .child(div().truncate().font_weight(FontWeight::BOLD).child(header))
            .child(div().flex_1().min_h_0().flex().flex_col().child(ui::scroll(scroll, &p, area)))
            .children(self.error.as_ref().map(|e| ui::alert(&p, Tone::Trouble, e.clone())));
        if let Some(review) = &self.review {
            let back = self.act(cx, Self::back);
            let apply = self.act(cx, Self::confirm);
            body = body.child(div().flex().justify_end().gap(u(8.)).child(ui::button("paste-back", &p, "Back", !self.saving, back)).child(
                ui::primary(
                    if review.confirmation.is_some() { "paste-confirm-apply" } else { "paste-apply" },
                    &p,
                    if self.saving {
                        "Working..."
                    } else if review.confirmation.is_some() {
                        "Paste reviewed settings"
                    } else {
                        "Review checked settings"
                    },
                    !self.saving && review.rows.iter().any(|r| r.checked && r.available),
                    apply,
                ),
            ));
        }
        let frame = ui::frame(&p, "account-paste", title, u(720.), self.close.clone(), body).h(u(600.));
        div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().bg(ui::scrim(&p)).occlude().child(frame)
    }
}

pub(super) async fn before_login(scope: &Attachment, account: &Account, expected: Option<&str>) -> Option<(String, bool)> {
    let identity =
        quiet::<Identity>(scope, cmd::EDIT_ACCOUNT_IDENTITY, json!({"provider":account.provider,"name":account.name})).await.ok()?;
    if expected.is_some_and(|id| id != identity.id) {
        return None;
    }
    let eligible = quiet::<bool>(
        scope,
        COMMAND,
        json!({
            "action":"beforeLogin", "account":{"provider":account.provider,"name":account.name,"accountId":identity.id}
        }),
    )
    .await
    .unwrap_or(false);
    Some((identity.id, eligible))
}

pub(super) fn after_login(scope: &Attachment, account: &Account, id: &str) -> Answer<bool> {
    quiet(scope, COMMAND, json!({"action":"afterLogin","account":{"provider":account.provider,"name":account.name,"accountId":id}}))
}

impl AccountsPanel {
    pub(super) fn open_paste(&mut self, account: Account, window: &mut Window, cx: &mut Context<Self>) {
        if self.paste.is_some() || self.editor.is_some() || self.login.is_some() || self.mutating_account || self.changing_root {
            return;
        }
        let Some(scope) = self.current() else { return };
        let close = self.act(cx, Self::close_paste);
        let models = self.models.clone();
        let popup = cx.new(|cx| Paste::new(models, account, scope, close, cx));
        self.paste_offer = None;
        self.menu = None;
        self.focus.focus(window, cx);
        self.paste = Some(popup);
        cx.notify();
    }

    pub(super) fn close_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.paste.as_ref().is_some_and(|popup| !popup.read(cx).saving()) {
            self.paste = None;
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    pub(super) fn paste_offer_row(&self, account: &Account, p: &Palette, cx: &Context<Self>) -> Div {
        let start = account.clone();
        ui::row(
            p,
            format!("{} · Copy settings from another account?", account.name),
            None,
            div()
                .flex()
                .gap(u(8.))
                .child(ui::button(
                    "paste-offer-open",
                    p,
                    "Paste from...",
                    true,
                    self.act_on_display(cx, move |v, window, cx| v.open_paste(start.clone(), window, cx)),
                ))
                .child(ui::button(
                    "paste-offer-dismiss",
                    p,
                    "Dismiss",
                    true,
                    self.act(cx, |v, _, cx| {
                        v.paste_offer = None;
                        cx.notify();
                    }),
                )),
        )
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn paste_drive(&mut self, action: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Ok(index) = action.parse::<usize>()
            && let Some(account) = self.accounts.as_ref().and_then(|accounts| accounts.get(index)).cloned()
        {
            self.open_paste(account, window, cx);
            return true;
        }
        if let Some(paste) = &self.paste {
            match action {
                "state" => {
                    let paste = paste.read(cx);
                    let sources: Vec<_> = paste.groups.iter().filter(|group| group.accounts.is_some()).map(|group| &group.name).collect();
                    let confirming = paste.review.as_ref().is_some_and(|review| review.confirmation.is_some());
                    log::warn!(
                        "drive: paste sources {sources:?}, reviewing {}, confirming {confirming}, saving {}",
                        paste.review.is_some(),
                        paste.saving
                    );
                }
                "check-safe" => paste.update(cx, |v, cx| v.set_checks(true, cx)),
                "source" => paste.update(cx, |v, cx| v.pick_first(None, cx)),
                "apply" => paste.update(cx, Paste::confirm),
                action if action.starts_with("check ") => paste.update(cx, |v, cx| {
                    if let Some(row) =
                        action[6..].parse::<usize>().ok().and_then(|i| v.review.as_mut()?.rows.get_mut(i)).filter(|row| row.available)
                    {
                        row.checked = true;
                        cx.notify();
                    }
                }),
                action if action.starts_with("source ") => paste.update(cx, |v, cx| v.pick_first(Some(&action[7..]), cx)),
                _ => return false,
            }
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Host, SessionPaths, demo::FakeHost, identity::EnvironmentId};
    use std::sync::Arc;

    fn host(target: Target, source: bool) -> (Arc<FakeHost>, Attachment) {
        let host = FakeHost::new();
        if target != Target::ThisPc {
            host.session_paths_as(SessionPaths::GuestLinux(1));
        }
        *host.target.lock().unwrap() = target;
        host.reconnect(1);
        host.answer(cmd::EDIT_ACCOUNT_IDENTITY, json!({"id":if source {"source"} else {"target"},"path":"/account"}));
        host.answer(
            COMMAND,
            if source {
                json!({"revision":"source","rows":[
                    {"key":["model"],"value":{"data":"new"},"empty_table":false},
                    {"key":["env","KEY"],"value":null,"empty_table":false},
                    {"key":["hooks"],"value":{"data":[{"command":"echo ready"}]},"empty_table":false}
                ]})
            } else {
                json!({"revision":"target","rows":[{"key":["model"],"value":{"data":"old"},"empty_table":false}]})
            },
        );
        let link: Arc<dyn Host> = host.clone();
        (host, Attachment::capture(&link))
    }

    fn account(provider: Provider, name: &str) -> Account {
        Account { provider, name: name.into(), path: "/account".into(), blocked: None }
    }

    #[test]
    fn paste_preview_reads_each_target_over_its_own_link_and_guards_this_pc() {
        let a = Target::Docker(EnvironmentId::try_from("a".repeat(32)).unwrap());
        let b = Target::Docker(EnvironmentId::try_from("b".repeat(32)).unwrap());
        for provider in Provider::ALL {
            for (from, to, guarded) in [
                (Target::ThisPc, Target::ThisPc, false),
                (Target::ThisPc, a.clone(), false),
                (a.clone(), Target::ThisPc, true),
                (a.clone(), b.clone(), false),
                (a.clone(), a.clone(), false),
            ] {
                let (from_host, from_link) = host(from, true);
                let (to_host, to_link) = host(to, false);
                let from = Source { group: "source".into(), scope: from_link, account: account(provider, "source") };
                let review = futures::executor::block_on(read_review(from, to_link, account(provider, "target"))).unwrap();
                assert_eq!(review.target_revision.as_deref(), Some("target"));
                assert_eq!(review.revision, "source");
                assert_eq!(review.guarded, guarded);
                assert_eq!(review.rows[0].checked, !guarded);
                assert_eq!(review.rows[0].old.as_ref().map(|value| value.text.as_str()), Some("\"old\""));
                assert!(!review.rows[1].checked && review.rows[1].value.is_none());
                assert_eq!(review.rows[2].checked, !guarded);
                assert_eq!(from_host.calls_of(COMMAND)[0]["account"]["accountId"], "source");
                assert_eq!(to_host.calls_of(COMMAND)[0]["account"]["accountId"], "target");
                assert_eq!(from_host.calls_of(COMMAND).len(), 1);
                assert_eq!(to_host.calls_of(COMMAND).len(), 1);
            }
        }
    }

    #[test]
    fn paste_review_rejects_guest_flags_and_keeps_withheld_commands_unchecked() {
        let (_, target) = host(Target::ThisPc, false);
        let id = EnvironmentId::try_from("a".repeat(32)).unwrap();
        let (guest, scope) = host(Target::Docker(id), true);
        let from = Source { group: "guest".into(), scope, account: account(Provider::Claude, "source") };
        guest.answer(
            COMMAND,
            json!({"revision":"source","rows":[
                {"key":["awsAuthRefresh"],"value":null,"empty_table":false,"hidden":false,"review":false,"reason":"guest text"}
            ]}),
        );
        assert!(futures::executor::block_on(read_review(from.clone(), target.clone(), account(Provider::Claude, "target"))).is_err());
        guest.answer(
            COMMAND,
            json!({"revision":"source","rows":[
                {"key":["awsAuthRefresh"],"empty_table":false},
                {"key":["statusLine","command"],"value":{"data":"curl -u fixture:pass https://example.test"},"empty_table":false},
                {"key":["hooks"],"value":null,"empty_table":true}
            ]}),
        );
        let review = futures::executor::block_on(read_review(from, target, account(Provider::Claude, "target"))).unwrap();
        assert_eq!(review.rows.len(), 2);
        for row in review.rows {
            assert!(row.warning && row.hidden && !row.checked && row.value.is_none());
        }
    }

    #[gpui::test]
    fn credential_keys_never_reach_the_destination_including_on_back(cx: &mut gpui::TestAppContext) {
        let (source_host, source) = host(Target::ThisPc, true);
        let id = EnvironmentId::try_from("b".repeat(32)).unwrap();
        let (guest, target) = host(Target::Docker(id), false);
        let source_account = account(Provider::Claude, "source");
        let target_account = account(Provider::Claude, "target");
        let secret_key = "ghp_fixture";
        let content = r#"{"env":{"KEY":"sk-fixture"}} "#;
        source_host.respond(COMMAND, move |args| match args["action"].as_str() {
            Some("select") => json!(content),
            _ => json!({"revision":"source","rows":[
                {"key":["env","KEY"],"value":null,"empty_table":false},
                {"key":["enabledPlugins", secret_key],"value":{"data":true},"empty_table":false}
            ]}),
        });
        guest.respond(COMMAND, |args| match args["action"].as_str() {
            Some("apply") => json!({"status":"saved","revision":"done","durabilityError":null,"willOverwriteOnSync":false}),
            _ => json!({"revision":"target","rows":[
                {"key":["env","KEY"],"value":{"data":"curl -H Authorization: Bearer sk-current"},"empty_table":false}
            ]}),
        });
        let mut review = futures::executor::block_on(read_review(
            Source { group: "source".into(), scope: source, account: source_account },
            target.clone(),
            target_account.clone(),
        ))
        .unwrap();
        assert_eq!(review.rows[0].old.as_ref().map(|value| value.text.as_str()), Some("Value hidden"));
        assert!(!review.rows[0].checked && review.rows[0].warning);
        assert_eq!(review.rows[1].reason, Some(policy::SECRET));
        assert!(!review.rows[1].available && !review.rows[1].checked);
        review.rows[0].checked = true;
        let secret_path = vec!["enabledPlugins".into(), secret_key.into()];
        let secret_patch = json!({"enabledPlugins":{(secret_key):true}}).to_string();
        let secret_manifest = BTreeSet::from([secret_path]);
        for inbound in [false, true] {
            assert!(
                policy::checked_patch(true, &secret_patch, &secret_manifest, Platform::Linux, Platform::Linux, inbound)
                    .is_err_and(|reason| reason == policy::SECRET)
            );
        }
        let (_mailbox, inbox) = crate::mailbox();
        let host: Arc<dyn Host> = source_host.clone();
        let popup = cx.update(|cx| {
            let models = crate::start(host, inbox, crate::ThemePref::Light, cx);
            cx.new(|_| Paste {
                account: target_account,
                scope: target,
                target: "Guest".into(),
                groups: Vec::new(),
                review: Some(review),
                reading: false,
                saving: false,
                saved: None,
                error: None,
                close: Rc::new(|_, _| {}),
                models,
            })
        });
        popup.update(cx, Paste::confirm);
        cx.run_until_parked();
        let before = guest.calls_of(COMMAND);
        assert_eq!(before.len(), 2);
        assert_eq!(
            before[1],
            json!({"action":"current","account":{"provider":"claude","name":"target","accountId":"target"},
            "revision":"target","keys":[["env","KEY"]]})
        );
        popup.read_with(cx, |v, _| {
            let rows = &v.review.as_ref().unwrap().confirmation.as_ref().unwrap().rows;
            assert_eq!(rows[0].new.text, "Value hidden");
            assert_eq!(rows[0].old.as_ref().unwrap().text, "Value hidden");
            assert!(rows[0].warning);
        });
        popup.update(cx, Paste::back);
        cx.run_until_parked();
        assert_eq!(guest.calls_of(COMMAND), before);
        popup.read_with(cx, |v, _| assert!(v.review.as_ref().unwrap().confirmation.is_none()));
        popup.update(cx, Paste::confirm);
        cx.run_until_parked();
        popup.update(cx, Paste::confirm);
        cx.run_until_parked();
        let calls = guest.calls_of(COMMAND);
        assert_eq!(calls.len(), 4);
        assert_eq!(calls[3]["action"], "apply");
        assert_eq!(calls[3]["transfer"]["text"], content);
        assert_eq!(calls[3]["transfer"]["revision"], "target");
        assert!(guest.calls().iter().all(|(_, args)| !args.to_string().contains(secret_key)));
        assert!(source_host.calls_of(COMMAND).iter().all(|args| !args.to_string().contains(secret_key)));
    }

    #[test]
    fn confirmation_shows_current_bash_env_and_preserves_toml_date_types() {
        let revision = Some("old".to_owned());
        let preview = |toml: &str| {
            serde_json::from_value::<Preview>(json!({"revision":"old","rows":[
                {"key":["env","BASH_ENV"],"empty_table":false,"value":{"data":"./old.sh"}},
                {"key":["future"],"empty_table":false,"value":{"data":"2026-12-17","toml":toml}}
            ]}))
            .unwrap()
        };
        let bash = vec!["env".into(), "BASH_ENV".into()];
        let future = vec!["future".into()];
        let keys = BTreeSet::from([bash.clone(), future.clone()]);
        let date = current_values(preview("2026-12-17"), revision.clone(), &keys, false).unwrap();
        let string = current_values(preview("\"2026-12-17\""), revision, &keys, false).unwrap();
        assert_eq!(date[&bash].text, "\"./old.sh\"");
        assert_eq!(date[&future].text, "2026-12-17");
        assert_eq!(string[&future].text, "\"2026-12-17\"");
    }

    #[test]
    fn paste_preview_refuses_a_replaced_link_and_does_not_log_reply_data() {
        let (_, target) = host(Target::ThisPc, false);
        let id = EnvironmentId::try_from("a".repeat(32)).unwrap();
        let (guest, scope) = host(Target::Docker(id), true);
        let from = Source { group: "guest".into(), scope, account: account(Provider::Codex, "source") };
        guest.fail(COMMAND, Some("a reply containing fixture-secret"));
        let error =
            futures::executor::block_on(read_review(from.clone(), target.clone(), account(Provider::Codex, "target"))).err().unwrap();
        assert!(!error.contains("fixture-secret"));
        guest.reconnect(2);
        let error = futures::executor::block_on(read_review(from, target, account(Provider::Codex, "target"))).err().unwrap();
        assert_eq!(error, Attachment::CHANGED);
    }
}

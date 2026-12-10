//! Edit a CLI's settings with every operation bound to the selected folder.

use super::{Account, Identity, badge, label};
use crate::host::Host;
use crate::kit::{self as ui, Button, Confirm, OnClick, Tone};
use crate::panels::{Provider, Save, ask, cmd};
use crate::scale::u;
use crate::theme::Palette;
use gpui::{
    App, AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, Render, Styled, Subscription, Window, div,
};
use gpui_component::highlighter::{Diagnostic, DiagnosticSeverity};
use gpui_component::input::{Editor, EditorState, InputEvent, Position};
use serde::Deserialize;
use serde_json::{Value, json};
use std::rc::Rc;
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct File {
    text: String,
    revision: Option<String>,
    will_overwrite_on_sync: bool,
}

#[derive(Deserialize)]
struct Draft {
    text: String,
    revision: Option<String>,
}

#[derive(Deserialize)]
struct ReviewedDraft {
    text: String,
    token: String,
}

#[derive(Clone, Copy, Default)]
enum LineEnding {
    #[default]
    Lf,
    CrLf,
}

impl LineEnding {
    fn of(text: &str) -> Self {
        let crlf = text.matches("\r\n").count();
        let lf = text.matches('\n').count() - crlf;
        if crlf > lf { Self::CrLf } else { Self::Lf }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::CrLf => "CRLF",
        }
    }

    fn encode(self, text: String) -> String {
        match self {
            Self::Lf => text,
            Self::CrLf => text.replace('\n', "\r\n"),
        }
    }
}

#[derive(Clone, Deserialize)]
pub(crate) struct Problem {
    message: String,
    line: usize,
    column: usize,
}

impl Problem {
    fn description(&self) -> String {
        format!("Line {}, column {}: {}", self.line, self.column, self.message)
    }

    fn decoration(&self, text: &str, provider: Provider) -> Diagnostic {
        let line = text.split('\n').nth(self.line.saturating_sub(1)).unwrap_or_default();
        let column = self.column.saturating_sub(1);
        // JSON reports a byte column. The TOML backend reports a scalar
        // column. The editor works in UTF-16 columns.
        let byte = match provider {
            Provider::Claude => line.floor_char_boundary(column.min(line.len())),
            Provider::Codex => line.char_indices().nth(column).map_or(line.len(), |(i, _)| i),
        };
        let start = line[..byte].encode_utf16().count() as u32;
        let end = start + line[byte..].chars().next().map_or(0, |ch| ch.len_utf16()) as u32;
        let line = self.line.saturating_sub(1) as u32;
        Diagnostic {
            range: Position::new(line, start)..Position::new(line, end),
            severity: DiagnosticSeverity::Error,
            message: self.message.clone().into(),
            ..Default::default()
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(crate) enum Written {
    Saved { revision: String, will_overwrite_on_sync: bool, durability_error: Option<String> },
    Conflict { revision: Option<String> },
    Invalid { problem: Problem },
}

#[derive(Clone)]
enum Question {
    Reload,
    Invalid { revision: Option<String>, text: String },
}

pub(super) struct ConfigEditor {
    host: Arc<dyn Host>,
    account: Account,
    id: Option<String>,
    state: Entity<EditorState>,
    close: OnClick,
    palette: Palette,
    file: Option<File>,
    ending: LineEnding,
    busy: Option<&'static str>,
    problem: Option<Problem>,
    valid: bool,
    saved: bool,
    error: Option<String>,
    draft_error: Option<String>,
    kept_draft: bool,
    reviewed_draft: Option<(ReviewedDraft, Entity<EditorState>)>,
    review_error: Option<String>,
    recovery: bool,
    format_change: bool,
    // Outer Some is a conflict, inner None means the disk revision is absent.
    conflict: Option<Option<String>>,
    question: Option<Question>,
    _subs: [Subscription; 2],
}

impl ConfigEditor {
    pub fn new(
        host: Arc<dyn Host>,
        account: Account,
        close: OnClick,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let language = match account.provider {
            Provider::Claude => "json",
            Provider::Codex => "toml",
        };
        let state = cx.new(|cx| EditorState::new(window, cx).language(language).soft_wrap(true).line_number(true));
        let observation = cx.observe(&state, |_, _, cx| cx.notify());
        let changes = cx.subscribe_in(&state, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.changed(cx);
            }
        });
        let mut doc = Self {
            host,
            account,
            id: None,
            state,
            close,
            palette,
            file: None,
            ending: LineEnding::default(),
            busy: None,
            problem: None,
            valid: false,
            saved: false,
            error: None,
            draft_error: None,
            kept_draft: false,
            reviewed_draft: None,
            review_error: None,
            recovery: false,
            format_change: false,
            conflict: None,
            question: None,
            _subs: [changes, observation],
        };
        doc.read(true, window, cx);
        doc
    }

    pub fn set_palette(&mut self, p: Palette, cx: &mut Context<Self>) {
        self.palette = p;
        cx.notify();
    }

    fn file_name(&self) -> &'static str {
        match self.account.provider {
            Provider::Claude => "settings.json",
            Provider::Codex => "config.toml",
        }
    }

    fn draft_key(account: &Account, id: &str) -> String {
        format!("{}:{id}:{}", account.provider.key(), account.path)
    }

    fn args(account: &Account, id: &str) -> Value {
        json!({ "provider": account.provider, "name": account.name, "accountId": id })
    }

    fn request(&self) -> Value {
        Self::args(&self.account, self.id.as_deref().expect("loaded editor has an account identity"))
    }

    fn read(&mut self, restore: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = Some("Reading settings...");
        self.error = None;
        let (host, account, id) = (self.host.clone(), self.account.clone(), self.id.clone());
        let target = host.session_paths();
        cx.spawn_in(window, async move |this, cx| {
            let result = async {
                let identity =
                    ask::<Identity>(&host, cmd::EDIT_ACCOUNT_IDENTITY, json!({ "provider": account.provider, "name": account.name }))
                        .await?;
                if host.session_paths() != target {
                    return Err("The session core has changed. Open the account again.".into());
                }
                if identity.path != account.path || id.is_some_and(|id| id != identity.id) {
                    return Err("The account folder has changed. Open the account again.".into());
                }
                let id = identity.id;
                let file = ask::<File>(&host, cmd::READ_ACCOUNT_CONFIG, Self::args(&account, &id)).await;
                let draft = if restore && host.session_paths() == target {
                    ask::<Option<Draft>>(&host, cmd::ACCOUNT_CONFIG_DRAFT, json!({ "accountId": Self::draft_key(&account, &id) })).await
                } else {
                    Ok(None)
                };
                Ok::<_, String>((id, file, draft))
            }
            .await;
            let _ = this.update_in(cx, |v, window, cx| {
                v.busy = None;
                if v.host.session_paths() != target {
                    v.read_failed("The session core has changed. Open the account again.".into(), cx);
                    return;
                }
                match result {
                    Ok((id, file, draft)) => {
                        v.id = Some(id);
                        v.open_file(file, draft, restore, window, cx);
                    }
                    Err(e) => v.read_failed(e, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_file(
        &mut self,
        file: Result<File, String>,
        draft: Result<Option<Draft>, String>,
        restore: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut file = match file {
            Ok(file) => file,
            Err(error) => {
                self.read_failed(error, cx);
                match draft {
                    Ok(Some(draft)) => {
                        self.kept_draft = true;
                        self.recovery = true;
                        self.ending = LineEnding::of(&draft.text);
                        self.set_display_text(draft.text.replace("\r\n", "\n"), window, cx);
                    }
                    Err(e) => self.draft_error = Some(e),
                    Ok(None) => {}
                }
                return;
            }
        };
        self.saved = false;
        self.valid = false;
        self.conflict = None;
        self.recovery = false;
        self.ending = LineEnding::of(&file.text);
        file.text = file.text.replace("\r\n", "\n");
        let mut text = file.text.clone();
        match draft {
            Ok(Some(draft)) => {
                self.kept_draft = true;
                text = draft.text.replace("\r\n", "\n");
                if text != file.text && draft.revision != file.revision {
                    self.conflict = Some(file.revision.clone());
                    file.revision = draft.revision;
                }
            }
            Err(e) => self.draft_error = Some(e),
            Ok(None) => {}
        }
        self.file = Some(file);
        self.set_display_text(text, window, cx);
        if !restore || (self.kept_draft && !self.dirty(cx)) {
            self.forget_draft();
        }
        self.check(window, cx);
    }

    fn set_display_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| {
            s.set_value(text, window, cx);
            s.focus(window, cx);
        });
        self.mark(None, cx);
    }

    fn read_failed(&mut self, error: String, cx: &mut Context<Self>) {
        self.recovery |= self.dirty(cx);
        self.file = None;
        self.saved = false;
        self.valid = false;
        self.conflict = None;
        self.error = Some(error);
        self.mark(None, cx);
    }

    fn text(&self, cx: &App) -> String {
        self.state.read(cx).value().replace("\r\n", "\n")
    }

    fn dirty(&self, cx: &App) -> bool {
        self.file.as_ref().is_some_and(|file| file.text != self.text(cx))
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.saved = false;
        self.valid = std::mem::take(&mut self.format_change);
        self.error = None;
        self.mark(None, cx);
        self.keep_edit(cx);
        cx.notify();
    }

    fn keep_edit(&mut self, cx: &App) {
        if self.dirty(cx) {
            let (Some(file), Some(id)) = (&self.file, &self.id) else { return };
            let draft = json!({ "accountId": Self::draft_key(&self.account, id), "text": self.ending.encode(self.text(cx)), "revision": file.revision });
            match self.host.send(cmd::SET_ACCOUNT_CONFIG_DRAFT, json!({ "draft": draft })) {
                Ok(()) => {
                    self.kept_draft = true;
                    self.draft_error = None;
                }
                Err(e) => self.draft_error = Some(e),
            }
        } else if self.kept_draft || self.draft_error.is_some() {
            self.forget_draft();
        }
    }

    fn forget_draft(&mut self) {
        if let Some(id) = &self.id {
            let args = json!({ "draft": null, "forget": Self::draft_key(&self.account, id) });
            match self.host.send(cmd::SET_ACCOUNT_CONFIG_DRAFT, args) {
                Ok(()) => {
                    self.kept_draft = false;
                    self.draft_error = None;
                }
                Err(e) => self.draft_error = Some(e),
            }
        }
    }

    fn ready(&self) -> bool {
        self.file.is_some() && self.busy.is_none() && self.question.is_none() && self.reviewed_draft.is_none()
    }

    fn mark(&mut self, problem: Option<Problem>, cx: &mut Context<Self>) {
        let diagnostic = problem.as_ref().map(|p| p.decoration(&self.text(cx), self.account.provider));
        self.problem = problem;
        self.state.update(cx, |state, cx| {
            if let Some(set) = state.diagnostics_mut() {
                set.clear();
                set.extend(diagnostic);
            }
            cx.notify();
        });
    }

    fn check(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready() {
            return;
        }
        let mut args = self.request();
        let text = self.text(cx);
        args["text"] = json!(self.ending.encode(text.clone()));
        self.busy = Some("Checking...");
        self.error = None;
        let answer = ask::<Option<Problem>>(&self.host, cmd::CHECK_ACCOUNT_CONFIG, args);
        cx.spawn(async move |this, cx| {
            let result = answer.await;
            let _ = this.update(cx, |v, cx| {
                v.busy = None;
                if v.text(cx) == text {
                    match result {
                        Ok(problem) => {
                            v.valid = problem.is_none();
                            v.mark(problem, cx);
                        }
                        Err(e) => v.error = Some(e),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn format(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready() {
            return;
        }
        let mut args = self.request();
        let text = self.text(cx);
        args["text"] = json!(self.ending.encode(text.clone()));
        self.busy = Some("Formatting...");
        self.error = None;
        let answer = ask::<String>(&self.host, cmd::FORMAT_ACCOUNT_CONFIG, args);
        cx.spawn_in(window, async move |this, cx| {
            let result = answer.await;
            let _ = this.update_in(cx, |v, window, cx| {
                v.busy = None;
                if v.text(cx) == text {
                    match result {
                        Ok(formatted) => {
                            let formatted = formatted.replace("\r\n", "\n");
                            if formatted != text {
                                v.format_change = true;
                                v.state.update(cx, |s, cx| s.replace_all(formatted, window, cx));
                            }
                            v.valid = true;
                            v.mark(None, cx);
                        }
                        Err(e) => v.error = Some(e),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn can_save(&self, cx: &App) -> bool {
        self.ready() && self.conflict.is_none() && (self.dirty(cx) || self.file.as_ref().is_some_and(|f| f.revision.is_none()))
    }

    fn save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_save(cx)
            && let Some(file) = &self.file
        {
            self.write(self.text(cx), file.revision.clone(), false, window, cx);
        }
    }

    fn overwrite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ready()
            && let Some(revision) = self.conflict.clone()
        {
            self.write(self.text(cx), revision, false, window, cx);
        }
    }

    fn write(&mut self, text: String, revision: Option<String>, force: bool, _window: &mut Window, cx: &mut Context<Self>) {
        let mut args = self.request();
        args["text"] = json!(self.ending.encode(text.clone()));
        args["revision"] = json!(revision);
        args["force"] = json!(force);
        self.busy = Some("Saving...");
        self.error = None;
        let answer = ask::<Written>(&self.host, cmd::WRITE_ACCOUNT_CONFIG_CHECKED, args);
        cx.spawn(async move |this, cx| {
            let result = answer.await;
            let _ = this.update(cx, |v, cx| {
                v.busy = None;
                match result {
                    Ok(Written::Saved { revision, will_overwrite_on_sync, durability_error }) => {
                        v.file = Some(File { text, revision: Some(revision), will_overwrite_on_sync });
                        v.conflict = None;
                        v.saved = true;
                        v.valid = !force;
                        v.error = durability_error;
                        v.forget_draft();
                    }
                    Ok(Written::Conflict { revision }) => v.conflict = Some(revision),
                    Ok(Written::Invalid { problem }) => {
                        v.valid = false;
                        v.mark(Some(problem), cx);
                        v.question = Some(Question::Invalid { revision, text });
                    }
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || self.question.is_some() {
            return;
        }
        if self.dirty(cx) || self.recovery {
            self.question = Some(Question::Reload);
            cx.notify();
        } else {
            self.read(self.file.is_none(), window, cx);
        }
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.question.take() {
            Some(Question::Reload) => self.read(false, window, cx),
            Some(Question::Invalid { revision, text }) if text == self.text(cx) => self.write(text, revision, true, window, cx),
            _ => {}
        }
        cx.notify();
    }

    /// Escape dismisses the active question before it leaves the editor.
    pub fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.question.take().is_some() {
            cx.notify();
            return false;
        }
        if self.reviewed_draft.is_some() {
            self.back_from_draft(window, cx);
            return false;
        }
        !self.saving()
    }

    pub fn saving(&self) -> bool {
        self.busy == Some("Saving...")
    }

    #[cfg(test)]
    pub fn test_state(&self, cx: &App) -> (String, bool, bool, bool) {
        (self.text(cx), self.dirty(cx), self.valid, self.recovery)
    }

    fn copy_draft(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(self.ending.encode(self.text(cx))));
    }

    fn review_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || self.question.is_some() || self.reviewed_draft.is_some() {
            return;
        }
        self.busy = Some("Reading the kept draft...");
        let answer = ask::<Option<ReviewedDraft>>(&self.host, cmd::REVIEW_ACCOUNT_CONFIG_DRAFT, json!({}));
        cx.spawn_in(window, async move |this, cx| {
            let result = answer.await;
            let _ = this.update_in(cx, |v, window, cx| {
                v.busy = None;
                match result {
                    Ok(Some(draft)) => {
                        let field = cx.new(|cx| EditorState::new(window, cx).soft_wrap(true).default_value(draft.text.clone()));
                        field.update(cx, |s, cx| s.focus(window, cx));
                        v.review_error = None;
                        v.reviewed_draft = Some((draft, field));
                    }
                    Ok(None) => {
                        v.draft_error = None;
                        v.keep_edit(cx);
                    }
                    Err(e) => v.draft_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn back_from_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_none() {
            self.reviewed_draft = None;
            self.state.update(cx, |s, cx| s.focus(window, cx));
            cx.notify();
        }
    }

    fn copy_reviewed_draft(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some((draft, _)) = &self.reviewed_draft else { return };
        let answer = self.host.write_clipboard_text(draft.text.clone());
        cx.spawn(async move |this, cx| {
            if let Err(e) = answer.await {
                let _ = this.update(cx, |v, cx| {
                    v.review_error = Some(e);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn discard_reviewed_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((draft, _)) = self.reviewed_draft.as_ref().filter(|_| self.busy.is_none()) else { return };
        self.busy = Some("Discarding the kept draft...");
        let answer = ask::<()>(&self.host, cmd::DISCARD_ACCOUNT_CONFIG_DRAFT, json!({ "token": draft.token }));
        cx.spawn_in(window, async move |this, cx| {
            let result = answer.await;
            let _ = this.update_in(cx, |v, window, cx| {
                v.busy = None;
                v.back_from_draft(window, cx);
                match result {
                    Ok(()) => {
                        v.kept_draft = false;
                        v.draft_error = None;
                        v.keep_edit(cx);
                    }
                    Err(e) => v.draft_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub fn drive(&mut self, action: &str, text: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match action {
            "text" if self.ready() => {
                self.state.update(cx, |s, cx| s.set_value(text, window, cx));
                self.changed(cx);
            }
            "check" => self.check(window, cx),
            "format" => self.format(window, cx),
            "save" => self.save(&Save, window, cx),
            "overwrite" => self.overwrite(window, cx),
            "reload" => self.reload(window, cx),
            "yes" => self.confirm(window, cx),
            "review-kept" => self.review_draft(window, cx),
            "copy-kept" if self.reviewed_draft.is_some() => self.copy_reviewed_draft(window, cx),
            "discard-kept" if self.reviewed_draft.is_some() => self.discard_reviewed_draft(window, cx),
            _ => return false,
        }
        true
    }

    fn act(&self, cx: &Context<Self>, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> OnClick {
        let this = cx.weak_entity();
        Rc::new(move |window, cx| {
            let _ = this.update(cx, |v, cx| f(v, window, cx));
        })
    }
}

impl Render for ConfigEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        if let Some((_, field)) = &self.reviewed_draft {
            let ready = self.busy.is_none();
            let body = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .gap(u(6.))
                .p(u(10.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(u(6.))
                        .child(ui::button("config-kept-copy", p, "Copy draft", ready, self.act(cx, Self::copy_reviewed_draft)))
                        .child(
                            Button::new("config-kept-discard", "Discard draft")
                                .danger()
                                .enabled(ready)
                                .on_click_rc(self.act(cx, Self::discard_reviewed_draft))
                                .render(p),
                        )
                        .child(ui::button("config-kept-back", p, "Back", ready, self.act(cx, Self::back_from_draft))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(ui::inset(p, Editor::new(field).h_full().appearance(false).bordered(false).readonly(true)).p(u(3.))),
                )
                .children(self.review_error.as_ref().map(|e| ui::alert(p, Tone::Trouble, e.clone())));
            let frame = ui::frame(p, "config-kept", "Kept settings draft", u(880.), self.act(cx, Self::back_from_draft), body).h(u(640.));
            return editor_scrim(p, frame).into_any_element();
        }
        let tips = ui::tips_on(window);
        let ready = self.ready();
        let dirty = self.dirty(cx);
        let path = self.host.session_paths().child(&self.account.path, self.file_name());
        let head = div()
            .flex()
            .items_center()
            .gap(u(8.))
            .child(div().flex_none().font_weight(FontWeight::BOLD).child("Edit settings"))
            .child(badge(p, self.account.provider))
            .child(label("config-account", p, self.account.name.as_str(), false, tips).max_w(u(140.)).font_weight(FontWeight::BOLD))
            .child(label("config-path", p, path, true, tips).flex_1())
            .children((dirty || self.recovery).then(|| ui::badge(p, Some(p.info), "Unsaved")));
        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(u(6.))
            .child(ui::button("config-check", p, "Check", ready, self.act(cx, Self::check)))
            .child(ui::button("config-format", p, "Format", ready, self.act(cx, Self::format)))
            .child(ui::primary(
                "config-save",
                p,
                format!("Save  {}+S", crate::keys::primary_modifier()),
                self.can_save(cx),
                self.act(cx, |v, w, cx| v.save(&Save, w, cx)),
            ))
            .child(ui::button("config-reload", p, "Reload", self.busy.is_none() && self.question.is_none(), self.act(cx, Self::reload)))
            .children(
                self.recovery
                    .then(|| ui::button("config-copy-draft", p, "Copy draft", self.busy.is_none(), self.act(cx, Self::copy_draft))),
            )
            .child(div().flex_1())
            .child(ui::note(p, "Applies to sessions started after saving."));
        let conflict = self.conflict.is_some().then(|| {
            ui::alert_content(
                p,
                Tone::Attention,
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(u(6.))
                    .child(div().min_w_0().child("Changed on disk since you opened it. Reload or overwrite to continue."))
                    .child(
                        div()
                            .flex()
                            .gap(u(6.))
                            .child(ui::button("config-conflict-reload", p, "Reload", ready, self.act(cx, Self::reload)))
                            .child(
                                Button::new("config-overwrite", "Overwrite")
                                    .danger()
                                    .enabled(ready)
                                    .on_click_rc(self.act(cx, Self::overwrite))
                                    .render(p),
                            ),
                    ),
            )
        });
        let pos = self.state.read(cx).cursor_position();
        let status = if let Some(work) = self.busy {
            work.to_owned()
        } else if let Some(problem) = &self.problem {
            problem.description()
        } else if self.saved {
            "Saved".into()
        } else if self.valid {
            let count = self.text(cx).split('\n').count();
            format!("Valid · {count} {}", if count == 1 { "line" } else { "lines" })
        } else if self.file.is_some() {
            "Unchecked".into()
        } else if self.recovery {
            "Draft recovered · read-only".into()
        } else {
            "Settings could not be read".into()
        };
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(u(6.))
            .p(u(10.))
            .children(conflict)
            .children(
                self.file
                    .as_ref()
                    .filter(|f| f.will_overwrite_on_sync)
                    .map(|_| ui::alert(p, Tone::Attention, "Sync can replace this file with the parent account's settings.")),
            )
            .child(toolbar)
            .child(
                div().flex_1().min_h_0().child(
                    ui::inset(
                        p,
                        Editor::new(&self.state)
                            .h_full()
                            .appearance(false)
                            .bordered(false)
                            .readonly(self.recovery)
                            .disabled((self.file.is_none() && !self.recovery) || self.question.is_some() || self.busy.is_some()),
                    )
                    .p(u(3.)),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .child(ui::dot(
                        p,
                        if self.problem.is_some() {
                            p.error
                        } else if self.valid {
                            p.ok
                        } else {
                            p.info
                        },
                        8.,
                    ))
                    .child(label("config-status", p, status, false, tips))
                    .children(
                        (self.kept_draft && self.draft_error.is_none() && (dirty || self.recovery))
                            .then(|| ui::note(p, "· Draft kept if Luna restarts")),
                    )
                    .child(div().flex_1())
                    .child(ui::note(p, format!("Ln {}, Col {} · UTF-8 · {}", pos.line + 1, pos.character + 1, self.ending.label()))),
            )
            .children(self.error.as_ref().map(|e| ui::alert(p, Tone::Trouble, e.clone()).id("config-error")))
            .children(self.draft_error.as_ref().map(|e| {
                ui::alert_content(
                    p,
                    Tone::Trouble,
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(u(6.))
                        .child(div().min_w_0().child(e.clone()))
                        .child(ui::button("config-review-kept", p, "Review kept draft", ready, self.act(cx, Self::review_draft))),
                )
                .id("config-draft-error")
            }));
        let frame = ui::frame_title(p, "account-editor", head, u(880.), self.close.clone(), body)
            .h(u(640.))
            .relative()
            .on_action(cx.listener(Self::save));
        let question = self.question.as_ref().map(|question| {
            let (title, body, yes) = match question {
                Question::Reload => ("Reload settings?", "Reload replaces your unsaved text with the file on disk.".into(), "Reload"),
                Question::Invalid { .. } => (
                    "Save invalid settings?",
                    self.problem.as_ref().map_or_else(
                        || "The CLI may refuse to start with this file.".into(),
                        |p| format!("{}. The CLI may refuse to start with this file.", p.description().trim_end_matches('.')),
                    ),
                    "Save anyway",
                ),
            };
            Confirm {
                title: title.into(),
                body: body.into(),
                yes: yes.into(),
                on_yes: self.act(cx, Self::confirm),
                on_no: self.act(cx, |v, _, cx| {
                    v.question = None;
                    cx.notify();
                }),
            }
            .render(p, "config-question")
        });
        editor_scrim(p, frame.children(question)).into_any_element()
    }
}

fn editor_scrim(p: &Palette, frame: impl IntoElement) -> impl IntoElement {
    div()
        .id("config-scrim")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(ui::scrim(p))
        .occlude()
        .child(frame)
}

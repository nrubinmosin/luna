//! A transient, read-only view over the board. The host owns file access.

use crate::host::{Attachment, FileRead, Host, cmd};
use crate::kit::{self, Tipped};
use crate::models::Shell;
use crate::scale::{self, u};
use crate::selector::Selector;
use crate::term::links::markdown_target;
use crate::theme::Palette;
use crate::workspace::Workspace;
use gpui::{
    AnyElement, AppContext, ClickEvent, Context, Div, Entity, FocusHandle, FontWeight, ImageSource, InteractiveElement, IntoElement,
    MouseButton, Overflow, ParentElement, Render, SharedString, StyleRefinement, Styled, Task, Window, div, rems,
};
use gpui_base::text::{TextView, TextViewStyle};
use gpui_component::input::{Editor, EditorState, GutterDecoration, RangeDecoration, RangeDecorationStyle};
use serde::Deserialize;
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

const CHANGE_CHECK: Duration = Duration::from_secs(2);
/// A check that failed is asked again after twice as long each time, up to
/// this many doublings: about a minute.
const CHECK_DOUBLINGS: u32 = 5;

#[cfg(any(test, feature = "shots"))]
pub(crate) mod demo;
#[cfg(test)]
mod tests;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TextFile {
    text: SharedString,
    modified: Option<String>,
    size: Option<usize>,
    encoding: Option<String>,
    line_count: Option<usize>,
}

/// A file an environment's core answered with, checked again before it gets
/// here: within the viewer's limits, and nothing in it but what the reader
/// says of a file.
pub(crate) fn valid_guest_file(value: &serde_json::Value) -> bool {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Reply<'a> {
        text: &'a str,
        line_count: usize,
        modified: &'a str,
        size: u64,
        encoding: &'a str,
        encoding_note: Option<&'a str>,
    }
    Reply::deserialize(value).is_ok_and(|file| {
        // How long the text of so many bytes can get: Windows-1252 decodes
        // one byte into three at most, UTF-16 two into three.
        let (text, size) = (file.text.len() as u64, file.size);
        size <= crate::FILE_MAX
            && match file.encoding {
                "UTF-8" => text <= size,
                "Windows-1252" => text <= 3 * size,
                _ => 2 * text <= 3 * size,
            }
            && !file.text.contains('\0')
            && file.line_count == file.text.lines().count()
            && valid_modified(file.modified)
            && matches!(file.encoding, "UTF-8" | "UTF-16 LE" | "UTF-16 BE" | "Windows-1252")
            && file.encoding_note.is_none_or(|note| note.len() <= 256)
    })
}

/// A time as the reader writes it, which is only ever compared.
pub(crate) fn valid_modified(time: &str) -> bool {
    time.len() <= 64
        && time.ends_with('Z')
        && time.starts_with(|c: char| c.is_ascii_digit() || c == '-')
        && time.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'-' | b':' | b'.' | b'T' | b'Z'))
}

/// How much of an environment's own error is shown.
const GUEST_ERROR_MAX: usize = 512;

struct Document {
    file: TextFile,
    editor: Entity<EditorState>,
    line: Option<usize>,
    endings: &'static str,
    jump: Option<usize>,
}

impl Document {
    fn new(file: TextFile, line: Option<u32>, p: Palette, window: &mut Window, cx: &mut Context<Viewer>) -> Self {
        let text = file.text.replace("\r\n", "\n");
        let line = line.and_then(|number| {
            let last = text.lines().count();
            (last > 0).then(|| (number as usize).clamp(1, last))
        });
        let jump = line.map(|line| text.split_inclusive('\n').take(line - 1).map(str::len).sum::<usize>());
        let editor = cx.new(|cx| {
            let mut editor = EditorState::new(window, cx).searchable(true).line_number(true).soft_wrap(true).default_value(text.clone());
            editor.set_readonly(true, cx);
            if let Some(start) = jump {
                let end = text[start..].find('\n').map_or(text.len(), |i| start + i + 1);
                editor.set_selected_range(start..start, cx);
                editor.create_range_decorations_collection(
                    vec![RangeDecoration::new(start..end).with_style(RangeDecorationStyle::Fill).with_color(p.error.opacity(0.16))],
                    cx,
                );
                editor.create_gutter_decorations_collection(vec![GutterDecoration::new(start..end).with_color(p.error)], cx);
            }
            editor
        });
        let endings = line_endings(&file.text);
        Self { file, editor, line, endings, jump }
    }
}

/// Why the text shown may not be what the file holds now.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stale {
    Changed,
    /// The link the check was asked on is gone, and the check with it.
    Unchecked,
}

struct FileView {
    scope: Attachment,
    path: String,
    line: Option<u32>,
    markdown: bool,
    source: bool,
    read: Option<Result<Document, String>>,
    notice: Option<SharedString>,
    stale: Option<Stale>,
    reloading: bool,
}

pub(crate) struct Viewer {
    host: Arc<dyn Host>,
    shell: Entity<Shell>,
    workspace: Entity<Workspace>,
    home: FocusHandle,
    focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    view: Option<FileView>,
    read: Option<Task<()>>,
    watch: Option<Task<()>>,
    link_press: Option<(gpui::Point<gpui::Pixels>, gpui::Size<gpui::Pixels>)>,
    link_release: bool,
}

impl Viewer {
    pub(crate) fn new(
        host: Arc<dyn Host>,
        shell: Entity<Shell>,
        workspace: Entity<Workspace>,
        home: FocusHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&shell, |_, _, cx| cx.notify()).detach();
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        Self {
            host,
            shell,
            workspace,
            home,
            focus: cx.focus_handle(),
            return_focus: None,
            view: None,
            read: None,
            watch: None,
            link_press: None,
            link_release: false,
        }
    }

    pub(crate) fn open(&mut self, path: String, line: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_on(Attachment::capture(&self.host), path, line, window, cx);
    }

    pub(crate) fn open_on(&mut self, scope: Attachment, path: String, line: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        let markdown =
            extension(scope.session_paths(), &path).is_some_and(|ext| ["md", "markdown"].iter().any(|kind| ext.eq_ignore_ascii_case(kind)));
        let source = !markdown || line.is_some();
        self.load(FileView { scope, path, line, markdown, source, read: None, notice: None, stale: None, reloading: false }, window, cx);
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &mut self.view else { return };
        view.scope = view.scope.present();
        view.notice = None;
        view.reloading = true;
        self.read_file(window, cx);
    }

    fn load(&mut self, view: FileView, window: &mut Window, cx: &mut Context<Self>) {
        self.before_body_change(window, cx);
        self.watch = None;
        self.view = Some(view);
        self.read_file(window, cx);
    }

    /// Reads the file of the view. Text already shown stays until there is
    /// newer text to show in its place.
    fn read_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &self.view else { return };
        let scope = view.scope.clone();
        let guest = scope.session_paths().is_guest();
        let answer = scope.read_text_file(view.path.clone());
        let line = view.line;
        self.read = Some(cx.spawn_in(window, async move |viewer, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let FileRead { contents, modified } = answer.await?;
                    let file = serde_json::from_value::<TextFile>(contents).map_err(|_| "The file reader returned an invalid answer.")?;
                    Ok::<_, String>((file, modified))
                })
                .await;
            // A fast host answer can arrive before the first viewer frame.
            let _ = cx.update(|window, cx| {
                let _ = viewer.update(cx, |viewer, cx| {
                    let p = viewer.shell.read(cx).palette();
                    if result.is_ok() {
                        viewer.before_body_change(window, cx);
                    }
                    let Some(view) = &mut viewer.view else { return };
                    let reloaded = std::mem::take(&mut view.reloading);
                    match result {
                        Ok((file, check)) => {
                            let modified = file.modified.clone();
                            view.read = Some(Ok(Document::new(file, line, p, window, cx)));
                            if reloaded {
                                view.stale = None;
                            }
                            viewer.watch = None;
                            if let Some((check, modified)) = check.zip(modified) {
                                viewer.watch_file(scope, check, modified, cx);
                            }
                        }
                        Err(error) => {
                            let error = if guest { error.chars().take(GUEST_ERROR_MAX).collect() } else { error };
                            if matches!(view.read, Some(Ok(_))) {
                                view.notice =
                                    Some(format!("Could not reload the file. {}", scope.session_paths().display_message(&error)).into());
                            } else {
                                view.read = Some(Err(error));
                            }
                        }
                    }
                    cx.notify();
                });
            });
        }));
        cx.notify();
    }

    fn watch_file(
        &mut self,
        scope: Attachment,
        check: Box<dyn Fn() -> crate::host::Answer + Send + Sync>,
        modified: String,
        cx: &mut Context<Self>,
    ) {
        self.watch = Some(cx.spawn(async move |viewer, cx| {
            let (mut failed, mut skip) = (0, 0);
            let stale = loop {
                cx.background_executor().timer(CHANGE_CHECK).await;
                if scope.ensure_current().is_err() {
                    break Stale::Unchecked;
                }
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                match check().await {
                    Ok(value) if value == modified.as_str() => failed = 0,
                    Err(_) if scope.ensure_current().is_err() => break Stale::Unchecked,
                    // A slow or busy core, not the file: a file that went away
                    // is an answer there. A core that a filesystem holds up is
                    // left alone for longer each time.
                    Err(_) if scope.session_paths().is_guest() => {
                        failed = CHECK_DOUBLINGS.min(failed + 1);
                        skip = (1 << failed) - 1;
                    }
                    _ => break Stale::Changed,
                }
            };
            let _ = viewer.update(cx, |viewer, cx| {
                if let Some(view) = &mut viewer.view {
                    viewer.link_press = None;
                    view.stale = Some(stale);
                    cx.notify();
                }
            });
        }));
    }

    fn before_body_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.link_press = None;
        self.link_release = false;
        if self.focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
    }

    fn set_source(&mut self, source: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.view.as_ref().is_some_and(|view| view.source != source) {
            self.before_body_change(window, cx);
            self.view.as_mut().unwrap().source = source;
            cx.notify();
        }
    }

    fn remember_focus(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.focus.contains_focused(window, cx) {
            self.return_focus = window.focused(cx);
        }
    }

    pub(crate) fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.has_focus(window, cx) {
            return false;
        }
        let Some(view) = &self.view else { return false };
        let Some(Ok(doc)) = &view.read else { return false };
        let editor = doc.editor.clone();
        self.set_source(true, window, cx);
        editor.update(cx, |editor, cx| editor.open_search(false, cx));
        cx.notify();
        true
    }

    pub(crate) fn has_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    pub(crate) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.view.take().is_none() {
            return false;
        }
        self.read = None;
        self.watch = None;
        let previous = self.return_focus.take();
        if self.focus.contains_focused(window, cx) {
            let target = previous.filter(|target| self.home.contains(target, window)).unwrap_or_else(|| self.home.clone());
            window.focus(&target, cx);
        }
        cx.notify();
        true
    }

    #[cfg(test)]
    pub(crate) fn opened(&self) -> Option<(&str, Option<u32>, Option<&str>)> {
        let view = self.view.as_ref()?;
        Some((&view.path, view.line, view.read.as_ref().and_then(|result| result.as_ref().err()).map(String::as_str)))
    }

    #[cfg(any(test, feature = "shots"))]
    pub(crate) fn demo_changed(&mut self, link_lost: bool, cx: &mut Context<Self>) {
        if let Some(view) = &mut self.view {
            view.stale = Some(if link_lost { Stale::Unchecked } else { Stale::Changed });
            if link_lost {
                view.notice = Some("Could not reload the file. The environment did not answer in time.".into());
            }
            cx.notify();
        }
    }

    fn follow(&mut self, destination: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &mut self.view else { return };
        match markdown_target(destination, &view.path, view.scope.session_paths().windows()) {
            Ok(path) if path != view.path => {
                let scope = view.scope.present();
                self.open_on(scope, path, None, window, cx);
            }
            Ok(_) => {}
            Err(error) => {
                view.notice = Some(error.into());
                cx.notify();
            }
        }
    }

    fn open_folder(&mut self, cx: &mut Context<Self>) {
        self.open_elsewhere(cmd::OPEN_TEXT_FILE_FOLDER, "Could not open the folder.", cx);
    }

    fn has_editor(&self, view: &FileView, cx: &Context<Self>) -> bool {
        !view.scope.session_paths().is_guest() && (cfg!(windows) || !self.workspace.read(cx).prefs().editor.trim().is_empty())
    }

    fn open_editor(&mut self, cx: &mut Context<Self>) {
        if self.view.as_ref().is_some_and(|view| self.has_editor(view, cx)) {
            self.open_elsewhere(cmd::OPEN_TEXT_FILE_EDITOR, "Could not open in editor.", cx);
        }
    }

    fn open_elsewhere(&mut self, command: &str, failure: &'static str, cx: &mut Context<Self>) {
        // Neither the file manager nor the editor of This PC opens a path of
        // an environment. The host refuses it too.
        let Some(view) = self.view.as_ref().filter(|view| !view.scope.session_paths().is_guest()) else { return };
        let path = view.path.clone();
        let result = view.scope.present().call(command, json!({ "path": path }));
        cx.spawn(async move |viewer, cx| {
            if let Err(error) = result.await {
                let _ = viewer.update(cx, |viewer, cx| {
                    if let Some(view) = viewer.view.as_mut().filter(|v| v.path == path) {
                        view.notice = Some(format!("{failure} {error}").into());
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn copy_path(&mut self, cx: &mut Context<Self>) {
        let Some(view) = &mut self.view else { return };
        if view.scope.session_paths().is_guest() && view.path.chars().any(char::is_control) {
            view.notice = Some("A path with control characters cannot be copied.".into());
            cx.notify();
            return;
        }
        let copy = view.scope.present().write_clipboard_text(view.path.clone());
        let path = view.path.clone();
        cx.spawn(async move |viewer, cx| {
            let result = copy.await;
            let _ = viewer.update(cx, |viewer, cx| {
                if let Some(view) = viewer.view.as_mut().filter(|v| v.path == path) {
                    view.notice = Some(match result {
                        Ok(()) => "Path copied.".into(),
                        Err(error) => format!("Could not copy the path. {error}").into(),
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(view) = &self.view else { return div() };
        let p = self.shell.read(cx).palette();
        let tips = kit::tips_on(window);
        let paths = view.scope.session_paths();
        let show_editor = self.has_editor(view, cx);
        let view = self.view.as_mut().expect("viewer is open");
        let mut header = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(u(8.))
            .px(u(10.))
            .py(u(6.))
            .rounded_t(u(kit::R_FRAME))
            .bg(kit::head(&p))
            .shadow(kit::under_bar(&p));
        let name = file_name(paths, &view.path);
        let path = if paths.is_guest() { paths.display(&view.path).into_owned() } else { kit::text::visible(&view.path) };
        header = header.child(
            div()
                .flex()
                .flex_1()
                .min_w(u(if show_editor { 98. } else { 130. }))
                .items_center()
                .gap(u(8.))
                .child(label("viewer-name", kit::text::visible(name).into(), tips, &p).max_w(u(175.)).font_weight(FontWeight::BOLD))
                .child(kit::path_text(&p, path).flex_1().min_w(u(if show_editor { 20. } else { 34. })).id("viewer-path").tip(
                    tips,
                    &p,
                    vec![kit::text::visible(&view.path).into()],
                )),
        );
        if view.markdown && matches!(view.read, Some(Ok(_))) {
            let choices = [("Rendered", false), ("Source", true)]
                .into_iter()
                .map(|(label, source)| {
                    let entity = cx.entity().downgrade();
                    let change: kit::OnClick = std::rc::Rc::new(move |window, cx| {
                        let _ = entity.update(cx, |viewer, cx| viewer.set_source(source, window, cx));
                    });
                    (label.into(), view.source == source, change)
                })
                .collect();
            header = header.child(div().flex_none().child(kit::segmented("viewer-mode", &p, choices, true)));
        }
        if show_editor {
            header = header.child(editor_button("viewer-open-editor", &p, cx));
        }
        if !paths.is_guest() {
            header = header.child(folder_button("viewer-folder", &p, cx));
        }
        header = header.child(copy_button("viewer-copy-path", &p, cx));
        let entity = cx.entity().downgrade();
        header = header.child(
            kit::close_box("viewer-close", &p, move |window, cx| {
                let _ = entity.update(cx, |viewer, cx| viewer.close(window, cx));
            })
            .tip(tips, &p, vec!["Close (Esc)".into()]),
        );
        let (body, footer, color): (_, SharedString, _) = match &mut view.read {
            None => (center("Reading file…", kit::Tone::Working, &p), "Reading".into(), p.info),
            Some(Err(error)) => read_error(error, paths, tips, show_editor, &p, cx),
            Some(Ok(doc)) => {
                let body = if view.source {
                    if let Some(start) = doc.jump.take() {
                        // The editor can reveal the target only after its wrapped rows are laid out.
                        let editor = doc.editor.downgrade();
                        window.on_next_frame(move |_, cx| {
                            let _ = editor.update(cx, |editor, cx| {
                                if editor.selected_range() == (start..start) {
                                    editor.set_selected_range(start..start, cx);
                                }
                            });
                        });
                    }
                    div()
                        .id("viewer-source")
                        .selector(|| "viewer-source".into())
                        .size_full()
                        .child(Editor::new(&doc.editor).appearance(false).readonly(true).size_full().text_size(scale::text()))
                        .into_any_element()
                } else {
                    rendered(&view.path, paths.windows(), &doc.file.text, &p, cx)
                };
                (body, status(view.markdown, view.line, extension(paths, &view.path), doc), p.ok)
            }
        };
        let primary = crate::keys::primary_modifier();
        let shortcuts = format!("Esc closes · {primary}+F finds · {primary}+C copies the selection");
        let reloading = view.reloading;
        let reload = view.stale.map(|stale| {
            let entity = cx.entity().downgrade();
            let said = match stale {
                Stale::Changed => "The file changed on disk.",
                Stale::Unchecked => "The connection was interrupted. Later changes to the file do not show here.",
            };
            let alert = kit::alert(&p, kit::Tone::Attention, said).flex().items_center().justify_between().gap(u(8.)).child(
                div().relative().flex_none().child(
                    kit::Button::new("viewer-reload", if reloading { "Reloading…" } else { "Reload" })
                        .enabled(!reloading)
                        .on_click(move |window, cx| {
                            let _ = entity.update(cx, |v, cx| v.reload(window, cx));
                        })
                        .render(&p),
                ),
            );
            div().flex_none().p(u(6.)).child(alert)
        });
        let well = div()
            .size_full()
            .flex()
            .flex_col()
            .children(reload)
            .child(div().flex_1().min_h_0().child(body))
            .children(view.notice.as_ref().map(|message| {
                kit::marked(&p, kit::Tone::Attention, label("viewer-notice", message.clone(), tips, &p)).flex_none().mx(u(12.)).mt(u(4.))
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(8.))
                    .px(u(12.))
                    .py(u(5.))
                    .text_color(p.text_dim)
                    .child(kit::dot(&p, color, 6.).flex_none())
                    .child(label("viewer-status", footer, tips, &p).flex_1())
                    .child(label("viewer-shortcuts", shortcuts.into(), tips, &p).max_w(gpui::relative(0.56))),
            );
        let frame = div()
            .id("viewer")
            .selector(|| "viewer".to_owned())
            .size_full()
            .flex()
            .flex_col()
            .min_w_0()
            .rounded(u(kit::R_FRAME))
            .bg(p.board)
            .text_color(p.text)
            .shadow(kit::cast(&p))
            .track_focus(&self.focus)
            .capture_any_mouse_down(cx.listener(|v, event: &gpui::MouseDownEvent, window, cx| {
                if event.button == MouseButton::Left {
                    v.remember_focus(window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _, window, cx| {
                    if !v.focus.contains_focused(window, cx) {
                        window.focus(&v.focus, cx);
                    }
                }),
            )
            .child(header)
            .child(
                div().flex_1().min_h_0().m(u(8.)).child(
                    div()
                        .size_full()
                        .rounded(u(kit::R_WELL))
                        .bg(if p.dark { p.well } else { p.surface })
                        .shadow(kit::sunk(&p))
                        .overflow_hidden()
                        .child(well),
                ),
            );
        div().absolute().inset_0().rounded(u(kit::R_FRAME)).bg(kit::scrim(&p)).p(u(10.)).occlude().child(crate::motion::come_in(
            "viewer-entrance",
            false,
            frame,
        ))
    }
}

/// A file's name by the rules of the machine that holds it. This PC's are its
/// own system's: only on Windows does a backslash part the folders.
fn file_name(paths: crate::SessionPaths, path: &str) -> &str {
    if paths.is_guest() { paths.leaf(path) } else { Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or(path) }
}

/// That name's extension.
fn extension(paths: crate::SessionPaths, path: &str) -> Option<&str> {
    file_name(paths, path).rsplit_once('.').filter(|(stem, _)| !stem.is_empty()).map(|(_, ext)| ext)
}

fn status(markdown: bool, requested: Option<u32>, extension: Option<&str>, doc: &Document) -> SharedString {
    let kind = if markdown {
        "Markdown".into()
    } else {
        match extension {
            Some("rs") => "Rust".into(),
            Some("txt") | None => "Text".into(),
            Some(ext) => kit::text::visible(&ext.to_ascii_uppercase()),
        }
    };
    let size = doc.file.size.unwrap_or(doc.file.text.len());
    let size = if size < 1024 { format!("{size} B") } else { format!("{:.1} KiB", size as f64 / 1024.) };
    let encoding = doc.file.encoding.as_deref().unwrap_or("UTF-8");
    let endings = doc.endings;
    let lines = if markdown { String::new() } else { doc.file.line_count.map_or_else(String::new, |count| format!(" · {count} lines")) };
    let mut status = format!("{kind}{lines} · {size} · {encoding}{endings} · read-only");
    if let Some(requested) = requested {
        match doc.line {
            Some(line) if line != requested as usize => status.push_str(&format!(" · Line {line} (requested {requested})")),
            Some(line) => status.push_str(&format!(" · Line {line}")),
            None => status.push_str(&format!(" · Line {requested} is unavailable")),
        }
    }
    status.into()
}

fn line_endings(text: &str) -> &'static str {
    let crlf = text.match_indices("\r\n").count();
    let lf = text.bytes().filter(|&b| b == b'\n').count();
    let cr = text.bytes().filter(|&b| b == b'\r').count();
    match (lf - crlf, crlf, cr - crlf) {
        (0, 0, 0) => "",
        (_, 0, 0) => " · LF",
        (0, _, 0) => " · CRLF",
        (0, 0, _) => " · CR",
        _ => " · Mixed endings",
    }
}

fn copy_button(id: &'static str, p: &Palette, cx: &Context<Viewer>) -> gpui::Stateful<Div> {
    let entity = cx.entity().downgrade();
    kit::Button::new(id, "Copy path")
        .on_click(move |_, cx| {
            let _ = entity.update(cx, Viewer::copy_path);
        })
        .render(p)
}

fn folder_button(id: &'static str, p: &Palette, cx: &Context<Viewer>) -> gpui::Stateful<Div> {
    let entity = cx.entity().downgrade();
    kit::Button::new(id, "Open folder")
        .on_click(move |_, cx| {
            let _ = entity.update(cx, Viewer::open_folder);
        })
        .render(p)
}

fn editor_button(id: &'static str, p: &Palette, cx: &Context<Viewer>) -> gpui::Stateful<Div> {
    let entity = cx.entity().downgrade();
    kit::Button::new(id, "Open in editor")
        .gel()
        .on_click(move |_, cx| {
            let _ = entity.update(cx, Viewer::open_editor);
        })
        .render(p)
}

fn read_error(
    error: &str,
    paths: crate::SessionPaths,
    tips: bool,
    show_editor: bool,
    p: &Palette,
    cx: &Context<Viewer>,
) -> (AnyElement, SharedString, gpui::Hsla) {
    let (heading, detail, footer, tone, color) = match error {
        "not a text file" => ("Not a text file", Some("The viewer shows text and Markdown."), "Not shown", kit::Tone::Working, p.info),
        "file does not exist" => {
            ("File not found", Some("This file is gone or moved. You can still copy its path."), "Missing", kit::Tone::Trouble, p.error)
        }
        _ => (error, None, "File unavailable", kit::Tone::Trouble, p.error),
    };
    let shown = paths.display_message(heading);
    let body = div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(u(8.))
        .p(u(14.))
        .child(kit::alert(p, tone, shown.as_ref().to_owned()).id("viewer-read-error").tip(
            tips && shown != heading,
            p,
            vec![paths.full_display(error).into_owned().into()],
        ))
        .children(detail.map(|detail| div().text_center().child(detail)))
        .child(
            div()
                .flex()
                .flex_wrap()
                .justify_center()
                .gap(u(6.))
                .children((show_editor && error == "not a text file").then(|| editor_button("viewer-error-editor", p, cx)))
                .child(copy_button("viewer-error-copy", p, cx))
                .children((!paths.is_guest()).then(|| folder_button("viewer-error-folder", p, cx))),
        );
    (body.into_any_element(), footer.into(), color)
}

fn label(id: &'static str, text: SharedString, tips: bool, p: &Palette) -> gpui::Stateful<Div> {
    div().id(id).min_w_0().truncate().child(text.clone()).tip(tips, p, vec![text])
}

fn center(message: impl Into<SharedString>, tone: kit::Tone, p: &Palette) -> AnyElement {
    div().size_full().flex().items_center().justify_center().p(u(14.)).child(kit::alert(p, tone, message)).into_any_element()
}

#[cfg(test)]
thread_local! {
    static SUPPRESSED_IMAGES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn rendered(path: &str, windows: bool, text: &SharedString, p: &Palette, cx: &mut Context<Viewer>) -> AnyElement {
    let viewer = cx.entity().downgrade();
    let palette = *p;
    let mut table = StyleRefinement::default();
    table.overflow.x = Some(Overflow::Scroll);
    let style = TextViewStyle::default()
        .with_dark(p.dark)
        .with_foreground(p.text)
        .with_muted_foreground(p.text_dim)
        .with_link(p.accent())
        .with_selection(p.sel_bg.opacity(0.35))
        .with_code_background(p.surface)
        .with_border(p.raise)
        .with_paragraph_gap(rems(0.45))
        .with_heading(move |level| {
            StyleRefinement::default()
                .font_weight(FontWeight::BOLD)
                .text_size(u(match level {
                    1 => 21.,
                    2 => 17.,
                    _ => 15.,
                }))
                .text_color(if level == 1 { palette.markdown_heading() } else { palette.text })
        })
        .with_code_block(StyleRefinement::default().rounded(u(kit::R_WELL)).bg(p.ground).shadow(kit::sunk(p)))
        .with_table(table)
        .with_table_head(StyleRefinement::default().bg(p.board).text_color(p.text_dim));
    let current = path.to_owned();
    let markdown = TextView::markdown(SharedString::from(format!("viewer-markdown-{path}")), text.clone())
        .style(style)
        .markdown_raw_html(false)
        // The resolver is authoritative even for an image's size probe and
        // embedded data. Nothing is loaded when the custom source says None.
        .image_source(|_uri| {
            #[cfg(test)]
            SUPPRESSED_IMAGES.with(|images| images.borrow_mut().push(_uri.to_string()));
            ImageSource::Custom(Arc::new(|_, _| None))
        })
        .on_link_click(move |destination, event, window, cx| {
            if matches!(event, ClickEvent::Mouse(click) if click.up.button == MouseButton::Left) {
                let _ = viewer.update(cx, |viewer, cx| {
                    if std::mem::take(&mut viewer.link_release) {
                        viewer.follow(destination, window, cx);
                    }
                });
            }
        })
        .link_tooltip(move |destination, window, cx| {
            let label = match markdown_target(destination, &current, windows) {
                Ok(path) => kit::text::visible(&path).into(),
                Err(reason) => reason.into(),
            };
            kit::tip::tip(&palette, vec![label])(window, cx)
        })
        .blockquote_style(StyleRefinement::default().border_0().rounded(u(kit::R_WELL)).bg(p.board))
        .inline_code_style(StyleRefinement::default().bg(p.board).text_color(p.text))
        .selectable(true)
        .scrollable(true)
        .size_full()
        .max_w(u(780.))
        .px(u(20.))
        .py(u(16.))
        .font_family(crate::theme::UI_FONT_FAMILY)
        .text_size(u(14.));
    // TextView only exposes link hit-testing on release and synthesizes its own
    // press. Require the real press at the same text position, with no scroll
    // or viewport resize between the two events.
    let viewer = cx.entity().downgrade();
    let gestures = gpui::canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let keyboard = viewer.clone();
            window.on_key_event(move |_: &gpui::KeyDownEvent, phase, _, cx| {
                if phase.capture() {
                    let _ = keyboard.update(cx, |viewer, _| viewer.link_press = None);
                }
            });
            let scroll = viewer.clone();
            window.on_mouse_event(move |_: &gpui::ScrollEvent, phase, _, cx| {
                if phase.capture() {
                    let _ = scroll.update(cx, |viewer, _| viewer.link_press = None);
                }
            });
            let viewer = viewer.clone();
            window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, window, cx| {
                if phase.capture() {
                    let _ = viewer.update(cx, |viewer, _| {
                        let press = viewer.link_press.take();
                        viewer.link_release = event.button == MouseButton::Left && press == Some((event.position, window.viewport_size()));
                    });
                }
            });
        },
    )
    .absolute()
    .inset_0();
    div()
        .id("viewer-rendered")
        .selector(|| "viewer-rendered".into())
        .relative()
        .size_full()
        .flex()
        .justify_center()
        .capture_any_mouse_down(cx.listener(|viewer, event: &gpui::MouseDownEvent, window, _| {
            viewer.link_press = (event.button == MouseButton::Left).then(|| (event.position, window.viewport_size()));
        }))
        .child(markdown)
        .child(gestures)
        .into_any_element()
}

//! File I/O and transfer run off the UI thread. Only this pane can approve
//! insertion after the guest's paths have been checked.

use super::{Phase, TermMode, TermPane};
use crate::guest_attachment::{self as wire, Item, Reply, Request};
use crate::host::Attachment;
use crate::selector::Selector;
use base64::{Engine, engine::general_purpose::STANDARD};
use futures::future::{Either, select};
use gpui::prelude::*;
use gpui::{App, Context, Div, SharedString, Stateful, div};
use std::fs::{File, OpenOptions};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::Duration;

const CANCELED: &str = "Attachment paste canceled.";
const FOLDER: &str = "Folders cannot be pasted. Put the folder in projects, or clone it there.";
const UNREADABLE: &str = "An attachment could not be read.";
const REFUSED: &str = "The environment could not receive the attachments.";

pub(super) enum Source {
    Files(Vec<PathBuf>),
    Picture(Vec<u8>),
}

pub(super) enum Status {
    Running(Running),
    Error(String),
}

pub(super) struct Running {
    progress: Arc<Progress>,
    inserting: bool,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.progress.cancel.store(true, Relaxed);
    }
}

#[derive(Default)]
struct Progress {
    cancel: AtomicBool,
    total: AtomicU64,
    written: AtomicU64,
}

impl Progress {
    fn check(&self) -> Result<(), &'static str> {
        if self.cancel.load(Relaxed) { Err(CANCELED) } else { Ok(()) }
    }
}

struct Input {
    item: Item,
    bytes: Box<dyn Read + Send>,
}

fn local_file(path: &Path) -> Result<Input, &'static str> {
    let m = std::fs::symlink_metadata(path).map_err(|_| UNREADABLE)?;
    if m.is_dir() {
        return Err(FOLDER);
    }
    if !m.is_file() || !path.is_absolute() {
        return Err(UNREADABLE);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A replaced file must not turn a paste into a blocking FIFO open.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT. Check metadata on the opened object.
        options.custom_flags(0x0020_0000);
    }
    let file: File = options.open(path).map_err(|_| UNREADABLE)?;
    let m = file.metadata().map_err(|_| UNREADABLE)?;
    if !m.is_file() {
        return Err(UNREADABLE);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(UNREADABLE);
        }
    }
    let name = path.file_name().ok_or(UNREADABLE)?.to_string_lossy();
    Ok(Input { item: Item { name: wire::clean_name(&name), size: m.len() }, bytes: Box::new(file) })
}

fn prepare(source: Source, progress: &Progress) -> Result<(Vec<Item>, Vec<Box<dyn Read + Send>>), &'static str> {
    let inputs = match source {
        Source::Files(paths) => {
            if paths.is_empty() || paths.len() > wire::MAX_FILES {
                return Err("Paste or drop up to 20 files at a time.");
            }
            paths
                .iter()
                .map(|path| {
                    progress.check()?;
                    local_file(path)
                })
                .collect::<Result<Vec<_>, _>>()?
        }
        Source::Picture(png) => {
            vec![Input { item: Item { name: "image.png".into(), size: png.len() as u64 }, bytes: Box::new(Cursor::new(png)) }]
        }
    };
    let (files, streams): (Vec<_>, Vec<_>) = inputs.into_iter().map(|input| (input.item, input.bytes)).unzip();
    progress.total.store(wire::checked_size(&files)?, Relaxed);
    Ok((files, streams))
}

async fn ask(link: &Attachment, request: Request) -> Result<Reply, &'static str> {
    let args = serde_json::to_value(request).map_err(|_| REFUSED)?;
    let result = link.call(wire::COMMAND, args).await.map_err(|_| REFUSED)?;
    serde_json::from_value(result).map_err(|_| REFUSED)
}

async fn upload(link: &Attachment, chat: String, generation: u64, source: Source, p: Arc<Progress>) -> Result<String, &'static str> {
    let (files, streams) = prepare(source, &p)?;
    p.check()?;
    let Reply::Begun { ticket } = ask(link, Request::Begin { chat: chat.clone(), generation, files: files.clone() }).await? else {
        return Err(REFUSED);
    };
    if !wire::valid_ticket(&ticket) {
        return Err(REFUSED);
    }
    let result = copy(link, &ticket, &files, streams, &p).await;
    let result = async {
        result?;
        p.check()?;
        let reply = ask(link, Request::Ready { ticket: ticket.clone() }).await?;
        if wire::verify_paths(&chat, &ticket, &files, &reply) { p.check() } else { Err(REFUSED) }
    }
    .await;
    match result {
        Ok(()) => Ok(ticket),
        Err(e) => {
            let _ = ask(link, Request::Cancel { ticket }).await;
            Err(e)
        }
    }
}

async fn copy(
    link: &Attachment,
    ticket: &str,
    files: &[Item],
    streams: Vec<Box<dyn Read + Send>>,
    p: &Progress,
) -> Result<(), &'static str> {
    let mut buffer = vec![0; wire::CHUNK];
    for (index, (file, mut input)) in files.iter().zip(streams).enumerate() {
        let mut left = file.size;
        while left > 0 {
            p.check()?;
            let size = left.min(buffer.len() as u64) as usize;
            let bytes = &mut buffer[..size];
            input.read_exact(bytes).map_err(|_| UNREADABLE)?;
            p.check()?;
            let request = Request::Chunk { ticket: ticket.to_owned(), index, data: STANDARD.encode(bytes) };
            if !matches!(ask(link, request).await?, Reply::Done) {
                return Err(REFUSED);
            }
            p.written.fetch_add(size as u64, Relaxed);
            left -= size as u64;
        }
        p.check()?;
        if input.read(&mut buffer[..1]).map_err(|_| UNREADABLE)? != 0 {
            return Err("An attachment changed while Luna was reading it.");
        }
    }
    Ok(())
}

impl TermPane {
    #[cfg(feature = "shots")]
    pub(crate) fn demo_attachment(&mut self, state: crate::demo::TermDemo, cx: &mut Context<Self>) {
        use crate::demo::TermDemo;
        self.attachment = match state {
            TermDemo::AttachmentProgress => {
                let progress = Arc::new(Progress::default());
                progress.total.store(100, Relaxed);
                progress.written.store(42, Relaxed);
                Some(Status::Running(Running { progress, inserting: false }))
            }
            TermDemo::AttachmentError => Some(Status::Error(REFUSED.into())),
            TermDemo::AttachmentFolder => Some(Status::Error(FOLDER.into())),
            _ => return,
        };
        cx.notify();
    }

    pub(super) fn cancel_attachment(&self) {
        if let Some(Status::Running(run)) = &self.attachment
            && !run.inserting
        {
            run.progress.cancel.store(true, Relaxed);
        }
    }

    pub(super) fn attachment_error(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        if !matches!(self.attachment, Some(Status::Running(_))) {
            self.attachment = Some(Status::Error(message.into()));
            cx.notify();
        }
    }

    pub(super) fn start_attachment(&mut self, source: Source, cx: &mut Context<Self>) {
        let Phase::Live(generation) = self.phase else { return };
        if self.login_scope.is_some() || !self.accepts_input(cx) || matches!(self.attachment, Some(Status::Running(_))) {
            return;
        }
        let progress = Arc::new(Progress::default());
        self.attachment = Some(Status::Running(Running { progress: progress.clone(), inserting: false }));
        cx.notify();
        let (link, chat) = (self.scope.clone(), self.spec.id.clone());
        let (sender, state) = (link.clone(), progress.clone());
        let worker = cx.background_spawn(async move { upload(&sender, chat, generation, source, state).await });
        let ticks = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let mut worker = Box::pin(worker);
            let uploaded = loop {
                match select(worker, Box::pin(ticks.timer(Duration::from_millis(125)))).await {
                    Either::Left((result, _)) => break result,
                    Either::Right(((), pending)) => {
                        worker = pending;
                        if !this
                            .update(cx, |pane, cx| {
                                let current = pane.attachment_current(&link, generation, cx);
                                cx.notify();
                                current
                            })
                            .unwrap_or(false)
                        {
                            progress.cancel.store(true, Relaxed);
                        }
                    }
                }
            };
            let result = match uploaded {
                Ok(ticket) => {
                    let insert = this
                        .update(cx, |pane, cx| {
                            if !pane.attachment_current(&link, generation, cx) || progress.check().is_err() {
                                return None;
                            }
                            if let Some(Status::Running(run)) = &mut pane.attachment {
                                run.inserting = true;
                            }
                            cx.notify();
                            let bracketed = pane.mode().contains(TermMode::BRACKETED_PASTE);
                            Some(
                                link.call(wire::COMMAND, serde_json::to_value(Request::Insert { ticket: ticket.clone(), bracketed }).ok()?),
                            )
                        })
                        .ok()
                        .flatten();
                    match insert {
                        Some(insert) => {
                            if insert.await.is_ok_and(|reply| reply.is_null()) {
                                Ok(())
                            } else {
                                Err(REFUSED)
                            }
                        }
                        None => {
                            let cleanup = Request::Cancel { ticket };
                            let link = link.clone();
                            let _ = cx.background_executor().spawn(async move { ask(&link, cleanup).await }).await;
                            Err(CANCELED)
                        }
                    }
                }
                Err(e) => Err(e),
            };
            let _ = this.update(cx, |pane, cx| {
                if result.is_ok() && pane.attachment_current(&link, generation, cx) {
                    pane.follow_input();
                }
                pane.attachment = result.err().map(|message| Status::Error(message.into()));
                cx.notify();
            });
        })
        .detach();
    }

    fn attachment_current(&self, link: &Attachment, generation: u64, cx: &App) -> bool {
        self.scope.same(link) && matches!(self.phase, Phase::Live(g) if g == generation) && self.accepts_input(cx)
    }

    pub(super) fn attachment_strip(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let shell = self.models.shell.read(cx).palette();
        let (text, button, failed) = match self.attachment.as_ref()? {
            Status::Error(error) => (error.clone(), Some("Dismiss"), true),
            Status::Running(run) if run.inserting => ("Inserting attachments...".into(), None, false),
            Status::Running(run) if run.progress.check().is_err() => ("Canceling attachment paste...".into(), None, false),
            Status::Running(run) => {
                let total = run.progress.total.load(Relaxed);
                let written = run.progress.written.load(Relaxed);
                let progress = if let Some(percent) = (written * 100).checked_div(total) {
                    format!("Sending attachments... {}%", percent.min(100))
                } else {
                    "Preparing attachments...".into()
                };
                (progress, Some("Cancel"), false)
            }
        };
        let button = button.map(|button| {
            div()
                .id("term-attachment-action")
                .selector(|| "term-attachment-action".into())
                .flex_none()
                .on_click(cx.listener(|pane, _, _, cx| {
                    if matches!(pane.attachment, Some(Status::Error(_))) {
                        pane.attachment = None;
                    } else {
                        pane.cancel_attachment();
                    }
                    cx.notify();
                }))
                .child(crate::kit::face(&shell, button))
        });
        Some(
            div()
                .id("term-attachment")
                .selector(|| "term-attachment".into())
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .flex()
                .items_center()
                .gap(super::u(8.))
                .px(super::u(8.))
                .py(super::u(2.))
                .bg(if failed { shell.error } else { shell.info })
                .text_color(shell.on_status)
                .border_b_1()
                .border_color(shell.frame)
                .child(div().flex_1().min_w_0().child(SharedString::from(text)))
                .children(button),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_is_refused_before_any_file_transfer() {
        let folder = std::env::current_dir().unwrap();
        assert!(matches!(prepare(Source::Files(vec![folder]), &Progress::default()), Err(FOLDER)));
    }

    #[test]
    fn an_explicitly_selected_file_is_opened_with_a_sanitized_name() {
        let fixture = tempfile::tempdir().unwrap();
        let file = fixture.path().join("example.png");
        std::fs::write(&file, b"fixture").unwrap();
        let mut input = local_file(&file).unwrap();
        assert_eq!(input.item.name, "example.png");
        let mut bytes = Vec::new();
        input.bytes.read_to_end(&mut bytes).unwrap();
        assert_eq!(input.item.size, bytes.len() as u64);
        assert!(!bytes.is_empty());
    }
}

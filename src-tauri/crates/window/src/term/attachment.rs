//! File I/O and transfer run off the UI thread. Only this pane can approve
//! insertion after the guest's paths have been checked.

use super::{Phase, Queued, TermMode, TermPane};
use crate::guest_attachment::{self as wire, Item, Reply, Request};
use crate::host::Attachment;
use crate::selector::Selector;
use base64::{Engine, engine::general_purpose::STANDARD};
use futures::future::{Either, select};
use gpui::prelude::*;
use gpui::{BackgroundExecutor, Context, Div, SharedString, Stateful, div};
use std::cell::Cell;
use std::fs::{File, OpenOptions};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const CANCELED: &str = "Attachment paste canceled.";
const FOLDER: &str = "Folders cannot be pasted. Put the folder in projects, or clone it there.";
const UNREADABLE: &str = "An attachment could not be read.";
const REFUSED: &str = "The environment could not receive the attachments.";
const CHANGED: &str = "An attachment changed while Luna was reading it.";
const BUSY: &str = "An attachment paste is already in progress.";
pub(super) const LEFT_BOARD: &str = "Attachment canceled because the chat left the board.";

fn report_failure(message: &str) {
    let activity = match message {
        FOLDER => "folder",
        UNREADABLE => "read",
        REFUSED => "refused",
        CHANGED => "changed",
        BUSY => "busy",
        _ => "limits",
    };
    crate::diagnostics::report("attachment-failed", activity, 1);
}

#[derive(Default)]
pub(super) struct ClipboardRead(pub(super) Rc<Cell<bool>>);
impl gpui::Global for ClipboardRead {}

pub(super) enum Source {
    Files(Vec<PathBuf>),
    Picture(Vec<u8>),
}

pub(super) enum Status {
    Running(Running),
    Error(String),
}

impl Status {
    pub(super) fn message(&self) -> String {
        let run = match self {
            Self::Error(error) => return error.clone(),
            Self::Running(run) => run,
        };
        let total = run.progress.total.load(Relaxed);
        let written = run.progress.written.load(Relaxed);
        let mut message = if run.publishing {
            "Publishing attachments...".into()
        } else if let Some(percent) = (written * 100).checked_div(total) {
            format!("Sending attachments... {}%", percent.min(100))
        } else {
            "Preparing attachments...".into()
        };
        if let Some(notice) = &run.notice {
            message.push(' ');
            message.push_str(notice);
        }
        message
    }
}

pub(super) struct Running {
    progress: Arc<Progress>,
    link: Attachment,
    generation: u64,
    background: BackgroundExecutor,
    publishing: bool,
    notice: Option<String>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.progress.cancel.store(true, Relaxed);
        if let Some(ticket) = self.progress.ticket.lock().unwrap().take() {
            let link = self.link.clone();
            self.background.spawn(async move { cancel(&link, ticket).await }).detach();
        }
    }
}

#[derive(Default)]
struct Progress {
    cancel: AtomicBool,
    total: AtomicU64,
    written: AtomicU64,
    ticket: Mutex<Option<String>>,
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
    if !path.is_absolute() {
        return Err(UNREADABLE);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Resolve the selection once without opening a device or FIFO.
        options.custom_flags(libc::O_PATH);
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;
        if !disk_path(path) {
            return Err(UNREADABLE);
        }
        options.custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0);
    }
    let file: File = options.open(path).map_err(|_| UNREADABLE)?;
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::Storage::FileSystem::{FILE_TYPE_DISK, GetFileType};
        // SAFETY: the File owns a valid handle through the call.
        if unsafe { GetFileType(HANDLE(file.as_raw_handle())) } != FILE_TYPE_DISK {
            return Err(UNREADABLE);
        }
    }
    let m = file.metadata().map_err(|_| UNREADABLE)?;
    if m.is_dir() {
        return Err(FOLDER);
    }
    if !m.is_file() {
        return Err(UNREADABLE);
    }
    #[cfg(target_os = "linux")]
    let file = {
        use std::os::fd::AsRawFd;
        File::open(format!("/proc/self/fd/{}", file.as_raw_fd())).map_err(|_| UNREADABLE)?
    };
    let name = path.file_name().ok_or(UNREADABLE)?.to_string_lossy();
    Ok(Input { item: Item { name: name.into_owned(), size: m.len() }, bytes: Box::new(file) })
}

#[cfg(windows)]
fn disk_path(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(prefix)) = path.components().next() else { return false };
    match prefix.kind() {
        Prefix::VerbatimDisk(_) => return true,
        Prefix::VerbatimUNC(_, share) | Prefix::UNC(_, share) => {
            return !["pipe", "mailslot"].iter().any(|name| share.eq_ignore_ascii_case(name));
        }
        Prefix::Verbatim(volume) => {
            return volume.to_str().is_some_and(|volume| {
                volume
                    .strip_prefix("Volume{")
                    .and_then(|id| id.strip_suffix('}'))
                    .is_some_and(|id| id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
            });
        }
        Prefix::Disk(_) => {}
        _ => return false,
    }
    // Win32 also accepts DOS device aliases at the end of some ordinary paths.
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let base = name.split(['.', ':']).next().unwrap_or_default().trim_end_matches(' ').to_ascii_uppercase();
    !matches!(base.as_str(), "CON" | "CONIN$" | "CONOUT$" | "PRN" | "AUX" | "NUL")
        && !base
            .strip_prefix("COM")
            .or_else(|| base.strip_prefix("LPT"))
            .is_some_and(|suffix| matches!(suffix, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"))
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

async fn cancel(link: &Attachment, ticket: String) {
    let _ = ask(link, Request::Cancel { ticket }).await;
}

async fn upload(
    link: &Attachment,
    chat: String,
    generation: u64,
    source: Source,
    p: Arc<Progress>,
    executor: BackgroundExecutor,
) -> Result<(String, Vec<Item>), &'static str> {
    let (mut files, streams) = prepare(source, &p)?;
    for file in &mut files {
        file.name = wire::short_name(&file.name);
    }
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|_| REFUSED)?;
    let ticket = random.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let (begin, timer) = {
        let mut active = p.ticket.lock().unwrap();
        p.check()?;
        *active = Some(ticket.clone());
        let request = Request::BeginShort {
            chat,
            generation,
            files: files.clone(),
            ticket: ticket.clone(),
            remaining_ms: wire::BEGIN_WAIT.as_millis() as u64,
        };
        let args = serde_json::to_value(request).map_err(|_| REFUSED)?;
        let timer = Box::pin(executor.timer(wire::BEGIN_WAIT));
        (link.call(wire::COMMAND, args), timer)
    };
    let begun = match select(begin, timer).await {
        Either::Left((Ok(value), _)) => value,
        Either::Left((Err(error), _)) if error == wire::UNUSABLE_PASTED => return Err(wire::UNUSABLE_PASTED),
        _ => return Err(REFUSED),
    };
    if !matches!(serde_json::from_value(begun), Ok(Reply::Begun { ticket: returned }) if returned == ticket) {
        return Err(REFUSED);
    }
    copy(link, &ticket, &files, streams, &p).await?;
    p.check()?;
    Ok((ticket, files))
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
            input.read_exact(bytes).map_err(
                |error| {
                    if error.kind() == std::io::ErrorKind::UnexpectedEof { CHANGED } else { UNREADABLE }
                },
            )?;
            p.check()?;
            let request = Request::Chunk { ticket: ticket.to_owned(), index, data: STANDARD.encode(bytes) };
            if !matches!(ask(link, request).await?, Reply::Done) {
                return Err(REFUSED);
            }
            p.written.fetch_add(size as u64, Relaxed);
            left -= size as u64;
        }
        p.check()?;
        match input.read_exact(&mut buffer[..1]) {
            Ok(()) => return Err(CHANGED),
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => {}
            Err(_) => return Err(UNREADABLE),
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
                Some(Status::Running(Running {
                    progress,
                    link: self.scope.clone(),
                    generation: 0,
                    background: cx.background_executor().clone(),
                    publishing: false,
                    notice: None,
                }))
            }
            TermDemo::AttachmentError => Some(Status::Error(REFUSED.into())),
            TermDemo::AttachmentFolder => Some(Status::Error(FOLDER.into())),
            _ => return,
        };
        cx.notify();
    }

    pub(super) fn attachment_running(&self) -> bool {
        matches!(self.attachment, Some(Status::Running(_)))
    }

    fn clear_attachment(&mut self) {
        self.attachment = None;
        self.queue.retain(|entry| !matches!(entry, Queued::Attachment(_)));
    }

    pub(super) fn cancel_attachment(&mut self, reason: &'static str) {
        if self.attachment_running() {
            self.clear_attachment();
            crate::diagnostics::report("attachment-canceled", reason, 1);
        }
    }

    pub(super) fn attachment_generation(&mut self, generation: u64) {
        if matches!(&self.attachment, Some(Status::Running(run)) if run.generation != generation) {
            self.cancel_attachment("generation-changed");
        }
    }

    pub(super) fn attachment_ended(&mut self, generation: u64, cx: &mut Context<Self>) {
        if matches!(&self.attachment, Some(Status::Running(run)) if run.generation == generation) {
            self.cancel_attachment("session-ended");
            cx.notify();
        }
    }

    pub(super) fn attachment_link_lost(&mut self) {
        self.cancel_osc_copy();
        self.cancel_attachment("link-lost");
    }

    pub(super) fn attachment_error(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        let message = message.into();
        if let Some(Status::Running(run)) = &mut self.attachment {
            run.notice = Some(message);
        } else {
            self.attachment = Some(Status::Error(message));
        }
        cx.notify();
    }

    pub(super) fn attachment_busy(&mut self, cx: &mut Context<Self>) {
        report_failure(BUSY);
        self.attachment_error(BUSY, cx);
    }

    pub(super) fn show_attachment_notice(&mut self, cx: &mut Context<Self>) {
        if self.models.workspace.update(cx, |ws, _| ws.take_attachment_notice(&self.spec.id)) {
            self.attachment_error(LEFT_BOARD, cx);
        }
    }

    pub(super) fn start_attachment(&mut self, source: Source, was_busy: bool, cx: &mut Context<Self>) {
        let Phase::Live(generation) = self.phase else { return };
        if self.login_scope.is_some() || !self.shown || self.scope.ensure_current().is_err() {
            return;
        }
        if was_busy || self.attachment_running() {
            return self.attachment_busy(cx);
        }
        let progress = Arc::new(Progress::default());
        let (link, chat) = (self.scope.clone(), self.spec.id.clone());
        self.attachment = Some(Status::Running(Running {
            progress: progress.clone(),
            link: link.clone(),
            generation,
            background: cx.background_executor().clone(),
            publishing: false,
            notice: None,
        }));
        let mut displayed = self.attachment.as_ref().map(Status::message);
        cx.notify();
        let (sender, state) = (link.clone(), progress.clone());
        let ticks = cx.background_executor().clone();
        let executor = ticks.clone();
        let worker = cx.background_spawn(async move { upload(&sender, chat, generation, source, state, executor).await });
        cx.spawn(async move |this, cx| {
            let mut worker = Box::pin(worker);
            let uploaded = loop {
                match select(worker, Box::pin(ticks.timer(Duration::from_millis(125)))).await {
                    Either::Left((result, _)) => break result,
                    Either::Right(((), pending)) => {
                        worker = pending;
                        let keep = this
                            .update(cx, |pane, cx| match pane.attachment_run(&progress) {
                                Some(run) if run.link.ensure_current().is_err() => {
                                    pane.attachment_link_lost();
                                    cx.notify();
                                    false
                                }
                                Some(_) => {
                                    let message = pane.attachment.as_ref().map(Status::message);
                                    if message != displayed {
                                        displayed = message;
                                        cx.notify();
                                    }
                                    true
                                }
                                None => false,
                            })
                            .unwrap_or(false);
                        if !keep {
                            return;
                        }
                    }
                }
            };
            let result = async {
                let (ticket, files) = uploaded?;
                let queued = this
                    .update(cx, |pane, cx| {
                        if pane.attachment_run(&progress).is_none() {
                            return Err(CANCELED);
                        }
                        if !pane.enqueue(Queued::Attachment(None), cx) {
                            return Err(REFUSED);
                        }
                        pane.attachment_run(&progress).expect("still current").publishing = true;
                        cx.notify();
                        Ok(())
                    })
                    .map_err(|_| CANCELED)?;
                queued?;
                let reply = ask(&link, Request::Publish { ticket: ticket.clone() }).await?;
                let verified = wire::verify_short_paths(&ticket, &files, &reply);
                match reply {
                    Reply::Published { paths } if verified => Ok(paths),
                    _ => Err(REFUSED),
                }
            }
            .await;
            let _ = this.update(cx, |pane, cx| {
                if pane.attachment_run(&progress).is_none() {
                    return;
                }
                match result {
                    Ok(paths) => {
                        if let Some(slot) = pane.queue.iter_mut().find_map(|queued| match queued {
                            Queued::Attachment(slot) => Some(slot),
                            _ => None,
                        }) {
                            *slot = Some(paths);
                        }
                    }
                    Err(message) => {
                        if message == CANCELED {
                            pane.cancel_attachment("interrupted");
                        } else {
                            pane.clear_attachment();
                            report_failure(message);
                        }
                        pane.attachment = Some(Status::Error(message.into()));
                    }
                }
                pane.drain_input(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn paste_attachment(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        let Some(Status::Running(run)) = &self.attachment else { return };
        let current = self.shown && self.phase == Phase::Live(run.generation) && self.scope.same(&run.link);
        let bracketed = self.mode().contains(TermMode::BRACKETED_PASTE);
        if current && wire::paste_text(&paths, bracketed).is_some_and(|text| self.io.write_generation(&text, run.generation)) {
            *run.progress.ticket.lock().unwrap() = None;
            self.follow_input();
            self.attachment = None;
        } else {
            crate::diagnostics::report("attachment-failed", "insert", 1);
            self.attachment = Some(Status::Error(REFUSED.into()));
        }
        cx.notify();
    }

    fn attachment_run(&mut self, progress: &Arc<Progress>) -> Option<&mut Running> {
        match &mut self.attachment {
            Some(Status::Running(run)) if Arc::ptr_eq(&run.progress, progress) && self.scope.same(&run.link) && self.shown => Some(run),
            _ => None,
        }
    }

    pub(super) fn attachment_strip(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let shell = self.models.shell.read(cx).palette();
        let status = self.attachment.as_ref()?;
        let failed = matches!(status, Status::Error(_));
        let button = {
            div()
                .id("term-attachment-action")
                .selector(|| "term-attachment-action".into())
                .flex_none()
                .on_click(cx.listener(|pane, _, _, cx| {
                    if matches!(pane.attachment, Some(Status::Error(_))) {
                        pane.attachment = None;
                    } else {
                        pane.cancel_attachment("user");
                        pane.drain_input(cx);
                    }
                    cx.notify();
                }))
                .child(crate::kit::face(&shell, if failed { "Dismiss" } else { "Cancel" }))
        };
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
                .child(div().flex_1().min_w_0().child(SharedString::from(status.message())))
                .child(button),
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

    #[cfg(target_os = "linux")]
    #[test]
    fn a_selected_link_opens_its_regular_file_but_not_its_fifo() {
        use std::ffi::CString;
        use std::os::unix::fs::symlink;
        let fixture = tempfile::tempdir().unwrap();
        let target = fixture.path().join("actual.png");
        let selection = fixture.path().join("selected.png");
        std::fs::write(&target, b"fixture").unwrap();
        symlink(&target, &selection).unwrap();
        assert_eq!(local_file(&selection).unwrap().item.name, "selected.png");

        let fifo = fixture.path().join("fifo");
        let raw = CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: NUL-terminated path in this test's private directory.
        assert_eq!(unsafe { libc::mkfifo(raw.as_ptr(), 0o600) }, 0);
        let link = fixture.path().join("link-to-fifo");
        symlink(&fifo, &link).unwrap();
        assert!(matches!(local_file(&link), Err(UNREADABLE)));
    }

    #[cfg(windows)]
    #[test]
    fn pipe_and_device_names_are_refused_before_open() {
        for path in [r"\\.\pipe\fixture", r"\\server\pipe\fixture", r"\\?\UNC\server\mailslot\fixture", r"C:\docs\CON.txt"] {
            assert!(!disk_path(Path::new(path)), "{path}");
        }
        for path in [r"C:\docs\picture.png", r"\\server\share\picture.png", r"\\?\Volume{abcdef00-0123-4567-89ab-cdef00000000}\picture.png"]
        {
            assert!(disk_path(Path::new(path)), "{path}");
        }
    }
}

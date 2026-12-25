//! The guest's stdio transport. The host never sees a guest socket or a
//! discovery credential, and the core sees this process as its OS peer.

pub(crate) fn from_args() -> bool {
    let arg = std::env::args_os().nth(1);
    let Some(
        mode @ ("relay" | "relay-seeded" | "relay-ui" | "relay-control" | "inspect" | "library-export" | "relay-check" | "relay-readback"),
    ) = arg.as_deref().and_then(std::ffi::OsStr::to_str)
    else {
        return false;
    };
    if let Err(e) = run_from_exe(mode) {
        eprintln!("luna relay: {e}");
        std::process::exit(1);
    }
    true
}

#[cfg(not(target_os = "linux"))]
fn run_from_exe(_mode: &str) -> std::io::Result<()> {
    Err(std::io::Error::other("relay is only supported on Linux"))
}

#[cfg(target_os = "linux")]
fn run_from_exe(mode: &str) -> std::io::Result<()> {
    let data = crate::paths::exe_dir().ok_or_else(|| std::io::Error::other("cannot locate the guest executable's folder"))?;
    if mode == "library-export" {
        use std::io::Write;
        let data = std::env::args_os().nth(2).map(std::path::PathBuf::from).unwrap_or(data);
        let bytes = crate::library::exchange::export(&data).map_err(|_| std::io::Error::other("Cannot verify the Library"))?;
        return std::io::stdout().write_all(&bytes);
    }
    if mode == "relay-readback" {
        return linux::readback(&data);
    }
    linux::run_mode(&data, &data.join("luna.log"), mode)
}

#[cfg(target_os = "linux")]
mod linux {
    use crate::endpoint::Stream;
    use crate::ipc::{self, Discovery, Found};
    use std::io::{self, ErrorKind};
    use std::os::fd::{AsRawFd, BorrowedFd, RawFd};
    use std::os::unix::process::CommandExt;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const START_WAIT: Duration = Duration::from_secs(10);
    const CONNECT_WAIT: Duration = Duration::from_secs(2);
    const HELLO_WAIT: Duration = Duration::from_secs(6);
    const DRAIN_WAIT: Duration = Duration::from_secs(2);
    const DISCOVERY_MAX: u64 = 4096;

    pub(super) fn readback(data: &Path) -> io::Result<()> {
        use std::os::unix::fs::OpenOptionsExt as _;

        let denied = || io::Error::other("Cannot enumerate the environment accounts and work roots");
        let volume = data.parent().filter(|_| data.file_name() == Some(".luna".as_ref())).ok_or_else(denied)?;
        for root in [data.join("accounts"), volume.join("projects")] {
            let held = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(root)
                .map_err(|_| denied())?;
            let fd = held.as_raw_fd();
            // SAFETY: fd holds the directory and "." is NUL terminated.
            if unsafe { libc::faccessat(fd, c".".as_ptr(), libc::R_OK | libc::X_OK, libc::AT_EACCESS) } != 0 {
                return Err(denied());
            }
            // One entry or a clean end proves the directory can be read,
            // without making maintenance depend on its size or exposing names.
            std::fs::read_dir(format!("/proc/self/fd/{fd}")).and_then(|mut entries| entries.next().transpose()).map_err(|_| denied())?;
        }
        println!("ok");
        Ok(())
    }

    pub(super) fn run_mode(data: &Path, log: &Path, mode: &str) -> io::Result<()> {
        if let Some(why) = crate::elevation::refusal() {
            return Err(io::Error::new(ErrorKind::PermissionDenied, why));
        }
        crate::paths::set_data_dir(data.to_owned());
        ipc::prepare_core_dir()?;
        if matches!(mode, "relay-ui" | "relay-control")
            || (mode == "relay" && std::env::var_os(crate::environments::GUEST_VOLUME).is_some())
        {
            let stream = attach_ui(&ipc::discovery_file())?;
            return forward(&stream, mode == "relay-control");
        }
        if mode == "inspect" {
            return crate::environments::inspect::run(data).map_err(|why| io::Error::other(format!("maintenance refused: {why}")));
        }
        let starting = crate::environments::inspect::start_gate(&ipc::core_dir(), true)?;
        if mode == "relay-check" {
            let mut child = spawn_core(data, log, true, None)?;
            let result = attach(&ipc::discovery_file(), || Ok(())).and_then(|stream| {
                if stream.server_pid()? != child.id() {
                    return Err(io::Error::other("the validation relay did not find its own probe core"));
                }
                forward(&stream, false)
            });
            let _ = child.kill();
            child.wait()?;
            crate::environments::inspect::clear_probe(child.id())?;
            return result;
        }
        let seed = (mode == "relay-seeded").then(crate::environments::seed::incoming).transpose()?;
        let stream = attach(&ipc::discovery_file(), || start(data, log, seed))?;
        drop(starting);
        forward(&stream, false)
    }

    fn attach_ui(file: &Path) -> io::Result<Stream> {
        attach(file, || Err(io::Error::other("No running guest core. Connect again in Environments.")))
    }

    fn forward(stream: &Stream, control: bool) -> io::Result<()> {
        // SAFETY: the entry point owns its standard streams for its lifetime.
        // The socket stays owned by `stream` until the pump returns.
        unsafe {
            pump(
                BorrowedFd::borrow_raw(libc::STDIN_FILENO),
                BorrowedFd::borrow_raw(libc::STDOUT_FILENO),
                BorrowedFd::borrow_raw(stream.raw()),
                HELLO_WAIT,
                DRAIN_WAIT,
                control,
            )
        }
    }

    fn start(data: &Path, log: &Path, seed: Option<crate::environments::seed::Envelope>) -> io::Result<()> {
        #[cfg(luna_test)]
        if std::env::var_os("LUNA_TEST_RELAY_START_GATE").as_deref() == Some(std::ffi::OsStr::new("1")) {
            // The Linux process test holds contenders here, after the absent
            // discovery read and before either of them can spawn the core.
            let gate = data.join("relay-start-gate");
            let deadline = Instant::now() + START_WAIT;
            std::fs::write(gate.join(format!("ready-{}", std::process::id())), [])?;
            while !gate.join("go").try_exists()? {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(ErrorKind::TimedOut, "relay test start gate was not released"));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let mut child = spawn_core(data, log, false, seed)?;
        // A seeded child has acknowledged application or contention.
        // In both cases attach waits for the singleton owner's discovery.
        // If we leave first, the guest's init reaps our child.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    fn spawn_core(
        data: &Path,
        log: &Path,
        probe: bool,
        seed: Option<crate::environments::seed::Envelope>,
    ) -> io::Result<std::process::Child> {
        // Never consult PATH or ask for another identity. The core inherits
        // the relay's confinement, but none of the docker exec stdio.
        let mut cmd = Command::new(std::env::current_exe()?);
        crate::pty::clean_env(&mut cmd);
        // The core needs the driver settings for the environment's
        // identity and paths. Provider launches strip them.
        for key in [
            crate::environments::GUEST_ENV,
            crate::environments::GUEST_VOLUME,
            crate::environments::PROXY_MARKER,
            crate::environments::facts::NAME_ENV,
        ] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        if probe {
            cmd.arg(crate::coreproc::FLAG).arg("--environment-probe");
        } else {
            cmd.arg(crate::coreproc::FLAG);
        }
        cmd.arg("--data-dir")
            .arg(data)
            .arg("--log")
            .arg(log)
            .current_dir(data)
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match seed {
            Some(seed) => crate::environments::seed::spawn(&mut cmd, seed),
            None => cmd.spawn(),
        }
    }

    fn attach(file: &Path, start: impl FnOnce() -> io::Result<()>) -> io::Result<Stream> {
        let mut deadline = Instant::now() + START_WAIT;
        let mut start = Some(start);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::Error::new(ErrorKind::TimedOut, "no guest core came up in time; see luna.log"));
            }
            if let Some(bytes) = crate::secret::read_private(file, DISCOVERY_MAX)? {
                let found = Found::parse(&bytes).ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "invalid guest core discovery"))?;
                let Found::Current(found) = found else {
                    return Err(io::Error::new(ErrorKind::Unsupported, "legacy core discovery is not supported by the relay"));
                };
                if !crate::endpoint::valid_guest_name(&found.endpoint) {
                    return Err(io::Error::new(ErrorKind::InvalidInput, "not a guest core endpoint"));
                }
                if running(&found)? {
                    if found.proto != ipc::PROTO {
                        return Err(io::Error::new(ErrorKind::Unsupported, "the running guest core speaks a different protocol"));
                    }
                    // A live core that cannot be reached or verified is not
                    // permission to start another. Do not retry as absent.
                    let stream = crate::corelink::connect_verified(&found, left.min(CONNECT_WAIT))
                        .map_err(|e| io::Error::new(e.kind(), format!("cannot verify guest core {}: {e}", found.pid)))?;
                    if !running(&found)? {
                        return Err(io::Error::other("guest core changed during endpoint verification"));
                    }
                    return Ok(stream);
                }
            }
            if let Some(start) = start.take() {
                // Concurrent starters leave arbitration to the core's lock.
                start()?;
                // Seeding has its own bounded receipt exchange. Leave
                // discovery time even after a slow retirement or fsync.
                deadline = Instant::now() + START_WAIT;
            }
            std::thread::sleep(left.min(Duration::from_millis(25)));
        }
    }

    fn running(found: &Discovery) -> io::Result<bool> {
        let pid = i32::try_from(found.pid).ok().filter(|&p| p > 0).ok_or_else(|| io::Error::other("invalid guest core PID"))?;
        let unverified = |why: &str| io::Error::other(format!("cannot verify the identity of guest core {pid}: {why}"));
        let ticks = match crate::keeper::inspect_start(pid) {
            Ok(Some(ticks)) => Some(ticks),
            Ok(None) => return Ok(false), // A zombie cannot serve an endpoint.
            // A hidden process can also look absent in procfs. Use signal 0
            // below to confirm that case, not to rule out PID reuse.
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(unverified(&e.to_string())),
        };
        if let Some(ticks) = ticks {
            let recorded = found.start_ticks.ok_or_else(|| unverified("missing start ticks in discovery"))?;
            let boot = found.boot_id.as_deref().filter(|id| valid_boot_id(id)).ok_or_else(|| unverified("missing or invalid boot ID"))?;
            let here = crate::keeper::kernel_boot_id().filter(|id| valid_boot_id(id)).ok_or_else(|| unverified("unreadable boot ID"))?;
            // Another UID can take this PID. Its readable stat can prove
            // reuse even when signal 0 would give EPERM.
            if ticks != recorded || boot != here {
                return Ok(false);
            }
        }
        // SAFETY: signal 0 does not signal the process, and pid is positive.
        if unsafe { libc::kill(pid, 0) } != 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::ESRCH) {
                return Ok(false);
            }
            return Err(io::Error::new(e.kind(), format!("cannot inspect guest core {pid}: {e}")));
        }
        if ticks.is_none() {
            return Err(unverified("process stat is not visible"));
        }
        Ok(true)
    }

    fn valid_boot_id(id: &str) -> bool {
        id.len() == 36 && id.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() })
    }

    // One bounded buffer for each direction. Nonblocking calls let the same
    // loop observe a close even while the other direction is backpressured.
    struct Pending {
        bytes: [u8; 8192],
        start: usize,
        end: usize,
    }

    impl Pending {
        fn new() -> Self {
            Self { bytes: [0; 8192], start: 0, end: 0 }
        }

        fn empty(&self) -> bool {
            self.start == self.end
        }

        fn discard(&mut self) {
            self.start = self.end;
        }

        fn read(&mut self, fd: RawFd, limit: usize, frames: &mut Frames, first_kind: Option<u8>) -> io::Result<bool> {
            if self.empty() {
                self.start = 0;
                self.end = 0;
            }
            let room = &mut self.bytes[self.end..limit];
            // SAFETY: the descriptor is held by the pump, and room is writable.
            let n = unsafe { libc::read(fd, room.as_mut_ptr().cast(), room.len()) };
            if let Some(n) = count(n)? {
                frames.observe(&room[..n], first_kind)?;
                self.end += n;
                return Ok(n != 0);
            }
            Ok(true)
        }

        fn write(&mut self, fd: RawFd) -> io::Result<usize> {
            let bytes = &self.bytes[self.start..self.end];
            // SAFETY: the descriptor is held by the pump, and bytes are readable.
            let n = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
            let n = count(n)?.unwrap_or(0);
            self.start += n;
            Ok(n)
        }
    }

    fn count(n: libc::ssize_t) -> io::Result<Option<usize>> {
        if n >= 0 {
            return Ok(Some(n as usize));
        }
        let e = io::Error::last_os_error();
        match e.kind() {
            ErrorKind::WouldBlock | ErrorKind::Interrupted => Ok(None),
            _ => Err(e),
        }
    }

    struct Nonblocking<'a>(BorrowedFd<'a>, libc::c_int);

    impl<'a> Nonblocking<'a> {
        fn new(fd: BorrowedFd<'a>) -> io::Result<Self> {
            // SAFETY: fd is borrowed for the life of this guard.
            let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
            if flags < 0 || unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(fd, flags))
        }
    }

    impl Drop for Nonblocking<'_> {
        fn drop(&mut self) {
            // SAFETY: the borrowed descriptor is still open.
            unsafe { libc::fcntl(self.0.as_raw_fd(), libc::F_SETFL, self.1) };
        }
    }

    const HEADER: usize = 5;

    // Track frame boundaries without storing any payload. A drained socket
    // queue does not mean EOF was clean if a frame was only partly read.
    #[derive(Default)]
    struct Frames {
        header: [u8; HEADER],
        header_bytes: usize,
        remaining: usize,
        first_size: Option<usize>,
    }

    impl Frames {
        fn observe(&mut self, mut bytes: &[u8], first_kind: Option<u8>) -> io::Result<()> {
            while !bytes.is_empty() {
                if self.remaining != 0 {
                    let n = bytes.len().min(self.remaining);
                    self.remaining -= n;
                    bytes = &bytes[n..];
                    continue;
                }
                let n = bytes.len().min(HEADER - self.header_bytes);
                self.header[self.header_bytes..][..n].copy_from_slice(&bytes[..n]);
                self.header_bytes += n;
                bytes = &bytes[n..];
                if self.header_bytes == HEADER {
                    let len = u32::from_le_bytes(self.header[..4].try_into().unwrap()) as usize;
                    if self.first_size.is_none() && first_kind.is_some_and(|kind| len > ipc::MAX_FRAME || self.header[4] != kind) {
                        return Err(io::Error::new(ErrorKind::InvalidData, "invalid guest hello response frame"));
                    }
                    if len > ipc::MAX_FRAME {
                        return Err(io::Error::new(ErrorKind::InvalidData, "relay frame too large"));
                    }
                    self.first_size.get_or_insert(HEADER + len);
                    self.header_bytes = 0;
                    self.remaining = len;
                }
            }
            Ok(())
        }

        fn partial(&self) -> bool {
            self.header_bytes != 0 || self.remaining != 0
        }
    }

    #[derive(Default)]
    struct Source {
        closing: bool,
        done: bool,
    }

    impl Source {
        fn close(&mut self, drain: &mut Option<Instant>, wait: Duration) {
            self.closing = true;
            drain.get_or_insert_with(|| Instant::now() + wait);
        }

        fn finish(&mut self, drain: &mut Option<Instant>, wait: Duration) {
            self.done = true;
            self.close(drain, wait);
        }
    }

    // A failed destination loses only its own direction. Keep the other
    // source and its pending bytes available until the existing drain ends.
    fn write_failed(
        result: io::Error,
        failure: &mut Option<io::Error>,
        source: &mut Source,
        pending: &mut Pending,
        drain: &mut Option<Instant>,
        wait: Duration,
    ) {
        failure.get_or_insert(result);
        source.finish(drain, wait);
        pending.discard();
    }

    fn truncation(why: &str) -> io::Error {
        io::Error::new(ErrorKind::BrokenPipe, format!("relay transport truncated: {why}"))
    }

    fn pump(
        input: BorrowedFd<'_>,
        output: BorrowedFd<'_>,
        core: BorrowedFd<'_>,
        hello_wait: Duration,
        drain_wait: Duration,
        control: bool,
    ) -> io::Result<()> {
        pump_with_hello_hook(input, output, core, hello_wait, drain_wait, control, || {})
    }

    fn pump_with_hello_hook(
        input: BorrowedFd<'_>,
        output: BorrowedFd<'_>,
        core: BorrowedFd<'_>,
        hello_wait: Duration,
        drain_wait: Duration,
        control: bool,
        after_hello: impl FnOnce(),
    ) -> io::Result<()> {
        let (_input, _output, _core) = (Nonblocking::new(input)?, Nonblocking::new(output)?, Nonblocking::new(core)?);
        let (input, output, core) = (input.as_raw_fd(), output.as_raw_fd(), core.as_raw_fd());
        let (mut to_core, mut to_host) = (Pending::new(), Pending::new());
        let (mut host_source, mut core_source) = (Source::default(), Source::default());
        let (mut host_frames, mut core_frames) = (Frames::default(), Frames::default());
        let mut hello_written = 0;
        let mut after_hello = Some(after_hello);
        let hello_deadline = Instant::now() + hello_wait;
        let mut drain = None;
        let mut failure = None;
        let mut stdout_failed = false;
        const CLOSED: libc::c_short = libc::POLLHUP | libc::POLLRDHUP;
        loop {
            let hello_complete = core_frames.first_size.is_some_and(|size| hello_written >= size);
            let deadline = [drain, (!hello_complete).then_some(hello_deadline)].into_iter().flatten().min();
            // After a close, check both sources once more when their output
            // is caught up. Do not wait around for a new frame, but a frame
            // already started on an open source can finish by the deadline.
            let quiescent = drain.is_some()
                && to_core.empty()
                && (to_host.empty() || (core_source.done && core_frames.first_size.is_none()))
                && (host_source.done || !host_frames.partial())
                && (core_source.done || !core_frames.partial());
            let timeout = if quiescent {
                0
            } else if let Some(deadline) = deadline {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(if drain.is_some() {
                        failure.unwrap_or_else(|| truncation("pending bytes did not drain before the deadline"))
                    } else {
                        io::Error::new(ErrorKind::TimedOut, "guest core hello timed out")
                    });
                }
                left.as_millis().max(1) as libc::c_int
            } else {
                -1
            };
            let read_input = !host_source.done && to_core.empty();
            let read_core = !core_source.done && (to_host.empty() || core_frames.first_size.is_none());
            let write_host = core_frames.first_size.is_some() && !to_host.empty();
            let write_core = !to_core.empty();
            // A hung-up fd is always reported by poll. Once its close is
            // known, omit it when blocked on the other fd so we can sleep.
            let watch_input = read_input || drain.is_none();
            let watch_core = read_core || write_core || drain.is_none();
            let mut fds = [
                libc::pollfd {
                    fd: if watch_input { input } else { -1 },
                    events: (if host_source.closing { 0 } else { libc::POLLRDHUP }) | (if read_input { libc::POLLIN } else { 0 }),
                    revents: 0,
                },
                libc::pollfd {
                    fd: if stdout_failed { -1 } else { output },
                    events: if write_host { libc::POLLOUT } else { 0 },
                    revents: 0,
                },
                libc::pollfd {
                    fd: if watch_core { core } else { -1 },
                    events: (if core_source.closing { 0 } else { libc::POLLRDHUP })
                        | (if read_core { libc::POLLIN } else { 0 })
                        | (if write_core { libc::POLLOUT } else { 0 }),
                    revents: 0,
                },
            ];
            // SAFETY: the array holds exactly three pollfds and the descriptors are borrowed.
            let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
            if ready < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == ErrorKind::Interrupted {
                    continue;
                }
                return Err(e);
            }
            if ready == 0 && quiescent {
                return if let Some(e) = failure {
                    Err(e)
                } else if core_source.done && core_frames.first_size.is_none() {
                    Err(truncation("the core closed before a complete hello response header"))
                } else if host_frames.partial() || core_frames.partial() {
                    Err(truncation("an IPC frame ended before all its bytes arrived"))
                } else {
                    Ok(())
                };
            }
            if drain.is_some_and(|by| Instant::now() >= by) {
                return Err(failure.unwrap_or_else(|| truncation("pending bytes did not drain before the deadline")));
            }
            let [from, to, sock] = fds.map(|p| p.revents);
            if from & libc::POLLNVAL != 0 {
                failure.get_or_insert_with(|| truncation("stdin is no longer available"));
                host_source.finish(&mut drain, drain_wait);
            }
            if sock & libc::POLLNVAL != 0 {
                core_source.finish(&mut drain, drain_wait);
            }
            if from & CLOSED != 0 {
                host_source.close(&mut drain, drain_wait);
            }
            if sock & CLOSED != 0 {
                core_source.close(&mut drain, drain_wait);
            }
            let stdout_write = if to & (libc::POLLERR | libc::POLLNVAL | libc::POLLHUP) != 0 {
                Err(truncation("stdout closed"))
            } else if to & libc::POLLOUT != 0 {
                to_host.write(output).map_err(|e| truncation(&format!("stdout write failed: {e}")))
            } else {
                Ok(0)
            };
            match stdout_write {
                Err(e) => {
                    stdout_failed = true;
                    write_failed(e, &mut failure, &mut core_source, &mut to_host, &mut drain, drain_wait);
                }
                Ok(bytes) if !hello_complete => {
                    hello_written += bytes;
                    if core_frames.first_size.is_some_and(|size| hello_written >= size) {
                        after_hello.take().unwrap()();
                    }
                }
                Ok(_) => {}
            }
            let core_write = if sock & (libc::POLLERR | libc::POLLNVAL) != 0 || (write_core && sock & libc::POLLHUP != 0) {
                Err(truncation("the core stopped taking host bytes"))
            } else if sock & libc::POLLOUT != 0 {
                to_core.write(core).map_err(|e| truncation(&format!("core write failed: {e}")))
            } else {
                Ok(0)
            };
            if let Err(e) = core_write {
                write_failed(e, &mut failure, &mut host_source, &mut to_core, &mut drain, drain_wait);
            }
            if read_input && !host_source.done && from & (libc::POLLIN | libc::POLLERR | CLOSED) != 0 {
                match to_core.read(input, to_core.bytes.len(), &mut host_frames, control.then_some(crate::environments::control::OPEN)) {
                    Ok(true) => {}
                    Ok(false) => host_source.finish(&mut drain, drain_wait),
                    Err(e) => {
                        failure.get_or_insert(e);
                        host_source.finish(&mut drain, drain_wait);
                    }
                }
            }
            if read_core && !core_source.done && sock & (libc::POLLIN | libc::POLLERR | CLOSED) != 0 {
                // Stage the first response header before it can reach stdout.
                let limit = if core_frames.first_size.is_none() { HEADER } else { to_host.bytes.len() };
                match to_host.read(core, limit, &mut core_frames, Some(ipc::RES)) {
                    Ok(true) => {}
                    Ok(false) => core_source.finish(&mut drain, drain_wait),
                    Err(e) => {
                        failure.get_or_insert(e);
                        core_source.finish(&mut drain, drain_wait);
                    }
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::endpoint::{tests::test_name, Listener};
        use std::io::{Read, Write};
        use std::os::fd::AsFd;
        use std::os::unix::net::UnixStream;
        use std::path::PathBuf;
        use std::sync::mpsc::{channel, Receiver, Sender};

        const WAIT: Duration = Duration::from_secs(3);

        #[test]
        fn readback_requires_both_plain_roots() {
            let volume = tempfile::tempdir().unwrap();
            let data = volume.path().join(".luna");
            let accounts = data.join("accounts");
            let work = volume.path().join("projects");
            std::fs::create_dir_all(&accounts).unwrap();
            std::fs::write(accounts.join("private-filename"), b"").unwrap();
            assert!(readback(&data).is_err());
            std::os::unix::fs::symlink(&accounts, &work).unwrap();
            assert!(readback(&data).is_err());
            std::fs::remove_file(&work).unwrap();
            std::fs::create_dir(&work).unwrap();
            assert!(readback(&data).is_ok());
        }

        #[test]
        fn readback_requires_search_permission_on_both_roots() {
            use std::os::unix::fs::PermissionsExt as _;

            // CI's Linux container runs as root, which bypasses directory permissions.
            // SAFETY: geteuid has no preconditions.
            if unsafe { libc::geteuid() } == 0 {
                let output = Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "relay::linux::tests::readback_requires_search_permission_on_both_roots", "--nocapture"])
                    .uid(65534)
                    .gid(65534)
                    .output()
                    .unwrap();
                let stdout = String::from_utf8_lossy(&output.stdout);
                assert!(output.status.success() && stdout.contains("1 passed"), "{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
                return;
            }
            let volume = tempfile::tempdir().unwrap();
            let data = volume.path().join(".luna");
            let accounts = data.join("accounts");
            let work = volume.path().join("projects");
            std::fs::create_dir_all(&accounts).unwrap();
            std::fs::create_dir(&work).unwrap();
            for root in [accounts, work] {
                std::fs::write(root.join("file"), b"").unwrap();
                std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o600)).unwrap();
                assert!(std::fs::read_dir(&root).unwrap().next().unwrap().is_ok());
                let refused = readback(&data).is_err();
                std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
                assert!(refused);
                assert!(readback(&data).is_ok());
            }
        }

        #[test]
        fn readback_accepts_a_large_work_root() {
            let volume = tempfile::tempdir().unwrap();
            let data = volume.path().join(".luna");
            let work = volume.path().join("projects");
            std::fs::create_dir_all(data.join("accounts")).unwrap();
            std::fs::create_dir(&work).unwrap();
            for i in 0..16_385 {
                std::fs::File::create(work.join(i.to_string())).unwrap();
            }
            assert!(readback(&data).is_ok());
        }

        struct Pipe {
            host_input: UnixStream,
            host_output: UnixStream,
            core: UnixStream,
            ended: Receiver<io::Result<()>>,
        }

        fn pipe(wait: Duration) -> Pipe {
            let (host_input, input) = UnixStream::pair().unwrap();
            let (host_output, output) = UnixStream::pair().unwrap();
            let (core, socket) = UnixStream::pair().unwrap();
            for s in [&host_input, &host_output, &core] {
                s.set_read_timeout(Some(WAIT)).unwrap();
                s.set_write_timeout(Some(WAIT)).unwrap();
            }
            let ended = launch_pump(input, output, socket, wait, WAIT);
            Pipe { host_input, host_output, core, ended }
        }

        fn launch_pump(
            input: UnixStream,
            output: UnixStream,
            socket: UnixStream,
            hello_wait: Duration,
            drain_wait: Duration,
        ) -> Receiver<io::Result<()>> {
            let (tx, ended) = channel();
            std::thread::spawn(move || {
                let result = pump(input.as_fd(), output.as_fd(), socket.as_fd(), hello_wait, drain_wait, false);
                drop((input, output, socket));
                let _ = tx.send(result);
            });
            ended
        }

        const REPLY: [u8; 9] = [4, 0, 0, 0, ipc::RES, 0xff, 0, 0x80, 0xd];

        fn frame(kind: u8, body: &[u8]) -> Vec<u8> {
            let mut bytes = (body.len() as u32).to_le_bytes().to_vec();
            bytes.push(kind);
            bytes.extend_from_slice(body);
            bytes
        }

        #[test]
        fn forwards_binary_in_both_directions() {
            let Pipe { mut host_input, mut host_output, mut core, ended } = pipe(WAIT);
            let input = frame(ipc::REQ, &[0xff, 0, 0x80, 0xa]);
            host_input.write_all(&input).unwrap();
            let mut got = vec![0; input.len()];
            core.read_exact(&mut got).unwrap();
            assert_eq!(got, input);
            for bytes in REPLY.chunks(2) {
                core.write_all(bytes).unwrap();
            }
            let mut got = [0; REPLY.len()];
            host_output.read_exact(&mut got).unwrap();
            assert_eq!(got, REPLY);
            core.write_all(&input).unwrap();
            host_output.read_exact(&mut got).unwrap();
            assert_eq!(&got[..], &input[..]);
            drop(host_input);
            ended.recv_timeout(WAIT).unwrap().unwrap();
        }

        #[test]
        fn core_eof_ends_relay_with_open_stdin() {
            let Pipe { host_input, mut host_output, mut core, ended } = pipe(WAIT);
            core.write_all(&REPLY).unwrap();
            drop(core);
            let mut got = Vec::new();
            host_output.read_to_end(&mut got).unwrap();
            assert_eq!(got, REPLY);
            ended.recv_timeout(WAIT).unwrap().unwrap();
            drop(host_input);
        }

        fn fill_destination(mut destination: &UnixStream) -> usize {
            destination.set_nonblocking(true).unwrap();
            let deadline = Instant::now() + WAIT;
            let mut used = 0;
            loop {
                match destination.write(&[0x55; 4096]) {
                    Ok(n) => {
                        assert!(Instant::now() < deadline, "destination never filled");
                        used += n;
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(e) => panic!("write: {e}"),
                }
            }
            let mut fd = libc::pollfd { fd: destination.as_raw_fd(), events: libc::POLLOUT, revents: 0 };
            // SAFETY: fd is borrowed here and there is one pollfd.
            assert_eq!(unsafe { libc::poll(&mut fd, 1, 0) }, 0, "destination is already writable");
            assert!(used > 0);
            used
        }

        fn wait_for_pending(source: UnixStream, at_most: usize) {
            // A clone of the relay's source lets the test observe the bytes
            // leave the kernel queue for the pump's non-writable destination.
            let deadline = Instant::now() + WAIT;
            loop {
                let mut queued = 0;
                // SAFETY: source is borrowed and queued is a writable int.
                assert_eq!(unsafe { libc::ioctl(source.as_raw_fd(), libc::FIONREAD, &mut queued) }, 0);
                if queued as usize <= at_most {
                    break;
                }
                assert!(Instant::now() < deadline, "relay did not accept bytes");
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        fn closed_core_with_full_stdout(wait: Duration) -> (UnixStream, UnixStream, usize, Receiver<io::Result<()>>) {
            let (host_input, input) = UnixStream::pair().unwrap();
            let (host_output, output) = UnixStream::pair().unwrap();
            let (mut core, socket) = UnixStream::pair().unwrap();
            host_output.set_read_timeout(Some(WAIT)).unwrap();
            let filled = fill_destination(&output);
            // Fill the upstream queue before launching the pump, and prove
            // it stages the header while stdout is still full.
            core.write_all(&REPLY[..5]).unwrap();
            core.write_all(&REPLY[5..]).unwrap();
            let probe = socket.try_clone().unwrap();
            drop(core);
            let ended = launch_pump(input, output, socket, WAIT, wait);
            wait_for_pending(probe, REPLY.len() - 5);
            (host_input, host_output, filled, ended)
        }

        #[test]
        fn core_eof_drains_all_bytes_when_stdout_reading_resumes() {
            let (_host_input, mut host_output, filled, ended) = closed_core_with_full_stdout(Duration::from_secs(2));
            let mut got = Vec::new();
            host_output.read_to_end(&mut got).unwrap();
            assert_eq!(got.len(), filled + REPLY.len());
            assert_eq!(&got[filled..], &REPLY);
            ended.recv_timeout(WAIT).unwrap().unwrap();
        }

        #[test]
        fn core_eof_reports_truncation_if_stdout_stays_full() {
            let (_host_input, _host_output, _, ended) = closed_core_with_full_stdout(Duration::from_millis(150));
            let err = ended.recv_timeout(WAIT).unwrap().unwrap_err();
            assert!(err.to_string().contains("truncated: pending bytes did not drain"), "{err}");
        }

        #[test]
        fn stdin_eof_drains_accepted_bytes_to_a_temporarily_full_core() {
            let (mut host_input, input) = UnixStream::pair().unwrap();
            let (_host_output, output) = UnixStream::pair().unwrap();
            let (mut core, socket) = UnixStream::pair().unwrap();
            core.set_read_timeout(Some(WAIT)).unwrap();
            let filled = fill_destination(&socket);
            let bytes = frame(ipc::REQ, &[0xff; 8192 + 17 - HEADER]);
            host_input.write_all(&bytes[..8192]).unwrap();
            host_input.write_all(&bytes[8192..]).unwrap();
            let probe = input.try_clone().unwrap();
            drop(host_input);
            let ended = launch_pump(input, output, socket, WAIT, Duration::from_secs(2));
            wait_for_pending(probe, 17);
            let mut got = Vec::new();
            core.read_to_end(&mut got).unwrap();
            assert_eq!(got.len(), filled + bytes.len());
            assert_eq!(&got[filled..], &bytes);
            ended.recv_timeout(WAIT).unwrap().unwrap();
        }

        struct Paused {
            host: Pipe,
            release: Sender<()>,
            input_probe: UnixStream,
            output_probe: UnixStream,
            core_probe: UnixStream,
        }

        fn pause_after_hello(drain_wait: Duration) -> Paused {
            let (host_input, input) = UnixStream::pair().unwrap();
            let (mut host_output, output) = UnixStream::pair().unwrap();
            let (mut core, socket) = UnixStream::pair().unwrap();
            host_output.set_read_timeout(Some(WAIT)).unwrap();
            core.set_read_timeout(Some(WAIT)).unwrap();
            let input_probe = input.try_clone().unwrap();
            let output_probe = output.try_clone().unwrap();
            let core_probe = socket.try_clone().unwrap();
            let (hello_sent, hello_seen) = channel();
            let (release, wait) = channel();
            let (tx, ended) = channel();
            std::thread::spawn(move || {
                let result = pump_with_hello_hook(input.as_fd(), output.as_fd(), socket.as_fd(), WAIT, drain_wait, false, || {
                    hello_sent.send(()).unwrap();
                    wait.recv_timeout(WAIT).unwrap();
                });
                drop((input, output, socket));
                let _ = tx.send(result);
            });
            core.write_all(&REPLY).unwrap();
            hello_seen.recv_timeout(WAIT).unwrap();
            let mut hello = [0; REPLY.len()];
            host_output.read_exact(&mut hello).unwrap();
            assert_eq!(hello, REPLY);
            Paused { host: Pipe { host_input, host_output, core, ended }, release, input_probe, output_probe, core_probe }
        }

        fn host_closes_with_response_queued(bytes: &[u8], block_stdout: bool) -> (UnixStream, UnixStream, Receiver<io::Result<()>>) {
            let Paused { host: Pipe { host_input, host_output, mut core, ended }, release, input_probe, output_probe, core_probe } =
                pause_after_hello(Duration::from_millis(300));
            if block_stdout {
                fill_destination(&output_probe);
            }
            drop((input_probe, output_probe, core_probe));
            // Both the queued output and the stdin EOF are visible to the
            // next poll. The core stays open and can write more.
            core.write_all(bytes).unwrap();
            drop(host_input);
            release.send(()).unwrap();
            (host_output, core, ended)
        }

        #[test]
        fn core_close_reports_the_lost_request_after_delivering_the_complete_response() {
            let Paused { host: Pipe { mut host_input, mut host_output, mut core, ended }, release, input_probe, output_probe, core_probe } =
                pause_after_hello(WAIT);
            let request = frame(ipc::REQ, b"cannot reach the closed core");
            let response = frame(ipc::RES, &[0x93; 2 * 8192]);
            // Both are visible to the first poll, and the next poll sees
            // a writable stdout and a closed request destination.
            host_input.write_all(&request).unwrap();
            core.write_all(&response).unwrap();
            drop((core, input_probe, output_probe, core_probe));
            release.send(()).unwrap();
            let mut got = Vec::new();
            host_output.read_to_end(&mut got).unwrap();
            assert_eq!(got, response);
            let err = ended.recv_timeout(WAIT).unwrap().unwrap_err();
            assert!(err.to_string().contains("truncated: the core stopped taking host bytes"), "{err}");
        }

        #[test]
        fn stdout_close_reports_the_lost_response_after_delivering_the_complete_request() {
            let Paused { host: Pipe { mut host_input, host_output, mut core, ended }, release, input_probe, output_probe, core_probe } =
                pause_after_hello(WAIT);
            // Stage a buffer of each frame while neither destination can
            // take it. Then close stdout and let the core read the request.
            fill_destination(&output_probe);
            let filled = fill_destination(&core_probe);
            let request = frame(ipc::REQ, &[0x64; 2 * 8192]);
            let response = frame(ipc::RES, &[0x93; 2 * 8192]);
            host_input.write_all(&request[..8192]).unwrap();
            host_input.write_all(&request[8192..]).unwrap();
            core.write_all(&response[..8192]).unwrap();
            core.write_all(&response[8192..]).unwrap();
            drop(output_probe);
            release.send(()).unwrap();
            wait_for_pending(input_probe, request.len() - 8192);
            wait_for_pending(core_probe, response.len() - 8192);
            // The core remains open even though its host stdout is gone.
            drop((host_output, host_input));
            let mut got = vec![0; filled + request.len()];
            core.read_exact(&mut got).unwrap();
            assert_eq!(&got[filled..], &request);
            let err = ended.recv_timeout(WAIT).unwrap().unwrap_err();
            assert!(err.to_string().contains("truncated: stdout closed"), "{err}");
        }

        #[test]
        fn host_eof_drains_a_whole_queued_response_from_the_open_core() {
            let response = frame(ipc::RES, &[0x93; 2 * 8192]);
            let (mut host_output, _core, ended) = host_closes_with_response_queued(&response, false);
            let mut got = Vec::new();
            host_output.read_to_end(&mut got).unwrap();
            assert_eq!(got, response);
            ended.recv_timeout(WAIT).unwrap().unwrap();
        }

        #[test]
        fn host_eof_reports_truncation_with_a_blocked_queued_response() {
            let response = frame(ipc::RES, &[0x93; 8192]);
            let (_host_output, _core, ended) = host_closes_with_response_queued(&response, true);
            let err = ended.recv_timeout(WAIT).unwrap().unwrap_err();
            assert!(err.to_string().contains("truncated: pending bytes did not drain"), "{err}");
        }

        #[test]
        fn host_eof_reports_an_incomplete_response_from_the_open_core() {
            let response = frame(ipc::RES, b"body");
            for cut in [HEADER - 1, response.len() - 1] {
                let (mut host_output, _core, ended) = host_closes_with_response_queued(&response[..cut], false);
                let err = ended.recv_timeout(WAIT).unwrap().unwrap_err();
                assert!(err.to_string().contains("truncated"), "{err}");
                let mut got = Vec::new();
                host_output.read_to_end(&mut got).unwrap();
                assert_eq!(&got[..], &response[..cut]);
            }
        }

        #[test]
        fn core_eof_reports_an_incomplete_response_with_host_stdin_open() {
            let Pipe { host_input: _host_input, mut host_output, mut core, ended } = pipe(WAIT);
            core.write_all(&REPLY).unwrap();
            let mut hello = [0; REPLY.len()];
            host_output.read_exact(&mut hello).unwrap();
            let response = frame(ipc::EVENT, b"body");
            core.write_all(&response[..response.len() - 1]).unwrap();
            drop(core);
            let mut got = Vec::new();
            host_output.read_to_end(&mut got).unwrap();
            assert_eq!(got, response[..response.len() - 1]);
            let err = ended.recv_timeout(WAIT).unwrap().unwrap_err();
            assert!(err.to_string().contains("truncated: an IPC frame ended"), "{err}");
        }

        #[test]
        fn host_eof_reports_an_incomplete_hello_from_the_open_core() {
            let (host_input, input) = UnixStream::pair().unwrap();
            let (_host_output, output) = UnixStream::pair().unwrap();
            let (mut core, socket) = UnixStream::pair().unwrap();
            core.write_all(&REPLY[..REPLY.len() - 1]).unwrap();
            drop(host_input);
            let ended = launch_pump(input, output, socket, WAIT, Duration::from_millis(300));
            let err = ended.recv_timeout(WAIT).unwrap().unwrap_err();
            assert!(err.to_string().contains("truncated"), "{err}");
        }

        #[test]
        fn invalid_hello_headers_leave_stdout_empty() {
            let oversized = ((ipc::MAX_FRAME + 1) as u32).to_le_bytes();
            for frame in [[oversized[0], oversized[1], oversized[2], oversized[3], ipc::RES, 0], [1, 0, 0, 0, ipc::EVENT, 0]] {
                let Pipe { host_input: _host_input, mut host_output, mut core, ended } = pipe(WAIT);
                core.write_all(&frame).unwrap();
                assert_eq!(ended.recv_timeout(WAIT).unwrap().unwrap_err().kind(), ErrorKind::InvalidData);
                let mut leaked = Vec::new();
                host_output.read_to_end(&mut leaked).unwrap();
                assert!(leaked.is_empty(), "{leaked:?}");
            }
        }

        #[test]
        fn partial_hello_response_has_an_absolute_deadline() {
            let Pipe { host_input, host_output, mut core, ended } = pipe(Duration::from_millis(100));
            core.write_all(&REPLY[..REPLY.len() - 1]).unwrap();
            assert_eq!(ended.recv_timeout(WAIT).unwrap().unwrap_err().kind(), ErrorKind::TimedOut);
            drop((host_input, host_output, core));
        }

        struct Scratch(PathBuf);

        impl Scratch {
            fn new() -> Self {
                let dir = std::env::temp_dir().join(format!("luna-relay-{}", crate::secret::random_hex(8)));
                crate::secret::private_dir(&dir).unwrap();
                Self(dir)
            }

            fn write(&self, discovery: &Discovery) -> PathBuf {
                let file = self.0.join("core.json");
                crate::secret::write_private(&file, &serde_json::to_vec(discovery).unwrap()).unwrap();
                file
            }
        }

        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        #[test]
        fn the_ui_relay_refuses_missing_discovery_without_starting_a_core() {
            let scratch = Scratch::new();
            let discovery = scratch.0.join("core.json");
            assert!(attach_ui(&discovery).err().unwrap().to_string().contains("No running guest core"));
            assert!(!discovery.exists());
        }

        fn discovery(pid: u32) -> Discovery {
            Discovery {
                incarnation: None,
                pid,
                created_ms: 0,
                start_ticks: crate::procs::started_of(pid),
                boot_id: crate::keeper::kernel_boot_id(),
                proto: ipc::PROTO,
                endpoint: test_name(),
            }
        }

        fn refused(file: &Path) -> io::Error {
            attach(file, || panic!("a refused discovery must not start a core")).err().expect("refused")
        }

        #[test]
        fn wrong_server_pid_sends_no_hello() {
            let scratch = Scratch::new();
            let found = discovery(std::os::unix::process::parent_id());
            let listener = Listener::bind(&found.endpoint).unwrap();
            assert!(refused(&scratch.write(&found)).to_string().contains("is served by pid"));
            let mut stream = listener.accept().unwrap();
            stream.set_read_timeout(Some(WAIT)).unwrap();
            assert_eq!(stream.read(&mut [0]).unwrap(), 0);
        }

        #[test]
        fn unreachable_live_core_is_never_replaced() {
            let scratch = Scratch::new();
            let found = discovery(std::process::id());
            assert!(refused(&scratch.write(&found)).to_string().contains("cannot verify guest core"));
        }

        #[test]
        fn a_matching_listener_without_start_ticks_is_never_connected() {
            let scratch = Scratch::new();
            let mut found = discovery(std::process::id());
            let listener = std::os::unix::net::UnixListener::bind(crate::endpoint::socket_path(&found.endpoint)).unwrap();
            listener.set_nonblocking(true).unwrap();
            found.start_ticks = None;
            assert!(refused(&scratch.write(&found)).to_string().contains("missing start ticks"));
            assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
            std::fs::remove_file(crate::endpoint::socket_path(&found.endpoint)).unwrap();
        }

        #[test]
        fn an_invalid_endpoint_is_refused_even_when_the_pid_is_dead() {
            let scratch = Scratch::new();
            let mut found = discovery(i32::MAX as u32);
            found.endpoint = "../elsewhere.sock".into();
            assert_eq!(refused(&scratch.write(&found)).kind(), ErrorKind::InvalidInput);
        }

        #[test]
        fn invalid_or_inaccessible_discovery_is_not_absence() {
            let scratch = Scratch::new();
            let mut found = discovery(std::process::id());
            found.proto += 1;
            let file = scratch.write(&found);
            assert_eq!(refused(&file).kind(), ErrorKind::Unsupported);
            found.proto = ipc::PROTO;
            found.endpoint = "../elsewhere.sock".into();
            assert_eq!(refused(&scratch.write(&found)).kind(), ErrorKind::InvalidInput);
            crate::secret::write_private(&file, br#"{"pid":1,"port":10,"token":"not-used"}"#).unwrap();
            assert_eq!(refused(&file).kind(), ErrorKind::Unsupported);
            crate::secret::write_private(&file, b"not-json").unwrap();
            assert_eq!(refused(&file).kind(), ErrorKind::InvalidData);
            crate::secret::write_private(&file, &[0; DISCOVERY_MAX as usize + 1]).unwrap();
            assert!(refused(&file).to_string().contains("over"));
            std::fs::remove_file(&file).unwrap();
            std::os::unix::fs::symlink(scratch.0.join("missing"), &file).unwrap();
            assert!(refused(&file).to_string().contains("not read"));
        }

        #[test]
        fn a_reused_pid_is_stale() {
            let mut found = discovery(std::process::id());
            found.start_ticks = Some(found.start_ticks.unwrap() + 1);
            assert!(!running(&found).unwrap());
        }

        #[test]
        fn a_previous_boot_is_stale_even_when_pid_and_ticks_match() {
            let mut found = discovery(std::process::id());
            let boot = found.boot_id.as_mut().unwrap();
            boot.replace_range(..1, if boot.starts_with('0') { "1" } else { "0" });
            assert!(!running(&found).unwrap());
        }
    }
}

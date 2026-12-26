//! A process held by Linux's pidfd, which stays with it whatever becomes of its
//! number. For the keeper (`keeper/system.rs`) and the scan before an
//! environment stops (`environments/update.rs`).
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

pub fn open(pid: u32) -> io::Result<OwnedFd> {
    // SAFETY: a plain system call, which looks the pid up.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: pidfd_open returned a new descriptor.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

/// Whether all of a process has ended, waited for up to `within`. Its pidfd
/// turns readable with its last thread (pidfd_open(2)), where /proc shows it a
/// zombie as soon as the first one is over, whatever the others still do.
/// Anything the kernel does not say is no end.
pub fn ended(process: &OwnedFd, within: Duration) -> bool {
    let until = Instant::now() + within;
    loop {
        let left = until.saturating_duration_since(Instant::now()).as_millis() as i32;
        let mut poll = libc::pollfd { fd: process.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: poll is one initialized pollfd over a descriptor borrowed for the call.
        match unsafe { libc::poll(&mut poll, 1, left) } {
            -1 if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {}
            ready => return ready > 0 && poll.revents & libc::POLLIN != 0,
        }
    }
}

//! Off Windows a job is the keeper's (keeper/): its turns' processes, what
//! hangs from them by parent, group or session, and what carries its mark,
//! read off the process table at each look (`keeper::listed`). A start time
//! here is the OS's own count, comparable only with another's.

pub use crate::keeper::{
    adopt, also_marked, await_environment, end_last_ties, from_args as keeper_from_args, gone, join, let_go, marked, started_of, tie, Job,
};

/// Waits until `child` has exited, and leaves it unreaped: its pid is its own
/// until the `try_wait` that follows.
pub fn await_exit(child: &mut std::process::Child) {
    await_exit_by(child, |pid| {
        // SAFETY: waitid fills the siginfo_t it is given and touches nothing else.
        let result = unsafe {
            let mut info = std::mem::zeroed::<libc::siginfo_t>();
            libc::waitid(libc::P_PID, pid, &mut info, libc::WEXITED | libc::WNOWAIT)
        };
        if result == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    });
}

/// `await_exit` with `peek` to wait by. Where that fails the child is reaped
/// here: whoever asks next may hold a lock, and is not to wait under it.
fn await_exit_by(child: &mut std::process::Child, peek: impl Fn(u32) -> std::io::Result<()>) {
    loop {
        match peek(child.id()) {
            Ok(()) => return,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => {
                let _ = child.wait();
                return;
            }
        }
    }
}

/// Ends one process if it is still the one that started at `started`.
pub fn end(pid: u32, started: u64) -> bool {
    crate::keeper::end_listed(pid, started)
}

/// Nothing tells a window here: none is spared.
pub fn windowed() -> Option<std::collections::HashSet<u32>> {
    Some(Default::default())
}

pub fn parents() -> Option<Vec<(u32, u32)>> {
    Some(Vec::new())
}

/// What the job holds now, by pid, start and name; None where the process
/// table cannot be read.
pub fn list(job: &Job) -> Option<Vec<(super::ProcRead, String)>> {
    Some(crate::keeper::listed(job)?.into_iter().map(|(pid, started_ms, name)| (super::ProcRead { pid, started_ms }, name)).collect())
}

/// What in the job the turn whose process was `cli` started: its process
/// group and session (`keeper::listed_of`), as no parent links are read here.
pub fn tree_of(job: &Job, cli: u32) -> Option<Vec<(super::ProcRead, String)>> {
    Some(
        crate::keeper::listed_of(job, cli)?
            .into_iter()
            .map(|(pid, started_ms, name)| (super::ProcRead { pid, started_ms }, name))
            .collect(),
    )
}

/// Every CLI here has a job (`adopt` never refuses): with none, nothing is known.
pub fn list_below(_root: u32) -> Option<Vec<(super::ProcRead, String)>> {
    None
}

/// `kill -0` answers while the process lives.
pub fn alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Its exit is known, code and all, once the wait is over, whether or not
    /// the wait could leave it unreaped.
    #[test]
    fn a_child_waited_for_has_exited_even_where_the_wait_fails() {
        let child = || std::process::Command::new("sh").args(["-c", "sleep 0.2; exit 3"]).spawn().unwrap();
        let code = |child: &mut std::process::Child| child.try_wait().unwrap().expect("exited").code();
        let mut waited = child();
        await_exit(&mut waited);
        assert_eq!(code(&mut waited), Some(3));
        let mut refused = child();
        await_exit_by(&mut refused, |_| Err(std::io::Error::from_raw_os_error(libc::EINVAL)));
        assert_eq!(code(&mut refused), Some(3));
    }
}

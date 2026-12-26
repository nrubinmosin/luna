use luna_window::diagnostics as ui;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

/// Cumulative CPU units, with process CPU always expressed in microseconds.
#[derive(Clone, Copy, Default)]
struct Cpu {
    process_us: Option<u64>,
    host: Option<(u64, u64)>,
}

fn percent(busy: u64, total: u64) -> String {
    if total == 0 {
        "unknown".into()
    } else {
        format!("{:.1}", 100.0 * busy as f64 / total as f64)
    }
}

fn known(value: Option<u64>) -> String {
    value.map_or_else(|| "unknown".into(), |value| value.to_string())
}

#[derive(Clone, Copy)]
struct Snapshot {
    at: Instant,
    cpu: Cpu,
}

static CPU: std::sync::Mutex<[Option<Snapshot>; 2]> = std::sync::Mutex::new([None, None]);
const CPU_INTERVAL: Duration = Duration::from_secs(2);

pub(crate) fn cpu_tick() {
    let mut history = CPU.lock().unwrap_or_else(|e| e.into_inner());
    if history[0].as_ref().is_some_and(|sample| sample.at.elapsed() < CPU_INTERVAL) {
        return;
    }
    history[1] = history[0].take();
    history[0] = Some(Snapshot { at: Instant::now(), cpu: cpu() });
}

pub(super) fn sample(window: bool, started: Instant) -> String {
    let history = *CPU.lock().unwrap_or_else(|e| e.into_inner());
    let sample = history.into_iter().flatten().find(|sample| sample.at.elapsed() >= CPU_INTERVAL);
    let (process, host) = sample.map_or_else(
        || ("unknown".into(), "unknown".into()),
        |before| {
            let after = cpu();
            let process = before
                .cpu
                .process_us
                .zip(after.process_us)
                .map_or_else(|| "unknown".into(), |(a, b)| percent(b.saturating_sub(a), before.at.elapsed().as_micros() as u64));
            let host = before.cpu.host.zip(after.host).map_or_else(
                || "unknown".into(),
                |((a_total, a_idle), (b_total, b_idle))| {
                    let total = b_total.saturating_sub(a_total);
                    percent(total.saturating_sub(b_idle.saturating_sub(a_idle)), total)
                },
            );
            (process, host)
        },
    );
    let (rss, free) = memory();
    let mut line = format!(
        "pid={} process_cpu_pct={} process_rss_kib={} system_cpu_pct={} system_free_kib={} uptime_s={} since_resume_s={}",
        std::process::id(),
        process,
        known(rss),
        host,
        known(free),
        started.elapsed().as_secs(),
        known(ui::resume_ms().map(|at| ui::elapsed_ms().saturating_sub(at) / 1000)),
    );
    if window {
        let (chats, working, environments) = ui::last_counts();
        let visibility = if ui::is_visible() { "visible" } else { "hidden" };
        let _ = write!(line, " chats={chats} working={working} environments={environments} window={visibility}");
    } else {
        let (chats, working) = crate::activity::diagnostic_counts();
        let environments = crate::environments::monitor::diagnostic_connected();
        let _ = write!(line, " chats={} working={} environments={} window=unknown", known(chats), known(working), known(environments));
    }
    line
}

#[cfg(windows)]
fn cpu() -> Cpu {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes, GetSystemTimes};

    fn ticks(t: FILETIME) -> u64 {
        (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
    }
    let (mut created, mut exited, mut kernel, mut user, mut idle) =
        (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: the pseudo-handle is local to this process and each pointer is
    // to a writable FILETIME.
    unsafe {
        let process_us = GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user)
            .ok()
            .map(|()| (ticks(kernel) + ticks(user)) / 10);
        let host =
            GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).ok().map(|()| (ticks(kernel) + ticks(user), ticks(idle)));
        Cpu { process_us, host }
    }
}

#[cfg(windows)]
fn memory() -> (Option<u64>, Option<u64>) {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut process = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    let mut system = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: both receive into initialized, correctly sized structures.
    unsafe {
        let rss = GetProcessMemoryInfo(GetCurrentProcess(), &mut process, process.cb).ok().map(|()| process.WorkingSetSize as u64 / 1024);
        let free = GlobalMemoryStatusEx(&mut system).ok().map(|()| system.ullAvailPhys / 1024);
        (rss, free)
    }
}

#[cfg(windows)]
pub(crate) fn sleep_gap_ms() -> u64 {
    use windows::Win32::System::SystemInformation::GetTickCount64;
    use windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTimePrecise;
    // SAFETY: these functions read the system clocks without taking pointers.
    unsafe { GetTickCount64().saturating_sub(QueryUnbiasedInterruptTimePrecise() / 10_000) }
}

/// A clock that only goes forward, and stands still while the machine sleeps
/// (`sleep_gap_ms` is what it leaves out).
#[cfg(windows)]
pub(crate) fn awake_ms() -> u64 {
    use windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTimePrecise;
    // SAFETY: reads a system clock, without taking pointers.
    unsafe { QueryUnbiasedInterruptTimePrecise() / 10_000 }
}

#[cfg(target_os = "linux")]
pub(crate) fn awake_ms() -> u64 {
    clock_ms(libc::CLOCK_MONOTONIC)
}

#[cfg(target_os = "macos")]
pub(crate) fn awake_ms() -> u64 {
    clock_ms(libc::CLOCK_UPTIME_RAW)
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(crate) fn awake_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

#[cfg(unix)]
fn process_cpu() -> Option<u64> {
    // SAFETY: getrusage initializes the struct on success.
    unsafe {
        let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
        if libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) != 0 {
            return None;
        }
        let usage = usage.assume_init();
        Some(
            (usage.ru_utime.tv_sec as u64 + usage.ru_stime.tv_sec as u64) * 1_000_000
                + usage.ru_utime.tv_usec as u64
                + usage.ru_stime.tv_usec as u64,
        )
    }
}

#[cfg(target_os = "linux")]
fn cpu() -> Cpu {
    let host = std::fs::read_to_string("/proc/stat").ok().and_then(|stat| {
        let mut values = stat.lines().next()?.split_whitespace().skip(1).take(8).map(str::parse::<u64>);
        let mut total = 0;
        let mut idle = 0;
        for (i, value) in (&mut values).enumerate() {
            let value = value.ok()?;
            total += value;
            if matches!(i, 3 | 4) {
                idle += value;
            }
        }
        Some((total, idle))
    });
    Cpu { process_us: process_cpu(), host }
}

#[cfg(target_os = "linux")]
fn memory() -> (Option<u64>, Option<u64>) {
    fn field(file: &str, name: &str) -> Option<u64> {
        let text = std::fs::read_to_string(file).ok()?;
        text.lines().find_map(|line| line.strip_prefix(name))?.split_whitespace().next()?.parse().ok()
    }
    (field("/proc/self/status", "VmRSS:"), field("/proc/meminfo", "MemAvailable:"))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn clock_ms(clock: libc::clockid_t) -> u64 {
    // SAFETY: clock_gettime initializes the struct on success.
    unsafe {
        let mut time = std::mem::MaybeUninit::<libc::timespec>::uninit();
        if libc::clock_gettime(clock, time.as_mut_ptr()) != 0 {
            return 0;
        }
        let time = time.assume_init();
        time.tv_sec as u64 * 1000 + time.tv_nsec as u64 / 1_000_000
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn sleep_gap_ms() -> u64 {
    clock_ms(libc::CLOCK_BOOTTIME).saturating_sub(clock_ms(libc::CLOCK_MONOTONIC))
}

#[cfg(target_os = "macos")]
fn mach_host() -> libc::mach_port_t {
    static HOST: std::sync::OnceLock<libc::mach_port_t> = std::sync::OnceLock::new();
    // SAFETY: one send right kept for the life of this process.
    *HOST.get_or_init(|| unsafe { libc::mach_host_self() })
}

#[cfg(target_os = "macos")]
fn cpu() -> Cpu {
    let mut cpu = std::mem::MaybeUninit::<libc::host_cpu_load_info>::zeroed();
    let mut count = libc::HOST_CPU_LOAD_INFO_COUNT;
    // SAFETY: the flavor and the count match the output buffer.
    let host = unsafe {
        let result = libc::host_statistics(mach_host(), libc::HOST_CPU_LOAD_INFO, cpu.as_mut_ptr().cast(), &mut count);
        (result == libc::KERN_SUCCESS && count == libc::HOST_CPU_LOAD_INFO_COUNT).then(|| {
            let ticks = cpu.assume_init().cpu_ticks.map(u64::from);
            (ticks.iter().sum(), ticks[libc::CPU_STATE_IDLE as usize])
        })
    };
    Cpu { process_us: process_cpu(), host }
}

#[cfg(target_os = "macos")]
fn memory() -> (Option<u64>, Option<u64>) {
    let mut process = std::mem::MaybeUninit::<libc::proc_taskinfo>::zeroed();
    let bytes = size_of::<libc::proc_taskinfo>() as i32;
    let mut stats = std::mem::MaybeUninit::<libc::vm_statistics64>::zeroed();
    let mut count = libc::HOST_VM_INFO64_COUNT;
    // SAFETY: each flavor and count match the supplied output buffer.
    unsafe {
        let got = libc::proc_pidinfo(libc::getpid(), libc::PROC_PIDTASKINFO, 0, process.as_mut_ptr().cast(), bytes);
        let rss = (got == bytes).then(|| process.assume_init().pti_resident_size / 1024);
        let status = libc::host_statistics64(mach_host(), libc::HOST_VM_INFO64, stats.as_mut_ptr().cast(), &mut count);
        let free = (status == libc::KERN_SUCCESS).then(|| {
            let stats = stats.assume_init();
            u64::from(stats.free_count) * libc::sysconf(libc::_SC_PAGESIZE).max(0) as u64 / 1024
        });
        (rss, free)
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn sleep_gap_ms() -> u64 {
    clock_ms(libc::CLOCK_MONOTONIC_RAW).saturating_sub(clock_ms(libc::CLOCK_UPTIME_RAW))
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn cpu() -> Cpu {
    Cpu { process_us: process_cpu(), ..Cpu::default() }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn memory() -> (Option<u64>, Option<u64>) {
    (None, None)
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(crate) fn sleep_gap_ms() -> u64 {
    0
}

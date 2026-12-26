//! What Luna's window costs while chats work, in the shots harness only
//! (`luna-window-shots --load SECS OUT.json`): the demo's four chats in one
//! off-screen window over a fake host, their sessions' output played into the
//! panes' sinks from a thread of its own, and the window's thread's own
//! processor time counted by part of a frame (frames.rs).
//!
//! Each scenario (`SCENARIOS`) runs `SECS`, `ROUNDS` times in turn with the
//! others, so that a busy PC shows as a spread and not as a difference
//! between two scenarios. A chat at work writes as a CLI's spinner does: its
//! one line drawn anew in a synchronized update, `SPIN_HZ` times a second,
//! each chat at its own moment. Real CLIs' rates differ; what a frame costs
//! does not depend on them.

use super::dist_json;
use super::frames::{self, PARTS, Totals};
use crate::demo::FakeHost;
use crate::host::cmd;
use crate::models::Models;
use crate::root::LunaWindow;
use gpui::{AnyWindowHandle, AsyncApp, Entity};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// A CLI's spinner, in updates a second.
const SPIN_HZ: u32 = 20;
const ROUNDS: usize = 3;
const CHATS: [&str; 4] = ["c-parser", "c-codex", "c-notes", "c-old"];
/// Of each of `CHATS`, bytes parsed so far.
static PARSED: [AtomicUsize; CHATS.len()] = [const { AtomicUsize::new(0) }; CHATS.len()];
/// The most of a flood that waits for the parser: enough that it never runs
/// dry, and far from what would be dropped.
const AHEAD: usize = 3 * crate::guest_wire::PTY_PIECE_MAX;
/// Pause between keys: no frame of the last echo is left when one goes.
const KEY_GAP: Duration = Duration::from_millis(130);

#[derive(Clone, Copy, PartialEq)]
enum Out {
    /// The spinner's line, another each time.
    Spin,
    /// Output that leaves the screen as it is: the window title's spinner,
    /// the cursor hidden and shown.
    Unseen,
    /// Lines scrolling by, more than one a frame.
    Stream,
    /// Lines scrolling by above the prompt as fast as they are parsed, in the
    /// largest pieces the core sends.
    Flood,
    /// The same of window titles, which change nothing on screen.
    UnseenFlood,
}

#[derive(Clone, Copy, PartialEq)]
enum Seen {
    Yes,
    Minimized,
    /// As on another virtual desktop: Windows cloaks the window.
    Cloaked,
}

struct Scenario {
    name: &'static str,
    /// Panes on the board, holding the first of `CHATS`; the rest are warm:
    /// their terminals live on, off screen.
    layout: usize,
    /// Which of `CHATS` write, and what.
    at_work: &'static [usize],
    out: Out,
    seen: Seen,
    typing: bool,
}

const fn scenario(name: &'static str, layout: usize, at_work: &'static [usize]) -> Scenario {
    Scenario { name, layout, at_work, out: Out::Spin, seen: Seen::Yes, typing: false }
}

const SCENARIOS: &[Scenario] = &[
    scenario("idle", 4, &[]),
    scenario("one pane, working", 1, &[0]),
    scenario("four panes, one working", 4, &[0]),
    scenario("four panes, all working", 4, &[0, 1, 2, 3]),
    scenario("one quiet pane, three chats working off screen", 1, &[1, 2, 3]),
    Scenario { out: Out::Unseen, ..scenario("four panes, output that changes nothing", 4, &[0, 1, 2, 3]) },
    Scenario { out: Out::Stream, ..scenario("one pane, streaming", 1, &[0]) },
    Scenario { out: Out::Stream, ..scenario("four panes, one streaming", 4, &[0]) },
    Scenario { seen: Seen::Minimized, ..scenario("minimized, four working", 4, &[0, 1, 2, 3]) },
    Scenario { seen: Seen::Cloaked, ..scenario("on another desktop, four working", 4, &[0, 1, 2, 3]) },
    Scenario { typing: true, ..scenario("typing, one pane", 1, &[]) },
    Scenario { typing: true, ..scenario("typing, four panes, three working", 4, &[1, 2, 3]) },
    Scenario { typing: true, out: Out::Flood, ..scenario("flood and typing, one pane", 1, &[0]) },
    Scenario { typing: true, out: Out::Flood, ..scenario("flood and typing, four panes", 4, &[0, 1, 2, 3]) },
    Scenario { typing: true, out: Out::UnseenFlood, ..scenario("flood that changes nothing and typing, one pane", 1, &[0]) },
];

/// A screen of a chat's text, dense as a CLI's transcript is.
fn page(cols: usize, rows: usize) -> String {
    const WORDS: &str = "the parser reads each chunk under its own hold of the lock and lets go before the next, so a frame waits for one ";
    let mut s = String::from("\x1b[2J\x1b[H");
    for row in 1..rows.saturating_sub(4) {
        let from = row * 7 % 40;
        let line: String = WORDS.chars().cycle().skip(from).take(cols * (55 + row * 13 % 40) / 100).collect();
        let (head, rest) = line.split_at(line.len() / 4);
        s += &format!("\x1b[{row};1H\x1b[1;38;5;{}m{head}\x1b[0m{rest}", 32 + row % 6);
    }
    s + &format!("\x1b[{};1H\x1b[2m{}\x1b[0m\x1b[{};1H> ", rows - 2, "\u{2500}".repeat(cols), rows - 1)
}

/// The `n`th piece a chat at work writes.
fn piece(out: Out, n: u32, rows: usize) -> String {
    match out {
        Out::Spin => {
            let glyph = ['\u{b7}', '\u{2722}', '\u{2733}', '\u{2736}', '\u{273b}', '\u{273d}'][n as usize / 2 % 6];
            let mut s = format!("\x1b[?2026h\x1b7\x1b[{};1H\x1b[38;2;215;119;87m{glyph} ", rows - 3);
            for (i, c) in "Reading the parser\u{2026}".chars().enumerate() {
                let lit = i as u32 == n % 24;
                s += &format!("\x1b[38;2;{}m{c}", if lit { "235;159;127" } else { "215;119;87" });
            }
            s + &format!("\x1b[0;2m (esc to interrupt \u{b7} {}s)\x1b[0m\x1b[K\x1b8\x1b[?2026l", n / SPIN_HZ)
        }
        Out::Unseen => format!("\x1b]0;{} Parser fix\x07\x1b[?25l\x1b[?25h", ['\u{2802}', '\u{2810}'][n as usize % 2]),
        Out::Stream => (0..3).map(|i| format!("\r\nline {n}.{i}: what the parser reads next, and what it leaves for later")).collect(),
        // The cursor goes back to the prompt after each few lines, hidden
        // until then, so that a key's echo is told by where it leaves it.
        Out::Flood => {
            let mut s = String::new();
            for i in 0.. {
                let block = format!(
                    "\x1b[?25l\x1b7\x1b[1;{0}r\x1b[{0};1H{1}\x1b[r\x1b8\x1b[?25h",
                    rows - 4,
                    (0..8).map(|j| format!("\r\n\x1b[3{}mline {n}.{i}.{j}\x1b[0m: what the parser reads next", j % 7)).collect::<String>()
                );
                if s.len() + block.len() > crate::guest_wire::PTY_PIECE_MAX {
                    break;
                }
                s += &block;
            }
            s
        }
        Out::UnseenFlood => format!("\x1b]0;{n} Parser fix\x07").repeat(crate::guest_wire::PTY_PIECE_MAX / 32),
    }
}

/// Plays a flood until told to stop: each chat's next piece as the parser
/// gets through the ones before.
fn flood(host: &FakeHost, scenario: &Scenario, rows: &[usize], stop: &AtomicBool) {
    let from: Vec<usize> = PARSED.iter().map(|n| n.load(Ordering::Acquire)).collect();
    let pieces: Vec<Vec<String>> = rows.iter().map(|rows| (0..4).map(|n| piece(scenario.out, n, *rows)).collect()).collect();
    let mut sent = [(0, 0); CHATS.len()];
    while !stop.load(Ordering::Acquire) {
        for &chat in scenario.at_work {
            let (bytes, n) = &mut sent[chat];
            while *bytes < PARSED[chat].load(Ordering::Acquire) - from[chat] + AHEAD {
                let piece = &pieces[chat][*n % pieces[chat].len()];
                host.output(CHATS[chat], piece.as_bytes());
                *bytes += piece.len();
                *n += 1;
            }
        }
        std::thread::sleep(Duration::from_micros(500));
    }
}

/// Plays the chats at work until told to stop.
fn play(host: Arc<FakeHost>, scenario: &'static Scenario, rows: Vec<usize>, stop: Arc<AtomicBool>) {
    if matches!(scenario.out, Out::Flood | Out::UnseenFlood) {
        return flood(&host, scenario, &rows, &stop);
    }
    let every = if scenario.out == Out::Stream { Duration::from_millis(16) } else { Duration::from_secs(1) / SPIN_HZ };
    let chats = scenario.at_work.len().max(1) as u32;
    let mut next = Instant::now();
    for n in 0.. {
        for &chat in scenario.at_work {
            if stop.load(Ordering::Acquire) {
                return;
            }
            host.output(CHATS[chat], piece(scenario.out, n, rows[chat]).as_bytes());
            next += every / chats;
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
        if scenario.at_work.is_empty() {
            return;
        }
    }
}

/// The window put where `seen` says, and back.
#[cfg(windows)]
fn place(window: AnyWindowHandle, seen: Seen, there: bool, cx: &mut AsyncApp) {
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
    use windows::Win32::UI::WindowsAndMessaging::{SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, ShowWindow};
    let Some(hwnd) = window.update(cx, |_, window, _| crate::desktop::hwnd(window)).ok().flatten() else { return };
    // SAFETY: this process's own window, off every display and never activated.
    unsafe {
        match seen {
            Seen::Yes => {}
            Seen::Minimized => {
                let _ = ShowWindow(hwnd, if there { SW_SHOWMINNOACTIVE } else { SW_SHOWNOACTIVATE });
            }
            Seen::Cloaked => {
                let on = i32::from(there);
                let _ = DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, (&raw const on).cast(), size_of_val(&on) as u32);
            }
        }
    }
}

#[cfg(not(windows))]
fn place(_: AnyWindowHandle, _: Seen, _: bool, _: &mut AsyncApp) {}

/// A key of the person's, by way of the window's own message queue: nothing
/// of the desktop's input is touched.
#[cfg(windows)]
fn press(window: AnyWindowHandle, cx: &mut AsyncApp) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_KEYDOWN, WM_KEYUP};
    let Some(hwnd) = window.update(cx, |_, window, _| crate::desktop::hwnd(window)).ok().flatten() else { return };
    const X: (usize, isize) = (0x58, 0x2d << 16 | 1);
    // SAFETY: messages to this process's own window.
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_KEYDOWN, WPARAM(X.0), LPARAM(X.1));
        let _ = PostMessageW(Some(hwnd), WM_KEYUP, WPARAM(X.0), LPARAM(X.1 | 0xc000_0000u32 as i32 as isize));
    }
}

#[cfg(not(windows))]
fn press(_: AnyWindowHandle, _: &mut AsyncApp) {}

/// This thread's processor time and the whole process's, in milliseconds.
#[cfg(windows)]
fn spent() -> (f64, f64) {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread, GetProcessTimes, GetThreadTimes};
    let ms = |t: FILETIME| ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) as f64 / 10_000.;
    let mut t = [FILETIME::default(); 8];
    let [a, b, kernel, user, c, d, all_kernel, all_user] = &mut t;
    // SAFETY: pseudo handles and out-parameters of ours.
    unsafe {
        let _ = GetThreadTimes(GetCurrentThread(), a, b, kernel, user);
        let _ = GetProcessTimes(GetCurrentProcess(), c, d, all_kernel, all_user);
    }
    (ms(t[2]) + ms(t[3]), ms(t[6]) + ms(t[7]))
}

#[cfg(not(windows))]
fn spent() -> (f64, f64) {
    (0., 0.)
}

/// Cycles a millisecond: the thread's counter runs at the processor's fixed
/// rate, whatever its clock does.
fn cycles_per_ms() -> f64 {
    let best = (0..20).map(|_| {
        let (at, from) = (Instant::now(), frames::cycles());
        while at.elapsed() < Duration::from_millis(10) {
            std::hint::spin_loop();
        }
        (frames::cycles() - from) as f64 / (at.elapsed().as_secs_f64() * 1000.)
    });
    // The most: a spin that lost the processor counts fewer.
    best.fold(0., f64::max)
}

struct Run {
    secs: f64,
    totals: Totals,
    thread_ms: f64,
    process_ms: f64,
    typed: usize,
}

/// The scenarios, on the window of the scene `chats-4`.
pub async fn run(
    window: AnyWindowHandle,
    view: Entity<LunaWindow>,
    models: Models,
    host: Arc<FakeHost>,
    secs: f64,
    only: &[String],
    cx: &mut AsyncApp,
) -> Result<Value, String> {
    #[cfg(windows)]
    gpui_platform_windows::observe_draws(frames::drawing);
    let rate = cycles_per_ms();
    let wait = |ms| Duration::from_millis(ms);
    let chosen: Vec<&'static Scenario> =
        SCENARIOS.iter().filter(|s| only.is_empty() || only.iter().any(|o| s.name.contains(o.as_str()))).collect();
    let mut runs: Vec<Vec<Run>> = chosen.iter().map(|_| Vec::new()).collect();
    let mut grid = Value::Null;
    for _ in 0..ROUNDS {
        for (scenario, runs) in chosen.iter().zip(&mut runs) {
            // All four shown first, so that those a smaller layout leaves out
            // stay warm.
            for layout in [4, scenario.layout] {
                models.workspace.update(cx, |w, cx| {
                    w.set_layout(layout, cx);
                    // Each layout has seats of its own.
                    for (pane, id) in CHATS.iter().take(layout).enumerate() {
                        w.put(pane, *id, cx);
                    }
                });
                cx.background_executor().timer(wait(150)).await;
            }
            let panes = cx.update(|cx| CHATS.map(|id| view.read(cx).board.read(cx).terminal_of(id)));
            let mut rows = Vec::new();
            for ((id, pane), parsed) in CHATS.iter().zip(&panes).zip(&PARSED) {
                let pane = pane.as_ref().ok_or_else(|| format!("{}: {id} has no terminal", scenario.name))?;
                let g = pane.read_with(cx, |p, _| {
                    // Once a pane: another round's is refused.
                    p.parser().on_parsed(|n| _ = parsed.fetch_add(n, Ordering::Release));
                    p.geom()
                });
                rows.push(g.rows);
                host.output(id, page(g.cols, g.rows).as_bytes());
                if *id == CHATS[0] && scenario.layout == 4 {
                    grid = json!({ "cols": g.cols, "rows": g.rows, "scale": g.scale });
                }
            }
            let typed_in = panes[0].clone().expect("checked above");
            let _ = window.update(cx, |_, window, cx| typed_in.update(cx, |p, cx| p.focus(window, cx)));
            place(window, scenario.seen, true, cx);
            // The last input's second of presents (vendor/PATCHES.md, patch
            // 4) runs out too.
            cx.background_executor().timer(wait(1100)).await;

            let stop = Arc::new(AtomicBool::new(false));
            let feeder = {
                let (host, stop, rows, scenario) = (host.clone(), stop.clone(), rows.clone(), *scenario);
                std::thread::Builder::new()
                    .name("luna-bench-feed".into())
                    .spawn(move || play(host, scenario, rows, stop))
                    .map_err(|e| e.to_string())?
            };
            let written = host.sends_of(cmd::WRITE_SESSION).len();
            let (from, started) = (spent(), Instant::now());
            frames::start();
            let mut typed = 0;
            while started.elapsed().as_secs_f64() < secs {
                if !scenario.typing {
                    cx.background_executor().timer(wait(100)).await;
                    continue;
                }
                // The echo comes at once: what is measured is Luna's part.
                let col = 3 + typed % 40;
                let row = rows[0] - 1;
                let echo = format!("\x1b[{row};{col}Hx{}", if col == 3 { "\x1b[K" } else { "" });
                host.echo_next(CHATS[0], echo);
                frames::key(col);
                press(window, cx);
                typed += 1;
                cx.background_executor().timer(KEY_GAP).await;
            }
            let totals = frames::stop();
            let (to, secs) = (spent(), started.elapsed().as_secs_f64());
            stop.store(true, Ordering::Release);
            let _ = feeder.join();
            place(window, scenario.seen, false, cx);
            let arrived = host.sends_of(cmd::WRITE_SESSION).len() - written;
            if arrived < typed {
                return Err(format!("{}: {typed} keys pressed, {arrived} reached the session", scenario.name));
            }
            runs.push(Run { secs, totals, thread_ms: to.0 - from.0, process_ms: to.1 - from.1, typed });
        }
    }
    let scenarios: Vec<Value> = chosen.iter().zip(&runs).map(|(s, runs)| summary(s, runs, rate)).collect();
    for s in &scenarios {
        println!("{}", line(s));
    }
    Ok(json!({ "secs": secs, "rounds": ROUNDS, "spin_hz": SPIN_HZ, "cycles_per_ms": rate, "grid_of_four": grid, "scenarios": scenarios }))
}

fn spread(v: impl Iterator<Item = f64>) -> Value {
    let mut v: Vec<f64> = v.map(|x| (x * 1000.).round() / 1000.).collect();
    v.sort_by(f64::total_cmp);
    json!({ "min": v[0], "median": v[v.len() / 2], "max": v[v.len() - 1] })
}

fn summary(s: &Scenario, runs: &[Run], rate: f64) -> Value {
    let ms = |t: &Totals| t.cycles.iter().sum::<u64>() as f64 / rate;
    let parts: serde_json::Map<String, Value> = PARTS
        .iter()
        .map(|(part, name)| {
            let of = |r: &Run| r.totals.cycles[*part as usize] as f64 / rate / (r.totals.presents.max(1)) as f64;
            ((*name).to_owned(), spread(runs.iter().map(of)))
        })
        .collect();
    let keys: Vec<f64> = runs.iter().flat_map(|r| r.totals.keys_ms.iter().copied()).collect();
    json!({
        "name": s.name,
        // Of one processor, the window's thread and all of the process.
        "thread_pct": spread(runs.iter().map(|r| ms(&r.totals) / r.secs / 10.)),
        "thread_times_pct": spread(runs.iter().map(|r| r.thread_ms / r.secs / 10.)),
        "process_pct": spread(runs.iter().map(|r| r.process_ms / r.secs / 10.)),
        "frames_s": spread(runs.iter().map(|r| r.totals.frames as f64 / r.secs)),
        "presents_s": spread(runs.iter().map(|r| r.totals.presents as f64 / r.secs)),
        "panes_a_frame": spread(runs.iter().map(|r| r.totals.panes as f64 / r.totals.frames.max(1) as f64)),
        "ms_a_present": parts,
        "keys": if s.typing { json!({ "pressed": runs.iter().map(|r| r.typed).sum::<usize>(), "to_screen_ms": dist_json(&keys, &[16.7, 33.4]) }) } else { Value::Null },
    })
}

fn line(s: &Value) -> String {
    let at =
        |v: &Value| format!("{:.2} [{:.2}-{:.2}]", v["median"].as_f64().unwrap(), v["min"].as_f64().unwrap(), v["max"].as_f64().unwrap());
    let parts: Vec<String> =
        PARTS.iter().map(|(_, name)| format!("{name} {:.2}", s["ms_a_present"][*name]["median"].as_f64().unwrap())).collect();
    let mut line = format!(
        "{}\n  thread % {}  process % {}  frames/s {}  presents/s {}  panes/frame {}\n  ms a present: {}",
        s["name"].as_str().unwrap(),
        at(&s["thread_pct"]),
        at(&s["process_pct"]),
        at(&s["frames_s"]),
        at(&s["presents_s"]),
        at(&s["panes_a_frame"]),
        parts.join(", "),
    );
    if let Some(k) = s["keys"].as_object() {
        line += &format!("\n  keys {}: {}", k["pressed"], k["to_screen_ms"]);
    }
    line
}

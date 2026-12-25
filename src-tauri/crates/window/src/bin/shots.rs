//! `luna-window-shots [--size WxH] [--scale PCT] [--part N/OF] OUT [FILTER...]`:
//! the window's demo scenes as PNGs in OUT, those whose name contains a FILTER
//! when any is given, at WxH and at the window scale PCT (one of its steps)
//! when asked; with `--part`, the Nth (from 0) of OF shares of them, for runs
//! side by side (src/shots.rs).
//! `luna-window-shots --bench SECS OUT.json`: the terminal's burst bench
//! (src/term/bench), its summary in OUT.json.
//! `luna-window-shots --load SECS OUT.json [SCENARIO...]`: what the window costs
//! while chats work (src/term/bench/load.rs), SECS a scenario.
//! `luna-window-shots --help`: all of these, and no shot is taken.

const USAGE: &str = "usage: luna-window-shots [--size WxH] [--scale PCT] [--part N/OF] OUT [FILTER...]
       luna-window-shots --bench SECS OUT.json
       luna-window-shots --load SECS OUT.json [SCENARIO...]
       luna-window-shots --help";

/// `arg` as a folder or a filter; what looks like an option and is none ends
/// the run before it can name a folder.
fn plain(arg: String) -> String {
    if arg.starts_with('-') {
        eprintln!("shots: unknown option {arg}\n{USAGE}");
        std::process::exit(2);
    }
    arg
}

fn main() {
    if std::env::args().skip(1).any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return;
    }
    let mut args = std::env::args().skip(1);
    let Some(first) = args.next() else { usage() };
    if first == "--bench" || first == "--load" {
        let (Some(secs), Some(out)) = (args.next().and_then(|s| s.parse::<f64>().ok()), args.next()) else {
            usage();
        };
        let out = plain(out).into();
        if first == "--load" {
            luna_window::load(out, secs, args.map(plain).collect());
        } else {
            luna_window::bench(out, secs);
        }
        return;
    }
    fn usage() -> ! {
        eprintln!("{USAGE}");
        std::process::exit(2);
    }
    let (mut size, mut scale, mut part, mut next) = (None, None, None, Some(first));
    let out = loop {
        match next.take() {
            Some(flag) if flag == "--size" => {
                let s = args.next().and_then(|s| {
                    let (w, h) = s.split_once('x')?;
                    Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))
                });
                size = Some(s.unwrap_or_else(|| usage()));
            }
            Some(flag) if flag == "--scale" => {
                scale = Some(args.next().and_then(|s| s.parse::<u16>().ok()).unwrap_or_else(|| usage()));
            }
            Some(flag) if flag == "--part" => {
                let p = args.next().and_then(|s| {
                    let (n, of) = s.split_once('/')?;
                    let (n, of) = (n.parse::<usize>().ok()?, of.parse::<usize>().ok()?);
                    (n < of).then_some((n, of))
                });
                part = Some(p.unwrap_or_else(|| usage()));
            }
            Some(out) => break plain(out),
            None => usage(),
        }
        next = args.next();
    };
    let out = std::path::PathBuf::from(out);
    let filters = args.map(plain).collect();
    if let Err(e) = std::fs::create_dir_all(&out) {
        eprintln!("shots: cannot make {}: {e}", out.display());
        std::process::exit(2);
    }
    luna_window::shots(out, filters, size, scale, part);
}

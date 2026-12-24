//! The core's fingerprint: a hash of everything the Rust side is built from,
//! save the version number. Two builds with the same fingerprint run the same
//! Rust code, whatever their versions and frontends; an update that only
//! touched the frontend keeps it, and a window attaches to a running core only
//! of its own fingerprint (corelink.rs `verdict`).
//!
//! build.rs includes this file (`#[path]`) to stamp the binary; the crate
//! compiles it for its tests alone, which hold it to every input the core is
//! compiled from.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// What the core is compiled from beside `src/`, `Cargo.toml` and
/// `Cargo.lock`, relative to the crate: build.rs itself, the sidecar crate
/// (its sources are walked separately below) and the files an
/// `include_str!` or `include_bytes!` outside a test reaches outside `src/` —
/// the system texts Luna serves: its roles' defaults and notes
/// (library/system.rs), and the updater's endpoint and key
/// (desktop/updater.rs), and the environment tool check run by the fake CLIs.
/// The CLI floors, which a release may raise alone, are in `src/` (cli.rs `floor`).
/// The exe's icon and version resource (build.rs) and the tray's icon in
/// `icons/` (desktop/tray.rs) are the window's: the core never makes a window
/// or a tray.
pub const INPUTS: &[&str] = &[
    "build.rs",
    "crates/docker-proxy/Cargo.toml",
    "resources/system/environment.md",
    "resources/system/role-lead.md",
    "resources/system/role-helper.md",
    "resources/system/note.md",
    "updater.json",
    "../scripts/env-image-tools.test.sh",
];

/// The fingerprint of the crate at `root`, its `LUNA_FLAVOR` being `flavor`.
/// Line endings are hashed as LF so a Windows checkout and the Docker mount of
/// it agree.
pub fn core_fingerprint(root: &Path, flavor: &str) -> String {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else {
                out.push(p);
            }
        }
    }
    let text = |p: &Path| std::fs::read_to_string(root.join(p)).unwrap_or_default().replace("\r\n", "\n");

    let mut files = Vec::new();
    walk(&root.join("src"), &mut files);
    walk(&root.join("crates/docker-proxy/src"), &mut files);
    let mut files: Vec<PathBuf> = files.into_iter().filter_map(|f| f.strip_prefix(root).ok().map(Path::to_path_buf)).collect();
    files.sort();
    let mut h = Sha256::new();
    for f in &files {
        h.update(f.to_string_lossy().replace('\\', "/").as_bytes());
        h.update(text(f).as_bytes());
    }
    for input in INPUTS {
        h.update(text(Path::new(input)).as_bytes());
    }
    // The manifest and the lock without the one line each that a release bumps.
    let manifest = text(Path::new("Cargo.toml"));
    let mut in_package = false;
    for line in manifest.lines() {
        if line.starts_with('[') {
            in_package = line == "[package]";
        }
        if !(in_package && line.starts_with("version")) {
            h.update(line.as_bytes());
        }
    }
    let lock = text(Path::new("Cargo.lock"));
    let mut after_luna = false;
    for line in lock.lines() {
        if !(after_luna && line.starts_with("version")) {
            h.update(line.as_bytes());
        }
        after_luna = line == "name = \"luna\"";
    }
    h.update(flavor.trim().as_bytes());
    h.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("luna-fingerprint-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        dir
    }

    /// A release that changes only the CLI policy (a floor in cli.rs) is a
    /// new core: a window of it must not attach to the old one, which would
    /// go on enforcing the old policy.
    #[test]
    fn a_policy_only_change_is_a_new_core() {
        let root = scratch("policy");
        for (f, text) in [
            ("src/lib.rs", "fn main() {}\n"),
            ("src/cli.rs", "const CLAUDE_FLOOR: &str = \"2.1.300\";\n"),
            ("build.rs", "fn main() {}\n"),
            ("Cargo.toml", "[package]\nname = \"luna\"\nversion = \"1.0.0\"\n"),
            ("Cargo.lock", "[[package]]\nname = \"luna\"\nversion = \"1.0.0\"\n"),
        ] {
            std::fs::write(root.join(f), text).unwrap();
        }
        let before = core_fingerprint(&root, "");
        std::fs::write(root.join("src/cli.rs"), "const CLAUDE_FLOOR: &str = \"2.1.319\";\n").unwrap();
        assert_ne!(core_fingerprint(&root, ""), before, "the policy is compiled in");
        // A version bump alone is not.
        let after = core_fingerprint(&root, "");
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"luna\"\nversion = \"1.0.1\"\n").unwrap();
        std::fs::write(root.join("Cargo.lock"), "[[package]]\nname = \"luna\"\nversion = \"1.0.1\"\n").unwrap();
        assert_eq!(core_fingerprint(&root, ""), after);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Whether `attribute` keeps what it is on to tests. One that names `test`
    /// beside something else (`any(test, unix)`) does not.
    fn for_tests(attribute: &str) -> bool {
        attribute.starts_with("#[cfg(test)]") || attribute.starts_with("#[cfg(all(test,")
    }

    /// `text` without its inline modules for tests alone, found by their
    /// braces: what a build of the app compiles of the file. Braces inside the
    /// tests' strings come in pairs, as format strings do.
    fn shipped(text: &str) -> String {
        let mut out = String::new();
        let mut lines = text.lines().peekable();
        while let Some(line) = lines.next() {
            let gated = for_tests(line.trim_start());
            // A test module, its helpers shared with other tests' or not.
            let module = |l: &&str| {
                let l = l.trim_start();
                ["mod ", "pub mod ", "pub(crate) mod "].iter().any(|m| l.starts_with(m)) && l.trim_end().ends_with('{')
            };
            if gated && lines.peek().is_some_and(module) {
                let mut depth = 0i32;
                for l in lines.by_ref() {
                    depth += l.matches('{').count() as i32 - l.matches('}').count() as i32;
                    if depth <= 0 {
                        break;
                    }
                }
                continue;
            }
            out.push_str(line);
            out.push('\n');
        }
        out
    }

    #[test]
    fn a_test_module_is_not_what_ships() {
        let text = "const A: &str = include_str!(\"a\");\n#[cfg(all(test, not(windows)))]\nmod acl {\n    fn f() { format!(\"{x}\"); }\n    \
                    const B: &str = include_str!(\"b\");\n}\nconst C: u8 = 0;\n#[cfg(test)]\nmod tests {\n    const D: &str = include_str!(\"d\");\n}\n\
                    #[cfg(test)]\npub(crate) mod shared {\n    const E: &str = include_str!(\"e\");\n}\n";
        assert_eq!(shipped(text), "const A: &str = include_str!(\"a\");\nconst C: u8 = 0;\n");
    }

    /// Where the modules `file` declares for tests alone (`mod x;`) lie: each
    /// one's file, and the folder of its own modules.
    fn test_modules(file: &Path, text: &str) -> Vec<PathBuf> {
        let dir = file.parent().unwrap();
        let children = match file.file_stem().and_then(|stem| stem.to_str()).unwrap() {
            "lib" | "main" | "mod" => dir.to_path_buf(),
            stem => dir.join(stem),
        };
        let mut out = Vec::new();
        let mut attributes = Vec::new();
        for line in text.lines().map(str::trim) {
            if line.starts_with("#[") {
                attributes.push(line);
                continue;
            }
            let name =
                line.strip_suffix(';').and_then(|l| l.split_once("mod ")).filter(|(vis, _)| vis.is_empty() || vis.starts_with("pub"));
            if let Some((_, name)) = name.filter(|_| attributes.iter().any(|a| for_tests(a))) {
                match attributes.iter().find_map(|a| a.strip_prefix("#[path = \"")?.strip_suffix("\"]")) {
                    Some(path) => out.push(dir.join(path)),
                    None => out.extend([children.join(format!("{name}.rs")), children.join(name)]),
                }
            }
            attributes.clear();
        }
        out
    }

    /// The files from outside `src` that an `include_str!` / `include_bytes!`
    /// in what ships of it compiles in.
    fn compiled_in(src: &Path) -> Vec<PathBuf> {
        fn walk(dir: &Path, out: &mut Vec<(PathBuf, String)>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    let text = std::fs::read_to_string(&p).unwrap().replace("\r\n", "\n");
                    out.push((p, text));
                }
            }
        }
        let mut files = Vec::new();
        walk(src, &mut files);
        let tests: Vec<_> = files.iter().flat_map(|(f, text)| test_modules(f, text)).collect();
        files.retain(|(f, _)| !tests.iter().any(|t| f.starts_with(t)));
        let mut outside = Vec::new();
        for (f, text) in &files {
            let shipped = shipped(text);
            for mac in ["include_str!(\"", "include_bytes!(\""] {
                for (i, _) in shipped.match_indices(mac) {
                    let rest = &shipped[i + mac.len()..];
                    let rel = &rest[..rest.find('"').unwrap()];
                    let target = f.parent().unwrap().join(rel);
                    let target = std::fs::canonicalize(&target).unwrap_or_else(|e| panic!("{}: {rel}: {e}", f.display()));
                    if !target.starts_with(src) {
                        outside.push(target);
                    }
                }
            }
        }
        outside
    }

    #[test]
    fn a_test_module_in_a_file_of_its_own_is_not_what_ships() {
        let root = scratch("modules").canonicalize().unwrap();
        let reads = |up: &str, file: &str| format!("const A: &str = include_str!(\"{up}{file}\");\n");
        for (f, text) in [
            ("src/lib.rs", "#[cfg(test)]\nmod tests;\nmod a;\n#[cfg(any(test, unix))]\nmod both;\n".to_owned()),
            ("src/tests.rs", reads("../", "by-tests") + "mod deeper;\n"),
            ("src/tests/deeper.rs", reads("../../", "by-tests")),
            ("src/a.rs", "#[cfg(all(test, unix))]\n#[path = \"a_tests.rs\"]\npub(super) mod tests;\n#[cfg(test)]\nmod kit;\n".to_owned()),
            ("src/a_tests.rs", reads("../", "by-tests")),
            ("src/a/kit.rs", reads("../../", "by-tests")),
            ("src/both.rs", reads("../", "by-both")),
            // No module of lib.rs's `tests`, whatever its name.
            ("src/b/tests.rs", reads("../../", "by-b")),
            ("by-tests", String::new()),
            ("by-both", String::new()),
            ("by-b", String::new()),
        ] {
            std::fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
            std::fs::write(root.join(f), text).unwrap();
        }
        let mut found = compiled_in(&root.join("src"));
        found.sort();
        assert_eq!(found, [root.join("by-b"), root.join("by-both")]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Every file an `include_str!` / `include_bytes!` outside a test module
    /// compiles in from outside `src/` is one of `INPUTS`, so a change to it
    /// moves the fingerprint. A path built with `concat!` is not read here:
    /// those are test fixtures (session/fixtures.rs, coreproc.rs tests). Not
    /// on Windows: it reads the checkout as it runs, and the Windows test
    /// executables run away from the container they were built in.
    #[cfg(not(windows))]
    #[test]
    fn every_file_the_core_compiles_in_is_fingerprinted() {
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR")).canonicalize().unwrap();
        let inputs: Vec<_> = INPUTS.iter().map(|input| crate_dir.join(input).canonicalize().unwrap()).collect();
        let outside = compiled_in(&crate_dir.join("src").canonicalize().unwrap());
        assert!(!outside.is_empty(), "the scan found nothing: the role texts at least are compiled in");
        // The window's icons are no input of the core's (INPUTS).
        for f in outside.iter().filter(|f| !f.starts_with(crate_dir.join("icons"))) {
            assert!(inputs.contains(f), "{} is compiled into the core but not in fingerprint::INPUTS", f.display());
        }
    }
}

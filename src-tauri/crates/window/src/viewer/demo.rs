use crate::demo::{FakeHost, WindowAct};
use crate::host::cmd;
use serde_json::json;

const MARKDOWN: &str = "# Luna

Run Claude Code and Codex CLI sessions side by side in terminal panes. See the [user guide](docs/user-guide/README.md) or [the releases page](https://github.com/nrubinmosin/luna/releases).

> Luna keeps its own files in one folder: the exe's folder wherever that is writable.

## Install

1. Download the installer from the release page.
2. Run it; Luna starts in the tray.
3. Add an account in **Menu → Accounts**.

```powershell
pwsh ./scripts/test-build.ps1 -Run
# a throwaway build beside its exe
```

## Layout

| Folder | What lives there | Notes |
| ------ | ---------------- | ----- |
| `src-tauri/` | The app and the window crate | Rust |
| `docs/` | User guide, architecture, ADRs | Markdown |
| `scripts/` | Build, gate, live tests | PowerShell 7.4+ |

---

### Also

- Skills and instructions: [Library](docs/user-guide/library.md)
- License: see `LICENSE`
";

fn path(relative: &str) -> String {
    let root = if cfg!(windows) { r"E:\Projects\Personal\luna" } else { "/home/dev/projects/luna" };
    let path: std::path::PathBuf = std::path::Path::new(root).join(relative).components().collect();
    path.into_os_string().into_string().unwrap()
}

pub(crate) fn scenes() -> Vec<(&'static str, WindowAct)> {
    vec![
        ("viewer-markdown", |w, window, cx| w.demo_file(path("README.md"), None, window, cx)),
        ("viewer-editor", |w, window, cx| w.demo_file(path("README.md"), None, window, cx)),
        ("viewer-markdown-source", |w, window, cx| w.demo_file(path("README.md"), Some(12), window, cx)),
        ("viewer-narrow-board", |w, window, cx| w.demo_file(path("README.md"), None, window, cx)),
        // The production sidebar is 232 px. Reserve the wider fixture for screenshots.
        #[cfg(all(feature = "shots", not(test)))]
        ("viewer-stress-board", |w, window, cx| {
            w.sidebar.update(cx, |sidebar, cx| sidebar.demo_width(456., cx));
            cx.notify();
            w.demo_file(path("README.md"), None, window, cx);
        }),
        ("viewer-changed", |w, window, cx| {
            w.demo_file(path("README.md"), None, window, cx);
            w.demo_viewer_changed(false, cx);
        }),
        ("viewer-link-lost", |w, window, cx| {
            w.demo_file(path("README.md"), None, window, cx);
            w.demo_viewer_changed(true, cx);
        }),
        ("viewer-source", |w, window, cx| w.demo_file(path("src-tauri/src/library/reach.rs"), Some(42), window, cx)),
        ("viewer-binary", |w, window, cx| w.demo_file(path("docs/brand/logo.png"), None, window, cx)),
        ("viewer-binary-editor", |w, window, cx| w.demo_file(path("docs/brand/logo.png"), None, window, cx)),
        ("viewer-missing", |w, window, cx| w.demo_file(path("docs/old-notes.md"), None, window, cx)),
    ]
}

pub(crate) fn answer(host: &FakeHost, scene: &str) {
    let text_file = |text: &str| json!({ "text": text, "size": text.len(), "encoding": "UTF-8", "lineCount": text.lines().count() });
    match scene {
        "viewer-markdown"
        | "viewer-editor"
        | "viewer-markdown-source"
        | "viewer-narrow-board"
        | "viewer-stress-board"
        | "viewer-changed"
        | "viewer-link-lost" => {
            host.answer(cmd::READ_TEXT_FILE, text_file(MARKDOWN));
        }
        "viewer-source" => {
            let text = include_str!("../../../../src/library/reach.rs");
            host.answer(cmd::READ_TEXT_FILE, text_file(text));
        }
        "viewer-binary" | "viewer-binary-editor" => host.fail(cmd::READ_TEXT_FILE, Some("not a text file")),
        "viewer-missing" => host.fail(cmd::READ_TEXT_FILE, Some("file does not exist")),
        _ => {}
    }
}

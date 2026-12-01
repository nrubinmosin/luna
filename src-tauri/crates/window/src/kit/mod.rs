//! The kit (ADR-0036): every part the window is drawn with, in one place.
//! Gruvbox's colors (theme.rs) on Aqua's forms: glossy, rounded faces with
//! glass on their upper half, the gel for what is chosen or main, the red
//! gel for what destroys, sunken wells to type in, rounded windows inside
//! the window casting a shadow, capsules and dots for a status, source
//! lists and menus lit in the gel. Views compose these and draw no face of
//! their own: a look changed here changes everywhere.

mod badge;
mod button;
mod choice;
mod frame;
#[cfg(feature = "shots")]
pub mod gallery;
pub mod list;
mod menu;
mod paint;
pub mod tip;

pub use badge::{badge, capsule, dot, status_chip, status_dot, status_fill};
pub use button::{Button, OnClick, Segment, Segmented, button, close_box, face, primary, segmented, segmented_tipped, toggle};
pub use choice::{check, radio};
pub use frame::{Confirm, Tone, alert, base_name, card, field, frame, inset, meter, note, path_text, row, section, well};
pub use menu::{DropItem, Dropdown, Line, MenuItem, menu};
pub use paint::{H, R_FRAME, bar, cast, lifted, sunk};
pub use tip::{Tipped, tips_on};

// Not on Windows, whose tests are built in Docker and run elsewhere, away
// from the sources; Linux runs them where it builds.
#[cfg(all(test, not(windows)))]
mod tests {
    use std::path::Path;

    /// Every `.rs` file under `dir`, with its path.
    fn sources(dir: &Path, out: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).expect("the sources").flatten() {
            let path = entry.path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push((path.display().to_string(), std::fs::read_to_string(&path).expect("a source")));
            }
        }
    }

    /// The kit is the one place a face is painted: no view builds its own
    /// gradient or shadow, so a look changed in the kit changes everywhere.
    #[test]
    fn no_view_paints_a_face_of_its_own() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        sources(&src, &mut files);
        assert!(files.len() > 50, "the sources are all there");
        let kit = src.join("kit").display().to_string();
        let strays: Vec<String> = files
            .iter()
            .filter(|(path, _)| !path.starts_with(&kit))
            .flat_map(|(path, text)| {
                ["linear_gradient(", "BoxShadow {"].into_iter().filter(|raw| text.contains(raw)).map(move |raw| format!("{path}: {raw}"))
            })
            .collect();
        assert!(strays.is_empty(), "paint outside the kit (kit/paint.rs has the tokens): {strays:#?}");
    }
}

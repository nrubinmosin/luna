//! The kit (ADR-0036): every part the window is drawn with, in one place.
//! Gruvbox's colors (theme.rs) on Snow Leopard's Aqua: gel lozenges with
//! a gloss over their upper half and a caustic glow at the bottom, the blue
//! gel for what is chosen or main, the red gel for what destroys, words in
//! the accent for a link, sunken wells to type in, rounded cards and regions lifted by tone and a soft
//! shadow rather than a line, capsules and beads for a status, quiet tags for a kind, source lists
//! with the Snow Leopard selection bar, menus lit in it, an Aqua scrollbar,
//! and drawn checkboxes, radios, toggles and steppers. Views compose these
//! and draw no face of their own: a look changed here changes everywhere.

mod badge;
mod button;
mod choice;
mod frame;
#[cfg(feature = "shots")]
pub mod gallery;
pub mod list;
mod menu;
pub(crate) mod paint;
mod scroll;
pub(crate) mod text;
pub mod tip;
mod window_controls;

#[cfg(test)]
pub(crate) use badge::drawn_status;
#[cfg_attr(not(feature = "shots"), allow(unused_imports))]
pub use badge::{
    COUNT_DOT, PILL_PAD, badge, capsule, capsule_gel, capsule_raised, capsule_soft, count_dot, dot, dot_on_gel, helper_pills, hollow_dot,
    quoted, row_dot, status_chip, status_dot, status_fill, tag,
};
pub use button::{Button, OnClick, Segment, Segmented, button, close_box, face, link, primary, segmented, toggle};
#[cfg_attr(not(feature = "shots"), allow(unused_imports))]
pub use choice::{Tick, check, check_part, radio, stepper, switch};
pub use frame::{
    Confirm, Tone, account_meter, alert, card, field, frame, frame_title, frame_with_controls, inset, marked, meter, next_setting_row,
    note, path_text, section, setting_row, sheet, well,
};
pub(crate) use frame::{alert_content, frame_with_close_focus};
pub use menu::{DropItem, Dropdown, Line, MenuItem, Pick, caret, menu};
pub(crate) use menu::{PANE_MENU_ROW_H, flat_key_target, key_target, menu_with_scroll, tab_controls};
pub(crate) use paint::mix;
#[cfg_attr(not(feature = "shots"), allow(unused_imports))]
pub use paint::{
    Gel, H, H_PILL, R, R_CARD, R_FRAME, R_WELL, Ringed, bar, board_shade, card_shadow, cast, fade, head, scrim, selected_text, sunk,
    sunk_deep, under_bar,
};
#[cfg(test)]
pub(crate) use paint::{H_SMALL, soft_text};
pub use scroll::{End, end_fits, end_in_view, end_mark, end_seen, is_scroll_key, scroll, scroll_key};
pub(crate) use text::bold;
pub use tip::{Tipped, tips_on};
pub use window_controls::{Control, Corner, control, native_controls};

pub(crate) use frame::target_path;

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
            // glow.rs is the kit's animated face: it paints the shadows and
            // gradients the kit's tokens give it.
            .filter(|(path, _)| !path.starts_with(&kit) && !path.ends_with("glow.rs"))
            .flat_map(|(path, text)| {
                ["linear_gradient(", "BoxShadow {"].into_iter().filter(|raw| text.contains(raw)).map(move |raw| format!("{path}: {raw}"))
            })
            .collect();
        assert!(strays.is_empty(), "paint outside the kit (kit/paint.rs has the tokens): {strays:#?}");
    }

    #[test]
    fn window_animations_do_not_repeat() {
        let mut files = Vec::new();
        sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
        for (path, text) in files {
            let code: String = text.chars().filter(|c| !c.is_whitespace()).collect();
            for repeating in [concat!(".repeat", "()"), concat!(".repeat_", "synced(")] {
                assert!(!code.contains(repeating), "repeating animation in {path}");
            }
        }
    }
}

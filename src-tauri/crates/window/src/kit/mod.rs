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
pub use button::{Button, Kind, OnClick, Segment, Segmented, button, close_box, face, primary, segmented, segmented_tipped, toggle};
pub use choice::{checkbox, checkbox as check, radio};
pub use frame::{Confirm, Tone, alert, base_name, card, field, frame, inset, meter, note, path_text, row, section, well};
pub use menu::{DropItem, Dropdown, Line, MenuItem, menu};
pub use paint::{H, R_FRAME, bar, cast, lifted, sunk};
pub use tip::{Tipped, tips_on};

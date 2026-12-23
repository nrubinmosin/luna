# ADR-0036: Paint the window in Gruvbox with glossy, rounded chrome and event-driven motion

- **Status:** Accepted; amends [ADR-0030](0030-scope-of-0-20.md) (the
  static, flat look)
- **Date:** 2026-12-01

## Context

ADR-0030 gave the native window a retro, high-contrast and static look:
Windows 95 gray chrome (`#c0c0c0`), 1 px bevels and black frames, navy and
VGA-blue title bars, a teal board, no gradients, shadows or rounding, and
no motion at all (`theme.rs`, `term/colors.rs`). In use the light theme
reads cold and, in the terminal, washed out: a CLI's own truecolor grays
(Claude Code's secondary text, its status lines) pass the terminal's
4.5:1 floor on pure white and still look faint beside pure black text.
The person who uses Luna asked for a warmer, more contrasting look across
the whole window, chrome and terminal alike, built as one design code.

On the table: tune the existing palettes; adopt a known terminal scheme
for colors only; or adopt a scheme and a chrome style together. The scheme
chosen is Gruvbox (morhetz/gruvbox, MIT), its hard contrast in both modes;
the chrome style is the glossy, rounded look of Mac OS X 10.6 (raised gel
buttons, unified title bars, source lists, sheets), drawn in Gruvbox's
colors, not Apple's. A mockup of both themes was agreed before this record.

What holds either way: chrome body text at 7:1 against its ground and the
black on a status fill at 4.5:1 (the tests in `theme.rs`); one monospace
font, Cascadia Mono; an idle window draws nothing (frames on demand,
vendor/PATCHES.md patch 3), so Luna costs no CPU while nothing changes.

## Decision

**Colors.** Both palettes in `theme.rs` and both terminal ramps in
`term/colors.rs` are Gruvbox hard, and every color in them is exactly one of
Gruvbox's (a test holds it; only opacity and gradients derived from them
are not). Dark: ground `#1d2021` (the terminal's, the wells, the frames),
the board `#282828` and the chrome and bars `#32302f`, lit edges `#504945`,
text `#fbf1c7`/`#d5c4a1`, and Gruvbox's bright accents (`#fb4934`,
`#b8bb26`, `#fabd2f`, `#83a598`, `#d3869b`, `#8ec07c`, `#fe8019`). Light:
ground `#f9f5d7`, the board and the wells `#ebdbb2`, and the cards, panes and
the terminal on a warm `#fbf1c7`, a row under the pointer `#d5c4a1`, text
`#1d2021`/`#3c3836`. Each level of that ladder steps off the one below it
by tone and a soft shadow, in the light theme as in the dark. What is chosen (a chosen board, a default button, a
selected row, the selection) is Gruvbox's faded blue `#076678`, as a gel, in
both themes. Status fills keep their meaning (green working, yellow waiting,
aqua background, red failed) in Gruvbox's bright hues. The terminal's 16
colors follow Gruvbox's own terminal scheme (`colors/gruvbox.vim`,
`g:terminal_color_0..15`): dark takes the neutral colors for 1-6 and the
bright ones for 9-14; light takes the faded colors for 9-14, and for 1-6
too, where the scheme's neutral ones fall below 3:1 on the light ground,
and keeps black (slot 0) at dark0 `#282828`, not the scheme's light ground.
A dim shade that would miss 7:1 is replaced by the next darker or lighter
one of the scheme, never kept. The terminal's contrast floor for a
program's own colors rises from 4.5:1 to 7:1 for ordinary text and from
3:1 to 4.5:1 for SGR dim.

**Shape.** Mac OS X Snow Leopard's Aqua, in Gruvbox's colors. Every pill,
badge and button is a gel lozenge: a body at 95% that is deep at its top
edge, steps to a deeper band at the half and lightens toward the bottom, a
white gloss capsule over the upper half, a caustic pooled inside the bottom
edge, a rim one shade darker than the body, a tight drop shadow and one
tinted with the gel's own color. Neutral gels are gray (bg2 to bg3 in the
light theme, with a visible shadow); what is chosen or main is Gruvbox's
faded blue, what destroys its red, the status fills the bright hues, Claude
Code orange and Codex gray (blue is Luna's own). A list's chosen row is
Snow Leopard's selection bar, a blue gradient the list's width, inset a
little, gray while the window is inactive, and a row under the pointer
steps to bg2. Nothing is ruled off by a line: levels are told apart by tone,
soft shadow, an inset well or a fade line, and the radius steps down from
the region (14) through the pane and card (10), the row and well (6) to the
control (5). Choices in a row are flat segments in a well, the chosen one a
gel; checkboxes, radios, toggles and steppers are drawn; every scrolling
area has an Aqua scrollbar; on Windows and Linux the window's controls are the ordinary three
(minimize, maximize or restore, close) as clear glyphs on the title bar's
right, a rounded tonal step under the pointer and the red accent on close,
selected by `kit::native_controls()`, which keeps AppKit's traffic lights
on the left on macOS. The parts are built once, in one kit (`kit/`): its tokens (sizes,
the radius ladder, the gels, the shadows) and its components. Views compose
them and paint no face of their own, which a test holds, so a look changed
in the kit changes everywhere.

**Motion.** Motion is allowed where an event starts it and ends on its own,
in under a quarter of a second: a dialog fades in with its scrim, a
question over a panel comes down as a sheet, a status bar panel rises into
place (`motion.rs`, gpui's one-shot animations). A control's face
answers the pointer over the durations and curves of the mockups' "Motion"
table (`glow.rs`, `motion.rs`): a gel lifts and glows, a capsule swells, a
chosen segment or box pops, a toggle's knob slides, a row steps to bg2, each
in 60 to 200 ms; gpui's own hover styles switch at once, so the window eases
them itself, asking for frames only while one moves. Nothing loops: no pulsing status, no
spinners that run while waiting, and the caret stays steady, since any of
these would draw frames for as long as it lasts. gpui-component's own
motion stays off: of its widgets the window hosts only fields and the
editor, which need none. Where `App::reduce_motion` is set, gpui draws each
animation at its end at once. The desktop host follows the Windows and
macOS accessibility preferences. Menus switch the selection fill and its
text color together so the label stays legible.

## Consequences

- The window looks warmer and holds more contrast in both themes, and its
  chrome reads as one system; the terminal's colors match the chrome's.
- `theme.rs`'s palette gains what the shapes need (gradient stops, shadow,
  the gel), and every view that paints a bevel by hand moves to the shared
  widgets. The contrast tests stay, with the new colors.
- Raising the terminal's floor changes what some programs' truecolor looks
  like: a gray meant to be faint reads darker. That is the point here, and
  applies to Claude Code and Codex alike.
- Motion costs frames while it runs. The idle-CPU property holds only as
  long as every animation ends by itself; a looping one is a bug.
- The demo scenes' shots, the README screenshots and the docs that
  describe the look (`architecture/native-window.md`, `user-guide/window.md`)
  change with the slices that carry this out.
- gpui draws a face from rectangles, rounded quads and two-stop gradients,
  with no radial gradient and no text shadow, so the gel's caustic is drawn as
  columns that each fade upward and its body a silhouette painted twice under a mask
  of each half. The mockups' working-dot pulse and cursor blink are not
  carried over: a loop would draw frames for as long as it lasts.
- Gruvbox's colors are used, not its code; it is MIT, and no notice is owed
  for a palette, but its name is credited in `theme.rs`.
- The approved mockups of the rework that carries this out, with the
  control kit's numbers (gel recipe, ladders, motion), are kept in
  [docs/design/ui-polish](../design/ui-polish/README.md).

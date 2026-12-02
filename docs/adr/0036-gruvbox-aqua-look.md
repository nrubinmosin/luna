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
ground `#f9f5d7` (the terminal's, the wells, lit edges), the board
`#ebdbb2` and the chrome and bars `#f2e5bc`, frames `#7c6f64`, text
`#1d2021`/`#3c3836`. What is chosen (a chosen board, a default button, a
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

**Shape.** Controls are raised: a vertical gradient with a lit top edge, a
4-6 px radius and a small drop shadow; pressed, they sink (an inset shadow,
the gradient reversed). Choices in a row (boards, panes) are one segmented
control. Status chips are capsules. Bars (the title bar, a pane's header,
the status bar) are unified gradients. Panes and dialogs cast a shadow;
dialogs open as sheets from the bar above them. The title bar shows Luna's
icon (`icons/32x32.png`) where a colored square stood. The parts are built
once, in one kit (`kit/`): its tokens (sizes, rounding, the gloss and the
glass, the shadows) and its components (buttons, segments, boxes and
radios, drop-downs and menus, source lists, fields, capsules, badges and
dots, frames and sheets, alerts, meters, tooltips). Views compose them and
paint no face of their own, which a test holds, so a look changed in the
kit changes everywhere.

**Motion.** Motion is allowed where an event starts it and ends on its own,
in under a quarter of a second: a dialog fades in with its scrim, a
question over a panel comes down as a sheet, a status bar panel rises into
place (`motion.rs`, gpui's one-shot animations). A control's glass
brightens under the pointer and darkens while held, easing over 120 ms
(`glow.rs`): gpui's own hover styles switch at once, so the window eases
them itself, asking for frames only while one moves. Nothing loops: no pulsing status, no
spinners that run while waiting, and the caret stays steady, since any of
these would draw frames for as long as it lasts. gpui-component's own
motion stays off: of its widgets the window hosts only fields and the
editor, which need none. Where `App::reduce_motion` is set, gpui draws each
animation at its end at once.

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
- Gruvbox's colors are used, not its code; it is MIT, and no notice is owed
  for a palette, but its name is credited in `theme.rs`.
- The approved mockups of the rework that carries this out, with the
  control kit's numbers (gel recipe, ladders, motion), are kept in
  [docs/design/ui-polish](../design/ui-polish/README.md).

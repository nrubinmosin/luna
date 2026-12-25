# The ui-polish mockups

The approved design for the window's 0.26 rework, as static HTML: open
`index.html` in a browser. Each page has a dark/light toggle and live hover,
press and focus states.

- `kit.html` with `kit.css` and `kit.js`: the one control set every screen
  uses. It holds the numbers the code carries over: the Aqua gel recipe, the
  radius and tone ladders for both themes, the Motion table (property,
  duration, easing) and where each separation comes from.
- `shell.html`: navigation (every panel from Menu), the sidebar, a chat pane's
  title bar and the status bar's account pills.
- `settings.html`, `accounts.html`, `library.html`, `viewer.html`: those
  panels.
- `properties.html`: one session's properties (identity, launch, state,
  MCP, library), opened from a pane's "…" menu or a chat-list row.

The look follows [ADR-0036](../../adr/0036-gruvbox-aqua-look.md): Mac OS X
Aqua in Gruvbox hard. The mockups are the spec the code was built from, not a
second source of truth: where the window and a mockup differ, the window and
its docs win, and a later rework adds its own folder beside this one.

## Where the window differs, and why

The kit's controls were measured against `kit.css` in both themes. What is not
the same is meant:

- **gpui cannot draw it.** Labels have no text shadow, a dialog's scrim does not
  blur what is under it, and a gel's caustic is drawn in columns.
- **Nothing loops** (ADR-0036): the working dot does not pulse and carets do not
  blink.
- **Contrast** (ADR-0036: body text 7:1, text on a fill 4.5:1). Secondary text is
  `--text2` where the mockups use `--dim`; Settings' and Properties' labels keep
  `--dim`, which steps to `--text2` on a lit row. A tag's ground in the dark
  theme is 3% cream, not 5%. A name an agent chose, in the dialog
  that asks for a yes, stands in a box with a line round it (3:1), not in a tag.
- **A chat's state has one color**, the chat list's, in the status bar, a pane's
  title bar and the helpers too: green at work, yellow waiting for you, aqua busy in
  the background, a hollow ring at rest (ADR-0036). The mockups draw working in aqua
  and idle in green, which leaves nothing to tell a chat's background work by.
- **Dots** are at 3:1 on every ground: in the light theme a deeper shade of the
  mockups' bright colors, and on the selection bar in a line of the bar's text,
  which a resting chat's hollow dot is drawn in. A chat whose core is not up has a
  smaller hollow dot, not a fainter one.
- **Links and what went wrong** are told as
  [library-clarity](../library-clarity/README.md#links-and-contrast) settled: a
  link's words are bold and in the text color over a 2 px line in the accent, and
  one that takes no click is plain text; a red or yellow dot stands before words
  in the text color. Two keep a color under 7:1: a link in a document the viewer
  renders, whose line gpui's text view paints in the words' own color, and a
  menu's **Delete**, at 4.5:1 or more.
- **A button that is off** is a faint plain gray whatever it is for, with a label
  that can still be read (3:1). The mockups fade its color and its label alike,
  and a faded blue or red reads as one to press. A box, a switch, a field or a
  menu's face that is off has no line round it, only its well.
- **Focus.** Flat buttons, links and list rows, which have no face to put a ring
  round, are ringed inside their edge, and so is a box together with its label.
  The mockups give these no focus state.
- **Swelling is for what a click does something with.** The mockups swell every
  pill under the pointer; a capsule that is only a reading stays still.
- **A dialog's title bar** is the panels' 34 px, not 38: small screens need the
  room.
- **A narrow pane's bar** (420 px and under) has 6 px at its pills' ends, not 9,
  and 3 px between them, not 5, so that a chat's name and folder keep a few
  letters.
- **An account in Properties** is one line in its pill, cut where it is longer,
  with the whole name in the tooltip and a copy button beside it: a pill holds no
  second line.
- **`.note`** is a dim line without a box, which would take room from what it
  explains.
- **Not in the kit**: `.kbd`, the table and the sideways scrollbar, which no
  screen uses.

# The ui-polish mockups

The approved design for the window's 0.26 rework, as static HTML: open
`index.html` in a browser. Each page has a dark/light toggle and live hover,
press and focus states.

- `kit.html` with `kit.css` and `kit.js`: the one control set every screen
  uses. It holds the numbers the code carries over: the Aqua gel recipe, the
  radius and tone ladders for both themes, the Motion table (property,
  duration, easing) and where each separation comes from.
- `shell.html`: navigation (every panel from Menu), the sidebar, a chat pane's
  title bar, the status bar's account pills, the frosted title bar.
- `settings.html`, `accounts.html`, `library.html`, `viewer.html`: those
  panels.
- `properties.html`: one session's properties (identity, launch, state,
  MCP, library), opened from a pane's "…" menu or a chat-list row.

The look follows [ADR-0036](../../adr/0036-gruvbox-aqua-look.md): Mac OS X
Aqua in Gruvbox hard. The mockups are the spec the code was built from, not a
second source of truth: where the window and a mockup differ, the window and
its docs win, and a later rework adds its own folder beside this one.

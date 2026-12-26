### Changed

- The window runs on GPUI 0.3.0 and gpui-component 1.1.0. A line break pasted
  into a one-line field becomes a space instead of joining the lines. Editors
  mark the indented block the cursor is in with a stronger line.

### Fixed

- On Windows, Luna's window no longer waits for a busy graphics card to take a
  frame. The frame is shown once there is room, and the window goes on taking
  keys and clicks meanwhile.
- On Windows, the window no longer keeps every character it ever drew in every
  size: past 64 MB of graphics memory it starts over.

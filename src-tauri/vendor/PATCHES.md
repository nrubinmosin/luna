# Vendored crates

`gpui_platform_windows` 0.3.0, GPUI's Windows platform crate, and
`gpui_renderer_d3d11` 0.3.0, the Direct3D 11 renderer it draws with (both
Apache-2.0), are vendored here and patched in through `[patch.crates-io]` in
`src-tauri/Cargo.toml`. Their first commit in this repository is the crates
exactly as their `.crate` files on crates.io hold them. Source changes are
marked `luna patch` (`git grep "luna patch" -- src-tauri/vendor`). The source
files are kept byte for byte (`-text` in `.gitattributes`).

75 markers cover thirteen Rust source files and the renderer's `Cargo.toml`.

The first three patches were made and measured in a spike before they came
here (frames, latency and idle CPU on this crate with and without them). The
fourth came with 0.20.1, the fifth after 0.24.1. All were first made on
`gpui-pre-windows` 0.3.12, the snapshot these two crates grew out of, and
carried over to 0.3.0, which has none of them.

On macOS and Linux the crates are not in the graph at all.

Luna's builds and package tests resolve the patched crates through the
workspace lockfile, `src-tauri/Cargo.lock`. The published crates' standalone
`Cargo.lock` describes their upstream resolution.

A further patch or a new release of GPUI is a decision of its own. For a new
release, extract both published crates manually, omit their `Cargo.lock`, and
commit that copy before carrying the patches over in the next commit. The repo
ignores the standalone lockfiles in case they are extracted with the crates.

Paths below are in `gpui_platform_windows/src/` unless they name the renderer.

## 1. Shaders at runtime

`gpui_renderer_d3d11`: `src/directx_renderer.rs`, `Cargo.toml`, and `build.rs`
removed. Upstream's release build includes bytecode that `build.rs` makes with
`fxc.exe`, which runs on a Windows build host only, or takes from a folder
`GPUI_SHADERS_DIR` names; on Luna's Linux cross-build of a release it panics
for want of either. Its debug build compiles the `.hlsl` at runtime from the
build host's path. The patch replaces the `shader_resources` module: the HLSL
is embedded (`include_str!`) and compiled at startup with `D3DCompile`
(`d3dcompiler_47.dll`, shipped with every Windows 10/11, the compiler
`fxc.exe` wraps), same profiles and `/O3`, once per process. gpui_platform's
`runtime_shaders` feature does not help: it only forwards to the macOS and iOS
crates.

## 2. Unattended windows

`window.rs`, `events.rs`, `gpui_platform_windows.rs`.
Upstream already shows a window opened with `focus: false` with
`SW_SHOWNOACTIVATE`, and gpui itself never calls `activate()` on open. The
patch adds a process-wide switch,
`gpui_platform_windows::set_unattended_windows`, off until a caller turns it on. With it on, a window opened with `focus: false` is
unattended: it is `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` instead of
`WS_EX_APPWINDOW` (off the taskbar and Alt+Tab); it keeps the bounds it was
given even off every display (upstream moves them to the primary's
defaults), and is shown there with `SetWindowPos(SWP_NOACTIVATE |
SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_SHOWWINDOW)` instead of
`SetWindowPlacement` (whose rectangle is in workspace coordinates, not the
screen's); `WM_MOUSEACTIVATE` is answered `MA_NOACTIVATE` (upstream answers
`MA_ACTIVATE` always), so a click does not activate it; and `activate()` does
nothing for it (upstream's sends a synthesized Alt keypress with `SendInput`
to win the foreground; gpui-component's notifications call it). With the
switch off, `focus: false` means what it does upstream.

Luna turns the switch on only in the test build's background mode
(`LUNA_TEST_WINDOW=background`, `crates/window/src/lib.rs` `run`) and in the
shots harness: the window goes past the right edge of every display
(`crates/window/src/offscreen.rs`), never activated, never on the taskbar.
Left as it is, since nothing in that mode resizes the window:
`PlatformWindow::resize` calls `SetWindowPos` without `SWP_NOACTIVATE`.

## 3. Frames on demand

`window.rs`, `platform.rs`, `events.rs`, `direct_manipulation.rs`. Upstream's vsync thread `RedrawWindow`s every
visible window on every vsync, so an idle window's main thread wakes that
often to find nothing to draw: 1.2-2% of a core per process idle. gpui core
already supports demand-driven platforms (`PlatformWindow::frame_waker`, called
when a window becomes dirty, and `schedule_frame`, for follow-up frames);
gpui_platform_windows leaves both at their no-op defaults. The patch:

- A request is a property on the window's own HWND (`rm-luna-frame-demand`) plus a
  signal of one auto-reset event (`window.rs`). The vsync thread sleeps on the
  event, with no timeout but for the case below, redraws at once the windows whose property it takes,
  then waits for a vsync only to pace the next round (`platform.rs`). Signals
  that coalesce still find every property, and a request made during a scan
  leaves the event signaled for the next round. Stopping signals the event too
  (`detach_gpu`), and a thread that wakes to stop signals it again on its way
  out.
- `draw_window` (`events.rs`) validates the update region before the draw, not
  after it as upstream does: the vsync thread can take a request gpui makes
  during the draw and invalidate the window before the draw returns, and
  validating afterwards would drop that frame. A draw deferred because another
  was in progress asks for its frame again. A draw that presented nothing asks
  again, up to 8 times in a row, which covers gpui core's own early return for
  a request that comes during one of its draws.
- Only a present that succeeded counts as one (`window.rs` `draw`). One that
  failed (the device removed or reset after the vsync thread last looked)
  wakes the vsync thread, which checks the device and recovers it, and the
  draw asks for its frame again; asleep, the thread would not have looked
  before some unrelated request. A failed resize of the renderer, which sets
  the flag that has the devices recreated, wakes it too (`events.rs`).
- A window restored from minimized asks for a forced frame (`events.rs`
  `handle_size_msg`): a request made while it was minimized found no callback
  to draw with and was spent, and gpui, no longer dirty, asks for none.
- Upstream's vsync thread also tells a window when it became presentable or
  stopped being so, which it finds by looking on every vsync. Hiding,
  minimizing and showing come with messages that ask for a frame; DWM showing
  a window again that it had hidden on another virtual desktop does not. So
  while a window is hidden that way, and only then, the thread wakes every
  250 ms to look (`window.rs` `LOOK_AGAIN_MS`).
- DirectManipulation (touchpad gestures) is pumped only in a drawn frame, so a
  touchpad contact asks for a frame, and so does every pump for 250 ms after it
  and while the gesture or its inertia runs (`direct_manipulation.rs`).

Untested: a real touchpad, high-rate input, device loss, mixed DPI.

## 4. Frames through input

`window.rs`, `events.rs`. With frames on demand (patch 3)
a window presents only when something changed. A variable-refresh monitor
(G-SYNC, FreeSync) whose refresh follows the window's presents then falls to
its floor between them (48 Hz on the 48-165 Hz monitor it was seen on), and
everything on that monitor stutters while Luna is used: a key or a scroll
waits for the next slow refresh. Upstream never meets this, as its vsync
thread redraws every window on every vsync; gpui itself keeps presenting for
a second after high-rate input (its `InputRateTracker`, zed-industries/zed
PR 45369, Apache-2.0), which under frames on demand nothing asks for. The
patch is the same idea for the person's own input, not ported code:

- The person's own input in a window (`counts_as_input`: keys, text and IME
  composition, mouse buttons, wheels, a move with a button held; not a bare
  mouse move) keeps it alive for a second (`KeepAlive`, `KEEP_ALIVE`),
  restarted by each input (`events.rs` `handle_msg`), and asks for a frame.
- A draw of a window kept alive passes `require_presentation` to gpui, which
  then presents even an unchanged frame and skips its throttling, and asks
  for the next vsync's frame (`events.rs` `draw_window`). So the window
  presents at the display's rate until a second after the last input, then
  stops; an idle window draws nothing, as before.

For NVIDIA's G-SYNC Luna also turns G-SYNC off for its own exe in the
driver's profiles (src/desktop/gsync.rs), which leaves the monitor at its
fixed rate whatever Luna presents; this patch is for the variable refresh
that setting does not reach (another vendor's, or a driver that refused it).

The crate's `keep_alive_tests` run through `scripts/windows-tests.ps1`
locally and in CI. The test build runs off screen, so this check leaves
the behavior on a VRR monitor unmeasured.

## 5. An opaque swap chain

`gpui_renderer_d3d11`: `src/directx_renderer.rs`. Upstream makes the DirectComposition
swap chain `DXGI_ALPHA_MODE_PREMULTIPLIED`, so a pixel's alpha reaches the
desktop compositor. Luna's frames draw every
pixel opaque, but an overlay that hooks into `Present` (NVIDIA's, opened and
closed with Alt+Z) was seen to leave alpha below one in parts of the frame:
the wallpaper showed through the title bar and the pane headers, and with
frames on demand (patch 3) it stayed until something made the window draw
again (a move, a resize). The patch makes the swap chain
`DXGI_ALPHA_MODE_IGNORE`, which composition swap chains take as well, so
alpha never reaches the compositor.

## 6. Draw and Present breadcrumbs

`gpui_renderer_d3d11`: `src/diagnostics.rs` (Luna's own file),
`src/directx_renderer.rs`, `src/gpui_renderer_d3d11.rs`. An optional callback
(`observe_draws`, which `gpui_platform_windows` passes on) around synchronous
DirectX Draw and Present calls. The window watchdog can name the active
call when the event loop stalls. The upstream device-loss and draw errors
still go through the existing logger.

## 7. Presents that do not wait

`gpui_renderer_d3d11`: `src/directx_renderer.rs`; `gpui_platform_windows`:
`put_off.rs` (Luna's own file), `window.rs`, `events.rs`, `graphics.rs`.
Upstream presents with `Present(0, 0)` on the window's thread, and DXGI may
hold that call while the GPU is behind: the window then takes no input until
the GPU has caught up. The patch presents with `Present1` and
`DXGI_PRESENT_DO_NOT_WAIT`, which fails with `DXGI_ERROR_WAS_STILL_DRAWING`
instead of waiting:

- That is no error but a frame put off (`Presented::PutOff`). The frame stays
  in the back buffer, and the window asks the vsync thread for its next round,
  so there is one try per vsync, outside patch 3's budget of eight: gpui takes
  the frame for shown and will not ask.
- Only the paint the vsync thread asks for tries. The timer of a move, resize
  or menu loop, which runs faster than the display, leaves a window with a
  frame that waits alone.
- Refused for half a second, a frame may be so for long, with a display that is
  off or a remote session that is gone. Each try is then twice as far from the
  last one, from 16 ms up to 250 ms. A window timer asks the vsync thread for
  it. A frame shown, or the person's input in the window, brings back one try
  per vsync.
- The next `draw_window` first presents the frame that waits, without drawing
  it again (`present_waiting_frame`). While it still waits nothing new is
  drawn, so a GPU that is behind gets no more work, and a forced render asked
  for meanwhile is kept. Once it has gone through, the same `draw_window` goes
  on to gpui and draws the newest state.
- A resize or a lost device takes the back buffer and the frame in it. The
  window still owes one (`PutOff::owed`), so gpui is asked to present whether
  anything changed or not.
- The state is each window's own. A window that is minimized, hidden or cloaked
  (on another virtual desktop) does not try the frame that waits. Shown again,
  it does at once, or within the 250 ms patch 3 takes to see that it is no
  longer cloaked. A cloaked window with no frame waiting draws as before. An
  occluded window's present is a success, as before.
- A frame put off for half a second is told to an optional observer
  (`observe_frames_put_off`), once, and again when the window shows a frame.

DXGI does not document that the back buffer keeps its content after the
refusal, only that the operation was neither executed nor scheduled. Not
covered: the renderer's other calls that a driver may block in (`Map` of the
instance buffers, texture uploads, `ResizeBuffers`), which patch 6 still names
as Draw or not at all.

## 8. Bounds on what the backend keeps

- Glyphs: `gpui_renderer_d3d11`, `src/directx_atlas.rs`,
  `src/directx_renderer.rs`; `gpui_platform_windows`, `events.rs`,
  `graphics.rs`. A window's atlas keeps every glyph and icon it ever drew, in
  textures of 1 or 4 MiB. gpui removes them when the scale factor changes, and
  images when they are dropped, and an empty texture is freed; nothing removes
  them by volume, so each font size, weight and character shown adds to them.
  Before a draw, a window whose glyphs and icons take more than 64 MiB
  (`GLYPH_BUDGET`) evicts them all, and the draw is a forced one, so that no
  cached view replays a tile that is gone. Evicting all is what gpui itself
  does on a new scale factor. The budget is looked at between frames and not
  enforced when a tile is made, so one frame may go over it. A scene that needs
  more than the budget by itself is drawn anew once: the next eviction waits
  until the glyphs take 16 MiB more than that frame did (`GlyphRoom`). A lost
  device resets that with the textures.
- Refused tasks: `refused.rs` (Luna's own file), `dispatcher.rs`. When the
  thread pool refuses a task or a timer, upstream leaks it (knowingly, for a
  pool that is shutting down) and whoever awaits it waits for good. The patch
  runs it once on one of four workers, which start at the first refusal and
  take from one queue ordered by time. Where no worker can be started either,
  the tasks stay in the queue and every later dispatch tries again. Priorities
  are not kept.

DirectWrite's maps (`direct_write.rs`) are left as they are. They hold one
entry per font asked for, per font and size laid out, and per fallback face,
a few dozen bytes each.

## 9. A missing monitor, said once

`events.rs`, `window.rs`. Upstream logs `No monitor detected!` as an error at
every `WM_DISPLAYCHANGE` that finds the window on no monitor, so monitors
asleep or a remote session ended repeat it. The patch logs it once, as a
warning, and again only after a change has found the window a monitor in
between.

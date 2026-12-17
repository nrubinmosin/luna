# Incident diagnostics

The window and core each offer records to a bounded writer queue. The writer
appends `DIAG` records to the existing private `luna.log`, using its shared
rotation and lock. A record carries the time it was offered, the process ID,
an activity, and a measurement. The value is milliseconds for delays, bytes
for terminal output, KiB for input pressure, and a local connection number
for a link ending or reattaching. Other records count occurrences.

The window watchdog posts one outstanding probe and checks it every 250 ms.
An unanswered probe starts a freeze record at 500 ms. Recovery records the
wait until the event loop next handles the probe. The watchdog can write
while the window is still stalled. Breadcrumbs describe the instrumented
work on the window thread. The activity can be generic when the stall is
inside an operating system or GPUI call. Watchdog durations measure the
missed probe and can undercount the stall by up to a poll interval under
normal scheduling. Native move, size and menu loops, file pickers, system
resume and idle hidden windows suppress probes.

Key timing follows one outstanding sample from the focused terminal through
the normal shared Claude Code and Codex PTY path. The sampled send uses a
nonzero ID in the existing one-way request. The core echoes that ID and
timings as optional metadata beside the first subsequent output batch.
The pane finishes the sample when a frame paints the parsed output. Output
may include an unrelated CLI redraw. The sample ends at GPUI paint, before
presentation. After five seconds without output, the record describes an
ordinary no-output sample. At most one sample is pending per window.
Core-to-PTY time includes the write. When the CLI outputs before the write
returns, the first read bounds that stage and the separate write incident
records the full call.

For This PC, both processes use the same host monotonic clock. For a guest,
the core reports durations measured inside the guest, including output
batching. The window subtracts those durations and its paint delay from the
total to estimate both directions of the link together. The guest and
desktop never subtract timestamps from one another. Only matching builds
attach the timing metadata. Older peers keep their existing one-way send and
output formats.

Slow inline commands, input locks, PTY and connection writes, queue waits,
files saved by the native writer, and the Docker relay spawn under the link
lock have their own activity labels. The log also records connection loss
and reattachment, replay and output pressure, failed drawing and device
loss on Windows, notices, and command deadlines.

Context is collected when a record is written. CPU percentages come from
a short sample, with process CPU relative to a single logical CPU. The
writer reads process resident memory and system available memory where the
platform supplies them. The window includes its last observed chat, working
chat and attached environment counts. A missing reading is marked
`unknown`.

The queue holds 64 records per process. A full queue counts losses. Each
incident kind writes at most three detail lines per minute per process,
then one summary with the count and highest value. The log rotates at about
4 MiB and retains one previous generation. New diagnostics carry counts,
durations, fixed activity names and error kinds. They carry no keys, chat
titles, terminal output, configuration contents, credentials or command lines.

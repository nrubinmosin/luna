# Incident diagnostics

The window and core each offer records to a bounded writer queue. The writer
appends `DIAG` records to the existing private `luna.log`, using its shared
rotation and lock. A record carries the time it was offered, the process ID,
an activity, and a measurement. The value is milliseconds for delays, bytes
for terminal output, KiB for input pressure, and a local connection number
for a link ending or reattaching. Other records count occurrences.

The window watchdog checks one outstanding probe every 250 ms. A record
starts when either the loop has failed to come round for 500 ms or the
probe has gone unanswered that long. If short tasks keep completing ahead
of the probe, `busy:<activity>` gives the most time-consuming activity and
the task count. Busy durations start at the probe's posting time. A probe
delay with no recorded tasks is `unattributed`. Recovery keeps the stalled
activity and closes an announced freeze even if a native loop or hiding
suppresses the next probe. For an instrumented block that ends between
checks, the watchdog uses the window's
longest completed activity since its last check. A block that crosses
500 ms between two polls may have only an end line. Breadcrumbs can still
be generic inside an uninstrumented call. Native move, size and menu loops,
file pickers, system resume and idle hidden windows suppress probes.

Key timing follows short terminal input through the shared Claude Code and
Codex PTY path. Clipboard and published attachment pastes retain the usual
zero request ID. The sampled send
uses a nonzero ID in the existing one-way request. The core includes that
ID and bounded timing alongside subsequent output. The pane finishes the
sample when a frame paints the parsed output, before presentation. The
`window_queue_ms` stage is the time between input and dispatch to the host
for This PC and guests. The PTY output is a byte stream. One silent key
followed by unrelated output may read as a slow CLI. If a call starts and
returns within two milliseconds, a read racing its return can use its read
timestamp for the newest-key timing only. Focus loss and hiding cancel the
sample. Samples expire at 60 seconds. A blocked write that returns has its
own duration record.

While typing continues without a paint, the window also keeps the first
key and a count. The run survives up to five seconds between keys. Three
or more unanswered keys at least 500 ms old produce one
`typing-stalled-started` record on the watchdog check. The pane closes a
run when it paints output tagged after the first key's finished write.
If the first tag is missing, a later tag from the same run can close it
and reports `unconfirmed` if there was an onset. Untagged redraws leave
the run open. The onset identifies whether the run is waiting for output
or paint. If a run with an onset is overtaken, detached, or expires,
its end line names the stage as `abandoned`. Start and end records have
rate limits independent of `key-to-paint`.

For This PC, both processes use the same host monotonic clock. For a guest,
the core reports durations measured inside the guest, including output
batching. The window subtracts those durations and its paint delay from the
total to estimate both directions of the link together. The guest and
desktop never subtract timestamps from one another. Only matching builds
attach the timing metadata. A peer can omit timing. Overlong or malformed
timing is discarded without dropping valid terminal bytes.

Slow inline commands, input locks, PTY and connection writes, queue waits,
files saved by the native writer, and the Docker relay spawn under the link
lock have their own activity labels. The log also records connection loss
and reattachment, replay and output pressure, notices, and command deadlines.
Environment attachment begin, chunk and publish waits of 500 ms or more
are recorded by operation. Failed and canceled transfers give a fixed
reason. Background timings cover the shared status read for each
environment, Stop, Remove, Update, Open in Terminal, Paste from, and
Library review and exchange. These records omit paths, filenames,
and settings keys.
The existing logs retain failed drawing and device loss on Windows, and
messages with their original detail.

The watchdog and the core's existing activity tick take cumulative CPU
readings. On an incident, the writer compares a fresh reading with a baseline
at least two seconds old. Process CPU is relative to one logical CPU. The
writer reads process resident memory and system available memory where the
platform supplies them. The window includes its last observed chat, working
chat and attached environment counts. A missing reading is marked
`unknown`.

The queue holds 64 records per process. A full queue counts losses. Each
incident kind writes at most three detail lines per minute per process,
then one summary with the count, highest value and its activity. The log rotates at about
4 MiB and retains one previous generation. New diagnostics carry counts,
durations, fixed activity names and error kinds. They carry no keys, chat
titles, terminal output, configuration contents, credentials or command lines.

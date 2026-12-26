# Incident diagnostics

The window and core each offer records to a bounded writer queue. The writer
appends `DIAG` records to the existing private `luna.log`, through the log's
own [queue](power-and-lifecycle.md#logging). A record carries the time it was offered, the process ID,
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
Over a hidden window whose thread has done nothing for a second, with
nothing left to report, the watchdog sleeps up to 2 s at a time; work
starting on that thread, or the window showing, wakes it at once.

On Windows a frame the GPU has no room for is put off, and the window goes on
([native-window.md](native-window.md)), so no freeze record names that wait.
`frame-put-off-started` says that a window's frame has been put off for
500 ms, and `frame-put-off-ended` that the window shows a frame again, with
the whole time. Both have the activity `gpu-present`. A shorter wait leaves no
record. The time counts tries, each gap between two for at most 400 ms, so a
window hidden meanwhile does not add its hidden time. The records say that
DXGI reported the GPU as busy, not what kept it busy. Key timing ends at the
paint, before the present, so a frame put off is not in `key-to-paint`.

Key timing follows short terminal input through the shared Claude Code and
Codex PTY path. Clipboard and published attachment pastes retain the usual
zero request ID. The sampled send
uses a nonzero ID in the existing one-way request. The core includes that
ID and bounded timing alongside subsequent output. The pane finishes the
sample when a frame paints the parsed output, before presentation. The
`window_queue_ms` stage is the time between input and dispatch to the host
for This PC and guests. On Windows it starts when the key went down for a key
the pane sends itself (Enter, the arrows, a chord). Text comes as a character
message, stamped as Windows makes it of its key press, so what the press waited
for a hung window is not in it; elsewhere no such wait is. The PTY output is a
byte stream. One silent key followed by unrelated output may read as a slow CLI.
If a call starts and
returns within two milliseconds, a read racing its return can use its read
timestamp for the newest-key timing only. Focus loss and hiding cancel the
sample, and so does a frame of the pane while it has not the keyboard or its
window is not the active one (`keys::frame`): with a dialog over the pane nobody
waits for that paint, and the next one would time the dialog. Samples expire at 60 seconds. A blocked write that returns has its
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
its end line names the stage as `abandoned`, and what the window knows of it:

- `ended_by`: `new-typing` (more than five seconds after the last key),
  `other-pane`, `left-pane` (the person moved the keyboard out of it or put it
  out of sight), `pane-restarted` (its session was started or attached again on a
  new link to the core), `pane-gone`, `window-left`, `send-failed`, `expired`,
  `window-closed`, or `unconfirmed`. Leaving the window can take the focus
  from the pane first, and then reads `left-pane`.
- `waited_for`: `awaiting-output` or `awaiting-paint`.
- `last_key_ms`: the time since the last key. The value counts from the
  first one, so it holds the time after the person stopped typing as well.
- `window_queue_ms`: the first key's, as in a completed run.

Start and end records have rate limits independent of `key-to-paint`.
A completed run names
`waiting-for-cli-output` when the longest stage is the time between the
PTY write and the next output read. The `pty_to_output_ms` field measures
that gap for both CLIs, including any PTY scheduling delay. Where the core's own
reader was away for more than half of the gap, the stage is `reader-away` instead. In a gap of
100 ms or more, `reader_busy_ms` gives the part in which the core's reader
of that PTY was not back at it: waiting for a lock on the session's modes,
screen or scrollback, or still handling the output before. Near zero, the
reader was ready and nothing came from the CLI or the PTY. Without the field
the gap was shorter, or the environment's core does not send it. A lock wait
after the answer was read is in the stage from output to window.

The core records a run of three or more keys itself, as `key-unanswered`,
once nothing has come from the PTY for three seconds after the last one.
It has `core_to_pty_ms` of the first key, so the key is known to have reached
the PTY, and `reader_busy_ms` so far: as long as the wait where the reader is
stuck. The stage is `waiting-for-cli-output`, or `reader-away` where the
reader was away for more than half of the wait since the write or has had the
answer in hand for 100 ms. A key whose own write the PTY has not
taken in three seconds is recorded whatever the run, with the stage
`core-to-pty`. Keys queued behind another write that is stuck, such as a terminal's
reply or a focus report, get no record of the core's. A wait first seen after more than
60 seconds is not recorded: the PC slept meanwhile. Each run is recorded once. The core looks
on its activity tick, so up to five seconds late, and no key waits for it. An environment's core writes to its own log. These records
cannot tell a CLI that hangs from one with nothing to say to a key, such as
Backspace held in an empty prompt.

None of this is on a key's way to the PTY. The reader marks in one atomic
where it is, before and after each read, and reads the clock for it only
while a key waits. An echo faster than 100 ms goes to the window without the
field.

For This PC, both processes use the same host monotonic clock. For a guest,
the core reports durations measured inside the guest, including output
batching. The window subtracts those durations and its paint delay from the
total to estimate both directions of the link together. The guest and
desktop never subtract timestamps from one another. Only matching builds
attach the timing metadata. A peer can omit timing. Overlong or malformed
timing is discarded without dropping valid terminal bytes.

Slow inline commands, input locks, PTY and connection writes, queue waits,
files saved by the native writer, and the Docker relay spawn under the link
lock have their own activity labels. For settings, `file-lock` times opening
and acquiring the cross-process lock. `file-save` times the private
temporary file, write, flush and rename, including a directory flush on
Unix. The settings cache lock is acquired after the write. Settings core
calls run on workers. A slow save delays the caller's answer and can delay
another settings writer, including a chat operation that requires a write.
These timers report on completion. The window watchdog measures the event
loop, so a worker that never returns does not produce a settings timing.
The log also records connection loss and reattachment, replay and output
pressure, notices, and command deadlines.
Environment attachment begin, chunk and publish waits of 500 ms or more
are recorded by operation. Failed and canceled transfers give a fixed
reason. An environment status read of 12 seconds or more records one
`background-command` diagnostic per environment until a faster read
completes or polling stops for two minutes. Overlapping readers share
the same check. Stop, Remove, Update, Open in Terminal, Copy from another account, and
Library review and exchange retain their own background timings. These
records omit paths, filenames, and settings keys.

The core treats EOF at a request-frame boundary as a disconnected client.
A partial frame is a fault outside a known local close. A malformed native
response warns once and fails the pending callers before reattaching. On
Windows the reader waits up to 250 ms before reattaching after transport
closure, giving the session-end notice time to explain the closure.
The detached Windows core has a hidden
window just for session-end messages. It records confirmed Windows
shutdown before returning the message so the OS can proceed with teardown.
Failure to write the shutdown marker warns once.
An unannounced end still warns, including after a subsequent boot.

If the Docker Linux engine endpoint disappears near a guest relay closure,
an INFO record gives both observations. The host core's fleet monitor
records unavailability at INFO and emits one WARN after the grace period
if it still expects a guest to be running. When the same engine answers
again, the open attachment checks the pinned guest. A missing container
gets the same terminal warning as a replaced attachment. Exit codes 137
and 143 are consistent with Desktop stopping containers during the outage.
Docker-reported OOM, other abnormal exits, and an unconfirmed guest core
still warn. Guest protocol errors and unexplained closures still produce
fault records.

The window warns once per environment and distinct attachment failure
until it connects again, across successive Attach attempts. Terminal
failures warn immediately. Retried failures warn on the
first failed retry at least 15 seconds after that reason first appeared.
A failed hello can take the first warning to about 46 seconds from the
first attempt. A guest core that differs from the recorded environment in
its build alone, as after an update of Luna, is an INFO record instead.
Guest control also checks its 15-second grace on retry. With exponential
backoff the warning can first appear around 30 seconds. Maintenance and
the 60-second settling period quiet control admission contention. Malformed
control replies, invalid engine information, and unsupported engines still
warn. Engine outages clear the first-contact timer. A disconnected guest's account read
resumes when its link comes up.

The Windows log bridge omits GPUI's access-denied cursor lookup on an
inaccessible input desktop. "No monitor detected!", when a window's display
changes while it is on no monitor, is one warning until a change finds it one
again (vendor/PATCHES.md, patch 9). Failed drawing and device loss retain
their original detail.

A warning is for something a person or a developer should look into. A
refusal the person was shown (work holds an environment, a folder Luna
protects, a confirmation that no longer covers what runs;
`panels::refusal`) and a caller's own mistake in an MCP call are not
failures: they are written at INFO. The window knows a refusal by the whole
message its producer sends, so a failure that quotes one still warns. Its
bridge passes the INFO of Luna's own window code, and that of GPUI and the
crates under it stays out (`native.rs` `bridged`).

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

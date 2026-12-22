# ADR-0042: Carry environment chat attachments over the window link

- **Status:** Accepted
- **Date:** 2026-12-17

## Context

The desktop owns the clipboard and files dragged from its file manager.
A Docker chat's CLI can see files in its own container. Giving the guest
access to the desktop's clipboard or filesystem would let it read material
outside the person's paste or drop.

The separate guest UI links come from
[ADR-0040](0040-one-window-for-all-targets.md), and the storage location
follows the home layout in [ADR-0041](0041-short-environment-paths.md).

## Decision

The terminal pane captures its current chat, PTY generation and guest UI
binding before transfer. The window reads the selected bytes off the UI
thread and sends one acknowledged 64 KiB chunk at a time through the
existing Call lane. The guest owns the published copy under
`/home/agent/pasted/<short folder>/`. The core stages the batch privately and
tries short folder names derived from the transfer ticket. Publication moves
the complete batch to a free name without replacing an entry. The window
checks every returned path against the ticket and the expected file names
and sends the paste through the terminal's
ordered input path, stamped with its original PTY generation.
Focus changes leave the transfer bound to its original chat on the board.
Cancellation clears the window promptly and revokes the transfer ticket
on the original connection when it is still reachable.

Only the terminal's local paste action and file drop can start the transfer.
The guest can answer an outstanding Call. Neither the guest UI protocol
nor MCP provides a clipboard request or a desktop file reader.

The guest handshake requires the same release and fingerprint. An older
window and core used together publish under
`/home/agent/.luna/attachments/<chat id>/<transfer id>/`. Existing copies
there keep their paths and remain eligible for cleanup.

## Consequences

Each paste has at most 20 files, 32 MiB per file and 100 MiB total. One
guest worker handles storage through a bounded queue so filesystem work
does not delay the request reader. It scans the store when a complete
batch is ready to publish. After publication it evicts the oldest
completed batches above 1 GiB or 1,024 batches. Active transfers retain
private staging until publication, cancellation, relay loss or expiry and
can temporarily take the store over 1 GiB. The window can request removal
of a published batch before it sends the paste. A batch left behind after
the window or core exits is eligible for later eviction. Chat deletion
removes the chat's copies in either layout. Guest processes run under the
same UID and can read or change copies there. The core records the short
folder and its inode in the private `attachment-records` index. It checks
the home mount separately and publishes from the held upload handles.
Cancel, crash recovery, quota eviction, and deletion use the record and
held directories. Before removing a short batch, the core renames its private
record directory to mark it for resumable cleanup. When the public directory
is missing, that record survives for the next sweep. Unreadable entries count
at measured size, or zero when measurement fails, and leave later uploads
available. Startup sweeps incomplete uploads in both layouts.
At startup and about hourly, the core also deletes published copies in
either layout once they reach five days, even if the chat remains. Current
records provide the inode and publication time. For original legacy copies,
the private chat store and numbered filenames identify the files, and the
core uses the newest numbered file's modification time. Expiry leaves
unrelated files in legacy batch folders.

Startup moves short-path records from development builds out of the old
attachment store. Downgrading keeps the short-path files and their index.
An older core manages only its original attachment store, including when
it deletes a chat. A matching newer core resumes quota management when it
opens the environment again.
The receiving CLI decides whether a pasted path becomes an image attachment.

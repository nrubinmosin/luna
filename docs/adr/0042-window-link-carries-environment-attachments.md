# ADR-0042: Carry environment chat attachments over the window link

- **Status:** Accepted
- **Date:** 2026-12-17

## Context

The desktop owns the clipboard and files dragged from its file manager.
A Docker chat's CLI can see files in its own container. Giving the guest
access to the desktop's clipboard or filesystem would let it read material
outside the person's paste or drop.

## Decision

The terminal pane captures its current chat, PTY generation and guest UI
binding before transfer. The window reads the selected bytes off the UI
thread and sends one acknowledged 64 KiB chunk at a time through the
existing Call lane. The guest owns the copy under
`/home/agent/.luna/attachments/<chat id>/<transfer id>/`. The window checks
the complete reply against the paths it expects before it tells the same
connection to publish the batch and insert a terminal paste.

Only the terminal's local paste action and file drop can start the transfer.
The guest can answer an outstanding Call. Neither the guest UI protocol
nor MCP provides a clipboard request or a desktop file reader.

## Consequences

Each paste has at most 20 files, 32 MiB per file and 100 MiB total. The
guest keeps a 1 GiB store, deleting the oldest completed batches to make
room. Active transfers reserve space and retain private staging until
insertion, cancellation, relay loss or expiry. Chat deletion removes the
chat's attachment folder. Guest processes run under the same UID and can
read or change copies there. The receiving CLI decides whether a pasted
path becomes an image attachment.

# ADR-0041: Mount Docker environments at short guest paths

- **Status:** Accepted
- **Date:** 2026-12-17

## Context

The original environment ([ADR-0039](0039-docker-environments.md)) mounted its volume at its engine-visible path
to let Docker workloads bind its workspace. Layout 2 kept that guest
path for CLI history and to preserve the socket path during migration
([ADR-0040](0040-one-window-for-all-targets.md)).
The Docker proxy now rewrites both bind forms to Docker volume mounts
with a subpath. The engine sees the volume name and a relative path.

## Decision

Mount the `<name>-luna` data volume at `/home/agent`. Set HOME to
that path. Luna data lives in `.luna` and the editable Library in
`library`. Mount `<name>-projects` at `/home/agent/projects` as the
working directory. Use `<name>-luna` for the management container.
Append `-test` in the test flavor. The fixed core socket is 49 bytes,
under Linux's 107 usable bytes. Name validation uses the local volume
driver's 255-byte name component and the longest volume suffix.

The proxy permits projects bind rewrites and denies other paths in the
guest home, including its ancestors. Lifecycle operations verify the
engine-side source and each volume receipt before use. The initializer
mounts the volumes separately. The guest core checks both mount IDs and
the folder browser allows this one mount transition.

Require layout 3 in schema 6 and the signed env-v4 image or later.
List older receipts for explicit removal. A newly created environment
starts with fresh accounts and history. Update and Refresh reuse both
volumes and preserve the same guest paths.

## Consequences

Claude Code and Codex can start in a short, stable working directory.
Projects, sign-ins, and Luna data survive image and core replacement
in layout 3. People must back up older environments before removing them
and sign in again when they create a new environment. Explicit removal
keeps the existing Docker check-and-act limits.
[ADR-0042](0042-window-link-carries-environment-attachments.md) stores
chat attachment copies under `/home/agent/pasted` on this home volume.
That folder remains outside the projects mount.

# ADR-0038: Edit CLI account settings in Luna

- **Status:** Accepted
- **Date:** 2026-12-02

## Context

[ADR-0030](0030-scope-of-0-20.md) moved account settings editing to external
editors. Changing the settings for one account takes finding the right
folder and knowing which file its CLI reads. Claude Code reads
`settings.json` in `CLAUDE_CONFIG_DIR`; Codex reads `config.toml` in
`CODEX_HOME`.

## Decision

Restore an in-app editor for these two files, superseding that part of
ADR-0030. **Check** parses the text and locates errors by line and column.
**Format** applies two-space JSON layout without rewriting keys or literals
and standardizes TOML spacing with toml_edit while preserving comments.
TOML with dotted keys is refused because they may be reordered.
Recommendations remain retired.

**Save** uses the core's account-use hold and Luna's shared settings lock.
The revision covers the bytes, file identity, and access metadata. On conflict the window
offers **Reload** or **Overwrite**. Overwrite uses the reported disk
revision, so a further change conflicts again. A separate explicit force
flag is required to save text that does not parse. The native window's
commands in `native/panels.rs` use `account_settings/editor.rs` to hold
the selected account by folder identity. The core executes the save through
its open handle.

## Consequences

The window warns when a readable parent's settings would replace the
child's file. Codex sync preserves the child's trusted projects and hooks
and leaves an invalid child file in place. Claude Code sync can replace an
invalid child file. Claude Code's copy-on-select remains in `.claude.json`.

Files are replaced atomically. Programs outside Luna's settings lock can
still write between the final revision check and the replacement. The
backend lands first, with the editor controls to follow in the window.

[ADR-0049](0049-shared-hooks-run-only-what-the-person-approved.md) amends the
Save rule for the Library's hooks: what the person clicks there is written at
once, also while a CLI runs on the account.

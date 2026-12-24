### Fixed

- Luna approves a Codex project hook that sets `onFailure`,
  `includeWorkspaceRoots`, or `additionalContextLimit` on an MCP tool, so Codex
  no longer skips it. An account's list of hooks says whether Codex waits for
  your review of one.
- Luna approves a Codex project hook that calls an MCP tool with a whole number
  in its `input`. Codex used to skip it.
- When something in a hooks file keeps Codex from loading it, Luna names the
  field that has a wrong value or is there twice.

### Security

- Luna no longer approves a Codex project hook that has a field Luna does not
  know. The helper's result names the field, and you can review the hook in
  Codex. The account's list says that such a hook needs a review.

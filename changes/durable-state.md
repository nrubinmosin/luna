### Fixed

- A power cut no longer leaves Luna's settings, helpers, window preferences or
  library record as a file of zeros. An environment could lose its library
  record this way, and library changes then stopped reaching its accounts.
- Luna keeps a second copy of the library record and goes on from it when the
  first is damaged.
- Backups of edits the library writes over, and unsaved drafts in the
  editors, survive a power cut too.

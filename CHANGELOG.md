# Changelog

## 0.3.0 — 2026-11-28

Mantra now connects to hosted and tunnelled PostgreSQL over TLS, is approachable on first launch
without knowing vim, and turns result sets and the schema diagram into tools you can work with.

### Added

- TLS connections with libpq `sslmode` semantics (`prefer` by default, `require`, `verify-ca`,
  `verify-full`), `sslrootcert`, client certificates, and `sslnegotiation=direct` for
  TLS-terminating proxies such as Tailscale services.
- libpq key=value connection strings, `DATABASE_URL` / `PG*` environment variables, and
  `~/.pgpass`; a 10-second connect timeout and TCP keepalives.
- Connection failures explain the cause and the next step; dropped connections are detected and
  `Space c` reconnects; `Ctrl-C` cancels a running query (twice quits).
- First-run choice between standard and vim editing, a command palette, a connection picker with
  saved connections (without passwords), and a masked password prompt.
- Table previews on `Enter`/click, result sorting, filtering, a full-value cell viewer, and
  CSV/TSV/JSON/Markdown export.
- `--read-only` sessions and a rebuilt schema diagram (schema groups, column-level routes,
  focus mode, light/dark themes, Mermaid export).

### Fixed

- `DROP`, `TRUNCATE`, `ALTER … DROP`, and `UPDATE`/`DELETE` without `WHERE` — including after
  comments or inside `WITH` — now require confirmation; previously only a leading `DELETE` did.
- Log output no longer draws over the terminal UI; it is written to `mantra.log`.
- Each schema diagram open no longer starts another local server.

### Usage and compatibility

- Enter or a click on an Explorer table now previews its rows; press `s` for its structure.
- `Ctrl-C` cancels a running query instead of quitting immediately; press it twice to quit.
- The first launch asks for an editing style; existing vim users can pick Vim and keep every
  binding.
- Supported package channels: Homebrew, signed APT, and the curl installer. AUR publication
  remains deferred.

## 0.2.0 — 2026-09-09

Mantra's next early-development release brings the recent editor, results, and schema
improvements to packaged installations.

### Added

- Interactive browser ER diagrams with `Space d v`: automatic parent-to-child layout,
  crow's-foot relationships, search, schema filters, and table inspection.
- Whole-buffer atomic transactions with `Space R` or `Ctrl-Shift-Enter`, automatic rollback
  on failure, and schema refresh after success.
- Table finder (`Space f t`), Explorer toggle (`Space e`), and query-buffer navigation.
- Per-buffer undo/redo and character-wise visual selection with yank/delete.
- Primary-key-scoped UPDATE and DELETE templates for result cells/rows, with delete confirmation.
- Table schema copying for humans or AI (`yy` / `ya` in the inspector) and error copying (`y`).
- PostgreSQL affected-row feedback for writes, including zero-match writes and RETURNING grids.

### Fixed

- Comment and multiline-literal rendering now preserves source text and cursor alignment,
  including typing and Backspace after comments.
- Inspector preview (`p`) and section switching (`[` / `]`) work from the active inspector.
- Completion distinguishes table positions from column positions, respects aliases, and is
  suppressed inside comments and string literals.
- Leader commands work across panels; Ctrl-h/j/k/l changes focus from all editor modes.
  Switching focus clears pending key sequences and exits INSERT/VISUAL mode.
- Dialogs capture execution shortcuts, and inspector actions cannot edit stale result rows.
- PostgreSQL numeric values render correctly.

### Usage and compatibility

- For atomic whole-buffer execution, omit manual BEGIN/COMMIT/ROLLBACK commands; Mantra manages
  the transaction. `Space r` / `Ctrl-Enter` still executes the statement under the cursor.
- The ER viewer runs locally while Mantra is open. Its frontend is embedded; Node.js is not
  required for installation.
- PostgreSQL remains the supported database. This is an early-development release, not 1.0.
- Supported package channels: Homebrew, signed APT, and the curl installer. AUR publication
  remains deferred.

### Verification

- Rust formatting, strict Clippy, unit and terminal-render regression tests.
- PostgreSQL integration coverage for write counts, CTE writes, RETURNING, and failure handling.
- Embedded frontend build checked against committed assets in CI.

## 0.1.1 — 2026-08-21

- Debian packages for amd64 and arm64, installation validation, and release checksums.

## 0.1.0 — 2026-08-21

- Initial Mantra release.

# Changelog

## 0.4.4 — 2026-12-24

### Changed

- Pasting a complete statement onto an empty line formats it; any other multi-line paste loses
  trailing spaces, surrounding blank lines and shared indentation. `u` undoes the paste.
- Formatting (paste and `Space f`) puts `ON CONFLICT`, `DO UPDATE SET` (one assignment per line),
  `ORDER BY`, `LIMIT`, `OFFSET` and `RETURNING` on their own lines and leaves no trailing spaces.
- Mantra looks for a newer release every 12 hours instead of once a day.

### Added

- The confirmation for an UPDATE or DELETE says how many rows it will change: an exact count for
  single-table statements (a read-only `count(*)`, stopped after 2 seconds), otherwise the
  planner's estimate. It warns in red when no rows match or when the statement would fail, for
  example on a misspelled table, before anything runs.
- Errors about a missing table or column suggest the name you probably meant
  (`Did you mean display_name?`), from the tables in the statement.
- `a` in the query-plan window adds the suggested fixes below the query in the editor.

### Fixed

- Numeric result columns are right-aligned so digits line up.
- Errors from a confirmed UPDATE/DELETE name the line in the editor, not line 1 of the statement.
- Query-plan shares no longer exceed 100% under a LIMIT.
- Autocomplete no longer pops up after `AS`, where you are naming a column, and no longer offers
  functions that only contain the typed word mid-name (`total` → `pg_total_relation_size()`)
  unless asked with Ctrl-Space, so Enter at the end of a line makes a new line.
- Running with the cursor on the blank line after a statement runs that statement instead of
  reporting that there is none.
- Running a query keeps the editor focused, so the next edit does not land in the results as
  commands; `Ctrl-J` or `3` moves to the results. Table previews still open the results.
- Results can be paged: `G`/`End` last row, `gg`/`Home` first, `Ctrl-D`/`Ctrl-U` half a page,
  `PageDown`/`PageUp` and `Ctrl-F`/`Ctrl-B` a page.
- Results use the whole width: the next column is shown cut short instead of leaving the rest
  of the row empty.
- Index advice in the query plan puts columns compared with `=` before range comparisons, the
  order an index can actually use.
- macOS line keys work while typing: Cmd-Left/Right (sent as Ctrl-A/E) go to the start/end of
  the line, Cmd-Backspace (Ctrl-U) deletes to the start, Option-Left/Right move by word.
- `a` at the end of a line no longer jumps to the start of the next line.
- Update notices never appeared on networks that had used up GitHub's API limit (60 requests
  an hour per address); the check now reads the release page, which has no such limit.

## 0.4.3 — 2026-12-21

Installing or upgrading with Homebrew on a Mac no longer compiles Mantra, so it no longer downloads
Rust and LLVM (over 400 MB).

### Changed

- Each release now includes ready-built macOS programs for Apple Silicon and Intel, with SHA-256
  checksums, and the Homebrew formula installs those. Homebrew on Linux, and `--HEAD` installs,
  still build from source.
- The program is about 30% smaller (roughly 11 MB instead of 16 MB on Apple Silicon).

### Fixed

- `mantra update` refreshes Homebrew before upgrading, so it no longer misses a release that
  Homebrew has not heard about yet.

## 0.4.2 — 2026-12-21

### Added

- Update notices: once a day Mantra checks GitHub for a newer release in the background and,
  when there is one, shows `↑ Mantra X is available · run mantra update` in the header.
- `mantra update` upgrades Mantra with the tool that installed it: `brew upgrade mantra`,
  apt (with `sudo`), or `cargo install`.

### Usage and compatibility

- The check is one HTTPS request to the GitHub API a day, made with `curl`; set
  `MANTRA_NO_UPDATE_CHECK=1` to turn it off.

## 0.4.1 — 2026-12-21

Mantra now copes with databases behind a bastion or SSM tunnel: it reconnects by itself when the
connection drops, notices a tunnel that died quietly, and reopens a known connection instantly.

### Added

- Automatic reconnection. When the connection drops (an idle SSH/SSM tunnel, a network blip, a
  server restart), Mantra reconnects by itself, retrying after 1, 2, 5, 10, 20 and then every
  30 seconds; the header shows the countdown and `Space c` retries at once. A query that was
  running is never re-run; Mantra says to run it again. Reconnecting stops if the password is
  rejected or you pick another connection.
- Reopening a database you have used before is instant: the explorer, autocomplete and your
  query tabs come from the last session while the connection comes up in the background
  (useful through a bastion or SSM tunnel), then refresh. Connecting also loads the schema in
  one round trip instead of several, about 20% faster over a slow link.
- A heartbeat checks an idle connection every 30 seconds, so a tunnel that dies quietly is
  noticed within about 40 seconds instead of on your next query. TCP keepalives and a 20-second
  limit on each connection attempt keep a dead tunnel from hanging Mantra.

### Usage and compatibility

- Mantra checks an idle connection with `SELECT 1` every 30 seconds.
- The last schema of each connection is cached in Mantra's settings (connection strings are
  stored without passwords).

## 0.4.0 — 2026-12-14

Mantra now explains slow queries and an unhealthy database in plain language, edits SQL like a
real editor (vim operators, formatting, smart completion), and comes in ten color themes.

### Added

- `F5` / `F6` / `F7` run the statement, run the buffer as a transaction, and show its query plan —
  in every terminal, including macOS Terminal.app where `Ctrl-Enter` cannot be sent.
- psql-style backslash commands: `\dt`, `\dv`, `\di`, `\ds`, `\df`, `\dn`, `\du`, `\l`,
  `\conninfo`, `\d NAME`, and `\q`.
- Row record view (`r`), copy column (`yc`) and all visible rows (`ya`), a pinned first column
  with `◀ ▶` scroll hints, and full-width single-column results such as query plans.
- Errors show the failing line and column with a caret.
- Query plans explained in plain language (`F7` / `Space x`), with findings and suggested fixes:
  unindexed filters and join columns, large sorts, nested loops; `Space X` runs EXPLAIN ANALYZE
  for read-only statements and flags stale statistics.
- Database health check (`\health`, `Space d h`): missing foreign-key indexes, sequential-scan
  heavy tables, bloat, missing primary keys, long-running or idle-in-transaction sessions,
  duplicate and unused indexes, and missing statistics.
- The plan report opens in a window with metric cards, cost bars per step, and fixes to copy
  (`f`); in the result grid a plan is marked as a text report, and every copy key copies it whole.
- Autocomplete knows ~110 PostgreSQL functions (date/time, aggregates, window, text, JSON, array,
  admin) with a description of each, your own database functions with their signatures, more
  keywords (including trigger and PL/pgSQL syntax), and templates for trigger functions,
  triggers, `updated_at` triggers, upserts, and set-returning functions. Columns of the tables in
  the statement rank first; the cursor lands inside a function's parentheses.
- Themes: `Space t` (or "Theme…" in `Ctrl-P`) lists Mantra (your terminal's colors), Tokyo
  Night, Tokyo Night Storm, Catppuccin Mocha and Latte, Gruvbox Dark, Nord, Dracula, Rosé Pine,
  and One Dark. Moving through the list previews each one live; Enter keeps it (saved across
  restarts), Esc goes back.
- Editor: long lines scroll sideways instead of hiding the cursor; emoji and wide characters
  keep the cursor in place; brackets and quotes close themselves (and are typed over);
  Enter keeps the indentation; `Ctrl-/` or `gcc` toggles comments; `Alt-Backspace` (and
  `Ctrl-W` in vim INSERT) deletes a word; undo goes a word at a time; up/down keep their column;
  pasted Windows line endings and tabs are cleaned up; the matching bracket is highlighted; and
  a gutter marker shows which statement `Space r` will run.
- The plan window never suggests an index that already exists: when a filter or join column
  is indexed but PostgreSQL still reads the whole table, it says why instead.
- Every `UPDATE` now asks before it runs, like `DELETE` (it used to ask only without a
  `WHERE`). The confirmation is redesigned: a red DESTRUCTIVE badge for anything that removes
  data (`DELETE`, `DROP`, `TRUNCATE`) and a yellow WRITES DATA badge for `UPDATE`, the
  database it will run on, each reason as a bullet, the SQL highlighted, and Cancel / Run
  buttons.
- Vim: `d`, `c` and `y` work with `w`, `e`, `b`, `iw`, `aw`, `$`, `0`, `G` and `gg`; `dd`,
  `cc`, `yy`, `D`, `C` and `Y`; `p` and `P` paste what was yanked or deleted (whole lines go
  below or above). `Space F` (or "Format statement" in `Ctrl-P`) formats the statement under
  the cursor; statements with comments are left alone, and the result is checked to mean the
  same SQL.
- Highlighting: column names such as `name` or `status` are no longer drawn as keywords;
  functions and types have their own colors; an unclosed quote or comment no longer turns off
  highlighting for the whole buffer.
- `Ctrl-Shift-P` opens the command palette from anywhere, INSERT mode included. In vim mode plain
  `Ctrl-P` keeps its vim meaning (up), and `Space f g` also opens the palette; in standard
  editing `Ctrl-P` opens it as before. The editing-style command is found by searching "vim" or
  "standard".
- Redesigned finders: ranked fuzzy matches with highlighted characters, right-aligned details
  (run time and age for history), SQL preview, centered empty states, and `Ctrl-U` to clear.
- OSC 52 clipboard over SSH and as a fallback when no clipboard tool is installed.
- A red header with `WRITES ALLOWED` for writable remote connections; the status bar names the
  editing style (`VIM` / `STANDARD`).
- Running the whole buffer (`Space R` / `F6`) shows the last statement's rows and says how many
  statements ran, instead of a placeholder "committed atomically" table; read-only buffers say
  `Ran N statements` rather than claiming a commit.
- `Ctrl-W` closes the tab in vim NORMAL mode too; tabs without unsaved changes close without a
  confirmation.

### Changed

- Saved queries, history, and reopened tabs are scoped to the database only, no longer to the
  directory Mantra was started in. Query files live in Mantra's data folder under
  `queries/<database>/`; queries from earlier `.pgide/queries/` folders are adopted on start.
- Mantra's data folder and database are renamed from `pgide` to `mantra`; existing data moves on
  the first start.

### Fixed

- A text value `'NULL'` was treated as SQL NULL: generated `UPDATE`/`DELETE` SQL used `= NULL`,
  and exports wrote it as empty or `null`.
- A large `SELECT` loaded every row into memory and re-measured all rows on every frame; results
  now keep the first 10,000 rows and report the total.

### Usage and compatibility

- In vim mode plain `Ctrl-P` is vim's "up" again; open the command palette with `Ctrl-Shift-P`,
  `Space f g`, `Space Space`, or `:`. Standard editing keeps `Ctrl-P`.
- In the vim editor, `p` and `P` now paste; `p` still previews the inspected table elsewhere.
- Every `UPDATE` asks for confirmation, not only one without `WHERE`.
- The chosen theme is saved in Mantra's settings; the default, Mantra, keeps your terminal's
  own colors.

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

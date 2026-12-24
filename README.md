# Mantra

Mantra is a keyboard-first PostgreSQL terminal IDE: navigate a database like a file tree, write SQL
like code, and inspect results without leaving the terminal.

The name is intentionally broader than a driver or a single screen. The product goal is a calm,
repeatable PostgreSQL workflow that stays close to the keyboard while remaining usable with a
mouse.

![Mantra demo: picking a theme, writing SQL with completion, running it, reading the query plan, a database health check, and a destructive DELETE stopped for confirmation](docs/demo.gif)

## Why this exists

I wanted a PostgreSQL workspace that matched the way I already work in a terminal: an explorer on
the left, a real editor in the middle, and a result surface that can be searched, copied, and
eventually edited in place. I tried established terminal clients such as [pgcli](https://github.com/dbcli/pgcli)
and [tsql](https://github.com/fcoury/tsql). They are useful references, but my workflow needed the
database tree, saved SQL buffers, schema-aware completion, query history, and result navigation to
live together in one focused workspace.

Mantra is being built for that use case first. It is not trying to be every database tool; it is
trying to make PostgreSQL work from a terminal feel deliberate and dependable.

## Installation

Mantra is in active early development. See [the changelog](CHANGELOG.md) for release notes.
Install the latest release with Homebrew:

```sh
brew install Nabwinsaud/tap/mantra
```

On macOS this installs a ready-built program; on Linux the formula builds from source. Debian and Ubuntu users can instead use the signed APT
repository, and a checksum-verifying installer is available for macOS, Debian, and Ubuntu:

```sh
curl -fsSL https://raw.githubusercontent.com/Nabwinsaud/mantra-packages/main/install.sh | sh
```

See [Mantra Packages](https://github.com/Nabwinsaud/mantra-packages) for signed APT setup,
repository keys, supported architectures, and packaging details.

### Active development build

The normal Homebrew command installs the latest tagged release. To test unreleased changes from
the current `main` branch, install the formula's HEAD version instead:

```sh
brew install --HEAD nabwinsaud/tap/mantra
```

If the stable release is already installed, switch it to the development build with:

```sh
brew uninstall nabwinsaud/tap/mantra
brew install --HEAD nabwinsaud/tap/mantra
```

Check which Homebrew build is installed:

```sh
command -v mantra
brew list --versions mantra
brew info nabwinsaud/tap/mantra
```

After later changes are pushed to `main`, update an existing HEAD installation with:

```sh
brew upgrade --fetch-HEAD nabwinsaud/tap/mantra
```

HEAD builds are for active testing and may be less stable than tagged releases. Until the next
version bump, `mantra --version` can still display the previous release number; `brew info` is the
reliable way to confirm that Homebrew installed HEAD. To return to the stable channel:

```sh
brew uninstall nabwinsaud/tap/mantra
brew install nabwinsaud/tap/mantra
```

## Run

To run from a source checkout:

```sh
cargo run
cargo run -- 'postgres://user:password@localhost/database'
```

The connection URL is used only in memory and is never displayed or logged.

## Connecting

Mantra accepts a URL or libpq-style `key=value` pairs:

```sh
mantra 'postgres://me@db.example.com:5432/app?sslmode=verify-full'
mantra 'host=db.tailnet.ts.net dbname=app user=me sslmode=require'
```

With no argument it uses `DATABASE_URL`, or the standard `PGHOST`, `PGPORT`, `PGUSER`,
`PGPASSWORD`, `PGDATABASE`, `PGSSLMODE`, `PGSSLROOTCERT`, `PGSSLCERT`, and `PGSSLKEY` variables.
When the connection string has no password, Mantra looks it up in `~/.pgpass` (or `PGPASSFILE`),
so passwords never need to appear in shell history.

TLS follows libpq's `sslmode` semantics:

| `sslmode` | Encrypted | Certificate checked |
| --- | --- | --- |
| `disable` | no | — |
| `prefer` (default) | when the server supports it | no |
| `require` | yes | no |
| `verify-ca` | yes | chain only |
| `verify-full` | yes | chain and host name |

`verify-ca` and `verify-full` trust the system certificate store, `~/.postgresql/root.crt`, or the
file given by `sslrootcert`. Client certificates use `sslcert` and `sslkey`. For proxies that
terminate TLS before PostgreSQL (for example a Tailscale TLS-terminated TCP service), add
`sslnegotiation=direct` (PostgreSQL 17+ protocol).

Connections time out after 10 seconds unless `connect_timeout` is set. If a connection drops
(server restart, VPN or tunnel interruption), the header turns red; press `Space c` to reconnect.
`Ctrl-C` cancels a running query; pressing it twice quits. Logs are written to
`mantra.log` in the platform state directory (`MANTRA_LOG=debug` for more detail).

## First run

The first time Mantra starts it asks how the SQL editor should work:

- **Standard** — the editor is always ready for typing, with familiar shortcuts: `Ctrl-Enter`
  run, `Ctrl-S` save, `Ctrl-Z` / `Ctrl-Y` undo and redo, `Ctrl-N` / `Ctrl-W` new and close tab,
  `Ctrl-O` saved queries, `Ctrl-R` history, `Ctrl-T` find table, and `Ctrl-P` for commands.
- **Vim** — NORMAL, INSERT, and VISUAL modes with Space as the leader key (the keymap below).

Switch at any time from the command palette. Without a connection argument, Mantra then opens the
connection picker: paste a URL, or pick one of your saved connections. Saved connections never
store passwords; Mantra asks for a password when the server needs one (or reads `~/.pgpass`).

## Everyday use

- **Command palette** (`Ctrl-P` in the standard editor, `:` in vim NORMAL mode and in the other
  panels, or `Space Space`): search every action and see its shortcut.
- **Explorer**: `Enter` or a click on a table shows its first 100 rows in a reusable preview tab;
  `s` opens its structure (columns, keys, constraints, indexes, storage).
- **Running**: `F5` runs the statement under the cursor, `F6` the whole buffer in one
  transaction, and `F7` shows its query plan (plain `EXPLAIN`, which never executes the
  statement). Function keys work in every terminal; `Ctrl-Enter` needs one that speaks the kitty
  keyboard protocol (Kitty, WezTerm, Ghostty, recent iTerm2 with it enabled), so macOS
  Terminal.app users should use `F5` — Mantra says so at startup when it detects this.
- **Query plans in plain language**: `F7` / `Space x` explains the statement under the cursor —
  each step with what it does and its share of the cost — then lists findings with the SQL to fix
  them: filters no index serves (`CREATE INDEX CONCURRENTLY …`), large tables read in full for a
  join, big or spilled sorts, and nested loops over many rows. `Space X` runs EXPLAIN ANALYZE for
  read-only statements and also flags row estimates that are far off (`ANALYZE …`).
- **Autocomplete that knows PostgreSQL**: columns of the tables in your statement first, then
  built-in functions (`now()`, `date_trunc()`, `coalesce()`, `jsonb_build_object()`…) and your
  own database functions, each with a short description; type `trig` or `upsert` for templates.
- **Database health check**: `\health` or `Space d h` lists foreign keys without an index, large
  tables read mostly by full scans, dead-row bloat, tables without a primary key, long-running and
  idle-in-transaction sessions, duplicate and unused indexes, and tables without statistics — most
  severe first, each with a fix. Press `r` on a row to read it whole, `y` to copy the fix.
- **psql habits**: `\dt`, `\dv`, `\di`, `\ds`, `\df`, `\dn`, `\du`, `\l`, `\conninfo`
  (each with an optional `pattern*`), `\d NAME` for a table's structure, `\health`, and `\q` to
  quit.
- **Results**: `j`/`k` move a row, `Ctrl-D`/`Ctrl-U` half a page, `PageDown`/`PageUp` a page,
  `G`/`End` and `gg`/`Home` the last and first row. `Enter` shows the full cell (JSON pretty-printed), `r` shows the whole row as a
  record, `s` sorts by the selected column, `/` filters rows, `x` exports as CSV, TSV, JSON, or
  Markdown to the clipboard or a file. `y` / `yy` / `yc` / `ya` copy the cell, row, column, or
  every visible row. The first column stays pinned while scrolling right. SQL NULL shows as
  `<null>`, so it never looks like the text `'NULL'`. A result keeps its first 10,000 rows and
  reports the full count; add `LIMIT`/`OFFSET` to page further.
- **Errors** point at the failing line and column with a caret under the SQL.
- **Finders** (`Space f f/h/t`, the command palette, connections) rank fuzzy matches, highlight
  the matched characters, and `Ctrl-U` clears the search.
- **Copying over SSH or in tmux** uses the terminal's OSC 52 clipboard when local tools can't reach
  your machine.
- **Stays current**: the header tells you when a new release is out; `mantra update` upgrades
  with Homebrew, apt, or cargo, whichever installed it (`MANTRA_NO_UPDATE_CHECK=1` turns the
  check off).
- **Reconnects by itself** after a dropped connection or a quietly dead SSH/SSM tunnel, with
  a countdown in the header; `Space c` retries at once. Interrupted queries are never re-run.
- **Safety**: `DROP`, `TRUNCATE`, `ALTER … DROP` and `DELETE` ask for confirmation first in red;
  every `UPDATE` asks in yellow. Start with `--read-only` (or toggle it from the palette) to have PostgreSQL
  reject every write in the session; the header shows `READ-ONLY`, and `REMOTE` for non-local
  servers. A remote server with writes allowed turns the header red with `WRITES ALLOWED`.
- **Themes**: `Space t` (or `Ctrl-P` → "Theme…") previews Tokyo Night, Catppuccin, Gruvbox,
  Nord, Dracula, Rosé Pine, One Dark and more live as you move; Enter keeps one, Esc reverts.
  The default, Mantra, uses your terminal's own colors.
- **Editing style**: the status bar says `VIM …` or `STANDARD …`. The choice is saved per
  machine, so a new machine asks again; switch any time: `Ctrl-P` (in vim: `Ctrl-Shift-P`, `Space f g` or `:`), type
  `vim` or `standard`, Enter.

## Vim keymap

- `i`: enter insert mode
- `Esc`: return to normal mode
- `<leader>r` (Space, then `r`): execute the statement under the cursor
- `Space`: open a LazyVim-style which-key panel for available leader commands
- `?` or `F1`: open the in-app cheat sheet
- `Tab` / `Shift-Tab`: cycle Explorer, SQL, and Results
- `Ctrl-h/j/k/l`: focus left/down/up/right panel
- `1` / `2` / `3`: jump to Explorer / SQL / Results
- `Enter`: expand or collapse the focused Explorer node
- Mouse click: focus panels and toggle Explorer nodes
- `h/j/k/l`: navigate result cells when Results is active
- `y` / `yy` in Results: copy the selected cell / selected row as TSV
- `y` in Results when a query fails: copy the complete PostgreSQL error
- `e` in Results: open a primary-key-scoped `UPDATE` template for the selected cell
- `dd` in Results: confirm, then open a primary-key-scoped `DELETE` in a new SQL tab
- `yy` in Table Inspector: copy the complete table schema as shareable Markdown
- `ya` in Table Inspector: copy the schema with an AI prompt requesting 20 sample rows
- `Tab` in INSERT mode: accept the highlighted SQL completion
- `Ctrl-Space` in INSERT mode: show context-aware columns or relations
- `Ctrl-n` / `Ctrl-p`: select the next / previous completion
- `Enter` in INSERT mode: accept completion, or insert a newline when none is shown
- `Ctrl-Enter` or `<leader>r`: run the statement under the cursor (you stay in the editor; `Ctrl-J` or `3` moves to Results)
- `Ctrl-Shift-Enter` or `<leader>R`: run the complete buffer in one atomic transaction
- `Ctrl-s`: save the current query; the first save asks for a name
- `Ctrl-n` in the NORMAL SQL editor, or `<leader>n`: open a new empty query tab
- `<leader>bd` or `Ctrl-W`: close the current tab without deleting its saved query (asks first only
  when it has unsaved changes)
- `<leader>ff`: fuzzy-find saved queries for the current project and database
- `<leader>fh`: fuzzy-find automatically recorded query history
- `<leader>ft`: fuzzy-find a table and open its inspector
- `<leader>dv`: open the interactive database schema diagram in your browser
- `<leader>e`: toggle the Explorer sidebar
- `<leader>c`: reconnect using the last connection string
- `Ctrl-C`: cancel the running query; press twice to quit
- `<leader>fs`: save the current SQL as a new query instead of updating the opened one
- `gt` / `gT`: move to the next / previous SQL buffer tab
- `<leader>bn` / `<leader>bp`: move to the next / previous SQL buffer tab
- `o`: open a new line below and enter INSERT mode
- `u` / `Ctrl-r` in the NORMAL SQL editor: undo / redo changes in the current buffer
- `v` in the NORMAL SQL editor: enter VISUAL mode; move to select, then `y` copy or `d` delete
- `dd`: delete the current line
- `a` / `A`: append after cursor / at line end
- `I`: insert at the first non-blank character
- `o` / `O`: open a line below / above
- `x`: delete the character under the cursor
- `0` / `^` / `$`: line start / first non-blank / line end
- `w` / `b` / `e`: next word / previous word / word end
- `gg` / `G`: first line / last line

Execution is cursor-aware: in a buffer containing several semicolon-separated statements,
`Ctrl-Enter` and `<leader>r` execute only the statement containing the cursor. Semicolons inside SQL
strings and comments are handled by the PostgreSQL tokenizer.

To run a migration or seed script atomically, write normal semicolon-separated SQL without manual
transaction commands:

```sql
CREATE TABLE projects (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name text NOT NULL
);

INSERT INTO projects (name)
VALUES ('Mantra'), ('Atlas');
```

Press `Ctrl-Shift-Enter`, `F6`, or `<leader>R`. Mantra starts the transaction, executes the
complete buffer, commits only when every statement succeeds, and rolls back everything on the
first error. The last statement's rows (or its row count) are shown, and the status line says
`Transaction committed · 3 statements`, or `Ran 2 statements` when the buffer only reads.
Do not add `BEGIN`, `COMMIT`, or `ROLLBACK`; transaction scripts reject those commands to prevent an
accidental early commit. Successful scripts refresh the Explorer and completion metadata, so newly
created tables are available immediately.

The SQL editor uses PostgreSQL-aware tokenization for syntax colors. Completion is scoped to the
relations referenced by the current statement—even when its `FROM` clause is after the cursor—so
`SELECT ... FROM tool_calls` never suggests columns from `messages`. Press `Ctrl-Space` to open
completion explicitly. SQL aliases are scoped to their source table, so
`FROM user_roles ur ... ur.` completes as `ur."userId"`. Mixed-case PostgreSQL identifiers are
quoted automatically to prevent case folding.

In table-name positions (`FROM`, `JOIN`, `UPDATE`, `INTO`), completion suggests relations only:
`FROM public.` offers tables in `public`, while `SELECT u. FROM users u` offers columns of `users`.
Suggestions are suppressed inside comments and string literals.

Leader commands work from every panel in NORMAL mode. `Ctrl-h/j/k/l` switches focus from any
panel, including the INSERT editor. Leaving the editor returns to NORMAL mode; `Tab` accepts
completion only in the INSERT editor, and otherwise switches panels. `Shift-Tab` switches panels
backward. Help and dialogs capture keys so query execution shortcuts do not run SQL behind them.

Writes show PostgreSQL's affected-row count, such as `1 row updated`, `3 rows inserted`, or
`0 rows deleted`. `RETURNING` keeps its result grid with the count in the status line. Statements
without a result set show a completion message; an empty SELECT shows `Query returned 0 rows`.

The editor includes a line-number gutter, current-line highlighting, cursor-following vertical
scrolling, mode-colored statusline, and contextual which-key panels for leader and multi-key
commands.

## Saved queries and history

Press `Ctrl-s` to name and save the current SQL buffer. Later `Ctrl-s` updates the same saved
query. Saved queries, history, and reopened tabs belong to the connected database, wherever Mantra
was started, and a different database never shows them. Each query is a plain `.sql` file in
Mantra's data folder — `~/Library/Application Support/mantra/queries/<database>/` on macOS,
`~/.local/share/mantra/queries/<database>/` on Linux — next to the SQLite index of names and
history. Queries saved by earlier versions under a project's `.pgide/queries/` are adopted on the
next start (the old files are left in place), and data from the earlier `pgide` folder moves to
`mantra` automatically.

- `<leader>ff` (Space, `f`, `f`): open saved queries
- `<leader>fh` (Space, `f`, `h`): open query history
- `<leader>fs` (Space, `f`, `s`): save as a new query
- Type to fuzzy-filter, use `Ctrl-n` / `Ctrl-p` or arrow keys to select, then press `Enter`
- Press `Esc` to close either finder

Every query sent to PostgreSQL is recorded with its success state, execution time, database, and
timestamp. Connection strings and credentials are never stored in query history.

Saved queries open as file-backed editor tabs. Opening the same saved query again focuses its
existing tab, and `Ctrl-s` updates that file without asking for its name again. A `●` beside a tab
means its buffer has changes that have not been saved. Open saved tabs and the active tab are
restored the next time the same project and database are opened; click a tab or use `gt` / `gT` to
switch between them. If an older workspace has saved queries but no tab session yet, Mantra opens
the most recently saved query automatically.

`<leader>bd` (Space, `b`, `d`) closes only the editor tab. Mantra always asks first, including for
unnamed scratch buffers. Press `y` or click **Close tab** to confirm; press `n`, `Esc`, or click
**Cancel** to keep it open. Saved-query records and `.sql` files are never deleted by this action.

The Results panel supports selected-cell navigation with `h/j/k/l`, horizontal column paging,
vertical row scrolling, row numbers, NULL styling, and native rendering for UUID, date/time,
JSON/JSONB, boolean, numeric, text, enum, and bytea values.

## Table inspector

Focus the Explorer, select a table, and press `s` (or use `Space f t`) to lazily load its
PostgreSQL metadata. The inspector shows columns, native types, nullability, defaults, comments,
keys, constraints, index definitions, estimated rows, and storage sizes without loading every
table at startup.

- `h/l` or `[/]`: switch inspector sections
- `p`: preview the first 100 rows with a safely quoted generated query
- `Esc`: close the inspector and return to the Explorer
- `q` in normal mode, or `Ctrl-C` twice: quit

## Schema diagram

Press `<leader>dv` (Space, `d`, `v`) to open an interactive ER diagram of the connected database
in your browser.

- Tables are grouped by schema, laid out from referenced tables to referencing tables, and
  relationships end on the exact column rows with crow's-foot cardinality.
- Switch detail with `1` (all columns), `2` (key columns only), or `3` (table names only);
  large schemas open in key-column mode.
- Click a table for its columns, defaults, comments, and both directions of relationships; click
  a relationship to jump to the related table. `r` (**Related only**) re-arranges just the
  selected table and its neighbours.
- Search tables, columns, and types with `/`; hide schemas from the sidebar.
- Export a Mermaid ER diagram (renders on GitHub, GitLab, and Notion) or the raw JSON.
- Light and dark themes follow your system; `t` toggles. **Reload** picks up schema changes after
  pressing `<leader>dv` again.

The viewer binds to a random localhost port behind an unguessable URL that lives as long as the
Mantra process. Database credentials are never placed in the URL or sent to an external service.
The frontend is embedded in the Mantra binary, so packaged installations do not require Node.js.
Over SSH (or with `MANTRA_NO_BROWSER=1`) Mantra copies the URL instead of opening a browser.

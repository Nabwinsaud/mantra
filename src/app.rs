use std::{
    collections::HashSet,
    io::Write,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use crate::{
    action::{Action, Motion, Operator},
    database::{
        CancelHandle, DatabaseCatalog, DatabaseEvent, DatabaseService, QueryResult, ServerInfo,
        TableDetails,
    },
    results::{self, ExportFormat, ExportTarget, SortDirection},
    sql::completion,
    storage::{HistoryEntry, SavedConnection, SavedQuery, Storage},
};
use nucleo_matcher::{
    Config, Matcher,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Insert,
    Visual,
}

impl Mode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Insert => "INSERT",
            Self::Visual => "VISUAL",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Disconnected,
    Connecting,
    Connected,
}

/// Automatic reconnection after a dropped connection (idle tunnel, network blip, restart).
#[derive(Debug, Clone, Copy)]
pub struct Reconnect {
    pub attempt: u32,
    /// When the next attempt starts.
    pub at: Instant,
    pub since: Instant,
    /// A query was running when the connection dropped; it did not finish.
    pub interrupted: bool,
}

/// Wait before attempt `n`: quick at first, then every 30 seconds.
/// What Mantra knew about a database last time, shown at once on the next launch while the
/// real connection (often through a slow tunnel) comes up.
#[derive(serde::Serialize, serde::Deserialize)]
struct SchemaCache {
    database_name: String,
    completion_items: Vec<String>,
    relation_items: Vec<String>,
    catalog: DatabaseCatalog,
}

fn schema_cache_key(url: &str) -> String {
    format!(
        "schema-cache:{}",
        crate::database::connection::without_password(url)
    )
}

fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// An idle connection is checked this often, so a dead tunnel is found before you need it.
const HEARTBEAT: Duration = Duration::from_secs(30);

fn reconnect_delay(attempt: u32) -> Duration {
    const DELAYS: [u64; 6] = [1, 2, 5, 10, 20, 30];
    Duration::from_secs(DELAYS[(attempt as usize).saturating_sub(1).min(DELAYS.len() - 1)])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Explorer,
    Editor,
    Results,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorSection {
    Overview,
    Columns,
    Constraints,
    Indexes,
}

impl InspectorSection {
    pub const fn next(self) -> Self {
        match self {
            Self::Overview => Self::Columns,
            Self::Columns => Self::Constraints,
            Self::Constraints => Self::Indexes,
            Self::Indexes => Self::Overview,
        }
    }

    pub const fn previous(self) -> Self {
        match self {
            Self::Overview => Self::Indexes,
            Self::Columns => Self::Overview,
            Self::Constraints => Self::Columns,
            Self::Indexes => Self::Constraints,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExplorerEntry {
    pub id: String,
    pub label: String,
    pub depth: usize,
    pub expandable: bool,
    pub open: bool,
}

/// How the SQL editor takes input: type immediately, or vim-style modal editing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keymap {
    Standard,
    Vim,
}

impl Keymap {
    fn setting(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Vim => "vim",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinderKind {
    SavedQueries,
    History,
    Tables,
    Commands,
    Connections,
    EditingStyle,
    Theme,
}

#[derive(Debug, Clone)]
pub enum FinderItem {
    Saved(SavedQuery),
    History(HistoryEntry),
    Table {
        schema: String,
        table: String,
    },
    Command(PaletteCommand),
    Connection(SavedConnection),
    EditingStyle(Keymap),
    /// An index into `theme::THEMES`; `saved` marks the theme in the settings.
    Theme {
        index: usize,
        saved: bool,
    },
}

/// A command palette entry.
#[derive(Debug, Clone)]
pub struct PaletteCommand {
    pub label: &'static str,
    pub keys: &'static str,
    pub action: Action,
}

/// The full value of one result cell, opened with Enter.
pub struct CellViewer {
    pub title: String,
    pub value: String,
    pub raw: String,
    pub scroll: u16,
    /// Set when the viewer shows an explained query plan, drawn as a report.
    pub plan: Option<crate::plan::PlanReport>,
}

/// A masked prompt for a password the server asked for. Never stored.
pub struct PasswordPrompt {
    pub connection: String,
    pub input: String,
    pub message: String,
}

impl FinderItem {
    /// The primary text of a finder row; fuzzy matches are highlighted in it.
    pub fn title(&self) -> String {
        match self {
            Self::Saved(query) => query.name.clone(),
            Self::History(entry) => one_line(&entry.sql),
            Self::Table { table, .. } => table.clone(),
            Self::Command(command) => command.label.into(),
            Self::Connection(connection) => connection.name.clone(),
            Self::EditingStyle(Keymap::Standard) => "Standard".into(),
            Self::EditingStyle(Keymap::Vim) => "Vim".into(),
            Self::Theme { index, .. } => crate::theme::THEMES[*index].name.into(),
        }
    }

    /// Secondary text after the title, also searchable.
    pub fn detail(&self) -> String {
        match self {
            Self::Saved(query) => one_line(&query.sql),
            Self::Table { schema, .. } => schema.clone(),
            Self::Connection(connection) => connection.connection.clone(),
            Self::EditingStyle(Keymap::Standard) => {
                "type right away · Ctrl-Enter or F5 run · Ctrl-P commands".into()
            }
            Self::EditingStyle(Keymap::Vim) => {
                "modal editing · i insert · Esc normal · Space leader".into()
            }
            Self::Theme { index, .. } => crate::theme::THEMES[*index].description.into(),
            Self::History(_) | Self::Command(_) => String::new(),
        }
    }

    /// Right-aligned, dimmed facts: shortcut keys, run time, age.
    pub fn meta(&self) -> String {
        match self {
            Self::History(entry) => {
                let duration = entry
                    .duration_ms
                    .map_or_else(String::new, |milliseconds| format!("{milliseconds}ms · "));
                format!(
                    "{}{duration}{}",
                    if entry.success { "✓ " } else { "✗ " },
                    age(&entry.executed_at)
                )
            }
            Self::Saved(query) => query.database_name.clone(),
            Self::Command(command) => command.keys.into(),
            Self::Theme { saved: true, .. } => "✓ current".into(),
            _ => String::new(),
        }
    }

    /// What the fuzzy matcher sees: the title, then the detail.
    pub fn search_text(&self) -> String {
        let detail = self.detail();
        if detail.is_empty() {
            self.title()
        } else {
            format!("{}  {detail}", self.title())
        }
    }

    pub fn sql(&self) -> &str {
        match self {
            Self::Saved(query) => &query.sql,
            Self::History(entry) => &entry.sql,
            Self::Table { .. }
            | Self::Command(_)
            | Self::Connection(_)
            | Self::EditingStyle(_)
            | Self::Theme { .. } => "",
        }
    }
}

/// Replaces EXPLAIN (FORMAT JSON) output with the readable report, one line per row.
fn plan_report(
    result: QueryResult,
    indexed: &[String],
) -> (QueryResult, Option<crate::plan::PlanReport>) {
    let report = result
        .rows
        .first()
        .and_then(|row| row.first())
        .and_then(|json| crate::plan::report(json, indexed));
    match report {
        Some(report) => (
            QueryResult {
                columns: vec!["query plan".into()],
                rows: report.text().into_iter().map(|line| vec![line]).collect(),
                sources: vec![None],
                command_status: Some("Query plan report".into()),
                ..result
            },
            Some(report),
        ),
        None => (result, None),
    }
}

/// The statement under the cursor, padded with the newlines and spaces that precede it in the
/// buffer, so PostgreSQL's error position maps to the editor's own line and column.
fn at_buffer_position(query: &str, cursor: usize) -> String {
    let statement = crate::sql::statement::current(query, cursor);
    let start = (statement.as_ptr() as usize).saturating_sub(query.as_ptr() as usize);
    let before = &query[..start.min(query.len())];
    let line_start = before.rfind('\n').map_or(0, |index| index + 1);
    format!(
        "{}{}{statement}",
        "\n".repeat(before.matches('\n').count()),
        " ".repeat(before[line_start..].chars().count())
    )
}

/// The known name within a few typos of `missing` (agnts → agents), if one stands out.
fn closest_name<'a>(missing: &str, known: &[&'a str]) -> Option<&'a str> {
    let missing = missing.to_lowercase();
    let allowed = (missing.chars().count() / 3).clamp(1, 3);
    known
        .iter()
        .filter(|name| !name.eq_ignore_ascii_case(&missing))
        .map(|name| (edit_distance(&missing, &name.to_lowercase()), *name))
        .filter(|(distance, _)| *distance <= allowed)
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, name)| name)
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, left) in a.chars().enumerate() {
        let mut current = vec![i + 1];
        for (j, right) in b.iter().enumerate() {
            let cost = usize::from(left != *right);
            current.push(
                (previous[j] + cost)
                    .min(previous[j + 1] + 1)
                    .min(current[j] + 1),
            );
        }
        previous = current;
    }
    previous[b.len()]
}

/// SQL on one line, whitespace collapsed, for list rows.
fn one_line(sql: &str) -> String {
    sql.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// "3m ago" from SQLite's UTC CURRENT_TIMESTAMP text.
fn age(timestamp: &str) -> String {
    let Ok(then) = chrono::NaiveDateTime::parse_from_str(timestamp, "%Y-%m-%d %H:%M:%S") else {
        return timestamp.to_owned();
    };
    let seconds = (chrono::Utc::now().naive_utc() - then).num_seconds().max(0);
    match seconds {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", seconds / 60),
        3600..86_400 => format!("{}h ago", seconds / 3600),
        _ => format!("{}d ago", seconds / 86_400),
    }
}

pub struct FinderState {
    pub kind: FinderKind,
    pub input: String,
    pub selected: usize,
    pub items: Vec<FinderItem>,
}

pub struct SaveDialogState {
    pub input: String,
    pub save_as: bool,
}

pub struct CloseTabDialogState {
    pub tab_index: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmationKind {
    OpenDeleteSql,
    ExecuteDestructiveSql,
    ExecuteDestructiveTransaction,
}

pub struct ConfirmationDialogState {
    pub title: String,
    pub message: String,
    pub sql: String,
    pub kind: ConfirmationKind,
    /// Drawn in red: affects every row or removes structure.
    pub severe: bool,
    /// For an UPDATE or DELETE: how many rows it would change (planner estimate), or the
    /// error running it would hit. `None` while waiting, or for statements with no estimate.
    pub impact: Option<Result<(u64, bool), String>>,
    pub estimating: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditSnapshot {
    query: String,
    cursor: usize,
}

#[derive(Debug, Clone)]
pub struct QueryTab {
    /// Set while the tab only shows a table preview; editing it makes the tab permanent.
    pub preview_of: Option<String>,
    pub query: String,
    pub cursor: usize,
    pub saved_query_id: Option<i64>,
    pub name: Option<String>,
    pub saved_snapshot: Option<String>,
    undo_stack: Vec<EditSnapshot>,
    redo_stack: Vec<EditSnapshot>,
}

impl QueryTab {
    pub fn is_modified(&self) -> bool {
        self.saved_snapshot
            .as_deref()
            .map_or_else(|| !self.query.is_empty(), |saved| saved != self.query)
    }
}

pub struct App {
    pub mode: Mode,
    pub connection: ConnectionState,
    pub reconnect: Option<Reconnect>,
    /// A newer release than this one, when known.
    pub latest_release: Option<String>,
    /// When the last query failed: a server that kills a busy session reports the query's
    /// error just before the connection ends.
    query_failed_at: Option<Instant>,
    /// When the database last answered anything.
    last_heard: Instant,
    pub database_name: Option<String>,
    pub query: String,
    pub cursor: usize,
    pub visual_anchor: Option<usize>,
    pub result: Option<QueryResult>,
    pub error: Option<String>,
    pub query_running: bool,
    pub should_quit: bool,
    pub key_sequence: Option<char>,
    pub help_visible: bool,
    pub focus: Focus,
    pub explorer_expanded: bool,
    pub explorer_visible: bool,
    pub catalog: DatabaseCatalog,
    pub explorer_open: HashSet<String>,
    pub explorer_selection: usize,
    pub result_row: usize,
    pub result_column: usize,
    pub completion_items: Vec<String>,
    pub relation_items: Vec<String>,
    pub completion_index: usize,
    pub completion_forced: bool,
    pub inspector: Option<TableDetails>,
    pub inspector_loading: bool,
    pub schema_diagram_loading: bool,
    pub inspector_section: InspectorSection,
    pub finder: Option<FinderState>,
    pub save_dialog: Option<SaveDialogState>,
    pub close_tab_dialog: Option<CloseTabDialogState>,
    pub confirmation_dialog: Option<ConfirmationDialogState>,
    pub saved_query_id: Option<i64>,
    pub saved_query_name: Option<String>,
    pub saved_query_snapshot: Option<String>,
    pub query_tabs: Vec<QueryTab>,
    pub active_query_tab: usize,
    pub status_message: Option<String>,
    pub server: Option<ServerInfo>,
    cancel_handle: Option<CancelHandle>,
    last_connection_url: Option<String>,
    quit_armed: bool,
    pub keymap: Keymap,
    pub password_prompt: Option<PasswordPrompt>,
    pub read_only: bool,
    pub result_sort: Option<(usize, SortDirection)>,
    pub result_filter: String,
    pub result_filter_editing: bool,
    pub result_total_rows: usize,
    pub cell_viewer: Option<CellViewer>,
    /// The shown result is this explained plan as text lines, not database rows.
    pub result_report: Option<crate::plan::PlanReport>,
    result_all_rows: Vec<Vec<String>>,
    last_password: Option<String>,
    completion_hidden: Option<(usize, usize)>,
    schema_viewer: Option<crate::schema_viewer::SchemaViewer>,
    undo_stack: Vec<EditSnapshot>,
    redo_stack: Vec<EditSnapshot>,
    running_statement: Option<String>,
    database: DatabaseService,
    storage: Storage,
    restored_database: Option<String>,
    /// The running query is an EXPLAIN whose JSON becomes a readable report.
    explaining: bool,
    /// The theme to return to when the theme picker is cancelled.
    theme_before: Option<usize>,
    /// Consecutive typed characters undo together, a word at a time.
    typing_run: bool,
    /// The column up/down movement aims for, kept across shorter lines.
    preferred_column: Option<usize>,
    /// The vim register: text yanked or deleted, and whether it holds whole lines.
    register: Option<(String, bool)>,
}

impl App {
    #[cfg(test)]
    pub fn new(database: DatabaseService) -> Self {
        Self::with_storage(
            database,
            Storage::memory().expect("create in-memory storage"),
        )
    }

    pub fn with_storage(database: DatabaseService, storage: Storage) -> Self {
        let query = "SELECT 1;".to_owned();
        if let Some(index) = storage
            .setting("ui.theme")
            .ok()
            .flatten()
            .and_then(|name| crate::theme::find(&name))
        {
            crate::theme::set(index);
        }
        let keymap = match storage.setting("editor.keymap").ok().flatten().as_deref() {
            Some("standard") => Keymap::Standard,
            _ => Keymap::Vim,
        };
        let mut app = Self {
            mode: Mode::Normal,
            connection: ConnectionState::Disconnected,
            reconnect: None,
            latest_release: None,
            query_failed_at: None,
            last_heard: Instant::now(),
            database_name: None,
            query: query.clone(),
            cursor: 9,
            visual_anchor: None,
            result: None,
            error: None,
            query_running: false,
            should_quit: false,
            key_sequence: None,
            help_visible: false,
            focus: Focus::Editor,
            explorer_expanded: true,
            explorer_visible: true,
            catalog: DatabaseCatalog::default(),
            explorer_open: HashSet::from(["database".into()]),
            explorer_selection: 0,
            result_row: 0,
            result_column: 0,
            completion_items: Vec::new(),
            relation_items: Vec::new(),
            completion_index: 0,
            completion_forced: false,
            inspector: None,
            inspector_loading: false,
            schema_diagram_loading: false,
            inspector_section: InspectorSection::Columns,
            finder: None,
            save_dialog: None,
            close_tab_dialog: None,
            confirmation_dialog: None,
            saved_query_id: None,
            saved_query_name: None,
            saved_query_snapshot: None,
            query_tabs: vec![QueryTab {
                preview_of: None,
                query,
                cursor: 9,
                saved_query_id: None,
                name: None,
                saved_snapshot: None,
                undo_stack: Vec::new(),
                redo_stack: Vec::new(),
            }],
            active_query_tab: 0,
            status_message: None,
            server: None,
            cancel_handle: None,
            last_connection_url: None,
            quit_armed: false,
            keymap: Keymap::Vim,
            password_prompt: None,
            read_only: false,
            result_sort: None,
            result_filter: String::new(),
            result_filter_editing: false,
            result_total_rows: 0,
            cell_viewer: None,
            result_report: None,
            result_all_rows: Vec::new(),
            last_password: None,
            completion_hidden: None,
            schema_viewer: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            running_statement: None,
            database,
            storage,
            restored_database: None,
            explaining: false,
            theme_before: None,
            typing_run: false,
            preferred_column: None,
            register: None,
        };
        app.keymap = keymap;
        app.sync_keymap_mode();
        app
    }

    /// First launch: ask for an editing style, then show the connection picker if needed.
    /// Shows a newer release found by an earlier check, and says whether to check again.
    pub fn update_check_due(&mut self) -> bool {
        if !crate::update::enabled() {
            return false;
        }
        if let Ok(Some(latest)) = self.storage.setting("update.latest") {
            self.set_latest_release(latest);
        }
        let checked = self
            .storage
            .setting("update.checked_at")
            .ok()
            .flatten()
            .and_then(|seconds| seconds.parse::<u64>().ok())
            .unwrap_or(0);
        unix_seconds().saturating_sub(checked) >= crate::update::CHECK_EVERY.as_secs()
    }

    /// Records the result of an update check.
    pub fn found_latest_release(&mut self, latest: String) {
        let _ = self.storage.set_setting("update.latest", &latest);
        let _ = self
            .storage
            .set_setting("update.checked_at", &unix_seconds().to_string());
        self.set_latest_release(latest);
    }

    fn set_latest_release(&mut self, latest: String) {
        self.latest_release =
            crate::update::newer(&latest, crate::update::CURRENT).then_some(latest);
    }

    pub fn start(&mut self, connecting: bool) {
        let chosen = self
            .storage
            .setting("editor.keymap")
            .ok()
            .flatten()
            .is_some();
        if !chosen {
            self.open_finder(FinderKind::EditingStyle);
        } else if !connecting {
            self.open_finder(FinderKind::Connections);
        }
    }

    /// In the standard keymap the editor is always ready for typing.
    fn sync_keymap_mode(&mut self) {
        if self.keymap == Keymap::Standard
            && self.focus == Focus::Editor
            && self.mode != Mode::Insert
        {
            self.mode = Mode::Insert;
            self.visual_anchor = None;
        }
    }

    /// The mode badge: vim modes, or simply where input goes in the standard keymap.
    pub fn mode_label(&self) -> &'static str {
        match (self.keymap, self.focus) {
            (Keymap::Vim, _) => self.mode.label(),
            (Keymap::Standard, Focus::Editor) => "EDIT",
            (Keymap::Standard, Focus::Explorer) => "BROWSE",
            (Keymap::Standard, Focus::Results) => "RESULTS",
        }
    }

    /// The table or column the user probably meant when PostgreSQL says one does not exist.
    /// Columns are only offered from tables `sql` mentions.
    fn did_you_mean(&self, message: &str, sql: &str) -> Option<String> {
        let (kind, rest) = ["relation \"", "column \""]
            .iter()
            .find_map(|kind| message.split_once(kind).map(|(_, rest)| (*kind, rest)))?;
        let missing = rest.split('"').next()?.rsplit('.').next()?;
        let known: Vec<&str> = if kind.starts_with("relation") {
            self.catalog
                .schemas
                .iter()
                .flat_map(|schema| schema.tables.iter().chain(&schema.views))
                .map(String::as_str)
                .collect()
        } else {
            let words: Vec<String> = sql
                .split(|character: char| !(character.is_alphanumeric() || character == '_'))
                .map(str::to_lowercase)
                .collect();
            self.completion_items
                .iter()
                .filter_map(|item| item.split_once('.'))
                .filter(|(table, column)| {
                    !column.contains('.') && words.contains(&table.to_lowercase())
                })
                .map(|(_, column)| column)
                .collect()
        };
        closest_name(missing, &known).map(str::to_owned)
    }

    pub fn completion_candidates(&self) -> Vec<String> {
        if self.completion_hidden == Some((self.cursor, self.query.len())) {
            return Vec::new();
        }
        completion::candidates(
            &self.query,
            self.cursor,
            &self.completion_items,
            &self.relation_items,
            &self.function_signatures(),
            self.completion_forced,
        )
    }

    /// Every function in the user's schemas, as `name(args)`.
    pub fn function_signatures(&self) -> Vec<String> {
        self.catalog
            .schemas
            .iter()
            .flat_map(|schema| schema.functions.iter().cloned())
            .collect()
    }

    fn set_keymap(&mut self, keymap: Keymap) {
        self.keymap = keymap;
        let _ = self.storage.set_setting("editor.keymap", keymap.setting());
        if keymap == Keymap::Vim && self.mode == Mode::Insert {
            self.mode = Mode::Normal;
        }
        self.sync_keymap_mode();
        self.status_message = Some(match keymap {
            Keymap::Standard => "Standard editing: type right away · Ctrl-P for commands".into(),
            Keymap::Vim => "Vim editing: i to insert, Esc for NORMAL · : for commands".into(),
        });
    }

    pub async fn connect(&mut self, url: String) {
        self.connect_with_password(url, None).await;
    }

    async fn connect_with_password(&mut self, url: String, password: Option<String>) {
        // A connection the user picks replaces any automatic reconnection.
        self.reconnect = None;
        if self.last_connection_url.as_deref() != Some(url.as_str()) {
            self.load_schema_cache(&url);
        }
        self.connection = ConnectionState::Connecting;
        self.error = None;
        self.server = None;
        self.cancel_handle = None;
        self.last_connection_url = Some(url.clone());
        self.last_password = password.clone();
        if self
            .database
            .connect(url, password, self.read_only)
            .await
            .is_err()
        {
            self.connection = ConnectionState::Disconnected;
            self.error = Some("database worker is unavailable".into());
        }
    }

    /// Shows the explorer, completion and query tabs from the last session with this
    /// connection, or clears the previous database's while the new one connects.
    fn load_schema_cache(&mut self, url: &str) {
        let cached = self
            .storage
            .setting(&schema_cache_key(url))
            .ok()
            .flatten()
            .and_then(|json| serde_json::from_str::<SchemaCache>(&json).ok());
        let Some(cached) = cached else {
            self.catalog = DatabaseCatalog::default();
            self.completion_items.clear();
            self.relation_items.clear();
            return;
        };
        self.completion_items = cached.completion_items;
        self.relation_items = cached.relation_items;
        self.catalog = cached.catalog;
        if let Some(schema) = self.catalog.schemas.first() {
            self.explorer_open.insert(format!("schema:{}", schema.name));
        }
        self.database_name = Some(cached.database_name.clone());
        self.restore_query_tab_session(&cached.database_name);
    }

    fn save_schema_cache(&self) {
        let (Some(url), Some(database_name)) = (&self.last_connection_url, &self.database_name)
        else {
            return;
        };
        let cache = SchemaCache {
            database_name: database_name.clone(),
            completion_items: self.completion_items.clone(),
            relation_items: self.relation_items.clone(),
            catalog: self.catalog.clone(),
        };
        if let Ok(json) = serde_json::to_string(&cache) {
            let _ = self.storage.set_setting(&schema_cache_key(url), &json);
        }
    }

    /// Reconnects to the last database, keeping any automatic-reconnection state.
    async fn retry_connection(&mut self) {
        let Some(url) = self.last_connection_url.clone() else {
            return;
        };
        let reconnect = self.reconnect.take();
        let password = self.last_password.clone();
        self.connect_with_password(url, password).await;
        self.reconnect = reconnect;
    }

    /// Plans the next automatic reconnection attempt.
    fn schedule_reconnect(&mut self, interrupted: bool) {
        if self.last_connection_url.is_none() {
            return;
        }
        let now = Instant::now();
        let previous = self.reconnect;
        let attempt = previous.map_or(1, |reconnect| reconnect.attempt + 1);
        self.reconnect = Some(Reconnect {
            attempt,
            at: now + reconnect_delay(attempt),
            since: previous.map_or(now, |reconnect| reconnect.since),
            interrupted: interrupted || previous.is_some_and(|reconnect| reconnect.interrupted),
        });
    }

    /// How long the main loop may sleep before `tick` has work: every second while
    /// reconnecting (the countdown), at the next heartbeat while connected.
    pub fn next_wake(&self) -> Option<Duration> {
        if self.reconnect.is_some() {
            return Some(Duration::from_secs(1));
        }
        (self.connection == ConnectionState::Connected).then(|| {
            HEARTBEAT
                .saturating_sub(self.last_heard.elapsed())
                .max(Duration::from_secs(1))
        })
    }

    /// Starts a reconnection attempt that is due, or checks an idle connection is alive.
    pub async fn tick(&mut self) {
        if let Some(reconnect) = self.reconnect
            && self.connection == ConnectionState::Disconnected
            && Instant::now() >= reconnect.at
        {
            self.retry_connection().await;
        } else if self.connection == ConnectionState::Connected
            && !self.query_running
            && self.last_heard.elapsed() >= HEARTBEAT
        {
            // Counts as heard until the answer (or its timeout) arrives, so pings never pile up.
            self.last_heard = Instant::now();
            let _ = self.database.ping().await;
        }
    }

    pub async fn update(&mut self, action: Action) {
        let previous_focus = self.focus;
        if action != Action::Interrupt {
            self.quit_armed = false;
        }
        let typing = matches!(action, Action::Insert(_));
        let vertical = matches!(
            action,
            Action::MoveUp
                | Action::MoveDown
                | Action::CompletionUpOrMoveUp
                | Action::CompletionDownOrMoveDown
        );
        match action {
            Action::Noop => {}
            Action::Quit => self.should_quit = true,
            Action::Interrupt => {
                if self.query_running
                    && let Some(cancel) = &self.cancel_handle
                {
                    cancel.cancel();
                    self.status_message = Some("Cancelling the running query…".into());
                } else if self.quit_armed {
                    self.should_quit = true;
                } else {
                    self.quit_armed = true;
                    self.status_message = Some("Press Ctrl-C again to quit".into());
                }
            }
            Action::Reconnect => match self.last_connection_url.clone() {
                Some(_) if self.connection == ConnectionState::Disconnected => {
                    self.retry_connection().await;
                    self.status_message = Some("Reconnecting…".into());
                }
                _ => self.open_finder(FinderKind::Connections),
            },
            Action::OpenConnections => self.open_finder(FinderKind::Connections),
            Action::OpenCommandPalette => self.open_finder(FinderKind::Commands),
            Action::ToggleKeymap => self.set_keymap(match self.keymap {
                Keymap::Standard => Keymap::Vim,
                Keymap::Vim => Keymap::Standard,
            }),
            Action::CancelQuery => match (&self.cancel_handle, self.query_running) {
                (Some(cancel), true) => {
                    cancel.cancel();
                    self.status_message = Some("Cancelling the running query…".into());
                }
                _ => self.status_message = Some("No query is running".into()),
            },
            Action::InspectSelectedTable => {
                if let Some((schema, table)) = self.selected_explorer_table() {
                    self.inspect_table(schema, table).await;
                }
            }
            Action::DismissCompletion => {
                if self.completion_candidates().is_empty() {
                    // Esc does nothing in standard editing; vim users land here by habit.
                    self.status_message = Some(
                        "Standard editing is on · Ctrl-P, type \"vim\" to switch to vim keys"
                            .into(),
                    );
                }
                self.completion_forced = false;
                self.completion_hidden = Some((self.cursor, self.query.len()));
            }
            Action::OverlayDelete => self.overlay_delete(),
            Action::OverlayClear => self.overlay_clear(),
            Action::ToggleReadOnly => {
                let read_only = !self.read_only;
                if self.connection == ConnectionState::Connected {
                    if self.database.set_read_only(read_only).await.is_err() {
                        self.status_message = Some("Database worker is unavailable".into());
                    }
                } else {
                    self.read_only = read_only;
                    self.status_message = Some(read_only_message(read_only).into());
                }
            }
            Action::SortResults => self.cycle_result_sort(),
            Action::StartResultFilter => {
                if self
                    .result
                    .as_ref()
                    .is_some_and(|result| !result.columns.is_empty())
                {
                    self.result_filter_editing = true;
                }
            }
            Action::ViewResultCell => self.open_cell_viewer(),
            Action::ViewResultRecord => self.open_record_viewer(),
            Action::YankResultColumn => self.yank_result_column(),
            Action::ExplainQuery => self.explain(false).await,
            Action::ExplainAnalyzeQuery => self.explain(true).await,
            Action::OpenThemePicker => {
                self.theme_before = Some(crate::theme::index());
                self.open_finder(FinderKind::Theme);
                if let Some(finder) = &mut self.finder {
                    finder.selected = crate::theme::index();
                }
            }
            Action::HealthCheck => {
                if self.connection != ConnectionState::Connected {
                    self.error = Some("connect to PostgreSQL before running a health check".into());
                } else if self.query_running {
                    self.error = Some("a query is already running".into());
                } else {
                    self.execute_statement(crate::sql::meta::HEALTH_CHECK.into())
                        .await;
                    if self.running_statement.is_some() {
                        self.running_statement = Some("\\health".into());
                    }
                }
            }
            Action::OpenExportMenu => {
                self.open_finder(FinderKind::Commands);
                if let Some(finder) = &mut self.finder {
                    finder.input = "results".into();
                }
            }
            Action::ExportResults(format, target) => self.export_results(format, target),
            Action::EnterInsertMode => {
                self.mode = Mode::Insert;
                self.visual_anchor = None;
                self.focus = Focus::Editor;
            }
            Action::EnterNormalMode => {
                self.mode = Mode::Normal;
                self.visual_anchor = None;
                self.completion_forced = false;
            }
            Action::EnterVisualMode => {
                self.mode = Mode::Visual;
                self.visual_anchor = Some(self.cursor);
                self.focus = Focus::Editor;
            }
            Action::DeleteSelection => self.delete_visual_selection(),
            Action::YankSelection => self.yank_visual_selection(),
            Action::RunQuery => {
                let statement = crate::sql::statement::current(&self.query, self.cursor).to_owned();
                if self.connection != ConnectionState::Connected {
                    self.error = Some("connect to PostgreSQL before running a query".into());
                } else if self.query_running {
                    self.error = Some("a query is already running".into());
                } else if statement.is_empty() {
                    self.error = Some("no SQL statement under the cursor".into());
                } else if let Some(meta) = crate::sql::meta::parse(&statement) {
                    self.run_meta_command(statement.trim(), meta).await;
                } else if let Some(risk) = crate::sql::risk::assess(&statement) {
                    let first_word = statement
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    // Kept at its place in the buffer so errors name the editor's line.
                    let positioned = at_buffer_position(&self.query, self.cursor);
                    let estimating = matches!(first_word.as_str(), "update" | "delete")
                        && self
                            .database
                            .estimate_rows(positioned.clone())
                            .await
                            .is_ok();
                    self.confirmation_dialog = Some(ConfirmationDialogState {
                        title: risk.title.into(),
                        message: risk.message(),
                        sql: positioned,
                        kind: ConfirmationKind::ExecuteDestructiveSql,
                        severe: risk.severe,
                        impact: None,
                        estimating,
                    });
                } else {
                    let positioned = at_buffer_position(&self.query, self.cursor);
                    self.execute_statement(positioned).await;
                }
            }
            Action::RunBufferTransaction => {
                let script = self.query.trim().to_owned();
                if self.connection != ConnectionState::Connected {
                    self.error = Some("connect to PostgreSQL before running a transaction".into());
                } else if self.query_running {
                    self.error = Some("a query is already running".into());
                } else if script.is_empty() {
                    self.error = Some("the SQL buffer is empty".into());
                } else if contains_transaction_control(&script) {
                    self.error = Some(
                        "Remove BEGIN/COMMIT/ROLLBACK: Mantra wraps the complete buffer in one transaction"
                            .into(),
                    );
                    self.focus = Focus::Results;
                } else if let Some(risk) = crate::sql::risk::assess(&script) {
                    self.confirmation_dialog = Some(ConfirmationDialogState {
                        title: risk.title.into(),
                        message: format!(
                            "{}\nThe buffer runs in one transaction and commits only if every statement succeeds.",
                            risk.message()
                        ),
                        sql: script,
                        kind: ConfirmationKind::ExecuteDestructiveTransaction,
                        severe: risk.severe,
                        impact: None,
                        estimating: false,
                    });
                } else {
                    self.execute_transaction(script).await;
                }
            }
            Action::Activate if self.focus == Focus::Explorer => {
                if let Some(entry) = self
                    .explorer_entries()
                    .get(self.explorer_selection)
                    .cloned()
                {
                    if entry.expandable {
                        if !self.explorer_open.remove(&entry.id) {
                            self.explorer_open.insert(entry.id);
                        }
                        self.explorer_expanded = self.explorer_open.contains("database");
                    } else if let Some((schema, table)) = table_from_entry_id(&entry.id) {
                        self.preview_table(&schema, &table).await;
                    }
                }
            }
            Action::Activate => {}
            Action::OpenLineBelow => {
                self.record_edit();
                self.focus = Focus::Editor;
                let line_end = self.query[self.cursor..]
                    .find('\n')
                    .map_or(self.query.len(), |offset| self.cursor + offset);
                self.cursor = line_end;
                let indent = self.indent_for_new_line();
                self.query.insert_str(line_end, &format!("\n{indent}"));
                self.cursor = line_end + 1 + indent.len();
                self.mode = Mode::Insert;
                self.completion_index = 0;
            }
            Action::OpenLineAbove => {
                self.record_edit();
                self.focus = Focus::Editor;
                let line_start = self.query[..self.cursor]
                    .rfind('\n')
                    .map_or(0, |position| position + 1);
                let indent = leading_whitespace(&self.query[line_start..]).to_owned();
                self.query.insert_str(line_start, &format!("{indent}\n"));
                self.cursor = line_start + indent.len();
                self.mode = Mode::Insert;
                self.completion_index = 0;
            }
            Action::Operate(operator, motion) => self.operate(operator, motion),
            Action::PasteAfter => self.paste_register(true),
            Action::PasteBefore => self.paste_register(false),
            Action::FormatStatement => self.format_statement(),
            Action::Undo => self.undo(),
            Action::Redo => self.redo(),
            Action::YankResultCell => self.yank_result_cell(),
            Action::YankResultRow => self.yank_result_row(),
            Action::YankTableAiPrompt => self.yank_table_ai_prompt(),
            Action::EditResultCell => match self.update_sql_for_selected_cell() {
                Ok(sql) => {
                    self.open_scratch_tab(sql);
                    self.status_message = Some(
                        "Opened UPDATE in a new SQL tab; edit the SET value before running".into(),
                    );
                }
                Err(message) => self.status_message = Some(message),
            },
            Action::RequestDeleteResultRow => match self.delete_sql_for_selected_row() {
                Ok(sql) => {
                    self.confirmation_dialog = Some(ConfirmationDialogState {
                        title: "Prepare DELETE statement?".into(),
                        message: "Mantra found the table primary key. Enter opens this SQL in a new tab; it does not execute it."
                            .into(),
                        sql,
                        kind: ConfirmationKind::OpenDeleteSql,
                        severe: false,
                        impact: None,
                        estimating: false,
                    });
                }
                Err(message) => self.status_message = Some(message),
            },
            Action::MoveLineStart => self.cursor = self.line_start(),
            Action::MoveFirstNonBlank => {
                let start = self.line_start();
                let end = self.line_end();
                self.cursor = self.query[start..end]
                    .char_indices()
                    .find(|(_, character)| !character.is_whitespace())
                    .map_or(end, |(offset, _)| start + offset);
            }
            Action::MoveLineEnd => self.cursor = self.line_end(),
            Action::MoveWordForward => self.move_word_forward(),
            Action::MoveWordBackward => self.move_word_backward(),
            Action::MoveWordEnd => self.move_word_end(),
            Action::GoToFirstLine => self.cursor = 0,
            Action::GoToLastLine => {
                self.cursor = self.query.rfind('\n').map_or(0, |position| position + 1);
            }
            Action::AppendAfterCursor => {
                if !self.query[self.cursor..].starts_with('\n') {
                    self.move_right();
                }
                self.mode = Mode::Insert;
                self.focus = Focus::Editor;
            }
            Action::AppendLineEnd => {
                self.cursor = self.line_end();
                self.mode = Mode::Insert;
                self.focus = Focus::Editor;
            }
            Action::InsertLineStart => {
                let start = self.line_start();
                let end = self.line_end();
                self.cursor = self.query[start..end]
                    .char_indices()
                    .find(|(_, character)| !character.is_whitespace())
                    .map_or(end, |(offset, _)| start + offset);
                self.mode = Mode::Insert;
                self.focus = Focus::Editor;
            }
            Action::DeleteCharacter => {
                if let Some(character) = self.query[self.cursor..].chars().next()
                    && character != '\n'
                {
                    self.record_edit();
                    self.query
                        .drain(self.cursor..self.cursor + character.len_utf8());
                }
            }
            Action::PreviousInspectorSection => {
                self.inspector_section = self.inspector_section.previous();
            }
            Action::NextInspectorSection => {
                self.inspector_section = self.inspector_section.next();
            }
            Action::CloseInspector
                if self.focus == Focus::Results && !self.result_filter.is_empty() =>
            {
                self.result_filter.clear();
                self.apply_result_view();
            }
            Action::CloseInspector => {
                if self.inspector.is_some() || self.inspector_loading {
                    self.inspector = None;
                    self.inspector_loading = false;
                    self.focus = Focus::Explorer;
                }
            }
            Action::PreviewInspectedTable => {
                if self.inspector_loading {
                    self.status_message =
                        Some("Table metadata is still loading; press p when ready".into());
                } else if self.inspector.is_some() && self.query_running {
                    self.status_message =
                        Some("A query is already running; wait before previewing".into());
                } else if self.inspector.is_some() && self.connection != ConnectionState::Connected
                {
                    self.status_message =
                        Some("Connect to PostgreSQL before previewing a table".into());
                } else if let Some(details) = &self.inspector {
                    let schema = details.schema.replace('"', "\"\"");
                    let table = details.name.replace('"', "\"\"");
                    let query = format!("SELECT *\nFROM \"{schema}\".\"{table}\"\nLIMIT 100;");
                    self.open_scratch_tab(query);
                    self.inspector = None;
                    self.status_message = None;
                    self.execute_statement(self.query.clone()).await;
                    self.focus = Focus::Results;
                }
            }
            Action::SaveQuery => self.save_query(),
            Action::SaveQueryAs => self.save_query_as(),
            Action::OpenSavedQueryFinder => self.open_finder(FinderKind::SavedQueries),
            Action::OpenHistoryFinder => self.open_finder(FinderKind::History),
            Action::OpenTableFinder => self.open_finder(FinderKind::Tables),
            Action::OpenSchemaDiagram => {
                if self.connection != ConnectionState::Connected {
                    self.status_message =
                        Some("Connect to PostgreSQL before opening the schema diagram".into());
                } else if self.schema_diagram_loading {
                    self.status_message = Some("Schema diagram is already loading".into());
                } else {
                    self.schema_diagram_loading = true;
                    self.status_message = Some("Reading schema relationships…".into());
                    if self.database.load_schema_diagram().await.is_err() {
                        self.schema_diagram_loading = false;
                        self.status_message = Some("Database worker is unavailable".into());
                    }
                }
            }
            Action::OverlayInsert(character) => self.overlay_insert(character),
            Action::OverlayBackspace => self.overlay_backspace(),
            Action::OverlayNext => self.overlay_move(1),
            Action::OverlayPrevious => self.overlay_move(-1),
            Action::OverlayAccept => {
                if let Some(dialog) = self.confirmation_dialog.take() {
                    match dialog.kind {
                        ConfirmationKind::OpenDeleteSql => {
                            self.open_scratch_tab(dialog.sql);
                            self.status_message = Some(
                                "Opened DELETE in a new SQL tab; review before running".into(),
                            );
                        }
                        ConfirmationKind::ExecuteDestructiveSql => {
                            self.execute_statement(dialog.sql).await;
                        }
                        ConfirmationKind::ExecuteDestructiveTransaction => {
                            self.execute_transaction(dialog.sql).await;
                        }
                    }
                } else {
                    self.overlay_accept().await;
                }
            }
            Action::OverlayCancel if self.cell_viewer.is_some() => self.cell_viewer = None,
            Action::OverlayCancel if self.result_filter_editing => {
                self.result_filter_editing = false;
                self.result_filter.clear();
                self.apply_result_view();
            }
            Action::OverlayCancel => {
                if self.password_prompt.take().is_some() {
                    self.status_message = Some("Connection cancelled".into());
                }
                if let Some(index) = self.theme_before.take() {
                    crate::theme::set(index);
                }
                self.finder = None;
                self.save_dialog = None;
                self.close_tab_dialog = None;
                self.confirmation_dialog = None;
            }
            Action::ToggleHelp => self.help_visible = !self.help_visible,
            Action::FocusNext => {
                self.focus = if self.explorer_visible {
                    match self.focus {
                        Focus::Explorer => Focus::Editor,
                        Focus::Editor => Focus::Results,
                        Focus::Results => Focus::Explorer,
                    }
                } else if self.focus == Focus::Editor {
                    Focus::Results
                } else {
                    Focus::Editor
                };
            }
            Action::FocusPrevious => {
                self.focus = if self.explorer_visible {
                    match self.focus {
                        Focus::Explorer => Focus::Results,
                        Focus::Editor => Focus::Explorer,
                        Focus::Results => Focus::Editor,
                    }
                } else if self.focus == Focus::Editor {
                    Focus::Results
                } else {
                    Focus::Editor
                };
            }
            Action::FocusLeft => {
                self.explorer_visible = true;
                self.focus = Focus::Explorer;
            }
            Action::FocusRight | Action::FocusUp => self.focus = Focus::Editor,
            Action::FocusDown => self.focus = Focus::Results,
            Action::FocusExplorer => {
                self.explorer_visible = true;
                self.focus = Focus::Explorer;
            }
            Action::FocusEditor => self.focus = Focus::Editor,
            Action::FocusResults => self.focus = Focus::Results,
            Action::ToggleExplorer => {
                self.explorer_visible = !self.explorer_visible;
                if !self.explorer_visible && self.focus == Focus::Explorer {
                    self.focus = Focus::Editor;
                }
                self.status_message = Some(
                    if self.explorer_visible {
                        "Explorer shown"
                    } else {
                        "Explorer hidden"
                    }
                    .into(),
                );
            }
            Action::FocusQueryTab(index) => self.activate_query_tab(index),
            Action::NewQueryTab => {
                self.open_scratch_tab(String::new());
                self.status_message = Some("Opened a new SQL buffer".into());
            }
            Action::RequestCloseQueryTab => {
                self.sync_active_query_tab();
                self.close_tab_dialog = Some(CloseTabDialogState {
                    tab_index: self.active_query_tab,
                });
                // Only unsaved work needs a confirmation; previews and saved tabs close at once.
                if self
                    .query_tabs
                    .get(self.active_query_tab)
                    .is_some_and(|tab| tab.preview_of.is_some() || !tab.is_modified())
                {
                    self.confirm_close_query_tab();
                }
            }
            Action::ConfirmCloseQueryTab => self.confirm_close_query_tab(),
            Action::NextQueryTab => {
                let next = (self.active_query_tab + 1) % self.query_tabs.len();
                self.activate_query_tab(next);
            }
            Action::PreviousQueryTab => {
                let previous = self
                    .active_query_tab
                    .checked_sub(1)
                    .unwrap_or(self.query_tabs.len() - 1);
                self.activate_query_tab(previous);
            }
            Action::ClickExplorerNode(index) => {
                self.focus = Focus::Explorer;
                self.explorer_selection =
                    index.min(self.explorer_entries().len().saturating_sub(1));
                if let Some(entry) = self
                    .explorer_entries()
                    .get(self.explorer_selection)
                    .cloned()
                {
                    if entry.expandable {
                        if !self.explorer_open.remove(&entry.id) {
                            self.explorer_open.insert(entry.id);
                        }
                    } else if let Some((schema, table)) = table_from_entry_id(&entry.id) {
                        self.preview_table(&schema, &table).await;
                    }
                }
            }
            Action::AcceptCompletion => {
                let candidates = self.completion_candidates();
                let selected = self
                    .completion_index
                    .min(candidates.len().saturating_sub(1));
                if let Some(candidate) = candidates.get(selected) {
                    self.record_edit();
                    let prefix_len = completion::prefix(&self.query, self.cursor).len();
                    let start = self.cursor - prefix_len;
                    let (text, offset) =
                        completion::insertion(candidate, &self.function_signatures());
                    self.query.replace_range(start..self.cursor, &text);
                    self.cursor = start + offset;
                    self.completion_index = 0;
                    self.completion_forced = false;
                } else {
                    self.completion_forced = false;
                    self.record_edit();
                    let indent = self.indent_for_new_line();
                    self.query.insert_str(self.cursor, &format!("\n{indent}"));
                    self.cursor += 1 + indent.len();
                }
            }
            Action::AcceptCompletionOrIndent => {
                if self.completion_candidates().is_empty() {
                    self.record_edit();
                    self.query.insert_str(self.cursor, "    ");
                    self.cursor += 4;
                } else {
                    Box::pin(self.update(Action::AcceptCompletion)).await;
                }
            }
            Action::CompletionUpOrMoveUp | Action::CompletionDownOrMoveDown => {
                let up = action == Action::CompletionUpOrMoveUp;
                if self.completion_candidates().is_empty() {
                    Box::pin(self.update(if up { Action::MoveUp } else { Action::MoveDown })).await;
                } else {
                    Box::pin(self.update(if up {
                        Action::PreviousCompletion
                    } else {
                        Action::NextCompletion
                    }))
                    .await;
                }
            }
            Action::TriggerCompletion => {
                self.completion_hidden = None;
                self.completion_forced = true;
                self.completion_index = 0;
            }
            Action::NextCompletion => {
                let count = self.completion_candidates().len();
                if count > 0 {
                    self.completion_index = (self.completion_index + 1) % count;
                }
            }
            Action::PreviousCompletion => {
                let count = self.completion_candidates().len();
                if count > 0 {
                    self.completion_index =
                        self.completion_index.checked_sub(1).unwrap_or(count - 1);
                }
            }
            Action::Insert(character) => {
                if !self.typing_run || character.is_whitespace() {
                    self.record_edit();
                }
                self.typing_run = true;
                self.insert_typed(character);
                self.completion_index = 0;
            }
            Action::MoveResultRows(rows) => {
                let last = self.result.as_ref().map_or(0, |result| result.rows.len());
                self.result_row = self
                    .result_row
                    .saturating_add_signed(rows)
                    .min(last.saturating_sub(1));
            }
            Action::DeleteToLineStart => {
                let start = self.line_start();
                if start < self.cursor {
                    self.record_edit();
                    self.query.drain(start..self.cursor);
                    self.cursor = start;
                    self.completion_index = 0;
                }
            }
            Action::DeleteWordBackward => {
                if self.cursor > 0 {
                    self.record_edit();
                    let start = word_start_before(&self.query, self.cursor);
                    self.query.drain(start..self.cursor);
                    self.cursor = start;
                    self.completion_index = 0;
                }
            }
            Action::ToggleComment => {
                self.record_edit();
                self.toggle_comment();
            }
            Action::Paste(text) if self.overlay_active() => {
                for character in text.chars().filter(|character| !character.is_control()) {
                    self.overlay_insert(character);
                }
            }
            Action::Paste(_) if self.focus != Focus::Editor => {}
            Action::Paste(text) => {
                if !text.is_empty() {
                    self.record_edit();
                }
                let mut text = tidy_paste(&text);
                let (start, end) = (self.line_start(), self.line_end());
                let own_line = self.query[start..end].trim().is_empty();
                if own_line
                    && text.contains('\n')
                    && let Ok(formatted) = crate::sql::format::script(&text)
                    && longest_line(&formatted) <= longest_line(&text).max(100)
                {
                    text = formatted;
                    self.status_message = Some("Pasted and formatted · u undoes".into());
                }
                self.query.insert_str(self.cursor, &text);
                self.cursor += text.len();
                self.completion_index = 0;
            }
            Action::Backspace => {
                if self.cursor > 0 {
                    self.record_edit();
                }
                self.backspace();
            }
            Action::MoveLeft => {
                if self.focus == Focus::Results && self.inspector.is_some() {
                    self.inspector_section = self.inspector_section.previous();
                } else if self.focus == Focus::Results {
                    self.result_column = self.result_column.saturating_sub(1);
                } else {
                    self.move_left();
                }
            }
            Action::MoveRight => {
                if self.focus == Focus::Results && self.inspector.is_some() {
                    self.inspector_section = self.inspector_section.next();
                } else if self.focus == Focus::Results {
                    let columns = self
                        .result
                        .as_ref()
                        .map_or(0, |result| result.columns.len());
                    self.result_column = self
                        .result_column
                        .saturating_add(1)
                        .min(columns.saturating_sub(1));
                } else {
                    self.move_right();
                }
            }
            Action::MoveUp => {
                if self.focus == Focus::Explorer {
                    self.explorer_selection = self.explorer_selection.saturating_sub(1);
                } else if self.focus == Focus::Results {
                    self.result_row = self.result_row.saturating_sub(1);
                } else {
                    self.move_vertical(-1);
                }
            }
            Action::MoveDown => {
                if self.focus == Focus::Explorer {
                    let entries = self.explorer_entries().len();
                    self.explorer_selection = self
                        .explorer_selection
                        .saturating_add(1)
                        .min(entries.saturating_sub(1));
                } else if self.focus == Focus::Results {
                    let rows = self.result.as_ref().map_or(0, |result| result.rows.len());
                    self.result_row = self
                        .result_row
                        .saturating_add(1)
                        .min(rows.saturating_sub(1));
                } else {
                    self.move_vertical(1);
                }
            }
        }
        self.preview_theme();
        if !typing {
            self.typing_run = false;
        }
        if !vertical {
            self.preferred_column = None;
        }
        if self.focus != previous_focus {
            self.key_sequence = None;
        }
        if self.mode != Mode::Normal && self.focus != Focus::Editor {
            self.mode = Mode::Normal;
            self.visual_anchor = None;
            self.completion_forced = false;
            self.key_sequence = None;
        }
        self.sync_keymap_mode();
    }

    pub fn handle_database_event(&mut self, event: DatabaseEvent) {
        self.last_heard = Instant::now();
        match event {
            DatabaseEvent::Alive => {}
            DatabaseEvent::RowEstimate { sql, result } => {
                let result = result.map_err(|error| {
                    let first = error.lines().next().unwrap_or(&error).to_owned();
                    match self.did_you_mean(&first, &sql) {
                        Some(name) => format!("{first} · did you mean {name}?"),
                        None => first,
                    }
                });
                if let Some(dialog) = self.confirmation_dialog.as_mut()
                    && dialog.sql == sql
                {
                    dialog.estimating = false;
                    dialog.impact = Some(result);
                }
            }
            DatabaseEvent::Connected {
                database_name,
                completion_items,
                relation_items,
                catalog,
                server,
                cancel,
            } => {
                self.connection = ConnectionState::Connected;
                if let Some(reconnect) = self.reconnect.take() {
                    let seconds = reconnect.since.elapsed().as_secs().max(1);
                    self.status_message = Some(if reconnect.interrupted {
                        format!("Reconnected after {seconds}s · run the interrupted query again")
                    } else {
                        format!("Reconnected after {seconds}s")
                    });
                }
                if let Some(url) = &self.last_connection_url {
                    let _ = self.storage.remember_connection(
                        &format!("{database_name} · {}", server.endpoint),
                        &crate::database::connection::without_password(url),
                    );
                }
                self.server = Some(server);
                self.cancel_handle = cancel;
                self.database_name = Some(database_name.clone());
                self.completion_items = completion_items;
                self.relation_items = relation_items;
                self.catalog = catalog;
                if let Some(schema) = self.catalog.schemas.first() {
                    self.explorer_open.insert(format!("schema:{}", schema.name));
                }
                self.error = None;
                self.restore_query_tab_session(&database_name);
                self.save_schema_cache();
            }
            DatabaseEvent::ConnectionFailed {
                message,
                needs_password,
            } => {
                self.connection = ConnectionState::Disconnected;
                if self.reconnect.is_some() && !needs_password {
                    // Still unreachable: keep the session as it was and try again later.
                    self.schedule_reconnect(false);
                    self.error = Some(format!("Reconnecting: {message}"));
                    return;
                }
                self.reconnect = None;
                self.database_name = None;
                self.server = None;
                if needs_password && let Some(connection) = self.last_connection_url.clone() {
                    self.finder = None;
                    self.password_prompt = Some(PasswordPrompt {
                        connection,
                        input: String::new(),
                        message: if self.last_password.is_some() {
                            message.clone()
                        } else {
                            String::new()
                        },
                    });
                }
                self.error = Some(message);
            }
            DatabaseEvent::ReadOnlyChanged(read_only) => {
                self.read_only = read_only;
                self.status_message = Some(read_only_message(read_only).into());
            }
            DatabaseEvent::ConnectionLost(reason) => {
                let interrupted = self.query_running
                    || self
                        .query_failed_at
                        .is_some_and(|at| at.elapsed() < Duration::from_secs(3));
                self.connection = ConnectionState::Disconnected;
                self.cancel_handle = None;
                self.query_running = false;
                self.running_statement = None;
                self.inspector_loading = false;
                self.schema_diagram_loading = false;
                self.error = Some(format!(
                    "Connection lost: {reason}. Reconnecting automatically · Space c to retry now."
                ));
                self.schedule_reconnect(interrupted);
            }
            DatabaseEvent::QueryFinished(result) => {
                self.query_running = false;
                if let Some(statement) = self.running_statement.take()
                    && let Some(database_name) = self.database_name.as_deref()
                {
                    let _ = self.storage.record_history(
                        database_name,
                        &statement,
                        true,
                        Some(result.elapsed.as_millis() as i64),
                        None,
                    );
                }
                let (result, plan) = if std::mem::take(&mut self.explaining) {
                    plan_report(result, &self.catalog.indexed)
                } else {
                    (result, None)
                };
                self.show_result(result);
                // A plan report reads best whole: open it in the report viewer too.
                if let Some(plan) = plan {
                    self.result_report = Some(plan);
                    self.open_report_viewer();
                }
            }
            DatabaseEvent::TransactionFinished {
                elapsed,
                result,
                statements,
                completion_items,
                relation_items,
                catalog,
            } => {
                self.query_running = false;
                let reads_only = self
                    .running_statement
                    .as_deref()
                    .is_some_and(crate::sql::statement::only_reads);
                if let Some(statement) = self.running_statement.take()
                    && let Some(database_name) = self.database_name.as_deref()
                {
                    let _ = self.storage.record_history(
                        database_name,
                        &statement,
                        true,
                        Some(elapsed.as_millis() as i64),
                        None,
                    );
                }
                self.completion_items = completion_items;
                self.relation_items = relation_items;
                self.catalog = catalog;
                let plural = if statements == 1 { "" } else { "s" };
                let summary = if reads_only {
                    format!("Ran {statements} statement{plural}")
                } else {
                    format!("Transaction committed · {statements} statement{plural}")
                };
                let mut result = result.unwrap_or_else(|| QueryResult {
                    columns: Vec::new(),
                    rows: Vec::new(),
                    elapsed,
                    sources: Vec::new(),
                    command_status: None,
                });
                let shows_rows = !result.columns.is_empty();
                // The status reads e.g. "Ran 3 statements · last: 4 rows" or
                // "Transaction committed · 2 statements · last: 1 row inserted".
                let last = result.command_status.take().unwrap_or_else(|| {
                    match (shows_rows, result.rows.len()) {
                        (false, _) => "completed".into(),
                        (true, 1) => "1 row".into(),
                        (true, count) => format!("{count} rows"),
                    }
                });
                result.command_status = Some(if statements > 1 {
                    format!("{summary} · last: {last}")
                } else if shows_rows {
                    summary
                } else {
                    format!("{summary} · {last}")
                });
                result.elapsed = elapsed;
                self.show_result(result);
            }
            DatabaseEvent::QueryFailed(message) => {
                let hint =
                    self.did_you_mean(&message, self.running_statement.as_deref().unwrap_or(""));
                self.query_failed_at = Some(Instant::now());
                self.query_running = false;
                self.explaining = false;
                if self.status_message.as_deref() == Some("Cancelling the running query…") {
                    self.status_message = Some("Query cancelled".into());
                }
                if let Some(statement) = self.running_statement.take()
                    && let Some(database_name) = self.database_name.as_deref()
                {
                    let _ = self.storage.record_history(
                        database_name,
                        &statement,
                        false,
                        None,
                        Some(&message),
                    );
                }
                self.error = Some(match hint {
                    // Under the first line, where a short results panel still shows it.
                    Some(name) => match message.split_once('\n') {
                        Some((first, rest)) => format!("{first}\nDid you mean {name}?\n{rest}"),
                        None => format!("{message}\nDid you mean {name}?"),
                    },
                    None => message,
                });
            }
            DatabaseEvent::TableInspected(details) => {
                self.inspector_loading = false;
                self.inspector = Some(details);
                self.error = None;
            }
            DatabaseEvent::TableInspectionFailed(message) => {
                self.inspector_loading = false;
                self.error = Some(message);
            }
            DatabaseEvent::SchemaDiagramLoaded(diagram) => {
                self.schema_diagram_loading = false;
                let viewer = match self.schema_viewer.take() {
                    Some(viewer) => {
                        viewer.update(diagram);
                        Ok(viewer)
                    }
                    None => crate::schema_viewer::SchemaViewer::start(diagram),
                };
                match viewer {
                    Ok(viewer) => {
                        let launch = viewer.open();
                        self.status_message = Some(if launch.browser_opened {
                            format!("Schema diagram opened: {}", launch.url)
                        } else if copy_to_clipboard(&launch.url).is_ok() {
                            format!("Schema diagram URL copied: {}", launch.url)
                        } else {
                            format!("Schema diagram ready at {}", launch.url)
                        });
                        self.schema_viewer = Some(viewer);
                    }
                    Err(error) => {
                        self.status_message =
                            Some(format!("Could not open schema diagram: {error}"));
                    }
                }
            }
            DatabaseEvent::SchemaDiagramFailed(message) => {
                self.schema_diagram_loading = false;
                self.status_message = Some(format!("Could not load schema diagram: {message}"));
            }
        }
    }

    pub fn elapsed(&self) -> Option<Duration> {
        self.result.as_ref().map(|result| result.elapsed)
    }

    pub fn active_query_is_modified(&self) -> bool {
        self.saved_query_snapshot
            .as_deref()
            .map_or_else(|| !self.query.is_empty(), |saved| saved != self.query)
    }

    fn sync_active_query_tab(&mut self) {
        if let Some(tab) = self.query_tabs.get_mut(self.active_query_tab) {
            tab.query.clone_from(&self.query);
            tab.cursor = self.cursor;
            tab.saved_query_id = self.saved_query_id;
            tab.name.clone_from(&self.saved_query_name);
            tab.saved_snapshot.clone_from(&self.saved_query_snapshot);
            tab.undo_stack.clone_from(&self.undo_stack);
            tab.redo_stack.clone_from(&self.redo_stack);
        }
    }

    fn activate_query_tab(&mut self, index: usize) {
        if index >= self.query_tabs.len() {
            return;
        }
        self.sync_active_query_tab();
        self.load_query_tab(index);
        self.persist_query_tab_session();
    }

    fn load_query_tab(&mut self, index: usize) {
        self.active_query_tab = index;
        let tab = self.query_tabs[index].clone();
        self.query = tab.query;
        self.cursor = tab.cursor.min(self.query.len());
        self.saved_query_id = tab.saved_query_id;
        self.saved_query_name = tab.name;
        self.saved_query_snapshot = tab.saved_snapshot;
        self.undo_stack = tab.undo_stack;
        self.redo_stack = tab.redo_stack;
        self.mode = Mode::Normal;
        self.visual_anchor = None;
        self.focus = Focus::Editor;
        self.completion_index = 0;
    }

    fn confirm_close_query_tab(&mut self) {
        let Some(dialog) = self.close_tab_dialog.take() else {
            return;
        };
        if dialog.tab_index >= self.query_tabs.len() {
            return;
        }
        self.sync_active_query_tab();
        let closed = self.query_tabs.remove(dialog.tab_index);
        if self.query_tabs.is_empty() {
            self.query_tabs.push(QueryTab {
                preview_of: None,
                query: String::new(),
                cursor: 0,
                saved_query_id: None,
                name: None,
                saved_snapshot: None,
                undo_stack: Vec::new(),
                redo_stack: Vec::new(),
            });
        }
        let next = dialog.tab_index.min(self.query_tabs.len() - 1);
        self.load_query_tab(next);
        self.persist_query_tab_session();
        self.status_message = Some(match closed.name {
            Some(name) => format!("Closed '{name}'; the saved query remains on disk"),
            None => "Closed scratch tab; its buffer was discarded".into(),
        });
    }

    fn open_saved_query_tab(&mut self, saved: SavedQuery) {
        if let Some(index) = self
            .query_tabs
            .iter()
            .position(|tab| tab.saved_query_id == Some(saved.id))
        {
            self.activate_query_tab(index);
            return;
        }
        self.sync_active_query_tab();
        let cursor = saved.sql.len();
        self.query_tabs.push(QueryTab {
            preview_of: None,
            query: saved.sql.clone(),
            cursor,
            saved_query_id: Some(saved.id),
            name: Some(saved.name.clone()),
            saved_snapshot: Some(saved.sql.clone()),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        });
        self.active_query_tab = self.query_tabs.len() - 1;
        self.query = saved.sql.clone();
        self.cursor = cursor;
        self.saved_query_id = Some(saved.id);
        self.saved_query_name = Some(saved.name.clone());
        self.saved_query_snapshot = Some(saved.sql);
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.mode = Mode::Normal;
        self.visual_anchor = None;
        self.focus = Focus::Editor;
        self.completion_index = 0;
        self.status_message = Some(format!("Opened '{}'", saved.name));
        self.persist_query_tab_session();
    }

    fn open_scratch_tab(&mut self, query: String) {
        self.sync_active_query_tab();
        let cursor = query.len();
        self.query_tabs.push(QueryTab {
            preview_of: None,
            query: query.clone(),
            cursor,
            saved_query_id: None,
            name: None,
            saved_snapshot: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        });
        self.active_query_tab = self.query_tabs.len() - 1;
        self.query = query;
        self.cursor = cursor;
        self.saved_query_id = None;
        self.saved_query_name = None;
        self.saved_query_snapshot = None;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.mode = Mode::Normal;
        self.visual_anchor = None;
        self.focus = Focus::Editor;
        self.completion_index = 0;
        self.persist_query_tab_session();
    }

    fn persist_query_tab_session(&mut self) {
        let Some(database_name) = self.database_name.as_deref() else {
            return;
        };
        let tabs = self
            .query_tabs
            .iter()
            .enumerate()
            .filter_map(|(index, tab)| {
                tab.saved_query_id
                    .map(|id| (id, index == self.active_query_tab))
            })
            .collect::<Vec<_>>();
        if let Err(error) = self.storage.save_tab_session(database_name, &tabs) {
            self.status_message = Some(format!("Could not save tab session: {error}"));
        }
    }

    fn restore_query_tab_session(&mut self, database_name: &str) {
        if self.restored_database.as_deref() == Some(database_name) {
            return;
        }
        self.restored_database = Some(database_name.to_owned());
        let Ok(mut restored) = self.storage.restore_tab_session(database_name) else {
            self.status_message = Some("Could not restore saved query tabs".into());
            return;
        };
        if restored.is_empty()
            && let Ok(saved) = self.storage.saved_queries(database_name)
            && let Some(most_recent) = saved.into_iter().next()
        {
            restored.push((most_recent, true));
        }
        self.sync_active_query_tab();
        let mut active = None;
        for (saved, is_active) in restored {
            let index = if let Some(index) = self
                .query_tabs
                .iter()
                .position(|tab| tab.saved_query_id == Some(saved.id))
            {
                index
            } else {
                let cursor = saved.sql.len();
                self.query_tabs.push(QueryTab {
                    preview_of: None,
                    query: saved.sql.clone(),
                    cursor,
                    saved_query_id: Some(saved.id),
                    name: Some(saved.name),
                    saved_snapshot: Some(saved.sql),
                    undo_stack: Vec::new(),
                    redo_stack: Vec::new(),
                });
                self.query_tabs.len() - 1
            };
            if is_active {
                active = Some(index);
            }
        }
        if let Some(index) = active {
            self.activate_query_tab(index);
        }
    }

    pub fn overlay_active(&self) -> bool {
        self.password_prompt.is_some()
            || self.cell_viewer.is_some()
            || self.result_filter_editing
            || self.finder.is_some()
            || self.save_dialog.is_some()
            || self.close_tab_dialog.is_some()
            || self.confirmation_dialog.is_some()
    }

    pub fn finder_matches(&self) -> Vec<usize> {
        struct Candidate {
            index: usize,
            label: String,
        }

        impl AsRef<str> for Candidate {
            fn as_ref(&self) -> &str {
                &self.label
            }
        }

        let Some(finder) = &self.finder else {
            return Vec::new();
        };
        if finder.input.trim().is_empty() {
            return (0..finder.items.len()).collect();
        }
        let candidates = finder
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| Candidate {
                index,
                label: item.search_text(),
            })
            .collect::<Vec<_>>();
        let mut matcher = Matcher::new(Config::DEFAULT);
        Pattern::new(
            &finder.input,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        )
        .match_list(candidates, &mut matcher)
        .into_iter()
        .map(|(candidate, _)| candidate.index)
        .collect()
    }

    /// Character positions in `text` that the finder query matched, for highlighting.
    pub fn finder_highlights(&self, text: &str) -> Vec<usize> {
        let Some(finder) = self
            .finder
            .as_ref()
            .filter(|finder| !finder.input.trim().is_empty())
        else {
            return Vec::new();
        };
        let mut matcher = Matcher::new(Config::DEFAULT);
        let mut buffer = Vec::new();
        let mut indices = Vec::new();
        Pattern::new(
            &finder.input,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        )
        .indices(
            nucleo_matcher::Utf32Str::new(text, &mut buffer),
            &mut matcher,
            &mut indices,
        );
        indices.sort_unstable();
        indices.dedup();
        indices.into_iter().map(|index| index as usize).collect()
    }

    fn save_query(&mut self) {
        if self.database_name.is_none() {
            self.status_message = Some("Connect to a database before saving a query".into());
            return;
        }
        if self.saved_query_id.is_none() {
            self.save_dialog = Some(SaveDialogState {
                input: self.saved_query_name.clone().unwrap_or_default(),
                save_as: false,
            });
            return;
        }
        self.persist_saved_query();
    }

    fn save_query_as(&mut self) {
        if self.database_name.is_none() {
            self.status_message = Some("Connect to a database before saving a query".into());
            return;
        }
        self.save_dialog = Some(SaveDialogState {
            input: String::new(),
            save_as: true,
        });
    }

    fn persist_saved_query(&mut self) {
        let Some(database_name) = self.database_name.as_deref() else {
            self.status_message = Some("Connect to a database before saving a query".into());
            return;
        };
        let Some(name) = self.saved_query_name.as_deref() else {
            return;
        };
        match self
            .storage
            .save_query(self.saved_query_id, database_name, name, &self.query)
        {
            Ok(saved) => {
                self.saved_query_id = Some(saved.id);
                self.saved_query_name = Some(saved.name.clone());
                self.saved_query_snapshot = Some(saved.sql.clone());
                self.sync_active_query_tab();
                self.persist_query_tab_session();
                self.status_message = Some(format!("Saved '{}'", saved.name));
            }
            Err(error) => self.status_message = Some(format!("Save failed: {error}")),
        }
    }

    fn open_finder(&mut self, kind: FinderKind) {
        let global_items = match kind {
            FinderKind::Commands => Some(Ok(palette_commands(self.keymap)
                .into_iter()
                .map(FinderItem::Command)
                .collect())),
            FinderKind::Connections => Some(
                self.storage
                    .connections()
                    .map(|items| items.into_iter().map(FinderItem::Connection).collect()),
            ),
            FinderKind::EditingStyle => Some(Ok(vec![
                FinderItem::EditingStyle(Keymap::Standard),
                FinderItem::EditingStyle(Keymap::Vim),
            ])),
            FinderKind::Theme => Some(Ok((0..crate::theme::THEMES.len())
                .map(|index| FinderItem::Theme {
                    index,
                    saved: index == crate::theme::index(),
                })
                .collect())),
            _ => None,
        };
        if let Some(loaded) = global_items {
            match loaded {
                Ok(items) => {
                    self.finder = Some(FinderState {
                        kind,
                        input: String::new(),
                        selected: 0,
                        items,
                    });
                }
                Err(error) => {
                    self.status_message = Some(format!("Could not open list: {error}"));
                }
            }
            return;
        }
        let Some(database_name) = self.database_name.as_deref() else {
            self.status_message = Some("Connect to a database first".into());
            return;
        };
        let loaded = match kind {
            FinderKind::SavedQueries => self
                .storage
                .saved_queries(database_name)
                .map(|items| items.into_iter().map(FinderItem::Saved).collect()),
            FinderKind::History => self
                .storage
                .history(database_name, 1_000)
                .map(|items| items.into_iter().map(FinderItem::History).collect()),
            FinderKind::Commands
            | FinderKind::Connections
            | FinderKind::EditingStyle
            | FinderKind::Theme => {
                unreachable!("handled above")
            }
            FinderKind::Tables => Ok::<Vec<_>, anyhow::Error>(
                self.catalog
                    .schemas
                    .iter()
                    .flat_map(|schema| {
                        schema.tables.iter().map(|table| FinderItem::Table {
                            schema: schema.name.clone(),
                            table: table.clone(),
                        })
                    })
                    .collect(),
            ),
        };
        match loaded {
            Ok(items) => {
                self.finder = Some(FinderState {
                    kind,
                    input: String::new(),
                    selected: 0,
                    items,
                });
            }
            Err(error) => self.status_message = Some(format!("Could not open finder: {error}")),
        }
    }

    /// Adds `text` on its own lines after the statement under the cursor, cursor on its start.
    fn insert_below_statement(&mut self, text: &str) {
        self.record_edit();
        let statement = crate::sql::statement::current(&self.query, self.cursor);
        let start = (statement.as_ptr() as usize).saturating_sub(self.query.as_ptr() as usize);
        let end = (start + statement.len()).min(self.query.len());
        let at = self.query[end..]
            .find('\n')
            .map_or(self.query.len(), |offset| end + offset);
        self.query.insert_str(at, &format!("\n\n{text}"));
        self.cursor = at + 2;
        self.focus = Focus::Editor;
        self.mode = Mode::Normal;
        self.sync_keymap_mode();
    }

    fn overlay_insert(&mut self, character: char) {
        if let Some(viewer) = &mut self.cell_viewer {
            match character {
                'j' => viewer.scroll = viewer.scroll.saturating_add(1),
                'k' => viewer.scroll = viewer.scroll.saturating_sub(1),
                'y' => {
                    let raw = results::display(&viewer.raw).to_owned();
                    self.finish_yank(&raw, "cell");
                }
                'f' if viewer.plan.is_some() => {
                    let fixes = viewer.plan.as_ref().map(crate::plan::PlanReport::fixes);
                    match fixes {
                        Some(fixes) if !fixes.is_empty() => {
                            self.finish_yank(&fixes.join("\n"), "suggested fixes")
                        }
                        _ => self.status_message = Some("This plan has no suggested fixes".into()),
                    }
                }
                'a' if viewer.plan.is_some() => {
                    let fixes = viewer.plan.as_ref().map(crate::plan::PlanReport::fixes);
                    match fixes {
                        Some(fixes) if !fixes.is_empty() => {
                            self.cell_viewer = None;
                            self.insert_below_statement(&fixes.join("\n"));
                            self.status_message = Some(
                                "Suggested fix added below the query · review it, then Space r"
                                    .into(),
                            );
                        }
                        _ => self.status_message = Some("This plan has no suggested fixes".into()),
                    }
                }
                'q' => self.cell_viewer = None,
                _ => {}
            }
            return;
        }
        if self.result_filter_editing {
            self.result_filter.push(character);
            self.apply_result_view();
            return;
        }
        if let Some(prompt) = &mut self.password_prompt {
            prompt.input.push(character);
            return;
        }
        if self.close_tab_dialog.is_some() {
            match character.to_ascii_lowercase() {
                'y' => self.confirm_close_query_tab(),
                'n' => self.close_tab_dialog = None,
                _ => {}
            }
        } else if let Some(dialog) = &mut self.save_dialog {
            dialog.input.push(character);
        } else if let Some(finder) = &mut self.finder {
            finder.input.push(character);
            finder.selected = 0;
        }
    }

    fn overlay_clear(&mut self) {
        if self.result_filter_editing {
            self.result_filter.clear();
            self.apply_result_view();
        } else if let Some(prompt) = &mut self.password_prompt {
            prompt.input.clear();
        } else if let Some(dialog) = &mut self.save_dialog {
            dialog.input.clear();
        } else if let Some(finder) = &mut self.finder {
            finder.input.clear();
            finder.selected = 0;
        }
    }

    fn overlay_backspace(&mut self) {
        if self.result_filter_editing {
            self.result_filter.pop();
            self.apply_result_view();
            return;
        }
        if let Some(prompt) = &mut self.password_prompt {
            prompt.input.pop();
            return;
        }
        if let Some(dialog) = &mut self.save_dialog {
            dialog.input.pop();
        } else if let Some(finder) = &mut self.finder {
            finder.input.pop();
            finder.selected = 0;
        }
    }

    fn overlay_move(&mut self, direction: i32) {
        if let Some(viewer) = &mut self.cell_viewer {
            viewer.scroll = if direction > 0 {
                viewer.scroll.saturating_add(1)
            } else {
                viewer.scroll.saturating_sub(1)
            };
            return;
        }
        let count = self.finder_matches().len();
        let Some(finder) = &mut self.finder else {
            return;
        };
        if count == 0 {
            finder.selected = 0;
        } else if direction > 0 {
            finder.selected = (finder.selected + 1) % count;
        } else {
            finder.selected = finder.selected.checked_sub(1).unwrap_or(count - 1);
        }
    }

    async fn overlay_accept(&mut self) {
        if self.cell_viewer.take().is_some() {
            return;
        }
        if self.result_filter_editing {
            self.result_filter_editing = false;
            return;
        }
        if let Some(prompt) = self.password_prompt.take() {
            self.connect_with_password(prompt.connection, Some(prompt.input))
                .await;
            return;
        }
        if let Some(finder) = &self.finder
            && finder.kind == FinderKind::Connections
            && looks_like_connection_string(&finder.input)
        {
            let input = finder.input.trim().to_owned();
            self.finder = None;
            self.connect(input).await;
            return;
        }
        if self.close_tab_dialog.is_some() {
            self.close_tab_dialog = None;
            return;
        }
        if let Some(dialog) = self.save_dialog.take() {
            let name = dialog.input.trim().to_owned();
            if name.is_empty() {
                self.status_message = Some("Query name cannot be empty".into());
                self.save_dialog = Some(dialog);
                return;
            }
            if dialog.save_as {
                self.saved_query_id = None;
            }
            self.saved_query_name = Some(name);
            self.persist_saved_query();
            return;
        }
        let matches = self.finder_matches();
        let Some(finder) = self.finder.take() else {
            return;
        };
        let Some(index) = matches.get(finder.selected).copied() else {
            return;
        };
        let item = finder.items[index].clone();
        self.inspector = None;
        self.inspector_loading = false;
        self.error = None;
        match item {
            FinderItem::Saved(saved) => {
                self.open_saved_query_tab(saved);
            }
            FinderItem::History(entry) => {
                let matching_saved = self.database_name.as_deref().and_then(|database_name| {
                    self.storage
                        .saved_queries(database_name)
                        .ok()?
                        .into_iter()
                        .find(|saved| saved.sql.trim_end() == entry.sql.trim_end())
                });
                if let Some(saved) = matching_saved {
                    self.open_saved_query_tab(saved);
                } else {
                    self.open_scratch_tab(entry.sql);
                    self.status_message = Some("Opened history in a new scratch tab".into());
                }
            }
            FinderItem::Table { schema, table } => self.inspect_table(schema, table).await,
            FinderItem::Command(command) => Box::pin(self.update(command.action)).await,
            FinderItem::Connection(connection) => self.connect(connection.connection).await,
            FinderItem::Theme { index, .. } => {
                self.theme_before = None;
                crate::theme::set(index);
                let name = crate::theme::THEMES[index].name;
                self.status_message = Some(match self.storage.set_setting("ui.theme", name) {
                    Ok(()) => format!("Theme: {name}"),
                    Err(error) => format!("Theme: {name} (not saved: {error})"),
                });
            }
            FinderItem::EditingStyle(keymap) => {
                self.set_keymap(keymap);
                if self.connection == ConnectionState::Disconnected
                    && self.last_connection_url.is_none()
                {
                    self.open_finder(FinderKind::Connections);
                }
            }
        }
    }

    /// While the theme picker is open, the selected theme is drawn live.
    fn preview_theme(&mut self) {
        let Some(finder) = self
            .finder
            .as_ref()
            .filter(|finder| finder.kind == FinderKind::Theme)
        else {
            return;
        };
        let matches = self.finder_matches();
        if let Some(FinderItem::Theme { index, .. }) = matches
            .get(finder.selected)
            .and_then(|position| finder.items.get(*position))
        {
            crate::theme::set(*index);
        }
    }

    fn overlay_delete(&mut self) {
        let matches = self.finder_matches();
        let Some(finder) = &self.finder else {
            return;
        };
        if finder.kind != FinderKind::Connections {
            return;
        }
        let Some(FinderItem::Connection(connection)) = matches
            .get(finder.selected)
            .and_then(|index| finder.items.get(*index))
            .cloned()
        else {
            return;
        };
        if self.storage.forget_connection(connection.id).is_ok() {
            self.status_message = Some(format!("Removed saved connection {}", connection.name));
            self.open_finder(FinderKind::Connections);
        }
    }

    fn selected_explorer_table(&self) -> Option<(String, String)> {
        self.explorer_entries()
            .get(self.explorer_selection)
            .and_then(|entry| table_from_entry_id(&entry.id))
    }

    async fn inspect_table(&mut self, schema: String, table: String) {
        self.inspector_loading = true;
        self.inspector = None;
        self.inspector_section = InspectorSection::Columns;
        self.focus = Focus::Results;
        if self.database.inspect_table(schema, table).await.is_err() {
            self.inspector_loading = false;
            self.error = Some("database worker is unavailable".into());
        }
    }

    /// Shows a table's first rows in a reusable preview tab, like opening a file in an editor.
    async fn preview_table(&mut self, schema: &str, table: &str) {
        if self.connection != ConnectionState::Connected {
            self.status_message = Some("Connect to PostgreSQL before previewing a table".into());
            return;
        }
        if self.query_running {
            self.status_message = Some("A query is already running; wait before previewing".into());
            return;
        }
        let query = format!(
            "SELECT *\nFROM {}.{}\nLIMIT 100;",
            quote_identifier(schema),
            quote_identifier(table)
        );
        self.inspector = None;
        self.inspector_loading = false;
        self.sync_active_query_tab();
        let reusable = self
            .query_tabs
            .iter()
            .position(|tab| tab.preview_of.as_deref() == Some(tab.query.as_str()));
        match reusable {
            Some(index) => {
                self.activate_query_tab(index);
                self.query = query.clone();
                self.cursor = 0;
                self.query_tabs[index].preview_of = Some(query.clone());
            }
            None => {
                self.open_scratch_tab(query.clone());
                let index = self.active_query_tab;
                self.query_tabs[index].preview_of = Some(query.clone());
            }
        }
        self.sync_active_query_tab();
        self.error = None;
        self.execute_statement(query).await;
        self.focus = Focus::Results;
    }

    pub fn explorer_entries(&self) -> Vec<ExplorerEntry> {
        let mut entries = Vec::new();
        let database_open = self.explorer_open.contains("database");
        entries.push(ExplorerEntry {
            id: "database".into(),
            label: self
                .database_name
                .clone()
                .unwrap_or_else(|| "database".into()),
            depth: 0,
            expandable: true,
            open: database_open,
        });
        if !database_open {
            return entries;
        }
        for schema in &self.catalog.schemas {
            let schema_id = format!("schema:{}", schema.name);
            let schema_open = self.explorer_open.contains(&schema_id);
            entries.push(ExplorerEntry {
                id: schema_id.clone(),
                label: schema.name.clone(),
                depth: 1,
                expandable: true,
                open: schema_open,
            });
            if !schema_open {
                continue;
            }
            add_category(
                &mut entries,
                &self.explorer_open,
                &schema_id,
                "Tables",
                &schema.tables,
            );
            add_category(
                &mut entries,
                &self.explorer_open,
                &schema_id,
                "Views",
                &schema.views,
            );
            add_category(
                &mut entries,
                &self.explorer_open,
                &schema_id,
                "Functions",
                &schema.functions,
            );
        }
        entries
    }

    fn backspace(&mut self) {
        if let Some((index, character)) = self.query[..self.cursor].char_indices().next_back() {
            // Deleting an opener of an empty pair, `(|)`, removes its closer too.
            let next = self.query[self.cursor..].chars().next();
            let end = match (character, next) {
                ('(', Some(')')) | ('[', Some(']')) | ('\'', Some('\'')) | ('"', Some('"')) => {
                    self.cursor + 1
                }
                _ => self.cursor,
            };
            self.query.drain(index..end);
            self.cursor = index;
            self.completion_index = 0;
        }
    }

    fn line_start(&self) -> usize {
        self.query[..self.cursor]
            .rfind('\n')
            .map_or(0, |position| position + 1)
    }

    fn line_end(&self) -> usize {
        self.query[self.cursor..]
            .find('\n')
            .map_or(self.query.len(), |offset| self.cursor + offset)
    }

    fn move_word_forward(&mut self) {
        let mut seen_word = false;
        for (offset, character) in self.query[self.cursor..].char_indices() {
            if is_word(character) {
                if seen_word {
                    self.cursor += offset;
                    return;
                }
            } else if offset > 0 {
                seen_word = true;
            }
        }
        self.cursor = self.query.len();
    }

    fn move_word_backward(&mut self) {
        let chars = self.query[..self.cursor].char_indices().collect::<Vec<_>>();
        let mut found_word = false;
        for &(index, character) in chars.iter().rev() {
            if is_word(character) {
                found_word = true;
                self.cursor = index;
            } else if found_word {
                return;
            }
        }
    }

    fn move_word_end(&mut self) {
        let mut in_word = false;
        let mut last_word = self.cursor;
        for (offset, character) in self.query[self.cursor..].char_indices() {
            if is_word(character) {
                in_word = true;
                last_word = self.cursor + offset + character.len_utf8();
            } else if in_word {
                self.cursor = last_word;
                return;
            }
        }
        self.cursor = last_word;
    }

    fn move_left(&mut self) {
        if let Some((index, _)) = self.query[..self.cursor].char_indices().next_back() {
            self.cursor = index;
        }
    }

    fn move_right(&mut self) {
        if let Some(character) = self.query[self.cursor..].chars().next() {
            self.cursor += character.len_utf8();
        }
    }

    /// Types `character`: closes brackets and quotes, and types over a closer that is already
    /// there, so `(` then `)` gives `()` with the cursor after it.
    fn insert_typed(&mut self, character: char) {
        let previous = self.query[..self.cursor].chars().next_back();
        let next = self.query[self.cursor..].chars().next();
        if matches!(character, ')' | ']' | '\'' | '"') && next == Some(character) {
            self.cursor += 1;
            return;
        }
        self.query.insert(self.cursor, character);
        self.cursor += character.len_utf8();
        let free_after = next.is_none_or(|next| next.is_whitespace() || ")],;".contains(next));
        let closer = match character {
            '(' if free_after => Some(')'),
            '[' if free_after => Some(']'),
            // Not after a word: `O'Reilly` and `E'…` stay as typed.
            '\'' | '"' if free_after && previous.is_none_or(|previous| !is_word(previous)) => {
                Some(character)
            }
            _ => None,
        };
        if let Some(closer) = closer {
            self.query.insert(self.cursor, closer);
        }
    }

    /// The indentation for a line opened below the cursor's line: the same, plus one level
    /// after an opening bracket.
    fn indent_for_new_line(&self) -> String {
        let line_start = self.line_start();
        let mut indent = leading_whitespace(&self.query[line_start..]).to_owned();
        if self.query[line_start..self.cursor]
            .trim_end()
            .ends_with('(')
        {
            indent.push_str("    ");
        }
        indent
    }

    /// Comments out the cursor's line (or the selected lines) with `-- `, or uncomments them
    /// when every non-blank one is already commented.
    fn toggle_comment(&mut self) {
        let (from, to) = self
            .visual_selection_range()
            .map_or((self.cursor, self.cursor), |range| {
                (range.start, range.end.saturating_sub(1).max(range.start))
            });
        let start = self.query[..from]
            .rfind('\n')
            .map_or(0, |position| position + 1);
        let end = self.query[to..]
            .find('\n')
            .map_or(self.query.len(), |offset| to + offset);
        let block = &self.query[start..end];
        let lines = block.split('\n').collect::<Vec<_>>();
        let filled = lines.iter().filter(|line| !line.trim().is_empty());
        let uncomment = filled.clone().count() > 0
            && filled
                .clone()
                .all(|line| line.trim_start().starts_with("--"));
        let indent = filled
            .map(|line| leading_whitespace(line).len())
            .min()
            .unwrap_or(0);
        let mut cursor_shift: isize = 0;
        let cursor_line = self.query[start..self.cursor.max(start)]
            .matches('\n')
            .count();
        let changed = lines
            .iter()
            .enumerate()
            .map(|(index, line)| {
                let (new, shift) = if line.trim().is_empty() {
                    ((*line).to_owned(), 0)
                } else if uncomment {
                    let at = leading_whitespace(line).len();
                    let rest = &line[at + 2..];
                    let removed = if rest.starts_with(' ') { 3 } else { 2 };
                    (
                        format!("{}{}", &line[..at], &line[at + removed..]),
                        -(removed as isize),
                    )
                } else {
                    (format!("{}-- {}", &line[..indent], &line[indent..]), 3)
                };
                if index == cursor_line {
                    cursor_shift = shift;
                }
                new
            })
            .collect::<Vec<_>>()
            .join("\n");
        self.query.replace_range(start..end, &changed);
        let line_start = self.line_start_at(self.cursor.min(self.query.len()));
        self.cursor = (self.cursor as isize + cursor_shift)
            .max(line_start as isize)
            .min(self.query.len() as isize) as usize;
        while !self.query.is_char_boundary(self.cursor) {
            self.cursor -= 1;
        }
        self.visual_anchor = None;
        if self.mode == Mode::Visual {
            self.mode = Mode::Normal;
        }
    }

    /// The byte range a motion covers from the cursor, and whether it is whole lines.
    fn motion_range(&mut self, operator: Operator, motion: Motion) -> Option<(usize, usize, bool)> {
        let cursor = self.cursor;
        let (line_start, line_end) = (self.line_start(), self.line_end());
        let jump = |app: &mut Self, step: fn(&mut Self)| {
            step(app);
            std::mem::replace(&mut app.cursor, cursor)
        };
        let range = match motion {
            Motion::Line => (line_start, line_end, true),
            Motion::ToEnd => (line_start, self.query.len(), true),
            Motion::ToStart => (0, line_end, true),
            Motion::LineEnd => (cursor, line_end, false),
            Motion::LineStart => (line_start, cursor, false),
            Motion::WordBackward => (jump(self, Self::move_word_backward), cursor, false),
            // Like vim, `cw` changes to the end of the word rather than eating the space after.
            Motion::WordEnd => (cursor, jump(self, Self::move_word_end).max(cursor), false),
            Motion::WordForward if operator == Operator::Change => {
                (cursor, jump(self, Self::move_word_end).max(cursor), false)
            }
            Motion::WordForward => {
                let end = jump(self, Self::move_word_forward);
                // `dw` on a line's last word stops at the line end instead of joining lines.
                let end = if cursor < line_end {
                    end.min(line_end)
                } else {
                    end
                };
                (cursor, end, false)
            }
            Motion::InnerWord | Motion::AWord => {
                let (mut start, mut end) = word_around(&self.query, cursor, line_start, line_end);
                if motion == Motion::AWord {
                    let after = self.query[end..line_end]
                        .find(|character: char| character != ' ')
                        .map_or(line_end, |offset| end + offset);
                    if after > end {
                        end = after;
                    } else {
                        start =
                            self.query[line_start..start].trim_end_matches(' ').len() + line_start;
                    }
                }
                (start, end, false)
            }
        };
        (range.0 < range.1 || range.2).then_some(range)
    }

    /// Applies a vim operator: delete, change, or yank over `motion`, filling the register.
    fn operate(&mut self, operator: Operator, motion: Motion) {
        let Some((start, end, linewise)) = self.motion_range(operator, motion) else {
            return;
        };
        let text = &self.query[start..end];
        let lines = text.matches('\n').count() + 1;
        self.register = Some((
            if linewise {
                format!("{text}\n")
            } else {
                text.to_owned()
            },
            linewise,
        ));
        match operator {
            Operator::Yank => {
                let copied = self
                    .register
                    .clone()
                    .map(|(text, _)| text)
                    .unwrap_or_default();
                if matches!(
                    motion,
                    Motion::WordBackward | Motion::LineStart | Motion::ToStart
                ) {
                    self.cursor = start;
                }
                self.finish_yank(
                    &copied,
                    &if linewise {
                        format!("{lines} line{}", if lines == 1 { "" } else { "s" })
                    } else {
                        "text".into()
                    },
                );
            }
            Operator::Delete if linewise => {
                self.record_edit();
                // Take the line break too: the one after, or for the last line the one before.
                let (from, to) = if end < self.query.len() {
                    (start, end + 1)
                } else {
                    (start.saturating_sub(1), end)
                };
                self.query.drain(from..to);
                self.cursor = from.min(self.query.len());
                if from > 0 && from == self.query.len() {
                    self.cursor = self.line_start_at(from);
                }
                let line_start = self.line_start_at(self.cursor);
                self.cursor = line_start + leading_whitespace(&self.query[line_start..]).len();
            }
            Operator::Delete => {
                self.record_edit();
                self.query.drain(start..end);
                self.cursor = start;
            }
            Operator::Change => {
                self.record_edit();
                let indent = if linewise {
                    leading_whitespace(&self.query[start..]).to_owned()
                } else {
                    String::new()
                };
                self.query.replace_range(start..end, &indent);
                self.cursor = start + indent.len();
                self.focus = Focus::Editor;
                self.mode = Mode::Insert;
            }
        }
        self.completion_index = 0;
    }

    /// `p` / `P`: puts the register after or before the cursor (below or above for lines).
    fn paste_register(&mut self, after: bool) {
        let Some((text, linewise)) = self.register.clone() else {
            self.status_message =
                Some("Nothing to paste yet · yank with yy, yw, or y in VISUAL".into());
            return;
        };
        self.record_edit();
        if linewise {
            let body = text.strip_suffix('\n').unwrap_or(&text);
            if after {
                let at = self.line_end();
                self.query.insert_str(at, &format!("\n{body}"));
                self.cursor = at + 1;
            } else {
                let at = self.line_start();
                self.query.insert_str(at, &format!("{body}\n"));
                self.cursor = at;
            }
            self.cursor += leading_whitespace(&self.query[self.cursor..]).len();
        } else {
            let at = match self.query[self.cursor..].chars().next() {
                Some(character) if after && character != '\n' => self.cursor + character.len_utf8(),
                _ => self.cursor,
            };
            self.query.insert_str(at, &text);
            // The cursor rests on the last pasted character.
            self.cursor = at + text.len();
            if let Some((index, _)) = self.query[..self.cursor].char_indices().next_back() {
                self.cursor = index.max(at);
            }
        }
        self.completion_index = 0;
    }

    /// Reformats the statement under the cursor with consistent line breaks and indentation.
    fn format_statement(&mut self) {
        let statement = crate::sql::statement::current(&self.query, self.cursor);
        if statement.is_empty() {
            self.status_message = Some("No statement under the cursor to format".into());
            return;
        }
        let start = (statement.as_ptr() as usize) - (self.query.as_ptr() as usize);
        let end = start + statement.len();
        match crate::sql::format::statement(statement) {
            Ok(formatted) => {
                if formatted != statement {
                    self.record_edit();
                    self.query.replace_range(start..end, &formatted);
                }
                self.cursor = start;
                self.status_message = Some("Formatted the statement".into());
            }
            Err(reason) => self.status_message = Some(format!("Not formatted: {reason}")),
        }
    }

    fn line_start_at(&self, position: usize) -> usize {
        self.query[..position]
            .rfind('\n')
            .map_or(0, |found| found + 1)
    }

    fn move_vertical(&mut self, direction: i32) {
        let before = &self.query[..self.cursor];
        let line_start = before.rfind('\n').map_or(0, |position| position + 1);
        let column = *self
            .preferred_column
            .get_or_insert_with(|| before[line_start..].chars().count());

        if direction < 0 {
            if line_start == 0 {
                return;
            }
            let previous_end = line_start - 1;
            let previous_start = self.query[..previous_end].rfind('\n').map_or(0, |p| p + 1);
            self.cursor = byte_at_column(
                &self.query[previous_start..previous_end],
                previous_start,
                column,
            );
        } else {
            let Some(next_start) = self.query[self.cursor..]
                .find('\n')
                .map(|p| self.cursor + p + 1)
            else {
                return;
            };
            let next_end = self.query[next_start..]
                .find('\n')
                .map_or(self.query.len(), |p| next_start + p);
            self.cursor = byte_at_column(&self.query[next_start..next_end], next_start, column);
        }
    }

    fn record_edit(&mut self) {
        const MAX_UNDO_STEPS: usize = 1_000;
        if self.undo_stack.len() == MAX_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(EditSnapshot {
            query: self.query.clone(),
            cursor: self.cursor,
        });
        self.redo_stack.clear();
    }

    fn undo(&mut self) {
        let Some(snapshot) = self.undo_stack.pop() else {
            self.status_message = Some("Already at oldest change".into());
            return;
        };
        self.redo_stack.push(EditSnapshot {
            query: self.query.clone(),
            cursor: self.cursor,
        });
        self.query = snapshot.query;
        self.cursor = snapshot.cursor.min(self.query.len());
        self.completion_index = 0;
        self.status_message = Some("Undid change".into());
    }

    fn redo(&mut self) {
        let Some(snapshot) = self.redo_stack.pop() else {
            self.status_message = Some("Already at newest change".into());
            return;
        };
        self.undo_stack.push(EditSnapshot {
            query: self.query.clone(),
            cursor: self.cursor,
        });
        self.query = snapshot.query;
        self.cursor = snapshot.cursor.min(self.query.len());
        self.completion_index = 0;
        self.status_message = Some("Redid change".into());
    }

    pub fn visual_selection_range(&self) -> Option<std::ops::Range<usize>> {
        let anchor = self.visual_anchor?;
        if self.query.is_empty() {
            return None;
        }
        let start = anchor.min(self.cursor).min(self.query.len());
        if start == self.query.len() {
            return None;
        }
        let current = anchor.max(self.cursor).min(self.query.len());
        let end = if current < self.query.len() {
            current + self.query[current..].chars().next()?.len_utf8()
        } else {
            self.query.len()
        };
        (start < end).then_some(start..end)
    }

    fn delete_visual_selection(&mut self) {
        let Some(range) = self.visual_selection_range() else {
            self.mode = Mode::Normal;
            self.visual_anchor = None;
            return;
        };
        self.record_edit();
        self.register = Some((self.query[range.clone()].to_owned(), false));
        self.query.replace_range(range.clone(), "");
        self.cursor = range.start.min(self.query.len());
        self.mode = Mode::Normal;
        self.visual_anchor = None;
        self.completion_index = 0;
        self.status_message = Some("Deleted selection".into());
    }

    fn yank_visual_selection(&mut self) {
        let Some(range) = self.visual_selection_range() else {
            self.mode = Mode::Normal;
            self.visual_anchor = None;
            return;
        };
        let value = self.query[range.clone()].to_owned();
        self.register = Some((value.clone(), false));
        self.cursor = range.start;
        self.mode = Mode::Normal;
        self.visual_anchor = None;
        self.finish_yank(&value, "selection");
    }

    async fn execute_statement(&mut self, statement: String) {
        self.inspector = None;
        self.inspector_loading = false;
        self.status_message = None;
        self.error = None;
        self.result = None;
        self.result_row = 0;
        self.result_column = 0;
        self.query_running = true;
        // Focus stays put: the usual loop is edit, run, edit. Ctrl-J or 3 reaches the results.
        self.running_statement = Some(statement.trim().to_owned());
        if self.database.execute(statement).await.is_err() {
            self.query_running = false;
            self.running_statement = None;
            self.error = Some("database worker is unavailable".into());
        }
    }

    /// Plans the statement under the cursor and shows a readable report with findings.
    /// `analyze` also runs it, so it is allowed only for statements that just read.
    async fn explain(&mut self, analyze: bool) {
        let statement = crate::sql::statement::current(&self.query, self.cursor).trim();
        if self.connection != ConnectionState::Connected {
            self.error = Some("connect to PostgreSQL before explaining a query".into());
        } else if self.query_running {
            self.error = Some("a query is already running".into());
        } else if statement.is_empty() {
            self.error = Some("no SQL statement under the cursor".into());
        } else if analyze && !crate::sql::statement::only_reads(statement) {
            self.error = Some(
                "EXPLAIN ANALYZE executes the statement, so Mantra only runs it for reads \
                 — use F7 to plan a write without running it"
                    .into(),
            );
            self.focus = Focus::Results;
        } else {
            // Plain EXPLAIN only plans; it never runs the statement, so writes are safe.
            let explain = format!(
                "EXPLAIN (FORMAT JSON, VERBOSE{}) {}",
                if analyze { ", ANALYZE, BUFFERS" } else { "" },
                at_buffer_position(&self.query, self.cursor).trim_start()
            );
            self.execute_statement(explain).await;
            self.explaining = self.query_running;
        }
    }

    /// Runs a psql-style backslash command such as `\dt` or `\d users`.
    async fn run_meta_command(
        &mut self,
        typed: &str,
        meta: Result<crate::sql::meta::Meta, String>,
    ) {
        use crate::sql::meta::Meta;
        match meta {
            Ok(Meta::Sql(sql)) => {
                self.execute_statement(sql).await;
                // History shows what was typed, not the generated catalog query.
                if self.running_statement.is_some() {
                    self.running_statement = Some(typed.lines().next().unwrap_or(typed).into());
                }
            }
            Ok(Meta::Describe { schema, table }) => {
                let schema = schema.or_else(|| {
                    self.catalog
                        .schemas
                        .iter()
                        .find(|candidate| {
                            candidate.tables.contains(&table) || candidate.views.contains(&table)
                        })
                        .map(|candidate| candidate.name.clone())
                });
                match schema {
                    Some(schema) => self.inspect_table(schema, table).await,
                    None => {
                        self.error = Some(format!("Did not find a relation named \"{table}\""));
                        self.focus = Focus::Results;
                    }
                }
            }
            Ok(Meta::Quit) => self.should_quit = true,
            Err(message) => {
                self.inspector = None;
                self.result = None;
                self.error = Some(message);
                self.focus = Focus::Results;
            }
        }
    }

    async fn execute_transaction(&mut self, script: String) {
        self.inspector = None;
        self.inspector_loading = false;
        self.status_message = None;
        self.error = None;
        self.result = None;
        self.result_row = 0;
        self.result_column = 0;
        self.query_running = true;
        self.running_statement = Some(script.clone());
        if self.database.execute_transaction(script).await.is_err() {
            self.query_running = false;
            self.running_statement = None;
            self.error = Some("database worker is unavailable".into());
        }
    }

    fn update_sql_for_selected_cell(&self) -> Result<String, String> {
        let (source, row) = self.selected_result_target()?;
        let value = row
            .get(self.result_column)
            .ok_or_else(|| "Selected result cell is unavailable".to_owned())?;
        Ok(format!(
            "UPDATE {}.{}\nSET {} = {}\nWHERE {};",
            quote_identifier(&source.schema),
            quote_identifier(&source.table),
            quote_identifier(&source.column),
            sql_value(value),
            primary_key_predicate(source, row)?,
        ))
    }

    fn delete_sql_for_selected_row(&self) -> Result<String, String> {
        let (source, row) = self.selected_result_target()?;
        Ok(format!(
            "DELETE FROM {}.{}\nWHERE {};",
            quote_identifier(&source.schema),
            quote_identifier(&source.table),
            primary_key_predicate(source, row)?,
        ))
    }

    fn selected_result_target(
        &self,
    ) -> Result<(&crate::database::ResultColumnSource, &[String]), String> {
        if self.inspector.is_some() || self.inspector_loading {
            return Err("Press p to preview table rows before editing or deleting".into());
        }
        let result = self
            .result
            .as_ref()
            .ok_or_else(|| "No query result is available".to_owned())?;
        let row = result
            .rows
            .get(self.result_row)
            .ok_or_else(|| "Selected result row is unavailable".to_owned())?;
        let source = result
            .sources
            .get(self.result_column)
            .and_then(Option::as_ref)
            .ok_or_else(|| {
                "Cannot identify this cell's source table and complete primary key".to_owned()
            })?;
        Ok((source, row))
    }

    /// A plan report is one document, so every result copy key copies all of it.
    fn yank_report(&mut self) -> bool {
        let Some(report) = &self.result_report else {
            return false;
        };
        if self.error.is_some() || self.inspector.is_some() {
            return false;
        }
        let text = report.text().join("\n");
        self.finish_yank(&text, "query plan report");
        true
    }

    /// Opens the formatted window for a plan report shown in the result grid.
    fn open_report_viewer(&mut self) -> bool {
        let Some(report) = &self.result_report else {
            return false;
        };
        if self.inspector.is_some() {
            return false;
        }
        let text = report.text().join("\n");
        self.cell_viewer = Some(CellViewer {
            title: "Query plan".into(),
            raw: text.clone(),
            value: text,
            scroll: 0,
            plan: Some(report.clone()),
        });
        true
    }

    fn yank_result_cell(&mut self) {
        if self.yank_report() {
            return;
        }
        if let Some(error) = self.error.clone() {
            self.finish_yank(&error, "PostgreSQL error");
            return;
        }
        if self.inspector.is_some() {
            self.status_message =
                Some("Table Inspector: press yy for schema or ya for AI prompt".into());
            return;
        }
        let Some(value) = self
            .result
            .as_ref()
            .and_then(|result| result.rows.get(self.result_row))
            .and_then(|row| row.get(self.result_column))
            .map(|cell| results::display(cell).to_owned())
        else {
            self.status_message = Some("No result cell to copy".into());
            return;
        };
        self.finish_yank(&value, "cell");
    }

    fn yank_result_row(&mut self) {
        if self.yank_report() {
            return;
        }
        if let Some(error) = self.error.clone() {
            self.finish_yank(&error, "PostgreSQL error");
            return;
        }
        if let Some(details) = &self.inspector {
            let value = table_markdown(details);
            self.finish_yank(
                &value,
                &format!("{}.{} schema", details.schema, details.name),
            );
            return;
        }
        let Some(row) = self
            .result
            .as_ref()
            .and_then(|result| result.rows.get(self.result_row))
        else {
            self.status_message = Some("No result row to copy".into());
            return;
        };
        let value = row
            .iter()
            .map(|cell| results::display(cell))
            .collect::<Vec<_>>()
            .join("\t");
        self.finish_yank(&value, "row as TSV");
    }

    fn yank_table_ai_prompt(&mut self) {
        if self.yank_report() {
            return;
        }
        let Some(details) = &self.inspector else {
            // Outside the Table Inspector, `ya` copies every visible row.
            self.export_results(ExportFormat::Tsv, ExportTarget::Clipboard);
            return;
        };
        let value = table_ai_prompt(details);
        self.finish_yank(
            &value,
            &format!("{}.{} AI schema prompt", details.schema, details.name),
        );
    }

    fn yank_result_column(&mut self) {
        if self.yank_report() {
            return;
        }
        let Some(result) = self.result.as_ref().filter(|_| self.inspector.is_none()) else {
            self.status_message = Some("No result column to copy".into());
            return;
        };
        let Some(name) = result.columns.get(self.result_column).cloned() else {
            self.status_message = Some("No result column to copy".into());
            return;
        };
        let values = result
            .rows
            .iter()
            .filter_map(|row| row.get(self.result_column))
            .map(|cell| results::display(cell))
            .collect::<Vec<_>>();
        let count = values.len();
        let value = values.join("\n");
        self.finish_yank(&value, &format!("{name} column ({count} values)"));
    }

    /// Shows the selected row as one `column: value` line per column, for wide tables.
    fn open_record_viewer(&mut self) {
        if self.open_report_viewer() {
            return;
        }
        if self.inspector.is_some() {
            return;
        }
        let Some(result) = &self.result else {
            return;
        };
        let Some(row) = result.rows.get(self.result_row) else {
            return;
        };
        let width = result
            .columns
            .iter()
            .map(|column| column.chars().count())
            .max()
            .unwrap_or(0);
        let value = result
            .columns
            .iter()
            .zip(row)
            .map(|(column, cell)| {
                let cell = results::on_screen(cell).replace('\n', "\n  ");
                format!("{column:>width$} │ {cell}")
            })
            .collect::<Vec<_>>()
            .join("\n");
        self.cell_viewer = Some(CellViewer {
            title: format!("Row {} of {}", self.result_row + 1, result.rows.len()),
            raw: value.clone(),
            value,
            scroll: 0,
            plan: None,
        });
    }

    /// Replaces the result grid with a fresh, unsorted, unfiltered result.
    fn show_result(&mut self, result: QueryResult) {
        self.result_all_rows = result.rows.clone();
        self.result_total_rows = result.rows.len();
        self.result_sort = None;
        self.result_filter.clear();
        self.result_filter_editing = false;
        self.result = Some(result);
        self.result_report = None;
        self.result_row = 0;
        self.result_column = 0;
        self.error = None;
    }

    /// Re-derives the visible rows from the unfiltered result.
    fn apply_result_view(&mut self) {
        let Some(result) = &mut self.result else {
            return;
        };
        result.rows = results::view(&self.result_all_rows, &self.result_filter, self.result_sort);
        self.result_row = self.result_row.min(result.rows.len().saturating_sub(1));
    }

    fn cycle_result_sort(&mut self) {
        if self.inspector.is_some() {
            return;
        }
        let Some(result) = &self.result else {
            return;
        };
        if result.columns.is_empty() {
            return;
        }
        let column = self.result_column;
        self.result_sort = match self.result_sort {
            Some((current, SortDirection::Ascending)) if current == column => {
                Some((column, SortDirection::Descending))
            }
            Some((current, SortDirection::Descending)) if current == column => None,
            _ => Some((column, SortDirection::Ascending)),
        };
        let name = result.columns[column].clone();
        self.status_message = Some(match self.result_sort {
            Some((_, SortDirection::Ascending)) => format!("Sorted by {name} ascending"),
            Some((_, SortDirection::Descending)) => format!("Sorted by {name} descending"),
            None => "Original order".into(),
        });
        self.apply_result_view();
        self.result_row = 0;
    }

    fn open_cell_viewer(&mut self) {
        if self.open_report_viewer() {
            return;
        }
        if self.inspector.is_some() {
            return;
        }
        let Some(result) = &self.result else {
            return;
        };
        let (Some(column), Some(value)) = (
            result.columns.get(self.result_column),
            result
                .rows
                .get(self.result_row)
                .and_then(|row| row.get(self.result_column)),
        ) else {
            return;
        };
        self.cell_viewer = Some(CellViewer {
            title: format!("{column} · row {}", self.result_row + 1),
            value: results::readable(value),
            raw: value.clone(),
            scroll: 0,
            plan: None,
        });
    }

    fn export_results(&mut self, format: ExportFormat, target: ExportTarget) {
        let Some(result) = &self.result else {
            self.status_message = Some("Run a query first; there are no results to export".into());
            return;
        };
        if result.columns.is_empty() {
            self.status_message = Some("This statement returned no columns to export".into());
            return;
        }
        let text = results::export(&result.columns, &result.rows, format);
        let rows = result.rows.len();
        let shape = format!(
            "{rows} {} as {}",
            if rows == 1 { "row" } else { "rows" },
            format.label()
        );
        match target {
            ExportTarget::Clipboard => self.finish_yank(&text, &shape),
            ExportTarget::File => {
                let name = format!(
                    "{}-results-{}.{}",
                    self.database_name.as_deref().unwrap_or("mantra"),
                    chrono::Local::now().format("%Y%m%d-%H%M%S"),
                    format.extension()
                );
                self.status_message = Some(match std::fs::write(&name, text) {
                    Ok(()) => format!("Saved {shape} to ./{name}"),
                    Err(error) => format!("Could not save {name}: {error}"),
                });
            }
        }
    }

    fn finish_yank(&mut self, value: &str, description: &str) {
        match copy_to_clipboard(value) {
            Ok(()) => self.status_message = Some(format!("Copied {description}")),
            Err(error) => {
                self.status_message = Some(format!("Could not copy {description}: {error}"))
            }
        }
    }
}

fn table_markdown(details: &TableDetails) -> String {
    let mut output = format!(
        "# PostgreSQL table: {}.{}\n\n## Columns\n\n| Column | Type | Nullable | Default | Key | Comment |\n|---|---|---|---|---|---|\n",
        details.schema, details.name
    );
    for column in &details.columns {
        let data_type = if column.enum_values.is_empty() {
            column.data_type.clone()
        } else {
            format!(
                "{} (enum: {})",
                column.data_type,
                column.enum_values.join(", ")
            )
        };
        output.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            markdown_cell(&column.name),
            markdown_cell(&data_type),
            if column.nullable { "yes" } else { "no" },
            markdown_cell(column.default.as_deref().unwrap_or("—")),
            markdown_cell(column.key.as_deref().unwrap_or("—")),
            markdown_cell(column.comment.as_deref().unwrap_or("—")),
        ));
    }

    output.push_str("\n## Constraints\n\n");
    if details.constraints.is_empty() {
        output.push_str("- None\n");
    } else {
        for constraint in &details.constraints {
            output.push_str(&format!(
                "- **{}** `{}`: `{}`\n",
                constraint.kind,
                constraint.name.replace('`', "\\`"),
                constraint.definition.replace('`', "\\`")
            ));
        }
    }

    output.push_str("\n## Indexes\n\n");
    if details.indexes.is_empty() {
        output.push_str("- None\n");
    } else {
        for index in &details.indexes {
            output.push_str(&format!(
                "- `{}`: `{}`\n",
                index.name.replace('`', "\\`"),
                index.definition.replace('`', "\\`")
            ));
        }
    }
    output
}

fn table_ai_prompt(details: &TableDetails) -> String {
    let mut value = table_markdown(details);
    value.push_str(
        "\n## Request\n\nGenerate 20 realistic sample rows for this PostgreSQL table.\n\n\
         Requirements:\n\
         - Respect primary keys, foreign keys, unique constraints, checks, nullability, and enum values.\n\
         - Omit identity and generated columns when PostgreSQL supplies their values.\n\
         - Use PostgreSQL-compatible literals.\n\
         - Return executable INSERT statements only.\n",
    );
    value
}

fn markdown_cell(value: &str) -> String {
    value.replace('|', "\\|").replace(['\r', '\n'], "<br>")
}

fn primary_key_predicate(
    source: &crate::database::ResultColumnSource,
    row: &[String],
) -> Result<String, String> {
    source
        .primary_key
        .iter()
        .map(|key| {
            let value = row
                .get(key.result_index)
                .ok_or_else(|| format!("Primary-key column '{}' is unavailable", key.name))?;
            if value == results::NULL {
                return Err(format!("Primary-key column '{}' is NULL", key.name));
            }
            Ok(format!(
                "{} = {}",
                quote_identifier(&key.name),
                sql_value(value)
            ))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|predicates| predicates.join(" AND "))
}

fn read_only_message(read_only: bool) -> &'static str {
    if read_only {
        "Read-only mode on: PostgreSQL will reject writes in this session"
    } else {
        "Read-only mode off: writes are allowed"
    }
}

pub fn looks_like_connection_string(input: &str) -> bool {
    let input = input.trim();
    input.starts_with("postgres://") || input.starts_with("postgresql://") || input.contains('=')
}

/// Every command, with the shortcut shown for the active keymap.
fn palette_commands(keymap: Keymap) -> Vec<PaletteCommand> {
    let vim = keymap == Keymap::Vim;
    let pick =
        |standard: &'static str, vim_keys: &'static str| if vim { vim_keys } else { standard };
    let command = |label, keys, action| PaletteCommand {
        label,
        keys,
        action,
    };
    vec![
        command(
            "Run statement under cursor",
            pick("Ctrl-Enter · F5", "Ctrl-Enter · F5 · Space r"),
            Action::RunQuery,
        ),
        command(
            "Run whole buffer in one transaction",
            pick("Ctrl-Shift-Enter · F6", "Ctrl-Shift-Enter · F6 · Space R"),
            Action::RunBufferTransaction,
        ),
        command(
            "Explain query plan for statement under cursor",
            pick("F7", "F7 · Space x"),
            Action::ExplainQuery,
        ),
        command(
            "Explain ANALYZE: run the read-only statement and compare estimates",
            "Space X",
            Action::ExplainAnalyzeQuery,
        ),
        command("Theme…", "Space t", Action::OpenThemePicker),
        command("Format statement", "Space F", Action::FormatStatement),
        command(
            "Database health check: missing indexes, bloat, slow queries",
            "Space d h · \\health",
            Action::HealthCheck,
        ),
        command("Cancel running query", "Ctrl-C", Action::CancelQuery),
        command("Connect to a database…", "Space C", Action::OpenConnections),
        command("Reconnect", "Space c", Action::Reconnect),
        command(
            "Toggle read-only mode (reject writes)",
            "--read-only",
            Action::ToggleReadOnly,
        ),
        command(
            "New query tab",
            pick("Ctrl-N", "Ctrl-N · Space n"),
            Action::NewQueryTab,
        ),
        command(
            "Close query tab",
            pick("Ctrl-W", "Ctrl-W · Space b d"),
            Action::RequestCloseQueryTab,
        ),
        command(
            "Next query tab",
            pick("Space b n", "gt · Space b n"),
            Action::NextQueryTab,
        ),
        command(
            "Previous query tab",
            pick("Space b p", "gT · Space b p"),
            Action::PreviousQueryTab,
        ),
        command("Save query", "Ctrl-S", Action::SaveQuery),
        command("Save query as…", "Space f s", Action::SaveQueryAs),
        command(
            "Open saved query…",
            pick("Ctrl-O", "Space f f"),
            Action::OpenSavedQueryFinder,
        ),
        command(
            "Search query history…",
            pick("Ctrl-R", "Space f h"),
            Action::OpenHistoryFinder,
        ),
        command(
            "Find table…",
            pick("Ctrl-T", "Space f t"),
            Action::OpenTableFinder,
        ),
        command(
            "Open schema diagram in browser",
            "Space d v",
            Action::OpenSchemaDiagram,
        ),
        command("Toggle explorer", "Space e", Action::ToggleExplorer),
        command(
            "Copy results as CSV",
            "x",
            Action::ExportResults(ExportFormat::Csv, ExportTarget::Clipboard),
        ),
        command(
            "Copy results as TSV (paste into spreadsheets)",
            "x",
            Action::ExportResults(ExportFormat::Tsv, ExportTarget::Clipboard),
        ),
        command(
            "Copy results as JSON",
            "x",
            Action::ExportResults(ExportFormat::Json, ExportTarget::Clipboard),
        ),
        command(
            "Copy results as Markdown table",
            "x",
            Action::ExportResults(ExportFormat::Markdown, ExportTarget::Clipboard),
        ),
        command(
            "Save results to a CSV file",
            "x",
            Action::ExportResults(ExportFormat::Csv, ExportTarget::File),
        ),
        command(
            "Save results to a JSON file",
            "x",
            Action::ExportResults(ExportFormat::Json, ExportTarget::File),
        ),
        command("Sort results by selected column", "s", Action::SortResults),
        command("Filter result rows", "/", Action::StartResultFilter),
        command("View full cell value", "Enter", Action::ViewResultCell),
        command(
            "View selected row as a record",
            "r",
            Action::ViewResultRecord,
        ),
        command("Copy selected column", "yc", Action::YankResultColumn),
        command(
            "Copy all visible rows as TSV",
            "ya",
            Action::YankTableAiPrompt,
        ),
        command("Undo", pick("Ctrl-Z", "u"), Action::Undo),
        command("Redo", pick("Ctrl-Y", "Ctrl-R"), Action::Redo),
        command(
            // Both style names appear in either label, so searching "vim" always finds it.
            if vim {
                "Editing style: vim → switch to standard (settings, keymap)"
            } else {
                "Editing style: standard → switch to vim (settings, keymap)"
            },
            "",
            Action::ToggleKeymap,
        ),
        command("Keyboard shortcuts", "? · F1", Action::ToggleHelp),
        command("Quit", "q · Ctrl-C twice", Action::Quit),
    ]
}

fn quote_identifier(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn sql_value(value: &str) -> String {
    if value == results::NULL {
        "NULL".into()
    } else {
        format!("'{}'", value.replace('\'', "''"))
    }
}

fn contains_transaction_control(sql: &str) -> bool {
    statement_starts_with_any(
        sql,
        &[
            "BEGIN",
            "START",
            "COMMIT",
            "END",
            "ROLLBACK",
            "ABORT",
            "SAVEPOINT",
            "RELEASE",
            "PREPARE",
        ],
    )
}

fn statement_starts_with_any(sql: &str, keywords: &[&str]) -> bool {
    use sqlparser::{
        dialect::PostgreSqlDialect,
        tokenizer::{Token, Tokenizer},
    };

    let Ok(tokens) = Tokenizer::new(&PostgreSqlDialect {}, sql).tokenize() else {
        return false;
    };
    let mut statement_start = true;
    for token in tokens {
        match token {
            Token::Whitespace(_) => {}
            Token::SemiColon => statement_start = true,
            Token::Word(word) if statement_start => {
                if keywords
                    .iter()
                    .any(|keyword| word.value.eq_ignore_ascii_case(keyword))
                {
                    return true;
                }
                statement_start = false;
            }
            _ if statement_start => statement_start = false,
            _ => {}
        }
    }
    false
}

fn copy_to_clipboard(value: &str) -> Result<(), String> {
    // Over SSH the local clipboard tools would copy on the server, not on your machine.
    if std::env::var_os("SSH_TTY").is_some() || std::env::var_os("SSH_CONNECTION").is_some() {
        return copy_with_osc52(value);
    }

    #[cfg(target_os = "macos")]
    if pipe_to_command("pbcopy", &[], value).is_ok() {
        return Ok(());
    }

    #[cfg(not(target_os = "macos"))]
    for (program, arguments) in [
        ("wl-copy", &[][..]),
        ("xclip", &["-selection", "clipboard"][..]),
        ("xsel", &["--clipboard", "--input"][..]),
    ] {
        if pipe_to_command(program, arguments, value).is_ok() {
            return Ok(());
        }
    }

    copy_with_osc52(value)
}

/// Asks the terminal itself to set the clipboard (OSC 52): works over SSH and in tmux.
fn copy_with_osc52(value: &str) -> Result<(), String> {
    let mut stdout = std::io::stdout().lock();
    write!(stdout, "\x1b]52;c;{}\x07", base64(value.as_bytes()))
        .and_then(|()| stdout.flush())
        .map_err(|error| error.to_string())
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0_u32, |n, (index, byte)| {
            n | u32::from(*byte) << (16 - 8 * index)
        });
        for index in 0..4 {
            out.push(if index <= chunk.len() {
                ALPHABET[(n >> (18 - 6 * index) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

fn pipe_to_command(program: &str, arguments: &[&str], value: &str) -> Result<(), String> {
    let mut child = Command::new(program)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| error.to_string())?;
    child
        .stdin
        .take()
        .ok_or_else(|| "clipboard input unavailable".to_owned())?
        .write_all(value.as_bytes())
        .map_err(|error| error.to_string())?;
    child
        .wait()
        .map_err(|error| error.to_string())
        .and_then(|status| {
            status
                .success()
                .then_some(())
                .ok_or_else(|| format!("{program} failed"))
        })
}

fn add_category(
    entries: &mut Vec<ExplorerEntry>,
    open: &HashSet<String>,
    schema_id: &str,
    label: &str,
    objects: &[String],
) {
    let id = format!("{schema_id}:{label}");
    let is_open = open.contains(&id);
    entries.push(ExplorerEntry {
        id: id.clone(),
        label: format!("{label} ({})", objects.len()),
        depth: 2,
        expandable: true,
        open: is_open,
    });
    if is_open {
        entries.extend(objects.iter().map(|object| ExplorerEntry {
            id: format!("{id}:{object}"),
            label: object.clone(),
            depth: 3,
            expandable: false,
            open: false,
        }));
    }
}

fn table_from_entry_id(id: &str) -> Option<(String, String)> {
    let rest = id.strip_prefix("schema:")?;
    let mut parts = rest.splitn(3, ':');
    let schema = parts.next()?;
    let category = parts.next()?;
    let table = parts.next()?;
    (category == "Tables").then(|| (schema.into(), table.into()))
}

fn byte_at_column(line: &str, offset: usize, column: usize) -> usize {
    offset
        + line
            .char_indices()
            .nth(column)
            .map_or(line.len(), |(index, _)| index)
}

/// The run around `cursor` within its line: word characters, spaces, or other symbols.
fn word_around(text: &str, cursor: usize, line_start: usize, line_end: usize) -> (usize, usize) {
    let Some(at) = text[cursor..line_end].chars().next() else {
        return (cursor, cursor);
    };
    let class = |character: char| {
        if is_word(character) {
            0
        } else if character == ' ' || character == '\t' {
            1
        } else {
            2
        }
    };
    let kind = class(at);
    let start = text[line_start..cursor]
        .char_indices()
        .rev()
        .take_while(|(_, character)| class(*character) == kind)
        .last()
        .map_or(cursor, |(index, _)| line_start + index);
    let end = text[cursor..line_end]
        .char_indices()
        .find(|(_, character)| class(*character) != kind)
        .map_or(line_end, |(index, _)| cursor + index);
    (start, end)
}

/// Pasted text with Windows line endings and tabs fixed; multi-line text also loses trailing
/// spaces, blank lines at either end and the indentation every line shares.
fn tidy_paste(text: &str) -> String {
    let text = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\t', "    ");
    if !text.contains('\n') {
        return text;
    }
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    let first = lines.iter().position(|line| !line.is_empty());
    let last = lines.iter().rposition(|line| !line.is_empty());
    let (Some(first), Some(last)) = (first, last) else {
        return String::new();
    };
    let lines = &lines[first..=last];
    let indent = lines
        .iter()
        .filter(|line| !line.is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|line| line.get(indent..).unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

fn longest_line(text: &str) -> usize {
    text.lines()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0)
}

fn leading_whitespace(line: &str) -> &str {
    let end = line
        .find(|character: char| character != ' ' && character != '\t')
        .unwrap_or(line.len());
    let end = line[..end].find('\n').unwrap_or(end);
    &line[..end]
}

/// Where deleting a word backwards stops: spaces, then a run of word characters or of
/// punctuation; a newline is removed on its own.
fn word_start_before(text: &str, cursor: usize) -> usize {
    let mut characters = text[..cursor].char_indices().rev().peekable();
    if let Some(&(index, '\n')) = characters.peek() {
        return index;
    }
    let mut start = cursor;
    while let Some(&(index, character)) = characters.peek() {
        if character == ' ' || character == '\t' {
            start = index;
            characters.next();
        } else {
            break;
        }
    }
    let Some(&(_, first)) = characters.peek() else {
        return start;
    };
    let word = is_word(first);
    for (index, character) in characters {
        if character == '\n' || character.is_whitespace() || is_word(character) != word {
            break;
        }
        start = index;
    }
    start
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let (database, _events) = DatabaseService::spawn();
        App::new(database)
    }

    #[test]
    fn misspelled_names_find_the_one_meant() {
        let known = ["agents", "agent_runs", "tool_calls"];
        assert_eq!(closest_name("agnts", &known), Some("agents"));
        assert_eq!(closest_name("tool_call", &known), Some("tool_calls"));
        assert_eq!(closest_name("invoices", &known), None);
        assert_eq!(closest_name("agents", &known), None);
    }

    #[tokio::test]
    async fn a_suggested_fix_lands_below_the_statement() {
        let mut app = app();
        app.query = "SELECT 1;\nSELECT * FROM t WHERE a = 1;\nSELECT 3;".into();
        app.cursor = 15;
        app.insert_below_statement("CREATE INDEX ON t (a);");
        assert_eq!(
            app.query,
            "SELECT 1;\nSELECT * FROM t WHERE a = 1;\n\nCREATE INDEX ON t (a);\nSELECT 3;"
        );
        assert!(app.query[app.cursor..].starts_with("CREATE INDEX"));
        app.update(Action::Undo).await;
        assert_eq!(
            app.query,
            "SELECT 1;\nSELECT * FROM t WHERE a = 1;\nSELECT 3;"
        );
    }

    #[tokio::test]
    async fn editing_preserves_utf8_cursor_boundaries() {
        let mut app = app();
        app.query.clear();
        app.cursor = 0;

        app.update(Action::Insert('λ')).await;
        app.update(Action::Insert('x')).await;
        app.update(Action::MoveLeft).await;
        app.update(Action::Backspace).await;

        assert_eq!(app.query, "x");
        assert_eq!(app.cursor, 0);
    }

    #[tokio::test]
    async fn undo_and_redo_restore_query_and_cursor() {
        let mut app = app();
        app.query.clear();
        app.cursor = 0;
        app.undo_stack.clear();
        app.redo_stack.clear();

        // Typing undoes a word at a time: "λx y" is two steps.
        for character in "λx y".chars() {
            app.update(Action::Insert(character)).await;
        }
        app.update(Action::Undo).await;
        assert_eq!((app.query.as_str(), app.cursor), ("λx", 3));
        app.update(Action::Undo).await;
        assert_eq!((app.query.as_str(), app.cursor), ("", 0));

        app.update(Action::Redo).await;
        assert_eq!((app.query.as_str(), app.cursor), ("λx", 3));
    }

    #[tokio::test]
    async fn typing_pairs_brackets_and_quotes_and_types_over_closers() {
        let mut app = app();
        app.query.clear();
        app.cursor = 0;
        for character in "count(".chars() {
            app.update(Action::Insert(character)).await;
        }
        assert_eq!((app.query.as_str(), app.cursor), ("count()", 6));
        app.update(Action::Insert('*')).await;
        app.update(Action::Insert(')')).await;
        assert_eq!((app.query.as_str(), app.cursor), ("count(*)", 8));

        app.query = "WHERE a = ".into();
        app.cursor = app.query.len();
        app.update(Action::Insert('\'')).await;
        assert_eq!(app.query, "WHERE a = ''");
        app.update(Action::Backspace).await;
        assert_eq!(app.query, "WHERE a = ");

        app.query = "O".into();
        app.cursor = 1;
        app.update(Action::Insert('\'')).await;
        assert_eq!(app.query, "O'", "no pair right after a word");
    }

    #[tokio::test]
    async fn enter_keeps_indentation_and_indents_after_a_bracket() {
        let mut app = app();
        app.query = "    SELECT (".into();
        app.cursor = app.query.len();
        app.update(Action::AcceptCompletion).await;
        assert_eq!(app.query, "    SELECT (\n        ");
        app.query = "  a".into();
        app.cursor = 3;
        app.update(Action::AcceptCompletion).await;
        assert_eq!((app.query.as_str(), app.cursor), ("  a\n  ", 6));
    }

    #[tokio::test]
    async fn comments_toggle_and_words_delete_backwards() {
        let mut app = app();
        app.query = "SELECT 1;\n  SELECT 2;".into();
        app.cursor = app.query.len();
        app.update(Action::ToggleComment).await;
        assert_eq!(app.query, "SELECT 1;\n  -- SELECT 2;");
        assert_eq!(app.cursor, app.query.len());
        app.update(Action::ToggleComment).await;
        assert_eq!(app.query, "SELECT 1;\n  SELECT 2;");

        app.query = "SELECT user_id".into();
        app.cursor = app.query.len();
        app.update(Action::DeleteWordBackward).await;
        assert_eq!(app.query, "SELECT ");
        app.update(Action::DeleteWordBackward).await;
        assert_eq!(app.query, "");
    }

    #[tokio::test]
    async fn vim_operators_fill_the_register_and_paste_puts_it_back() {
        let mut app = app();
        app.focus = Focus::Editor;
        let operate = |operator, motion| Action::Operate(operator, motion);

        app.query = "SELECT name FROM agents".into();
        app.cursor = 8; // inside "name"
        app.update(operate(Operator::Change, Motion::InnerWord))
            .await;
        assert_eq!(
            (app.query.as_str(), app.mode),
            ("SELECT  FROM agents", Mode::Insert)
        );
        assert_eq!(app.cursor, 7);
        app.mode = Mode::Normal;

        app.query = "SELECT id FROM agents".into();
        app.cursor = 7;
        app.update(operate(Operator::Delete, Motion::WordForward))
            .await;
        assert_eq!(app.query, "SELECT FROM agents");
        app.update(Action::PasteBefore).await;
        assert_eq!(app.query, "SELECT id FROM agents");

        app.query = "a\nb\nc".into();
        app.cursor = 2; // line "b"
        app.update(operate(Operator::Yank, Motion::Line)).await;
        app.update(Action::PasteAfter).await;
        assert_eq!(app.query, "a\nb\nb\nc");
        app.update(operate(Operator::Delete, Motion::ToEnd)).await;
        assert_eq!(app.query, "a\nb");

        app.query = "SELECT 1; -- note".into();
        app.cursor = 7;
        app.update(operate(Operator::Delete, Motion::LineEnd)).await;
        assert_eq!(app.query, "SELECT ");

        app.query = "x\ny\nz".into();
        app.cursor = 4;
        app.update(operate(Operator::Delete, Motion::ToStart)).await;
        assert_eq!(app.query, "");
    }

    #[tokio::test]
    async fn a_dropped_connection_reconnects_with_backoff_until_it_succeeds() {
        let mut app = app();
        app.last_connection_url = Some("postgres://localhost/app".into());
        app.connection = ConnectionState::Connected;
        app.query_running = true;

        app.handle_database_event(DatabaseEvent::ConnectionLost("tunnel closed".into()));
        let first = app.reconnect.expect("reconnect scheduled");
        assert_eq!((first.attempt, first.interrupted), (1, true));
        assert!(!app.query_running);

        app.handle_database_event(DatabaseEvent::ConnectionFailed {
            message: "connection refused".into(),
            needs_password: false,
        });
        let second = app.reconnect.expect("still reconnecting");
        assert_eq!(second.attempt, 2);
        assert!(second.at > first.at);
        assert!(app.password_prompt.is_none());

        app.handle_database_event(DatabaseEvent::Connected {
            database_name: "app".into(),
            completion_items: Vec::new(),
            relation_items: Vec::new(),
            catalog: DatabaseCatalog::default(),
            server: ServerInfo {
                endpoint: "localhost:5432/app".into(),
                version: "17.0".into(),
                encrypted: false,
                local: true,
            },
            cancel: None,
        });
        assert!(app.reconnect.is_none());
        assert!(
            app.status_message
                .as_deref()
                .unwrap()
                .contains("interrupted query")
        );
    }

    #[tokio::test]
    async fn a_known_connection_opens_with_its_cached_schema() {
        let mut app = app();
        let url = "postgres://me:secret@127.0.0.1:1/app";
        app.connect(url.into()).await;
        let catalog = DatabaseCatalog {
            schemas: vec![crate::database::SchemaCatalog {
                name: "public".into(),
                tables: vec!["agents".into()],
                ..crate::database::SchemaCatalog::default()
            }],
            ..DatabaseCatalog::default()
        };
        app.handle_database_event(DatabaseEvent::Connected {
            database_name: "app".into(),
            completion_items: vec!["agents".into()],
            relation_items: vec!["agents".into()],
            catalog,
            server: ServerInfo {
                endpoint: "127.0.0.1:1/app".into(),
                version: "17.0".into(),
                encrypted: false,
                local: true,
            },
            cancel: None,
        });

        app.connect("postgres://other@127.0.0.1:1/else".into())
            .await;
        assert!(
            app.catalog.schemas.is_empty(),
            "another database starts empty"
        );

        // The same connection string, even without its password, opens with the cache.
        app.connect("postgres://me@127.0.0.1:1/app".into()).await;
        assert_eq!(app.connection, ConnectionState::Connecting);
        assert_eq!(app.catalog.schemas[0].tables, ["agents"]);
        assert_eq!(app.completion_items, ["agents"]);
        assert_eq!(app.database_name.as_deref(), Some("app"));
    }

    #[tokio::test]
    async fn reconnecting_stops_when_the_password_is_rejected() {
        let mut app = app();
        app.last_connection_url = Some("postgres://localhost/app".into());
        app.handle_database_event(DatabaseEvent::ConnectionLost("closed".into()));
        app.handle_database_event(DatabaseEvent::ConnectionFailed {
            message: "password authentication failed".into(),
            needs_password: true,
        });
        assert!(app.reconnect.is_none());
        assert!(app.password_prompt.is_some());
        assert_eq!(reconnect_delay(1), Duration::from_secs(1));
        assert_eq!(reconnect_delay(50), Duration::from_secs(30));
    }

    #[tokio::test]
    async fn format_rewrites_only_the_statement_under_the_cursor() {
        let mut app = app();
        app.query = "select 1;\nselect id, name from agents where id = 1;".into();
        app.cursor = app.query.len();
        app.update(Action::FormatStatement).await;
        assert!(
            app.query.starts_with("select 1;\nSELECT\n"),
            "{}",
            app.query
        );
        assert!(app.query.ends_with(';'));
        app.query = "select 1 -- keep".into();
        app.cursor = 0;
        app.update(Action::FormatStatement).await;
        assert_eq!(app.query, "select 1 -- keep");
        assert!(app.status_message.as_deref().unwrap().contains("comments"));
    }

    #[tokio::test]
    async fn up_and_down_remember_the_column_across_short_lines() {
        let mut app = app();
        app.query = "SELECT id\n;\nFROM users".into();
        app.cursor = 8;
        app.update(Action::MoveDown).await;
        assert_eq!(app.cursor, 11, "clamped to the short line");
        app.update(Action::MoveDown).await;
        assert_eq!(app.cursor, 20, "back to column 8");
    }

    #[tokio::test]
    async fn pasted_windows_line_endings_and_tabs_are_normalized() {
        let mut app = app();
        app.focus = Focus::Editor;
        app.query.clear();
        app.cursor = 0;
        // Not valid SQL, so it is only tidied, not formatted.
        app.update(Action::Paste("SELEC\r\n\t1;".into())).await;
        assert_eq!(app.query, "SELEC\n    1;");
    }

    #[tokio::test]
    async fn a_pasted_statement_is_tidied_and_formatted() {
        let mut app = app();
        app.focus = Focus::Editor;
        app.query.clear();
        app.cursor = 0;
        let pasted = "    insert into t (code, note) values\n        ('a', '署名URL')\n    on conflict (code) do update set note = excluded.note;   \n    \n    \n";
        app.update(Action::Paste(pasted.into())).await;
        assert!(app.query.starts_with("INSERT INTO t"), "{}", app.query);
        assert!(app.query.contains("'署名URL'"), "{}", app.query);
        assert!(app.query.ends_with(';'), "{:?}", app.query);
        assert_eq!(app.cursor, app.query.len());
        assert!(!app.query.lines().any(|line| line.ends_with(' ')));
    }

    #[tokio::test]
    async fn pasting_into_a_line_keeps_the_text_but_tidies_it() {
        let mut app = app();
        app.focus = Focus::Editor;
        app.query = "SELECT  FROM t;".into();
        app.cursor = 7;
        app.update(Action::Paste("id".into())).await;
        assert_eq!(app.query, "SELECT id FROM t;");
        app.query.clear();
        app.cursor = 0;
        app.update(Action::Paste("  select 1 -- note  \n  from t  \n\n".into()))
            .await;
        assert_eq!(app.query, "select 1 -- note\nfrom t");
    }

    #[tokio::test]
    async fn mac_line_keys_and_append_at_the_end_of_a_line() {
        let mut app = app();
        app.focus = Focus::Editor;
        app.query = "SELECT 1\nFROM t".into();
        app.cursor = 4;
        app.update(Action::MoveLineEnd).await;
        app.update(Action::AppendAfterCursor).await;
        assert_eq!(app.cursor, 8, "a at the end of a line stays on it");
        app.update(Action::DeleteToLineStart).await;
        assert_eq!(app.query, "\nFROM t");
        app.update(Action::Undo).await;
        assert_eq!(app.query, "SELECT 1\nFROM t");
    }

    #[tokio::test]
    async fn visual_delete_removes_selection_and_can_be_undone() {
        let mut app = app();
        app.query = "SELECT λvalue;".into();
        app.cursor = 7;
        app.undo_stack.clear();

        app.update(Action::EnterVisualMode).await;
        for _ in 0..5 {
            app.update(Action::MoveRight).await;
        }
        assert_eq!(&app.query[app.visual_selection_range().unwrap()], "λvalue");

        app.update(Action::DeleteSelection).await;
        assert_eq!(app.query, "SELECT ;");
        assert_eq!(app.mode, Mode::Normal);
        assert_eq!(app.visual_anchor, None);

        app.update(Action::Undo).await;
        assert_eq!(app.query, "SELECT λvalue;");
    }

    #[tokio::test]
    async fn undo_history_is_scoped_to_each_query_tab() {
        let mut app = app();
        app.query.clear();
        app.cursor = 0;
        app.undo_stack.clear();

        app.update(Action::Insert('a')).await;
        app.update(Action::NewQueryTab).await;
        app.update(Action::Insert('b')).await;
        app.update(Action::Undo).await;
        assert_eq!(app.query, "");

        app.update(Action::PreviousQueryTab).await;
        app.update(Action::Undo).await;
        assert_eq!(app.query, "");
    }

    fn editable_result() -> QueryResult {
        let source = crate::database::ResultColumnSource {
            schema: "public".into(),
            table: "messages".into(),
            column: "content".into(),
            primary_key: vec![crate::database::ResultKeyColumn {
                name: "id".into(),
                result_index: 0,
            }],
        };
        QueryResult {
            columns: vec!["id".into(), "content".into()],
            command_status: None,
            rows: vec![vec!["4".into(), "O'Reilly".into()]],
            elapsed: Duration::from_millis(1),
            sources: vec![None, Some(source)],
        }
    }

    #[test]
    fn table_schema_markdown_includes_types_enums_constraints_and_indexes() {
        let details = TableDetails {
            schema: "public".into(),
            name: "messages".into(),
            columns: vec![crate::database::TableColumn {
                name: "role".into(),
                data_type: "message_role".into(),
                nullable: false,
                default: Some("'user'::message_role".into()),
                key: None,
                comment: Some("Who | authored the message".into()),
                enum_values: vec!["user".into(), "assistant".into()],
            }],
            constraints: vec![crate::database::TableConstraint {
                name: "messages_role_check".into(),
                kind: "CHECK".into(),
                definition: "CHECK (role IS NOT NULL)".into(),
            }],
            indexes: vec![crate::database::TableIndex {
                name: "messages_pkey".into(),
                definition: "CREATE UNIQUE INDEX messages_pkey ON public.messages (id)".into(),
            }],
            estimated_rows: 4,
            table_size: "16 kB".into(),
            indexes_size: "16 kB".into(),
            total_size: "32 kB".into(),
        };

        let markdown = table_markdown(&details);

        assert!(markdown.contains("# PostgreSQL table: public.messages"));
        assert!(markdown.contains("message_role (enum: user, assistant)"));
        assert!(markdown.contains("Who \\| authored the message"));
        assert!(markdown.contains("messages_role_check"));
        assert!(markdown.contains("messages_pkey"));
        let prompt = table_ai_prompt(&details);
        assert!(prompt.contains("Generate 20 realistic sample rows"));
        assert!(prompt.contains("Return executable INSERT statements only"));
    }

    #[tokio::test]
    async fn result_edit_opens_primary_key_scoped_update_sql() {
        let mut app = app();
        app.result = Some(editable_result());
        app.result_column = 1;

        app.update(Action::EditResultCell).await;

        assert_eq!(
            app.query,
            "UPDATE \"public\".\"messages\"\nSET \"content\" = 'O''Reilly'\nWHERE \"id\" = '4';"
        );
        assert_eq!(app.query_tabs.len(), 2);
    }

    #[tokio::test]
    async fn clicking_table_then_pressing_p_previews_rows_and_preserves_editor() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let mut app = app();
        app.connection = ConnectionState::Connected;
        app.query = "SELECT 1;".into();
        app.cursor = app.query.len();
        app.catalog.schemas = vec![crate::database::SchemaCatalog {
            name: "public".into(),
            tables: vec!["employees".into()],
            ..Default::default()
        }];
        app.explorer_open.extend([
            "database".into(),
            "schema:public".into(),
            "schema:public:Tables".into(),
        ]);
        let index = app
            .explorer_entries()
            .iter()
            .position(|entry| entry.id == "schema:public:Tables:employees")
            .expect("employee table in explorer");
        app.focus = Focus::Explorer;
        app.explorer_selection = index;
        app.update(Action::InspectSelectedTable).await;
        assert_eq!(app.focus, Focus::Results);
        assert!(app.inspector_loading);
        app.handle_database_event(DatabaseEvent::TableInspected(TableDetails {
            schema: "public".into(),
            name: "employees".into(),
            ..Default::default()
        }));

        let action = crate::event::map_key_event(
            KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
            &mut app.key_sequence,
            app.mode,
            app.focus,
            false,
            false,
        )
        .expect("preview key is mapped in the inspector");
        app.update(action).await;

        assert_eq!(
            app.query,
            "SELECT *\nFROM \"public\".\"employees\"\nLIMIT 100;"
        );
        assert_eq!(app.query_tabs[0].query, "SELECT 1;");
        assert!(app.inspector.is_none());
        assert!(app.query_running);
        assert_eq!(app.running_statement.as_deref(), Some(app.query.as_str()));
        assert_eq!(app.focus, Focus::Results);

        app.handle_database_event(DatabaseEvent::QueryFinished(QueryResult {
            columns: vec!["id".into(), "name".into()],
            command_status: None,
            rows: vec![vec!["1".into(), "John".into()]],
            elapsed: Duration::from_millis(1),
            sources: vec![None, None],
        }));
        assert!(!app.query_running);
        assert!(app.inspector.is_none());
        assert_eq!(app.result.as_ref().unwrap().rows[0][1], "John");
        assert_eq!((app.result_row, app.result_column), (0, 0));
    }

    #[tokio::test]
    async fn focus_changes_cancel_pending_keys_and_inspector_blocks_stale_row_edits() {
        let mut app = app();
        app.focus = Focus::Editor;
        app.mode = Mode::Normal;
        app.key_sequence = Some('d');
        app.update(Action::FocusDown).await;
        assert_eq!(app.key_sequence, None);

        app.result = Some(editable_result());
        app.result_column = 1;
        app.inspector = Some(TableDetails {
            name: "employees".into(),
            ..Default::default()
        });
        app.update(Action::EditResultCell).await;
        assert_eq!(app.query_tabs.len(), 1);
        assert!(app.status_message.as_deref().unwrap().contains("preview"));
        app.update(Action::RequestDeleteResultRow).await;
        assert!(app.confirmation_dialog.is_none());
    }

    #[tokio::test]
    async fn leaving_editor_insert_mode_clears_completion_and_pending_keys() {
        let mut app = app();
        for action in [Action::FocusDown, Action::FocusLeft, Action::FocusNext] {
            app.focus = Focus::Editor;
            app.mode = Mode::Insert;
            app.completion_forced = true;
            app.key_sequence = Some('d');
            app.update(action).await;
            assert_ne!(app.focus, Focus::Editor);
            assert_eq!(app.mode, Mode::Normal);
            assert!(!app.completion_forced);
            assert_eq!(app.key_sequence, None);
        }
    }

    #[tokio::test]
    async fn preview_preserves_inspector_while_busy_or_disconnected() {
        let mut app = app();
        app.inspector = Some(TableDetails {
            schema: "public".into(),
            name: "employees".into(),
            ..Default::default()
        });
        let original_query = app.query.clone();
        app.update(Action::PreviewInspectedTable).await;
        assert!(app.inspector.is_some());
        assert!(!app.query_running);
        assert!(app.status_message.as_deref().unwrap().contains("Connect"));

        app.connection = ConnectionState::Connected;
        app.query_running = true;
        app.running_statement = Some("SELECT pg_sleep(1);".into());
        app.update(Action::PreviewInspectedTable).await;
        assert!(app.inspector.is_some());
        assert_eq!(app.query, original_query);
        assert_eq!(app.query_tabs.len(), 1);
        assert_eq!(
            app.running_statement.as_deref(),
            Some("SELECT pg_sleep(1);")
        );
        assert!(
            app.status_message
                .as_deref()
                .unwrap()
                .contains("already running")
        );
    }

    #[tokio::test]
    async fn table_finder_filters_catalog_tables() {
        let mut app = app();
        app.database_name = Some("project_db".into());
        app.catalog.schemas = vec![crate::database::SchemaCatalog {
            name: "public".into(),
            tables: vec!["agents".into(), "messages".into()],
            views: Vec::new(),
            functions: Vec::new(),
        }];

        app.update(Action::OpenTableFinder).await;
        for character in "agents".chars() {
            app.update(Action::OverlayInsert(character)).await;
        }

        let finder = app.finder.as_ref().expect("table finder");
        assert_eq!(finder.kind, FinderKind::Tables);
        assert_eq!(app.finder_matches().len(), 1);
        assert_eq!(
            finder.items[app.finder_matches()[0]].search_text(),
            "agents  public"
        );
    }

    #[tokio::test]
    async fn hiding_explorer_moves_focus_and_skips_hidden_panel() {
        let mut app = app();
        app.focus = Focus::Explorer;

        app.update(Action::ToggleExplorer).await;
        assert!(!app.explorer_visible);
        assert_eq!(app.focus, Focus::Editor);

        app.update(Action::FocusPrevious).await;
        assert_eq!(app.focus, Focus::Results);
        app.update(Action::FocusNext).await;
        assert_eq!(app.focus, Focus::Editor);
    }

    #[tokio::test]
    async fn result_delete_requires_confirmation_then_opens_sql() {
        let mut app = app();
        app.result = Some(editable_result());
        app.result_column = 1;

        app.update(Action::RequestDeleteResultRow).await;
        assert!(app.confirmation_dialog.is_some());
        assert_eq!(app.query_tabs.len(), 1);

        app.update(Action::OverlayAccept).await;
        assert_eq!(
            app.query,
            "DELETE FROM \"public\".\"messages\"\nWHERE \"id\" = '4';"
        );
        assert_eq!(app.query_tabs.len(), 2);
    }

    #[tokio::test]
    async fn running_generated_delete_requires_second_confirmation() {
        let mut app = app();
        app.connection = ConnectionState::Connected;
        app.query = "DELETE FROM \"public\".\"messages\" WHERE \"id\" = '4';".into();
        app.cursor = 0;

        app.update(Action::RunQuery).await;

        assert!(app.confirmation_dialog.is_some());
        assert!(!app.query_running);
    }

    #[tokio::test]
    async fn paste_is_inserted_atomically() {
        let mut app = app();
        app.query.clear();
        app.cursor = 0;

        app.update(Action::Paste("SELECT\n  1;".into())).await;

        assert_eq!(app.query, "SELECT\n  1;");
        assert_eq!(app.cursor, app.query.len());
    }

    #[tokio::test]
    async fn vim_open_and_delete_line_work() {
        let mut app = app();
        app.query = "SELECT 1;\nSELECT 2;".into();
        app.cursor = 3;

        app.update(Action::OpenLineBelow).await;
        assert_eq!(app.query, "SELECT 1;\n\nSELECT 2;");
        assert_eq!(app.mode, Mode::Insert);

        app.mode = Mode::Normal;
        app.update(Action::Operate(Operator::Delete, Motion::Line))
            .await;
        assert_eq!(app.query, "SELECT 1;\nSELECT 2;");
    }

    #[tokio::test]
    async fn vim_line_end_and_append_enter_insert_mode() {
        let mut app = app();
        app.query = "SELECT 1;\nSELECT 2;".into();
        app.cursor = 2;

        app.update(Action::AppendLineEnd).await;

        assert_eq!(app.cursor, 9);
        assert_eq!(app.mode, Mode::Insert);
    }

    #[tokio::test]
    async fn first_save_names_query_and_later_saves_update_it() {
        let mut app = app();
        app.connection = ConnectionState::Connected;
        app.database_name = Some("project_db".into());
        app.query = "SELECT 1;".into();
        app.cursor = app.query.len();

        app.update(Action::SaveQuery).await;
        assert!(app.save_dialog.is_some());
        for character in "Health check".chars() {
            app.update(Action::OverlayInsert(character)).await;
        }
        app.update(Action::OverlayAccept).await;

        let saved_id = app.saved_query_id.expect("saved query id");
        assert_eq!(app.saved_query_name.as_deref(), Some("Health check"));
        app.handle_database_event(DatabaseEvent::Connected {
            database_name: "project_db".into(),
            completion_items: Vec::new(),
            relation_items: Vec::new(),
            catalog: DatabaseCatalog::default(),
            server: ServerInfo {
                endpoint: "localhost:5432/app".into(),
                version: "17.0".into(),
                encrypted: false,
                local: true,
            },
            cancel: None,
        });
        assert_eq!(app.saved_query_id, Some(saved_id));
        app.query = "SELECT 2;".into();
        app.update(Action::SaveQuery).await;
        assert!(app.save_dialog.is_none());

        let saved = app.storage.saved_queries("project_db").unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].id, saved_id);
        assert_eq!(saved[0].sql, "SELECT 2;");

        app.update(Action::SaveQueryAs).await;
        for character in "Second check".chars() {
            app.update(Action::OverlayInsert(character)).await;
        }
        app.update(Action::OverlayAccept).await;
        assert_eq!(app.storage.saved_queries("project_db").unwrap().len(), 2);
        assert_eq!(app.saved_query_name.as_deref(), Some("Second check"));
    }

    #[tokio::test]
    async fn saved_query_finder_filters_and_opens_selected_sql() {
        let mut app = app();
        app.connection = ConnectionState::Connected;
        app.database_name = Some("project_db".into());
        app.storage
            .save_query(None, "project_db", "Daily revenue", "SELECT 42;")
            .unwrap();
        app.storage
            .save_query(None, "project_db", "Failed jobs", "SELECT 0;")
            .unwrap();

        app.update(Action::OpenSavedQueryFinder).await;
        for character in "revenue".chars() {
            app.update(Action::OverlayInsert(character)).await;
        }
        assert_eq!(app.finder_matches().len(), 1);
        app.update(Action::OverlayAccept).await;

        assert_eq!(app.query, "SELECT 42;");
        assert_eq!(app.saved_query_name.as_deref(), Some("Daily revenue"));
        assert!(app.finder.is_none());
    }

    #[tokio::test]
    async fn query_tabs_preserve_each_buffers_text_and_saved_identity() {
        let mut app = app();
        app.connection = ConnectionState::Connected;
        app.database_name = Some("project_db".into());
        let first = app
            .storage
            .save_query(None, "project_db", "First", "SELECT 1;")
            .unwrap();
        let second = app
            .storage
            .save_query(None, "project_db", "Second", "SELECT 2;")
            .unwrap();

        app.open_saved_query_tab(first.clone());
        app.query.push_str("\n-- edited");
        app.open_saved_query_tab(second);
        app.update(Action::PreviousQueryTab).await;

        assert_eq!(app.saved_query_id, Some(first.id));
        assert_eq!(app.saved_query_name.as_deref(), Some("First"));
        assert!(app.query.ends_with("-- edited"));
        assert!(app.active_query_is_modified());
    }

    #[tokio::test]
    async fn new_query_tab_opens_an_empty_independent_buffer() {
        let mut app = app();
        app.query = "SELECT important_data;".into();
        app.cursor = app.query.len();

        app.update(Action::NewQueryTab).await;

        assert_eq!(app.query_tabs.len(), 2);
        assert_eq!(app.active_query_tab, 1);
        assert!(app.query.is_empty());
        assert_eq!(app.saved_query_id, None);
        app.update(Action::PreviousQueryTab).await;
        assert_eq!(app.query, "SELECT important_data;");
    }

    #[tokio::test]
    async fn closing_a_saved_tab_never_deletes_its_query_or_file() {
        let mut app = app();
        app.connection = ConnectionState::Connected;
        app.database_name = Some("project_db".into());
        let saved = app
            .storage
            .save_query(None, "project_db", "Keep me", "SELECT 1;")
            .unwrap();
        let file_path = saved.file_path.clone();
        app.open_saved_query_tab(saved);

        // An unmodified saved tab closes without a confirmation.
        app.update(Action::RequestCloseQueryTab).await;

        assert!(app.close_tab_dialog.is_none());
        assert!(std::path::Path::new(&file_path).exists());
        assert_eq!(app.storage.saved_queries("project_db").unwrap().len(), 1);
        assert!(
            app.storage
                .restore_tab_session("project_db")
                .unwrap()
                .is_empty()
        );
        assert!(
            app.query_tabs
                .iter()
                .all(|tab| tab.name.as_deref() != Some("Keep me"))
        );
    }

    #[test]
    fn statements_keep_their_buffer_line_and_column_for_error_positions() {
        let query = "SELECT 1;\n\nSELECT 2; select * from userss;";
        let positioned = at_buffer_position(query, query.len());
        assert_eq!(positioned, "\n\n          select * from userss;");
        assert_eq!(at_buffer_position("SELECT 1;", 3), "SELECT 1;");
    }

    #[tokio::test]
    async fn closing_the_final_tab_leaves_a_fresh_scratch_buffer() {
        let mut app = app();
        app.update(Action::RequestCloseQueryTab).await;
        app.update(Action::ConfirmCloseQueryTab).await;

        assert_eq!(app.query_tabs.len(), 1);
        assert!(app.query.is_empty());
        assert_eq!(app.saved_query_id, None);
    }

    #[tokio::test]
    async fn completed_queries_are_added_to_database_history() {
        let mut app = app();
        app.database_name = Some("project_db".into());
        app.query_running = true;
        app.running_statement = Some("SELECT now();".into());

        app.handle_database_event(DatabaseEvent::QueryFinished(QueryResult {
            columns: vec!["now".into()],
            command_status: None,
            rows: vec![vec!["2026-08-16".into()]],
            elapsed: Duration::from_millis(12),
            sources: vec![None],
        }));

        let history = app.storage.history("project_db", 10).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].sql, "SELECT now();");
        assert_eq!(history[0].duration_ms, Some(12));
        assert!(history[0].success);
    }

    #[tokio::test]
    async fn whole_buffer_transaction_is_submitted_as_one_script() {
        let mut app = app();
        app.connection = ConnectionState::Connected;
        app.query = "CREATE TABLE demo (id bigint);\nINSERT INTO demo VALUES (1);".into();

        app.update(Action::RunBufferTransaction).await;

        assert!(app.query_running);
        assert_eq!(app.focus, Focus::Editor, "running keeps the editor focused");
        assert_eq!(app.running_statement.as_deref(), Some(app.query.as_str()));
    }

    #[tokio::test]
    async fn whole_buffer_transaction_rejects_manual_transaction_control() {
        let mut app = app();
        app.connection = ConnectionState::Connected;
        app.query = "BEGIN;\nCREATE TABLE demo (id bigint);\nCOMMIT;".into();

        app.update(Action::RunBufferTransaction).await;

        assert!(!app.query_running);
        assert!(
            app.error
                .as_deref()
                .is_some_and(|message| message.contains("Remove BEGIN/COMMIT/ROLLBACK"))
        );
    }

    #[tokio::test]
    async fn transaction_success_refreshes_schema_and_records_history() {
        let mut app = app();
        app.database_name = Some("project_db".into());
        app.query_running = true;
        app.running_statement = Some("CREATE TABLE demo (id bigint);".into());
        let catalog = DatabaseCatalog {
            schemas: vec![crate::database::SchemaCatalog {
                name: "public".into(),
                tables: vec!["demo".into()],
                ..crate::database::SchemaCatalog::default()
            }],
            ..DatabaseCatalog::default()
        };

        app.handle_database_event(DatabaseEvent::TransactionFinished {
            elapsed: Duration::from_millis(15),
            result: Some(QueryResult {
                columns: Vec::new(),
                rows: Vec::new(),
                elapsed: Duration::from_millis(1),
                sources: Vec::new(),
                command_status: Some("Statement completed".into()),
            }),
            statements: 2,
            completion_items: vec!["demo.id".into()],
            relation_items: vec!["demo".into()],
            catalog,
        });

        assert!(!app.query_running);
        assert_eq!(app.catalog.schemas[0].tables, vec!["demo"]);
        assert_eq!(
            app.result.as_ref().unwrap().command_status.as_deref(),
            Some("Transaction committed · 2 statements · last: Statement completed")
        );
        assert_eq!(app.storage.history("project_db", 10).unwrap().len(), 1);
    }

    #[test]
    fn transaction_control_detection_ignores_strings_and_comments() {
        assert!(contains_transaction_control("SELECT 1; COMMIT;"));
        assert!(!contains_transaction_control(
            "SELECT 'BEGIN; COMMIT'; -- ROLLBACK\nSELECT 2;"
        ));
        assert!(
            crate::sql::risk::assess("CREATE TABLE demo (id bigint); DELETE FROM demo;").is_some()
        );
    }

    #[test]
    fn table_entries_resolve_to_qualified_names() {
        assert_eq!(
            table_from_entry_id("schema:public:Tables:collections"),
            Some(("public".into(), "collections".into()))
        );
        assert_eq!(
            table_from_entry_id("schema:public:Views:active_users"),
            None
        );
    }

    #[test]
    fn inspector_sections_cycle_in_both_directions() {
        assert_eq!(InspectorSection::Indexes.next(), InspectorSection::Overview);
        assert_eq!(
            InspectorSection::Overview.previous(),
            InspectorSection::Indexes
        );
    }

    fn explorer_with_tables(app: &mut App, tables: &[&str]) {
        app.catalog.schemas = vec![crate::database::SchemaCatalog {
            name: "public".into(),
            tables: tables.iter().map(|table| (*table).to_owned()).collect(),
            ..Default::default()
        }];
        app.explorer_open.extend([
            "database".into(),
            "schema:public".into(),
            "schema:public:Tables".into(),
        ]);
    }

    fn explorer_index(app: &App, table: &str) -> usize {
        app.explorer_entries()
            .iter()
            .position(|entry| entry.id == format!("schema:public:Tables:{table}"))
            .expect("table in explorer")
    }

    #[tokio::test]
    async fn clicking_tables_previews_rows_in_one_reusable_tab() {
        let mut app = app();
        app.connection = ConnectionState::Connected;
        explorer_with_tables(&mut app, &["Employees", "teams"]);
        let tabs_before = app.query_tabs.len();

        app.update(Action::ClickExplorerNode(explorer_index(&app, "Employees")))
            .await;
        assert_eq!(
            app.query,
            "SELECT *\nFROM \"public\".\"Employees\"\nLIMIT 100;"
        );
        assert_eq!(app.focus, Focus::Results);
        assert_eq!(app.query_tabs.len(), tabs_before + 1);
        app.handle_database_event(DatabaseEvent::QueryFailed("done".into()));

        app.update(Action::ClickExplorerNode(explorer_index(&app, "teams")))
            .await;
        assert_eq!(app.query, "SELECT *\nFROM \"public\".\"teams\"\nLIMIT 100;");
        assert_eq!(
            app.query_tabs.len(),
            tabs_before + 1,
            "preview tab is reused"
        );
        app.handle_database_event(DatabaseEvent::QueryFailed("done".into()));

        // Editing the preview makes it a normal tab; the next preview opens a new one.
        app.focus = Focus::Editor;
        app.update(Action::EnterInsertMode).await;
        app.update(Action::Insert(' ')).await;
        app.update(Action::ClickExplorerNode(explorer_index(&app, "Employees")))
            .await;
        assert_eq!(app.query_tabs.len(), tabs_before + 2);
    }

    #[tokio::test]
    async fn theme_picker_previews_reverts_on_escape_and_saves_on_enter() {
        let mut app = app();
        crate::theme::set(0);
        app.update(Action::OpenThemePicker).await;
        app.update(Action::OverlayNext).await;
        assert_eq!(crate::theme::index(), 1, "moving previews the theme");
        app.update(Action::OverlayCancel).await;
        assert_eq!(
            crate::theme::index(),
            0,
            "Esc returns to the previous theme"
        );
        assert_eq!(app.storage.setting("ui.theme").unwrap(), None);

        app.update(Action::OpenThemePicker).await;
        app.update(Action::OverlayNext).await;
        app.update(Action::OverlayAccept).await;
        assert_eq!(crate::theme::index(), 1);
        assert_eq!(
            app.storage.setting("ui.theme").unwrap().as_deref(),
            Some(crate::theme::THEMES[1].name)
        );
        crate::theme::set(0);
    }

    #[tokio::test]
    async fn standard_keymap_keeps_the_editor_ready_for_typing() {
        let mut app = app();
        app.set_keymap(Keymap::Standard);
        assert_eq!(app.mode, Mode::Insert);
        app.update(Action::FocusResults).await;
        assert_eq!(app.mode, Mode::Normal);
        app.update(Action::FocusEditor).await;
        assert_eq!(app.mode, Mode::Insert);
        assert_eq!(
            app.storage.setting("editor.keymap").unwrap().as_deref(),
            Some("standard")
        );

        app.query.clear();
        app.cursor = 0;
        app.update(Action::AcceptCompletionOrIndent).await;
        assert_eq!(app.query, "    ");

        app.set_keymap(Keymap::Vim);
        assert_eq!(app.mode, Mode::Normal);
    }

    #[tokio::test]
    async fn first_launch_asks_for_an_editing_style_then_a_connection() {
        let mut app = app();
        app.start(false);
        assert_eq!(
            app.finder.as_ref().map(|finder| finder.kind),
            Some(FinderKind::EditingStyle)
        );
        app.update(Action::OverlayAccept).await;
        assert_eq!(app.keymap, Keymap::Standard);
        assert_eq!(
            app.finder.as_ref().map(|finder| finder.kind),
            Some(FinderKind::Connections)
        );

        let mut returning = App::with_storage(
            DatabaseService::spawn().0,
            std::mem::replace(&mut app.storage, Storage::memory().unwrap()),
        );
        assert_eq!(returning.keymap, Keymap::Standard);
        returning.start(true);
        assert!(returning.finder.is_none());
    }

    #[tokio::test]
    async fn command_palette_runs_the_selected_command() {
        let mut app = app();
        app.update(Action::OpenCommandPalette).await;
        for character in "explorer".chars() {
            app.update(Action::OverlayInsert(character)).await;
        }
        let visible = app.explorer_visible;
        app.update(Action::OverlayAccept).await;
        assert!(app.finder.is_none());
        assert_eq!(app.explorer_visible, !visible);
    }

    #[tokio::test]
    async fn missing_passwords_are_prompted_for_and_never_saved() {
        let mut app = app();
        app.connect("postgres://me@db.example.com/app".into()).await;
        app.handle_database_event(DatabaseEvent::ConnectionFailed {
            message: "db.example.com:5432/app: the server requires a password".into(),
            needs_password: true,
        });
        let prompt = app.password_prompt.as_ref().expect("password prompt");
        assert_eq!(prompt.connection, "postgres://me@db.example.com/app");
        app.update(Action::Paste("hunter2".into())).await;
        assert_eq!(app.password_prompt.as_ref().unwrap().input, "hunter2");
        app.update(Action::OverlayAccept).await;
        assert!(app.password_prompt.is_none());
        assert_eq!(app.connection, ConnectionState::Connecting);

        app.handle_database_event(DatabaseEvent::Connected {
            database_name: "app".into(),
            completion_items: Vec::new(),
            relation_items: Vec::new(),
            catalog: DatabaseCatalog::default(),
            server: ServerInfo {
                endpoint: "db.example.com:5432/app".into(),
                version: "17".into(),
                encrypted: true,
                local: false,
            },
            cancel: None,
        });
        let saved = app.storage.connections().unwrap();
        assert_eq!(saved[0].connection, "postgres://me@db.example.com/app");
        assert!(!saved[0].connection.contains("hunter2"));
    }

    #[tokio::test]
    async fn pasting_a_url_into_the_connection_picker_connects() {
        let mut app = app();
        app.update(Action::OpenConnections).await;
        app.update(Action::Paste("postgres://me:pw@localhost/app".into()))
            .await;
        app.update(Action::OverlayAccept).await;
        assert!(app.finder.is_none());
        assert_eq!(app.connection, ConnectionState::Connecting);
    }

    fn finished(app: &mut App, columns: &[&str], rows: &[&[&str]]) {
        app.handle_database_event(DatabaseEvent::QueryFinished(QueryResult {
            columns: columns.iter().map(|column| (*column).to_owned()).collect(),
            rows: rows
                .iter()
                .map(|row| row.iter().map(|cell| (*cell).to_owned()).collect())
                .collect(),
            elapsed: Duration::from_millis(1),
            sources: vec![None; columns.len()],
            command_status: None,
        }));
        app.focus = Focus::Results;
    }

    fn first_column(app: &App) -> Vec<String> {
        app.result
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .map(|row| row[0].clone())
            .collect()
    }

    #[tokio::test]
    async fn results_sort_cycles_and_filter_narrows_rows() {
        let mut app = app();
        finished(
            &mut app,
            &["n", "name"],
            &[&["10", "Ada"], &["9", "Linus"], &["100", "Grace"]],
        );

        app.update(Action::SortResults).await;
        assert_eq!(first_column(&app), ["9", "10", "100"]);
        app.update(Action::SortResults).await;
        assert_eq!(first_column(&app), ["100", "10", "9"]);
        app.update(Action::SortResults).await;
        assert_eq!(first_column(&app), ["10", "9", "100"]);

        app.update(Action::StartResultFilter).await;
        assert!(app.overlay_active());
        for character in "a".chars() {
            app.update(Action::OverlayInsert(character)).await;
        }
        assert_eq!(first_column(&app), ["10", "100"]);
        app.update(Action::OverlayAccept).await;
        assert!(!app.overlay_active());
        assert_eq!(app.result_filter, "a");

        // Sorting applies within the filter, and Esc clears the filter.
        app.update(Action::SortResults).await;
        assert_eq!(first_column(&app), ["10", "100"]);
        app.update(Action::CloseInspector).await;
        assert_eq!(app.result.as_ref().unwrap().rows.len(), 3);
    }

    #[tokio::test]
    async fn enter_opens_the_full_cell_value_with_pretty_json() {
        let mut app = app();
        finished(&mut app, &["payload"], &[&["{\"a\":1}"]]);
        app.update(Action::ViewResultCell).await;
        let viewer = app.cell_viewer.as_ref().expect("cell viewer");
        assert_eq!(viewer.value, "{\n  \"a\": 1\n}");
        assert_eq!(viewer.title, "payload · row 1");
        app.update(Action::OverlayCancel).await;
        assert!(app.cell_viewer.is_none());
    }
}

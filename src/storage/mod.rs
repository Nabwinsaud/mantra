use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};

#[derive(Debug, Clone)]
pub struct SavedQuery {
    pub id: i64,
    pub name: String,
    pub sql: String,
    pub database_name: String,
    pub file_path: String,
}

/// A connection the user has used before. The connection string never contains a password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedConnection {
    pub id: i64,
    pub name: String,
    pub connection: String,
    pub last_used_at: String,
}

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub sql: String,
    pub success: bool,
    pub duration_ms: Option<i64>,
    pub error: Option<String>,
    pub executed_at: String,
}

pub struct Storage {
    connection: Connection,
    queries_dir: PathBuf,
    workspace: String,
}

impl Storage {
    /// One global store: saved queries, history, and tabs belong to a database, not to the
    /// directory Mantra was started in. Query files live in `<data dir>/mantra/queries/<db>/`.
    pub fn open() -> Result<Self> {
        let base = dirs::data_local_dir()
            .or_else(dirs::home_dir)
            .context("find a data directory for Mantra")?;
        let data_dir = base.join("mantra");
        let renamed = move_legacy_data_dir(&base.join("pgide"), &data_dir)?;
        let queries_dir = data_dir.join("queries");
        fs::create_dir_all(&queries_dir).context("create Mantra query directory")?;
        let storage = Self::from_connection(
            Connection::open(data_dir.join("mantra.sqlite")).context("open Mantra storage")?,
            queries_dir,
            String::new(),
        )?;
        if renamed {
            storage.connection.execute(
                "UPDATE saved_queries SET file_path = replace(file_path, ?1, ?2)",
                params![
                    base.join("pgide").to_string_lossy(),
                    data_dir.to_string_lossy()
                ],
            )?;
        }
        storage.adopt_workspace_queries()?;
        Ok(storage)
    }

    /// Earlier versions scoped everything to the start directory and wrote files to
    /// `<dir>/.pgide/queries`. Move those rows into the global store and copy their files into
    /// the global query folder; the old files are left in place.
    fn adopt_workspace_queries(&self) -> Result<()> {
        let legacy = {
            let mut statement = self.connection.prepare(
                "SELECT id, name, sql, database_name, file_path FROM saved_queries
                 WHERE workspace <> ?1 OR file_path NOT LIKE ?2",
            )?;
            let prefix = format!("{}%", self.queries_dir.to_string_lossy());
            statement
                .query_map(params![self.workspace, prefix], |row| {
                    Ok(SavedQuery {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        sql: row.get(2)?,
                        database_name: row.get(3)?,
                        file_path: row.get(4)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?
        };
        for saved in legacy {
            let saved = load_saved_file(saved);
            let file_path = query_path(
                &self.queries_dir,
                &saved.database_name,
                &saved.name,
                saved.id,
            )?;
            atomic_write(&file_path, &saved.sql)?;
            self.connection.execute(
                "UPDATE saved_queries SET workspace=?1, file_path=?2 WHERE id=?3",
                params![self.workspace, file_path.to_string_lossy(), saved.id],
            )?;
        }
        self.connection.execute(
            "UPDATE query_history SET workspace=?1 WHERE workspace <> ?1",
            [&self.workspace],
        )?;
        self.connection.execute(
            "UPDATE OR IGNORE open_query_tabs SET workspace=?1 WHERE workspace <> ?1",
            [&self.workspace],
        )?;
        self.connection.execute(
            "DELETE FROM open_query_tabs WHERE workspace <> ?1",
            [&self.workspace],
        )?;
        Ok(())
    }

    #[cfg(test)]
    pub fn memory() -> Result<Self> {
        let queries_dir =
            std::env::temp_dir().join(format!("mantra-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&queries_dir)?;
        let workspace = queries_dir.to_string_lossy().into_owned();
        Self::from_connection(Connection::open_in_memory()?, queries_dir, workspace)
    }

    fn from_connection(
        connection: Connection,
        queries_dir: PathBuf,
        workspace: String,
    ) -> Result<Self> {
        connection.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS saved_queries (
                 id INTEGER PRIMARY KEY,
                 workspace TEXT NOT NULL,
                 database_name TEXT NOT NULL,
                 name TEXT NOT NULL,
                 sql TEXT NOT NULL,
                 file_path TEXT NOT NULL DEFAULT '',
                 created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                 updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
             );
             CREATE TABLE IF NOT EXISTS query_history (
                 id INTEGER PRIMARY KEY,
                 workspace TEXT NOT NULL,
                 database_name TEXT NOT NULL,
                 sql TEXT NOT NULL,
                 success INTEGER NOT NULL,
                 duration_ms INTEGER,
                 error TEXT,
                 executed_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
             );
             CREATE TABLE IF NOT EXISTS open_query_tabs (
                 workspace TEXT NOT NULL,
                 database_name TEXT NOT NULL,
                 saved_query_id INTEGER NOT NULL,
                 position INTEGER NOT NULL,
                 active INTEGER NOT NULL DEFAULT 0,
                 PRIMARY KEY (workspace, database_name, saved_query_id)
             );
             CREATE TABLE IF NOT EXISTS connections (
                 id INTEGER PRIMARY KEY,
                 name TEXT NOT NULL,
                 connection TEXT NOT NULL UNIQUE,
                 last_used_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
             );
             CREATE TABLE IF NOT EXISTS settings (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );",
        )?;
        ensure_column(
            &connection,
            "saved_queries",
            "workspace",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        ensure_column(
            &connection,
            "query_history",
            "workspace",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        connection.execute_batch(
            "CREATE INDEX IF NOT EXISTS saved_queries_workspace_database
                 ON saved_queries(workspace, database_name, updated_at DESC);
             CREATE INDEX IF NOT EXISTS query_history_workspace_database
                 ON query_history(workspace, database_name, executed_at DESC);",
        )?;
        Ok(Self {
            connection,
            queries_dir,
            workspace,
        })
    }

    /// Records a successful connection. Callers must strip the password first.
    pub fn remember_connection(&self, name: &str, connection: &str) -> Result<()> {
        self.connection.execute(
            "INSERT INTO connections (name, connection) VALUES (?1, ?2)
             ON CONFLICT(connection) DO UPDATE
                 SET name = excluded.name, last_used_at = CURRENT_TIMESTAMP",
            params![name, connection],
        )?;
        Ok(())
    }

    pub fn connections(&self) -> Result<Vec<SavedConnection>> {
        let mut statement = self.connection.prepare(
            "SELECT id, name, connection, last_used_at FROM connections
             ORDER BY last_used_at DESC, id DESC",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(SavedConnection {
                id: row.get(0)?,
                name: row.get(1)?,
                connection: row.get(2)?,
                last_used_at: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn forget_connection(&self, id: i64) -> Result<()> {
        self.connection
            .execute("DELETE FROM connections WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .connection
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.connection.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn save_query(
        &mut self,
        existing_id: Option<i64>,
        database_name: &str,
        name: &str,
        sql: &str,
    ) -> Result<SavedQuery> {
        let transaction = self.connection.transaction()?;
        let (id, file_path) = if let Some(id) = existing_id {
            let file_path = transaction
                .query_row(
                    "SELECT file_path FROM saved_queries WHERE id = ?1",
                    [id],
                    |row| row.get::<_, String>(0),
                )
                .optional()?
                .filter(|path| !path.is_empty())
                .map(PathBuf::from)
                .filter(|path| path.starts_with(&self.queries_dir));
            let file_path = match file_path {
                Some(path) => path,
                None => query_path(&self.queries_dir, database_name, name, id)?,
            };
            transaction.execute(
                "UPDATE saved_queries SET workspace=?1, database_name=?2, name=?3, sql=?4,
                 file_path=?5, updated_at=CURRENT_TIMESTAMP WHERE id=?6",
                params![
                    self.workspace,
                    database_name,
                    name,
                    sql,
                    file_path.to_string_lossy(),
                    id
                ],
            )?;
            (id, file_path)
        } else {
            transaction.execute(
                "INSERT INTO saved_queries(workspace, database_name, name, sql)
                 VALUES (?1, ?2, ?3, ?4)",
                params![self.workspace, database_name, name, sql],
            )?;
            let id = transaction.last_insert_rowid();
            let file_path = query_path(&self.queries_dir, database_name, name, id)?;
            transaction.execute(
                "UPDATE saved_queries SET file_path=?1 WHERE id=?2",
                params![file_path.to_string_lossy(), id],
            )?;
            (id, file_path)
        };
        atomic_write(&file_path, sql)?;
        transaction.commit()?;
        Ok(SavedQuery {
            id,
            name: name.into(),
            sql: sql.into(),
            database_name: database_name.into(),
            file_path: file_path.to_string_lossy().into_owned(),
        })
    }

    pub fn saved_queries(&self, database_name: &str) -> Result<Vec<SavedQuery>> {
        let mut statement = self.connection.prepare(
            "SELECT id, name, sql, database_name, file_path FROM saved_queries
             WHERE workspace=?1 AND database_name=?2 ORDER BY updated_at DESC",
        )?;
        let rows = statement.query_map(params![self.workspace, database_name], |row| {
            Ok(SavedQuery {
                id: row.get(0)?,
                name: row.get(1)?,
                sql: row.get(2)?,
                database_name: row.get(3)?,
                file_path: row.get(4)?,
            })
        })?;
        Ok(rows
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .map(load_saved_file)
            .collect())
    }

    pub fn record_history(
        &self,
        database_name: &str,
        sql: &str,
        success: bool,
        duration_ms: Option<i64>,
        error: Option<&str>,
    ) -> Result<()> {
        self.connection.execute(
            "INSERT INTO query_history(
                 workspace, database_name, sql, success, duration_ms, error
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                self.workspace,
                database_name,
                sql,
                success,
                duration_ms,
                error
            ],
        )?;
        Ok(())
    }

    pub fn history(&self, database_name: &str, limit: usize) -> Result<Vec<HistoryEntry>> {
        let mut statement = self.connection.prepare(
            "SELECT id, sql, success, duration_ms, error, executed_at FROM query_history
             WHERE workspace=?1 AND database_name=?2 ORDER BY id DESC LIMIT ?3",
        )?;
        let rows = statement.query_map(
            params![self.workspace, database_name, limit as i64],
            |row| {
                Ok(HistoryEntry {
                    sql: row.get(1)?,
                    success: row.get(2)?,
                    duration_ms: row.get(3)?,
                    error: row.get(4)?,
                    executed_at: row.get(5)?,
                })
            },
        )?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn save_tab_session(&mut self, database_name: &str, tabs: &[(i64, bool)]) -> Result<()> {
        let transaction = self.connection.transaction()?;
        transaction.execute(
            "DELETE FROM open_query_tabs WHERE workspace=?1 AND database_name=?2",
            params![self.workspace, database_name],
        )?;
        for (position, (saved_query_id, active)) in tabs.iter().enumerate() {
            transaction.execute(
                "INSERT INTO open_query_tabs(
                     workspace, database_name, saved_query_id, position, active
                 ) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    self.workspace,
                    database_name,
                    saved_query_id,
                    position as i64,
                    active
                ],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn restore_tab_session(&self, database_name: &str) -> Result<Vec<(SavedQuery, bool)>> {
        let mut statement = self.connection.prepare(
            "SELECT q.id, q.name, q.sql, q.database_name, q.file_path, tabs.active
             FROM open_query_tabs tabs
             JOIN saved_queries q ON q.id = tabs.saved_query_id
             WHERE tabs.workspace=?1 AND tabs.database_name=?2
             ORDER BY tabs.position",
        )?;
        let rows = statement.query_map(params![self.workspace, database_name], |row| {
            Ok((
                SavedQuery {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    sql: row.get(2)?,
                    database_name: row.get(3)?,
                    file_path: row.get(4)?,
                },
                row.get(5)?,
            ))
        })?;
        Ok(rows
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .map(|(saved, active)| (load_saved_file(saved), active))
            .collect())
    }
}

/// Before the rename, data lived in `<data dir>/pgide/pgide.sqlite`. Move the database (with
/// its WAL files) and the query folder to the Mantra names once, when Mantra has no database
/// yet. The `mantra` folder itself may already exist: the log file is written there first.
fn move_legacy_data_dir(legacy: &Path, data_dir: &Path) -> Result<bool> {
    if data_dir.join("mantra.sqlite").exists() || !legacy.join("pgide.sqlite").exists() {
        return Ok(false);
    }
    fs::create_dir_all(data_dir).context("create the Mantra data folder")?;
    for suffix in ["", "-wal", "-shm"] {
        let old = legacy.join(format!("pgide.sqlite{suffix}"));
        if old.exists() {
            fs::rename(&old, data_dir.join(format!("mantra.sqlite{suffix}")))
                .context("move the pgide database to mantra")?;
        }
    }
    let queries = legacy.join("queries");
    if queries.exists() && !data_dir.join("queries").exists() {
        fs::rename(&queries, data_dir.join("queries")).context("move the pgide query folder")?;
    }
    // Leaves the old folder only if something unexpected is still in it.
    let _ = fs::remove_dir(legacy);
    Ok(true)
}

/// `<queries dir>/<database>/<name>-<id>.sql`, creating the database folder.
fn query_path(queries_dir: &Path, database_name: &str, name: &str, id: i64) -> Result<PathBuf> {
    let folder = queries_dir.join(slug(database_name));
    fs::create_dir_all(&folder).context("create the database query folder")?;
    Ok(folder.join(format!("{}-{id}.sql", slug(name))))
}

fn load_saved_file(mut saved: SavedQuery) -> SavedQuery {
    if let Ok(sql) = fs::read_to_string(&saved.file_path) {
        saved.sql = sql;
    }
    saved
}

fn ensure_column(
    connection: &Connection,
    table: &str,
    column: &str,
    definition: &str,
) -> Result<()> {
    let mut statement = connection.prepare(&format!("PRAGMA table_info({table})"))?;
    let columns = statement
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    if !columns.iter().any(|existing| existing == column) {
        connection.execute_batch(&format!(
            "ALTER TABLE {table} ADD COLUMN {column} {definition}"
        ))?;
    }
    Ok(())
}

fn slug(name: &str) -> String {
    let value = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>();
    let value = value
        .trim_matches('-')
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if value.is_empty() {
        "query".into()
    } else {
        value
    }
}

fn atomic_write(path: &Path, sql: &str) -> Result<()> {
    let temporary = path.with_extension("sql.tmp");
    fs::write(&temporary, sql).context("write saved query")?;
    fs::rename(&temporary, path).context("publish saved query")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn connections_and_settings_round_trip() {
        let storage = Storage::memory().unwrap();
        storage
            .remember_connection("db:5432/app", "postgres://me@db/app")
            .unwrap();
        storage
            .remember_connection("local", "postgres://localhost/x")
            .unwrap();
        storage
            .remember_connection("db:5432/app (renamed)", "postgres://me@db/app")
            .unwrap();
        let connections = storage.connections().unwrap();
        assert_eq!(connections.len(), 2);
        assert!(
            connections
                .iter()
                .any(|c| c.name == "db:5432/app (renamed)")
        );
        storage.forget_connection(connections[0].id).unwrap();
        assert_eq!(storage.connections().unwrap().len(), 1);

        assert_eq!(storage.setting("editor.keymap").unwrap(), None);
        storage.set_setting("editor.keymap", "vim").unwrap();
        storage.set_setting("editor.keymap", "standard").unwrap();
        assert_eq!(
            storage.setting("editor.keymap").unwrap().as_deref(),
            Some("standard")
        );
    }

    use super::*;

    #[test]
    fn saves_updates_and_lists_queries() {
        let mut storage = Storage::memory().unwrap();
        let saved = storage
            .save_query(None, "app", "Active Users", "SELECT 1;")
            .unwrap();
        storage
            .save_query(Some(saved.id), "app", "Active Users", "SELECT 2;")
            .unwrap();
        let queries = storage.saved_queries("app").unwrap();
        assert_eq!(queries.len(), 1);
        assert_eq!(queries[0].sql, "SELECT 2;");
        assert!(Path::new(&queries[0].file_path).exists());
    }

    #[test]
    fn history_is_scoped_to_database() {
        let storage = Storage::memory().unwrap();
        storage
            .record_history("one", "SELECT 1", true, Some(1), None)
            .unwrap();
        storage
            .record_history("two", "SELECT 2", false, None, Some("failed"))
            .unwrap();
        assert_eq!(storage.history("one", 100).unwrap().len(), 1);
    }

    #[test]
    fn queries_from_any_start_directory_are_adopted_per_database() {
        let root = std::env::temp_dir().join(format!("mantra-scope-{}", uuid::Uuid::new_v4()));
        let database = root.join("storage.sqlite");
        let old_project = root.join("project").join(".pgide").join("queries");
        let global = root.join("global");
        fs::create_dir_all(&old_project).unwrap();
        fs::create_dir_all(&global).unwrap();
        let mut old = Storage::from_connection(
            Connection::open(&database).unwrap(),
            old_project.clone(),
            "/some/project".into(),
        )
        .unwrap();
        let saved = old.save_query(None, "app", "Old one", "SELECT 1;").unwrap();
        old.save_query(None, "other", "Elsewhere", "SELECT 2;")
            .unwrap();
        fs::write(&saved.file_path, "SELECT 'edited on disk';").unwrap();

        let mut global_store = Storage::from_connection(
            Connection::open(&database).unwrap(),
            global.clone(),
            "".into(),
        )
        .unwrap();
        global_store.adopt_workspace_queries().unwrap();

        let app = global_store.saved_queries("app").unwrap();
        assert_eq!(app.len(), 1, "other databases' queries stay hidden");
        assert_eq!(app[0].sql, "SELECT 'edited on disk';");
        assert!(
            app[0]
                .file_path
                .starts_with(global.join("app").to_str().unwrap())
        );
        assert!(Path::new(&saved.file_path).exists(), "old files are kept");

        let new = global_store
            .save_query(None, "app", "New one", "SELECT 3;")
            .unwrap();
        assert!(
            new.file_path
                .starts_with(global.join("app").to_str().unwrap())
        );
        assert_eq!(global_store.saved_queries("app").unwrap().len(), 2);
    }

    #[test]
    fn the_pgide_data_folder_moves_to_mantra_once() {
        let root = std::env::temp_dir().join(format!("mantra-rename-{}", uuid::Uuid::new_v4()));
        let legacy = root.join("pgide");
        fs::create_dir_all(legacy.join("queries")).unwrap();
        fs::write(legacy.join("pgide.sqlite"), "db").unwrap();
        fs::write(legacy.join("pgide.sqlite-wal"), "wal").unwrap();
        let data_dir = root.join("mantra");
        // The log file creates the mantra folder before storage opens.
        fs::create_dir_all(&data_dir).unwrap();
        fs::write(data_dir.join("mantra.log"), "log").unwrap();

        assert!(move_legacy_data_dir(&legacy, &data_dir).unwrap());
        assert!(data_dir.join("queries").exists());
        assert!(!legacy.exists());
        assert_eq!(
            fs::read_to_string(data_dir.join("mantra.sqlite")).unwrap(),
            "db"
        );
        assert_eq!(
            fs::read_to_string(data_dir.join("mantra.sqlite-wal")).unwrap(),
            "wal"
        );
        assert!(!move_legacy_data_dir(&legacy, &data_dir).unwrap());
    }

    #[test]
    fn saved_tab_session_restores_active_file_backed_query() {
        let mut storage = Storage::memory().unwrap();
        let first = storage
            .save_query(None, "app", "First", "SELECT 1;")
            .unwrap();
        let second = storage
            .save_query(None, "app", "Second", "SELECT 2;")
            .unwrap();
        storage
            .save_tab_session("app", &[(first.id, false), (second.id, true)])
            .unwrap();

        let restored = storage.restore_tab_session("app").unwrap();

        assert_eq!(restored.len(), 2);
        assert_eq!(restored[0].0.name, "First");
        assert!(!restored[0].1);
        assert_eq!(restored[1].0.name, "Second");
        assert!(restored[1].1);
    }
}

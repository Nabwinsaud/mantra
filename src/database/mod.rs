pub mod connection;

use std::{
    collections::BTreeMap,
    future::Future,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use connection::{ConnectError, ConnectTarget, chain};
use tokio_postgres_rustls::MakeRustlsConnect;

use futures_util::{TryStreamExt, pin_mut};
use serde::Serialize;
use sqlparser::{
    ast::{SetExpr, Statement},
    dialect::PostgreSqlDialect,
    parser::Parser,
};
use tokio::sync::mpsc;
use tokio_postgres::{
    CancelToken, Client, Column, GenericClient, NoTls, Row,
    error::ErrorPosition,
    types::{FromSql, Type},
};

#[derive(Debug, Clone)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub elapsed: Duration,
    pub sources: Vec<Option<ResultColumnSource>>,
    pub command_status: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ResultColumnSource {
    pub schema: String,
    pub table: String,
    pub column: String,
    pub primary_key: Vec<ResultKeyColumn>,
}

#[derive(Debug, Clone)]
pub struct ResultKeyColumn {
    pub name: String,
    pub result_index: usize,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct DatabaseCatalog {
    pub schemas: Vec<SchemaCatalog>,
    /// `schema.table.column` for each index's leading column.
    pub indexed: Vec<String>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct SchemaCatalog {
    pub name: String,
    pub tables: Vec<String>,
    pub views: Vec<String>,
    pub functions: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct TableDetails {
    pub schema: String,
    pub name: String,
    pub columns: Vec<TableColumn>,
    pub constraints: Vec<TableConstraint>,
    pub indexes: Vec<TableIndex>,
    pub estimated_rows: i64,
    pub table_size: String,
    pub indexes_size: String,
    pub total_size: String,
}

#[derive(Debug, Clone)]
pub struct TableColumn {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub default: Option<String>,
    pub key: Option<String>,
    pub comment: Option<String>,
    pub enum_values: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct TableConstraint {
    pub name: String,
    pub kind: String,
    pub definition: String,
}

#[derive(Debug, Clone)]
pub struct TableIndex {
    pub name: String,
    pub definition: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SchemaDiagram {
    pub database: String,
    pub tables: Vec<DiagramTable>,
    pub relationships: Vec<DiagramRelationship>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiagramTable {
    pub schema: String,
    pub name: String,
    pub kind: String,
    pub estimated_rows: i64,
    pub columns: Vec<DiagramColumn>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiagramColumn {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub default: Option<String>,
    pub comment: Option<String>,
    pub primary_key: bool,
    pub unique: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiagramRelationship {
    pub name: String,
    pub source_schema: String,
    pub source_table: String,
    pub source_columns: Vec<String>,
    pub target_schema: String,
    pub target_table: String,
    pub target_columns: Vec<String>,
    pub source_optional: bool,
    pub source_unique: bool,
    pub on_update: String,
    pub on_delete: String,
}

#[derive(Debug)]
pub enum DatabaseEvent {
    Connected {
        database_name: String,
        completion_items: Vec<String>,
        relation_items: Vec<String>,
        catalog: DatabaseCatalog,
        server: ServerInfo,
        cancel: Option<CancelHandle>,
    },
    ConnectionFailed {
        message: String,
        needs_password: bool,
    },
    /// The established connection ended (server restart, network or tunnel drop).
    ConnectionLost(String),
    ReadOnlyChanged(bool),
    QueryFinished(QueryResult),
    TransactionFinished {
        elapsed: Duration,
        /// The last statement's outcome: its rows, or its command status.
        result: Option<QueryResult>,
        statements: usize,
        completion_items: Vec<String>,
        relation_items: Vec<String>,
        catalog: DatabaseCatalog,
    },
    QueryFailed(String),
    TableInspected(TableDetails),
    TableInspectionFailed(String),
    SchemaDiagramLoaded(SchemaDiagram),
    SchemaDiagramFailed(String),
    /// The server answered a heartbeat.
    Alive,
    /// How many rows `sql` would change, or the error running it would hit.
    RowEstimate {
        sql: String,
        /// Rows, and whether that is an exact count rather than the planner's estimate.
        result: Result<(u64, bool), String>,
    },
}

enum DatabaseCommand {
    Connect {
        url: String,
        password: Option<String>,
        read_only: bool,
    },
    SetReadOnly(bool),
    Execute(String),
    ExecuteTransaction(String),
    InspectTable {
        schema: String,
        table: String,
    },
    LoadSchemaDiagram,
    Ping,
    /// Plans (never runs) an UPDATE or DELETE to estimate how many rows it changes.
    EstimateRows(String),
}

/// How long a heartbeat may go unanswered before the connection counts as lost.
const PING_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a whole connection attempt (socket, TLS, login) may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone)]
pub struct DatabaseService {
    commands: mpsc::Sender<DatabaseCommand>,
}

impl DatabaseService {
    pub fn spawn() -> (Self, mpsc::Receiver<DatabaseEvent>) {
        let (commands_tx, mut commands_rx) = mpsc::channel(16);
        let (events_tx, events_rx) = mpsc::channel(16);

        tokio::spawn(async move {
            let mut client: Option<Client> = None;
            let mut generation = 0_u64;
            let live_generation = Arc::new(AtomicU64::new(0));
            while let Some(command) = commands_rx.recv().await {
                match command {
                    DatabaseCommand::SetReadOnly(read_only) => {
                        let Some(active_client) = client.as_ref() else {
                            continue;
                        };
                        let event = match set_read_only(active_client, read_only).await {
                            Ok(()) => DatabaseEvent::ReadOnlyChanged(read_only),
                            Err(error) => DatabaseEvent::QueryFailed(safe_error(&error)),
                        };
                        let _ = events_tx.send(event).await;
                    }
                    DatabaseCommand::Connect {
                        url,
                        password,
                        read_only,
                    } => {
                        generation += 1;
                        live_generation.store(generation, Ordering::SeqCst);
                        client = None;
                        // A tunnel accepts the socket at once even when nothing answers behind
                        // it, so the whole handshake gets a deadline.
                        match tokio::time::timeout(
                            CONNECT_TIMEOUT,
                            open_connection(
                                &url,
                                password.as_deref(),
                                generation,
                                &live_generation,
                                &events_tx,
                            ),
                        )
                        .await
                        {
                            Err(_) => {
                                let _ = events_tx
                                    .send(DatabaseEvent::ConnectionFailed {
                                        message: format!(
                                            "no answer from the server within {}s",
                                            CONNECT_TIMEOUT.as_secs()
                                        ),
                                        needs_password: false,
                                    })
                                    .await;
                            }
                            Ok(Ok((new_client, server, cancel_handle))) => {
                                if read_only
                                    && let Err(error) = set_read_only(&new_client, true).await
                                {
                                    let _ = events_tx
                                        .send(DatabaseEvent::ConnectionFailed {
                                            message: format!(
                                                "Could not enable read-only mode: {}",
                                                safe_error(&error)
                                            ),
                                            needs_password: false,
                                        })
                                        .await;
                                    continue;
                                }
                                // Pipelined on one connection, so a slow link pays one round trip.
                                let (database_name, (completion_items, relation_items), catalog) = tokio::join!(
                                    new_client.query_one("SELECT current_database()", &[]),
                                    load_completion_items(&new_client),
                                    load_catalog(&new_client),
                                );
                                let database_name = database_name
                                    .ok()
                                    .and_then(|row| row.try_get::<_, String>(0).ok())
                                    .unwrap_or_else(|| "postgres".into());
                                client = Some(new_client);
                                let _ = events_tx
                                    .send(DatabaseEvent::Connected {
                                        database_name,
                                        completion_items,
                                        relation_items,
                                        catalog,
                                        server,
                                        cancel: Some(cancel_handle),
                                    })
                                    .await;
                            }
                            Ok(Err(error)) => {
                                let _ = events_tx
                                    .send(DatabaseEvent::ConnectionFailed {
                                        message: error.display(),
                                        needs_password: error.needs_password,
                                    })
                                    .await;
                            }
                        }
                    }
                    DatabaseCommand::Execute(sql) => {
                        let Some(active_client) = client.as_ref() else {
                            let _ = events_tx
                                .send(DatabaseEvent::QueryFailed("not connected".into()))
                                .await;
                            continue;
                        };
                        match execute_query(active_client, &sql).await {
                            Ok(result) => {
                                let _ = events_tx.send(DatabaseEvent::QueryFinished(result)).await;
                            }
                            Err(error) => {
                                let mut message = safe_error(&error);
                                if let Some(ErrorPosition::Original(position)) =
                                    error.as_db_error().and_then(|db| db.position())
                                {
                                    message.push_str(&error_location(&sql, *position as usize));
                                }
                                let _ = events_tx.send(DatabaseEvent::QueryFailed(message)).await;
                            }
                        }
                    }
                    DatabaseCommand::ExecuteTransaction(sql) => {
                        let Some(active_client) = client.as_mut() else {
                            let _ = events_tx
                                .send(DatabaseEvent::QueryFailed("not connected".into()))
                                .await;
                            continue;
                        };
                        let started = Instant::now();
                        let transaction = match active_client.transaction().await {
                            Ok(transaction) => transaction,
                            Err(error) => {
                                let _ = events_tx
                                    .send(DatabaseEvent::QueryFailed(safe_error(&error)))
                                    .await;
                                continue;
                            }
                        };
                        // Run all but the last statement as a batch, then the last one as a
                        // query so its rows (if any) can be shown.
                        let statements = crate::sql::statement::all(&sql);
                        let count = statements.as_ref().map_or(1, Vec::len);
                        let outcome = match statements.as_deref() {
                            Some([prefix @ .., last]) => {
                                let mut outcome = Ok(None);
                                for statement in prefix {
                                    if let Err(error) = transaction.batch_execute(statement).await {
                                        outcome = Err(error);
                                        break;
                                    }
                                }
                                match outcome {
                                    Ok(_) => execute_query(&transaction, last).await.map(Some),
                                    error => error,
                                }
                            }
                            _ => transaction.batch_execute(&sql).await.map(|()| None),
                        };
                        match outcome {
                            Ok(result) => match transaction.commit().await {
                                Ok(()) => {
                                    let elapsed = started.elapsed();
                                    let (completion_items, relation_items) =
                                        load_completion_items(active_client).await;
                                    let catalog = load_catalog(active_client).await;
                                    let _ = events_tx
                                        .send(DatabaseEvent::TransactionFinished {
                                            elapsed,
                                            result,
                                            statements: count,
                                            completion_items,
                                            relation_items,
                                            catalog,
                                        })
                                        .await;
                                }
                                Err(error) => {
                                    let _ = events_tx
                                        .send(DatabaseEvent::QueryFailed(format!(
                                            "Transaction was not committed: {}",
                                            safe_error(&error)
                                        )))
                                        .await;
                                }
                            },
                            Err(error) => {
                                let message = safe_error(&error);
                                let rollback_error = transaction.rollback().await.err();
                                let message = rollback_error.map_or_else(
                                    || format!("Transaction rolled back: {message}"),
                                    |rollback_error| {
                                        format!(
                                            "Transaction failed: {message}; rollback also failed: {}",
                                            safe_error(&rollback_error)
                                        )
                                    },
                                );
                                let _ = events_tx.send(DatabaseEvent::QueryFailed(message)).await;
                            }
                        }
                    }
                    DatabaseCommand::InspectTable { schema, table } => {
                        let Some(active_client) = client.as_ref() else {
                            let _ = events_tx
                                .send(DatabaseEvent::TableInspectionFailed("not connected".into()))
                                .await;
                            continue;
                        };
                        match inspect_table(active_client, &schema, &table).await {
                            Ok(details) => {
                                let _ =
                                    events_tx.send(DatabaseEvent::TableInspected(details)).await;
                            }
                            Err(error) => {
                                let _ = events_tx
                                    .send(DatabaseEvent::TableInspectionFailed(safe_error(&error)))
                                    .await;
                            }
                        }
                    }
                    // A tunnel that dies quietly keeps the local socket open, so only a real
                    // round trip shows the server is gone.
                    DatabaseCommand::Ping => {
                        let Some(active_client) = client.as_ref() else {
                            continue;
                        };
                        let lost = match tokio::time::timeout(
                            PING_TIMEOUT,
                            active_client.simple_query("SELECT 1"),
                        )
                        .await
                        {
                            Ok(Ok(_)) => None,
                            Ok(Err(error)) if error.is_closed() => Some(chain(&error)),
                            Ok(Err(_)) => None,
                            Err(_) => Some(format!(
                                "no answer from the server for {}s",
                                PING_TIMEOUT.as_secs()
                            )),
                        };
                        let event = match lost {
                            Some(reason) => {
                                // Retire this connection so its watcher stays quiet.
                                generation += 1;
                                live_generation.store(generation, Ordering::SeqCst);
                                client = None;
                                DatabaseEvent::ConnectionLost(reason)
                            }
                            None => DatabaseEvent::Alive,
                        };
                        let _ = events_tx.send(event).await;
                    }
                    DatabaseCommand::EstimateRows(sql) => {
                        let Some(active_client) = client.as_ref() else {
                            continue;
                        };
                        // Plain EXPLAIN plans the statement; it never executes it.
                        let explain =
                            format!("EXPLAIN (FORMAT JSON) {}", sql.trim().trim_end_matches(';'));
                        let mut result = match active_client.query_one(explain.as_str(), &[]).await
                        {
                            Ok(row) => row
                                .try_get::<_, serde_json::Value>(0)
                                .map_err(|error| safe_error(&error))
                                .and_then(|plan| {
                                    planned_rows(&plan)
                                        .map(|rows| (rows, false))
                                        .ok_or_else(|| "no estimate".to_owned())
                                }),
                            Err(error) => Err(safe_error(&error)),
                        };
                        // An exact count when it is cheap: read-only and cut off after 2s.
                        if result.is_ok()
                            && let Some(count) = crate::sql::risk::count_query(&sql)
                        {
                            let batch = format!(
                                "BEGIN READ ONLY; SET LOCAL statement_timeout = '2s'; {count}; COMMIT"
                            );
                            match active_client.simple_query(&batch).await {
                                Ok(messages) => {
                                    let exact = messages.iter().find_map(|message| match message {
                                        tokio_postgres::SimpleQueryMessage::Row(row) => {
                                            row.get(0)?.parse::<u64>().ok()
                                        }
                                        _ => None,
                                    });
                                    if let Some(rows) = exact {
                                        result = Ok((rows, true));
                                    }
                                }
                                Err(_) => {
                                    let _ = active_client.batch_execute("ROLLBACK").await;
                                }
                            }
                        }
                        let _ = events_tx
                            .send(DatabaseEvent::RowEstimate { sql, result })
                            .await;
                    }
                    DatabaseCommand::LoadSchemaDiagram => {
                        let Some(active_client) = client.as_ref() else {
                            let _ = events_tx
                                .send(DatabaseEvent::SchemaDiagramFailed("not connected".into()))
                                .await;
                            continue;
                        };
                        match load_schema_diagram(active_client).await {
                            Ok(diagram) => {
                                let _ = events_tx
                                    .send(DatabaseEvent::SchemaDiagramLoaded(diagram))
                                    .await;
                            }
                            Err(error) => {
                                let _ = events_tx
                                    .send(DatabaseEvent::SchemaDiagramFailed(safe_error(&error)))
                                    .await;
                            }
                        }
                    }
                }
            }
        });

        (
            Self {
                commands: commands_tx,
            },
            events_rx,
        )
    }

    pub async fn connect(
        &self,
        url: String,
        password: Option<String>,
        read_only: bool,
    ) -> Result<(), mpsc::error::SendError<()>> {
        self.commands
            .send(DatabaseCommand::Connect {
                url,
                password,
                read_only,
            })
            .await
            .map_err(|_| mpsc::error::SendError(()))
    }

    pub async fn set_read_only(&self, read_only: bool) -> Result<(), mpsc::error::SendError<()>> {
        self.commands
            .send(DatabaseCommand::SetReadOnly(read_only))
            .await
            .map_err(|_| mpsc::error::SendError(()))
    }

    pub async fn execute(&self, sql: String) -> Result<(), mpsc::error::SendError<()>> {
        self.commands
            .send(DatabaseCommand::Execute(sql))
            .await
            .map_err(|_| mpsc::error::SendError(()))
    }

    pub async fn execute_transaction(&self, sql: String) -> Result<(), mpsc::error::SendError<()>> {
        self.commands
            .send(DatabaseCommand::ExecuteTransaction(sql))
            .await
            .map_err(|_| mpsc::error::SendError(()))
    }

    pub async fn inspect_table(
        &self,
        schema: String,
        table: String,
    ) -> Result<(), mpsc::error::SendError<()>> {
        self.commands
            .send(DatabaseCommand::InspectTable { schema, table })
            .await
            .map_err(|_| mpsc::error::SendError(()))
    }

    pub async fn ping(&self) -> Result<(), mpsc::error::SendError<()>> {
        self.commands
            .send(DatabaseCommand::Ping)
            .await
            .map_err(|_| mpsc::error::SendError(()))
    }

    pub async fn estimate_rows(&self, sql: String) -> Result<(), mpsc::error::SendError<()>> {
        self.commands
            .send(DatabaseCommand::EstimateRows(sql))
            .await
            .map_err(|_| mpsc::error::SendError(()))
    }

    pub async fn load_schema_diagram(&self) -> Result<(), mpsc::error::SendError<()>> {
        self.commands
            .send(DatabaseCommand::LoadSchemaDiagram)
            .await
            .map_err(|_| mpsc::error::SendError(()))
    }
}

/// Credential-free facts about the connected server, shown in the status line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerInfo {
    pub endpoint: String,
    pub version: String,
    pub encrypted: bool,
    pub local: bool,
}

/// Cancels the running statement through PostgreSQL's out-of-band cancel protocol.
#[derive(Clone)]
pub struct CancelHandle {
    token: CancelToken,
    tls: Option<Arc<rustls::ClientConfig>>,
}

impl std::fmt::Debug for CancelHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("CancelHandle")
    }
}

impl CancelHandle {
    pub fn cancel(&self) {
        let handle = self.clone();
        tokio::spawn(async move {
            let result = match handle.tls {
                Some(config) => {
                    handle
                        .token
                        .cancel_query(MakeRustlsConnect::new(config.as_ref().clone()))
                        .await
                }
                None => handle.token.cancel_query(NoTls).await,
            };
            if let Err(error) = result {
                tracing::warn!(error = %chain(&error), "query cancellation failed");
            }
        });
    }
}

async fn open_connection(
    url: &str,
    password: Option<&str>,
    generation: u64,
    live_generation: &Arc<AtomicU64>,
    events: &mpsc::Sender<DatabaseEvent>,
) -> Result<(Client, ServerInfo, CancelHandle), ConnectError> {
    let mut target = ConnectTarget::parse(url)?;
    if let Some(password) = password {
        target.config.password(password);
    }
    // Notice a silently dead tunnel or network in about a minute, not the OS default of two
    // hours; values set in the connection string win.
    if target.config.get_keepalives_idle() == Duration::from_secs(2 * 60 * 60) {
        target.config.keepalives_idle(Duration::from_secs(30));
    }
    if target.config.get_keepalives_interval().is_none() {
        target.config.keepalives_interval(Duration::from_secs(10));
    }
    if target.config.get_keepalives_retries().is_none() {
        target.config.keepalives_retries(3);
    }
    // A tunnel can accept the TCP connection while nothing answers behind it.
    if target.config.get_connect_timeout().is_none() {
        target.config.connect_timeout(Duration::from_secs(15));
    }
    let tls = target.tls_config()?.map(Arc::new);
    let client = match &tls {
        Some(config) => {
            let (client, connection) = target
                .config
                .connect(MakeRustlsConnect::new(config.as_ref().clone()))
                .await
                .map_err(|error| ConnectError::from_driver(&error, &target))?;
            watch_connection(connection, generation, live_generation, events);
            client
        }
        None => {
            let (client, connection) = target
                .config
                .connect(NoTls)
                .await
                .map_err(|error| ConnectError::from_driver(&error, &target))?;
            watch_connection(connection, generation, live_generation, events);
            client
        }
    };
    let version = client
        .query_one("SHOW server_version", &[])
        .await
        .ok()
        .and_then(|row| row.try_get::<_, String>(0).ok())
        .map(|version| version.split_whitespace().next().unwrap_or("").to_owned())
        .unwrap_or_default();
    let encrypted = client
        .query_opt(
            "SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()",
            &[],
        )
        .await
        .ok()
        .flatten()
        .and_then(|row| row.try_get::<_, bool>(0).ok())
        .unwrap_or(false);
    let server = ServerInfo {
        endpoint: target.describe(),
        version,
        encrypted,
        local: target.host_is_local(),
    };
    let cancel = CancelHandle {
        token: client.cancel_token(),
        tls,
    };
    Ok((client, server, cancel))
}

/// Drives the connection and reports when the current connection ends unexpectedly.
fn watch_connection<F>(
    connection: F,
    generation: u64,
    live_generation: &Arc<AtomicU64>,
    events: &mpsc::Sender<DatabaseEvent>,
) where
    F: Future<Output = Result<(), tokio_postgres::Error>> + Send + 'static,
{
    let live_generation = Arc::clone(live_generation);
    let events = events.clone();
    tokio::spawn(async move {
        let result = connection.await;
        if live_generation.load(Ordering::SeqCst) != generation {
            return;
        }
        let reason = match result {
            Ok(()) => "the server closed the connection".to_owned(),
            Err(error) => error
                .as_db_error()
                .map_or_else(|| chain(&error), |db| db.message().to_owned()),
        };
        tracing::warn!(%reason, "PostgreSQL connection ended");
        let _ = events.send(DatabaseEvent::ConnectionLost(reason)).await;
    });
}

impl QueryResult {
    fn from_rows(
        columns: Vec<String>,
        sources: Vec<Option<ResultColumnSource>>,
        rows: Vec<Vec<String>>,
        elapsed: Duration,
        command_status: Option<String>,
    ) -> Self {
        Self {
            columns,
            rows,
            elapsed,
            sources,
            command_status,
        }
    }
}

/// Rows kept per result; the rest are counted but not stored.
pub const MAX_RESULT_ROWS: usize = 10_000;

async fn execute_query(
    client: &impl GenericClient,
    sql: &str,
) -> Result<QueryResult, tokio_postgres::Error> {
    let started = Instant::now();
    let statement = client.prepare(sql).await?;
    let columns = statement
        .columns()
        .iter()
        .map(|column| column.name().to_owned())
        .collect();
    let sources = load_result_sources(client, statement.columns()).await;
    // Drain one execution, retaining both RETURNING rows and PostgreSQL's
    // command-completion count. Never execute a write again to obtain its count.
    let stream = client
        .query_raw(&statement, std::iter::empty::<&str>())
        .await?;
    pin_mut!(stream);
    // Keep at most MAX_RESULT_ROWS in memory; count the rest so a huge SELECT cannot
    // exhaust memory or freeze the grid. Ctrl-C still cancels a long transfer.
    let mut rows = Vec::new();
    let mut total = 0_usize;
    while let Some(row) = stream.try_next().await? {
        total += 1;
        if rows.len() < MAX_RESULT_ROWS {
            rows.push(
                (0..row.len())
                    .map(|index| display_cell(&row, index))
                    .collect(),
            );
        }
    }
    let command_status =
        command_status(sql, stream.rows_affected(), statement.columns().is_empty()).or_else(|| {
            (total > rows.len()).then(|| {
                format!(
                    "Showing the first {} of {total} rows · add LIMIT/OFFSET to see others",
                    rows.len()
                )
            })
        });
    Ok(QueryResult::from_rows(
        columns,
        sources,
        rows,
        started.elapsed(),
        command_status,
    ))
}

fn mutation_verb(statement: &Statement) -> Option<&'static str> {
    match statement {
        Statement::Insert(_) => Some("inserted"),
        Statement::Update(_) => Some("updated"),
        Statement::Delete(_) => Some("deleted"),
        Statement::Merge(_) => Some("affected"),
        Statement::Query(query) => match query.body.as_ref() {
            SetExpr::Insert(statement)
            | SetExpr::Update(statement)
            | SetExpr::Delete(statement)
            | SetExpr::Merge(statement) => mutation_verb(statement),
            _ => None,
        },
        _ => None,
    }
}

fn command_status(sql: &str, affected: Option<u64>, no_columns: bool) -> Option<String> {
    let parsed = Parser::parse_sql(&PostgreSqlDialect {}, sql).ok();
    let verb = parsed
        .as_ref()
        .and_then(|statements| statements.first())
        .and_then(mutation_verb);
    if let (Some(verb), Some(count)) = (verb, affected) {
        Some(format!(
            "{count} {} {verb}",
            if count == 1 { "row" } else { "rows" }
        ))
    } else if no_columns {
        Some(match affected.filter(|count| *count > 0) {
            Some(count) => format!(
                "{count} {} affected",
                if count == 1 { "row" } else { "rows" }
            ),
            None => "Statement completed".into(),
        })
    } else {
        None
    }
}

async fn load_result_sources(
    client: &impl GenericClient,
    columns: &[Column],
) -> Vec<Option<ResultColumnSource>> {
    let mut tables = BTreeMap::new();
    for oid in columns.iter().filter_map(Column::table_oid) {
        if tables.contains_key(&oid) {
            continue;
        }
        if let Some(table) = load_result_table(client, oid).await {
            tables.insert(oid, table);
        }
    }

    columns
        .iter()
        .map(|column| {
            let oid = column.table_oid()?;
            let column_id = column.column_id()?;
            let table = tables.get(&oid)?;
            let source_column = table
                .columns
                .iter()
                .find(|(attribute, _)| *attribute == column_id)?
                .1
                .clone();
            let primary_key = table
                .primary_key
                .iter()
                .map(|(attribute, name)| {
                    columns
                        .iter()
                        .position(|candidate| {
                            candidate.table_oid() == Some(oid)
                                && candidate.column_id() == Some(*attribute)
                        })
                        .map(|result_index| ResultKeyColumn {
                            name: name.clone(),
                            result_index,
                        })
                })
                .collect::<Option<Vec<_>>>()?;
            (!primary_key.is_empty()).then(|| ResultColumnSource {
                schema: table.schema.clone(),
                table: table.table.clone(),
                column: source_column,
                primary_key,
            })
        })
        .collect()
}

struct ResultTable {
    schema: String,
    table: String,
    columns: Vec<(i16, String)>,
    primary_key: Vec<(i16, String)>,
}

async fn load_result_table(client: &impl GenericClient, oid: u32) -> Option<ResultTable> {
    let rows = client
        .query(
            "SELECT n.nspname, c.relname, a.attnum, a.attname,
                    EXISTS (
                        SELECT 1 FROM pg_index i
                        WHERE i.indrelid = c.oid AND i.indisprimary
                          AND a.attnum = ANY(i.indkey)
                    ) AS is_primary
             FROM pg_class c
             JOIN pg_namespace n ON n.oid = c.relnamespace
             JOIN pg_attribute a ON a.attrelid = c.oid
             WHERE c.oid = $1::oid AND a.attnum > 0 AND NOT a.attisdropped
             ORDER BY a.attnum",
            &[&oid],
        )
        .await
        .ok()?;
    let first = rows.first()?;
    let mut table = ResultTable {
        schema: first.get(0),
        table: first.get(1),
        columns: Vec::new(),
        primary_key: Vec::new(),
    };
    for row in rows {
        let attribute: i16 = row.get(2);
        let name: String = row.get(3);
        table.columns.push((attribute, name.clone()));
        if row.get(4) {
            table.primary_key.push((attribute, name));
        }
    }
    Some(table)
}

fn display_cell(row: &Row, index: usize) -> String {
    let kind = row
        .columns()
        .get(index)
        .map(|column| column.type_())
        .unwrap_or(&Type::UNKNOWN);
    match *kind {
        Type::BOOL => format_optional(row.try_get::<_, Option<bool>>(index)),
        Type::INT2 => format_optional(row.try_get::<_, Option<i16>>(index)),
        Type::INT4 => format_optional(row.try_get::<_, Option<i32>>(index)),
        Type::INT8 => format_optional(row.try_get::<_, Option<i64>>(index)),
        Type::FLOAT4 => format_optional(row.try_get::<_, Option<f32>>(index)),
        Type::FLOAT8 => format_optional(row.try_get::<_, Option<f64>>(index)),
        Type::NUMERIC => format_optional(row.try_get::<_, Option<PgNumeric>>(index)),
        Type::UUID => format_optional(row.try_get::<_, Option<uuid::Uuid>>(index)),
        Type::TIMESTAMP => format_optional(row.try_get::<_, Option<chrono::NaiveDateTime>>(index)),
        Type::TIMESTAMPTZ => {
            format_optional(row.try_get::<_, Option<chrono::DateTime<chrono::Utc>>>(index))
        }
        Type::DATE => format_optional(row.try_get::<_, Option<chrono::NaiveDate>>(index)),
        Type::TIME => format_optional(row.try_get::<_, Option<chrono::NaiveTime>>(index)),
        Type::JSON | Type::JSONB => {
            format_optional(row.try_get::<_, Option<serde_json::Value>>(index))
        }
        Type::BYTEA => row
            .try_get::<_, Option<Vec<u8>>>(index)
            .map(|value| {
                value.map_or_else(
                    || crate::results::NULL.into(),
                    |bytes| format!("<{} bytes>", bytes.len()),
                )
            })
            .unwrap_or_else(|_| "<bytea>".into()),
        Type::TEXT | Type::VARCHAR | Type::BPCHAR | Type::NAME => {
            format_optional(row.try_get::<_, Option<String>>(index))
        }
        _ => row
            .try_get::<_, Option<RawValue>>(index)
            .map(|value| value.map_or_else(|| crate::results::NULL.into(), |raw| raw.0))
            .unwrap_or_else(|_| format!("<{}>", type_name(row, index))),
    }
}

#[derive(Debug)]
struct PgNumeric(String);

impl std::fmt::Display for PgNumeric {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl<'a> FromSql<'a> for PgNumeric {
    fn from_sql(
        _ty: &Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        decode_numeric(raw)
            .map(Self)
            .ok_or_else(|| "invalid PostgreSQL numeric value".into())
    }

    fn accepts(ty: &Type) -> bool {
        *ty == Type::NUMERIC
    }
}

fn decode_numeric(raw: &[u8]) -> Option<String> {
    const POSITIVE: u16 = 0x0000;
    const NEGATIVE: u16 = 0x4000;
    const NAN: u16 = 0xC000;
    const POSITIVE_INFINITY: u16 = 0xD000;
    const NEGATIVE_INFINITY: u16 = 0xF000;

    if raw.len() < 8 {
        return None;
    }
    let digits_count = u16::from_be_bytes([raw[0], raw[1]]) as usize;
    let weight = i16::from_be_bytes([raw[2], raw[3]]) as i32;
    let sign = u16::from_be_bytes([raw[4], raw[5]]);
    let scale = u16::from_be_bytes([raw[6], raw[7]]) as usize;
    if raw.len() != 8 + digits_count * 2 {
        return None;
    }
    match sign {
        NAN => return Some("NaN".into()),
        POSITIVE_INFINITY => return Some("Infinity".into()),
        NEGATIVE_INFINITY => return Some("-Infinity".into()),
        POSITIVE | NEGATIVE => {}
        _ => return None,
    }

    let digits = raw[8..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|bytes| u16::from_be_bytes(*bytes))
        .collect::<Vec<_>>();
    if digits.iter().any(|digit| *digit > 9_999) {
        return None;
    }
    let digit_at = |position: i32| {
        let index = weight - position;
        usize::try_from(index)
            .ok()
            .and_then(|index| digits.get(index))
            .copied()
            .unwrap_or(0)
    };

    let mut value = String::new();
    if sign == NEGATIVE && digits.iter().any(|digit| *digit != 0) {
        value.push('-');
    }
    if weight < 0 {
        value.push('0');
    } else {
        for position in (0..=weight).rev() {
            let digit = digit_at(position);
            if position == weight {
                value.push_str(&digit.to_string());
            } else {
                value.push_str(&format!("{digit:04}"));
            }
        }
    }
    if scale > 0 {
        value.push('.');
        let groups = scale.div_ceil(4);
        for group in 1..=groups {
            value.push_str(&format!("{:04}", digit_at(-(group as i32))));
        }
        value.truncate(value.len() - (groups * 4 - scale));
    }
    Some(value)
}

#[derive(Debug)]
struct RawValue(String);

impl<'a> FromSql<'a> for RawValue {
    fn from_sql(
        _ty: &Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(Self(String::from_utf8_lossy(raw).into_owned()))
    }

    fn accepts(_ty: &Type) -> bool {
        true
    }
}

fn format_optional<T: ToString>(value: Result<Option<T>, tokio_postgres::Error>) -> String {
    match value {
        Ok(Some(value)) => value.to_string(),
        Ok(None) => crate::results::NULL.into(),
        Err(_) => "<unavailable>".into(),
    }
}

fn type_name(row: &Row, index: usize) -> &str {
    row.columns()
        .get(index)
        .map(|column| column.type_().name())
        .unwrap_or(Type::UNKNOWN.name())
}

/// Makes every new transaction read-only, so PostgreSQL itself rejects writes.
async fn set_read_only(client: &Client, read_only: bool) -> Result<(), tokio_postgres::Error> {
    client
        .batch_execute(if read_only {
            "SET default_transaction_read_only = on"
        } else {
            "SET default_transaction_read_only = off"
        })
        .await
}

/// Points at PostgreSQL's 1-based character `position` in `sql`: line, column, and a caret.
fn error_location(sql: &str, position: usize) -> String {
    let offset = sql
        .char_indices()
        .nth(position.saturating_sub(1))
        .map_or(sql.len(), |(offset, _)| offset);
    let line_start = sql[..offset].rfind('\n').map_or(0, |index| index + 1);
    let line_end = sql[offset..]
        .find('\n')
        .map_or(sql.len(), |index| offset + index);
    let line = sql[..offset].matches('\n').count() + 1;
    let column = sql[line_start..offset].chars().count() + 1;
    format!(
        "\n\nLine {line}, column {column}:\n  {}\n  {}^",
        &sql[line_start..line_end],
        " ".repeat(column - 1)
    )
}

/// Rows an UPDATE/DELETE plan expects to touch: the input of its ModifyTable node.
fn planned_rows(plan: &serde_json::Value) -> Option<u64> {
    let root = plan.get(0)?.get("Plan")?;
    let node = if root.get("Node Type").and_then(|kind| kind.as_str()) == Some("ModifyTable") {
        root.get("Plans")?.get(0)?
    } else {
        root
    };
    node.get("Plan Rows")?.as_f64().map(|rows| rows as u64)
}

fn safe_error(error: &tokio_postgres::Error) -> String {
    error.as_db_error().map_or_else(
        || {
            let detail = chain(error);
            if error.is_closed() {
                format!("Connection lost ({detail}). Mantra reconnects automatically.")
            } else {
                detail
            }
        },
        |db| {
            let mut message = db.message().to_owned();
            if let Some(detail) = db.detail() {
                message.push_str(": ");
                message.push_str(detail);
            }
            if db.code().code() == "25006" {
                message.push_str(" — Read-only mode is on; turn it off from the command palette.");
            }
            message
        },
    )
}

async fn load_completion_items(client: &Client) -> (Vec<String>, Vec<String>) {
    let sql = "
        SELECT table_schema, table_name, column_name
        FROM information_schema.columns
        WHERE table_schema NOT IN ('pg_catalog', 'information_schema')
        ORDER BY table_schema, table_name, ordinal_position
    ";
    let Ok(rows) = client.query(sql, &[]).await else {
        return (Vec::new(), Vec::new());
    };
    let mut items = Vec::new();
    let mut relations = Vec::new();
    for row in rows {
        let schema: String = row.get(0);
        let table: String = row.get(1);
        let column: String = row.get(2);
        items.extend([
            schema.clone(),
            table.clone(),
            column.clone(),
            format!("{schema}.{table}"),
            format!("{table}.{column}"),
            format!("{schema}.{table}.{column}"),
        ]);
        relations.extend([schema.clone(), table.clone(), format!("{schema}.{table}")]);
    }
    items.sort_unstable();
    items.dedup();
    relations.sort_unstable();
    relations.dedup();
    (items, relations)
}

async fn load_catalog(client: &Client) -> DatabaseCatalog {
    let mut schemas = BTreeMap::<String, SchemaCatalog>::new();
    let objects_sql = "
        SELECT table_schema, table_name, table_type
        FROM information_schema.tables
        WHERE table_schema NOT IN ('pg_catalog', 'information_schema')
        ORDER BY table_schema, table_name
    ";
    let functions_sql = "
        SELECT n.nspname, p.proname || '(' || pg_get_function_identity_arguments(p.oid) || ')'
        FROM pg_proc p
        JOIN pg_namespace n ON n.oid = p.pronamespace
        WHERE n.nspname NOT IN ('pg_catalog', 'information_schema')
          AND n.nspname NOT LIKE 'pg_toast%'
        ORDER BY n.nspname, p.proname
    ";
    let indexed_sql = "
        SELECT DISTINCT n.nspname || '.' || c.relname || '.' || a.attname
        FROM pg_index i
        JOIN pg_class c ON c.oid = i.indrelid
        JOIN pg_namespace n ON n.oid = c.relnamespace
        JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = i.indkey[0]
        WHERE n.nspname NOT IN ('pg_catalog', 'information_schema')
    ";
    // One round trip instead of three: slow links (a bastion tunnel) feel this most.
    let (objects, functions, indexed) = tokio::join!(
        client.query(objects_sql, &[]),
        client.query(functions_sql, &[]),
        client.query(indexed_sql, &[]),
    );
    if let Ok(rows) = objects {
        for row in rows {
            let schema_name: String = row.get(0);
            let object_name: String = row.get(1);
            let object_type: String = row.get(2);
            let schema = schemas
                .entry(schema_name.clone())
                .or_insert_with(|| SchemaCatalog {
                    name: schema_name,
                    ..SchemaCatalog::default()
                });
            if object_type == "VIEW" {
                schema.views.push(object_name);
            } else {
                schema.tables.push(object_name);
            }
        }
    }
    if let Ok(rows) = functions {
        for row in rows {
            let schema_name: String = row.get(0);
            let function_name: String = row.get(1);
            schemas
                .entry(schema_name.clone())
                .or_insert_with(|| SchemaCatalog {
                    name: schema_name,
                    ..SchemaCatalog::default()
                })
                .functions
                .push(function_name);
        }
    }
    let indexed = match indexed {
        Ok(rows) => rows.iter().map(|row| row.get(0)).collect(),
        Err(_) => Vec::new(),
    };
    DatabaseCatalog {
        schemas: schemas.into_values().collect(),
        indexed,
    }
}

async fn load_schema_diagram(client: &Client) -> Result<SchemaDiagram, tokio_postgres::Error> {
    let database = client
        .query_one("SELECT current_database()", &[])
        .await?
        .get::<_, String>(0);
    let table_rows = client
        .query(
            "
            SELECT
                n.nspname,
                c.relname,
                CASE c.relkind
                    WHEN 'r' THEN 'table'
                    WHEN 'p' THEN 'partitioned table'
                    WHEN 'v' THEN 'view'
                    WHEN 'm' THEN 'materialized view'
                    WHEN 'f' THEN 'foreign table'
                    ELSE 'relation'
                END,
                GREATEST(c.reltuples, 0)::bigint
            FROM pg_class c
            JOIN pg_namespace n ON n.oid = c.relnamespace
            WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f')
              AND n.nspname NOT IN ('pg_catalog', 'information_schema')
              AND n.nspname NOT LIKE 'pg_toast%'
            ORDER BY n.nspname, c.relname
            ",
            &[],
        )
        .await?;
    let mut tables = BTreeMap::<String, DiagramTable>::new();
    for row in table_rows {
        let schema = row.get::<_, String>(0);
        let name = row.get::<_, String>(1);
        tables.insert(
            format!("{schema}.{name}"),
            DiagramTable {
                schema,
                name,
                kind: row.get(2),
                estimated_rows: row.get(3),
                columns: Vec::new(),
            },
        );
    }

    let column_rows = client
        .query(
            "
            SELECT
                n.nspname,
                c.relname,
                a.attname,
                format_type(a.atttypid, a.atttypmod),
                NOT a.attnotnull,
                pg_get_expr(ad.adbin, ad.adrelid),
                col_description(c.oid, a.attnum),
                EXISTS (
                    SELECT 1
                    FROM pg_constraint con
                    WHERE con.conrelid = c.oid
                      AND con.contype = 'p'
                      AND a.attnum = ANY(con.conkey)
                ),
                EXISTS (
                    SELECT 1
                    FROM pg_constraint con
                    WHERE con.conrelid = c.oid
                      AND con.contype = 'u'
                      AND cardinality(con.conkey) = 1
                      AND a.attnum = ANY(con.conkey)
                )
            FROM pg_class c
            JOIN pg_namespace n ON n.oid = c.relnamespace
            JOIN pg_attribute a ON a.attrelid = c.oid
            LEFT JOIN pg_attrdef ad ON ad.adrelid = c.oid AND ad.adnum = a.attnum
            WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f')
              AND n.nspname NOT IN ('pg_catalog', 'information_schema')
              AND n.nspname NOT LIKE 'pg_toast%'
              AND a.attnum > 0
              AND NOT a.attisdropped
            ORDER BY n.nspname, c.relname, a.attnum
            ",
            &[],
        )
        .await?;
    for row in column_rows {
        let schema = row.get::<_, String>(0);
        let table = row.get::<_, String>(1);
        if let Some(entry) = tables.get_mut(&format!("{schema}.{table}")) {
            entry.columns.push(DiagramColumn {
                name: row.get(2),
                data_type: row.get(3),
                nullable: row.get(4),
                default: row.get(5),
                comment: row.get(6),
                primary_key: row.get(7),
                unique: row.get(8),
            });
        }
    }

    let relationship_rows = client
        .query(
            "
            SELECT
                con.conname,
                source_ns.nspname,
                source_table.relname,
                array_agg(source_column.attname::text ORDER BY source_key.ordinality)::text[],
                target_ns.nspname,
                target_table.relname,
                array_agg(target_column.attname::text ORDER BY source_key.ordinality)::text[],
                bool_or(NOT source_column.attnotnull),
                EXISTS (
                    SELECT 1
                    FROM pg_constraint uniqueness
                    WHERE uniqueness.conrelid = con.conrelid
                      AND uniqueness.contype IN ('p', 'u')
                      AND uniqueness.conkey = con.conkey
                ),
                CASE con.confupdtype
                    WHEN 'a' THEN 'NO ACTION'
                    WHEN 'r' THEN 'RESTRICT'
                    WHEN 'c' THEN 'CASCADE'
                    WHEN 'n' THEN 'SET NULL'
                    WHEN 'd' THEN 'SET DEFAULT'
                END,
                CASE con.confdeltype
                    WHEN 'a' THEN 'NO ACTION'
                    WHEN 'r' THEN 'RESTRICT'
                    WHEN 'c' THEN 'CASCADE'
                    WHEN 'n' THEN 'SET NULL'
                    WHEN 'd' THEN 'SET DEFAULT'
                END
            FROM pg_constraint con
            JOIN pg_class source_table ON source_table.oid = con.conrelid
            JOIN pg_namespace source_ns ON source_ns.oid = source_table.relnamespace
            JOIN pg_class target_table ON target_table.oid = con.confrelid
            JOIN pg_namespace target_ns ON target_ns.oid = target_table.relnamespace
            JOIN LATERAL unnest(con.conkey) WITH ORDINALITY
                AS source_key(attnum, ordinality) ON TRUE
            JOIN LATERAL unnest(con.confkey) WITH ORDINALITY
                AS target_key(attnum, ordinality)
                ON target_key.ordinality = source_key.ordinality
            JOIN pg_attribute source_column
                ON source_column.attrelid = con.conrelid
               AND source_column.attnum = source_key.attnum
            JOIN pg_attribute target_column
                ON target_column.attrelid = con.confrelid
               AND target_column.attnum = target_key.attnum
            WHERE con.contype = 'f'
              AND source_ns.nspname NOT IN ('pg_catalog', 'information_schema')
              AND source_ns.nspname NOT LIKE 'pg_toast%'
            GROUP BY
                con.oid,
                con.conname,
                source_ns.nspname,
                source_table.relname,
                target_ns.nspname,
                target_table.relname,
                con.conrelid,
                con.conkey,
                con.confupdtype,
                con.confdeltype
            ORDER BY source_ns.nspname, source_table.relname, con.conname
            ",
            &[],
        )
        .await?;
    let relationships = relationship_rows
        .into_iter()
        .map(|row| DiagramRelationship {
            name: row.get(0),
            source_schema: row.get(1),
            source_table: row.get(2),
            source_columns: row.get(3),
            target_schema: row.get(4),
            target_table: row.get(5),
            target_columns: row.get(6),
            source_optional: row.get(7),
            source_unique: row.get(8),
            on_update: row.get(9),
            on_delete: row.get(10),
        })
        .collect();

    Ok(SchemaDiagram {
        database,
        tables: tables.into_values().collect(),
        relationships,
    })
}

async fn inspect_table(
    client: &Client,
    schema: &str,
    table: &str,
) -> Result<TableDetails, tokio_postgres::Error> {
    let columns_sql = "
        SELECT
            a.attname,
            format_type(a.atttypid, a.atttypmod),
            NOT a.attnotnull,
            pg_get_expr(ad.adbin, ad.adrelid),
            (
                SELECT string_agg(
                    CASE c.contype WHEN 'p' THEN 'PRIMARY' WHEN 'u' THEN 'UNIQUE'
                                    WHEN 'f' THEN 'FOREIGN' ELSE NULL END,
                    ', '
                )
                FROM pg_constraint c
                WHERE c.conrelid = cls.oid AND a.attnum = ANY(c.conkey)
                  AND c.contype IN ('p', 'u', 'f')
            ),
            col_description(cls.oid, a.attnum),
            ARRAY(
                SELECT enum.enumlabel
                FROM pg_enum enum
                WHERE enum.enumtypid = a.atttypid
                ORDER BY enum.enumsortorder
            )
        FROM pg_attribute a
        JOIN pg_class cls ON cls.oid = a.attrelid
        JOIN pg_namespace n ON n.oid = cls.relnamespace
        LEFT JOIN pg_attrdef ad ON ad.adrelid = a.attrelid AND ad.adnum = a.attnum
        WHERE n.nspname = $1 AND cls.relname = $2
          AND a.attnum > 0 AND NOT a.attisdropped
        ORDER BY a.attnum
    ";
    let columns = client
        .query(columns_sql, &[&schema, &table])
        .await?
        .into_iter()
        .map(|row| TableColumn {
            name: row.get(0),
            data_type: row.get(1),
            nullable: row.get(2),
            default: row.get(3),
            key: row.get(4),
            comment: row.get(5),
            enum_values: row.get(6),
        })
        .collect();

    let constraints_sql = "
        SELECT con.conname,
               CASE con.contype WHEN 'p' THEN 'PRIMARY KEY' WHEN 'f' THEN 'FOREIGN KEY'
                    WHEN 'u' THEN 'UNIQUE' WHEN 'c' THEN 'CHECK' WHEN 'x' THEN 'EXCLUSION'
                    ELSE con.contype::text END,
               pg_get_constraintdef(con.oid, true)
        FROM pg_constraint con
        JOIN pg_class cls ON cls.oid = con.conrelid
        JOIN pg_namespace n ON n.oid = cls.relnamespace
        WHERE n.nspname = $1 AND cls.relname = $2
        ORDER BY con.contype, con.conname
    ";
    let constraints = client
        .query(constraints_sql, &[&schema, &table])
        .await?
        .into_iter()
        .map(|row| TableConstraint {
            name: row.get(0),
            kind: row.get(1),
            definition: row.get(2),
        })
        .collect();

    let indexes = client
        .query(
            "SELECT indexname, indexdef FROM pg_indexes
             WHERE schemaname = $1 AND tablename = $2 ORDER BY indexname",
            &[&schema, &table],
        )
        .await?
        .into_iter()
        .map(|row| TableIndex {
            name: row.get(0),
            definition: row.get(1),
        })
        .collect();

    let stats = client
        .query_one(
            "SELECT cls.reltuples::bigint,
                    pg_size_pretty(pg_relation_size(cls.oid)),
                    pg_size_pretty(pg_indexes_size(cls.oid)),
                    pg_size_pretty(pg_total_relation_size(cls.oid))
             FROM pg_class cls JOIN pg_namespace n ON n.oid = cls.relnamespace
             WHERE n.nspname = $1 AND cls.relname = $2",
            &[&schema, &table],
        )
        .await?;

    Ok(TableDetails {
        schema: schema.into(),
        name: table.into(),
        columns,
        constraints,
        indexes,
        estimated_rows: stats.get(0),
        table_size: stats.get(1),
        indexes_size: stats.get(2),
        total_size: stats.get(3),
    })
}

#[cfg(test)]
mod tests {

    #[tokio::test]
    async fn refused_connections_explain_what_to_check() {
        use super::{Arc, AtomicU64, mpsc, open_connection};
        let (events, _rx) = mpsc::channel(8);
        let live = Arc::new(AtomicU64::new(1));
        let Err(error) =
            open_connection("postgres://me:pw@127.0.0.1:1/app", None, 1, &live, &events).await
        else {
            panic!("port 1 should refuse connections");
        };
        let text = error.display();
        assert!(
            text.contains("127.0.0.1:1/app: connection refused"),
            "{text}"
        );
        assert!(text.contains("Is PostgreSQL running"), "{text}");
    }

    #[tokio::test]
    #[ignore = "requires MANTRA_TEST_TLS_URL from scripts/tls-test-server.sh"]
    async fn terminated_connections_are_reported_as_lost() {
        use super::{Arc, AtomicU64, DatabaseEvent, mpsc, open_connection};
        let url = std::env::var("MANTRA_TEST_TLS_URL").expect("TLS test URL");
        let (events, mut rx) = mpsc::channel(8);
        let live = Arc::new(AtomicU64::new(7));
        let (victim, _, _) = open_connection(&url, None, 7, &live, &events)
            .await
            .unwrap();
        let pid: i32 = victim
            .query_one("SELECT pg_backend_pid()", &[])
            .await
            .unwrap()
            .get(0);
        let (admin, _, _) = open_connection(&url, None, 8, &Arc::new(AtomicU64::new(0)), &events)
            .await
            .unwrap();
        admin
            .execute("SELECT pg_terminate_backend($1)", &[&pid])
            .await
            .unwrap();
        let event = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("lost event")
            .expect("channel open");
        assert!(
            matches!(event, DatabaseEvent::ConnectionLost(_)),
            "{event:?}"
        );
        assert!(victim.simple_query("SELECT 1").await.is_err());
    }

    #[tokio::test]
    #[ignore = "requires MANTRA_TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
    async fn plaintext_servers_still_connect_with_the_default_prefer_mode() {
        use super::{Arc, AtomicU64, mpsc, open_connection};
        let url = std::env::var("MANTRA_TEST_DATABASE_URL").expect("test database URL");
        let (events, _rx) = mpsc::channel(8);
        let live = Arc::new(AtomicU64::new(1));
        let (_, server, _) = open_connection(&url, None, 1, &live, &events)
            .await
            .unwrap();
        assert!(!server.encrypted);
        let separator = if url.contains('?') { '&' } else { '?' };
        let Err(error) = open_connection(
            &format!("{url}{separator}sslmode=require"),
            None,
            1,
            &live,
            &events,
        )
        .await
        else {
            panic!("require must fail against a server without TLS");
        };
        assert!(
            error.display().contains("does not support TLS"),
            "{}",
            error.display()
        );
    }

    #[tokio::test]
    #[ignore = "requires MANTRA_TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
    async fn read_only_sessions_reject_writes_with_guidance() {
        use super::{Arc, AtomicU64, mpsc, open_connection, safe_error, set_read_only};
        let url = std::env::var("MANTRA_TEST_DATABASE_URL").expect("test database URL");
        let (events, _rx) = mpsc::channel(8);
        let (client, _, _) = open_connection(&url, None, 1, &Arc::new(AtomicU64::new(1)), &events)
            .await
            .unwrap();
        set_read_only(&client, true).await.unwrap();
        let error = client
            .batch_execute("CREATE TEMP TABLE mantra_read_only (id int)")
            .await
            .unwrap_err();
        assert!(
            safe_error(&error).contains("Read-only mode is on"),
            "{}",
            safe_error(&error)
        );
        assert_eq!(
            client
                .query_one("SELECT 1", &[])
                .await
                .unwrap()
                .get::<_, i32>(0),
            1
        );
        set_read_only(&client, false).await.unwrap();
        client
            .batch_execute("CREATE TEMP TABLE mantra_read_only (id int)")
            .await
            .unwrap();
    }

    /// Run with `scripts/tls-test-server.sh` exports: every sslmode against a TLS-only server
    /// whose certificate is signed by a private CA for `localhost` / `127.0.0.1`.
    #[tokio::test]
    #[ignore = "requires MANTRA_TEST_TLS_URL and MANTRA_TEST_TLS_CA from scripts/tls-test-server.sh"]
    async fn tls_modes_against_a_tls_only_server() {
        use super::{Arc, AtomicU64, mpsc, open_connection};
        let base = std::env::var("MANTRA_TEST_TLS_URL").expect("TLS test URL");
        let ca = std::env::var("MANTRA_TEST_TLS_CA").expect("TLS test CA");
        let ip_base = base.replace("@localhost:", "@127.0.0.1:");
        let (events, _rx) = mpsc::channel(8);
        let live = Arc::new(AtomicU64::new(1));
        let cases: Vec<(String, Result<(), &str>)> = vec![
            (format!("{base}?sslmode=disable"), Err("requires TLS")),
            (base.clone(), Ok(())),
            (format!("{base}?sslmode=require"), Ok(())),
            (
                format!("{base}?sslmode=require&sslnegotiation=direct"),
                Ok(()),
            ),
            (
                format!("{base}?sslmode=verify-full"),
                Err("not signed by a trusted CA"),
            ),
            (
                format!("{base}?sslmode=verify-full&sslrootcert={ca}"),
                Ok(()),
            ),
            (format!("{base}?sslmode=verify-ca&sslrootcert={ca}"), Ok(())),
            (
                format!("{base}?sslmode=verify-full&sslrootcert=/nonexistent/ca.pem"),
                Err("could not read sslrootcert"),
            ),
            (
                base.replace("mantra_tls@", "wrong@"),
                Err("password is wrong"),
            ),
            (
                format!("{ip_base}?sslmode=verify-full&sslrootcert={ca}"),
                Ok(()),
            ),
        ];
        for (url, expected) in cases {
            let result = open_connection(&url, None, 1, &live, &events).await;
            match (expected, result) {
                (Ok(()), Ok((client, server, _))) => {
                    assert!(server.encrypted, "{url} should be encrypted");
                    client.simple_query("SELECT 1").await.unwrap();
                }
                (Err(fragment), Err(error)) => {
                    let text = error.display();
                    assert!(text.contains(fragment), "{url}: {text}");
                    assert!(!text.contains("mantra_tls"), "password leaked: {text}");
                }
                (expected, Ok(_)) => panic!("{url}: expected {expected:?}, connected"),
                (expected, Err(error)) => {
                    panic!("{url}: expected {expected:?}, got {}", error.display())
                }
            }
        }
    }
    use super::{NoTls, decode_numeric, error_location, execute_query};

    #[tokio::test]
    #[ignore = "requires MANTRA_TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
    async fn postgres_command_counts_and_returning_are_preserved() {
        let url = std::env::var("MANTRA_TEST_DATABASE_URL").expect("test database URL");
        let (client, connection) = tokio_postgres::connect(&url, NoTls).await.unwrap();
        tokio::spawn(async move {
            connection.await.unwrap();
        });
        let result = execute_query(&client,
            "CREATE TEMP TABLE mantra_feedback (id int GENERATED ALWAYS AS IDENTITY PRIMARY KEY, value int NOT NULL)")
            .await.unwrap();
        assert_eq!(
            result.command_status.as_deref(),
            Some("Statement completed")
        );
        for (sql, status, returned) in [
            (
                "INSERT INTO mantra_feedback (value) VALUES (10), (20), (30)",
                "3 rows inserted",
                0,
            ),
            (
                "UPDATE mantra_feedback SET value = value + 1 WHERE id = 1 RETURNING id, value",
                "1 row updated",
                1,
            ),
            (
                "UPDATE mantra_feedback SET value = 0 WHERE id = 99",
                "0 rows updated",
                0,
            ),
            (
                "WITH target AS (SELECT 2 AS id) UPDATE mantra_feedback SET value = 25 FROM target WHERE mantra_feedback.id = target.id",
                "1 row updated",
                0,
            ),
            (
                "DELETE FROM mantra_feedback WHERE id = 3 RETURNING id",
                "1 row deleted",
                1,
            ),
            (
                "DELETE FROM mantra_feedback WHERE id = 99",
                "0 rows deleted",
                0,
            ),
        ] {
            let result = execute_query(&client, sql).await.unwrap();
            assert_eq!(result.command_status.as_deref(), Some(status), "{sql}");
            assert_eq!(result.rows.len(), returned, "{sql}");
        }
        let selected = execute_query(&client, "SELECT value FROM mantra_feedback ORDER BY id")
            .await
            .unwrap();
        assert_eq!(selected.rows, vec![vec!["11"], vec!["25"]]);
        assert!(selected.command_status.is_none());
        let empty = execute_query(&client, "SELECT * FROM mantra_feedback WHERE false")
            .await
            .unwrap();
        assert!(empty.rows.is_empty());
        assert!(!empty.columns.is_empty());
        assert!(empty.command_status.is_none());
        assert!(
            execute_query(&client, "INSERT INTO mantra_feedback (value) VALUES (NULL)")
                .await
                .is_err()
        );
    }

    fn numeric(weight: i16, sign: u16, scale: u16, digits: &[u16]) -> Vec<u8> {
        let mut raw = Vec::with_capacity(8 + digits.len() * 2);
        raw.extend_from_slice(&(digits.len() as u16).to_be_bytes());
        raw.extend_from_slice(&weight.to_be_bytes());
        raw.extend_from_slice(&sign.to_be_bytes());
        raw.extend_from_slice(&scale.to_be_bytes());
        for digit in digits {
            raw.extend_from_slice(&digit.to_be_bytes());
        }
        raw
    }

    #[test]
    fn update_plans_report_the_rows_they_would_change() {
        let plan = serde_json::json!([{"Plan": {"Node Type": "ModifyTable", "Plan Rows": 0,
            "Plans": [{"Node Type": "Seq Scan", "Plan Rows": 16693}]}}]);
        assert_eq!(super::planned_rows(&plan), Some(16693));
        assert_eq!(super::planned_rows(&serde_json::json!([])), None);
    }

    #[test]
    fn error_location_points_at_the_failing_character() {
        let sql = "SELECT 1;\nSELECT * current_date;";
        let position = sql.find("current_date").unwrap() + 1;
        assert_eq!(
            error_location(sql, position),
            "\n\nLine 2, column 10:\n  SELECT * current_date;\n           ^"
        );
        assert!(error_location("SELECT", 99).contains("Line 1, column 7"));
    }

    #[test]
    fn decodes_postgres_numeric_wire_values() {
        assert_eq!(
            decode_numeric(&numeric(-1, 0, 4, &[842])),
            Some("0.0842".into())
        );
        assert_eq!(
            decode_numeric(&numeric(0, 0, 2, &[184, 2_000])),
            Some("184.20".into())
        );
        assert_eq!(
            decode_numeric(&numeric(1, 0, 3, &[12, 3456, 7_000])),
            Some("123456.700".into())
        );
        assert_eq!(
            decode_numeric(&numeric(0, 0x4000, 2, &[42, 5_000])),
            Some("-42.50".into())
        );
        assert_eq!(decode_numeric(&numeric(0, 0, 2, &[])), Some("0.00".into()));
        assert_eq!(
            decode_numeric(&numeric(0, 0xC000, 0, &[])),
            Some("NaN".into())
        );
    }

    #[test]
    fn rejects_malformed_postgres_numeric_values() {
        assert_eq!(decode_numeric(&[]), None);
        assert_eq!(decode_numeric(&numeric(0, 0, 0, &[10_000])), None);
    }
}

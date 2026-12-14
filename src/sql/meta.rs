//! psql-style backslash commands (`\dt`, `\d users`, `\l`, …) translated into catalog SQL,
//! so people coming from psql or pgcli can keep their habits.

#[derive(Debug, PartialEq, Eq)]
pub enum Meta {
    /// Run this catalog query and show its rows.
    Sql(String),
    /// Open the Table Inspector for a relation; `schema` is None when unqualified.
    Describe {
        schema: Option<String>,
        table: String,
    },
    Quit,
}

/// One query listing common problems, most severe first: severity, problem, object, detail,
/// and the SQL that fixes it. Reads only catalogs and statistics views.
pub const HEALTH_CHECK: &str = r"WITH user_tables AS (
    SELECT c.oid, c.oid::regclass::text AS name
    FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
    WHERE c.relkind IN ('r', 'p') AND NOT c.relispartition
      AND n.nspname NOT IN ('pg_catalog', 'information_schema') AND n.nspname !~ '^pg_toast'
),
findings AS (
    -- Foreign keys whose columns lead no index: joins and parent deletes scan the table.
    SELECT 2 AS rank, 'warning' AS severity, 'foreign key without index' AS problem,
           t.name AS object,
           format('%s (%s) references %s but no index starts with these columns',
                  c.conname, cols.list, c.confrelid::regclass) AS detail,
           format('CREATE INDEX CONCURRENTLY ON %s (%s);', t.name, cols.list) AS fix
    FROM pg_constraint c
    JOIN user_tables t ON t.oid = c.conrelid
    CROSS JOIN LATERAL (
        SELECT string_agg(quote_ident(a.attname), ', ' ORDER BY k.position) AS list
        FROM unnest(c.conkey) WITH ORDINALITY AS k(attnum, position)
        JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.attnum
    ) cols
    WHERE c.contype = 'f'
      AND NOT EXISTS (
          SELECT 1 FROM pg_index i
          WHERE i.indrelid = c.conrelid
            AND (string_to_array(i.indkey::text, ' ')::int2[])[1:cardinality(c.conkey)]
                @> c.conkey
      )
    UNION ALL
    -- Large tables read mostly by full scans.
    SELECT 2, 'warning', 'mostly sequential scans', t.name,
           format('%s full scans vs %s index scans over ~%s rows',
                  s.seq_scan, coalesce(s.idx_scan, 0), s.n_live_tup),
           'Run F7 on the queries that filter or join this table to find the column to index'
    FROM pg_stat_user_tables s JOIN user_tables t ON t.oid = s.relid
    WHERE s.n_live_tup >= 10000 AND s.seq_scan > 50 AND s.seq_scan > coalesce(s.idx_scan, 0)
    UNION ALL
    -- Many dead rows: the table is bloated until vacuumed.
    SELECT 2, 'warning', 'dead rows (bloat)', t.name,
           format('%s dead vs %s live rows; last vacuum %s', s.n_dead_tup, s.n_live_tup,
                  coalesce(greatest(s.last_vacuum, s.last_autovacuum)::text, 'never')),
           format('VACUUM (ANALYZE) %s;', t.name)
    FROM pg_stat_user_tables s JOIN user_tables t ON t.oid = s.relid
    WHERE s.n_dead_tup >= 1000 AND s.n_dead_tup > 0.2 * s.n_live_tup
    UNION ALL
    -- Tables without a primary key cannot be edited safely row by row.
    SELECT 2, 'warning', 'no primary key', t.name,
           'Rows cannot be identified uniquely; replication and safe edits need a key',
           format('ALTER TABLE %s ADD PRIMARY KEY (…);', t.name)
    FROM user_tables t
    WHERE NOT EXISTS (SELECT 1 FROM pg_index i WHERE i.indrelid = t.oid AND i.indisprimary)
    UNION ALL
    -- Queries running or idle in a transaction for over five minutes.
    SELECT 1, 'critical',
           CASE WHEN a.state = 'active' THEN 'long-running query'
                ELSE 'idle in transaction' END,
           format('pid %s (%s)', a.pid, coalesce(a.usename::text, '?')),
           format('%s for %s: %s', a.state, date_trunc('second', now() - a.xact_start),
                  left(regexp_replace(a.query, '\s+', ' ', 'g'), 120)),
           format('SELECT pg_cancel_backend(%s);  -- or pg_terminate_backend', a.pid)
    FROM pg_stat_activity a
    WHERE a.pid <> pg_backend_pid() AND a.datname = current_database()
      AND a.state IN ('active', 'idle in transaction', 'idle in transaction (aborted)')
      AND now() - coalesce(a.xact_start, a.query_start) > interval '5 minutes'
    UNION ALL
    -- Indexes that are exact duplicates of another index on the same table.
    SELECT 3, 'info', 'duplicate index', a.indexrelid::regclass::text,
           format('Same definition as %s; size %s', b.indexrelid::regclass,
                  pg_size_pretty(pg_relation_size(a.indexrelid))),
           format('DROP INDEX CONCURRENTLY %s;', a.indexrelid::regclass)
    FROM pg_index a
    JOIN pg_index b ON b.indrelid = a.indrelid AND b.indexrelid < a.indexrelid
     AND b.indkey::text = a.indkey::text AND b.indclass::text = a.indclass::text
     AND coalesce(pg_get_expr(b.indexprs, b.indrelid), '') = coalesce(pg_get_expr(a.indexprs, a.indrelid), '')
     AND coalesce(pg_get_expr(b.indpred, b.indrelid), '') = coalesce(pg_get_expr(a.indpred, a.indrelid), '')
    JOIN user_tables t ON t.oid = a.indrelid
    WHERE NOT a.indisprimary
    UNION ALL
    -- Indexes never used since statistics were reset (they still slow every write).
    SELECT 3, 'info', 'unused index', s.indexrelid::regclass::text,
           format('0 scans since stats reset; size %s; check replicas before dropping',
                  pg_size_pretty(pg_relation_size(s.indexrelid))),
           format('DROP INDEX CONCURRENTLY %s;', s.indexrelid::regclass)
    FROM pg_stat_user_indexes s JOIN pg_index i ON i.indexrelid = s.indexrelid
    WHERE s.idx_scan = 0 AND NOT i.indisunique AND NOT i.indisprimary
      AND pg_relation_size(s.indexrelid) >= 1024 * 1024
    UNION ALL
    -- Tables the planner has no statistics for: estimates are guesses.
    SELECT 3, 'info', 'no statistics', t.name,
           'Never analyzed, so the planner guesses row counts',
           format('ANALYZE %s;', t.name)
    FROM pg_stat_user_tables s JOIN user_tables t ON t.oid = s.relid
    WHERE s.last_analyze IS NULL AND s.last_autoanalyze IS NULL AND s.n_live_tup > 0
)
SELECT severity, problem, object, detail, fix
FROM (
    SELECT * FROM findings
    UNION ALL
    SELECT 9, 'ok', 'no problems found', current_database(),
           'Checked indexes, foreign keys, bloat, statistics, and long-running queries', ''
    WHERE NOT EXISTS (SELECT 1 FROM findings)
) checked
ORDER BY rank, problem, object";

pub const HELP: &str = "\\dt tables · \\dv views · \\di indexes · \\ds sequences · \\df functions · \
\\dn schemas · \\du roles · \\l databases · \\d NAME structure · \\conninfo · \\health problems · \\q quit";

const USER_SCHEMAS: &str =
    "n.nspname NOT IN ('pg_catalog', 'information_schema') AND n.nspname !~ '^pg_toast'";

/// `None` when `statement` is ordinary SQL; otherwise the command or why it is unsupported.
pub fn parse(statement: &str) -> Option<Result<Meta, String>> {
    let line = statement.trim_start().lines().next()?.trim();
    let command = line.strip_prefix('\\')?;
    let mut words = command.split_whitespace();
    let name = words.next().unwrap_or_default();
    let pattern = words.next();
    let filter = |column: &str| {
        pattern.map_or_else(String::new, |pattern| {
            format!(" AND {column} ILIKE {}", like_literal(pattern))
        })
    };
    let relations = |kinds: &str, label: &str| {
        format!(
            "SELECT n.nspname AS schema, c.relname AS {label},
                    pg_size_pretty(pg_total_relation_size(c.oid)) AS size,
                    obj_description(c.oid, 'pg_class') AS description
             FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
             WHERE c.relkind IN ({kinds}) AND {USER_SCHEMAS}{}
             ORDER BY 1, 2",
            filter("c.relname")
        )
    };
    Some(Ok(Meta::Sql(match name.trim_end_matches('+') {
        "q" => return Some(Ok(Meta::Quit)),
        "d" if pattern.is_some() => {
            let target = pattern.unwrap_or_default();
            let unquote = |name: &str| name.trim_matches('"').to_owned();
            let (schema, table) = match target.split_once('.') {
                Some((schema, table)) => (Some(unquote(schema)), unquote(table)),
                None => (None, unquote(target)),
            };
            return Some(Ok(Meta::Describe { schema, table }));
        }
        "d" => relations("'r', 'p', 'v', 'm', 'f'", "name"),
        "dt" => relations("'r', 'p'", "table"),
        "dv" => relations("'v', 'm'", "view"),
        "ds" => relations("'S'", "sequence"),
        "di" => format!(
            "SELECT n.nspname AS schema, c.relname AS index, t.relname AS table,
                    pg_size_pretty(pg_relation_size(c.oid)) AS size,
                    pg_get_indexdef(c.oid) AS definition
             FROM pg_index i
             JOIN pg_class c ON c.oid = i.indexrelid
             JOIN pg_class t ON t.oid = i.indrelid
             JOIN pg_namespace n ON n.oid = c.relnamespace
             WHERE {USER_SCHEMAS}{}
             ORDER BY 1, 3, 2",
            filter("c.relname")
        ),
        "df" => format!(
            "SELECT n.nspname AS schema, p.proname AS function,
                    pg_get_function_result(p.oid) AS returns,
                    pg_get_function_arguments(p.oid) AS arguments
             FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace
             WHERE {USER_SCHEMAS}{}
             ORDER BY 1, 2",
            filter("p.proname")
        ),
        "dn" => format!(
            "SELECT n.nspname AS schema, pg_get_userbyid(n.nspowner) AS owner
             FROM pg_namespace n
             WHERE n.nspname !~ '^pg_' AND n.nspname <> 'information_schema'{}
             ORDER BY 1",
            filter("n.nspname")
        ),
        "du" | "dg" => format!(
            "SELECT rolname AS role, rolsuper AS superuser, rolcreaterole AS create_role,
                    rolcreatedb AS create_db, rolcanlogin AS can_login
             FROM pg_roles WHERE rolname !~ '^pg_'{}
             ORDER BY 1",
            filter("rolname")
        ),
        "l" | "list" => format!(
            "SELECT datname AS database, pg_get_userbyid(datdba) AS owner,
                    pg_encoding_to_char(encoding) AS encoding,
                    CASE WHEN has_database_privilege(datname, 'CONNECT')
                         THEN pg_size_pretty(pg_database_size(datname)) END AS size
             FROM pg_database WHERE NOT datistemplate{}
             ORDER BY 1",
            filter("datname")
        ),
        "conninfo" => "SELECT current_database() AS database, current_user AS user,
                    inet_server_addr() AS host, inet_server_port() AS port,
                    current_setting('server_version') AS version"
            .into(),
        "health" => HEALTH_CHECK.into(),
        "?" | "h" | "help" => return Some(Err(format!("Backslash commands: {HELP}"))),
        _ => {
            return Some(Err(format!("\\{name} is not supported. Supported: {HELP}")));
        }
    })))
}

/// A psql name pattern (`*` and `?` wildcards) as an escaped ILIKE literal.
fn like_literal(pattern: &str) -> String {
    let like = pattern
        .trim_matches('"')
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
        .replace('*', "%")
        .replace('?', "_")
        .replace('\'', "''");
    format!("'{like}'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_sql_is_not_a_meta_command() {
        assert_eq!(parse("SELECT 1"), None);
        assert_eq!(parse("  "), None);
    }

    #[test]
    fn describe_splits_schema_and_table() {
        assert_eq!(
            parse("\\d users"),
            Some(Ok(Meta::Describe {
                schema: None,
                table: "users".into()
            }))
        );
        assert_eq!(
            parse("\\d+ audit.\"Events\""),
            Some(Ok(Meta::Describe {
                schema: Some("audit".into()),
                table: "Events".into()
            }))
        );
        assert_eq!(parse("\n\\q\nSELECT 1"), Some(Ok(Meta::Quit)));
    }

    #[test]
    fn listing_commands_build_filtered_catalog_sql() {
        let Some(Ok(Meta::Sql(sql))) = parse("\\dt user*") else {
            panic!("\\dt should build SQL");
        };
        assert!(sql.contains("c.relname ILIKE 'user%'"));
        assert!(sql.contains("'r', 'p'"));
        let Some(Ok(Meta::Sql(sql))) = parse("\\dt o'_x") else {
            panic!("\\dt should build SQL");
        };
        assert!(sql.contains("ILIKE 'o''\\_x'"), "{sql}");
        assert!(matches!(parse("\\x"), Some(Err(message)) if message.contains("not supported")));
    }
}

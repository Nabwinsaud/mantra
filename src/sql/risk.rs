//! Classifies SQL that can destroy data so it is confirmed before it runs.

use sqlparser::{
    ast::{AlterTableOperation, ObjectType, SetExpr, Statement, TableFactor, TableWithJoins},
    dialect::PostgreSqlDialect,
    parser::Parser,
    tokenizer::{Token, Tokenizer},
};

/// `SELECT count(*)` over exactly the rows a single-table UPDATE or DELETE would touch, so the
/// confirmation can say how many; None for joins, CTEs and anything else.
pub fn count_query(sql: &str) -> Option<String> {
    use sqlparser::ast::FromTable;
    let parsed = Parser::parse_sql(&PostgreSqlDialect {}, sql).ok()?;
    let [statement] = parsed.as_slice() else {
        return None;
    };
    let (table, selection) = match statement {
        Statement::Update(update) if update.from.is_none() && update.table.joins.is_empty() => {
            (&update.table, update.selection.as_ref())
        }
        Statement::Delete(delete) if delete.using.is_none() => match &delete.from {
            FromTable::WithFromKeyword(tables) | FromTable::WithoutKeyword(tables)
                if tables.len() == 1 && tables[0].joins.is_empty() =>
            {
                (&tables[0], delete.selection.as_ref())
            }
            _ => return None,
        },
        _ => return None,
    };
    Some(match selection {
        Some(condition) => format!("SELECT count(*) FROM {} WHERE {condition}", table.relation),
        None => format!("SELECT count(*) FROM {}", table.relation),
    })
}

/// Why a statement needs confirmation, worst first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Risk {
    pub title: &'static str,
    pub reasons: Vec<String>,
    /// Removes data (red); otherwise it only rewrites rows (yellow).
    pub severe: bool,
}

impl Risk {
    pub fn message(&self) -> String {
        let mut lines = self.reasons.iter().take(4).cloned().collect::<Vec<_>>();
        if self.reasons.len() > 4 {
            lines.push(format!("…and {} more", self.reasons.len() - 4));
        }
        lines.join("\n")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Severity {
    /// Rewrites rows (UPDATE).
    Write,
    /// Removes rows or structure.
    Total,
}

/// Returns the reasons a statement or script needs confirmation, or `None` when it is safe to run.
pub fn assess(sql: &str) -> Option<Risk> {
    let mut findings = Vec::new();
    match Parser::parse_sql(&PostgreSqlDialect {}, sql) {
        Ok(statements) => {
            for statement in &statements {
                classify(statement, &mut findings);
            }
        }
        Err(_) => fallback(sql, &mut findings),
    }
    let worst = findings.iter().map(|(severity, _)| *severity).max()?;
    findings.sort_by_key(|finding| std::cmp::Reverse(finding.0));
    Some(Risk {
        title: match worst {
            Severity::Total => "This SQL can permanently remove data",
            Severity::Write => "This SQL changes existing rows",
        },
        severe: worst == Severity::Total,
        reasons: findings.into_iter().map(|(_, reason)| reason).collect(),
    })
}

fn classify(statement: &Statement, findings: &mut Vec<(Severity, String)>) {
    match statement {
        Statement::Drop {
            object_type, names, ..
        } => {
            let names = names
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            findings.push((
                Severity::Total,
                format!(
                    "DROP {} {names} removes it and all of its data",
                    object_label(object_type)
                ),
            ));
        }
        Statement::Truncate(truncate) => {
            let names = truncate
                .table_names
                .iter()
                .map(|target| target.name.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            findings.push((
                Severity::Total,
                format!("TRUNCATE {names} removes every row"),
            ));
        }
        Statement::Delete(delete) => {
            let tables = delete_targets(delete);
            if delete.selection.is_none() && delete.using.is_none() {
                findings.push((
                    Severity::Total,
                    format!("DELETE without WHERE removes every row from {tables}"),
                ));
            } else {
                findings.push((
                    Severity::Total,
                    format!("DELETE removes matching rows from {tables}"),
                ));
            }
        }
        Statement::Update(update) => {
            let table = table_name(&update.table);
            findings.push(if update.selection.is_none() && update.from.is_none() {
                (
                    Severity::Write,
                    format!("UPDATE without WHERE changes every row in {table}"),
                )
            } else {
                (
                    Severity::Write,
                    format!("UPDATE rewrites matching rows in {table}"),
                )
            });
        }
        Statement::AlterTable(alter) => {
            for operation in &alter.operations {
                let dropped = match operation {
                    AlterTableOperation::DropColumn { column_names, .. } => Some(format!(
                        "column {}",
                        column_names
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    )),
                    AlterTableOperation::DropConstraint { name, .. } => {
                        Some(format!("constraint {name}"))
                    }
                    _ => None,
                };
                if let Some(dropped) = dropped {
                    findings.push((
                        Severity::Total,
                        format!("ALTER TABLE {} drops {dropped}", alter.name),
                    ));
                }
            }
        }
        Statement::Query(query) => {
            if let SetExpr::Delete(inner) | SetExpr::Update(inner) = query.body.as_ref() {
                classify(inner, findings);
            }
        }
        _ => {}
    }
}

fn delete_targets(delete: &sqlparser::ast::Delete) -> String {
    let from = match &delete.from {
        sqlparser::ast::FromTable::WithFromKeyword(tables)
        | sqlparser::ast::FromTable::WithoutKeyword(tables) => tables,
    };
    let names = from.iter().map(table_name).collect::<Vec<_>>();
    if names.is_empty() {
        "the table".into()
    } else {
        names.join(", ")
    }
}

fn table_name(table: &TableWithJoins) -> String {
    match &table.relation {
        TableFactor::Table { name, .. } => name.to_string(),
        other => other.to_string(),
    }
}

fn object_label(object_type: &ObjectType) -> String {
    object_type.to_string()
}

/// When the parser does not understand the SQL, fall back to the leading keyword of each statement.
fn fallback(sql: &str, findings: &mut Vec<(Severity, String)>) {
    let Ok(tokens) = Tokenizer::new(&PostgreSqlDialect {}, sql).tokenize() else {
        return;
    };
    let mut statement_start = true;
    for token in tokens {
        match token {
            Token::Whitespace(_) => {}
            Token::SemiColon => statement_start = true,
            Token::Word(word) if statement_start => {
                statement_start = false;
                let keyword = word.value.to_ascii_uppercase();
                let severity = match keyword.as_str() {
                    "DROP" | "TRUNCATE" | "DELETE" => Some(Severity::Total),
                    "UPDATE" => Some(Severity::Write),
                    _ => None,
                };
                if let Some(severity) = severity {
                    findings.push((
                        severity,
                        format!("{keyword} statement (Mantra could not fully parse it)"),
                    ));
                }
            }
            _ => statement_start = false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reasons(sql: &str) -> Vec<String> {
        assess(sql).map(|risk| risk.reasons).unwrap_or_default()
    }

    #[test]
    fn single_table_writes_become_counts() {
        assert_eq!(
            super::count_query("update agents set status = 'paused' where slug = 'forge';")
                .as_deref(),
            Some("SELECT count(*) FROM agents WHERE slug = 'forge'")
        );
        assert_eq!(
            super::count_query("DELETE FROM s.t AS x WHERE x.a > 1").as_deref(),
            Some("SELECT count(*) FROM s.t AS x WHERE x.a > 1")
        );
        assert_eq!(
            super::count_query("delete from t").as_deref(),
            Some("SELECT count(*) FROM t")
        );
        assert!(super::count_query("update t set a = 1 from u where u.id = t.id").is_none());
        assert!(super::count_query("delete from t using u where u.id = t.id").is_none());
        assert!(super::count_query("drop table t").is_none());
    }

    #[test]
    fn harmless_statements_run_without_confirmation() {
        for sql in [
            "SELECT * FROM users",
            "INSERT INTO users (name) VALUES ('a')",
            "CREATE TABLE t (id int)",
            "ALTER TABLE t ADD COLUMN x int",
            "-- DROP TABLE users\nSELECT 1",
            "SELECT 'DROP TABLE users'",
        ] {
            assert_eq!(assess(sql), None, "{sql}");
        }
    }

    #[test]
    fn every_update_asks_first() {
        let risk = assess("UPDATE users SET name = 'a' WHERE id = 1").unwrap();
        assert_eq!(risk.reasons, ["UPDATE rewrites matching rows in users"]);
        assert!(!risk.severe);
        assert!(!assess("UPDATE users SET name = 'a'").unwrap().severe);
        assert!(assess("DELETE FROM users WHERE id = 1").unwrap().severe);
    }

    #[test]
    fn destructive_statements_are_explained() {
        assert_eq!(
            reasons("drop table public.users, orders cascade"),
            ["DROP TABLE public.users, orders removes it and all of its data"]
        );
        assert_eq!(
            reasons("TRUNCATE audit_log"),
            ["TRUNCATE audit_log removes every row"]
        );
        assert_eq!(
            reasons("/* cleanup */ DELETE FROM sessions"),
            ["DELETE without WHERE removes every row from sessions"]
        );
        assert_eq!(
            reasons("DELETE FROM sessions WHERE expires_at < now()"),
            ["DELETE removes matching rows from sessions"]
        );
        assert_eq!(
            reasons("UPDATE users SET admin = true"),
            ["UPDATE without WHERE changes every row in users"]
        );
        assert_eq!(
            reasons("ALTER TABLE users DROP COLUMN email"),
            ["ALTER TABLE users drops column email"]
        );
        assert_eq!(
            reasons("WITH old AS (SELECT 1) DELETE FROM sessions"),
            ["DELETE without WHERE removes every row from sessions"]
        );
    }

    #[test]
    fn scripts_list_the_worst_risk_first() {
        let risk = assess(
            "UPDATE a SET x = 1 WHERE id = 1; INSERT INTO b VALUES (1); DROP SCHEMA archive",
        )
        .unwrap();
        assert_eq!(risk.title, "This SQL can permanently remove data");
        assert_eq!(
            risk.reasons[0],
            "DROP SCHEMA archive removes it and all of its data"
        );
        assert_eq!(risk.reasons.len(), 2);
    }

    #[test]
    fn unparsable_sql_falls_back_to_leading_keywords() {
        assert_eq!(
            reasons("DROP TABLE users CASCADE CONSTRAINTS PURGE nonsense ((("),
            ["DROP statement (Mantra could not fully parse it)"]
        );
    }
}

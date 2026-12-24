//! Formats a SQL statement with sqlparser's pretty printer. The result is checked to parse
//! to the same statement, so formatting can never change what the SQL means.

use sqlparser::{
    dialect::PostgreSqlDialect,
    parser::Parser,
    tokenizer::{Token, Tokenizer, Whitespace},
};

/// `statement` pretty-printed, or why it was left alone.
pub fn statement(sql: &str) -> Result<String, String> {
    format(sql, true)
}

/// Like `statement`, for one or more statements; each ends with `;`.
pub fn script(sql: &str) -> Result<String, String> {
    format(sql, false)
}

fn format(sql: &str, single: bool) -> Result<String, String> {
    let dialect = PostgreSqlDialect {};
    let tokens = Tokenizer::new(&dialect, sql)
        .tokenize()
        .map_err(|error| error.message)?;
    // The pretty printer drops comments; keeping the user's notes matters more.
    if tokens.iter().any(|token| {
        matches!(
            token,
            Token::Whitespace(
                Whitespace::SingleLineComment { .. } | Whitespace::MultiLineComment(_)
            )
        )
    }) {
        return Err("it contains comments, which formatting would remove".into());
    }
    let parsed = Parser::parse_sql(&dialect, sql).map_err(|error| error.to_string())?;
    if parsed.is_empty() || (single && parsed.len() > 1) {
        return Err("select a single statement".into());
    }
    let mut formatted = parsed
        .iter()
        .map(|statement| format!("{statement:#}"))
        .collect::<Vec<_>>()
        .join(";\n\n");
    formatted = break_clauses(&formatted);
    let reparsed = Parser::parse_sql(&dialect, &formatted).map_err(|error| error.to_string())?;
    if reparsed.as_slice() != parsed.as_slice() {
        return Err("the formatted SQL would read differently".into());
    }
    if parsed.len() > 1 || sql.trim_end().ends_with(';') {
        formatted.push(';');
    }
    Ok(formatted)
}

/// sqlparser leaves `ON CONFLICT … DO UPDATE SET …`, `ORDER BY`, `LIMIT` and friends on the
/// line before; this starts each top-level clause on its own line and puts one assignment per
/// line after `DO UPDATE SET`. The caller's reparse check still guards the meaning.
fn break_clauses(sql: &str) -> String {
    const CLAUSES: [&str; 8] = [
        "ON CONFLICT",
        "DO UPDATE SET ",
        "DO NOTHING",
        "ORDER BY ",
        "LIMIT ",
        "OFFSET ",
        "RETURNING ",
        "WHERE ",
    ];
    let mut out = String::with_capacity(sql.len() + 32);
    let (mut depth, mut quote, mut assignments) = (0usize, None::<char>, false);
    let mut rest = sql;
    while let Some(character) = rest.chars().next() {
        let after = &rest[character.len_utf8()..];
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(character),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            (None, ' ') if depth == 0 => {
                // WHERE starts a line already, except after DO UPDATE SET.
                if let Some(clause) = CLAUSES.iter().find(|clause| {
                    after.starts_with(**clause) && (assignments || **clause != "WHERE ")
                }) {
                    assignments = *clause == "DO UPDATE SET ";
                    out.push('\n');
                    if assignments {
                        out.push_str("DO UPDATE SET\n  ");
                        rest = &after[clause.len()..];
                        continue;
                    }
                    rest = after;
                    continue;
                }
            }
            (None, ',') if depth == 0 && assignments && after.starts_with(' ') => {
                out.push_str(",\n  ");
                rest = &after[1..];
                continue;
            }
            _ => {}
        }
        out.push(character);
        rest = after;
    }
    out.lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::statement;

    #[test]
    fn formats_and_keeps_the_semicolon() {
        let formatted = statement(
            "select a.id, count(*) from agents a join runs r on r.agent_id = a.id group by a.id;",
        )
        .unwrap();
        assert!(formatted.starts_with("SELECT\n"), "{formatted}");
        assert!(
            formatted.contains("\nFROM\n") || formatted.contains("\nFROM "),
            "{formatted}"
        );
        assert!(formatted.ends_with(';'));
    }

    #[test]
    fn upserts_and_trailing_clauses_get_their_own_lines() {
        let formatted = super::script(
            "insert into s.t (code, note) values ('a, b', '署名') on conflict (code) do update set note = excluded.note, updated_at = now();",
        )
        .unwrap();
        assert_eq!(
            formatted,
            "INSERT INTO s.t (code, note)\nVALUES\n  ('a, b', '署名')\nON CONFLICT(code)\nDO UPDATE SET\n  note = excluded.note,\n  updated_at = now();"
        );
        let select = statement("select a from t where b > 1 order by a limit 5").unwrap();
        assert!(select.ends_with("\nORDER BY a\nLIMIT 5"), "{select}");
        let table =
            statement("create table t (id bigint primary key, name text not null)").unwrap();
        assert!(!table.lines().any(|line| line.ends_with(' ')), "{table:?}");
    }

    #[test]
    fn scripts_format_every_statement() {
        let formatted = super::script("select 1; select 2").unwrap();
        assert_eq!(formatted.matches(';').count(), 2, "{formatted}");
        assert!(formatted.contains(";\n\nSELECT"), "{formatted}");
        assert!(statement("select 1; select 2").is_err());
    }

    #[test]
    fn refuses_comments_and_broken_sql() {
        assert!(
            statement("SELECT 1 -- keep me")
                .unwrap_err()
                .contains("comments")
        );
        assert!(statement("SELEC 1").is_err());
    }
}

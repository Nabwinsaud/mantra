use sqlparser::{
    ast::Statement,
    dialect::PostgreSqlDialect,
    parser::Parser,
    tokenizer::{Location, Token, Tokenizer},
};

/// Every non-empty statement in `source`, split on semicolons the tokenizer sees (not those in
/// strings, comments, or dollar quotes). `None` when the SQL cannot be tokenized.
pub fn all(source: &str) -> Option<Vec<&str>> {
    let tokens = Tokenizer::new(&PostgreSqlDialect {}, source)
        .tokenize_with_location()
        .ok()?;
    let mut statements = Vec::new();
    let mut start = 0;
    for token in tokens
        .iter()
        .filter(|token| token.token == Token::SemiColon)
    {
        let end = location_to_byte(source, token.span.start) + 1;
        statements.push(source[start..end].trim());
        start = end;
    }
    statements.push(source[start..].trim());
    statements.retain(|statement| !statement.is_empty() && *statement != ";");
    Some(statements)
}

/// True when every statement only reads (SELECT, WITH … SELECT, VALUES, TABLE, SHOW, EXPLAIN).
pub fn only_reads(source: &str) -> bool {
    Parser::parse_sql(&PostgreSqlDialect {}, source).is_ok_and(|statements| {
        statements.iter().all(|statement| match statement {
            Statement::Query(query) => {
                !matches!(
                    *query.body,
                    sqlparser::ast::SetExpr::Insert(_)
                        | sqlparser::ast::SetExpr::Update(_)
                        | sqlparser::ast::SetExpr::Delete(_)
                ) && query.with.as_ref().is_none_or(|with| {
                    with.cte_tables.iter().all(|cte| {
                        matches!(
                            *cte.query.body,
                            sqlparser::ast::SetExpr::Select(_)
                                | sqlparser::ast::SetExpr::Query(_)
                                | sqlparser::ast::SetExpr::Values(_)
                                | sqlparser::ast::SetExpr::SetOperation { .. }
                                | sqlparser::ast::SetExpr::Table(_)
                        )
                    })
                })
            }
            Statement::ShowVariable { .. } | Statement::Explain { .. } => true,
            _ => false,
        })
    })
}

pub fn current(source: &str, cursor: usize) -> &str {
    let dialect = PostgreSqlDialect {};
    let Ok(tokens) = Tokenizer::new(&dialect, source).tokenize_with_location() else {
        return source;
    };
    let semicolons = tokens
        .iter()
        .filter(|token| token.token == Token::SemiColon)
        .map(|token| location_to_byte(source, token.span.start))
        .collect::<Vec<_>>();
    // An editor cursor commonly sits just after `;`. Treat that position as
    // belonging to the statement that ends at the semicolon, not an empty one.
    let mut anchor = if cursor > 0 && source[..cursor].ends_with(';') {
        cursor - 1
    } else {
        cursor
    };
    // On a blank line after a statement (the usual spot after typing `;` and Enter), that
    // statement is the one meant.
    let rest_of_line = source[cursor..].split('\n').next().unwrap_or("");
    if let Some(previous) = semicolons
        .iter()
        .copied()
        .rfind(|position| *position < anchor)
        && source[previous + 1..cursor].trim().is_empty()
        && rest_of_line.trim().is_empty()
    {
        anchor = previous;
    }
    let start = semicolons
        .iter()
        .copied()
        .take_while(|position| *position < anchor)
        .last()
        .map_or(0, |position| position + 1);
    let end = semicolons
        .iter()
        .copied()
        .find(|position| *position >= anchor)
        .map_or(source.len(), |position| position + 1);
    source[start..end].trim()
}

fn location_to_byte(source: &str, location: Location) -> usize {
    let line_start = source
        .split_inclusive('\n')
        .take(location.line.saturating_sub(1) as usize)
        .map(str::len)
        .sum::<usize>();
    line_start
        + source[line_start..]
            .chars()
            .take(location.column.saturating_sub(1) as usize)
            .map(char::len_utf8)
            .sum::<usize>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_statement_containing_cursor() {
        let sql = "SELECT 1;\n\nSELECT * FROM users;";
        assert_eq!(current(sql, 4), "SELECT 1;");
        assert_eq!(current(sql, 20), "SELECT * FROM users;");
    }

    #[test]
    fn a_blank_line_after_a_statement_selects_it() {
        let sql = "SELECT 1;\n\nSELECT 2;\n";
        assert_eq!(current(sql, sql.len()), "SELECT 2;");
        assert_eq!(current(sql, "SELECT 1;\n".len()), "SELECT 1;");
        assert_eq!(current(sql, "SELECT 1;\n\n".len()), "SELECT 2;");
    }

    #[test]
    fn splits_a_buffer_into_statements() {
        let sql = "SELECT ';';\n\n-- note; here\nCREATE FUNCTION f() RETURNS int AS $$ SELECT 1; $$ LANGUAGE sql;\nSELECT 2";
        let statements = all(sql).unwrap();
        assert_eq!(statements.len(), 3, "{statements:?}");
        assert_eq!(statements[0], "SELECT ';';");
        assert!(statements[1].ends_with("LANGUAGE sql;"));
        assert_eq!(statements[2], "SELECT 2");
        assert_eq!(all("  ;  ").unwrap(), Vec::<&str>::new());
    }

    #[test]
    fn read_only_buffers_are_recognised() {
        assert!(only_reads("SELECT * FROM users;\nselect current_date;"));
        assert!(only_reads("WITH t AS (SELECT 1) SELECT * FROM t"));
        assert!(!only_reads("SELECT 1; DELETE FROM users"));
        assert!(!only_reads(
            "WITH gone AS (DELETE FROM users RETURNING id) SELECT * FROM gone"
        ));
    }

    #[test]
    fn ignores_semicolons_inside_strings() {
        let sql = "SELECT ';' AS value; SELECT 2;";
        assert_eq!(current(sql, 8), "SELECT ';' AS value;");
    }

    #[test]
    fn cursor_immediately_after_semicolon_selects_previous_statement() {
        let sql = "SELECT * FROM users;";
        assert_eq!(current(sql, sql.len()), sql);
    }
}

//! Formats a SQL statement with sqlparser's pretty printer. The result is checked to parse
//! to the same statement, so formatting can never change what the SQL means.

use sqlparser::{
    dialect::PostgreSqlDialect,
    parser::Parser,
    tokenizer::{Token, Tokenizer, Whitespace},
};

/// `statement` pretty-printed, or why it was left alone.
pub fn statement(sql: &str) -> Result<String, String> {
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
    let [statement] = parsed.as_slice() else {
        return Err("select a single statement".into());
    };
    let mut formatted = format!("{statement:#}");
    let reparsed = Parser::parse_sql(&dialect, &formatted).map_err(|error| error.to_string())?;
    if reparsed.as_slice() != parsed.as_slice() {
        return Err("the formatted SQL would read differently".into());
    }
    if sql.trim_end().ends_with(';') {
        formatted.push(';');
    }
    Ok(formatted)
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
    fn refuses_comments_and_broken_sql() {
        assert!(
            statement("SELECT 1 -- keep me")
                .unwrap_err()
                .contains("comments")
        );
        assert!(statement("SELEC 1").is_err());
    }
}

use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};
use sqlparser::{
    dialect::PostgreSqlDialect,
    tokenizer::{Location, Token, Tokenizer, Whitespace},
};

/// Words drawn as SQL syntax. Many more words are keywords to the parser (`name`, `status`,
/// `data`…), but those are usually column names, so they stay plain.
const KEYWORDS: &[&str] = &[
    "ALL",
    "ALTER",
    "ANALYZE",
    "AND",
    "ANY",
    "AS",
    "ASC",
    "BEGIN",
    "BETWEEN",
    "BY",
    "CASCADE",
    "CASE",
    "CHECK",
    "COLUMN",
    "COMMIT",
    "CONCURRENTLY",
    "CONFLICT",
    "CONSTRAINT",
    "CREATE",
    "CROSS",
    "DECLARE",
    "DEFAULT",
    "DELETE",
    "DESC",
    "DISTINCT",
    "DO",
    "DROP",
    "EACH",
    "ELSE",
    "ELSIF",
    "END",
    "EXCEPT",
    "EXECUTE",
    "EXISTS",
    "EXPLAIN",
    "FALSE",
    "FETCH",
    "FILTER",
    "FIRST",
    "FOR",
    "FOREIGN",
    "FROM",
    "FULL",
    "FUNCTION",
    "GRANT",
    "GROUP",
    "HAVING",
    "IF",
    "ILIKE",
    "IN",
    "INDEX",
    "INNER",
    "INSERT",
    "INTERSECT",
    "INTERVAL",
    "INTO",
    "IS",
    "JOIN",
    "KEY",
    "LANGUAGE",
    "LAST",
    "LATERAL",
    "LEFT",
    "LIKE",
    "LIMIT",
    "LOOP",
    "MATERIALIZED",
    "NATURAL",
    "NOT",
    "NOTHING",
    "NULL",
    "NULLS",
    "OFFSET",
    "ON",
    "OR",
    "ORDER",
    "OUTER",
    "OVER",
    "PARTITION",
    "PERFORM",
    "PRIMARY",
    "RAISE",
    "RECURSIVE",
    "REFERENCES",
    "REFRESH",
    "RENAME",
    "REPLACE",
    "RETURN",
    "RETURNING",
    "RETURNS",
    "REVOKE",
    "RIGHT",
    "ROLLBACK",
    "ROW",
    "SAVEPOINT",
    "SELECT",
    "SET",
    "TABLE",
    "THEN",
    "TO",
    "TRIGGER",
    "TRUE",
    "TRUNCATE",
    "UNION",
    "UNIQUE",
    "UPDATE",
    "USING",
    "VALUES",
    "VIEW",
    "WHEN",
    "WHERE",
    "WINDOW",
    "WITH",
];

/// Type names, drawn like syntax but not bold.
const TYPES: &[&str] = &[
    "BIGINT",
    "BIGSERIAL",
    "BOOL",
    "BOOLEAN",
    "BYTEA",
    "CHAR",
    "CHARACTER",
    "DATE",
    "DECIMAL",
    "DOUBLE",
    "FLOAT",
    "INET",
    "INT",
    "INT2",
    "INT4",
    "INT8",
    "INTEGER",
    "JSON",
    "JSONB",
    "MONEY",
    "NUMERIC",
    "REAL",
    "SERIAL",
    "SMALLINT",
    "TEXT",
    "TIME",
    "TIMESTAMP",
    "TIMESTAMPTZ",
    "TIMETZ",
    "UUID",
    "VARCHAR",
    "VARYING",
    "ZONE",
];

pub fn lines(source: &str) -> Vec<Line<'static>> {
    let dialect = PostgreSqlDialect {};
    let tokens = match Tokenizer::new(&dialect, source).tokenize_with_location() {
        Ok(tokens) => tokens,
        Err(error) => return unfinished(source, &error.message, error.location),
    };
    // Neighbouring tokens decide how a word reads: `count(` is a function, `u.name` a column.
    let significant = tokens
        .iter()
        .enumerate()
        .filter(|(_, token)| !matches!(token.token, Token::Whitespace(_)))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let mut lines = vec![Line::default()];
    let mut characters = source.char_indices();
    let mut location = Location::new(1, 1);
    let mut offset = 0;
    for (index, token) in tokens.iter().enumerate() {
        let start = offset;
        // Use token locations only for styling. Displaying Token::to_string()
        // can rewrite literals, and comments/strings can contain newlines.
        while location < token.span.end {
            let Some((byte, character)) = characters.next() else {
                break;
            };
            offset = byte + character.len_utf8();
            if character == '\n' {
                location.line += 1;
                location.column = 1;
            } else {
                location.column += 1;
            }
        }
        let position = significant.binary_search(&index).ok();
        let neighbour = |step: isize| {
            position
                .and_then(|position| position.checked_add_signed(step))
                .and_then(|position| significant.get(position))
                .map(|index| &tokens[*index].token)
        };
        let style = token_style(&token.token, neighbour(-1), neighbour(1));
        push(&mut lines, &source[start..offset], style);
    }
    lines
}

/// Text that does not tokenize yet, usually while a quote or comment is still open: the part
/// before it is highlighted normally and the open literal is drawn as a string or comment.
fn unfinished(source: &str, message: &str, location: Location) -> Vec<Line<'static>> {
    let theme = crate::theme::current();
    let error_at = byte_offset(source, location);
    let (start, style) = if message.contains("comment") {
        (
            source[..error_at].rfind("/*"),
            Style::default()
                .fg(theme.dark_gray)
                .add_modifier(Modifier::ITALIC),
        )
    } else if message.contains("dollar") {
        (
            source[..error_at]
                .rfind('$')
                .and_then(|end| source[..end].rfind('$')),
            Style::default().fg(theme.green),
        )
    } else if message.contains("string") || message.contains("delimiter") {
        (Some(error_at), Style::default().fg(theme.green))
    } else {
        (None, Style::default())
    };
    let Some(start) = start.filter(|start| *start < source.len()) else {
        return source
            .split('\n')
            .map(|line| Line::raw(line.to_owned()))
            .collect();
    };
    let mut lines = lines(&source[..start]);
    push(&mut lines, &source[start..], style);
    lines
}

fn byte_offset(source: &str, location: Location) -> usize {
    let mut line = 1;
    let mut column = 1;
    for (index, character) in source.char_indices() {
        if line == location.line && column == location.column {
            return index;
        }
        if character == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    source.len()
}

/// Appends `text` in `style`, starting a new line at each newline.
fn push(lines: &mut Vec<Line<'static>>, text: &str, style: Style) {
    if lines.is_empty() {
        lines.push(Line::default());
    }
    for (index, part) in text.split('\n').enumerate() {
        if index > 0 {
            lines.push(Line::default());
        }
        if !part.is_empty() {
            lines
                .last_mut()
                .expect("at least one line")
                .spans
                .push(Span::styled(part.to_owned(), style));
        }
    }
}

fn token_style(token: &Token, previous: Option<&Token>, next: Option<&Token>) -> Style {
    let theme = crate::theme::current();
    match token {
        Token::Word(word) if word.quote_style.is_some() => Style::default().fg(theme.cyan),
        Token::Word(word) => {
            let upper = word.value.to_ascii_uppercase();
            let qualified = matches!(previous, Some(Token::Period));
            if !qualified
                && matches!(next, Some(Token::LParen))
                && !KEYWORDS.contains(&upper.as_str())
            {
                Style::default().fg(theme.cyan)
            } else if qualified || matches!(next, Some(Token::Period)) {
                Style::default()
            } else if KEYWORDS.contains(&upper.as_str()) {
                Style::default()
                    .fg(theme.magenta)
                    .add_modifier(Modifier::BOLD)
            } else if TYPES.contains(&upper.as_str()) {
                Style::default().fg(theme.magenta)
            } else {
                Style::default()
            }
        }
        Token::Number(..) => Style::default().fg(theme.light_blue),
        Token::SingleQuotedString(_)
        | Token::DoubleQuotedString(_)
        | Token::DollarQuotedString(_)
        | Token::EscapedStringLiteral(_)
        | Token::NationalStringLiteral(_) => Style::default().fg(theme.green),
        Token::Whitespace(Whitespace::SingleLineComment { .. })
        | Token::Whitespace(Whitespace::MultiLineComment(_)) => Style::default()
            .fg(theme.dark_gray)
            .add_modifier(Modifier::ITALIC),
        Token::Placeholder(_) => Style::default().fg(theme.yellow),
        Token::Eq
        | Token::Neq
        | Token::Lt
        | Token::Gt
        | Token::LtEq
        | Token::GtEq
        | Token::Plus
        | Token::Minus
        | Token::Mul
        | Token::Div
        | Token::DoubleColon
        | Token::Arrow
        | Token::LongArrow => Style::default().fg(theme.yellow),
        _ => Style::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_source_lines_through_comments_literals_and_incomplete_input() {
        for source in [
            "UPDATE users SET name = 'Alice';\n\n\n-- update users\n\nselect",
            "-- first\n-- second\nSELECT 1;\n",
            "/* multi\nline λ comment */\nSELECT 1;",
            "SELECT 'O''Reilly', E'\\n', $$multi\nline$$;\n",
            "SELECT \"a\"\"b\", 'λ'; -- unicode\nSELECT 2;",
            "-- comment\nSELECT 'unfinished\n\n",
            "/* unfinished\n\n",
            "\n\n",
            "",
        ] {
            let highlighted = lines(source);
            let rendered: Vec<String> = highlighted
                .iter()
                .map(|line| {
                    line.spans
                        .iter()
                        .map(|span| span.content.as_ref())
                        .collect()
                })
                .collect();
            assert_eq!(
                rendered,
                source.split('\n').collect::<Vec<_>>(),
                "{source:?}"
            );
            assert!(
                highlighted
                    .iter()
                    .flat_map(|line| &line.spans)
                    .all(|span| !span.content.contains('\n'))
            );
        }
    }

    #[test]
    fn preserves_multiline_sql_text() {
        let highlighted = lines("SELECT 1;\n-- hello");
        assert_eq!(highlighted.len(), 2);
        assert_eq!(
            highlighted[0]
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>(),
            "SELECT 1;"
        );
    }

    fn style_of(source: &str, word: &str) -> Style {
        lines(source)
            .iter()
            .flat_map(|line| line.spans.iter())
            .find(|span| span.content == word)
            .map(|span| span.style)
            .unwrap_or_else(|| panic!("{word} in {source}"))
    }

    #[test]
    fn column_names_stay_plain_and_functions_and_keywords_stand_out() {
        let theme = crate::theme::current();
        let sql = "SELECT name, status, u.data, count(*) FROM users u WHERE id::text = 'x'";
        assert_eq!(style_of(sql, "name"), Style::default());
        assert_eq!(style_of(sql, "status"), Style::default());
        assert_eq!(style_of(sql, "data"), Style::default());
        assert_eq!(style_of(sql, "count").fg, Some(theme.cyan));
        assert_eq!(style_of(sql, "SELECT").fg, Some(theme.magenta));
        assert_eq!(style_of(sql, "text").fg, Some(theme.magenta));
    }

    #[test]
    fn an_open_quote_keeps_the_rest_highlighted() {
        let theme = crate::theme::current();
        let sql = "SELECT id FROM users WHERE name = 'Ali";
        assert_eq!(style_of(sql, "SELECT").fg, Some(theme.magenta));
        assert_eq!(style_of(sql, "'Ali").fg, Some(theme.green));
        let sql = "SELECT 1; /* still typing\nmore";
        assert_eq!(style_of(sql, "SELECT").fg, Some(theme.magenta));
        assert_eq!(style_of(sql, "more").add_modifier, Modifier::ITALIC);
    }
}

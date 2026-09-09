use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use sqlparser::{
    dialect::PostgreSqlDialect,
    keywords::Keyword,
    tokenizer::{Location, Token, Tokenizer, Whitespace},
};

pub fn lines(source: &str) -> Vec<Line<'static>> {
    let dialect = PostgreSqlDialect {};
    let Ok(tokens) = Tokenizer::new(&dialect, source).tokenize_with_location() else {
        return source
            .split('\n')
            .map(|line| Line::raw(line.to_owned()))
            .collect();
    };
    let mut lines = vec![Line::default()];
    let mut characters = source.char_indices();
    let mut location = Location::new(1, 1);
    let mut offset = 0;
    for token in tokens {
        let start = offset;
        // Use token locations only for styling. Displaying Token::to_string()
        // can rewrite literals, and comments/strings can contain newlines.
        while location < token.span.end {
            let Some((index, character)) = characters.next() else {
                break;
            };
            offset = index + character.len_utf8();
            if character == '\n' {
                location.line += 1;
                location.column = 1;
            } else {
                location.column += 1;
            }
        }
        let style = token_style(&token.token);
        for (index, part) in source[start..offset].split('\n').enumerate() {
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
    lines
}

fn token_style(token: &Token) -> Style {
    match token {
        Token::Word(word) if word.keyword != Keyword::NoKeyword => Style::default()
            .fg(Color::Magenta)
            .add_modifier(Modifier::BOLD),
        Token::Word(word) if word.quote_style.is_some() => Style::default().fg(Color::Cyan),
        Token::Number(..) => Style::default().fg(Color::LightBlue),
        Token::SingleQuotedString(_)
        | Token::DoubleQuotedString(_)
        | Token::DollarQuotedString(_)
        | Token::EscapedStringLiteral(_)
        | Token::NationalStringLiteral(_) => Style::default().fg(Color::Green),
        Token::Whitespace(Whitespace::SingleLineComment { .. })
        | Token::Whitespace(Whitespace::MultiLineComment(_)) => Style::default()
            .fg(Color::DarkGray)
            .add_modifier(Modifier::ITALIC),
        Token::Eq
        | Token::Neq
        | Token::Lt
        | Token::Gt
        | Token::LtEq
        | Token::GtEq
        | Token::Plus
        | Token::Minus
        | Token::Mul
        | Token::Div => Style::default().fg(Color::Yellow),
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
}

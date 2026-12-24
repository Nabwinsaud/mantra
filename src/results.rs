//! Client-side view of a result set: sorting, filtering, and export formats.

use std::cmp::Ordering;

/// Result cells arrive as display strings; PostgreSQL NULL is this marker. PostgreSQL text
/// values can never contain a NUL byte, so it cannot collide with a real value such as 'NULL'.
pub const NULL: &str = "\0";

/// How a cell reads in plain-text copies: SQL NULL becomes the word NULL.
pub fn display(cell: &str) -> &str {
    if cell == NULL { "NULL" } else { cell }
}

/// How a cell reads on screen: SQL NULL is `<null>`, so it never looks like the text 'NULL'.
pub fn on_screen(cell: &str) -> &str {
    if cell == NULL { "<null>" } else { cell }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    Ascending,
    Descending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Csv,
    Tsv,
    Json,
    Markdown,
}

impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Tsv => "tsv",
            Self::Json => "json",
            Self::Markdown => "md",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Tsv => "TSV",
            Self::Json => "JSON",
            Self::Markdown => "Markdown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportTarget {
    Clipboard,
    File,
}

/// Rows matching `filter` (case-insensitive, any cell), ordered by `sort`.
pub fn view(
    rows: &[Vec<String>],
    filter: &str,
    sort: Option<(usize, SortDirection)>,
) -> Vec<Vec<String>> {
    let needle = filter.trim().to_lowercase();
    let mut visible = rows
        .iter()
        .filter(|row| {
            needle.is_empty()
                || row
                    .iter()
                    .any(|cell| on_screen(cell).to_lowercase().contains(&needle))
        })
        .cloned()
        .collect::<Vec<_>>();
    if let Some((column, direction)) = sort {
        visible.sort_by(|a, b| {
            let ordering = compare_cells(
                a.get(column).map_or(NULL, String::as_str),
                b.get(column).map_or(NULL, String::as_str),
            );
            match (direction, a.get(column), b.get(column)) {
                // NULLs stay last in both directions, like ORDER BY ... NULLS LAST.
                (_, Some(x), Some(y)) if x == NULL || y == NULL => ordering,
                (SortDirection::Descending, _, _) => ordering.reverse(),
                _ => ordering,
            }
        });
    }
    visible
}

/// Numbers compare numerically, everything else case-insensitively; NULL sorts last.
fn compare_cells(a: &str, b: &str) -> Ordering {
    match (a == NULL, b == NULL) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        _ => {}
    }
    match (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
        (Ok(x), Ok(y)) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
        _ => a
            .to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b)),
    }
}

pub fn export(columns: &[String], rows: &[Vec<String>], format: ExportFormat) -> String {
    match format {
        ExportFormat::Csv => delimited(columns, rows, ','),
        ExportFormat::Tsv => delimited(columns, rows, '\t'),
        ExportFormat::Json => json(columns, rows),
        ExportFormat::Markdown => markdown(columns, rows),
    }
}

fn delimited(columns: &[String], rows: &[Vec<String>], separator: char) -> String {
    let field = |value: &str, is_null: bool| -> String {
        if is_null {
            return String::new();
        }
        if separator == '\t' {
            return value.replace(['\t', '\n', '\r'], " ");
        }
        if value.contains([separator, '"', '\n', '\r'])
            || value.starts_with(' ')
            || value.ends_with(' ')
        {
            format!("\"{}\"", value.replace('"', "\"\""))
        } else {
            value.to_owned()
        }
    };
    let mut out = String::new();
    let line = |cells: Vec<String>| cells.join(&separator.to_string());
    out.push_str(&line(
        columns.iter().map(|column| field(column, false)).collect(),
    ));
    out.push('\n');
    for row in rows {
        out.push_str(&line(
            row.iter().map(|cell| field(cell, cell == NULL)).collect(),
        ));
        out.push('\n');
    }
    out
}

fn json(columns: &[String], rows: &[Vec<String>]) -> String {
    let records = rows
        .iter()
        .map(|row| {
            let mut object = serde_json::Map::new();
            for (column, cell) in columns.iter().zip(row) {
                let value = if cell == NULL {
                    serde_json::Value::Null
                } else if let Ok(
                    parsed @ (serde_json::Value::Object(_) | serde_json::Value::Array(_)),
                ) = serde_json::from_str::<serde_json::Value>(cell)
                {
                    parsed
                } else {
                    serde_json::Value::String(cell.clone())
                };
                object.insert(column.clone(), value);
            }
            serde_json::Value::Object(object)
        })
        .collect::<Vec<_>>();
    let mut out = serde_json::to_string_pretty(&records).unwrap_or_else(|_| "[]".into());
    out.push('\n');
    out
}

fn markdown(columns: &[String], rows: &[Vec<String>]) -> String {
    let cell = |value: &str| value.replace('|', "\\|").replace(['\n', '\r'], " ");
    let mut out = format!(
        "| {} |\n|{}|\n",
        columns
            .iter()
            .map(|column| cell(column))
            .collect::<Vec<_>>()
            .join(" | "),
        columns.iter().map(|_| "---").collect::<Vec<_>>().join("|")
    );
    for row in rows {
        out.push_str(&format!(
            "| {} |\n",
            row.iter()
                .map(|value| cell(display(value)))
                .collect::<Vec<_>>()
                .join(" | ")
        ));
    }
    out
}

/// A cell value prepared for reading: JSON is pretty-printed.
pub fn readable(value: &str) -> String {
    let value = on_screen(value);
    match serde_json::from_str::<serde_json::Value>(value) {
        Ok(parsed @ (serde_json::Value::Object(_) | serde_json::Value::Array(_))) => {
            serde_json::to_string_pretty(&parsed).unwrap_or_else(|_| value.to_owned())
        }
        _ => value.to_owned(),
    }
}

/// A plain number as PostgreSQL prints one: `42`, `-3.50`, `1e-05`.
pub fn is_number(value: &str) -> bool {
    let digits = value.strip_prefix('-').unwrap_or(value);
    digits
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_digit())
        && digits.parse::<f64>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(values: &[&[&str]]) -> Vec<Vec<String>> {
        values
            .iter()
            .map(|row| row.iter().map(|cell| (*cell).to_owned()).collect())
            .collect()
    }

    #[test]
    fn numbers_are_recognised_for_alignment() {
        for number in ["42", "-3.50", "0.000100", "1e-05"] {
            assert!(super::is_number(number), "{number}");
        }
        for text in ["", "-", "NaN", "inf", "12a", "2026-12-24", "+1", " 1"] {
            assert!(!super::is_number(text), "{text}");
        }
    }

    #[test]
    fn sorting_is_numeric_aware_and_keeps_nulls_last() {
        let data = rows(&[&["10", "b"], &["9", "A"], &[NULL, "c"], &["100", "a"]]);
        let firsts = |sorted: Vec<Vec<String>>| {
            sorted
                .into_iter()
                .map(|row| row[0].clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            firsts(view(&data, "", Some((0, SortDirection::Ascending)))),
            ["9", "10", "100", NULL]
        );
        assert_eq!(
            firsts(view(&data, "", Some((0, SortDirection::Descending)))),
            ["100", "10", "9", NULL]
        );
        let seconds = view(&data, "", Some((1, SortDirection::Ascending)))
            .into_iter()
            .map(|row| row[1].clone())
            .collect::<Vec<_>>();
        assert_eq!(seconds, ["A", "a", "b", "c"]);
    }

    #[test]
    fn filtering_matches_any_cell_case_insensitively() {
        let data = rows(&[&["1", "Ada Lovelace"], &["2", "Linus"], &["3", "grace"]]);
        assert_eq!(view(&data, "LOVE", None).len(), 1);
        assert_eq!(view(&data, "a", None).len(), 2);
        assert_eq!(view(&data, "  ", None).len(), 3);
    }

    #[test]
    fn exports_quote_and_escape_correctly() {
        let columns = vec!["id".to_owned(), "note".to_owned()];
        let data = rows(&[&["1", "say \"hi\", ok"], &["2", NULL], &["3", "a|b\nc"]]);
        assert_eq!(
            export(&columns, &data, ExportFormat::Csv),
            "id,note\n1,\"say \"\"hi\"\", ok\"\n2,\n3,\"a|b\nc\"\n"
        );
        assert_eq!(
            export(&columns, &data, ExportFormat::Tsv),
            "id\tnote\n1\tsay \"hi\", ok\n2\t\n3\ta|b c\n"
        );
        assert_eq!(
            export(&columns, &data, ExportFormat::Markdown),
            "| id | note |\n|---|---|\n| 1 | say \"hi\", ok |\n| 2 | NULL |\n| 3 | a\\|b c |\n"
        );
        let json: serde_json::Value = serde_json::from_str(&export(
            &columns,
            &rows(&[&["1", NULL], &["2", "{\"a\":1}"]]),
            ExportFormat::Json,
        ))
        .unwrap();
        assert_eq!(json[0]["note"], serde_json::Value::Null);
        assert_eq!(json[1]["note"]["a"], 1);
        assert_eq!(json[1]["id"], "2");
    }

    #[test]
    fn the_text_null_is_not_a_sql_null() {
        let columns = vec!["note".to_owned()];
        let data = rows(&[&["NULL"], &[NULL]]);
        assert_eq!(export(&columns, &data, ExportFormat::Csv), "note\nNULL\n\n");
        let json: serde_json::Value =
            serde_json::from_str(&export(&columns, &data, ExportFormat::Json)).unwrap();
        assert_eq!(json[0]["note"], "NULL");
        assert_eq!(json[1]["note"], serde_json::Value::Null);
        assert_eq!(display(NULL), "NULL");
        assert_eq!(view(&data, "null", None).len(), 2);
    }

    #[test]
    fn json_cells_are_pretty_printed_for_reading() {
        assert_eq!(
            readable("{\"a\":[1,2]}"),
            "{\n  \"a\": [\n    1,\n    2\n  ]\n}"
        );
        assert_eq!(readable("plain text"), "plain text");
        assert_eq!(readable("42"), "42");
    }
}

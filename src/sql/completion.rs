use nucleo_matcher::{
    Config, Matcher,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};
use sqlparser::{
    dialect::PostgreSqlDialect,
    keywords::Keyword,
    tokenizer::{Token, Tokenizer, Whitespace},
};

const KEYWORDS: &[&str] = &[
    "SELECT",
    "FROM",
    "WHERE",
    "JOIN",
    "LEFT JOIN",
    "RIGHT JOIN",
    "INNER JOIN",
    "ON",
    "GROUP BY",
    "ORDER BY",
    "HAVING",
    "LIMIT",
    "OFFSET",
    "INSERT INTO",
    "VALUES",
    "UPDATE",
    "SET",
    "DELETE FROM",
    "RETURNING",
    "WITH",
    "AS",
    "DISTINCT",
    "UNION",
    "UNION ALL",
    "CREATE TABLE",
    "ALTER TABLE",
    "DROP TABLE",
    "BEGIN",
    "COMMIT",
    "ROLLBACK",
    "EXPLAIN",
    "ANALYZE",
    "NULL",
    "TRUE",
    "FALSE",
    "CASE",
    "WHEN",
    "THEN",
    "ELSE",
    "END",
    "AND",
    "OR",
    "NOT",
    "IN",
    "IS NULL",
    "IS NOT NULL",
    "LIKE",
    "ILIKE",
    "BETWEEN",
    "EXISTS",
    "ASC",
    "DESC",
    "NULLS LAST",
    "FULL JOIN",
    "CROSS JOIN",
    "LATERAL",
    "OVER",
    "PARTITION BY",
    "FILTER",
    "INTERVAL",
    "CAST",
    "ON CONFLICT",
    "DO NOTHING",
    "DO UPDATE SET",
    "EXCLUDED",
    "TRUNCATE",
    "CREATE INDEX",
    "CREATE UNIQUE INDEX",
    "CONCURRENTLY",
    "CREATE VIEW",
    "CREATE MATERIALIZED VIEW",
    "REFRESH MATERIALIZED VIEW",
    "CREATE OR REPLACE FUNCTION",
    "RETURNS",
    "RETURNS TRIGGER",
    "RETURNS TABLE",
    "LANGUAGE plpgsql",
    "LANGUAGE sql",
    "DECLARE",
    "RETURN",
    "RETURN NEW",
    "RAISE NOTICE",
    "RAISE EXCEPTION",
    "IF",
    "ELSIF",
    "END IF",
    "LOOP",
    "END LOOP",
    "PERFORM",
    "CREATE TRIGGER",
    "BEFORE",
    "AFTER",
    "INSTEAD OF",
    "FOR EACH ROW",
    "FOR EACH STATEMENT",
    "EXECUTE FUNCTION",
    "NEW",
    "OLD",
    "TG_OP",
    "TG_TABLE_NAME",
    "DROP TRIGGER",
    "DROP FUNCTION",
    "DROP INDEX",
    "ADD COLUMN",
    "DROP COLUMN",
    "RENAME TO",
    "PRIMARY KEY",
    "REFERENCES",
    "DEFAULT",
    "UNIQUE",
    "NOT NULL",
    "TEXT",
    "INTEGER",
    "BIGINT",
    "BOOLEAN",
    "NUMERIC",
    "DATE",
    "TIMESTAMPTZ",
    "JSONB",
    "UUID",
    "BIGSERIAL",
];

/// Built-in PostgreSQL functions: the text to insert and what it does. A name ending in `()`
/// takes arguments (the cursor lands between the parentheses) unless it is in NO_ARGUMENTS.
const FUNCTIONS: &[(&str, &str)] = &[
    ("now()", "timestamptz · when the transaction started"),
    ("current_date", "date · today"),
    ("current_time", "timetz · time of day"),
    (
        "current_timestamp",
        "timestamptz · when the transaction started",
    ),
    ("localtimestamp", "timestamp · now, without time zone"),
    ("clock_timestamp()", "timestamptz · the real current time"),
    (
        "statement_timestamp()",
        "timestamptz · when the statement started",
    ),
    (
        "date_trunc()",
        "date_trunc('day', ts) · round down to a unit",
    ),
    ("extract()", "extract(year FROM ts) · one field of a date"),
    ("date_part()", "date_part('dow', ts) · one field of a date"),
    ("age()", "age(ts[, ts]) · interval between two times"),
    ("to_char()", "to_char(ts, 'YYYY-MM-DD') · format as text"),
    ("to_date()", "to_date(text, 'YYYY-MM-DD') · parse a date"),
    (
        "to_timestamp()",
        "to_timestamp(epoch) · seconds to timestamptz",
    ),
    ("make_date()", "make_date(year, month, day)"),
    (
        "make_interval()",
        "make_interval(days => 7) · build an interval",
    ),
    (
        "date_bin()",
        "date_bin('15 minutes', ts, origin) · bucket times",
    ),
    (
        "generate_series()",
        "generate_series(start, stop[, step]) · a row per value",
    ),
    ("count(*)", "aggregate · number of rows"),
    ("count()", "count(expr) · non-null values"),
    ("sum()", "aggregate · total"),
    ("avg()", "aggregate · average"),
    ("min()", "aggregate · smallest value"),
    ("max()", "aggregate · largest value"),
    (
        "string_agg()",
        "string_agg(expr, ', ') · join values into text",
    ),
    ("array_agg()", "aggregate · values into an array"),
    ("json_agg()", "aggregate · rows into a JSON array"),
    ("jsonb_agg()", "aggregate · rows into a jsonb array"),
    (
        "jsonb_object_agg()",
        "jsonb_object_agg(key, value) · pairs into an object",
    ),
    ("bool_and()", "aggregate · true when all are true"),
    ("bool_or()", "aggregate · true when any is true"),
    (
        "percentile_cont()",
        "percentile_cont(0.5) WITHIN GROUP (ORDER BY x) · median",
    ),
    ("row_number()", "window · 1, 2, 3… OVER (ORDER BY …)"),
    ("rank()", "window · rank with gaps OVER (ORDER BY …)"),
    ("dense_rank()", "window · rank without gaps"),
    (
        "lag()",
        "lag(expr[, offset]) OVER (…) · previous row's value",
    ),
    ("lead()", "lead(expr[, offset]) OVER (…) · next row's value"),
    ("first_value()", "window · first value in the frame"),
    ("last_value()", "window · last value in the frame"),
    ("ntile()", "ntile(4) OVER (…) · split rows into buckets"),
    ("coalesce()", "coalesce(a, b, …) · first non-null"),
    ("nullif()", "nullif(a, b) · null when equal"),
    ("greatest()", "greatest(a, b, …) · largest argument"),
    ("least()", "least(a, b, …) · smallest argument"),
    ("lower()", "text · lowercase"),
    ("upper()", "text · uppercase"),
    ("initcap()", "text · Capitalize Each Word"),
    ("length()", "text · number of characters"),
    (
        "substring()",
        "substring(text FROM 1 FOR 3) · part of a string",
    ),
    ("trim()", "trim(text) · strip spaces"),
    ("concat()", "concat(a, b, …) · join, ignoring nulls"),
    (
        "concat_ws()",
        "concat_ws(', ', a, b) · join with a separator",
    ),
    ("replace()", "replace(text, from, to)"),
    ("split_part()", "split_part(text, ',', 1) · nth field"),
    ("position()", "position('x' IN text) · index of a substring"),
    ("left()", "left(text, n) · first n characters"),
    ("right()", "right(text, n) · last n characters"),
    ("lpad()", "lpad(text, length, fill)"),
    (
        "regexp_replace()",
        "regexp_replace(text, pattern, replacement[, 'g'])",
    ),
    (
        "regexp_match()",
        "regexp_match(text, pattern) · captured groups",
    ),
    ("starts_with()", "starts_with(text, prefix) · boolean"),
    ("format()", "format('%s = %L', a, b) · printf-style text"),
    ("string_to_array()", "string_to_array(text, ',')"),
    ("md5()", "text · MD5 hash"),
    ("round()", "round(number[, places])"),
    ("ceil()", "number · round up"),
    ("floor()", "number · round down"),
    ("abs()", "number · absolute value"),
    ("mod()", "mod(a, b) · remainder"),
    ("power()", "power(a, b)"),
    ("random()", "double · between 0 and 1"),
    ("gen_random_uuid()", "uuid · random v4 UUID"),
    (
        "jsonb_build_object()",
        "jsonb_build_object('key', value, …)",
    ),
    ("json_build_object()", "json_build_object('key', value, …)"),
    ("jsonb_build_array()", "jsonb_build_array(a, b, …)"),
    ("to_jsonb()", "to_jsonb(row or value)"),
    ("row_to_json()", "row_to_json(row) · a row as JSON"),
    (
        "jsonb_array_elements()",
        "jsonb_array_elements(arr) · a row per element",
    ),
    ("jsonb_each()", "jsonb_each(obj) · a row per key"),
    ("jsonb_set()", "jsonb_set(doc, '{path}', value)"),
    (
        "jsonb_typeof()",
        "jsonb_typeof(value) · object, array, string…",
    ),
    ("jsonb_array_length()", "jsonb_array_length(arr)"),
    ("jsonb_pretty()", "jsonb_pretty(doc) · indented text"),
    ("array_length()", "array_length(arr, 1)"),
    ("cardinality()", "cardinality(arr) · number of elements"),
    ("unnest()", "unnest(arr) · a row per element"),
    ("array_append()", "array_append(arr, value)"),
    ("array_to_string()", "array_to_string(arr, ', ')"),
    ("array_position()", "array_position(arr, value)"),
    ("pg_typeof()", "pg_typeof(value) · its type"),
    ("current_user", "name · the role running the query"),
    ("current_database()", "name · this database"),
    ("current_schema()", "name · first schema on the search path"),
    ("version()", "text · server version"),
    ("pg_size_pretty()", "pg_size_pretty(bytes) · e.g. 12 MB"),
    (
        "pg_total_relation_size()",
        "pg_total_relation_size('table') · bytes incl. indexes",
    ),
    (
        "pg_relation_size()",
        "pg_relation_size('table') · bytes of the table",
    ),
    ("pg_sleep()", "pg_sleep(seconds)"),
    (
        "pg_cancel_backend()",
        "pg_cancel_backend(pid) · cancel its query",
    ),
    (
        "pg_terminate_backend()",
        "pg_terminate_backend(pid) · end the session",
    ),
    ("pg_backend_pid()", "int · this session's process id"),
    ("nextval()", "nextval('sequence') · next id"),
    ("currval()", "currval('sequence') · last id in this session"),
    ("setval()", "setval('sequence', value)"),
];

const NO_ARGUMENTS: &[&str] = &[
    "now()",
    "clock_timestamp()",
    "statement_timestamp()",
    "count(*)",
    "row_number()",
    "rank()",
    "dense_rank()",
    "random()",
    "gen_random_uuid()",
    "current_database()",
    "current_schema()",
    "version()",
    "pg_backend_pid()",
];

/// Statement templates: the name shown and the text inserted.
const SNIPPETS: &[(&str, &str)] = &[
    (
        "trigger function (snippet)",
        "CREATE OR REPLACE FUNCTION function_name() RETURNS trigger\nLANGUAGE plpgsql AS $$\nBEGIN\n    -- NEW: the new row (INSERT/UPDATE) · OLD: the old row (UPDATE/DELETE) · TG_OP: the event\n    RETURN NEW;\nEND;\n$$;",
    ),
    (
        "trigger on table (snippet)",
        "CREATE TRIGGER trigger_name\n    AFTER INSERT OR UPDATE ON table_name\n    FOR EACH ROW EXECUTE FUNCTION function_name();",
    ),
    (
        "updated_at trigger (snippet)",
        "CREATE OR REPLACE FUNCTION set_updated_at() RETURNS trigger\nLANGUAGE plpgsql AS $$\nBEGIN\n    NEW.updated_at := now();\n    RETURN NEW;\nEND;\n$$;\n\nCREATE TRIGGER set_updated_at\n    BEFORE UPDATE ON table_name\n    FOR EACH ROW EXECUTE FUNCTION set_updated_at();",
    ),
    (
        "upsert (snippet)",
        "INSERT INTO table_name (id, column_name)\nVALUES (1, 'value')\nON CONFLICT (id) DO UPDATE SET column_name = EXCLUDED.column_name;",
    ),
    (
        "function returning rows (snippet)",
        "CREATE OR REPLACE FUNCTION function_name(arg integer)\nRETURNS TABLE (id integer, name text)\nLANGUAGE sql STABLE AS $$\n    SELECT id, name FROM table_name WHERE id = arg;\n$$;",
    ),
];

/// User functions (`name(args)` signatures) as completion items: `name()`, deduplicated.
fn function_items(functions: &[String]) -> Vec<String> {
    let mut items = Vec::new();
    for signature in functions {
        let name = signature.split('(').next().unwrap_or(signature);
        let item = format!("{name}()");
        if !items.contains(&item) {
            items.push(item);
        }
    }
    items
}

/// What a candidate is, shown beside it in the completion list.
pub fn detail(candidate: &str, functions: &[String]) -> Option<String> {
    if let Some((_, detail)) = FUNCTIONS.iter().find(|(name, _)| *name == candidate) {
        return Some((*detail).to_owned());
    }
    if SNIPPETS.iter().any(|(name, _)| *name == candidate) {
        return Some("inserts a template".into());
    }
    let name = candidate.strip_suffix("()")?;
    functions
        .iter()
        .find(|signature| signature.split('(').next() == Some(name))
        .map(|signature| format!("your function · {signature}"))
}

/// The text a candidate inserts, and where the cursor lands in it (a byte offset).
pub fn insertion(candidate: &str, functions: &[String]) -> (String, usize) {
    if let Some((_, body)) = SNIPPETS.iter().find(|(name, _)| *name == candidate) {
        return ((*body).to_owned(), body.len());
    }
    let Some(name) = candidate.strip_suffix("()") else {
        return (candidate.to_owned(), candidate.len());
    };
    let takes_arguments = if FUNCTIONS.iter().any(|(item, _)| *item == candidate) {
        !NO_ARGUMENTS.contains(&candidate)
    } else {
        // A user function: its signature lists its arguments.
        functions.iter().any(|signature| {
            signature
                .strip_prefix(name)
                .and_then(|rest| rest.strip_prefix('('))
                .is_some_and(|arguments| arguments != ")")
        })
    };
    let cursor = if takes_arguments {
        candidate.len() - 1
    } else {
        candidate.len()
    };
    (candidate.to_owned(), cursor)
}

pub fn prefix(source: &str, cursor: usize) -> &str {
    let before = &source[..cursor];
    let start = before
        .char_indices()
        .rev()
        .find(|(_, character)| {
            !character.is_alphanumeric() && *character != '_' && *character != '.'
        })
        .map_or(0, |(index, character)| index + character.len_utf8());
    &before[start..]
}

pub fn candidates(
    source: &str,
    cursor: usize,
    schema_items: &[String],
    relation_items: &[String],
    functions: &[String],
    forced: bool,
) -> Vec<String> {
    let before_cursor = &source[..cursor];
    // A partially typed literal/comment is not a place for SQL completions.
    let Ok(tokens) = Tokenizer::new(&PostgreSqlDialect {}, before_cursor).tokenize() else {
        return Vec::new();
    };
    if matches!(tokens.last(), Some(Token::Whitespace(Whitespace::SingleLineComment { comment, .. }))
        if !comment.ends_with('\n'))
    {
        return Vec::new();
    }
    let needle = prefix(source, cursor);
    if !forced && needle.chars().count() < 2 {
        return Vec::new();
    }

    // Read the whole current statement, not only the text before the cursor. This matters while
    // editing a SELECT list: its FROM clause normally appears later in the SQL.
    let statement = crate::sql::statement::current(source, cursor);
    let relations = referenced_relations(statement);
    let before_prefix = &source[..cursor - needle.len()];
    // After AS the user is naming something; a suggestion there only steals Enter.
    if !forced && follows_as(before_prefix) {
        return Vec::new();
    }
    let expects_relation = expects_relation(before_prefix);
    if !expects_relation && needle.contains('.') {
        return candidates_for_qualifier(needle, schema_items, &relations).unwrap_or_default();
    }
    let keywords = || {
        KEYWORDS
            .iter()
            .map(|item| (*item).to_owned())
            .chain(SNIPPETS.iter().map(|(name, _)| (*name).to_owned()))
            .collect::<Vec<_>>()
    };
    let all_functions = || {
        function_items(functions)
            .into_iter()
            .chain(FUNCTIONS.iter().map(|(name, _)| (*name).to_owned()))
            .collect::<Vec<_>>()
    };
    // Groups in priority order: the statement's own columns first, then functions, then syntax.
    let groups: Vec<Vec<String>> = if expects_relation {
        vec![match needle.rsplit_once('.') {
            Some((schema, _)) => relation_items
                .iter()
                .filter(|item| {
                    item.rsplit_once('.')
                        .is_some_and(|(qualifier, _)| qualifier.eq_ignore_ascii_case(schema))
                })
                .cloned()
                .collect(),
            None => relation_items.to_vec(),
        }]
    } else if relations.is_empty() {
        // A global list of every database column is misleading. Until a relation is present in
        // the statement, offer syntax and functions only.
        vec![keywords(), all_functions()]
    } else {
        vec![
            columns_for_relations(schema_items, &relations),
            all_functions(),
            keywords(),
        ]
    };

    if needle.is_empty() {
        // Forced with nothing typed: the most relevant group only, not every function.
        return groups
            .into_iter()
            .next()
            .unwrap_or_default()
            .into_iter()
            .take(LIMIT)
            .collect();
    }

    let mut matcher = Matcher::new(Config::DEFAULT);
    let pattern = Pattern::new(
        needle,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    let lowered = needle.to_lowercase();
    // Prefix matches first, then group priority; within a group, prefix matches keep the list's
    // own order (common keywords first) and fuzzy matches go by score.
    let mut ranked = Vec::new();
    for (group, items) in groups.into_iter().enumerate() {
        // Columns and tables match fuzzily; functions and syntax only at a word start, so
        // "na" offers name, not cardinality().
        let strict = group > 0 || (relations.is_empty() && !expects_relation);
        for (item, score) in pattern.match_list(items.iter(), &mut matcher) {
            let lower = item.to_lowercase();
            let prefix = lower.starts_with(&lowered);
            // Words inside a name (`total` in pg_total_relation_size) only when asked for.
            if strict
                && !prefix
                && (!forced
                    || !lower
                        .split(['_', ' ', '('])
                        .any(|word| word.starts_with(&lowered)))
            {
                continue;
            }
            let order = items.iter().position(|other| other == item).unwrap_or(0);
            let rank = if prefix {
                order as u32
            } else {
                u32::MAX - score
            };
            ranked.push((!prefix, group, rank, item.clone()));
        }
    }
    ranked.sort();
    let mut items: Vec<String> = Vec::new();
    for (_, _, _, item) in ranked {
        if !items.contains(&item) {
            items.push(item);
        }
        if items.len() == LIMIT {
            break;
        }
    }
    items
}

const LIMIT: usize = 10;

fn follows_as(source: &str) -> bool {
    let Ok(tokens) = Tokenizer::new(&PostgreSqlDialect {}, source).tokenize() else {
        return false;
    };
    matches!(
        tokens.iter().rev().find(|token| !matches!(token, Token::Whitespace(_))),
        Some(Token::Word(word)) if word.keyword == Keyword::AS
    )
}

fn expects_relation(source: &str) -> bool {
    let Ok(tokens) = Tokenizer::new(&PostgreSqlDialect {}, source).tokenize() else {
        return false;
    };
    // Track the clause at each nesting level so commas in SELECT lists or ON
    // expressions do not behave like commas in FROM lists. Ignore SQL comments.
    let mut clauses = vec![false];
    let mut expected = false;
    for token in tokens {
        match token {
            Token::Whitespace(_) => continue,
            Token::SemiColon => {
                clauses = vec![false];
                expected = false;
            }
            Token::LParen => {
                clauses.push(false);
                expected = false;
            }
            Token::RParen => {
                if clauses.len() > 1 {
                    clauses.pop();
                }
                expected = false;
            }
            Token::Comma => expected = *clauses.last().unwrap(),
            Token::Word(word) if word.quote_style.is_none() => {
                let keyword = word.value.to_ascii_uppercase();
                expected = matches!(
                    keyword.as_str(),
                    "FROM" | "JOIN" | "UPDATE" | "INTO" | "TABLE"
                );
                if expected {
                    *clauses.last_mut().unwrap() = true;
                } else if matches!(
                    keyword.as_str(),
                    "SELECT"
                        | "WHERE"
                        | "ON"
                        | "USING"
                        | "SET"
                        | "VALUES"
                        | "RETURNING"
                        | "GROUP"
                        | "ORDER"
                        | "HAVING"
                        | "LIMIT"
                        | "OFFSET"
                ) {
                    *clauses.last_mut().unwrap() = false;
                }
            }
            _ => expected = false,
        }
    }
    expected
}

fn candidates_for_qualifier(
    needle: &str,
    schema_items: &[String],
    relations: &[RelationReference],
) -> Option<Vec<String>> {
    let (qualifier, partial) = needle.rsplit_once('.')?;
    let relation = relations.iter().find(|relation| {
        relation
            .alias
            .as_deref()
            .is_some_and(|alias| alias.eq_ignore_ascii_case(qualifier))
            || relation.table.eq_ignore_ascii_case(qualifier)
            || relation.qualified_name().eq_ignore_ascii_case(qualifier)
    })?;
    let columns = columns_for_relation(schema_items, relation);

    if partial.is_empty() {
        return Some(
            columns
                .into_iter()
                .take(8)
                .map(|column| format!("{qualifier}.{}", postgres_identifier(&column)))
                .collect(),
        );
    }

    let mut matcher = Matcher::new(Config::DEFAULT);
    Some(
        Pattern::new(
            partial,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        )
        .match_list(columns, &mut matcher)
        .into_iter()
        .take(8)
        .map(|(column, _)| format!("{qualifier}.{}", postgres_identifier(&column)))
        .collect(),
    )
}

fn postgres_identifier(identifier: &str) -> String {
    let safe = identifier
        .chars()
        .next()
        .is_some_and(|character| character.is_ascii_lowercase() || character == '_')
        && identifier.chars().all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
        });
    if safe {
        identifier.into()
    } else {
        format!("\"{}\"", identifier.replace('"', "\"\""))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RelationReference {
    schema: Option<String>,
    table: String,
    alias: Option<String>,
}

impl RelationReference {
    fn qualified_name(&self) -> String {
        self.schema.as_ref().map_or_else(
            || self.table.clone(),
            |schema| format!("{schema}.{}", self.table),
        )
    }

    fn completion_qualifier(&self) -> &str {
        self.alias.as_deref().unwrap_or(&self.table)
    }
}

fn referenced_relations(source: &str) -> Vec<RelationReference> {
    let dialect = PostgreSqlDialect {};
    let Ok(tokens) = Tokenizer::new(&dialect, source).tokenize() else {
        return Vec::new();
    };
    let tokens = tokens
        .into_iter()
        .filter(|token| !matches!(token, Token::Whitespace(_)))
        .collect::<Vec<_>>();
    let mut relations = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        let introduces_relation = matches!(&tokens[index], Token::Word(word)
            if matches!(word.value.to_ascii_uppercase().as_str(), "FROM" | "JOIN" | "UPDATE" | "INTO"));
        if !introduces_relation {
            index += 1;
            continue;
        }
        let Some(Token::Word(first_part)) = tokens.get(index + 1) else {
            index += 1;
            continue;
        };
        let mut schema = None;
        let mut table = first_part.value.clone();
        let mut next = index + 2;
        if tokens
            .get(next)
            .is_some_and(|token| token.to_string() == ".")
            && let Some(Token::Word(table_part)) = tokens.get(next + 1)
        {
            schema = Some(table);
            table = table_part.value.clone();
            next += 2;
        }
        if matches!(tokens.get(next), Some(Token::Word(word)) if word.value.eq_ignore_ascii_case("AS"))
        {
            next += 1;
        }
        let alias = if let Some(Token::Word(alias)) = tokens.get(next)
            && alias.keyword == Keyword::NoKeyword
        {
            Some(alias.value.clone())
        } else {
            None
        };
        let relation = RelationReference {
            schema,
            table,
            alias,
        };
        if !relations.contains(&relation) {
            relations.push(relation);
        }
        index = next;
    }
    relations
}

fn columns_for_relations(schema_items: &[String], relations: &[RelationReference]) -> Vec<String> {
    let qualify = relations.len() > 1;
    let mut columns = relations
        .iter()
        .flat_map(|relation| {
            columns_for_relation(schema_items, relation)
                .into_iter()
                .map(move |column| {
                    let column = postgres_identifier(&column);
                    if qualify {
                        format!("{}.{}", relation.completion_qualifier(), column)
                    } else {
                        column
                    }
                })
        })
        .collect::<Vec<_>>();
    columns.sort_unstable();
    columns.dedup();
    columns
}

fn columns_for_relation(schema_items: &[String], relation: &RelationReference) -> Vec<String> {
    let table_prefix = format!("{}.", relation.table);
    let qualified_prefix = relation
        .schema
        .as_ref()
        .map(|schema| format!("{schema}.{}.", relation.table));
    let mut columns = schema_items
        .iter()
        .filter_map(|item| {
            if let Some(prefix) = qualified_prefix.as_deref()
                && let Some(column) = strip_prefix_ignore_ascii_case(item, prefix)
                && !column.contains('.')
            {
                return Some(column.to_owned());
            }
            strip_prefix_ignore_ascii_case(item, &table_prefix)
                .filter(|column| !column.contains('.'))
                .map(str::to_owned)
        })
        .collect::<Vec<_>>();
    columns.sort_unstable();
    columns.dedup();
    columns
}

fn strip_prefix_ignore_ascii_case<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    value
        .get(..prefix.len())
        .is_some_and(|candidate| candidate.eq_ignore_ascii_case(prefix))
        .then(|| &value[prefix.len()..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_suggestions_while_naming_and_no_mid_name_matches_unasked() {
        let tables = vec!["agent_runs".to_owned()];
        let sql = "select count(*) as total";
        assert!(candidates(sql, sql.len(), &[], &tables, &[], false).is_empty());
        let sql = "select count(*) as total from agent_runs";
        let cursor = "select count(*) as total".len();
        assert!(candidates(sql, cursor, &[], &tables, &[], false).is_empty());
        let sql = "select total";
        let typed = candidates(sql, sql.len(), &[], &[], &[], false);
        assert!(
            !typed.iter().any(|item| item.starts_with("pg_total")),
            "{typed:?}"
        );
        let asked = candidates(sql, sql.len(), &[], &[], &[], true);
        assert!(
            asked.iter().any(|item| item.starts_with("pg_total")),
            "{asked:?}"
        );
    }

    #[test]
    fn qualified_relation_positions_never_offer_columns() {
        let columns = vec![
            "users.name".into(),
            "users.email".into(),
            "public.users.id".into(),
        ];
        let tables = vec![
            "users".into(),
            "public.users".into(),
            "public.orders".into(),
            "private.users".into(),
        ];
        for sql in [
            "SELECT * FROM users.",
            "SELECT * FROM orders JOIN users.",
            "UPDATE users.",
            "INSERT INTO users.",
            "DELETE FROM users.",
            "SELECT * FROM /* choose */ users.",
            "SELECT * FROM orders, users.",
        ] {
            assert!(
                candidates(sql, sql.len(), &columns, &tables, &[], true).is_empty(),
                "{sql}"
            );
        }
        for sql in ["SELECT * FROM public.", "SELECT * FROM -- table\npublic."] {
            let items = candidates(sql, sql.len(), &columns, &tables, &[], true);
            assert_eq!(items.len(), 2);
            assert!(items.contains(&"public.users".into()));
            assert!(items.contains(&"public.orders".into()));
        }
        let sql = "SELECT users. FROM public.users";
        assert!(
            candidates(sql, "SELECT users.".len(), &columns, &tables, &[], true)
                .iter()
                .any(|item| item == "users.id")
        );
    }

    #[test]
    fn completion_ignores_comments_and_literals_and_resumes_after_newline() {
        let columns = vec!["users.id".into(), "users.email".into()];
        let tables = vec!["users".into()];
        for sql in [
            "SELECT * FROM users -- users.",
            "SELECT * FROM users /* users.",
            "SELECT * FROM users WHERE email = 'users.",
            "SELECT $$users.",
        ] {
            assert!(
                candidates(sql, sql.len(), &columns, &tables, &[], true).is_empty(),
                "{sql}"
            );
        }
        let sql = "SELECT 1; -- comment\nSELECT * FROM users u WHERE u.";
        assert_eq!(
            candidates(sql, sql.len(), &columns, &tables, &[], true),
            vec!["u.email", "u.id"]
        );
        let sql = "SELECT * FROM users WHERE missing.";
        assert!(candidates(sql, sql.len(), &columns, &tables, &[], true).is_empty());
    }

    #[test]
    fn ranks_fuzzy_sql_keywords() {
        let items = candidates("SEL", 3, &[], &[], &[], false);
        assert_eq!(items.first().map(String::as_str), Some("SELECT"));
    }

    #[test]
    fn relation_context_excludes_columns() {
        let all = vec!["userId".into(), "users".into()];
        let relations = vec!["users".into()];
        let items = candidates("SELECT * FROM use", 17, &all, &relations, &[], false);
        assert_eq!(items.first().map(String::as_str), Some("users"));
        assert!(!items.iter().any(|item| item == "userId"));
    }

    #[test]
    fn resolves_aliases_to_only_their_table_columns() {
        let all = vec![
            "user_roles.userId".into(),
            "user_roles.roleId".into(),
            "users.id".into(),
            "refresh_tokens.userId".into(),
        ];
        let sql = "SELECT * FROM user_roles ur JOIN users u ON ur.user";
        let items = candidates(sql, sql.len(), &all, &[], &[], false);
        assert_eq!(items, vec!["ur.\"userId\""]);
    }

    #[test]
    fn resolves_each_join_alias_independently() {
        let all = vec![
            "user_roles.userId".into(),
            "users.id".into(),
            "users.email".into(),
        ];
        let sql = "SELECT * FROM user_roles ur JOIN users u ON u.";
        let items = candidates(sql, sql.len(), &all, &[], &[], false);
        assert_eq!(items, vec!["u.email", "u.id"]);
    }

    #[test]
    fn select_columns_come_only_from_the_table_named_after_the_cursor() {
        let all = vec![
            "tool_calls.id".into(),
            "tool_calls.arguments".into(),
            "tool_calls.result".into(),
            "messages.content".into(),
            "agents.display_name".into(),
        ];
        let sql = "SELECT id, display_name, con FROM tool_calls";
        let cursor = sql.find("con").unwrap() + 3;

        let items = candidates(sql, cursor, &all, &[], &[], false);

        // Functions such as concat() may match; columns of other tables never do.
        assert!(!items.iter().any(|item| item == "content"));
    }

    #[test]
    fn forced_completion_lists_columns_for_a_later_from_clause() {
        let all = vec![
            "tool_calls.id".into(),
            "tool_calls.arguments".into(),
            "messages.content".into(),
        ];
        let sql = "SELECT  FROM tool_calls";
        let cursor = "SELECT ".len();

        let items = candidates(sql, cursor, &all, &[], &[], true);

        assert_eq!(items, vec!["arguments", "id"]);
    }

    #[test]
    fn forced_from_completion_lists_relations_not_global_columns() {
        let all = vec!["messages.content".into()];
        let relations = vec!["messages".into(), "tool_calls".into()];
        let sql = "SELECT * FROM ";

        let items = candidates(sql, sql.len(), &all, &relations, &[], true);

        assert_eq!(items, relations);
    }

    #[test]
    fn quotes_identifiers_that_postgres_would_case_fold() {
        assert_eq!(postgres_identifier("created_at"), "created_at");
        assert_eq!(postgres_identifier("createdAt"), "\"createdAt\"");
        assert_eq!(postgres_identifier("order-item"), "\"order-item\"");
    }

    #[test]
    fn functions_and_snippets_complete_and_columns_rank_first() {
        let columns = vec!["users.created_at".into(), "users.country".into()];
        let tables = vec!["users".into()];
        let mine = vec!["touch_row(target integer)".into(), "refresh_stats()".into()];
        let sql = "SELECT now";
        assert_eq!(
            candidates(sql, sql.len(), &columns, &tables, &mine, false)[0],
            "now()"
        );
        let sql = "SELECT co FROM users";
        let items = candidates(sql, "SELECT co".len(), &columns, &tables, &mine, false);
        assert_eq!(items[0], "country");
        assert!(items.iter().any(|item| item == "coalesce()"));
        let sql = "SELECT * FROM users WHERE na";
        assert!(
            !candidates(sql, sql.len(), &columns, &tables, &mine, false)
                .iter()
                .any(|item| item == "cardinality()")
        );
        let sql = "SELECT touch";
        assert_eq!(
            candidates(sql, sql.len(), &columns, &tables, &mine, false)[0],
            "touch_row()"
        );
        let sql = "trig";
        assert_eq!(
            candidates(sql, sql.len(), &columns, &tables, &mine, false)[0],
            "trigger function (snippet)"
        );
        let sql = "SELECT * FROM users WHE";
        assert_eq!(
            candidates(sql, sql.len(), &columns, &tables, &mine, false)[0],
            "WHERE"
        );

        assert_eq!(insertion("now()", &mine), ("now()".into(), 5));
        assert_eq!(
            insertion("date_trunc()", &mine),
            ("date_trunc()".into(), 11)
        );
        assert_eq!(insertion("touch_row()", &mine), ("touch_row()".into(), 10));
        assert_eq!(
            insertion("refresh_stats()", &mine),
            ("refresh_stats()".into(), 15)
        );
        assert!(
            insertion("upsert (snippet)", &mine)
                .0
                .contains("ON CONFLICT")
        );
        assert_eq!(
            detail("touch_row()", &mine).as_deref(),
            Some("your function · touch_row(target integer)")
        );
        assert!(detail("country", &mine).is_none());
    }
}

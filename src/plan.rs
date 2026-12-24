//! Turns PostgreSQL's `EXPLAIN (FORMAT JSON)` output into a readable report: each plan step in
//! plain language with its share of the cost, followed by findings such as filters that no index
//! serves, large sorts, and row estimates that are far off — each with a suggested fix.

use serde_json::Value;
use sqlparser::{
    dialect::PostgreSqlDialect,
    tokenizer::{Token, Tokenizer},
};

/// Row count under which reading a whole table is cheap.
const SMALL_ROWS: f64 = 10_000.0;

/// Planner cost above which a table counts as large enough for an index to matter now.
const LARGE_COST: f64 = 1_000.0;

/// One step of the plan tree.
#[derive(Debug, Clone)]
pub struct Step {
    pub depth: usize,
    pub kind: String,
    /// `on schema.table` or `using index`, when the step reads something.
    pub target: String,
    pub rows: f64,
    pub cost: f64,
    /// This step's cost as a percentage of the whole plan.
    pub share: f64,
    /// Actual (rows, milliseconds) under EXPLAIN ANALYZE.
    pub actual: Option<(f64, f64)>,
    /// Conditions such as `Filter: (email = 'x')`.
    pub details: Vec<String>,
}

/// A readable EXPLAIN: totals, the plan tree, and findings. Findings start with `⚠` (warning)
/// or `ℹ` (note); a line starting with `   fix: ` carries the SQL for the finding before it.
#[derive(Debug, Clone)]
pub struct PlanReport {
    pub cost: f64,
    pub rows: f64,
    pub execution_ms: Option<f64>,
    pub planning_ms: Option<f64>,
    pub steps: Vec<Step>,
    pub findings: Vec<String>,
}

impl PlanReport {
    pub fn analyzed(&self) -> bool {
        self.execution_ms.is_some()
    }

    pub fn warnings(&self) -> usize {
        self.findings
            .iter()
            .filter(|line| line.starts_with('⚠'))
            .count()
    }

    pub fn notes(&self) -> usize {
        self.findings
            .iter()
            .filter(|line| line.starts_with('ℹ'))
            .count()
    }

    /// The SQL of every suggested fix, in order, without duplicates.
    pub fn fixes(&self) -> Vec<String> {
        let mut fixes = Vec::new();
        for line in &self.findings {
            if let Some(sql) = line.strip_prefix("   fix: ")
                && !fixes.iter().any(|fix| fix == sql)
            {
                fixes.push(sql.to_owned());
            }
        }
        fixes
    }

    /// The report as plain text lines, for the result grid and copying.
    pub fn text(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "Query plan · estimated cost {} · ~{} rows{}",
            cost(self.cost),
            self.rows,
            self.execution_ms
                .map_or_else(String::new, |ms| format!(" · ran in {ms:.2} ms")),
        )];
        lines.push(
            "Cost is the planner's relative effort (not milliseconds); bigger shares matter most."
                .into(),
        );
        lines.push(String::new());
        for step in &self.steps {
            let indent = "   ".repeat(step.depth);
            let mut line = format!(
                "{indent}{}{}{} — {} · ~{} rows · cost {} ({:.0}%)",
                if step.depth == 0 { "▸ " } else { "└ " },
                step.kind,
                step.target,
                meaning(&step.kind),
                step.rows,
                cost(step.cost),
                step.share
            );
            if let Some((rows, ms)) = step.actual {
                line.push_str(&format!(" · actual {rows} rows in {ms:.2} ms"));
            }
            lines.push(line);
            lines.extend(
                step.details
                    .iter()
                    .map(|detail| format!("{indent}   {detail}")),
            );
        }
        lines.push(String::new());
        if self.findings.is_empty() {
            lines.push("✓ No problems found in this plan.".into());
        } else {
            lines.push("Findings".into());
            lines.extend(self.findings.iter().cloned());
        }
        if !self.analyzed() {
            lines.push(String::new());
            lines.push(ANALYZE_HINT.into());
        }
        lines
    }
}

pub const ANALYZE_HINT: &str = "Space X runs EXPLAIN ANALYZE (read-only statements) to compare estimates with real rows and time.";

/// The report, or None when `json` is not an EXPLAIN (FORMAT JSON) document.
/// `indexed` lists `schema.table.column` for every index's leading column, so the report never
/// suggests an index that already exists.
fn max_cost(node: &Value) -> f64 {
    let children = node
        .get("Plans")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(max_cost);
    children.fold(number(node, "Total Cost"), f64::max)
}

pub fn report(json: &str, indexed: &[String]) -> Option<PlanReport> {
    let document: Value = serde_json::from_str(json).ok()?;
    let root = document.get(0)?;
    let plan = root.get("Plan")?;
    // A LIMIT reads only part of its input, so a step below it can cost more than the plan's
    // total; shares are of the costliest step so none passes 100%.
    let total = max_cost(plan).max(f64::EPSILON);
    let analyzed = plan.get("Actual Total Time").is_some();
    let mut report = PlanReport {
        cost: number(plan, "Total Cost"),
        rows: number(plan, "Plan Rows"),
        execution_ms: root.get("Execution Time").and_then(Value::as_f64),
        planning_ms: root.get("Planning Time").and_then(Value::as_f64),
        steps: Vec::new(),
        findings: Vec::new(),
    };
    walk(plan, 0, total, analyzed, None, indexed, &mut report);
    Some(report)
}

fn walk(
    node: &Value,
    depth: usize,
    total: f64,
    analyzed: bool,
    join_condition: Option<&str>,
    indexed: &[String],
    report: &mut PlanReport,
) {
    let kind = text(node, "Node Type");
    let relation = relation(node);
    let own_cost = number(node, "Total Cost");
    let target = relation
        .as_deref()
        .map(|name| format!(" on {name}"))
        .or_else(|| {
            node.get("Index Name")
                .and_then(Value::as_str)
                .map(|index| format!(" using {index}"))
        })
        .unwrap_or_default();
    let mut details = Vec::new();
    for detail in [
        "Index Cond",
        "Filter",
        "Hash Cond",
        "Join Filter",
        "Merge Cond",
    ] {
        if let Some(condition) = node.get(detail).and_then(Value::as_str) {
            details.push(format!("{detail}: {condition}"));
        }
    }
    if let Some(keys) = node.get("Sort Key").and_then(Value::as_array) {
        let keys = keys.iter().filter_map(Value::as_str).collect::<Vec<_>>();
        details.push(format!("Sort Key: {}", keys.join(", ")));
    }
    let actual = analyzed.then(|| {
        let loops = number(node, "Actual Loops").max(1.0);
        (
            number(node, "Actual Rows") * loops,
            number(node, "Actual Total Time") * loops,
        )
    });
    report.steps.push(Step {
        depth,
        kind: kind.clone(),
        target,
        rows: number(node, "Plan Rows"),
        cost: own_cost,
        share: own_cost / total * 100.0,
        actual,
        details,
    });

    report.findings.extend(node_findings(
        node,
        &kind,
        relation.as_deref(),
        analyzed,
        join_condition,
        indexed,
    ));
    // Children of a join see its condition; Hash/Materialize/Memoize pass theirs through.
    let condition = ["Hash Cond", "Merge Cond", "Join Filter"]
        .iter()
        .find_map(|key| node.get(*key).and_then(Value::as_str))
        .or(
            if matches!(kind.as_str(), "Hash" | "Materialize" | "Memoize") {
                join_condition
            } else {
                None
            },
        );
    for child in node
        .get("Plans")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        walk(
            child,
            depth + 1,
            total,
            analyzed,
            condition,
            indexed,
            report,
        );
    }
}

fn node_findings(
    node: &Value,
    kind: &str,
    relation: Option<&str>,
    analyzed: bool,
    join_condition: Option<&str>,
    indexed: &[String],
) -> Vec<String> {
    let has_index = |table: &str, column: &str| {
        let key = format!("{table}.{column}");
        indexed
            .iter()
            .any(|entry| *entry == key || entry.ends_with(&format!(".{key}")))
    };
    let mut findings = Vec::new();
    let large = number(node, "Total Cost") >= LARGE_COST;
    let size_note = if large {
        ""
    } else {
        " The table is small today, so this matters once it grows."
    };
    match (kind, relation) {
        ("Seq Scan", Some(table)) => match node.get("Filter").and_then(Value::as_str) {
            Some(filter) => {
                let columns = filter_columns(filter);
                let shown = if columns.is_empty() {
                    filter.to_owned()
                } else {
                    columns.join(", ")
                };
                if !columns.is_empty() && columns.iter().all(|column| has_index(table, column)) {
                    findings.push(format!(
                        "ℹ {table} is read row by row to filter on {shown}: an index exists, but PostgreSQL expects the filter to match too many rows for it to help."
                    ));
                    return findings;
                }
                findings.push(format!(
                    "{} {table} is read row by row to filter on {shown}: no index served this filter.{size_note}",
                    if large { "⚠" } else { "ℹ" }
                ));
                if !columns.is_empty() {
                    findings.push(format!(
                        "   fix: CREATE INDEX CONCURRENTLY ON {table} ({});",
                        columns.join(", ")
                    ));
                }
            }
            None => {
                let rows = number(node, "Plan Rows");
                let alias = node
                    .get("Alias")
                    .and_then(Value::as_str)
                    .or_else(|| node.get("Relation Name").and_then(Value::as_str))
                    .unwrap_or_default();
                let join_columns = join_condition
                    .map(|condition| qualified_columns(condition, alias))
                    .unwrap_or_default();
                if rows < SMALL_ROWS {
                    findings.push(format!(
                        "ℹ {table} is small (~{rows} rows), so reading it sequentially is the fastest plan."
                    ));
                } else if !join_columns.is_empty()
                    && join_columns.iter().all(|column| has_index(table, column))
                {
                    findings.push(format!(
                        "ℹ Reads all ~{rows} rows of {table} to join on {}: it is indexed, but for this many matches one pass over the table is cheaper.",
                        join_columns.join(", ")
                    ));
                } else if !join_columns.is_empty() {
                    findings.push(format!(
                        "ℹ Reads all ~{rows} rows of {table} to join on {}. If the other side matches only a few rows, an index on the join column lets PostgreSQL look them up instead.",
                        join_columns.join(", ")
                    ));
                    findings.push(format!(
                        "   fix: CREATE INDEX CONCURRENTLY ON {table} ({});",
                        join_columns.join(", ")
                    ));
                } else {
                    findings.push(format!(
                        "⚠ Reads all of {table} (~{rows} rows). Add a WHERE clause or LIMIT if you don't need every row."
                    ));
                }
            }
        },
        ("Sort", _) => {
            let spilled = node
                .get("Sort Space Type")
                .and_then(Value::as_str)
                .is_some_and(|space| space == "Disk");
            if spilled {
                findings.push(
                    "⚠ The sort spilled to disk. Raise work_mem for this session or sort fewer rows."
                        .into(),
                );
            } else if number(node, "Plan Rows") >= 10_000.0 {
                let keys = node
                    .get("Sort Key")
                    .and_then(Value::as_array)
                    .map(|keys| {
                        keys.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default();
                findings.push(format!(
                    "ℹ Sorts ~{} rows by {keys}. An index on those columns can return rows already in order.",
                    number(node, "Plan Rows")
                ));
            }
        }
        ("Nested Loop", _) if number(node, "Plan Rows") >= 10_000.0 => findings.push(
            "⚠ A nested loop over many rows: make sure the inner side's join column is indexed."
                .into(),
        ),
        _ => {}
    }
    if analyzed {
        let estimated = number(node, "Plan Rows").max(1.0);
        let actual = number(node, "Actual Rows").max(1.0);
        let ratio = (actual / estimated).max(estimated / actual);
        // Tiny tables are guessed at ~140 rows before ANALYZE; that never matters.
        if ratio >= 10.0 && estimated.max(actual) >= 1_000.0 {
            findings.push(format!(
                "⚠ {kind}{} estimated {estimated} rows but produced {actual}: statistics look stale.",
                relation.map(|table| format!(" on {table}")).unwrap_or_default()
            ));
            if let Some(table) = relation {
                findings.push(format!("   fix: ANALYZE {table};"));
            }
        }
        if let Some(removed) = node.get("Rows Removed by Filter").and_then(Value::as_f64)
            && removed >= 10_000.0
            && kind != "Seq Scan"
        {
            findings.push(format!(
                "ℹ {kind} discarded {removed} rows after reading them; a more selective index would skip them."
            ));
        }
    }
    findings
}

/// The plain-language meaning of a plan node type.
pub fn meaning(kind: &str) -> &'static str {
    match kind {
        "Seq Scan" => "reads every row of the table",
        "Index Scan" => "finds rows through an index, then reads them",
        "Index Only Scan" => "answers from the index alone (fastest)",
        "Bitmap Index Scan" => "collects matching row locations from an index",
        "Bitmap Heap Scan" => "reads the rows the index scan located",
        "Nested Loop" => "for each row on one side, looks up matches on the other",
        "Hash Join" => "builds a hash table from one side, probes it with the other",
        "Merge Join" => "joins two inputs that are already sorted",
        "Hash" => "builds the hash table for a hash join",
        "Sort" => "sorts the rows",
        "Incremental Sort" => "finishes sorting rows that arrive partly sorted",
        "Aggregate" => "computes aggregates (count, sum, …)",
        "HashAggregate" => "groups rows with a hash table",
        "GroupAggregate" => "groups rows that arrive sorted",
        "Limit" => "stops after the requested number of rows",
        "Unique" => "removes duplicate rows",
        "Materialize" => "keeps rows in memory to reread them",
        "Memoize" => "caches lookups for repeated keys",
        "Gather" | "Gather Merge" => "combines rows from parallel workers",
        "Append" => "concatenates several inputs (e.g. partitions or UNION ALL)",
        "Subquery Scan" => "reads the output of a subquery",
        "CTE Scan" => "reads the output of a WITH query",
        "Function Scan" => "reads rows returned by a function",
        "Values Scan" => "reads a VALUES list",
        "Result" => "computes values without reading a table",
        "ModifyTable" => "writes the rows (INSERT, UPDATE, or DELETE)",
        "WindowAgg" => "computes window functions",
        "SetOp" => "computes INTERSECT or EXCEPT",
        "LockRows" => "locks the rows (FOR UPDATE / FOR SHARE)",
        _ => "plan step",
    }
}

/// `schema.table alias`, when the node reads a relation.
fn relation(node: &Value) -> Option<String> {
    let name = node.get("Relation Name")?.as_str()?;
    Some(match node.get("Schema").and_then(Value::as_str) {
        Some(schema) => format!("{schema}.{name}"),
        None => name.to_owned(),
    })
}

const OPERATOR_WORDS: &[&str] = &[
    "AND", "OR", "NOT", "IS", "NULL", "TRUE", "FALSE", "IN", "LIKE", "ILIKE", "SIMILAR", "TO",
    "BETWEEN", "ANY", "ALL", "SOME", "CASE", "WHEN", "THEN", "ELSE", "END", "ARRAY", "DISTINCT",
    "FROM", "AS", "ESCAPE", "INTERVAL", "COLLATE", "AT", "TIME", "ZONE", "SUBPLAN", "HASHED",
];

/// Column names a filter compares, e.g. `((email)::text = 'a'::text)` → `email`.
/// Skips type names after `::`, function names, qualifiers, and keywords.
fn filter_columns(filter: &str) -> Vec<String> {
    let Ok(tokens) = Tokenizer::new(&PostgreSqlDialect {}, filter).tokenize() else {
        return Vec::new();
    };
    let tokens = tokens
        .into_iter()
        .filter(|token| !matches!(token, Token::Whitespace(_)))
        .collect::<Vec<_>>();
    let mut columns: Vec<(String, bool)> = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        let Token::Word(word) = token else { continue };
        let equality = tokens.get(index + 1) == Some(&Token::Eq)
            || (index > 0 && tokens[index - 1] == Token::Eq);
        let after_cast = index > 0 && tokens[index - 1] == Token::DoubleColon;
        let next = tokens.get(index + 1);
        let is_function = next == Some(&Token::LParen);
        let is_qualifier = next == Some(&Token::Period);
        // Only operator words are skipped: `name`, `status`, and `type` are keywords to the
        // parser but common column names.
        let keyword = word.quote_style.is_none()
            && OPERATOR_WORDS.contains(&word.value.to_ascii_uppercase().as_str());
        if after_cast || is_function || is_qualifier || keyword {
            continue;
        }
        let name = if word.quote_style.is_some() {
            format!("\"{}\"", word.value)
        } else {
            word.value.clone()
        };
        if !columns.iter().any(|(known, _)| *known == name) {
            columns.push((name, equality));
        }
    }
    // Equality columns lead an index; one compared by range (`>`, `<`, LIKE) can only end it.
    columns.sort_by_key(|(_, equality)| !equality);
    columns.into_iter().map(|(name, _)| name).collect()
}

/// Columns of `alias` in a join condition, e.g. `(o.user_id = u.id)` with `o` → `user_id`.
fn qualified_columns(condition: &str, alias: &str) -> Vec<String> {
    let Ok(tokens) = Tokenizer::new(&PostgreSqlDialect {}, condition).tokenize() else {
        return Vec::new();
    };
    let mut columns = Vec::new();
    for window in tokens.windows(3) {
        if let [Token::Word(qualifier), Token::Period, Token::Word(column)] = window
            && qualifier.value == alias
            && !columns.contains(&column.value)
        {
            columns.push(column.value.clone());
        }
    }
    columns
}

fn number(node: &Value, key: &str) -> f64 {
    node.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

fn text(node: &Value, key: &str) -> String {
    node.get(key)
        .and_then(Value::as_str)
        .unwrap_or("?")
        .to_owned()
}

pub fn cost(value: f64) -> String {
    format!("{value:.2}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_step_passes_a_hundred_percent_under_a_limit() {
        let json = r#"[{"Plan": {"Node Type": "Limit", "Total Cost": 1645.0, "Plan Rows": 50,
            "Plans": [{"Node Type": "Sort", "Total Cost": 1655.0, "Plan Rows": 4180}]}}]"#;
        let report = report(json, &[]).unwrap();
        assert!(
            report.steps.iter().all(|step| step.share <= 100.0),
            "{:?}",
            report.steps.iter().map(|s| s.share).collect::<Vec<_>>()
        );
    }

    #[test]
    fn filter_columns_skip_casts_functions_qualifiers_and_literals() {
        assert_eq!(filter_columns("((email)::text = 'a@b.c'::text)"), ["email"]);
        assert_eq!(
            filter_columns("((u.status = 'active'::text) AND (lower(name) ~~ 'a%'::text))"),
            ["status", "name"]
        );
        assert_eq!(filter_columns("(\"userId\" = 3)"), ["\"userId\""]);
        assert_eq!(filter_columns("(created_at > now())"), ["created_at"]);
        assert_eq!(
            filter_columns("((latency_ms > 30000) AND (state = 'failed'::text))"),
            ["state", "latency_ms"]
        );
        assert_eq!(
            filter_columns("((type IS NOT NULL) AND (date = '2026-01-01'::date))"),
            ["date", "type"]
        );
    }

    #[test]
    fn a_filtered_sequential_scan_suggests_an_index() {
        let json = r#"[{"Plan": {"Node Type": "Seq Scan", "Relation Name": "users",
            "Schema": "public", "Alias": "u", "Startup Cost": 0.0, "Total Cost": 2041.0,
            "Plan Rows": 1, "Plan Width": 40, "Filter": "(email = 'x'::text)"}}]"#;
        let lines = report(json, &[]).unwrap().text();
        assert!(lines[0].starts_with("Query plan · estimated cost 2041.00"));
        assert!(
            lines
                .iter()
                .any(|line| line.contains("reads every row of the table"))
        );
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("⚠ public.users is read row by row"))
        );
        assert!(
            lines
                .iter()
                .any(|line| line == "   fix: CREATE INDEX CONCURRENTLY ON public.users (email);")
        );
    }

    #[test]
    fn existing_indexes_are_never_suggested_again() {
        let json = r#"[{"Plan": {"Node Type": "Hash Join", "Total Cost": 4872.0, "Plan Rows": 1,
            "Hash Cond": "(m.id = t.message_id)", "Plans": [
              {"Node Type": "Seq Scan", "Relation Name": "messages", "Schema": "public",
               "Alias": "m", "Total Cost": 1189.0, "Plan Rows": 60000},
              {"Node Type": "Hash", "Total Cost": 3970.0, "Plan Rows": 1, "Plans": [
                {"Node Type": "Seq Scan", "Relation Name": "tool_calls", "Schema": "public",
                 "Alias": "t", "Total Cost": 3970.0, "Plan Rows": 1,
                 "Filter": "(t.status = 'error'::text)"}]}]}}]"#;
        let indexed = [
            "public.messages.id".to_owned(),
            "public.tool_calls.status".to_owned(),
        ];
        let lines = report(json, &indexed).unwrap().text();
        assert!(
            !lines.iter().any(|line| line.contains("fix:")),
            "{lines:#?}"
        );
        assert!(lines.iter().any(|line| line.contains("it is indexed, but")));
        assert!(
            lines
                .iter()
                .any(|line| line.contains("an index exists, but"))
        );
    }

    #[test]
    fn a_large_table_scanned_for_a_join_suggests_indexing_the_join_column() {
        let json = r#"[{"Plan": {"Node Type": "Hash Join", "Total Cost": 4872.0, "Plan Rows": 1,
            "Hash Cond": "(o.user_id = u.id)", "Plans": [
              {"Node Type": "Seq Scan", "Relation Name": "orders", "Schema": "public",
               "Alias": "o", "Total Cost": 771.0, "Plan Rows": 50000},
              {"Node Type": "Hash", "Total Cost": 3970.0, "Plan Rows": 1, "Plans": [
                {"Node Type": "Seq Scan", "Relation Name": "users", "Schema": "public",
                 "Alias": "u", "Total Cost": 3970.0, "Plan Rows": 1,
                 "Filter": "(u.email = 'x'::text)"}]}]}}]"#;
        let lines = report(json, &[]).unwrap().text();
        assert!(lines.iter().any(|line| {
            line.contains("Reads all ~50000 rows of public.orders to join on user_id")
        }));
        assert!(lines.iter().any(|line| line == "   fix: CREATE INDEX CONCURRENTLY ON public.orders (user_id);"));
        assert!(
            lines
                .iter()
                .any(|line| line == "   fix: CREATE INDEX CONCURRENTLY ON public.users (email);")
        );
        assert!(!lines.iter().any(|line| line.contains("is small")));
    }

    #[test]
    fn small_unfiltered_scans_are_explained_not_flagged() {
        let json = r#"[{"Plan": {"Node Type": "Seq Scan", "Relation Name": "users",
            "Schema": "public", "Total Cost": 11.4, "Plan Rows": 140, "Plan Width": 540}}]"#;
        let lines = report(json, &[]).unwrap().text();
        assert!(
            lines
                .iter()
                .any(|line| line.contains("is small (~140 rows)"))
        );
        assert!(!lines.iter().any(|line| line.starts_with('⚠')));
    }

    #[test]
    fn analyze_flags_stale_estimates_and_shows_time() {
        let json = r#"[{"Plan": {"Node Type": "Index Scan", "Relation Name": "orders",
            "Schema": "public", "Index Name": "orders_user_idx", "Total Cost": 8.4,
            "Plan Rows": 1, "Actual Rows": 5000, "Actual Loops": 1,
            "Actual Total Time": 3.2, "Index Cond": "(user_id = 7)"},
            "Execution Time": 3.5}]"#;
        let lines = report(json, &[]).unwrap().text();
        assert!(lines[0].ends_with("ran in 3.50 ms"));
        assert!(
            lines
                .iter()
                .any(|line| line.contains("statistics look stale"))
        );
        assert!(
            lines
                .iter()
                .any(|line| line == "   fix: ANALYZE public.orders;")
        );
    }

    #[test]
    fn tiny_tables_are_not_flagged_for_stale_estimates() {
        let json = r#"[{"Plan": {"Node Type": "Seq Scan", "Relation Name": "users",
            "Schema": "public", "Total Cost": 11.4, "Plan Rows": 140, "Actual Rows": 4,
            "Actual Loops": 1, "Actual Total Time": 0.04}, "Execution Time": 0.17,
            "Planning Time": 0.05}]"#;
        let report = report(json, &[]).unwrap();
        assert_eq!(report.warnings(), 0);
        assert_eq!(report.notes(), 1);
        assert_eq!(report.planning_ms, Some(0.05));
        assert_eq!(report.steps[0].actual, Some((4.0, 0.04)));
    }

    #[test]
    fn non_plan_json_is_ignored() {
        assert!(report("[1, 2]", &[]).is_none());
        assert!(report("not json", &[]).is_none());
    }
}

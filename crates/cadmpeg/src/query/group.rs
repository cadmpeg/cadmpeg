// SPDX-License-Identifier: Apache-2.0
//! Counts of one arena grouped by a dotted field, for `cadmpeg query group`.
//!
//! A string, number, boolean, and JSON null stay in distinct groups. `1` and
//! `1.0` share a number group. A missing field is `<missing>`. An array is
//! `<array>`. An object is `<object>`. A path through an array counts the
//! record once in the group of each distinct value it reaches.

use cadmpeg_core::decode::u64_from_index;
use std::collections::{HashMap, HashSet};
use std::io::{self, Write};

use anyhow::{anyhow, Context, Result};
use clap::Args;
use serde::Serialize;

use super::item::{
    exact_integer, reach, record_matches, FieldPath, PathCheck, Reached, WhereClause,
};
use super::print_json;

/// Input selection for `query group`.
#[derive(Debug, Args)]
#[command(group(
    clap::ArgGroup::new("arena_input")
        .args(["arena", "arena_flag"])
        .required(true)
))]
pub(crate) struct GroupArgs {
    /// CADIR document, native CAD file, or `-` for a JSON artifact on standard input.
    file: std::path::PathBuf,
    /// Arena address: `<home>.<arena>` with home `geometry`, `model`,
    /// `design`, or `process`, `native.<codec>.<arena>`, or a unique bare
    /// `<arena>` name (including `names` for `design.names`). Same dotted names
    /// as `query counts --json`.
    arena: Option<String>,
    /// Arena address (same spelling as the positional ARENA argument).
    #[arg(long = "arena", value_name = "ARENA")]
    arena_flag: Option<String>,
    /// Dotted object-key path to group by.
    ///
    /// A missing field, JSON `null`, an array, and an object are separate
    /// groups (`<missing>`, `null`, `<array>`, `<object>`). A path through an
    /// array (`members.kind`) counts the record once in the group of each
    /// distinct value it reaches. A path that reaches no value in any record
    /// is refused.
    #[arg(long, value_name = "PATH")]
    by: FieldPath,
    /// Keep records where PATH equals VALUE. Same predicates as `query item`.
    #[arg(long = "where", value_name = "PATH=VALUE")]
    where_clauses: Vec<WhereClause>,
    /// Write the JSON command report to standard output.
    #[arg(long)]
    json: bool,
    /// Native decode selection.
    #[command(flatten)]
    decode: super::load::QueryDecodeArgs,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum ScalarKey {
    Missing,
    Null,
    Bool(bool),
    Int(i128),
    Float(u64),
    String(String),
    Array,
    Object,
}

struct Accum {
    key: ScalarKey,
    value: serde_json::Value,
    display: String,
    count: u64,
}

struct Grouped {
    total_records: u64,
    matched_records: u64,
    groups: Vec<Accum>,
}

/// Runs `query group` against one CADIR document or native CAD file.
pub(super) fn run(
    inputs: &cadmpeg_registry::InputCatalog,
    args: &GroupArgs,
) -> Result<(), crate::application::refusal::ApplicationError> {
    let bytes = super::load::load_cadir_bytes(inputs, &args.file, &args.decode, "group")?;
    project(args, &bytes).map_err(crate::application::refusal::ApplicationError::from)
}

fn project(args: &GroupArgs, bytes: &[u8]) -> Result<()> {
    let arena_spec = args
        .arena
        .as_deref()
        .or(args.arena_flag.as_deref())
        .ok_or_else(|| {
            anyhow!("missing required argument: ARENA (pass positional ARENA or --arena ARENA)")
        })?;
    let document = super::document::CadirDocument::from_bytes(bytes, &args.file)?;
    let target = document.resolve_target(arena_spec)?;
    let arena = document.require_arena(&target)?;
    let mut paths = PathCheck::new(
        std::iter::once(args.by.as_str()).chain(args.where_clauses.iter().map(WhereClause::path)),
    );
    for record in &arena.records {
        paths.observe(record);
    }
    paths.finish(&target.dotted())?;
    let grouped = group_records(&arena.records, args.by.as_str(), &args.where_clauses);
    if args.json {
        print_json("group", grouped.payload(target.dotted(), args.by.as_str()))?;
    } else {
        write_tsv(&grouped.groups)?;
    }
    if grouped.groups.is_empty() {
        eprintln!("(no matching records)");
    }
    Ok(())
}

fn group_records(records: &[serde_json::Value], path: &str, clauses: &[WhereClause]) -> Grouped {
    let mut buckets: HashMap<ScalarKey, Accum> = HashMap::new();
    let mut matched_records = 0_u64;
    for record in records {
        if !record_matches(record, clauses) {
            continue;
        }
        matched_records += 1;
        let mut counted = HashSet::new();
        for (key, value, display) in classify(record, path) {
            if !counted.insert(key.clone()) {
                continue;
            }
            buckets
                .entry(key.clone())
                .or_insert_with(|| Accum {
                    key,
                    value,
                    display,
                    count: 0,
                })
                .count += 1;
        }
    }
    let mut groups: Vec<Accum> = buckets.into_values().collect();
    groups.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then_with(|| rank(&left.key).cmp(&rank(&right.key)))
            .then_with(|| left.display.cmp(&right.display))
    });
    Grouped {
        total_records: u64_from_index(records.len()),
        matched_records,
        groups,
    }
}

/// The group of each value at `path`, or `<missing>` when the path reaches none.
fn classify(record: &serde_json::Value, path: &str) -> Vec<(ScalarKey, serde_json::Value, String)> {
    let found = match reach(record, path) {
        Reached::One(value) => value.into_iter().collect(),
        Reached::Many(values) => values,
    };
    if found.is_empty() {
        return vec![(
            ScalarKey::Missing,
            serde_json::Value::Null,
            "<missing>".to_owned(),
        )];
    }
    found.into_iter().map(classify_value).collect()
}

fn classify_value(value: &serde_json::Value) -> (ScalarKey, serde_json::Value, String) {
    match value {
        serde_json::Value::Null => (ScalarKey::Null, serde_json::Value::Null, "null".to_owned()),
        serde_json::Value::Bool(value) => (
            ScalarKey::Bool(*value),
            serde_json::Value::Bool(*value),
            if *value { "true" } else { "false" }.to_owned(),
        ),
        serde_json::Value::Number(number) => classify_number(number),
        serde_json::Value::String(text) => (
            ScalarKey::String(text.clone()),
            serde_json::Value::String(text.clone()),
            text.clone(),
        ),
        serde_json::Value::Array(_) => (
            ScalarKey::Array,
            serde_json::Value::Null,
            "<array>".to_owned(),
        ),
        serde_json::Value::Object(_) => (
            ScalarKey::Object,
            serde_json::Value::Null,
            "<object>".to_owned(),
        ),
    }
}

fn classify_number(number: &serde_json::Number) -> (ScalarKey, serde_json::Value, String) {
    if let Some(value) = exact_integer(number) {
        return (
            ScalarKey::Int(value),
            integer_json(value, number),
            value.to_string(),
        );
    }
    let bits = number.as_f64().map_or(0, f64::to_bits);
    (
        ScalarKey::Float(bits),
        serde_json::Value::Number(number.clone()),
        number.to_string(),
    )
}

fn integer_json(value: i128, original: &serde_json::Number) -> serde_json::Value {
    if let Ok(value) = i64::try_from(value) {
        return serde_json::Value::Number(value.into());
    }
    if let Ok(value) = u64::try_from(value) {
        return serde_json::Value::Number(value.into());
    }
    serde_json::Value::Number(original.clone())
}

fn rank(key: &ScalarKey) -> u8 {
    match key {
        ScalarKey::Missing => 0,
        ScalarKey::Null => 1,
        ScalarKey::Bool(_) => 2,
        ScalarKey::Int(_) | ScalarKey::Float(_) => 3,
        ScalarKey::String(_) => 4,
        ScalarKey::Array => 5,
        ScalarKey::Object => 6,
    }
}

fn kind_name(key: &ScalarKey) -> &'static str {
    match key {
        ScalarKey::Missing => "missing",
        ScalarKey::Null => "null",
        ScalarKey::Bool(_) => "boolean",
        ScalarKey::Int(_) | ScalarKey::Float(_) => "number",
        ScalarKey::String(_) => "string",
        ScalarKey::Array => "array",
        ScalarKey::Object => "object",
    }
}

fn write_tsv(groups: &[Accum]) -> Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    writeln!(out, "value\tkind\tcount")?;
    for group in groups {
        writeln!(
            out,
            "{}\t{}\t{}",
            super::cell(&group.display),
            kind_name(&group.key),
            group.count
        )?;
    }
    out.flush().context("writing group rows")?;
    Ok(())
}

impl Grouped {
    fn payload(&self, arena: String, by: &str) -> GroupPayload<'_> {
        GroupPayload {
            arena,
            by: by.to_owned(),
            total_records: self.total_records,
            matched_records: self.matched_records,
            groups: self
                .groups
                .iter()
                .map(|group| GroupJson {
                    value: &group.value,
                    kind: kind_name(&group.key),
                    count: group.count,
                })
                .collect(),
        }
    }
}

#[derive(Serialize)]
struct GroupPayload<'a> {
    arena: String,
    by: String,
    total_records: u64,
    matched_records: u64,
    groups: Vec<GroupJson<'a>>,
}

#[derive(Serialize)]
struct GroupJson<'a> {
    value: &'a serde_json::Value,
    kind: &'static str,
    count: u64,
}

#[cfg(test)]
mod tests {
    use super::group_records;
    use crate::query::item::WhereClause;
    use std::str::FromStr;

    fn clause(text: &str) -> WhereClause {
        WhereClause::from_str(text).expect("predicate")
    }

    fn sample_rows() -> Vec<serde_json::Value> {
        let mut num_one_float = cadmpeg_core::json!({"id": "n-one-float", "bucket": null});
        num_one_float["bucket"] =
            serde_json::Value::Number(serde_json::Number::from_f64(1.0).expect("finite"));
        vec![
            cadmpeg_core::json!({"id": "p1", "bucket": "plane"}),
            cadmpeg_core::json!({"id": "p2", "bucket": "plane"}),
            cadmpeg_core::json!({"id": "p3", "bucket": "plane"}),
            cadmpeg_core::json!({"id": "p4", "bucket": "plane"}),
            cadmpeg_core::json!({"id": "p5", "bucket": "plane"}),
            cadmpeg_core::json!({"id": "c1", "bucket": "cylinder"}),
            cadmpeg_core::json!({"id": "c2", "bucket": "cylinder"}),
            cadmpeg_core::json!({"id": "c3", "bucket": "cylinder"}),
            cadmpeg_core::json!({"id": "n-one", "bucket": 1}),
            num_one_float,
            cadmpeg_core::json!({"id": "n-text", "bucket": "1"}),
            cadmpeg_core::json!({"id": "flag", "bucket": true}),
            cadmpeg_core::json!({"id": "flag-text", "bucket": "true"}),
            cadmpeg_core::json!({"id": "explicit-null", "bucket": null}),
            cadmpeg_core::json!({"id": "null-text", "bucket": "null"}),
            cadmpeg_core::json!({"id": "missing-a"}),
            cadmpeg_core::json!({"id": "missing-b", "other": 1}),
            cadmpeg_core::json!({"id": "arr", "bucket": [1, 2]}),
            cadmpeg_core::json!({"id": "obj", "bucket": {"k": "v"}}),
            cadmpeg_core::json!({"id": "tab", "bucket": "a\tb"}),
        ]
    }

    #[test]
    fn groups_scalars_null_missing_and_non_scalars_in_count_order() {
        let grouped = group_records(&sample_rows(), "bucket", &[]);
        assert_eq!(grouped.total_records, 20);
        assert_eq!(grouped.matched_records, 20);
        let rows: Vec<(&str, &str, u64, serde_json::Value)> = grouped
            .groups
            .iter()
            .map(|group| {
                (
                    group.display.as_str(),
                    super::kind_name(&group.key),
                    group.count,
                    group.value.clone(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            vec![
                ("plane", "string", 5, cadmpeg_core::json!("plane")),
                ("cylinder", "string", 3, cadmpeg_core::json!("cylinder")),
                ("<missing>", "missing", 2, serde_json::Value::Null),
                ("1", "number", 2, cadmpeg_core::json!(1)),
                ("null", "null", 1, serde_json::Value::Null),
                ("true", "boolean", 1, cadmpeg_core::json!(true)),
                ("1", "string", 1, cadmpeg_core::json!("1")),
                ("a\tb", "string", 1, cadmpeg_core::json!("a\tb")),
                ("null", "string", 1, cadmpeg_core::json!("null")),
                ("true", "string", 1, cadmpeg_core::json!("true")),
                ("<array>", "array", 1, serde_json::Value::Null),
                ("<object>", "object", 1, serde_json::Value::Null),
            ]
        );
    }

    #[test]
    fn where_limits_the_counted_records() {
        let grouped = group_records(&sample_rows(), "bucket", &[clause("bucket=plane")]);
        assert_eq!(grouped.total_records, 20);
        assert_eq!(grouped.matched_records, 5);
        assert_eq!(grouped.groups.len(), 1);
        assert_eq!(grouped.groups[0].display, "plane");
        assert_eq!(grouped.groups[0].count, 5);
    }

    #[test]
    fn an_empty_arena_has_no_groups() {
        let grouped = group_records(&[], "bucket", &[]);
        assert_eq!(grouped.total_records, 0);
        assert_eq!(grouped.matched_records, 0);
        assert!(grouped.groups.is_empty());
    }
}

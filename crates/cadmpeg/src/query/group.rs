// SPDX-License-Identifier: Apache-2.0
//! Counts of one arena grouped by a dotted field, for `cadmpeg query group`.
//!
//! A string, number, boolean, and JSON null stay in distinct groups. `1` and
//! `1.0` share a number group. A missing field is `<missing>`. An array is
//! `<array>`. An object is `<object>`. A path through an array counts the
//! record once in the group of each distinct value it reaches.

use cadmpeg_core::decode::u64_from_index;
use std::collections::HashMap;
use std::io::{self, Write};

use anyhow::{anyhow, Context, Result};
use clap::Args;
use serde::Serialize;

use super::field_path::{reach, FieldPath, PathCheck, ValueKey};
use super::item::{record_matches, WhereClause};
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

struct Accum {
    key: ValueKey,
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
    let mut buckets: HashMap<ValueKey, Accum> = HashMap::new();
    let mut matched_records = 0_u64;
    for record in records {
        if !record_matches(record, clauses) {
            continue;
        }
        matched_records += 1;
        let reached = reach(record, path);
        let mut found = reached
            .values()
            .iter()
            .map(|value| (ValueKey::of(value), *value))
            .collect::<HashMap<_, _>>();
        if found.is_empty() {
            found.insert(ValueKey::Missing, &serde_json::Value::Null);
        }
        for (key, value) in found {
            buckets
                .entry(key)
                .or_insert_with_key(|key| Accum {
                    value: shown(key, value),
                    display: key.text(),
                    key: key.clone(),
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

/// `value`, whose key is `key`, as the report states it.
fn shown(key: &ValueKey, value: &serde_json::Value) -> serde_json::Value {
    match key {
        ValueKey::Array | ValueKey::Object => serde_json::Value::Null,
        ValueKey::Int(integer) => i64::try_from(*integer)
            .map(serde_json::Value::from)
            .or_else(|_| u64::try_from(*integer).map(serde_json::Value::from))
            .unwrap_or_else(|_| value.clone()),
        _ => value.clone(),
    }
}

fn rank(key: &ValueKey) -> u8 {
    match key {
        ValueKey::Missing => 0,
        ValueKey::Null => 1,
        ValueKey::Bool(_) => 2,
        ValueKey::Int(_) | ValueKey::Float(_) => 3,
        ValueKey::String(_) => 4,
        ValueKey::Array => 5,
        ValueKey::Object => 6,
    }
}

fn kind_name(key: &ValueKey) -> &'static str {
    match key {
        ValueKey::Missing => "missing",
        ValueKey::Null => "null",
        ValueKey::Bool(_) => "boolean",
        ValueKey::Int(_) | ValueKey::Float(_) => "number",
        ValueKey::String(_) => "string",
        ValueKey::Array => "array",
        ValueKey::Object => "object",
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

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

use anyhow::{Context, Result};
use clap::Args;
use serde::Serialize;

use super::document::{ArenaArg, CadirDocument, MISSING_ARENA};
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
    #[command(flatten)]
    arena: ArenaArg,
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

pub(super) fn run(
    inputs: &cadmpeg_registry::InputCatalog,
    args: &GroupArgs,
) -> Result<(), crate::application::refusal::ApplicationError> {
    let document = CadirDocument::open(inputs, &args.file, &args.decode, "group")?;
    Ok(project(args, &document)?)
}

fn project(args: &GroupArgs, document: &CadirDocument) -> Result<()> {
    let arena_spec = args.arena.given().context(MISSING_ARENA)?;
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
            .then_with(|| kind(&left.key).cmp(&kind(&right.key)))
            .then_with(|| left.display.cmp(&right.display))
    });
    Grouped {
        total_records: u64_from_index(records.len()),
        matched_records,
        groups,
    }
}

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

/// The place of a key's JSON kind among groups of one size, and its name.
fn kind(key: &ValueKey) -> (u8, &'static str) {
    match key {
        ValueKey::Missing => (0, "missing"),
        ValueKey::Null => (1, "null"),
        ValueKey::Bool(_) => (2, "boolean"),
        ValueKey::Int(_) | ValueKey::Float(_) => (3, "number"),
        ValueKey::String(_) => (4, "string"),
        ValueKey::Array => (5, "array"),
        ValueKey::Object => (6, "object"),
    }
}

fn write_tsv(groups: &[Accum]) -> Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    super::write_tsv_row(&mut out, ["value", "kind", "count"])?;
    for group in groups {
        let count = group.count.to_string();
        super::write_tsv_row(
            &mut out,
            [group.display.as_str(), kind(&group.key).1, count.as_str()],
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
                    kind: kind(&group.key).1,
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

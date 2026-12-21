// SPDX-License-Identifier: Apache-2.0
//! Per-document field inventory for `cadmpeg query schema file FILE ARENA`.
//!
//! Native arena records have no compile-time JSON Schema in this binary.
//! This view walks every record in the named arena and reports each dotted
//! path's presence, JSON type(s), a truncated example, and whether the
//! path holds the record identity (`id`) or identity references
//! (`ref` / `refs`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{bail, Result};
use cadmpeg_registry::InputCatalog;
use serde_json::Value;

use cadmpeg_ir::ids::is_valid_identity;

use super::document::CadirDocument;
use super::item::{did_you_mean, field_cell, ParsedArena};
use super::{cell, print_json};
use crate::application::refusal::ApplicationError;

/// Cap on the example cell so a byte array does not flood the table.
const EXAMPLE_MAX: usize = 80;

/// Infers a field table from a CADIR document or a native CAD file.
pub(super) fn run(
    inputs: &InputCatalog,
    file: &Path,
    arena: Option<&str>,
    json: bool,
    decode: &super::load::QueryDecodeArgs,
) -> Result<(), ApplicationError> {
    let doc = CadirDocument::open(inputs, file, decode, "schema")?;
    project(arena, json, &doc).map_err(ApplicationError::from)
}

fn project(arena: Option<&str>, json: bool, doc: &CadirDocument) -> Result<()> {
    let Some(spec) = arena else {
        bail!("{}", need_arena_message(&doc.addressable()));
    };
    let target = match ParsedArena::parse(spec)? {
        ParsedArena::Target(target) => target,
        ParsedArena::UnknownBare(name) => {
            bail!("{}", unknown_arena_message(&name, &doc.addressable()));
        }
    };

    let Some(arena_rec) = doc.arenas().iter().find(|arena| arena.target == target) else {
        bail!(
            "{}",
            unknown_arena_message(&target.dotted(), &doc.addressable())
        );
    };

    let entry_count = cadmpeg_core::decode::u64_from_index(arena_rec.records.len());
    let rows = infer_fields(&arena_rec.records, &doc.all_ids());
    if json {
        print_json("schema", json_payload(&target.dotted(), entry_count, &rows))?;
        return Ok(());
    }
    println!("path\tpresence\ttype\texample\trelation");
    for row in &rows {
        println!(
            "{}\t{}/{}\t{}\t{}\t{}",
            cell(&row.path),
            row.present,
            entry_count,
            cell(&row.type_label),
            row.example,
            row.relation.map_or("", Relation::as_str)
        );
    }
    if entry_count == 0 {
        eprintln!("(arena is empty)");
    } else {
        eprintln!(
            "inferred from {} records in {}",
            entry_count,
            target.dotted()
        );
    }
    eprintln!("relation=ref|refs paths are graph --follow fields and join keys");
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Relation {
    Id,
    Ref,
    Refs,
}

impl Relation {
    fn as_str(self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::Ref => "ref",
            Self::Refs => "refs",
        }
    }
}

struct FieldRow {
    path: String,
    present: u64,
    type_label: String,
    example: String,
    relation: Option<Relation>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum JsonType {
    Array,
    Boolean,
    Number,
    Object,
    String,
}

impl JsonType {
    fn as_str(self) -> &'static str {
        match self {
            Self::Array => "array",
            Self::Boolean => "boolean",
            Self::Number => "number",
            Self::Object => "object",
            Self::String => "string",
        }
    }

    fn of(value: &Value) -> Option<Self> {
        match value {
            Value::Null => None,
            Value::Bool(_) => Some(Self::Boolean),
            Value::Number(_) => Some(Self::Number),
            Value::String(_) => Some(Self::String),
            Value::Array(_) => Some(Self::Array),
            Value::Object(_) => Some(Self::Object),
        }
    }
}

#[derive(Default)]
struct PathStat {
    present: u64,
    types: BTreeSet<JsonType>,
    example: Option<String>,
    has_reference: bool,
}

fn infer_fields(records: &[Value], doc_ids: &BTreeSet<&str>) -> Vec<FieldRow> {
    let mut stats: BTreeMap<String, PathStat> = BTreeMap::new();
    for record in records {
        ingest_record(&mut stats, record, doc_ids);
    }
    stats
        .into_iter()
        .map(|(path, stat)| {
            let relation = relation_of(&path, &stat);
            FieldRow {
                path,
                present: stat.present,
                type_label: stat
                    .types
                    .iter()
                    .map(|kind| kind.as_str())
                    .collect::<Vec<_>>()
                    .join("|"),
                example: stat.example.unwrap_or_default(),
                relation,
            }
        })
        .collect()
}

fn relation_of(path: &str, stat: &PathStat) -> Option<Relation> {
    if path == "id" && stat.types.contains(&JsonType::String) {
        return Some(Relation::Id);
    }
    if stat.types.contains(&JsonType::Array) && stat.has_reference {
        return Some(Relation::Refs);
    }
    if stat.types.contains(&JsonType::String) && stat.has_reference {
        return Some(Relation::Ref);
    }
    None
}

fn ingest_record(stats: &mut BTreeMap<String, PathStat>, value: &Value, doc_ids: &BTreeSet<&str>) {
    let mut seen = BTreeSet::new();
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                ingest_node(stats, key, child, &mut seen, doc_ids);
            }
        }
        Value::Null => {}
        other => ingest_node(stats, ".", other, &mut seen, doc_ids),
    }
}

fn ingest_node(
    stats: &mut BTreeMap<String, PathStat>,
    path: &str,
    value: &Value,
    seen: &mut BTreeSet<String>,
    doc_ids: &BTreeSet<&str>,
) {
    let Some(kind) = JsonType::of(value) else {
        return;
    };
    {
        let first = seen.insert(path.to_owned());
        let stat = stats.entry(path.to_owned()).or_default();
        if first {
            stat.present += 1;
        }
        stat.types.insert(kind);
        if stat.example.is_none() {
            stat.example = Some(example_cell(value));
        }
        if !stat.has_reference {
            let is_ref = |s: &str| doc_ids.contains(s) || is_valid_identity(s);
            stat.has_reference = match value {
                Value::String(s) => is_ref(s),
                Value::Array(items) => items.iter().filter_map(Value::as_str).any(is_ref),
                _ => false,
            };
        }
    }
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                ingest_node(stats, &format!("{path}.{key}"), child, seen, doc_ids);
            }
        }
        Value::Array(items) => {
            // Index-free nested paths, matching graph `--follow` (`pcurves.pcurve`).
            for item in items {
                if let Value::Object(map) = item {
                    for (key, child) in map {
                        ingest_node(stats, &format!("{path}.{key}"), child, seen, doc_ids);
                    }
                }
            }
        }
        _ => {}
    }
}

fn example_cell(value: &Value) -> String {
    let text = field_cell(value);
    if text.chars().count() <= EXAMPLE_MAX {
        return text;
    }
    let mut out = String::new();
    for (i, ch) in text.chars().enumerate() {
        if i >= EXAMPLE_MAX {
            break;
        }
        out.push(ch);
    }
    out.push_str("...");
    out
}

fn json_payload(arena: &str, records: u64, rows: &[FieldRow]) -> Value {
    let fields: Vec<Value> = rows
        .iter()
        .map(|row| {
            cadmpeg_core::json!({
                "path": row.path,
                "present": row.present,
                "records": records,
                "type": row.type_label,
                "example": row.example,
                "relation": row.relation.map(Relation::as_str),
            })
        })
        .collect();
    cadmpeg_core::json!({
        "arena": arena,
        "records": records,
        "inferred": true,
        "fields": fields,
    })
}

fn format_inventory(addressable: &[(String, u64)]) -> String {
    let map: BTreeMap<&str, u64> = addressable
        .iter()
        .map(|(name, count)| (name.as_str(), *count))
        .collect();
    let mut out = String::from("arena\tentries\n");
    if map.is_empty() {
        out.push_str("(none — this document has no array arenas)\n");
        return out;
    }
    for (name, count) in map {
        out.push_str(name);
        out.push('\t');
        out.push_str(&count.to_string());
        out.push('\n');
    }
    out
}

fn need_arena_message(addressable: &[(String, u64)]) -> String {
    format!(
        "`query schema` on a CADIR document needs an arena name. Addressable \
         arenas in this document:\n{}example: cadmpeg query schema file FILE \
         native.<codec>.<arena>",
        format_inventory(addressable)
    )
}

fn unknown_arena_message(requested: &str, addressable: &[(String, u64)]) -> String {
    let names: Vec<String> = addressable.iter().map(|(name, _)| name.clone()).collect();
    let hint = did_you_mean(requested, &names)
        .map(|suggestion| format!(" {suggestion};"))
        .unwrap_or_default();
    format!(
        "unknown arena {requested};{hint} addressable arenas in this document:\n{}infer fields \
         with `cadmpeg query schema file FILE ARENA` using a name from the table",
        format_inventory(addressable)
    )
}

#[cfg(test)]
mod tests {
    use super::{infer_fields, FieldRow, Relation, EXAMPLE_MAX};
    use cadmpeg_core::json;
    use std::collections::{BTreeMap, BTreeSet};

    #[test]
    fn infers_presence_types_and_nested_paths() {
        let records = vec![
            json!({
                "id": "a",
                "meta": {"tag": "x", "note": "one"},
                "layout_prefix": [129, 33],
                "flag": true
            }),
            json!({
                "id": "b",
                "meta": {"tag": "y"},
                "count": 3
            }),
            json!(null),
        ];
        let rows = infer_fields(&records, &BTreeSet::new());
        let by_path: BTreeMap<&str, &FieldRow> =
            rows.iter().map(|row| (row.path.as_str(), row)).collect();

        assert_eq!(by_path["id"].present, 2);
        assert_eq!(by_path["id"].type_label, "string");
        assert_eq!(by_path["id"].example, "a");

        assert_eq!(by_path["meta"].present, 2);
        assert_eq!(by_path["meta"].type_label, "object");
        assert_eq!(by_path["meta.tag"].present, 2);
        assert_eq!(by_path["meta.note"].present, 1);
        assert_eq!(by_path["meta.note"].example, "one");

        assert_eq!(by_path["layout_prefix"].present, 1);
        assert_eq!(by_path["layout_prefix"].type_label, "array");
        assert_eq!(by_path["layout_prefix"].example, "[129,33]");
        assert!(!by_path.contains_key("layout_prefix.0"));

        assert_eq!(by_path["flag"].type_label, "boolean");
        assert_eq!(by_path["count"].type_label, "number");
    }

    #[test]
    fn mixed_types_join_and_null_is_absent() {
        let records = vec![json!({"x": 1}), json!({"x": "a"}), json!({"x": null})];
        let rows = infer_fields(&records, &BTreeSet::new());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, "x");
        assert_eq!(rows[0].present, 2);
        assert_eq!(rows[0].type_label, "number|string");
        assert_eq!(rows[0].example, "1");
    }

    #[test]
    fn root_non_object_uses_dot_path() {
        let rows = infer_fields(&[json!(1), json!(2)], &BTreeSet::new());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, ".");
        assert_eq!(rows[0].present, 2);
        assert_eq!(rows[0].type_label, "number");
    }

    #[test]
    fn example_truncates_long_values() {
        let long = "n".repeat(EXAMPLE_MAX + 20);
        let rows = infer_fields(&[json!({ "name": long })], &BTreeSet::new());
        assert!(rows[0].example.ends_with("..."));
        assert_eq!(rows[0].example.chars().count(), EXAMPLE_MAX + 3);
    }

    #[test]
    fn schema_relation_marks_id_ref_refs_and_empty() {
        let records = vec![json!({
            "id": "feat#1",
            "native_ref": "nat#1",
            "links": ["nat#1", "nat#2"],
            "numeric_links": [1, 2],
            "name": "plain",
            "identity_shaped": "cadmpeg:model:feature#zz",
            "child": {"id": "not-an-id"}
        })];
        let mut doc_ids = BTreeSet::new();
        doc_ids.insert("feat#1");
        doc_ids.insert("nat#1");
        doc_ids.insert("nat#2");
        let rows = infer_fields(&records, &doc_ids);
        let by_path: BTreeMap<&str, Option<Relation>> = rows
            .iter()
            .map(|row| (row.path.as_str(), row.relation))
            .collect();
        assert_eq!(by_path["id"], Some(Relation::Id));
        assert_eq!(by_path["native_ref"], Some(Relation::Ref));
        assert_eq!(by_path["links"], Some(Relation::Refs));
        assert_eq!(by_path["numeric_links"], None);
        assert_eq!(by_path["name"], None);
        assert_eq!(by_path["identity_shaped"], Some(Relation::Ref));
        assert_eq!(by_path["child.id"], None);
        assert!(!by_path.contains_key("links.0"));
    }

    #[test]
    fn array_of_objects_emits_index_free_nested_paths() {
        let records = vec![json!({
            "id": "f1",
            "pcurves": [
                {"pcurve": "c1", "isoparametric": true},
                {"pcurve": "c2"}
            ]
        })];
        let mut doc_ids = BTreeSet::new();
        doc_ids.insert("f1");
        doc_ids.insert("c1");
        doc_ids.insert("c2");
        let rows = infer_fields(&records, &doc_ids);
        let by_path: BTreeMap<&str, &FieldRow> =
            rows.iter().map(|row| (row.path.as_str(), row)).collect();

        assert_eq!(by_path["pcurves"].present, 1);
        assert_eq!(by_path["pcurves"].type_label, "array");
        assert_eq!(by_path["pcurves"].relation, None);
        assert_eq!(by_path["pcurves.pcurve"].present, 1);
        assert_eq!(by_path["pcurves.pcurve"].type_label, "string");
        assert_eq!(by_path["pcurves.pcurve"].relation, Some(Relation::Ref));
        assert_eq!(by_path["pcurves.isoparametric"].present, 1);
        assert!(!by_path.contains_key("pcurves.0"));
        assert!(!by_path.contains_key("pcurves.0.pcurve"));
    }
}

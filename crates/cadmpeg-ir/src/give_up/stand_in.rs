// SPDX-License-Identifier: Apache-2.0
//! The stand-in of a record that a reader or a decoder gives up (§3.3).
//!
//! A stand-in states only what no later release changes the meaning of: the
//! record's id, its owner, its children, and what tells it from its
//! siblings. Its type reads it, so it is a legal value of the type.

use std::collections::BTreeSet;

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json::to_value;
use serde_json::Value;

use crate::design::expr::ExpressionDialect;
use crate::design::feature::OperationFamily;
use crate::design::refs::Member;

/// What a record states at one path.
pub(crate) enum Stated {
    Absent,
    /// A value that does not read, or that the record states twice with
    /// different values.
    Unread,
    Value(Value),
}

/// The members that the stand-in of a record of the arena at `arena` keeps,
/// with what it states besides, or `None` where the type has no stand-in.
fn table(arena: &str) -> Option<(&'static [&'static str], Value)> {
    let entity = || {
        json!({
            "definition": {"kind": "defined", "value": {"form": {"kind": "native", "value": UNREAD}}},
            "roles": [], "native_options": {}, "source_settings": {}
        })
    };
    let constraint = || {
        json!({
            "relation": {"kind": "native", "value": {"kind": UNREAD, "operands": [], "values": []}},
            "native_options": {}, "source_settings": {}
        })
    };
    let carrier = || json!({"geometry": {"kind": "solved", "value": {"kind": "unknown"}}});
    let overrides =
        || json!({"parameters": {}, "features": {}, "occurrences": {}, "definitions": {}});
    Some(match arena {
        "geometry.surfaces" | "geometry.curves" => (&["id"], carrier()),
        "model.product_definitions" => (
            &["id", "storage", "bodies", "occurrences"],
            json!({"bom_properties": {}, "instance_bodies": [], "unstated": "members"}),
        ),
        "design.scopes" => (
            &["definition", "roots"],
            json!({
                "active_arrangements": [], "occurrences": {}, "current": [], "unproduced": [],
                "unstated": "members"
            }),
        ),
        "design.containers" => (
            &["value.id", "value.members"],
            json!({"kind": "unstated", "value": {"members": []}}),
        ),
        "design.features" => (
            &["id"],
            json!({"definition": {"operation": {
                "kind": "native",
                "value": {"kind": UNREAD, "native_options": {}, "source_settings": {}}
            }}}),
        ),
        "design.configurations" => (
            &["id", "scope", "name"],
            json!({
                "overrides": overrides(), "active_arrangements": [], "materials": [],
                "unstated": "members"
            }),
        ),
        "design.arrangements" => (
            &["id", "scope", "name", "configuration"],
            json!({
                "overrides": overrides(), "appearances": [], "moves": [], "nested": [],
                "unstated": "members"
            }),
        ),
        "design.parameters" => (
            &["id", "scope", "owner", "name"],
            json!({
                "kind": {"kind": "native", "value": UNREAD},
                "definition": {"kind": "expression", "value": {"kind": "source", "value": {
                    "tokens": [], "unplaced": []
                }}},
                "native_options": {}, "source_settings": {}
            }),
        ),
        "design.sketch_entities" | "design.spatial_sketch_entities" => {
            (&["id", "sketch"], entity())
        }
        "design.sketch_constraints" | "design.spatial_sketch_constraints" => {
            (&["id", "sketch"], constraint())
        }
        "model.drawings" => (
            &["id"],
            json!({
                "definition": {"kind": "native"},
                "assets": [],
                "native_options": {},
                "source_settings": {},
                "unstated": "members"
            }),
        ),
        _ => return None,
    })
}

/// The name of what a stand-in states in place of a form it does not read.
const UNREAD: &str = "cadir:unread";

/// The path of the id of a record of the arena at `arena`.
pub(crate) fn id_path(arena: &str) -> &'static str {
    match arena {
        "design.containers" => "value.id",
        "design.scopes" => "definition",
        _ => "id",
    }
}

/// The stand-in of the record of the arena at `arena` that states `stated` at
/// each path, or `None` where its type has none or a member that
/// the stand-in keeps does not read.
pub(crate) fn stand_in(arena: &str, stated: &mut dyn FnMut(&str) -> Stated) -> Option<Value> {
    let (kept, mut record) = table(arena)?;
    for path in kept {
        match stated(path) {
            Stated::Absent => {}
            Stated::Unread => return None,
            Stated::Value(value) => put(&mut record, path, value),
        }
    }
    match arena {
        "design.containers" => {
            let members = record.pointer_mut("/value/members")?;
            let set: BTreeSet<Member> = cadmpeg_core::serde_erase::from_json_value(members).ok()?;
            *members = to_value(&set).ok()?;
        }
        "design.features" => {
            let kind = match stated("definition.operation.kind") {
                Stated::Value(kind) if kind == "unresolved" => {
                    stated("definition.operation.value.family")
                }
                kind => kind,
            };
            let family = match kind {
                Stated::Value(family) => Some(family),
                _ => None,
            };
            let family = family.filter(|family| {
                cadmpeg_core::serde_erase::from_json_value::<OperationFamily>(family).is_ok()
            });
            if let Some(family) = family {
                record["definition"]["operation"] = json!({
                    "kind": "unresolved",
                    "value": {"family": family, "native_options": {}, "source_settings": {}}
                });
            }
        }
        "design.parameters" => {
            let codec = record["id"].as_str()?.split(':').next()?;
            let dialect = ExpressionDialect::of_codec(codec, false)?;
            record["definition"]["value"]["value"]["dialect"] = to_value(&dialect).ok()?;
        }
        _ => {}
    }
    Some(record)
}

/// Puts `value` at `path`, keys joined by `.`, of `record`.
fn put(record: &mut Value, path: &str, value: Value) {
    let holder = path.split('.').fold(record, |holder, key| &mut holder[key]);
    *holder = value;
}

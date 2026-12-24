// SPDX-License-Identifier: Apache-2.0
//! The field path of each pick that state-pick resolution marks, against the
//! serialized feature.

use super::loft_sections::{cube_topology_with_slots, edge_identity_operand};
use super::*;

const FACE: u32 = 101;
const EDGE: u32 = 102;
const BODY: u32 = 103;

fn picks(record: u32) -> serde_json::Value {
    cadmpeg_core::json!({
        "at": {"kind": "input"},
        "picks": {"kind": "named", "value": [native(record)]}
    })
}

fn built(record: u32) -> serde_json::Value {
    cadmpeg_core::json!({
        "inputs": [{
            "role": {"subject": "whole", "relation": {"kind": "coincident"}},
            "reference": {"kind": "picks", "value": picks(record)}
        }],
        "after": [],
        "resolved_in": {}
    })
}

/// The feature that states `operation` after pick resolution, and the marks.
fn resolved(kind: &str, mut value: serde_json::Value) -> (Feature, Vec<Mark>) {
    for map in ["native_options", "source_settings"] {
        if value.get(map).is_none() {
            value[map] = cadmpeg_core::json!({});
        }
    }
    let operation = json::from_value(cadmpeg_core::json!({"kind": kind, "value": value})).unwrap();
    let base = feature(
        "f3d:model:feature#extrude-1",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let scope = scope_at(DesignFeatureKind::Loft, SCOPE);
    let picking = feature("f3d:model:feature#picking", Some(&scope.id), operation);
    let base_id = base.id.clone();
    let (mut ir, scope_def) = base_ir(
        vec![base, picking],
        Some((&base_id, cube_topology_with_slots())),
    );
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    records
        .design_face_operands
        .push(face_operand(FACE, 0, vec![11]));
    records
        .design_edge_identity_operands
        .push(edge_identity_operand(EDGE, 24));
    records
        .design_body_recipe_operands
        .push(body_recipe(BODY, 1, Some(1)));
    let mut marks = Vec::new();
    resolve(
        &mut ir,
        &records,
        &scope_def,
        &Inputs {
            scope_histories: &HashMap::new(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut marks,
        &mut Vec::new(),
    )
    .unwrap();
    (ir.design.features.remove(1), marks)
}

#[test]
fn each_mark_names_a_field_of_the_serialized_feature() {
    let output = cadmpeg_core::json!({"body": {"kind": "solid"}});
    let implicit = |section: serde_json::Value| cadmpeg_core::json!({"section": section, "limits": {}, "output": output});
    let split = |tools: serde_json::Value| cadmpeg_core::json!({"mode": {"kind": "by_tools", "tools": tools}});
    let mut plane = built(FACE);
    plane["kind"] = "plane".into();
    let mut silhouette = built(EDGE);
    silhouette["kind"] = "silhouette".into();
    let mut start = built(EDGE);
    start["kind"] = "point".into();
    let mut faces = picks(FACE);
    faces["kind"] = "faces".into();
    let mut center = built(EDGE);
    center["kind"] = "point".into();
    let mut dangling = Vec::new();
    for (kind, value, count) in [
        (
            // The bodies that a paste copies are named by entity suffix, and no
            // table of these is given here, so its source gets no mark.
            "extract",
            cadmpeg_core::json!({
                "source": picks(BODY),
                "native_options": {
                    "f3d:one": {"kind": "selection", "value": picks(FACE)},
                    "f3d:list": {"kind": "list", "value": [
                        {"kind": "selection", "value": picks(FACE)},
                        {"kind": "list", "value": [
                            {"kind": "ordered_selection", "value": picks(EDGE)}
                        ]}
                    ]}
                }
            }),
            3,
        ),
        (
            "implicit_sweep",
            implicit(cadmpeg_core::json!({"kind": "line", "value": {
                "mode": {"kind": "surface", "value": {"guide": picks(EDGE), "reference": faces}},
                "lengths": [null, null]
            }})),
            2,
        ),
        (
            "implicit_sweep",
            implicit(cadmpeg_core::json!({"kind": "circle", "value": {
                "kind": "three_guides",
                "value": {"guides": [picks(EDGE), picks(EDGE), picks(EDGE)]}
            }})),
            3,
        ),
        (
            "implicit_sweep",
            implicit(cadmpeg_core::json!({"kind": "conic", "value": {
                "guides": [picks(EDGE)], "supports": [null, null]
            }})),
            1,
        ),
        (
            "helical_sweep",
            cadmpeg_core::json!({
                "section": {"kind": "generated", "shape": {"kind": "circle", "value": {}}},
                "helix": {
                    "placement": {"inputs": [], "after": [], "resolved_in": {}},
                    "start": start,
                    "shape": {"kind": "helix", "value": {}}
                },
                "output": output
            }),
            1,
        ),
        (
            "fillet",
            cadmpeg_core::json!({
                "sets": [{"kind": "full_round",
                    "first": faces, "center": picks(FACE), "second": faces}],
                "controls": {"corners": [], "limits": [], "transitions": []}
            }),
            3,
        ),
        (
            "hole",
            cadmpeg_core::json!({
                "positions": {"kind": "points_and_placed", "value": {
                    "points": picks(EDGE), "placed": [built(EDGE)]
                }},
                "shape": {"kind": "bore"},
                "series": []
            }),
            2,
        ),
        ("split", split(plane), 1),
        ("split", split(silhouette), 1),
        (
            "transform_bodies",
            cadmpeg_core::json!({
                "bodies": picks(BODY),
                "transformation": {"steps": [
                    {"kind": "translate", "value": {"direction": built(EDGE)}},
                    {"kind": "rotate", "value": {"axis": built(EDGE)}},
                    {"kind": "scale", "value": {"center": center}}
                ]}
            }),
            4,
        ),
        (
            "pattern",
            cadmpeg_core::json!({
                "seeds": faces,
                "layout": {"kind": "mirror", "value": {"plane": built(FACE)}},
                "instances": {"kind": "implicit", "value": []}
            }),
            2,
        ),
        (
            "sheet_metal",
            cadmpeg_core::json!({"kind": {"kind": "apply_rule", "value": {
                "rule": "f3d:model:sheet-metal-rule#1", "bodies": picks(BODY)
            }}}),
            1,
        ),
        (
            "sheet_metal",
            cadmpeg_core::json!({"kind": {"kind": "wall", "value": {"profile": picks(FACE)}}}),
            1,
        ),
        (
            "sheet_metal",
            cadmpeg_core::json!({"kind": {"kind": "bend", "value": {"line": picks(EDGE)}}}),
            1,
        ),
    ] {
        let (feature, marks) = resolved(kind, value);
        assert_eq!(marks.len(), count, "{kind}: {marks:#?}");
        let wire = json::to_value(&feature).unwrap();
        for mark in marks {
            let pointer = format!("/definition/operation/{}", mark.field.replace('.', "/"));
            if wire.pointer(&pointer).is_none() {
                dangling.push(format!("{kind}: {}", mark.field));
            }
        }
    }
    assert!(dangling.is_empty(), "{dangling:#?}");
}

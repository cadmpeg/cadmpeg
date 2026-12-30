// SPDX-License-Identifier: Apache-2.0
//! The fields that the marks of resolved picks name.

use crate::history::scope_histories::ScopeHistories;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json::{from_value, to_value};
use cadmpeg_core::CodecError;
use cadmpeg_ir::Annotations;
use serde_json::Value;

use super::loft_sections::{cube_topology_with_slots, edge_identity_operand};
use super::{
    base_ir, body_recipe, face_operand, feature, native, scope_at, BTreeMap, BTreeSet, BodyId,
    CadIr, DesignFeatureKind, FeatureId, FeatureOperation, Inputs, LossNote, Mark, OperationFamily,
    ProductDefinitionId, Records, SCOPE,
};
use crate::design_v11::exactness::annotate;
use crate::design_v11::state_picks::ScopePickRequest;

#[track_caller]
pub(super) fn resolve(
    ir: &mut CadIr,
    records: &Records,
    scope_definition: &ProductDefinitionId,
    inputs: &Inputs<'_>,
    marks: &mut Vec<Mark>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeSet<FeatureId>, CodecError> {
    resolve_with_head_consumed(
        ir,
        records,
        scope_definition,
        inputs,
        &BTreeMap::new(),
        marks,
        losses,
    )
}

#[track_caller]
pub(super) fn resolve_with_head_consumed(
    ir: &mut CadIr,
    records: &Records,
    scope_definition: &ProductDefinitionId,
    inputs: &Inputs<'_>,
    head_consumed: &BTreeMap<(String, u64), BodyId>,
    marks: &mut Vec<Mark>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeSet<FeatureId>, CodecError> {
    let request = ScopePickRequest {
        scope_definition,
        inputs: *inputs,
        head_consumed,
        head_working: &BTreeSet::new(),
        placed_sources: &BTreeSet::new(),
    };
    resolve_request(ir, records, &request, marks, losses)
}

pub(super) fn resolve_request(
    ir: &mut CadIr,
    records: &Records,
    request: &ScopePickRequest<'_>,
    marks: &mut Vec<Mark>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeSet<FeatureId>, CodecError> {
    let cleared = super::super::resolve(
        ir,
        records,
        request,
        &cadmpeg_core::decode::ResourceLimits::default(),
        marks,
        losses,
    )?;
    assert_marks_name_fields(ir, marks);
    Ok(cleared)
}

#[track_caller]
fn assert_marks_name_fields(ir: &CadIr, marks: &[Mark]) {
    let mut annotations = Annotations::default();
    annotate(ir, &mut annotations, marks.to_vec(), &BTreeSet::new()).unwrap();
    let design = &ir.design;
    let features = design
        .features
        .iter()
        .map(|record| (record.id.as_str(), to_value(record).unwrap()));
    let entities = design
        .sketch_entities
        .iter()
        .map(|record| (record.id.as_str(), to_value(record).unwrap()));
    let spatial = design
        .spatial_sketch_entities
        .iter()
        .map(|record| (record.id.as_str(), to_value(record).unwrap()));
    for (id, record) in features.chain(entities).chain(spatial) {
        let Some(note) = annotations.exactness().get(id) else {
            continue;
        };
        for field in note.fields().keys() {
            let field = field.as_str();
            assert!(
                field.starts_with("definition.operation.sketch_entity.")
                    || record
                        .pointer(&format!("/{}", field.replace('.', "/")))
                        .is_some(),
                "{id} has no field {field}"
            );
        }
    }
}

const FACE: u32 = 101;
const EDGE: u32 = 102;
const BODY: u32 = 103;

fn picks(record: u32) -> Value {
    json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": [native(record)]}})
}

fn through(record: u32) -> Value {
    json!({
        "inputs": [{
            "role": {"subject": "whole", "relation": {"kind": "coincident"}},
            "reference": {"kind": "picks", "value": picks(record)}
        }],
        "after": [],
        "resolved_in": {}
    })
}

fn tagged(kind: &str, mut content: Value) -> Value {
    content["kind"] = json!(kind);
    content
}

fn resolved_fields(value: &Value, path: &str, found: &mut BTreeSet<String>) {
    if value.get("target").is_some() && value.get("native").is_some() {
        found.insert(format!("{path}.resolved"));
        return;
    }
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                resolved_fields(value, &format!("{path}.{key}"), found);
            }
        }
        Value::Array(items) => {
            for (index, value) in items.iter().enumerate() {
                resolved_fields(value, &format!("{path}.{index}"), found);
            }
        }
        _ => {}
    }
}

#[track_caller]
fn assert_each_pick_is_marked(kind: &str, value: Value) {
    let mut operation = json!({"kind": kind});
    operation["value"] = value;
    for options in ["native_options", "source_settings"] {
        if operation["value"].get(options).is_none() {
            operation["value"][options] = json!({});
        }
    }
    let mut expected = BTreeSet::new();
    resolved_fields(&operation["value"], "value", &mut expected);
    assert!(!expected.is_empty());

    let base = feature(
        "f3d:model:feature#base",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let scope = scope_at(DesignFeatureKind::Extrude, SCOPE);
    let consumer = feature(
        "f3d:model:feature#consumer",
        Some(&scope.id),
        from_value(operation).unwrap(),
    );
    let base_id = base.id.clone();
    let (mut ir, definition) = base_ir(
        vec![base, consumer],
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
        .push(body_recipe(BODY, 2, Some(1)));
    let mut marks = Vec::new();
    resolve(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &ScopeHistories::default(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut marks,
        &mut Vec::new(),
    )
    .unwrap();
    let marked = marks
        .into_iter()
        .map(|mark| mark.field)
        .collect::<BTreeSet<_>>();
    assert_eq!(marked, expected, "{kind}");
}

fn to_geometry(record: u32) -> Value {
    json!({"kind": "to_geometry", "value": {"target": picks(record)}})
}

fn between() -> Value {
    json!({"kind": "between", "start": to_geometry(FACE), "end": to_geometry(BODY)})
}

fn boolean() -> Value {
    json!({
        "kind": "apply",
        "op": {"kind": "cut"},
        "targets": tagged("selected", picks(BODY))
    })
}

fn orientations() -> Vec<Value> {
    vec![
        json!({"kind": "direction", "value": through(EDGE)}),
        json!({"kind": "surface", "value": picks(FACE)}),
        json!({"kind": "point", "value": through(FACE)}),
        json!({"kind": "curve", "value": {"path": picks(EDGE)}}),
    ]
}

#[test]
fn extrude_and_revolve_picks_are_marked() {
    for origin in [
        json!({"kind": "faces", "value": {"faces": picks(FACE)}}),
        json!({"kind": "plane", "value": through(FACE)}),
        json!({"kind": "point", "value": through(FACE)}),
    ] {
        assert_each_pick_is_marked(
            "extrude",
            json!({
                "profile": picks(FACE),
                "origin": origin,
                "span": between(),
                "output": {"boolean": boolean()}
            }),
        );
    }
    let to_point = json!({"kind": "to_point", "value": through(EDGE)});
    assert_each_pick_is_marked(
        "extrude",
        json!({
            "profile": picks(FACE),
            "span": {"kind": "between", "start": {"kind": "at_origin"}, "end": to_point},
            "output": {"boolean": boolean()}
        }),
    );
    assert_each_pick_is_marked(
        "revolve",
        json!({
            "profile": picks(FACE),
            "axis": through(EDGE),
            "span": between(),
            "output": {"boolean": boolean()}
        }),
    );
}

#[test]
fn sweep_picks_are_marked() {
    for orientation in orientations() {
        assert_each_pick_is_marked(
            "sweep",
            json!({
                "section": tagged("profile", picks(FACE)),
                "path": picks(EDGE),
                "controls": {"orientation": orientation},
                "guides": [{"path": picks(EDGE)}],
                "limits": {"start": picks(FACE), "end": picks(FACE)},
                "output": {}
            }),
        );
    }
    for start in [
        tagged("point", through(FACE)),
        tagged("circle", picks(EDGE)),
    ] {
        assert_each_pick_is_marked(
            "helical_sweep",
            json!({
                "section": tagged("profile", picks(FACE)),
                "helix": {
                    "placement": through(FACE),
                    "start": start,
                    "shape": {"kind": "helix", "value": {}}
                },
                "output": {}
            }),
        );
    }
}

#[test]
fn loft_picks_are_marked() {
    let point = json!({
        "point": through(FACE),
        "condition": {"kind": "tangent_to_plane", "plane": through(FACE)}
    });
    let profile = json!({"form": tagged("profile", picks(FACE))});
    let placed = json!({
        "form": {"kind": "placed", "profile": picks(FACE), "placement": through(FACE)},
        "seam": {"kind": "vertex", "value": picks(EDGE)},
        "spine_point": through(FACE)
    });
    let mut spines = vec![json!({"kind": "centerline", "path": picks(EDGE), "stations": []})];
    for orientation in orientations() {
        spines.push(json!({
            "kind": "path",
            "path": picks(EDGE),
            "controls": {"orientation": orientation}
        }));
    }
    for spine in spines {
        assert_each_pick_is_marked(
            "loft",
            json!({
                "start": point,
                "sections": [profile, placed],
                "end": point,
                "cross": [placed, profile],
                "spine": spine,
                "guides": [{"path": picks(EDGE)}],
                "shape": {},
                "output": {"boolean": boolean()}
            }),
        );
    }
}

#[test]
fn implicit_sweep_picks_are_marked() {
    let (edge, face) = (picks(EDGE), picks(FACE));
    let mut sections = Vec::new();
    for (kind, mode) in [
        ("two_guides", json!({"first": edge, "second": edge})),
        ("middle", json!({"guide": edge, "middle": edge})),
        (
            "surface",
            json!({"guide": edge, "reference": tagged("faces", picks(FACE))}),
        ),
        (
            "direction",
            json!({"guide": edge, "direction": through(EDGE)}),
        ),
        ("tangent_to", json!({"guide": edge, "surface": face})),
        ("two_tangents", json!({"first": face, "second": face})),
    ] {
        sections.push(json!({
            "kind": "line",
            "value": {"mode": {"kind": kind, "value": mode}, "lengths": [null, null]}
        }));
    }
    for (kind, circle) in [
        ("three_guides", json!({"guides": [edge, edge, edge]})),
        ("two_guides_radius", json!({"guides": [edge, edge]})),
        (
            "center_angles",
            json!({"center": edge, "reference": edge, "angles": [null, null]}),
        ),
        ("center_radius", json!({"center": edge})),
        (
            "tangent_two_guides",
            json!({"passing": edge, "limit": edge, "surface": face}),
        ),
        (
            "tangent_guide_radius",
            json!({"passing": edge, "surface": face}),
        ),
        (
            "tangent_limit_radius",
            json!({"limit": edge, "surface": face, "angles": [null, null]}),
        ),
    ] {
        sections.push(json!({"kind": "circle", "value": {"kind": kind, "value": circle}}));
    }
    sections.push(json!({
        "kind": "conic",
        "value": {"guides": [edge, edge], "supports": [null, null]}
    }));
    for section in sections {
        assert_each_pick_is_marked(
            "implicit_sweep",
            json!({
                "section": section,
                "spine": picks(EDGE),
                "limits": {"start": picks(FACE), "end": picks(FACE)},
                "output": {}
            }),
        );
    }
}

#[test]
fn blend_picks_are_marked() {
    let controls = json!({"corners": [], "limits": [], "transitions": []});
    let side = json!({"faces": picks(FACE), "hold": picks(EDGE)});
    assert_each_pick_is_marked(
        "fillet",
        json!({
            "sets": [
                {
                    "kind": "edges",
                    "edges": picks(EDGE),
                    "section": {},
                    "spine": picks(EDGE),
                    "hold": [null, picks(EDGE)]
                },
                {
                    "kind": "faces",
                    "first": side,
                    "second": side,
                    "section": {},
                    "spine": picks(EDGE)
                },
                {
                    "kind": "full_round",
                    "first": tagged("faces", picks(FACE)),
                    "center": picks(FACE),
                    "second": tagged("faces", picks(FACE))
                }
            ],
            "controls": controls
        }),
    );
    assert_each_pick_is_marked(
        "chamfer",
        json!({
            "sets": [{"edges": picks(EDGE), "reference": picks(FACE)}],
            "controls": controls
        }),
    );
}

#[test]
fn hole_and_thread_picks_are_marked() {
    for positions in [
        json!({"kind": "points", "value": {"points": picks(EDGE)}}),
        json!({"kind": "placed", "value": [through(FACE), through(EDGE)]}),
        json!({
            "kind": "points_and_placed",
            "value": {"points": picks(EDGE), "placed": [through(FACE), through(EDGE)]}
        }),
    ] {
        assert_each_pick_is_marked(
            "hole",
            json!({
                "positions": positions,
                "start": picks(FACE),
                "direction": through(EDGE),
                "shape": {
                    "kind": "revolved",
                    "at": {"kind": "input"},
                    "picks": {"kind": "unread"}
                },
                "extent": to_geometry(FACE),
                "targets": tagged("selected", picks(BODY)),
                "series": []
            }),
        );
    }
    assert_each_pick_is_marked(
        "thread",
        json!({"face": picks(FACE), "start": picks(EDGE), "spec": {}}),
    );
}

#[test]
fn wall_picks_are_marked() {
    assert_each_pick_is_marked(
        "shell",
        json!({"bodies": picks(BODY), "removed": picks(FACE), "faces": []}),
    );
    assert_each_pick_is_marked(
        "draft",
        json!({
            "sets": [{"faces": picks(FACE), "fixed": picks(EDGE)}],
            "neutral": through(FACE),
            "parting": picks(EDGE),
            "pull": through(EDGE)
        }),
    );
    assert_each_pick_is_marked(
        "thicken",
        json!({"faces": picks(FACE), "boolean": boolean()}),
    );
    assert_each_pick_is_marked("rib", json!({"profile": picks(FACE), "boolean": boolean()}));
    assert_each_pick_is_marked(
        "emboss",
        json!({"profile": picks(FACE), "effect": {"kind": "scribe"}, "face": picks(FACE)}),
    );
}

#[test]
fn primitive_and_decal_picks_are_marked() {
    assert_each_pick_is_marked(
        "primitive",
        json!({
            "shape": {"kind": "sphere", "value": {}},
            "placement": through(FACE),
            "output": {"boolean": boolean()}
        }),
    );
    assert_each_pick_is_marked(
        "decal",
        json!({"image": "f3d:model:asset#1", "faces": picks(FACE)}),
    );
}

#[test]
fn split_picks_are_marked() {
    let pieces = json!({
        "kind": "pieces",
        "value": {"keep": picks(FACE), "remove": picks(EDGE)}
    });
    for tools in [
        json!({"kind": "geometry", "tools": picks(FACE)}),
        tagged("plane", through(FACE)),
        tagged("silhouette", through(EDGE)),
    ] {
        assert_each_pick_is_marked(
            "split",
            json!({"mode": {
                "kind": "by_tools",
                "targets": picks(BODY),
                "tools": tools,
                "kept": pieces
            }}),
        );
    }
    assert_each_pick_is_marked(
        "split",
        json!({"mode": {"kind": "mutual", "elements": picks(FACE)}}),
    );
}

#[test]
fn body_and_face_edit_picks_are_marked() {
    assert_each_pick_is_marked("combine", json!({"tools": picks(BODY)}));
    assert_each_pick_is_marked("delete_bodies", json!({"bodies": picks(BODY)}));
    assert_each_pick_is_marked(
        "transform_bodies",
        json!({
            "bodies": picks(BODY),
            "transformation": {"steps": [
                {"kind": "translate", "value": {"direction": through(EDGE)}},
                {"kind": "rotate", "value": {"axis": through(EDGE)}},
                {"kind": "scale", "value": {"center": tagged("point", through(FACE))}}
            ]}
        }),
    );
    for kind in ["delete_faces", "unsew_faces"] {
        assert_each_pick_is_marked(kind, json!({"faces": picks(FACE)}));
    }
    assert_each_pick_is_marked(
        "move_faces",
        json!({"faces": picks(FACE), "transformation": {"steps": []}}),
    );
    assert_each_pick_is_marked(
        "offset",
        json!({"sets": [{"faces": picks(FACE)}], "result": {"kind": "move"}}),
    );
    assert_each_pick_is_marked(
        "replace_faces",
        json!({"faces": picks(FACE), "replacement": picks(FACE)}),
    );
}

#[test]
fn pattern_picks_are_marked() {
    let run = json!({"spacing": {"kind": "fit", "value": {}}, "increments": []});
    let faces = tagged("faces", picks(FACE));
    let bodies = json!({"kind": "bodies", "bodies": picks(BODY)});
    let linear = json!({"direction": through(EDGE), "run": run});
    for (seeds, kind, layout) in [
        (&faces, "linear", json!({"first": linear, "second": linear})),
        (
            &bodies,
            "circular",
            json!({"axis": through(EDGE), "angular": run}),
        ),
        (&faces, "mirror", json!({"plane": through(FACE)})),
        (&bodies, "path", json!({"path": picks(EDGE), "run": run})),
        (&faces, "points", json!({"points": picks(EDGE)})),
    ] {
        assert_each_pick_is_marked(
            "pattern",
            json!({
                "seeds": seeds,
                "layout": {"kind": kind, "value": layout},
                "instances": {"kind": "implicit", "value": []}
            }),
        );
    }
}

#[test]
fn surface_picks_are_marked() {
    let edge = json!({"curve": picks(EDGE)});
    for bounds in [
        tagged("profile", picks(FACE)),
        json!({"kind": "loops", "outer": [edge, edge], "inner": [[edge], [edge]]}),
    ] {
        assert_each_pick_is_marked(
            "patch",
            json!({"bounds": bounds, "passing": picks(EDGE), "output": {}}),
        );
    }
    assert_each_pick_is_marked("knit", json!({"elements": picks(FACE), "output": {}}));
    assert_each_pick_is_marked("extend", json!({"edges": picks(EDGE)}));
    assert_each_pick_is_marked(
        "boundary_fill",
        json!({"tools": picks(FACE), "cells": [picks(BODY)], "boolean": boolean()}),
    );
}

#[test]
fn datum_picks_are_marked() {
    for (kind, element) in [
        ("plane", through(FACE)),
        ("axis", through(EDGE)),
        ("frame", through(FACE)),
        ("points", json!([through(FACE), through(EDGE)])),
    ] {
        assert_each_pick_is_marked(
            "datum",
            json!({"element": {"kind": kind, "value": element}}),
        );
    }
}

#[test]
fn sheet_metal_picks_are_marked() {
    for (kind, value) in [
        (
            "apply_rule",
            json!({"rule": "f3d:model:sheet-metal-rule#1", "bodies": picks(BODY)}),
        ),
        ("wall", json!({"profile": picks(FACE)})),
        (
            "flange",
            json!({
                "edges": picks(EDGE),
                "height": {"kind": "up_to", "value": {"target": picks(FACE)}},
                "bend": {}
            }),
        ),
        (
            "hem",
            json!({"edges": picks(EDGE), "form": {"kind": "rolled", "value": {}}}),
        ),
        ("bend", json!({"line": picks(EDGE)})),
        ("unfold", json!({"fixed": picks(FACE)})),
    ] {
        assert_each_pick_is_marked(
            "sheet_metal",
            json!({"kind": {"kind": kind, "value": value}}),
        );
    }
}

#[test]
fn native_option_picks_are_marked() {
    assert_each_pick_is_marked(
        "native",
        json!({
            "kind": "f3d:Test",
            "native_options": {
                "f3d:one": {"kind": "selection", "value": picks(FACE)},
                "f3d:several": {"kind": "list", "value": [
                    {"kind": "ordered_selection", "value": picks(EDGE)},
                    {"kind": "list", "value": [{"kind": "selection", "value": picks(FACE)}]}
                ]}
            }
        }),
    );
}

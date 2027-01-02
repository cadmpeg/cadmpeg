// SPDX-License-Identifier: Apache-2.0
//! The points at which an Extrude ends.

use crate::design::scope_histories::ScopeHistories;
use cadmpeg_ir::ids::VertexId;
use cadmpeg_ir::scalar::FiniteReal;

use super::loft_sections::cube_topology_with_slots;
use super::*;
use crate::test_support::extrusion::prologue;
use cadmpeg_f3d_native::records::feature::datum_input::{
    DesignDatumEntity, DesignDatumEntityKind, DesignDatumInput,
};
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignExtrudeShownEnd;
use cadmpeg_f3d_native::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudeStart};
use cadmpeg_f3d_native::records::feature::scope::{DesignExtrudeScope, DesignScopePayloadMut};

fn resolved_end(limit: &str, slot: Option<i64>) -> (serde_json::Value, Vec<String>) {
    resolved_end_with(limit, slot, None)
}

/// As [`resolved_end`], where the end face of the Extrude shows the target that
/// the record `shown` names.
fn resolved_end_with(
    limit: &str,
    slot: Option<i64>,
    shown: Option<u32>,
) -> (serde_json::Value, Vec<String>) {
    let base = feature(
        "f3d:model:feature#base",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let mut scope = scope_at(DesignFeatureKind::Extrude, SCOPE);
    let DesignScopePayloadMut::Extrude(payload) = scope.payload_mut() else {
        panic!("an Extrude scope")
    };
    *payload = Some(DesignExtrudeScope {
        extrude_prologue: Some(prologue(
            DesignExtrudeExtent::OneSidedToFace,
            DesignExtrudeStart::ProfilePlane,
        )),
        extrude_shown_end: shown.map(|record_index| DesignExtrudeShownEnd {
            group_record_index: 200,
            record_index,
            height: FiniteReal::new(5.0).unwrap(),
        }),
        ..DesignExtrudeScope::default()
    });
    scope.datum_inputs = vec![DesignDatumInput {
        record_index: 201,
        entity: slot.map(|slot| DesignDatumEntity {
            state_id: 1,
            kind: DesignDatumEntityKind::Vertex,
            slot,
            brep_source: None,
            ranked: false,
        }),
        point_native_id: None,
        sketch_scope_record_index: None,
        position: None,
    }];
    let picks = cadmpeg_core::json!({
        "at": {"kind": "input"},
        "picks": {"kind": "named", "value": [{
            "target": {"kind": "native", "value": {}},
            "native": {"codec": "f3d", "value": {"kind": "integers", "value": [201]}}
        }]}
    });
    let value = if limit == "to_geometry" {
        cadmpeg_core::json!({"target": picks})
    } else {
        cadmpeg_core::json!({
            "inputs": [{
                "role": {"subject": "whole", "relation": {"kind": "coincident"}},
                "reference": {"kind": "picks", "value": picks}
            }],
            "after": [],
            "resolved_in": {}
        })
    };
    let extrude = feature(
        "f3d:model:feature#extrude",
        Some(&scope.id),
        json::from_value(cadmpeg_core::json!({
            "kind": "extrude",
            "value": {
                "profile": {"at": {"kind": "input"}, "picks": {"kind": "unread"}},
                "span": {
                    "kind": "between",
                    "start": {"kind": "at_origin"},
                    "end": {"kind": limit, "value": value}
                },
                "output": {}, "native_options": {}, "source_settings": {}
            }
        }))
        .unwrap(),
    );
    let base_id = base.id.clone();
    let (mut ir, definition) = base_ir(
        vec![base, extrude],
        Some((&base_id, cube_topology_with_slots())),
    );
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    let mut losses = Vec::new();
    resolve(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &ScopeHistories::default(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut Vec::new(),
        &mut losses,
    )
    .unwrap();
    let operation = json::to_value(&ir.design.features[1].definition.operation).unwrap();
    let losses = losses
        .into_iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureExtrudeLimitFaceUnresolved.kind())
        .map(|loss| loss.message)
        .collect();
    (operation["value"]["span"]["end"].clone(), losses)
}

#[test]
fn a_point_limit_resolves_to_its_vertex() {
    let (end, losses) = resolved_end("to_point", Some(46));
    let pick = &end["value"]["inputs"][0]["reference"]["value"]["picks"]["value"][0];
    let vertex = EntityRef::Vertex(VertexId::mint("f3d:brep:entity#46").unwrap());
    assert_eq!(
        pick["resolved"],
        json::to_value(vec![vertex]).unwrap(),
        "{end}"
    );
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn an_unresolved_vertex_target_names_its_reason() {
    for (limit, slot, reason) in [
        (
            "to_geometry",
            None,
            "its vertex recipe selects no vertex of the state before the feature",
        ),
        ("to_point", Some(99), "vertex slot 99 matches 0"),
    ] {
        let (_, losses) = resolved_end(limit, slot);
        let [message] = losses.as_slice() else {
            panic!("one loss: {losses:?}")
        };
        assert!(
            message.contains(&format!(
                "its span end pick 201 keeps its native identity: {reason}"
            )),
            "{message}"
        );
    }
}

/// The plane of the end face stands for the target, and the pick of the target
/// stays lost.
#[test]
fn a_target_that_the_end_face_shows_is_charged_as_unresolved() {
    for (shown, charged) in [(Some(201), 1), (Some(202), 0), (None, 0)] {
        let (_, losses) = resolved_end_with("to_plane", None, shown);
        assert_eq!(losses.len(), charged, "{shown:?} {losses:?}");
        for message in losses {
            assert!(
                message.contains("its span end pick 201 keeps its native identity"),
                "{message}"
            );
        }
    }
}

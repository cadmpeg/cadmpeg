// SPDX-License-Identifier: Apache-2.0
//! The own face of an Extrude limit recipe whose nodes bind a face of another
//! body.

use super::{bind, BoundFace};
use crate::design::extrude_travel::{TravelEnd, TravelSides, TravelStart};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::sketches::{Sketch, SketchFrame};
use crate::history::extrude_target::Inputs;
use crate::history::face_operand_history::{bind_face_operand_history_candidates, OwnNameFace};
use crate::loss::F3dLossCode;
use crate::test_support::extrusion::{distance, extrusion, travel};
use crate::test_support::history::{
    face_name_tag, linked_state, standard_prefix_operand, two_tetrahedra_topology,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::{
    AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalFaceSense, AsmHistoricalPlane,
    AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeFaceEncoding, DesignExtrudeFaceRole,
};
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossKind;
use std::collections::HashMap;
fn copied_body() -> (DesignFaceOperand, AsmHistoricalTopology) {
    let mut topology = two_tetrahedra_topology();
    let names = (0..4).map(|face| face_name_tag(100 + face, "copied", &[face, 9]));
    let copies = (0..4).map(|face| face_name_tag(104 + face, "copied", &[face]));
    topology.persistent_subentity_tags = names.chain(copies).collect();
    let mut operand = standard_prefix_operand();
    operand.recipe_references = operand
        .recipe_references
        .into_iter()
        .flat_map(|mut reference| {
            reference.token = "copied".into();
            let mut second = reference.clone();
            second.design_reference = 9;
            [reference, second]
        })
        .collect();
    (operand, topology)
}
const GROUP: &str = "f3d:test:group#20";
fn limit_group(usage: DesignExtrudeFaceRole) -> DesignConstructionOperandGroup {
    let mut group: DesignConstructionOperandGroup = json::from_value(cadmpeg_core::json!({
        "id": GROUP, "scope_record_index": 10, "scope_reference_ordinal": 2,
        "record_index": 20, "byte_offset": 0, "class_tag": "338",
        "role": 0x10_0000_0000_u64, "members": [21], "member_offsets": [0], "frame": {
            "member_count_offset": 0, "opaque_index": 1,
            "opaque_index_offset": 18, "opaque_scalar": 0.0,
            "opaque_scalar_offset": 22, "variant": false
        }, "role_offset": 0, "paired_class_tag": "261", "paired_byte_offset": 0
    }))
    .unwrap();
    group.operand_role = DesignConstructionOperandRole::ExtrudeFaces {
        encoding: DesignExtrudeFaceEncoding::Faces,
        usage,
    };
    group
}
fn from_face(offset: f64) -> (TravelStart, TravelSides) {
    let start = TravelStart::Faces {
        group: GROUP.into(),
        offset,
    };
    (start, TravelSides::One(distance(1.0)))
}
fn to_face(offset: f64) -> TravelEnd {
    TravelEnd::Faces {
        group: GROUP.into(),
        offset: Some(offset),
    }
}
fn plane(topology: &mut AsmHistoricalTopology, face: i64, z: f64) {
    inclined_plane(topology, face, z, Vector3::new(0.0, 0.0, 1.0));
}
fn inclined_plane(topology: &mut AsmHistoricalTopology, face: i64, z: f64, normal: Vector3) {
    let surface = face + 1000;
    topology.surfaces.push(surface);
    topology.face_surfaces.push(AsmHistoricalCarrierBinding {
        entity: face,
        carrier: surface,
    });
    topology.surface_planes.push(AsmHistoricalPlane {
        surface,
        origin: Point3::new(0.0, 0.0, z),
        normal,
    });
}
fn limit(
    travels: (TravelStart, TravelSides),
    [own, bound, cap]: [f64; 3],
    updated: &[i64],
    forward: Option<bool>,
) -> (Vec<i64>, Vec<LossKind>) {
    let (operand, mut topology) = copied_body();
    for (face, z) in [(100, own), (104, bound), (106, cap)] {
        plane(&mut topology, face, z);
        if let Some(forward) = forward {
            topology
                .face_senses
                .push(AsmHistoricalFaceSense { face, forward });
        }
    }
    limit_in(travels, (operand, topology), updated)
}
fn limit_in(
    travels: (TravelStart, TravelSides),
    recipe: (DesignFaceOperand, AsmHistoricalTopology),
    updated: &[i64],
) -> (Vec<i64>, Vec<LossKind>) {
    limit_after(travels, recipe, updated, &[])
}

fn limit_after(
    (start, sides): (TravelStart, TravelSides),
    (operand, topology): (DesignFaceOperand, AsmHistoricalTopology),
    updated: &[i64],
    earlier: &[i64],
) -> (Vec<i64>, Vec<LossKind>) {
    let usage = if matches!(start, TravelStart::Faces { .. }) {
        DesignExtrudeFaceRole::Start
    } else {
        DesignExtrudeFaceRole::Termination
    };
    let state = |state_id| {
        let mut state = linked_state(state_id, None);
        state.1 = Some(topology.clone());
        state.2 = updated
            .iter()
            .chain(&[106])
            .map(|&entity_ref| AsmEntityVersion {
                entity_ref,
                record_ref: state_id,
            })
            .collect();
        state
    };
    let mut states = [2, 1].map(state).to_vec();
    states.extend(earlier.iter().map(|id| linked_state(*id, None)));
    for (node_index, (state, ..)) in (0..).zip(&mut states) {
        state.node_index = node_index;
    }
    let history = crate::test_support::history::history("history".into(), 0, None, false, states);
    let scope = crate::test_support::history::history_scope(
        "f3d:test:scope#10",
        DesignFeatureKind::Extrude,
        10,
        Some(2),
        Some(1),
    );
    let group = limit_group(usage);
    let scope_histories = HashMap::from([(scope.id.clone(), history.id.clone())]);
    let mut operands = [operand];
    let losses = crate::test_support::with_decode_context(|ctx| {
        bind_face_operand_history_candidates(
            ctx,
            &mut operands,
            std::slice::from_ref(&scope),
            std::slice::from_ref(&group),
            &[],
            std::slice::from_ref(&history),
            &scope_histories,
        )
    })
    .unwrap();
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(operands[0].resolved_face_slots, [104]);

    let sketch = Sketch {
        id: SketchId::mint("f3d:test:sketch#180").unwrap(),
        name: None,
        visible: None,
        frame: SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    };
    let mut travel = travel(DesignExtrudeOperation::Join, sides);
    travel.start = start;
    let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone()));
    let mut own_names = Vec::new();
    let bound_faces = bind(
        &[extrusion(&scope, profile, travel)],
        &[sketch],
        &mut Inputs {
            groups: std::slice::from_ref(&group),
            places: &HashMap::new(),
            operands: &mut operands,
            own_names: &mut own_names,
            histories: std::slice::from_ref(&history),
            scope_histories: &scope_histories,
            linear_tolerance: 1.0e-8,
            angular_tolerance: 1.0e-9,
        },
    )
    .unwrap();
    let mut charged = OwnNameFace::charge(&own_names, &operands);
    charged.extend(BoundFace::charge(&bound_faces, &operands));
    let [operand] = operands;
    let mut replaced = operand.clone();
    replaced.resolved_face_slots = vec![107];
    assert!(BoundFace::charge(&bound_faces, &[replaced]).is_empty());
    let codes = charged.into_iter().map(|loss| loss.code).collect();
    (operand.resolved_face_slots, codes)
}
type Found = ([i64; 1], Option<F3dLossCode>);
const OWN: Found = ([100], Some(F3dLossCode::FeatureFaceRecipeOwnNameAssumed));
const BOUND: Found = ([104], None);
const ASSUMED: Found = (
    [104],
    Some(F3dLossCode::FeatureExtrudeFaceRecipeBoundFaceAssumed),
);
#[track_caller]
fn assert_limit((faces, codes): &(Vec<i64>, Vec<LossKind>), (face, code): Found) {
    let code = code.map(F3dLossCode::kind).into_iter().collect::<Vec<_>>();
    assert_eq!((&faces[..], codes), (&face[..], &code));
}
/// f3d.md §3.1: the offset of a target face parallel to the profile plane runs
/// along the outward normal of the face, whatever the travel direction.
#[test]
fn an_offset_end_across_the_travel_compares_the_cap_along_the_outward_normal() {
    for offset in [2.0, -2.0] {
        let one = || (TravelStart::ProfilePlane, TravelSides::One(to_face(offset)));
        for (forward, side) in [(true, 1.0), (false, -1.0)] {
            let [cap, opposite] = [5.0 + side * offset, 5.0 - side * offset];
            let own_cap = limit(one(), [5.0, 20.0, cap], &[], Some(forward));
            assert_limit(&own_cap, OWN);
            let bound_cap = limit(one(), [20.0, 5.0, cap], &[], Some(forward));
            assert_limit(&bound_cap, BOUND);
            for cap in [5.0, opposite] {
                let other = limit(one(), [5.0, 20.0, cap], &[], Some(forward));
                assert_limit(&other, ASSUMED);
            }
            let updated = limit(one(), [20.0, 5.0, opposite], &[100], Some(forward));
            assert_limit(&updated, OWN);
            let both = limit(one(), [20.0, 5.0, cap], &[100], Some(forward));
            assert_limit(&both, ASSUMED);
            let updates: [(&[i64], Found); 2] = [(&[100], OWN), (&[], ASSUMED)];
            for (updated, expected) in updates {
                let two = (
                    TravelStart::ProfilePlane,
                    TravelSides::Two(to_face(offset), distance(1.0)),
                );
                let found = limit(two, [5.0, 20.0, cap], updated, Some(forward));
                assert_limit(&found, expected);
            }
        }
        let unsettled = limit(one(), [5.0, 20.0, 5.0 + offset], &[], None);
        assert_limit(&unsettled, ASSUMED);
    }
}
/// The offset of an inclined face runs along the travel in one reading, and
/// along the outward normal of the face in the other (DR-461). The Extrude
/// changes the own face.
#[test]
fn an_offset_end_at_an_inclined_face_takes_the_own_face_where_both_directions_do() {
    let normal = Vector3::new(0.0, 0.6, 0.8);
    let one = || TravelSides::One(to_face(2.0));
    let two = || TravelSides::Two(to_face(2.0), distance(1.0));
    for (sides, cap, expected) in [
        (one(), 9.0, OWN),
        (one(), 22.5, ASSUMED),
        (one(), 22.0, ASSUMED),
        (two(), 9.0, ASSUMED),
    ] {
        let (operand, mut topology) = copied_body();
        for (face, z) in [(100, 5.0), (104, 20.0), (106, cap)] {
            inclined_plane(&mut topology, face, z, normal);
            topology.face_senses.push(AsmHistoricalFaceSense {
                face,
                forward: true,
            });
        }
        let travels = (TravelStart::ProfilePlane, sides);
        assert_limit(&limit_in(travels, (operand, topology), &[100]), expected);
    }
}

/// f3d.md §3.1: a one-sided Extrude travels to a parallel target plane for both
/// values of the direction reversal, also to one behind its start plane.
#[test]
fn a_cap_behind_the_start_supports_an_end() {
    let one = || (TravelStart::ProfilePlane, TravelSides::One(to_face(0.0)));
    for [behind, other] in [[-20.0, 5.0], [-20.0, -5.0]] {
        let own_cap = limit(one(), [behind, other, behind], &[], None);
        assert_limit(&own_cap, OWN);
        let bound_cap = limit(one(), [other, behind, behind], &[], None);
        assert_limit(&bound_cap, BOUND);
    }
    let offset = (TravelStart::Offset(3.0), TravelSides::One(to_face(0.0)));
    assert_limit(&limit(offset, [0.0, 20.0, 0.0], &[], None), OWN);
}

/// The chain of an Extrude ends at the preceding state (f3d.md §3.1), so an id
/// that two older states share leaves its changes known. The Extrude updates
/// the own face.
#[test]
fn a_repeated_id_behind_the_preceding_state_keeps_the_changes_known() {
    for earlier in [[8, 9], [9, 9]] {
        let (operand, mut topology) = copied_body();
        for (face, z) in [(100, 5.0), (104, 20.0), (106, 9.0)] {
            plane(&mut topology, face, z);
        }
        let found = limit_after(from_face(0.0), (operand, topology), &[100], &earlier);
        assert_limit(&found, OWN);
    }
}

#[test]
fn start_at_face_recovers_start_point_for_stored_cap_support() {
    const START_GROUP: &str = "f3d:test:group#30";
    let (operand, mut topology) = copied_body();
    topology.faces.push(200);
    for (face, z) in [(100, 5.0), (104, 20.0), (106, 5.0), (200, 0.0)] {
        plane(&mut topology, face, z);
    }
    let state = |state_id| {
        let mut state = linked_state(state_id, None);
        state.1 = Some(topology.clone());
        state.2 = vec![AsmEntityVersion {
            entity_ref: 106,
            record_ref: state_id,
        }];
        state
    };
    let mut states = [2, 1].map(state).to_vec();
    for (node_index, (state, ..)) in (0..).zip(&mut states) {
        state.node_index = node_index;
    }
    let history = crate::test_support::history::history("history".into(), 0, None, false, states);
    let scope = crate::test_support::history::history_scope(
        "f3d:test:scope#10",
        DesignFeatureKind::Extrude,
        10,
        Some(2),
        Some(1),
    );
    let end_group = limit_group(DesignExtrudeFaceRole::Termination);
    let mut start_group: DesignConstructionOperandGroup = json::from_value(cadmpeg_core::json!({
        "id": START_GROUP, "scope_record_index": 10, "scope_reference_ordinal": 1,
        "record_index": 30, "byte_offset": 0, "class_tag": "338",
        "role": 0x10_0000_0000_u64, "members": [31], "member_offsets": [0], "frame": {
            "member_count_offset": 0, "opaque_index": 1,
            "opaque_index_offset": 18, "opaque_scalar": 0.0,
            "opaque_scalar_offset": 22, "variant": false
        }, "role_offset": 0, "paired_class_tag": "261", "paired_byte_offset": 0
    }))
    .unwrap();
    start_group.operand_role = DesignConstructionOperandRole::ExtrudeFaces {
        encoding: DesignExtrudeFaceEncoding::Faces,
        usage: DesignExtrudeFaceRole::Start,
    };
    let mut start_operand = crate::design::test_support::bounded_face_operand_with(
        "f3d:test:operand#31",
        10,
        30,
        31,
        0,
        "f3d:test:recipe#34",
        &cadmpeg_core::json!({}),
    );
    start_operand.scope_reference_ordinal = 1;
    start_operand.resolved_face_slots = vec![200];

    let scope_histories = HashMap::from([(scope.id.clone(), history.id.clone())]);
    let mut operands = [operand, start_operand];
    let groups = [end_group, start_group];
    let losses = crate::test_support::with_decode_context(|ctx| {
        bind_face_operand_history_candidates(
            ctx,
            &mut operands[..1],
            std::slice::from_ref(&scope),
            &groups[..1],
            &[],
            std::slice::from_ref(&history),
            &scope_histories,
        )
    })
    .unwrap();
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(operands[0].resolved_face_slots, [104]);

    let sketch = Sketch {
        id: SketchId::mint("f3d:test:sketch#180").unwrap(),
        name: None,
        visible: None,
        frame: SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    };
    let mut travel = travel(DesignExtrudeOperation::Join, TravelSides::One(to_face(0.0)));
    travel.start = TravelStart::Faces {
        group: START_GROUP.into(),
        offset: 0.0,
    };
    let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone()));
    let mut own_names = Vec::new();
    let bound_faces = bind(
        &[extrusion(&scope, profile, travel)],
        &[sketch],
        &mut Inputs {
            groups: &groups,
            places: &HashMap::new(),
            operands: &mut operands,
            own_names: &mut own_names,
            histories: std::slice::from_ref(&history),
            scope_histories: &scope_histories,
            linear_tolerance: 1.0e-8,
            angular_tolerance: 1.0e-9,
        },
    )
    .unwrap();
    let mut charged = OwnNameFace::charge(&own_names, &operands);
    charged.extend(BoundFace::charge(&bound_faces, &operands));
    let codes = charged
        .into_iter()
        .map(|loss| loss.code)
        .collect::<Vec<_>>();
    assert_limit(&(operands[0].resolved_face_slots.clone(), codes), OWN);
}

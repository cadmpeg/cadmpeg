// SPDX-License-Identifier: Apache-2.0
//! The own face of an Extrude limit recipe whose nodes bind a face of another
//! body.

use super::{bind, BoundFace};
use crate::design::extrude_travel::{TravelEnd, TravelSides, TravelStart};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::sketches::{Sketch, SketchFrame};
use crate::history::binding_histories::BindingHistories;
use crate::history::extrude_target::Inputs;
use crate::history::face_operand_history::{bind_face_operand_history_candidates, OwnNameFace};
use crate::history_records::{
    AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalFaceSense, AsmHistoricalPlane,
    AsmHistoricalTopology,
};
use crate::loss::F3dLossCode;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use crate::records::topology::extrude_selection::{
    DesignExtrudeFaceEncoding, DesignExtrudeFaceRole,
};
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::extrusion::{distance, extrusion, travel};
use crate::test_support::history::{
    face_name_tag, linked_state, standard_prefix_operand, two_tetrahedra_topology, State,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossKind;
use std::collections::HashMap;

/// Two equal bodies of faces 100 to 103 and 104 to 107. A face of the first
/// body carries the names of Design references `n` and 9, and its copy in the
/// second body carries the name of `n`. The recipe names face 100 in full, and
/// its nodes bind a unique complete boundary on the copy, face 104, alone.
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

/// A start face at a stored offset, for a distance of 1.
fn from_face(offset: f64) -> (TravelStart, TravelSides) {
    let start = TravelStart::Faces {
        group: GROUP.into(),
        offset,
    };
    (start, TravelSides::One(distance(1.0)))
}

/// An end at a stored offset from a face.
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

/// [`limit_in`], where the own face 100 lies at `own`, the bound face 104 at
/// `bound`, and the cap 106 at `cap`. The outward normals point along the travel
/// where `forward`, and else against it. Without `forward`, the states do not
/// give them.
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

/// The face and the codes of the losses of the limit of an Extrude from a
/// sketch in the plane at 0 along its normal. The Extrude gives the cap 106 and
/// each face of `updated` another record.
fn limit_in(
    travels: (TravelStart, TravelSides),
    recipe: (DesignFaceOperand, AsmHistoricalTopology),
    updated: &[i64],
) -> (Vec<i64>, Vec<LossKind>) {
    limit_after(travels, recipe, updated, Vec::new())
}

/// [`limit_in`], where the state before the Extrude follows the states
/// `earlier`, newest first.
fn limit_after(
    (start, sides): (TravelStart, TravelSides),
    (operand, topology): (DesignFaceOperand, AsmHistoricalTopology),
    updated: &[i64],
    earlier: Vec<State>,
) -> (Vec<i64>, Vec<LossKind>) {
    let usage = if matches!(start, TravelStart::Faces { .. }) {
        DesignExtrudeFaceRole::Start
    } else {
        DesignExtrudeFaceRole::Termination
    };
    let state = |state_id, link| {
        let mut state = linked_state(state_id, link);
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
    let link = earlier.first().map(|(state, ..)| state.node_index);
    let mut states = vec![state(2, Some(1)), state(1, link)];
    states.extend(earlier);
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
            BindingHistories::Shared(std::slice::from_ref(&history)),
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
    );
    let mut charged = OwnNameFace::charge(&own_names, &operands);
    charged.extend(BoundFace::charge(&bound_faces, &operands));
    let [operand] = operands;
    // A later rule can select another face.
    let mut replaced = operand.clone();
    replaced.resolved_face_slots = vec![107];
    assert!(BoundFace::charge(&bound_faces, &[replaced]).is_empty());
    let codes = charged.into_iter().map(|loss| loss.code).collect();
    (operand.resolved_face_slots, codes)
}

/// The selected face and the code of its loss.
type Found = ([i64; 1], Option<F3dLossCode>);

/// The heights of the planes, the updated faces and the result of [`limit`].
type Case<'a> = ([f64; 3], &'a [i64], Found);

const OWN: Found = ([100], Some(F3dLossCode::FeatureFaceRecipeOwnNameAssumed));
const BOUND: Found = ([104], None);
/// The bound face, which the states do not support alone.
const ASSUMED: Found = (
    [104],
    Some(F3dLossCode::FeatureExtrudeFaceRecipeBoundFaceAssumed),
);

#[track_caller]
fn assert_limit((faces, codes): &(Vec<i64>, Vec<LossKind>), (face, code): Found) {
    let code = code.map(F3dLossCode::kind).into_iter().collect::<Vec<_>>();
    assert_eq!((&faces[..], codes), (&face[..], &code));
}

#[test]
fn an_offset_start_compares_the_cap_at_the_offset_on_both_sides() {
    for offset in [2.0, -2.0] {
        let start = || from_face(offset);
        let own_cap = limit(start(), [5.0, 20.0, 5.0 + offset], &[], Some(true));
        assert_limit(&own_cap, OWN);
        let bound_cap = limit(start(), [20.0, 5.0, 5.0 + offset], &[], Some(true));
        assert_limit(&bound_cap, BOUND);
        // A cap in the plane of the own face or on its other side is no
        // support for it.
        for cap in [5.0, 5.0 - offset] {
            let other = limit(start(), [5.0, 20.0, cap], &[], Some(true));
            assert_limit(&other, ASSUMED);
        }
        // The outward normal is not known, so the side is not settled.
        let unsettled = limit(start(), [5.0, 20.0, 5.0 + offset], &[], None);
        assert_limit(&unsettled, ASSUMED);
    }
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
            // The cap is no support for the bound face, and the Extrude changes
            // the own face.
            let updated = limit(one(), [20.0, 5.0, opposite], &[100], Some(forward));
            assert_limit(&updated, OWN);
            // The cap agrees with the bound face too.
            let both = limit(one(), [20.0, 5.0, cap], &[100], Some(forward));
            assert_limit(&both, ASSUMED);
            // The end of one of two sides has the same direction. Its cap is no
            // support for the own face.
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
        // The outward normal is not known.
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
    // The caps at 22.5 and 22 lie in the plane of the bound face, moved along
    // its normal and along the travel.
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

#[test]
fn an_end_with_an_unread_offset_keeps_the_bound_face() {
    let end = TravelEnd::Faces {
        group: GROUP.into(),
        offset: None,
    };
    let one = (TravelStart::ProfilePlane, TravelSides::One(end));
    let unread = limit(one, [5.0, 20.0, 5.0], &[100], Some(true));
    assert_limit(&unread, ASSUMED);
}

/// The bound face of the first row has no plane.
#[test]
fn a_bound_face_without_a_plane_stays() {
    for (bound, expected) in [(None, ASSUMED), (Some(20.0), OWN)] {
        let (operand, mut topology) = copied_body();
        plane(&mut topology, 100, 5.0);
        if let Some(z) = bound {
            plane(&mut topology, 104, z);
        }
        plane(&mut topology, 106, 9.0);
        let one = (TravelStart::ProfilePlane, TravelSides::One(to_face(0.0)));
        assert_limit(&limit_in(one, (operand, topology), &[100]), expected);
    }
}

/// A plane that is not across the travel can be that of a side wall.
#[test]
fn a_cap_in_an_inclined_plane_does_not_support_an_end() {
    for (normal, expected) in [
        (Vector3::new(0.0, 0.6, 0.8), ASSUMED),
        (Vector3::new(0.0, 1.0, 0.0), ASSUMED),
        (Vector3::new(0.0, 0.0, 1.0), OWN),
    ] {
        let (operand, mut topology) = copied_body();
        inclined_plane(&mut topology, 100, 5.0, normal);
        plane(&mut topology, 104, 20.0);
        inclined_plane(&mut topology, 106, 5.0, normal);
        let one = (TravelStart::ProfilePlane, TravelSides::One(to_face(0.0)));
        assert_limit(&limit_in(one, (operand, topology), &[]), expected);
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

#[test]
fn a_cap_at_the_start_does_not_support_an_end() {
    let one = (TravelStart::ProfilePlane, TravelSides::One(to_face(0.0)));
    assert_limit(&limit(one, [0.0, 20.0, 0.0], &[], None), ASSUMED);
}

#[test]
fn a_limit_without_a_state_that_supports_its_own_face_alone_keeps_the_bound_face() {
    let start = || from_face(0.0);
    let cases: [Case<'_>; 7] = [
        ([5.0, 20.0, 9.0], &[], ASSUMED),
        ([5.0, 5.0, 5.0], &[], ASSUMED),
        ([5.0, 20.0, 9.0], &[104], BOUND),
        ([5.0, 20.0, 9.0], &[100, 104], ASSUMED),
        ([5.0, 20.0, 20.0], &[100], ASSUMED),
        ([5.0, 20.0, 9.0], &[100], OWN),
        ([5.0, 20.0, 5.0], &[], OWN),
    ];
    for (planes, updated, expected) in cases {
        assert_limit(&limit(start(), planes, updated, Some(true)), expected);
    }
}

/// A state id that the history holds twice leaves the changes of the Extrude
/// open. The Extrude updates the own face.
#[test]
fn a_bound_face_without_known_state_changes_is_assumed() {
    for (ids, expected) in [([8, 9], OWN), ([9, 9], ASSUMED)] {
        let (operand, mut topology) = copied_body();
        for (face, z) in [(100, 5.0), (104, 20.0), (106, 9.0)] {
            plane(&mut topology, face, z);
        }
        let [mut newer, mut older] = [linked_state(ids[0], Some(51)), linked_state(ids[1], None)];
        newer.0.node_index = 50;
        older.0.node_index = 51;
        let found = limit_after(
            from_face(0.0),
            (operand, topology),
            &[100],
            vec![newer, older],
        );
        assert_limit(&found, expected);
    }
}

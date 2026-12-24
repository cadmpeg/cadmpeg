// SPDX-License-Identifier: Apache-2.0
//! The own face of an Extrude limit recipe whose nodes bind a face of another
//! body.

use super::bind;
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
    face_name_tag, standard_prefix_operand, two_tetrahedra_topology,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::{Point3, Vector3};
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
        offset,
    }
}

fn plane(topology: &mut AsmHistoricalTopology, face: i64, z: f64) {
    let surface = face + 1000;
    topology.surfaces.push(surface);
    topology.face_surfaces.push(AsmHistoricalCarrierBinding {
        entity: face,
        carrier: surface,
    });
    topology.surface_planes.push(AsmHistoricalPlane {
        surface,
        origin: Point3::new(0.0, 0.0, z),
        normal: Vector3::new(0.0, 0.0, 1.0),
    });
}

/// The face and the number of own-name losses of the limit of `travels`, an
/// Extrude from a sketch in the plane at 0 along its normal. The own face 100
/// lies at `own`, the bound face 104 at `bound`, and the cap 106 at `cap`. The
/// outward normals are the plane normals. The Extrude gives the cap and each
/// face of `updated` another record. Without `senses`, the states do not give
/// the outward normals.
fn limit(
    (start, sides): (TravelStart, TravelSides),
    [own, bound, cap]: [f64; 3],
    updated: &[i64],
    senses: bool,
) -> (Vec<i64>, usize) {
    let usage = if matches!(start, TravelStart::Faces { .. }) {
        DesignExtrudeFaceRole::Start
    } else {
        DesignExtrudeFaceRole::Termination
    };
    let (operand, mut topology) = copied_body();
    for (face, z) in [(100, own), (104, bound), (106, cap)] {
        plane(&mut topology, face, z);
        if senses {
            topology.face_senses.push(AsmHistoricalFaceSense {
                face,
                forward: true,
            });
        }
    }
    let state = |state_id, link| {
        let mut state = crate::test_support::history::linked_state(state_id, link);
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
    let history = crate::test_support::history::history(
        "history".into(),
        0,
        None,
        false,
        vec![state(2, Some(1)), state(1, None)],
    );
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
    bind(
        &[extrusion(&scope, profile, travel)],
        &[sketch],
        &mut Inputs {
            groups: std::slice::from_ref(&group),
            operands: &mut operands,
            own_names: &mut own_names,
            histories: std::slice::from_ref(&history),
            scope_histories: &scope_histories,
            linear_tolerance: 1.0e-8,
            angular_tolerance: 1.0e-9,
        },
    );
    let charged = OwnNameFace::charge(&own_names, &operands);
    let own_name = F3dLossCode::FeatureFaceRecipeOwnNameAssumed.kind();
    assert!(charged.iter().all(|loss| loss.code == own_name));
    let [operand] = operands;
    (operand.resolved_face_slots, charged.len())
}

/// The selected face and the number of losses.
type Found = ([i64; 1], usize);

/// The heights of the planes, the updated faces and the result of [`limit`].
type Case<'a> = ([f64; 3], &'a [i64], Found);

const OWN: Found = ([100], 1);
const BOUND: Found = ([104], 0);

#[track_caller]
fn assert_limit(found: &(Vec<i64>, usize), expected: Found) {
    assert_eq!((&found.0[..], found.1), (&expected.0[..], expected.1));
}

#[test]
fn an_offset_start_compares_the_cap_at_the_offset_on_both_sides() {
    for offset in [2.0, -2.0] {
        let start = || from_face(offset);
        let own_cap = limit(start(), [5.0, 20.0, 5.0 + offset], &[], true);
        assert_limit(&own_cap, OWN);
        let bound_cap = limit(start(), [20.0, 5.0, 5.0 + offset], &[], true);
        assert_limit(&bound_cap, BOUND);
        // A cap in the plane of the own face or on its other side is no
        // support for it.
        for cap in [5.0, 5.0 - offset] {
            let other = limit(start(), [5.0, 20.0, cap], &[], true);
            assert_limit(&other, BOUND);
        }
        // The outward normal is not known, so the side is not settled.
        let unsettled = limit(start(), [5.0, 20.0, 5.0 + offset], &[], false);
        assert_limit(&unsettled, BOUND);
    }
}

#[test]
fn an_offset_end_compares_the_cap_at_the_offset_along_the_travel() {
    for offset in [2.0, -2.0] {
        let one = || (TravelStart::ProfilePlane, TravelSides::One(to_face(offset)));
        let own_cap = limit(one(), [5.0, 20.0, 5.0 + offset], &[], false);
        assert_limit(&own_cap, OWN);
        let bound_cap = limit(one(), [20.0, 5.0, 5.0 + offset], &[], false);
        assert_limit(&bound_cap, BOUND);
        let other = limit(one(), [5.0, 20.0, 5.0], &[], false);
        assert_limit(&other, BOUND);
        // The records do not settle the direction of an offset on two sides.
        let two = (
            TravelStart::ProfilePlane,
            TravelSides::Two(to_face(offset), distance(1.0)),
        );
        let unsettled = limit(two, [5.0, 20.0, 5.0 + offset], &[100], false);
        assert_limit(&unsettled, BOUND);
    }
}

#[test]
fn a_cap_at_the_start_does_not_support_an_end() {
    let one = (TravelStart::ProfilePlane, TravelSides::One(to_face(0.0)));
    assert_limit(&limit(one, [0.0, 20.0, 0.0], &[], false), BOUND);
}

#[test]
fn a_limit_without_a_state_that_supports_its_own_face_alone_keeps_the_bound_face() {
    let start = || from_face(0.0);
    let cases: [Case<'_>; 7] = [
        ([5.0, 20.0, 9.0], &[], BOUND),
        ([5.0, 5.0, 5.0], &[], BOUND),
        ([5.0, 20.0, 9.0], &[104], BOUND),
        ([5.0, 20.0, 9.0], &[100, 104], BOUND),
        ([5.0, 20.0, 20.0], &[100], BOUND),
        ([5.0, 20.0, 9.0], &[100], OWN),
        ([5.0, 20.0, 5.0], &[], OWN),
    ];
    for (planes, updated, expected) in cases {
        assert_limit(&limit(start(), planes, updated, true), expected);
    }
}

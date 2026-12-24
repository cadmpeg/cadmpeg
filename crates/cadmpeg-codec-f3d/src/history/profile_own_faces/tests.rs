// SPDX-License-Identifier: Apache-2.0

use super::{bind, Inputs};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::history::face_operand_history::OwnNameFace;
use crate::history_records::{
    AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalPlane, AsmHistoricalTopology,
    AsmHistory,
};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::extrusion::new_body;
use crate::test_support::history::{
    bounded_face_member, changed_boundary_operand, delta_state, operand_group_wire,
    referencing_history_scope, tetrahedron_topology,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use std::collections::HashMap;

const GROUP: &str = "f3d:Design/BulkStream.dat:design-construction-operand-group#100";

fn group(members: &[u32]) -> DesignConstructionOperandGroup {
    let mut wire = operand_group_wire(GROUP, 42, members);
    wire["record_index"] = 100.into();
    wire["scope_reference_ordinal"] = 0.into();
    wire["class_tag"] = "308".into();
    wire["role"] = 279_172_874_240_u64.into();
    wire["extrude_role"] = "profile".into();
    wire["paired_byte_offset"] = 0.into();
    json::from_value(wire).unwrap()
}

/// The member `record` of [`group`], whose recipe has the names of face 100
/// and an earlier boundary of it.
fn member(record: u32, ordinal: u32) -> DesignFaceOperand {
    let recipe = changed_boundary_operand();
    let mut member = bounded_face_member(100, record, ordinal);
    member.recipe_prefix_bytes = recipe.recipe_prefix_bytes;
    member.recipe_references = recipe.recipe_references;
    member.recipe_program = recipe.recipe_program;
    member.recipe_nodes = recipe.recipe_nodes;
    member.resolved_face_slots.clear();
    member
}

/// The states 1 and 2, where state 1 holds `preceding`.
fn history(preceding: AsmHistoricalTopology) -> AsmHistory {
    let state = |state_id: i64, topology, next_ref| {
        let state = AsmDeltaState {
            next_ref,
            ..delta_state(
                format!("f3d:history:state#{state_id}"),
                "f3d:history",
                state_id,
            )
        };
        (state, Some(topology), Vec::new())
    };
    crate::test_support::history::history(
        "f3d:history".into(),
        0,
        None,
        false,
        vec![
            state(1, preceding, None),
            state(2, AsmHistoricalTopology::default(), Some(1)),
        ],
    )
}

/// The tetrahedron with face 100 on a plane.
fn planar() -> AsmHistoricalTopology {
    let mut topology = tetrahedron_topology();
    topology.face_surfaces.push(AsmHistoricalCarrierBinding {
        entity: 100,
        carrier: 900,
    });
    topology.surface_planes.push(AsmHistoricalPlane {
        surface: 900,
        origin: Point3::new(0.0, 0.0, 0.0),
        normal: Vector3::new(0.0, 0.0, 1.0),
    });
    topology
}

struct Bound {
    profile: ProfileRef,
    inferred: bool,
    faces: Vec<Vec<i64>>,
    named: Vec<OwnNameFace>,
    losses: usize,
}

/// The profile of an Extrude of the group of `operands` after `preceding`,
/// beside a note that keeps the group native and one of another group.
fn bound(preceding: AsmHistoricalTopology, mut operands: Vec<DesignFaceOperand>) -> Bound {
    let records = operands
        .iter()
        .map(DesignFaceOperand::record_index)
        .collect::<Vec<_>>();
    let mut references = vec![100];
    references.extend(&records);
    let scope = referencing_history_scope(
        "f3d:Design/BulkStream.dat:design-parameter-scope#42",
        DesignFeatureKind::Extrude,
        42,
        2,
        1,
        references,
    );
    let history = history(preceding);
    let mut extrusion = new_body(
        &scope,
        ProfileRef::Planar(PlanarProfileRef::Native(GROUP.into())),
    );
    let mut named = Vec::new();
    let note = |group: &str| -> LossNote {
        F3dLossCode::FeatureExtrudeProfileFaceSetDisputed.note(format!(
            "Extrude profile group {group} stays native: a cap cannot be read."
        ))
    };
    let mut losses = vec![note(GROUP), note("another")];
    crate::test_support::with_decode_context(|ctx| {
        bind(
            ctx,
            std::slice::from_mut(&mut extrusion),
            &mut Inputs {
                groups: &[group(&records)],
                operands: &mut operands,
                own_names: &mut named,
                histories: std::slice::from_ref(&history),
                scope_histories: &HashMap::new(),
            },
            &mut losses,
        )
    })
    .unwrap();
    Bound {
        profile: extrusion.profile,
        inferred: extrusion.inferred,
        faces: operands
            .into_iter()
            .map(|operand| operand.resolved_face_slots)
            .collect(),
        named,
        losses: losses.len(),
    }
}

fn is_native(bound: &Bound) -> bool {
    matches!(
        bound.profile,
        ProfileRef::Planar(PlanarProfileRef::Native(_))
    ) && !bound.inferred
}

#[test]
fn a_profile_member_takes_the_face_that_its_recipe_names() {
    let bound = bound(planar(), vec![member(110, 0)]);
    assert_eq!(
        bound.profile,
        ProfileRef::Planar(
            PlanarProfileRef::historical_faces(1, vec![100], vec![GROUP.into()]).unwrap()
        )
    );
    assert!(bound.inferred);
    assert_eq!(bound.faces, [[100]]);
    let [own] = bound.named.as_slice() else {
        panic!("one named face")
    };
    assert_eq!(own.face, 100);
    assert_eq!(bound.losses, 1, "the group no longer stays native");
}

#[test]
fn a_group_with_a_member_without_a_named_face_stays_native() {
    let mut unnamed = member(111, 1);
    unnamed.recipe_references[0].candidate_faces.clear();
    let bound = bound(planar(), vec![member(110, 0), unnamed]);
    assert!(is_native(&bound));
    assert_eq!(bound.faces, [vec![100], Vec::new()]);
    assert_eq!(bound.losses, 2);
}

#[test]
fn a_face_that_two_members_name_or_that_has_no_plane_is_not_selected() {
    let twice = bound(planar(), vec![member(110, 0), member(111, 1)]);
    assert!(is_native(&twice));
    assert_eq!(twice.faces, [Vec::<i64>::new(), Vec::new()]);

    let curved = bound(tetrahedron_topology(), vec![member(110, 0)]);
    assert!(is_native(&curved));
    assert_eq!(curved.faces, [Vec::<i64>::new()]);
    assert!(curved.named.is_empty());
}

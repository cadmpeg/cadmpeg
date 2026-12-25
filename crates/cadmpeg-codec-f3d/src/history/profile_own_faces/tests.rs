// SPDX-License-Identifier: Apache-2.0

use super::{bind, Inputs};
use crate::design::extrude_travel::TravelStart;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::history::face_operand_history::{FaceNames, OwnNameFace};
use crate::history_records::{
    AsmDeltaState, AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalPlane,
    AsmHistoricalTopology, AsmHistory,
};
use crate::ids::brep_face_id;
use crate::loss::F3dLossCode;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::extrusion::new_body;
use crate::test_support::history::{
    bounded_face_member, changed_boundary_operand, delta_state, face_name_tag, operand_group_wire,
    referencing_history_scope, standard_prefix_operand, tetrahedron_topology,
    two_tetrahedra_topology,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{HashMap, HashSet};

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

/// An operation between two topologies.
struct Case {
    preceding: AsmHistoricalTopology,
    current: AsmHistoricalTopology,
    /// The faces of both topologies whose records the operation replaces.
    updated: Vec<i64>,
    /// Whether the transition states another face set.
    contradicted: bool,
    operation: DesignExtrudeOperation,
    start: TravelStart,
}

impl Case {
    /// The Join from the profile plane that deletes each face of `preceding`.
    fn of(preceding: AsmHistoricalTopology) -> Self {
        Self {
            preceding,
            current: AsmHistoricalTopology::default(),
            updated: Vec::new(),
            contradicted: false,
            operation: DesignExtrudeOperation::Join,
            start: TravelStart::ProfilePlane,
        }
    }

    /// The operation that deletes `deleted` of the faces of `preceding`.
    fn deleting(preceding: AsmHistoricalTopology, deleted: &[i64]) -> Self {
        let mut current = preceding.clone();
        current.faces.retain(|face| !deleted.contains(face));
        Self {
            current,
            ..Self::of(preceding)
        }
    }
}

/// The states 1 and 2 before and after the operation of `case`.
fn history(case: Case) -> AsmHistory {
    let state = |state_id: i64, topology, next_ref| {
        let state = AsmDeltaState {
            next_ref,
            ..delta_state(
                format!("f3d:history:state#{state_id}"),
                "f3d:history",
                state_id,
            )
        };
        let versions = case
            .updated
            .iter()
            .map(|&entity_ref| AsmEntityVersion {
                entity_ref,
                record_ref: state_id,
            })
            .collect::<Vec<_>>();
        (state, Some(topology), versions)
    };
    crate::test_support::history::history(
        "f3d:history".into(),
        0,
        None,
        false,
        vec![
            state(1, case.preceding, None),
            state(2, case.current, Some(1)),
        ],
    )
}

/// `topology` with each face of `faces` on the plane at its height.
fn on_planes(mut topology: AsmHistoricalTopology, faces: &[(i64, f64)]) -> AsmHistoricalTopology {
    for &(face, height) in faces {
        let surface = face + 800;
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: face,
            carrier: surface,
        });
        topology.surface_planes.push(AsmHistoricalPlane {
            surface,
            origin: Point3::new(0.0, 0.0, height),
            normal: Vector3::new(0.0, 0.0, 1.0),
        });
    }
    topology
}

/// The tetrahedron with face 100 on a plane.
fn planar() -> AsmHistoricalTopology {
    on_planes(tetrahedron_topology(), &[(100, 0.0)])
}

struct Bound {
    profile: ProfileRef,
    inferred: bool,
    faces: Vec<Vec<i64>>,
    named: Vec<OwnNameFace>,
    losses: Vec<LossNote>,
}

/// The profile of an Extrude of the group of `operands` with the operation of
/// `case`, beside a note that keeps the group native and one of another group.
fn bound(case: Case, mut operands: Vec<DesignFaceOperand>) -> Bound {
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
    let contradicted = case
        .contradicted
        .then(|| GROUP.to_owned())
        .into_iter()
        .collect::<HashSet<_>>();
    let (operation, start) = (case.operation, case.start.clone());
    let history = history(case);
    let mut extrusion = new_body(
        &scope,
        ProfileRef::Planar(PlanarProfileRef::Native(GROUP.into())),
    );
    extrusion.travel.operation = operation;
    extrusion.travel.start = start;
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
                contradicted: &contradicted,
                linear_tolerance: 1e-6,
                angular_tolerance: 1e-9,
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
        losses,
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
    let bound = bound(Case::of(planar()), vec![member(110, 0)]);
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
    assert_eq!((own.face, own.names), (100, FaceNames::FirstOperand));
    assert_eq!(bound.losses.len(), 1, "the group no longer stays native");
}

#[test]
fn a_profile_member_named_by_an_earlier_feature_takes_the_face_that_the_operation_replaces() {
    let mut operand = member(110, 0);
    operand.recipe_references = standard_prefix_operand().recipe_references;
    for reference in &mut operand.recipe_references {
        reference.design_reference = -5;
    }
    let named = |case| bound(case, vec![operand.clone()]);

    for case in [Case::of(planar()), Case::deleting(planar(), &[])] {
        let bound = named(case);
        assert!(!is_native(&bound));
        assert_eq!(bound.faces, [[100]]);
        assert_eq!(bound.named.len(), 1);
        assert_eq!(bound.named[0].names, FaceNames::EarlierFeatures);
        assert_eq!(bound.losses.len(), 1);
    }

    // The Join deletes another face and keeps face 100.
    let kept = named(Case::deleting(planar(), &[101]));
    assert!(is_native(&kept));
    assert_eq!(kept.faces, [Vec::<i64>::new()]);

    let curved = named(Case::of(tetrahedron_topology()));
    assert!(is_native(&curved));
}

#[test]
fn a_group_with_a_member_without_a_named_face_stays_native() {
    let mut unnamed = member(111, 1);
    unnamed.recipe_references[0].candidate_faces.clear();
    let bound = bound(Case::of(planar()), vec![member(110, 0), unnamed]);
    assert!(is_native(&bound));
    assert_eq!(bound.faces, [vec![100], Vec::new()]);
    assert_eq!(bound.losses.len(), 2);
}

#[test]
fn a_face_that_two_members_name_or_that_has_no_plane_is_not_selected() {
    let twice = bound(Case::of(planar()), vec![member(110, 0), member(111, 1)]);
    assert!(is_native(&twice));
    assert_eq!(twice.faces, [Vec::<i64>::new(), Vec::new()]);

    let curved = bound(Case::of(tetrahedron_topology()), vec![member(110, 0)]);
    assert!(is_native(&curved));
    assert_eq!(curved.faces, [Vec::<i64>::new()]);
    assert!(curved.named.is_empty());
}

#[test]
fn of_the_pieces_of_a_split_face_the_one_that_a_join_or_a_cut_deletes_is_selected() {
    // Faces 100, 101 and 103 repeat the stored name; face 100 binds more nodes.
    let pieces = [100, 101, 103];
    let mut topology = on_planes(tetrahedron_topology(), &pieces.map(|face| (face, 0.0)));
    topology.persistent_subentity_tags = pieces
        .map(|face| face_name_tag(face, "face0", &[0]))
        .to_vec()
        .into();
    let mut operand = member(110, 0);
    operand.recipe_references[0].candidate_faces = pieces.map(brep_face_id).to_vec();
    let selected_by = |operation, start: TravelStart, deleted: &[i64], updated: &[i64]| {
        let case = Case {
            updated: updated.to_vec(),
            operation,
            start,
            ..Case::deleting(topology.clone(), deleted)
        };
        let bound = bound(case, vec![operand.clone()]);
        assert_eq!(is_native(&bound), bound.faces[0].is_empty());
        bound.faces[0].clone()
    };
    let selected = |deleted: &[i64], updated: &[i64]| {
        let start = TravelStart::ProfilePlane;
        selected_by(DesignExtrudeOperation::Join, start, deleted, updated)
    };
    assert_eq!(selected(&[101], &[]), [101]);
    assert_eq!(selected(&[101], &[100]), [101], "face 100 is only revised");
    assert_eq!(selected(&[], &[101]), [100], "face 101 is only revised");
    assert_eq!(selected(&[100, 101], &[]), [100]);
    assert_eq!(selected(&[], &[]), [100], "the operation keeps each piece");
    assert_eq!(selected(&[102], &[]), [100], "face 102 has another name");
    assert_eq!(selected(&[101], &[103]), [101]);
    assert!(selected(&[101, 103], &[]).is_empty());

    for (operation, start, face) in [
        (DesignExtrudeOperation::Cut, TravelStart::ProfilePlane, 101),
        (
            DesignExtrudeOperation::Intersect,
            TravelStart::ProfilePlane,
            100,
        ),
        (
            DesignExtrudeOperation::NewBody,
            TravelStart::ProfilePlane,
            100,
        ),
        (DesignExtrudeOperation::Join, TravelStart::Offset(1.0), 100),
    ] {
        assert_eq!(
            selected_by(operation, start.clone(), &[101], &[]),
            [face],
            "{operation:?} {start:?}"
        );
    }
}

#[test]
fn a_deleted_face_without_the_complete_name_does_not_replace_the_named_face() {
    let mut topology = on_planes(tetrahedron_topology(), &[(100, 0.0), (101, 0.0)]);
    let mut operand = member(110, 0);
    operand.recipe_references[0].candidate_faces = vec![brep_face_id(100), brep_face_id(101)];
    let selected = |topology: &AsmHistoricalTopology| {
        let case = Case::deleting(topology.clone(), &[101]);
        bound(case, vec![operand.clone()]).faces[0].clone()
    };
    assert_eq!(selected(&topology), [100]);
    topology.persistent_subentity_tags = vec![face_name_tag(100, "face0", &[0])].into();
    assert_eq!(selected(&topology), [100]);
}

#[test]
fn a_named_face_apart_from_the_faces_of_another_prefix_operand_is_not_selected() {
    let selected = |neighbor: i64| {
        let mut operand = member(110, 0);
        operand.recipe_references[1].candidate_faces = vec![brep_face_id(neighbor)];
        let topology = on_planes(two_tetrahedra_topology(), &[(100, 0.0)]);
        bound(Case::of(topology), vec![operand])
    };
    assert_eq!(selected(101).faces, [[100]]);
    let apart = selected(105);
    assert!(is_native(&apart));
    assert_eq!(apart.faces, [Vec::<i64>::new()]);
    assert!(apart.named.is_empty());
}

#[test]
fn the_faces_of_a_group_lie_on_one_plane() {
    let bound_at = |height: f64| {
        let mut second = member(111, 1);
        second.recipe_references[0].candidate_faces = vec![brep_face_id(101)];
        second.recipe_references[1].candidate_faces = vec![brep_face_id(100)];
        let topology = on_planes(tetrahedron_topology(), &[(100, 0.0), (101, height)]);
        bound(Case::of(topology), vec![member(110, 0), second])
    };
    let level = bound_at(0.0);
    assert!(!is_native(&level));
    assert_eq!(level.faces, [[100], [101]]);

    let stepped = bound_at(1.0);
    assert!(is_native(&stepped));
    assert_eq!(stepped.faces, [Vec::<i64>::new(), Vec::new()]);
    assert!(stepped.named.is_empty());
    assert_eq!(stepped.losses.len(), 2);
}

#[test]
fn a_transition_that_states_another_face_set_keeps_its_note() {
    let bound = bound(
        Case {
            contradicted: true,
            ..Case::of(planar())
        },
        vec![member(110, 0)],
    );
    assert!(!is_native(&bound));
    let [own, other] = bound.losses.as_slice() else {
        panic!("two notes: {:?}", bound.losses)
    };
    assert_eq!(
        own.message,
        format!(
            "Extrude profile group {GROUP} takes the faces [100] that the recipes of its members name: a cap cannot be read."
        )
    );
    assert!(other.message.contains("another stays native:"));
}

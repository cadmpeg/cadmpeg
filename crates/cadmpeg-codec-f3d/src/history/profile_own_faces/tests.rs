// SPDX-License-Identifier: Apache-2.0

use super::{bind, Inputs};
use crate::design::extrude_travel::TravelStart;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::scope_histories::ScopeHistories;
use crate::history::face_operand_history::{FaceNames, OwnNameFace};
use crate::loss::F3dLossCode;
use crate::test_support::extrusion::new_body;
use crate::test_support::history::{
    bounded_face_member, changed_boundary_operand, delta_state, face_name_tag, operand_group_wire,
    referencing_history_scope, standard_prefix_operand, tetrahedron_topology,
    two_tetrahedra_topology,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalPlane,
    AsmHistoricalTopology, AsmHistory,
};
use cadmpeg_f3d_native::ids::brep_face_id;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use std::collections::HashSet;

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

struct Case {
    preceding: AsmHistoricalTopology,
    current: AsmHistoricalTopology,
    updated: Vec<i64>,
    contradicted: bool,
    operation: DesignExtrudeOperation,
    start: TravelStart,
}

impl Case {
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

    fn deleting(preceding: AsmHistoricalTopology, deleted: &[i64]) -> Self {
        let mut current = preceding.clone();
        current.faces.retain(|face| !deleted.contains(face));
        Self {
            current,
            ..Self::of(preceding)
        }
    }
}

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
        F3dLossCode::FeatureExtrudeProfileFaceSetDisputed
            .note(format!(
                "Extrude profile group {group} stays native: a cap cannot be read."
            ))
            .about(group)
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
                scope_histories: &ScopeHistories::default(),
                contradicted: &contradicted,
                linear_tolerance: 1e-6,
                angular_tolerance: 1e-9,
                state_indexes: &crate::history::state_index::StateIndexStore::default(),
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
fn of_the_pieces_of_a_split_face_the_one_that_a_join_or_a_cut_deletes_is_selected() {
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
fn a_deleted_face_with_every_name_needs_no_vertex_of_a_changed_neighbour() {
    let mut topology = on_planes(two_tetrahedra_topology(), &[(100, 0.0)]);
    topology.persistent_subentity_tags = vec![face_name_tag(100, "face0", &[0])].into();
    let mut operand = member(110, 0);
    operand.recipe_references[1].candidate_faces = vec![brep_face_id(104)];
    let selected = |operand: &DesignFaceOperand, start: TravelStart, deleted: &[i64]| {
        let case = Case {
            start,
            ..Case::deleting(topology.clone(), deleted)
        };
        bound(case, vec![operand.clone()]).faces[0].clone()
    };
    let plane = TravelStart::ProfilePlane;
    assert_eq!(selected(&operand, plane.clone(), &[100]), [100]);
    assert!(selected(&operand, plane.clone(), &[101]).is_empty());
    assert!(selected(&operand, TravelStart::Offset(1.0), &[100]).is_empty());

    let mut two_faces = operand.clone();
    two_faces.recipe_references[0]
        .candidate_faces
        .push(brep_face_id(102));
    assert!(selected(&two_faces, plane.clone(), &[100]).is_empty());

    let mut two_names = operand;
    for reference in &mut two_names.recipe_references {
        reference.operand_offset = Some(reference.token_offset);
    }
    let mut second = two_names.recipe_references[0].clone();
    second.token = "other".into();
    second.token_offset = 50;
    second.candidate_faces.clear();
    two_names.recipe_references.insert(1, second);
    assert!(selected(&two_names, plane, &[100]).is_empty());
}

#[test]
fn a_member_whose_nodes_do_not_read_takes_the_deleted_face_with_its_names() {
    let selected = |tagged: &[i64], start: TravelStart, deleted: &[i64]| {
        let mut topology = on_planes(tetrahedron_topology(), &[(100, 0.0), (101, 0.0)]);
        topology.persistent_subentity_tags = tagged
            .iter()
            .map(|&face| face_name_tag(face, "face0", &[0]))
            .collect();
        let mut operand = member(110, 0);
        operand.recipe_nodes.clear();
        let case = Case {
            start,
            ..Case::deleting(topology, deleted)
        };
        let bound = bound(case, vec![operand]);
        assert_eq!(is_native(&bound), bound.faces[0].is_empty());
        bound.faces[0].clone()
    };
    let plane = TravelStart::ProfilePlane;
    assert_eq!(selected(&[100], plane.clone(), &[100]), [100]);
    assert!(selected(&[100], plane.clone(), &[101]).is_empty());
    assert!(selected(&[100, 101], plane.clone(), &[100]).is_empty());
    assert!(selected(&[103], plane, &[103]).is_empty(), "no plane");
    assert!(selected(&[100], TravelStart::Offset(1.0), &[100]).is_empty());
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
fn members_with_the_same_names_take_all_the_faces_that_repeat_them() {
    let taken = |heights: [f64; 2], records: &[u32], own: Option<i64>| {
        let faces = [(100, heights[0]), (101, heights[1])];
        let mut topology = on_planes(tetrahedron_topology(), &faces);
        topology.persistent_subentity_tags = [100, 101]
            .map(|face| face_name_tag(face, "face0", &[0]))
            .to_vec()
            .into();
        let mut members = (0..)
            .zip(records)
            .map(|(ordinal, record)| {
                let mut member = member(*record, ordinal);
                member.recipe_nodes.pop();
                member
            })
            .collect::<Vec<_>>();
        if let Some(face) = own {
            members[0].resolved_face_slots = vec![face];
        }
        bound(Case::of(topology), members)
    };
    let order = F3dLossCode::FeatureExtrudeProfileFaceOrderAssumed.kind();
    for (own, faces) in [(None, [[100], [101]]), (Some(101), [[101], [100]])] {
        let bound = taken([0.0, 0.0], &[110, 111], own);
        assert!(!is_native(&bound));
        assert_eq!(bound.faces, faces);
        assert!(bound.losses.iter().any(|loss| loss.code == order));
    }
    for (heights, records) in [
        ([0.0, 1.0], &[110, 111][..]),
        ([0.0, 0.0], &[110, 111, 112]),
        ([0.0, 0.0], &[110]),
    ] {
        let bound = taken(heights, records, None);
        assert!(is_native(&bound), "{heights:?} {records:?}");
        assert!(bound.faces.iter().all(Vec::is_empty));
    }
}

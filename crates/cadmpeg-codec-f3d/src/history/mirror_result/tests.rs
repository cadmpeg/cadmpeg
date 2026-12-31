// SPDX-License-Identifier: Apache-2.0
//! The plane of a Mirror from the plane faces that it adds.

use super::plane;
use crate::design::scope_histories::HistoryDraft;
use crate::history::selection::{
    finish_mirror_selection_planes, prepare_mirror_selection_planes, visit_mirror_face_plane_job,
    MirrorFacePlaneOutcome,
};
use crate::loss::F3dLossCode;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalPlane, AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use cadmpeg_ir::math::{Point3, Vector3};

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];

/// A plane face: its slot, and its plane as a distance along a unit normal.
type PlaneFace = (i64, f64, [f64; 3]);

/// Faces 1 and 2 are the planes x = 0 and y = 0. Faces 3 to 5 are a corner of
/// the seed.
const BEFORE: [PlaneFace; 5] = [
    (1, 0.0, X),
    (2, 0.0, Y),
    (3, 3.0, X),
    (4, 1.0, Y),
    (5, 2.0, Z),
];

/// The corner of the seed, reflected in x = 0.
const ADDED: [PlaneFace; 3] = [(13, -3.0, X), (14, 1.0, Y), (15, 2.0, Z)];

fn topology(faces: &[PlaneFace]) -> AsmHistoricalTopology {
    AsmHistoricalTopology {
        faces: faces.iter().map(|face| face.0).collect::<Vec<_>>().into(),
        face_surfaces: faces
            .iter()
            .map(|face| AsmHistoricalCarrierBinding {
                entity: face.0,
                carrier: 100 + face.0,
            })
            .collect::<Vec<_>>()
            .into(),
        surface_planes: faces
            .iter()
            .map(|&(face, distance, [x, y, z])| AsmHistoricalPlane {
                surface: 100 + face,
                origin: Point3::new(distance * x, distance * y, distance * z),
                normal: Vector3::new(x, y, z),
            })
            .collect::<Vec<_>>()
            .into(),
        ..Default::default()
    }
}

/// The normal of the plane that the faces `added` to `before` select among
/// `named`.
fn selected(named: &[i64], before: &[PlaneFace], added: &[PlaneFace]) -> Option<Vector3> {
    let after = [before, added].concat();
    let work = cadmpeg_core::decode::WorkBudget::new(
        crate::history::face_recipe::MAX_FACE_RECIPE_MATCH_WORK,
    );
    plane(named, &topology(before), &topology(&after), &work)
        .unwrap()
        .map(|plane| plane.normal)
}

#[test]
fn every_added_plane_face_selects_the_plane_among_the_named_ones() {
    let along_x = Some(Vector3::new(1.0, 0.0, 0.0));
    assert_eq!(selected(&[1, 2], &BEFORE, &ADDED), along_x);
    assert_eq!(selected(&[2, 1], &BEFORE, &ADDED), along_x);
    assert_eq!(selected(&[2], &BEFORE, &ADDED), None);
    // One added face without a source refuses the plane.
    let other = [&ADDED[..], &[(16, -7.0, X)]].concat();
    assert_eq!(selected(&[1, 2], &BEFORE, &other), None);
}

#[test]
fn added_plane_faces_that_do_not_meet_in_a_point_select_no_plane() {
    assert_eq!(selected(&[1, 2], &BEFORE, &[]), None);
    assert_eq!(selected(&[1, 2], &BEFORE, &ADDED[..1]), None);
    assert_eq!(selected(&[1, 2], &BEFORE, &ADDED[..2]), None);
    let parallel = [ADDED[0], ADDED[2], (16, 2.0, Z)];
    assert_eq!(selected(&[1, 2], &BEFORE, &parallel), None);
}

#[test]
fn two_named_planes_that_fit_select_none() {
    // With a face at x = -3 and one at y = -1, both planes map every added face
    // onto a face of the state before.
    let symmetric = [&BEFORE[..], &[(6, -3.0, X), (7, -1.0, Y)]].concat();
    assert_eq!(selected(&[1, 2], &symmetric, &ADDED), None);
    assert!(selected(&[1], &symmetric, &ADDED).is_some());
    // Two faces of one plane are one candidate.
    let twice = [&BEFORE[..], &[(8, 0.0, X)]].concat();
    assert!(selected(&[1, 8], &twice, &ADDED).is_some());
}

/// The normal of the mirror plane and the losses of a Mirror whose plane recipe
/// names `faces`.
fn bound(faces: &[i64]) -> (Option<Vector3>, Vec<cadmpeg_ir::report::loss::LossKind>) {
    let mut scope = crate::test_support::history::history_scope(
        "f3d:Design/BulkStream.dat:scope#42",
        DesignFeatureKind::Mirror,
        42,
        Some(2),
        Some(1),
    );
    let DesignScopePayloadMut::Mirror(slot) = scope.payload_mut() else {
        panic!("mirror scope")
    };
    *slot = Some(
        json::from_value(cadmpeg_core::json!({
            "count": 2, "count_record_index": 11, "count_offset": 0,
            "seed_group_record_index": 20, "plane_group_record_index": 30,
            "plane_selection_record_index": 40
        }))
        .unwrap(),
    );
    let group = json::from_value(cadmpeg_core::json!({
        "id": "f3d:Design/BulkStream.dat:group#30", "scope_record_index": 42,
        "scope_reference_ordinal": 0, "record_index": 30, "byte_offset": 0,
        "class_tag": "282", "members": [40], "member_offsets": [0],
        "frame": {"member_count_offset": 0, "opaque_index": 1,
            "opaque_index_offset": 18, "opaque_scalar": 0.0,
            "opaque_scalar_offset": 22, "variant": false},
        "role": 21_474_836_480u64, "role_offset": 0,
        "paired_class_tag": "261", "paired_byte_offset": 0
    }))
    .unwrap();
    let operand = json::from_value(cadmpeg_core::json!({
        "id": "f3d:Design/BulkStream.dat:design-face-operand#40",
        "scope_record_index": 42, "scope_reference_ordinal": 5,
        "group_record_index": 30, "group_member_ordinal": 0,
        "record_index": 40, "byte_offset": 0, "class_tag": "276",
        "paired_byte_offset": 16, "paired_class_tag": "262",
        "recipe_record_index": 43, "recipe_record_byte_offset": 32,
        "recipe_id": "f3d:Design/BulkStream.dat:construction-recipe#43",
        "recipe_prefix_offset": 43, "recipe_prefix_bytes": "",
        "recipe_references": [], "recipe_kind": "face",
        "recipe_program_offset": 0, "recipe_program": [0, -1],
        "recipe_node_offsets": [], "recipe_nodes": [],
        "preceding_candidate_faces": faces
            .iter()
            .map(|face| format!("f3d:brep:entity#{face}"))
            .collect::<Vec<_>>(),
        "next_record_index": 44, "next_byte_offset": 160
    }))
    .unwrap();
    let state = |state_id: i64, faces: &[PlaneFace]| {
        (
            AsmDeltaState {
                id: format!("history:state#{state_id}"),
                parent: "history".into(),
                byte_offset: 0,
                state_id,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref: (state_id == 2).then_some(1),
                node_index: state_id,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(topology(faces)),
            Vec::new(),
        )
    };
    let history = crate::test_support::history::history(
        "history".into(),
        0,
        None,
        false,
        vec![
            state(2, &[&BEFORE[..], &ADDED[..]].concat()),
            state(1, &BEFORE),
        ],
    );
    let inputs = crate::history::selection::MirrorSelectionInputs {
        groups: &[group],
        operands: &[],
        face_operands: &[operand],
        identities: &[],
        histories: std::slice::from_ref(&history),
        scope_histories: &HistoryDraft::default(),
        design_types: &[],
    };
    let (plan, jobs) = prepare_mirror_selection_planes(std::slice::from_mut(&mut scope), &inputs);
    let batches = crate::history::binding_histories::visit_histories_with_topology(
        inputs.histories,
        jobs,
        true,
        |all, h, _s, topology, group, out: &mut Vec<MirrorFacePlaneOutcome>| {
            for job in group {
                out.push(visit_mirror_face_plane_job(&all[h], topology, &job));
            }
        },
    );
    let losses = finish_mirror_selection_planes(
        plan,
        batches.into_iter().flatten(),
        std::slice::from_mut(&mut scope),
        inputs.operands,
        inputs.identities,
        (inputs.histories, inputs.scope_histories),
    );
    let plane = scope.mirror_construction().unwrap().plane;
    (
        plane.map(|plane| plane.normal().into()),
        losses.into_iter().map(|loss| loss.code).collect(),
    )
}

#[test]
fn a_mirror_plane_from_the_result_is_charged() {
    let assumed = F3dLossCode::FeatureMirrorPlaneResultAssumed.kind();
    let along_x = Some(Vector3::new(1.0, 0.0, 0.0));
    assert_eq!(bound(&[1, 2]), (along_x, vec![assumed]));
    assert_eq!(bound(&[1]), (along_x, Vec::new()));
    assert_eq!(bound(&[2, 3]), (None, Vec::new()));
}

#[test]
fn exhausted_work_budget_reports_err_instead_of_none() {
    let after = [&BEFORE[..], &ADDED[..]].concat();
    let result = plane(
        &[1, 2],
        &topology(&BEFORE),
        &topology(&after),
        &cadmpeg_core::decode::WorkBudget::new(1),
    );
    assert!(matches!(result, Err(cadmpeg_core::decode::BudgetExhausted)));
}

// SPDX-License-Identifier: Apache-2.0
//! The fallback face of an Extrude bounded-face operand and its recipe lanes.

use std::collections::HashMap;

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::report::loss::LossNote;

use crate::history::binding_histories::BindingHistories;
use crate::history::face_operand_history::bind_face_operand_history_candidates;
use crate::history_records::{
    AsmDeltaState, AsmEntityVersion, AsmHistoricalPersistentSubentityTag, AsmHistory,
};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::history::{bounded_face_operand, box_topology, recipe_operand_reference};

const OPERAND: &str = "f3d:Design/BulkStream.dat:design-face-operand#110";

fn face(slot: i64) -> FaceId {
    FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap()
}

fn scope(kind: DesignFeatureKind) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#42",
        kind,
        42,
    );
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = Some(1);
            draft.reference_members = {
                let values: Vec<u32> = vec![100, 110];
                let offsets = (0..values.len())
                    .map(|ordinal| 14 + 11 * u64_from_index(ordinal))
                    .collect();
                crate::records::identity::ReferenceRun::from_columns(
                    values,
                    offsets,
                    "reference_members",
                )
                .unwrap()
            };
            draft.reference_count_offset = *draft.reference_members.offsets().next().unwrap() - 5;
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

/// The token that names a lane's faces in the fixture topology.
fn token(faces: &[i64]) -> String {
    faces
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("-")
}

/// A bounded-face operand with one recipe operand per lane whose only
/// unreferenced candidate is the bottom face 40 of the box.
fn operand(lanes: &[&[i64]]) -> DesignFaceOperand {
    let mut operand = bounded_face_operand(
        lanes
            .iter()
            .zip(0..)
            .map(|(faces, ordinal)| recipe_operand_reference(ordinal, &token(faces), 300, faces))
            .collect(),
    );
    operand.candidate_faces = [10, 20, 40].into_iter().map(face).collect();
    operand.unreferenced_candidate_faces = vec![face(40)];
    operand
}

/// Two box states whose faces carry the tags that bind `lanes`; the second
/// state revises the records of the `updated` faces.
fn history(lanes: &[&[i64]], updated: &[i64]) -> AsmHistory {
    let mut topology = box_topology();
    for faces in lanes {
        for face in *faces {
            topology
                .persistent_subentity_tags
                .push(AsmHistoricalPersistentSubentityTag {
                    entity_kind: AsmHistoricalEntityKind::Face,
                    entity_ref: *face,
                    selector: 1,
                    token: token(faces),
                    token_integer: 0,
                    design_references: vec![300],
                    ordinal: 0,
                });
        }
    }
    topology
        .persistent_subentity_tags
        .sort_by_key(|tag| tag.entity_ref);
    let versions = |state_id: i64| -> Vec<AsmEntityVersion> {
        [10, 20, 30, 40, 50]
            .into_iter()
            .map(|entity_ref| AsmEntityVersion {
                entity_ref,
                record_ref: if state_id == 2 && updated.contains(&entity_ref) {
                    entity_ref + 1000
                } else {
                    entity_ref
                },
            })
            .collect()
    };
    let state = |state_id, next_ref| {
        (
            AsmDeltaState {
                id: format!("f3d:history:state#{state_id}"),
                parent: "f3d:history".into(),
                byte_offset: 0,
                state_id,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref,
                node_index: state_id,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(topology.clone()),
            versions(state_id),
        )
    };
    crate::test_support::history::history(
        "f3d:history".into(),
        0,
        None,
        false,
        vec![state(1, None), state(2, Some(1))],
    )
}

fn bind(kind: DesignFeatureKind, lanes: &[&[i64]]) -> (Vec<i64>, Vec<LossNote>) {
    let mut operands = vec![operand(lanes)];
    let history = history(lanes, &[]);
    let losses = crate::test_support::with_decode_context(|ctx| {
        bind_face_operand_history_candidates(
            ctx,
            &mut operands,
            &[scope(kind)],
            &[],
            &[],
            BindingHistories::Shared(std::slice::from_ref(&history)),
            &HashMap::new(),
        )
    })
    .unwrap();
    (operands[0].resolved_face_slots.clone(), losses)
}

#[test]
fn an_extrude_fallback_face_apart_from_a_recipe_operand_is_dropped() {
    let (slots, losses) = bind(DesignFeatureKind::Extrude, &[&[20], &[10]]);
    assert!(slots.is_empty());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        F3dLossCode::FeatureFaceOperandFallbackContradicted.kind()
    );
    assert!(losses[0].message.contains(OPERAND));
}

#[test]
fn an_extrude_fallback_face_that_touches_every_lane_is_kept() {
    let (slots, losses) = bind(DesignFeatureKind::Extrude, &[&[20], &[30]]);
    assert_eq!(slots, [40]);
    assert!(losses.is_empty());
}

#[test]
fn a_fallback_face_outside_an_extrude_is_kept() {
    let (slots, losses) = bind(DesignFeatureKind::Draft, &[&[20], &[10]]);
    assert_eq!(slots, [40]);
    assert!(losses.is_empty());
}

#[test]
fn a_face_recipe_fallback_is_kept() {
    // A face recipe takes its candidates from its references: 40 and 10.
    let lanes: &[&[i64]] = &[&[40], &[10]];
    let mut operands = vec![operand(lanes)];
    operands[0].recipe_kind = crate::records::recipes::ConstructionRecipeKind::Face;
    let history = history(lanes, &[40]);
    let losses = crate::test_support::with_decode_context(|ctx| {
        bind_face_operand_history_candidates(
            ctx,
            &mut operands,
            &[scope(DesignFeatureKind::Extrude)],
            &[],
            &[],
            BindingHistories::Shared(std::slice::from_ref(&history)),
            &HashMap::new(),
        )
    })
    .unwrap();
    assert_eq!(operands[0].resolved_face_slots, [40]);
    assert!(losses.is_empty());
}

fn selected_start_group() -> crate::records::topology::construction::DesignConstructionOperandGroup
{
    use crate::records::topology::construction::{
        DesignConstructionOperandGroup, DesignConstructionOperandGroupDraft,
        DesignConstructionOperandGroupFrame, DesignConstructionOperandGroupFrameDraft,
        DesignConstructionOperandRole,
    };
    use crate::records::topology::extrude_selection::{
        DesignExtrudeFaceEncoding, DesignExtrudeFaceRole,
    };
    DesignConstructionOperandGroup::try_from(DesignConstructionOperandGroupDraft {
        id: "f3d:Design/BulkStream.dat:operand-group#100".into(),
        scope_record_index: 42,
        scope_reference_ordinal: 0,
        record_index: 100,
        byte_offset: 1000,
        class_tag: "297".to_owned().try_into().unwrap(),
        members: vec![crate::records::identity::Located {
            value: 110,
            offset: 1010,
        }],
        lost_edge_references: Vec::new(),
        frame: DesignConstructionOperandGroupFrame::try_from(
            DesignConstructionOperandGroupFrameDraft {
                member_count_offset: 1008,
                auxiliary_records: Vec::new(),
                auxiliary_paths: Vec::new(),
                trailing_records: Vec::new(),
                trailing_transforms: Vec::new(),
                trailing_dual_transforms: Vec::new(),
                trailing_flags: Vec::new(),
                opaque_index: 1,
                opaque_index_offset: 1048,
                opaque_scalar: 0.0,
                opaque_scalar_offset: 1052,
                variant: false,
                closing_flag: false,
            },
        )
        .unwrap(),
        operand_role: DesignConstructionOperandRole::ExtrudeFaces {
            encoding: DesignExtrudeFaceEncoding::SelectedStart,
            usage: DesignExtrudeFaceRole::Start,
        },
        role_offset: 1030,
        paired_class_tag: "259".to_owned().try_into().unwrap(),
        paired_byte_offset: 1100,
    })
    .unwrap()
}

fn bind_selected_start(
    context: &[i64],
    role: crate::records::topology::extrude_selection::DesignExtrudeFaceRole,
) -> (DesignFaceOperand, Vec<LossNote>) {
    use crate::records::topology::extrude_selection::DesignExtrudeFaceEncoding;
    bind_start_encoding(context, role, DesignExtrudeFaceEncoding::SelectedStart)
}

fn bind_start_encoding(
    context: &[i64],
    role: crate::records::topology::extrude_selection::DesignExtrudeFaceRole,
    encoding: crate::records::topology::extrude_selection::DesignExtrudeFaceEncoding,
) -> (DesignFaceOperand, Vec<LossNote>) {
    use crate::records::topology::construction::DesignConstructionOperandRole;
    let mut group = selected_start_group();
    group.operand_role = DesignConstructionOperandRole::ExtrudeFaces {
        encoding,
        usage: role,
    };
    let lanes = [context, &[10]];
    let mut operand = operand(&lanes);
    operand.recipe_references[1].selector = 2;
    operand.alternate_selector_candidate_faces = vec![face(10)];
    let recipe = crate::records::recipes::ConstructionRecipe {
        id: operand.recipe_id.clone(),
        byte_offset: 0,
        kind: crate::records::recipes::ConstructionRecipeKind::BoundedFace,
        design: None,
        recipe_index: 0,
        record_index: Some(crate::records::identity::RecordedValue {
            value: 300,
            offset: 0,
        }),
    };
    let mut history = history(&lanes, &[]);
    for ordinal in 0..history.states().len() {
        crate::test_support::history::edit(&mut history, ordinal, |topology, _| {
            topology.face_surfaces = vec![
                crate::history_records::AsmHistoricalCarrierBinding {
                    entity: 10,
                    carrier: 110,
                },
                crate::history_records::AsmHistoricalCarrierBinding {
                    entity: 20,
                    carrier: 120,
                },
            ]
            .into();
        });
    }
    let mut bound = [operand];
    let losses = crate::test_support::with_decode_context(|ctx| {
        bind_face_operand_history_candidates(
            ctx,
            &mut bound,
            &[scope(DesignFeatureKind::Extrude)],
            std::slice::from_ref(&group),
            std::slice::from_ref(&recipe),
            BindingHistories::Shared(std::slice::from_ref(&history)),
            &HashMap::new(),
        )
    })
    .unwrap();
    let [bound] = bound;
    (bound, losses)
}

#[test]
fn selected_start_keeps_its_unique_alternate_selector_after_other_proofs() {
    use crate::records::topology::extrude_selection::DesignExtrudeFaceRole;
    let (start, losses) = bind_selected_start(&[10, 20], DesignExtrudeFaceRole::Start);
    assert!(losses.is_empty());
    assert_eq!(start.alternate_selector_candidate_faces, [face(10)]);
    assert_eq!(start.preceding_candidate_faces, [face(10)]);
    assert_eq!(start.resolved_face_slots, [10]);
    let (termination, _) = bind_selected_start(&[10, 20], DesignExtrudeFaceRole::Termination);
    assert!(termination.alternate_selector_candidate_faces.is_empty());
    assert!(termination.resolved_face_slots.is_empty());
}

#[test]
fn selected_start_keeps_a_face_already_bound_by_history() {
    use crate::records::topology::extrude_selection::DesignExtrudeFaceRole;
    let (start, losses) = bind_selected_start(&[20], DesignExtrudeFaceRole::Start);
    assert!(losses.is_empty());
    assert!(start.alternate_selector_candidate_faces.is_empty());
    assert_eq!(start.resolved_face_slots, [20]);
}

#[test]
fn standard_face_group_start_stays_native() {
    use crate::records::topology::extrude_selection::{
        DesignExtrudeFaceEncoding, DesignExtrudeFaceRole,
    };
    let (start, losses) = bind_start_encoding(
        &[10, 20],
        DesignExtrudeFaceRole::Start,
        DesignExtrudeFaceEncoding::Faces,
    );
    assert!(losses.is_empty());
    assert!(start.alternate_selector_candidate_faces.is_empty());
    assert!(start.resolved_face_slots.is_empty());
}

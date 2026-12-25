// SPDX-License-Identifier: Apache-2.0

use super::inferred_history_losses;
use crate::history_records::{
    AsmDeltaState, AsmHistoricalBodyDesignLink, AsmHistoricalTopology, AsmHistory,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::RecordedValue;
use crate::records::recipes::{
    ConstructionRecipe, ConstructionRecipeDesign, ConstructionRecipeKind,
    ConstructionRecipeSelector,
};
use crate::records::topology::body_recipe::{
    DesignBodyRecipeOperand, DesignBodyRecipeOperandDraft, DesignBodyRecipeReference,
    DesignOperandOwner,
};
use crate::test_support::history::history_scope;
use crate::test_support::history::State;
use cadmpeg_ir::ids::FaceId;
const STREAM: &str = "f3d:Design/BulkStream.dat";

fn state(history: &str, state_id: i64, previous_state_id: Option<i64>) -> State {
    (
        AsmDeltaState {
            next_ref: previous_state_id,
            ..crate::test_support::history::delta_state(
                format!("{history}:asm-delta-state#{state_id}"),
                history,
                state_id,
            )
        },
        Some(AsmHistoricalTopology::default()),
        Vec::new(),
    )
}
/// The history of `source` whose states store the body links `links`.
fn linked_history(source: &str, links: &[AsmHistoricalBodyDesignLink]) -> AsmHistory {
    let id = format!("f3d:asset/Breps.BlobParts/BREP.{source}.smbh:asm-history#1");
    crate::test_support::history::history(
        id.clone(),
        0,
        None,
        false,
        [(9, Some(2)), (2, None)]
            .map(|(state_id, previous)| {
                let mut state = state(&id, state_id, previous);
                state.1 = Some(AsmHistoricalTopology {
                    bodies: links.iter().map(|link| link.body).collect(),
                    body_design_links: links.to_vec().into(),
                    ..AsmHistoricalTopology::default()
                });
                state
            })
            .into(),
    )
}
fn operand(faces: &[&str]) -> DesignBodyRecipeOperand {
    DesignBodyRecipeOperand::try_new(DesignBodyRecipeOperandDraft {
        id: format!("{STREAM}:design-body-recipe-operand#120"),
        scope_record_index: 100,
        owner: DesignOperandOwner::ScopeReference {
            scope_reference_ordinal: 0,
        },
        record_index: 120,
        byte_offset: 0,
        class_tag: crate::records::references::DesignClassTag::try_from("300".to_owned()).unwrap(),
        asset_id: crate::records::mesh::DesignRelaxedGuidText::try_from(
            "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".to_owned(),
        )
        .unwrap(),
        asset_id_offset: 56,
        context_id: crate::records::mesh::DesignRelaxedGuidText::try_from(
            "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e".to_owned(),
        )
        .unwrap(),
        context_id_offset: 132,
        selector_tail: None,
        references: vec![DesignBodyRecipeReference {
            design_reference: 1,
            design_reference_offset: 25,
            form: 4,
            form_offset: 33,
            candidate_faces: faces
                .iter()
                .map(|face| FaceId::mint(*face).unwrap())
                .collect(),
            preceding_candidate_faces: Vec::new(),
            preceding_body_slots: Vec::new(),
        }],
        nested_record_index: 123,
        nested_record_index_offset: 38,
        recipe_id: format!("{STREAM}:construction-recipe#1"),
        resolved_face_slot: None,
        resolved_body_state_id: None,
        resolved_body_slot: None,
        resolved_body_face_slots: Vec::new(),
        next_record_index: 124,
        next_byte_offset: 256,
    })
    .unwrap()
}
/// The scope that owns the state pair `2 -> 9`.
fn scope() -> DesignParameterScope {
    history_scope(
        &format!("{STREAM}:design-parameter-scope#100"),
        DesignFeatureKind::ReverseNormal,
        100,
        Some(9),
        Some(2),
    )
}
#[test]
fn a_body_link_in_the_history_of_the_candidate_faces_proves_that_history() {
    let operands = [operand(&["f3d:brep/second.smbh/brep:entity#1"])];
    let scopes = [scope()];
    let recipe = ConstructionRecipe {
        id: format!("{STREAM}:construction-recipe#1"),
        byte_offset: 0,
        kind: ConstructionRecipeKind::Body,
        design: Some(ConstructionRecipeDesign {
            id: RecordedValue {
                value: "2036".into(),
                offset: 0,
            },
            selector: Some(ConstructionRecipeSelector {
                value: 8,
                byte_offset: 0,
            }),
        }),
        recipe_index: 0,
        record_index: None,
    };
    let link = |length_assumed| {
        vec![AsmHistoricalBodyDesignLink {
            body: 7,
            design_id: "2036".into(),
            design_reference: 8,
            length_assumed,
        }]
    };
    let charged = |first: &[_], second: &[_]| {
        let histories = [
            linked_history("first", first),
            linked_history("second", second),
        ];
        let recipes = std::slice::from_ref(&recipe);
        !inferred_history_losses(&operands, recipes, &scopes, &histories).is_empty()
    };
    assert!(!charged(&[], &link(false)));
    // The link names a body of the other history, or of both of them.
    assert!(charged(&link(false), &[]));
    assert!(charged(&link(false), &link(false)));
    assert!(charged(&[], &link(true)));
}

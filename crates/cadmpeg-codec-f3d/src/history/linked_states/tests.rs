// SPDX-License-Identifier: Apache-2.0

use super::inferred_history_losses;
use crate::test_support::history::State;
use crate::test_support::history::{component_context, history_scope};
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalBodyDesignLink, AsmHistoricalTopology, AsmHistory,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::RecordedValue;
use cadmpeg_f3d_native::records::recipes::{
    ConstructionRecipe, ConstructionRecipeDesign, ConstructionRecipeKind,
    ConstructionRecipeSelector,
};
use cadmpeg_f3d_native::records::topology::body_recipe::{
    DesignBodyRecipeOperand, DesignBodyRecipeOperandDraft, DesignBodyRecipeReference,
};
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
        class_tag: "300".to_owned().try_into().unwrap(),
        references: vec![DesignBodyRecipeReference {
            candidate_faces: faces
                .iter()
                .map(|face| FaceId::mint(*face).unwrap())
                .collect(),
            ..crate::design::test_support::body_recipe_reference(1, 4)
        }],
        recipe_id: format!("{STREAM}:construction-recipe#1"),
        next_byte_offset: 256,
        ..crate::design::test_support::body_recipe_operand_draft(STREAM, 100, 120)
    })
    .unwrap()
}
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
            earlier: Vec::new(),
        }]
    };
    let contexts = [component_context(
        STREAM,
        operands[0].context_id.as_str(),
        "BREP.second.smbh",
    )];
    let charged_in = |naming_spaces: &[_], first: &[_], second: &[_]| {
        let histories = [
            linked_history("first", first),
            linked_history("second", second),
        ];
        let recipes = std::slice::from_ref(&recipe);
        !inferred_history_losses(&operands, recipes, &scopes, naming_spaces, &histories).is_empty()
    };
    let charged = |first: &[_], second: &[_]| charged_in(&[], first, second);
    assert!(!charged(&[], &link(false)));
    assert!(charged(&link(false), &[]));
    assert!(charged(&link(false), &link(false)));
    assert!(charged(&[], &link(true)));
    assert!(!charged_in(&contexts, &link(false), &[]));
}

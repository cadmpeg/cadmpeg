// SPDX-License-Identifier: Apache-2.0
//! The faces that a simple recipe names as the tool of a `Split`.

use super::super::{bind_historical_face_operand_candidates, FaceOperandTransition};
use crate::history::fallback_face::Withdrawals;
use crate::loss::F3dLossCode;
use crate::test_support::history::{
    cut_history, face_name_tag, face_operand_21, tetrahedron_topology, unlocated_recipe_reference,
};
use cadmpeg_f3d_native::history_records::HeldTopologies;
use cadmpeg_f3d_native::records::dimensions::DesignRecipeReference;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind;

/// The last reference of the name, which is the own reference of the recipe.
const OWN: i32 = 9;

/// Faces with the Design references of the name that each carries.
type Named<'a> = &'a [(i64, &'a [i64])];

/// The faces that a recipe with one name of the references 7 and `OWN` selects
/// when the faces of `named` carry a name with these references, and the
/// messages of its losses.
fn tool_faces(named: Named<'_>) -> (Vec<i64>, Vec<String>) {
    let mut previous = tetrahedron_topology();
    for (face, references) in named {
        previous
            .persistent_subentity_tags
            .push(face_name_tag(*face, "2", references));
    }
    let history = cut_history(previous.clone(), previous.clone());
    let mut operand = face_operand_21(1, &[0, -1]);
    operand.recipe_kind = ConstructionRecipeKind::Face;
    operand.recipe_references = [7, i64::from(OWN)]
        .map(|reference| DesignRecipeReference {
            operand_offset: Some(1),
            token_offset: 5,
            ..unlocated_recipe_reference(1, "2", reference, &[])
        })
        .to_vec();
    let recipe = operand.recipe_id.clone();
    let scope =
        DesignParameterScope::try_empty("f3d:test:scope#10", DesignFeatureKind::Split, 10).unwrap();
    let histories = Vec::new();
    let mut withdrawals = Withdrawals::default();
    let state_index = crate::history::state_index::StateIndex::new(std::sync::Arc::new(previous));
    bind_historical_face_operand_candidates(
        &mut operand,
        &FaceOperandTransition {
            scope: &scope,
            history: &history,
            state: &history.states()[0],
            previous: &history.states()[1],
            topology: state_index.topology(),
            held: &HeldTopologies::new(&histories),
        },
        &[],
        &std::iter::once((recipe.as_str(), OWN)).collect(),
        &state_index,
        &mut crate::history::topology_cache::TopologyQueryCache::default(),
        &mut withdrawals,
    )
    .unwrap();
    let own_name = F3dLossCode::FeatureFaceRecipeOwnNameAssumed.kind();
    let losses = withdrawals.losses.into_iter().map(|loss| {
        assert_eq!(loss.code, own_name, "{}", loss.message);
        loss.message
    });
    (operand.resolved_face_slots, losses.collect())
}

/// f3d.md: of the faces with the own reference, a Split takes the ones that
/// repeat every name, and the dropped faces are charged.
#[test]
fn the_faces_that_repeat_every_name_are_the_tool_of_a_split_and_the_others_are_charged() {
    let (faces, losses) = tool_faces(&[(100, &[8, 9]), (101, &[7, 9]), (103, &[7, 8, 9])]);
    assert_eq!(faces, [101]);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert!(
        loss.contains("f3d:test:face-operand#21")
            && loss.contains("of its recipe: 101.")
            && loss.contains("of the recipe: 100, 103."),
        "{loss}"
    );
    let (faces, losses) = tool_faces(&[(100, &[7, 9]), (101, &[8, 9]), (103, &[7, 9])]);
    assert_eq!(faces, [100, 103]);
    assert_eq!(losses.len(), 1);
}

/// f3d.md: when no face repeats every name, the tool is the whole set, and a
/// set of several faces is charged.
#[test]
fn a_split_tool_whose_names_no_face_repeats_keeps_its_faces_and_charges_several() {
    let (faces, losses) = tool_faces(&[(100, &[8, 9]), (103, &[7, 8, 9])]);
    assert_eq!(faces, [100, 103]);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert!(
        loss.contains("f3d:test:face-operand#21")
            && loss.contains("none of them repeats every name")
            && loss.contains(": 100, 103."),
        "{loss}"
    );
    assert_eq!(tool_faces(&[(101, &[9])]), (vec![101], Vec::new()));
}

#[test]
fn a_split_tool_whose_faces_all_repeat_every_name_charges_nothing() {
    assert_eq!(
        tool_faces(&[(100, &[7, 9]), (101, &[7, 9]), (103, &[7, 9])]),
        (vec![100, 101, 103], Vec::new())
    );
    assert_eq!(tool_faces(&[(101, &[7, 9])]), (vec![101], Vec::new()));
}

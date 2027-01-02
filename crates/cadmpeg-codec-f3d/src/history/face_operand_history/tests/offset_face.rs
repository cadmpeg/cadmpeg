// SPDX-License-Identifier: Apache-2.0
//! The faces that a counted recipe names for an operation that keeps them,
//! where a node of the recipe has no read structure.

use super::super::{bind_historical_face_operand_candidates, FaceOperandTransition, OwnNameFace};
use crate::history::fallback_face::Withdrawals;
use crate::loss::F3dLossCode;
use crate::test_support::history::{
    cut_history, face_name_tag, face_operand_21, recipe_operand_reference, tetrahedron_topology,
};
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::HeldTopologies;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

/// The faces that a member of an operation of this `kind` selects by one name
/// of the references 7 and 9, when the faces of `named` carry that name with
/// these references, and the codes of its losses.
fn faces(
    kind: DesignFeatureKind,
    named: &[(i64, &[i64])],
) -> (Vec<i64>, Vec<cadmpeg_ir::report::loss::LossKind>) {
    let mut previous = tetrahedron_topology();
    for (face, references) in named {
        previous
            .persistent_subentity_tags
            .push(face_name_tag(*face, "2", references));
    }
    let histories = [cut_history(previous.clone(), previous.clone())];
    let [history] = &histories;
    // The program states three nodes, and none of them is read.
    let mut operand = face_operand_21(1, &[0, -1, 3]);
    let mut prefix = vec![0; 10];
    for word in [1_u32, 3, 1] {
        prefix.extend_from_slice(&word.to_le_bytes());
    }
    operand.recipe_prefix_bytes = prefix.into();
    operand.recipe_references = [7, 9]
        .map(|reference| recipe_operand_reference(1, "2", reference, &[]))
        .to_vec();
    let scope = DesignParameterScope::try_empty("f3d:test:scope#10", kind, 10).unwrap();
    let mut withdrawals = Withdrawals::default();
    let state_index = crate::history::state_index::StateIndex::new(std::sync::Arc::new(previous));
    bind_historical_face_operand_candidates(
        &mut operand,
        &FaceOperandTransition {
            scope: &scope,
            history,
            state: &history.states()[0],
            previous: &history.states()[1],
            topology: state_index.topology(),
            held: &HeldTopologies::new(&histories),
        },
        &[],
        &FastMap::default(),
        &state_index,
        &mut crate::history::topology_cache::TopologyQueryCache::default(),
        &mut withdrawals,
    )
    .unwrap();
    let named = OwnNameFace::charge(&withdrawals.own_names, std::slice::from_ref(&operand));
    let losses = withdrawals.losses.into_iter().chain(named);
    let codes = losses.map(|loss| loss.code).collect();
    (operand.resolved_face_slots, codes)
}

/// f3d.md: the source face is the one face that repeats every name in full.
#[test]
fn an_offset_copies_the_face_that_repeats_every_name_of_a_recipe_with_an_unread_node() {
    let one: &[(i64, &[i64])] = &[(100, &[9]), (101, &[7, 9]), (103, &[7, 8, 9])];
    let two: &[(i64, &[i64])] = &[(101, &[7, 9]), (103, &[7, 9])];
    for kind in [DesignFeatureKind::SurfaceOffset, DesignFeatureKind::Thicken] {
        let (selected, codes) = faces(kind.clone(), one);
        assert_eq!(selected, [101]);
        assert_eq!(codes, [F3dLossCode::FeatureFaceRecipeOwnNameAssumed.kind()]);
        let (selected, codes) = faces(kind, two);
        assert!(selected.is_empty() && codes.is_empty());
    }
}

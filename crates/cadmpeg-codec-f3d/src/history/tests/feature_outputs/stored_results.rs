// SPDX-License-Identifier: Apache-2.0

use super::{history_in_source, native_base_feature};
use crate::loss::F3dLossCode;
use crate::test_support::producers::{bind_feature_outputs, Made};

#[test]
fn feature_outputs_keep_complete_stored_body_selection() {
    for bound in [false, true] {
        let (mut feature, scope, _, body) = native_base_feature();
        if bound {
            feature.made = Made::Stored(vec![body.id.clone()]);
        }
        let losses = bind_feature_outputs(
            std::slice::from_mut(&mut feature),
            std::slice::from_ref(&scope),
            &mut [history_in_source("selected.smbh", &[1, 2])],
            std::slice::from_ref(&body),
            &Default::default(),
            Some("BREP.selected.smbh"),
        )
        .unwrap()
        .losses;
        assert_eq!(feature.outputs.as_slice(), [body.id]);
        assert_eq!(
            losses
                .iter()
                .filter(|loss| loss.code == F3dLossCode::FeatureOutputBodyUnbound.kind())
                .count(),
            usize::from(!bound)
        );
    }
}

#[test]
fn feature_outputs_keep_the_copies_of_a_base_feature_copy() {
    use crate::records::feature::scope::DesignFeatureKind;
    for kind in [DesignFeatureKind::BaseFeature, DesignFeatureKind::Move] {
        let (mut feature, base_scope, history, body) = native_base_feature();
        let mut scope = crate::records::feature::scope::DesignParameterScope::empty(
            &base_scope.id,
            kind.clone(),
            1,
        );
        scope
            .try_edit(|draft| {
                draft.history_state_id = base_scope.history_state_id();
                draft.previous_history_state_id = base_scope.previous_history_state_id();
                draft.layout_fixture_tail();
            })
            .unwrap();
        let copy = cadmpeg_ir::ids::BodyId::mint("test:model:body#9").unwrap();
        feature.made = Made::Moved;
        feature.outputs = vec![copy.clone()];
        bind_feature_outputs(
            std::slice::from_mut(&mut feature),
            std::slice::from_ref(&scope),
            &mut [history],
            std::slice::from_ref(&body),
            &Default::default(),
            None,
        )
        .unwrap();
        let expected = if kind == DesignFeatureKind::BaseFeature {
            copy
        } else {
            body.id
        };
        assert_eq!(feature.outputs.as_slice(), [expected], "{kind:?}");
    }
}

#[test]
fn feature_outputs_keep_the_copies_that_a_paste_into_another_component_inserts() {
    let (mut feature, scope, _, body) = native_base_feature();
    let copy = cadmpeg_ir::ids::BodyId::mint("test:model:body#9").unwrap();
    feature.made = Made::Inserted;
    feature.outputs = vec![copy.clone()];
    // Slot 2 of the chain has no active body, so a re-derived output set
    // would be partial and charged.
    let losses = bind_feature_outputs(
        std::slice::from_mut(&mut feature),
        std::slice::from_ref(&scope),
        &mut [history_in_source("selected.smbh", &[1, 2])],
        std::slice::from_ref(&body),
        &Default::default(),
        Some("BREP.selected.smbh"),
    )
    .unwrap()
    .losses;
    assert_eq!(feature.outputs.as_slice(), [copy]);
    assert!(losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::FeatureOutputBodyUnbound.kind()));
}

/// The records of a scope decide its outputs: the arena has no feature here.
#[test]
fn outputs_follow_the_records_of_a_scope() {
    let (_, scope, _, body) = native_base_feature();
    for stated in [false, true] {
        let bound = crate::history::feature_outputs::bind_source_outputs(
            &[crate::design::stored_results::Producer {
                scope: &scope,
                id: crate::ids::neutral_feature_id(&scope),
                group: None,
                results: stated.then(|| vec![body.id.clone()]),
            }],
            &mut [history_in_source("selected.smbh", &[1])],
            std::slice::from_ref(&body),
            &Default::default(),
            Some("BREP.selected.smbh"),
        )
        .unwrap();
        let expected = (!stated).then(|| (scope.id.clone(), vec![body.id.clone()]));
        assert_eq!(bound.bodies, expected.into_iter().collect());
    }
}

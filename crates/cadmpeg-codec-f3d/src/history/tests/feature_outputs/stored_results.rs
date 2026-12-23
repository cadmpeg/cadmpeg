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
                id: crate::record_ids::neutral_feature_id(&scope),
                history_bindings: None,
                group: None,
                results: stated.then(|| vec![body.id.clone()]),
            }],
            &mut [history_in_source("selected.smbh", &[1])],
            std::slice::from_ref(&body),
            &Default::default(),
            Some("BREP.selected.smbh"),
            &[],
        )
        .unwrap();
        let expected = (!stated).then(|| (scope.id.clone(), vec![body.id.clone()]));
        assert_eq!(bound.bodies, expected.into_iter().collect());
    }
}

#[test]
fn a_scope_that_changes_no_active_body_has_inactive_outputs() {
    let (_, scope, _, body) = native_base_feature();
    for (slots, active, inactive) in [
        (&[1][..], &[][..], true),
        (&[1][..], std::slice::from_ref(&body), false),
        (&[1, 2][..], std::slice::from_ref(&body), false),
        // No history holds the states of the scope.
        (&[][..], &[][..], false),
    ] {
        let mut histories = match slots {
            [] => Vec::new(),
            slots => vec![history_in_source("selected.smbh", slots)],
        };
        let bound = crate::history::feature_outputs::bind_source_outputs(
            &[crate::design::stored_results::Producer {
                scope: &scope,
                id: crate::record_ids::neutral_feature_id(&scope),
                history_bindings: None,
                group: None,
                results: None,
            }],
            &mut histories,
            active,
            &Default::default(),
            Some("BREP.selected.smbh"),
            &[],
        )
        .unwrap();
        let expected = inactive.then(|| scope.id.clone());
        assert_eq!(
            bound.inactive,
            expected.into_iter().collect(),
            "{slots:?} {}",
            active.len()
        );
    }
}

#[test]
fn history_only_base_bindings_require_one_active_body_in_their_namespace() {
    let (_, scope, _, mut body) = native_base_feature();
    body.id = cadmpeg_ir::ids::BodyId::mint("f3d:brep/selected.smbh/brep:entity#1").unwrap();
    let binding: crate::records::bodies::DesignBodyBinding =
        cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "id": "f3d:Design/BulkStream.dat:design-body-binding#0",
            "stream": "Design/BulkStream.dat", "pair_count": 1, "pair_ordinal": 0,
            "asm_body_key": 1, "asm_body_key_offset": 0, "entity_suffix": 20, "entity_suffix_offset": 8,
            "blob_name": "BREP.selected.smbh", "blob_name_offset": 16, "history_only": true
        }))
        .unwrap();
    let keys = [cadmpeg_asm::brep::records::BodyNativeKey {
        record_index: 1,
        source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
            crate::ids::ID_FORMAT,
        ),
        body: body.id.clone(),
        body_ordinal: 0,
        source_brep: Some("BREP.selected.smbh".into()),
        asm_body_key: Some(42),
    }];
    for selector in [42, 0] {
        let mut binding = binding.clone();
        binding.asm_body_key = selector;
        for mode in 0..4 {
            let mut decoy = body.clone();
            decoy.id =
                cadmpeg_ir::ids::BodyId::mint("f3d:brep/selected.smbh/brep:entity#42").unwrap();
            let mut bodies = vec![body.clone(), decoy];
            if mode == 1 {
                bodies.clear();
            }
            if mode == 2 {
                let mut other = body.clone();
                other.id = cadmpeg_ir::ids::BodyId::mint("f3d:brep:entity#1").unwrap();
                bodies.push(other);
            }
            if mode == 3 {
                bodies[0].id =
                    cadmpeg_ir::ids::BodyId::mint("f3d:brep/other.smbh/brep:entity#1").unwrap();
            }
            let bound = crate::history::feature_outputs::bind_source_outputs(
                &[crate::design::stored_results::Producer {
                    scope: &scope,
                    id: crate::record_ids::neutral_feature_id(&scope),
                    group: None,
                    results: None,
                    history_bindings: Some(vec![&binding]),
                }],
                &mut [],
                &bodies,
                &Default::default(),
                Some("BREP.selected.smbh"),
                &keys,
            )
            .unwrap();
            assert_eq!(
                bound.bodies.get(&scope.id),
                (mode == 0).then(|| vec![body.id.clone()]).as_ref()
            );
            assert_eq!(
                bound
                    .losses
                    .iter()
                    .filter(|loss| loss.code == F3dLossCode::FeatureOutputBodyUnbound.kind())
                    .count(),
                usize::from(mode != 0)
            );
        }
    }
}

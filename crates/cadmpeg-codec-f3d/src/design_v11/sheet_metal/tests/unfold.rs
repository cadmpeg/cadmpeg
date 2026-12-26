// SPDX-License-Identifier: Apache-2.0
//! What an unfold states.

use super::*;

/// The stored form of an unfold with `control`, whose groups are `bends` and
/// 110.
fn stored_unfold(control: u8, bends: u32) -> DesignScopePayload {
    let stored: DesignUnfoldOperation = json::from_value(cadmpeg_core::json!({
        "control": {"value": control, "offset": 0},
        "prefix_end": 80,
        "bend_group": {"value": bends, "offset": 0},
        "settings": {"value": SETTINGS, "offset": 0},
        "wrapper": {"value": 90, "offset": 0},
        "stationary_group": {"value": 110, "offset": 0},
    }))
    .unwrap();
    DesignScopePayload::Unfold(Some(stored))
}

#[test]
fn an_unfold_states_the_faces_of_its_two_groups() {
    let option = cadmpeg_ir::codec_name!("f3d:unfold_all_bends");
    for control in [0, 1, 7] {
        let stated = flange_document(stored_unfold(control, 100)).stated();
        assert!(stated.lost("the neutral-axis factor"));
        assert_eq!(
            stated.noted(F3dLossCode::UnfoldAllBendsFlagAssumed),
            control == 1
        );
        assert_eq!(stated.lost("the all-bends control"), control == 7);
        assert_eq!(
            sheet(&stated).native_options.contains_key(&option),
            control == 7
        );
        let SheetMetalKind::Unfold {
            fixed: Some(fixed),
            bends: Some(bends),
        } = &sheet(&stated).kind
        else {
            panic!("expected an unfold")
        };
        assert_eq!(names(fixed), [111]);
        match bends {
            BendSet::All => assert_eq!(control, 1),
            BendSet::Selected(bends) => {
                assert_ne!(control, 1);
                assert_eq!(names(bends), [101]);
            }
        }
    }
}

#[test]
fn an_unfold_names_a_group_that_does_not_read() {
    let stated = flange_document(stored_unfold(0, 999)).stated();
    let SheetMetalKind::Unfold {
        bends: Some(BendSet::Selected(bends)),
        ..
    } = &sheet(&stated).kind
    else {
        panic!("expected an unfold")
    };
    assert!(stated.marked && matches!(bends.picks, Picks::Unread));
    assert!(bends.native.is_some());
}

#[test]
fn an_unfold_charges_the_rule_reference_only_when_it_states_the_factor() {
    let mut stored: DesignUnfoldOperation = json::from_value(cadmpeg_core::json!({
        "control": {"value": 1, "offset": 0}, "prefix_end": 80,
        "bend_group": {"value": 100, "offset": 0},
        "settings": {"value": SETTINGS, "offset": 0},
        "wrapper": {"value": 90, "offset": 0},
        "stationary_group": {"value": 110, "offset": 0},
        "rule_record_index": 160, "rule_reference_assumed": true
    }))
    .unwrap();
    let without = flange_document(DesignScopePayload::Unfold(Some(stored.clone()))).stated();
    assert!(!without.noted(F3dLossCode::UnfoldSettingsRuleReferenceAssumed));
    stored.rule_k_factor = Some(Located {
        value: real(0.4),
        offset: 0,
    });
    let with = flange_document(DesignScopePayload::Unfold(Some(stored.clone()))).stated();
    assert!(noted_with(
        &with,
        F3dLossCode::UnfoldSettingsRuleReferenceAssumed,
        "rule 160 "
    ));
    assert!(!with.noted(F3dLossCode::UnfoldMaterialScalarFactorAssumed));

    stored.rule_values_assumed = true;
    let scalar = flange_document(DesignScopePayload::Unfold(Some(stored))).stated();
    assert!(noted_with(
        &scalar,
        F3dLossCode::UnfoldMaterialScalarFactorAssumed,
        "rule 160 "
    ));
    assert_eq!(
        sheet(&scalar).native_options[&cadmpeg_ir::codec_name!("f3d:unfold_k_factor")],
        NativeOption::Real(Dimension::Literal(real(0.4)))
    );
}

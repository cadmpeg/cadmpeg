// SPDX-License-Identifier: Apache-2.0
//! Unfold and refold operands.

use super::*;

#[test]
fn an_unfold_leaves_its_references_unread_and_names_their_groups() {
    let stored: DesignUnfoldOperation = json::from_value(cadmpeg_core::json!({
        "control": {"value": 1, "offset": 0},
        "prefix_end": 80,
        "bend_group": {"value": 100, "offset": 0},
        "settings": {"value": SETTINGS, "offset": 0},
        "wrapper": {"value": 90, "offset": 0},
        "stationary_group": {"value": 110, "offset": 0},
    }))
    .unwrap();
    let stated = flange_document(DesignScopePayload::Unfold(Some(stored))).stated();
    assert!(stated.marked && stated.lost("the neutral-axis factor"));
    assert!(stated.noted(F3dLossCode::UnfoldAllBendsFlagAssumed));
    assert!(stated.noted(F3dLossCode::UnfoldSelectionSlotsAssumed));
    let SheetMetalKind::Unfold {
        fixed: Some(fixed),
        bends: Some(BendSet::Selected(bends)),
    } = &sheet(&stated).kind
    else {
        panic!("expected an unfold")
    };
    for (selection, record) in [(fixed, 110), (bends, 100)] {
        assert!(matches!(selection.picks, Picks::Unread));
        assert_eq!(
            selection.native.as_ref().unwrap().as_slice(),
            [format!("{STREAM}:group#{record}")]
        );
    }
    assert_eq!(
        sheet(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:unfold_all_bends")],
        NativeOption::Bool(Dimension::Literal(true))
    );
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
    let with = flange_document(DesignScopePayload::Unfold(Some(stored))).stated();
    assert!(with.noted(F3dLossCode::UnfoldSettingsRuleReferenceAssumed));
}

#[test]
fn a_refold_names_the_operations_of_its_group() {
    let stored: DesignRefoldOperation = json::from_value(cadmpeg_core::json!({
        "group_record_index": 120,
        "group_byte_offset": 0,
        "group_paired_byte_offset": 0,
        "members": [{"value": 5, "offset": 0}, {"value": SCOPE, "offset": 11}],
        "preceding_unfolds": [5],
    }))
    .unwrap();
    let stated = Document::new([
        scope(DesignScopePayload::Refold(Some(stored))),
        scope_at(DesignScopePayload::Unfold(None), 5),
    ])
    .stated();
    assert!(stated.lost("the bends") && stated.marked);
    let NativeOption::OrderedSelection(group) =
        &sheet(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:refold_group")]
    else {
        panic!("expected a selection")
    };
    assert_eq!(names(group), [5, i64::from(SCOPE)]);
}

// SPDX-License-Identifier: Apache-2.0
//! The override of a rule's bend radius whose own value is unread.

use super::*;
use crate::design_v11::body::tests::referring;

const BUNDLE: [Option<u64>; 7] = [None, Some(170), None, None, None, None, None];

fn overriding(mask: u32, slots: [Option<u64>; 7]) -> DesignSheetMetalSettings {
    let mut settings = settings_with_rule_values();
    settings.mask = mask;
    settings.inputs = DesignSheetMetalSettingsInputs::V2 { slots };
    settings
}

fn flange_and_bend() -> [Document; 2] {
    [
        flange_document(flange_scope(flange_operation("full_edge", 1, &[]))),
        Document::new([referring(scope(DesignFeatureKind::Bend), &[SETTINGS])]),
    ]
}

fn option<'a>(stated: &'a Stated, name: &str) -> Option<&'a NativeOption> {
    sheet(stated)
        .native_options
        .iter()
        .find_map(|(key, value)| (key.as_str() == name).then_some(value))
}

fn radius(stated: &Stated) -> Option<&Dimension<NonNegativeLength>> {
    match &sheet(stated).kind {
        SheetMetalKind::Flange(flange) => flange.bend.radius.as_ref(),
        SheetMetalKind::Bend { radius, .. } => radius.as_ref(),
        _ => panic!("expected a flange or a bend"),
    }
}

#[test]
fn an_unread_override_of_the_bend_radius_is_stated() {
    for (mask, slots) in [(4, BUNDLE), (0xf4, [None; 7]), (0, BUNDLE)] {
        for mut document in flange_and_bend() {
            document.records.design_sheet_metal_settings = vec![overriding(mask, slots)];
            let stated = document.stated();
            assert_eq!(radius(&stated), None);
            assert!(stated.lost("the bend radius"));
            assert_eq!(
                option(&stated, "f3d:bend_radius_overridden"),
                Some(&NativeOption::Bool(Dimension::Literal(true)))
            );
        }
    }
}

#[test]
fn a_bend_radius_without_an_unread_override_states_no_override() {
    for mut document in flange_and_bend() {
        document.records.design_sheet_metal_settings = vec![overriding(0xf0, [None; 7])];
        let stated = document.stated();
        assert_eq!(radius(&stated), None);
        assert_eq!(option(&stated, "f3d:bend_radius_overridden"), None);
    }
    for (value, typed) in [(4.0, true), (0.0, false)] {
        for mut document in flange_and_bend() {
            document.records.design_sheet_metal_settings = vec![overriding(4, BUNDLE)];
            let stated = document
                .parameter(
                    "BendRadius",
                    ValueKind::Quantity(Quantity::LENGTH),
                    ParameterValue::Number(real(value)),
                )
                .stated();
            assert_eq!(radius(&stated).is_some(), typed);
            assert_eq!(option(&stated, "f3d:bend_radius").is_some(), !typed);
            assert_eq!(option(&stated, "f3d:bend_radius_overridden"), None);
        }
    }
}

#[test]
fn bend_with_rule_bend_radius_does_not_report_radius_unstated() {
    let mut document = Document::new([referring(scope(DesignFeatureKind::Bend), &[SETTINGS])]);
    document.records.design_sheet_metal_settings = vec![overriding(0xf0, [None; 7])];
    let stated = document.stated();
    assert_eq!(option(&stated, "f3d:bend_radius_overridden"), None);
    assert!(
        !stated.lost("the bend radius"),
        "Bend with readable rule bend radius must not report 'the bend radius' unstated: {:?}",
        stated.losses
    );
}

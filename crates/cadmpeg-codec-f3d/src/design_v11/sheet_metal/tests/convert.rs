// SPDX-License-Identifier: Apache-2.0
//! The faces that a conversion to sheet metal states.

use super::*;
use crate::records::feature::sheet_metal::convert::DesignConvertRule;

/// A conversion of two face groups with the native operation `operation`.
fn converted(operation: DesignConvertOperation) -> Document {
    let payload = DesignScopePayload::ConvertToSheetMetal(Some(operation));
    Document::new([scope(payload)]).groups([
        group(0, 100, &[101], DesignOperandRole::ROLE_0X10),
        group(2, 110, &[111], DesignOperandRole::ROLE_0X10),
    ])
}

fn made(thickness: Option<f64>) -> DesignConvertOperation {
    DesignConvertOperation {
        point_pick_repeats_first_face: true,
        rule: Some(DesignConvertRule {
            record_index: 160,
            thickness: thickness
                .and_then(PositiveReal::new)
                .map(|value| Located { value, offset: 850 }),
            bend_radius: NonNegativeReal::new(0.5).map(|value| Located { value, offset: 870 }),
            k_factor: Some(Located {
                value: real(0.3),
                offset: 990,
            }),
            reliefs: None,
            name: Some("Steel (Convert)".to_owned()),
            values_assumed: false,
        }),
    }
}

#[test]
fn a_conversion_states_the_thickness_of_the_rule_it_made() {
    for (stored, thickness) in [(Some(0.2), length_mm(2.0)), (None, None)] {
        let stated = converted(made(stored)).stated();
        let SheetMetalKind::Convert(convert) = &sheet(&stated).kind else {
            panic!("expected a conversion")
        };
        assert_eq!(convert.rule, Some(rule_id()));
        assert_eq!(convert.thickness, thickness);
        assert!(stated.noted(F3dLossCode::ConvertRuleAssumed));
        assert!(!stated.noted(F3dLossCode::ConvertFaceOrderAssumed));
        assert!(!stated.lost("the sheet-metal rule"));
        assert_eq!(stated.lost("the thickness"), thickness.is_none());
    }
}

#[test]
fn the_rule_of_a_conversion_is_a_rule_of_its_definition() {
    let definitions = BTreeMap::from([(String::new(), crate::tree::file_root_id())]);
    let mut records = converted(made(Some(0.2))).records;
    for (native, from_conversion) in [
        (records.design_parameter_scopes[0].id.clone(), true),
        (settings(None).id().to_owned(), false),
    ] {
        crate::test_support::with_decode_context(|ctx| {
            let rules = rules(ctx, &records, &definitions, &mut Vec::new()).unwrap();
            let [rule] = rules.as_slice() else {
                panic!("expected one rule")
            };
            assert_eq!(rule.id, rule_id());
            assert_eq!(rule.thickness, length_mm(2.0));
            assert_eq!(rule.name.is_some(), from_conversion);
            assert_eq!(rule.bend.radius, mm(5.0, NonNegativeLength::new));
            assert_eq!(
                rule.allowance,
                Some(BendAllowance::KFactor(Dimension::Literal(real(0.3))))
            );
            let named_by = rule.native_ref.as_ref();
            assert_eq!(
                named_by.map(cadmpeg_ir::ids::Identity::as_str),
                Some(native.as_str())
            );
        });
        records.design_sheet_metal_settings = vec![settings_with_rule_values()];
    }
}

#[test]
fn a_conversion_whose_point_pick_differs_assumes_the_order_of_its_faces() {
    let stated = converted(DesignConvertOperation {
        point_pick_repeats_first_face: false,
        rule: None,
    })
    .stated();
    let SheetMetalKind::Convert(convert) = &sheet(&stated).kind else {
        panic!("expected a conversion")
    };
    assert_eq!(names(&convert.fixed), [101]);
    assert!(convert.rule.is_none());
    assert!(stated.noted(F3dLossCode::ConvertFaceOrderAssumed));
    assert!(!stated.noted(F3dLossCode::ConvertRuleAssumed));
}

#[test]
fn a_conversion_states_its_fixed_face_and_keeps_the_second() {
    let stated = Document::new([scope(DesignFeatureKind::ConvertToSheetMetal)])
        .groups([
            group(0, 100, &[101], DesignOperandRole::ROLE_0X10),
            group(2, 110, &[111], DesignOperandRole::ROLE_0X10),
        ])
        .stated();
    let sheet = sheet(&stated);
    let SheetMetalKind::Convert(convert) = &sheet.kind else {
        panic!("expected a conversion")
    };
    assert_eq!(names(&convert.fixed), [101]);
    assert_eq!(convert.from, ConvertFrom::ThinSolid);
    assert!(convert.rips.is_empty());
    let NativeOption::Selection(second) =
        &sheet.source_settings[&cadmpeg_ir::codec_name!("f3d:convert_second_face")]
    else {
        panic!("expected a selection")
    };
    assert_eq!(names(second), [111]);
    for operand in [
        "the converted body",
        "the sheet-metal rule",
        "the thickness",
    ] {
        assert!(stated.lost(operand), "{operand}");
    }
}

#[test]
fn a_conversion_without_two_face_groups_states_no_face() {
    let stated = Document::new([scope(DesignFeatureKind::ConvertToSheetMetal)])
        .groups([group(0, 100, &[101], DesignOperandRole::ROLE_0X10)])
        .stated();
    let sheet = sheet(&stated);
    assert!(sheet.source_settings.is_empty());
    assert!(!stated.noted(F3dLossCode::ConvertFaceOrderAssumed));
    assert!(stated.lost("the face that stays in place"));
}

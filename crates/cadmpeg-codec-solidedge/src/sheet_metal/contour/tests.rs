// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ops::sheet_metal::{BendAllowance, SheetMetalKind};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions, Thickness, WallSide};

use crate::test_support::{kind_document, variable_table, Member2d, Operand, ProfileFrame, Slot};

const EPS_VALUE: f64 = 1e-9;

const XZ: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, -1.0, 0.0],
    x_axis: [1.0, 0.0, 0.0],
};

fn decode_operand(operand: &Operand<'_>, slots: &[(usize, Slot)]) -> DecodeResult {
    decode_with(operand, slots, &[])
}

fn decode_with(
    operand: &Operand<'_>,
    slots: &[(usize, Slot)],
    streams: &[(&str, Vec<u8>)],
) -> DecodeResult {
    crate::test_support::decode(kind_document(
        "JMBaseContourFlangeFunction",
        operand,
        slots,
        streams,
    ))
}

fn decode(members: &[Member2d], slots: &[(usize, Slot)]) -> DecodeResult {
    decode_operand(&Operand::Profile(&XZ, members), slots)
}

fn open_profile() -> Vec<Member2d> {
    vec![
        Member2d::Line([0.0, 0.0, 0.05, 0.0]),
        Member2d::Line([0.05, 0.0, 0.05, 0.03]),
    ]
}

fn codes(result: &DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .filter(|code| code.starts_with("sheet-metal."))
        .collect()
}

fn full_slots() -> Vec<(usize, Slot)> {
    vec![
        (124, Slot::Double(1.0)),
        (180, Slot::Double(1.0)),
        (152, Slot::Double(13.0)),
        (208, Slot::Dim(0.04)),
        (236, Slot::Double(0.001)),
        (264, Slot::Double(0.33)),
        (96, Slot::Double(0.002)),
    ]
}

fn options(result: &DecodeResult) -> &NativeOptions {
    match &result.ir().design.features[0].definition.operation {
        FeatureOperation::Native { native_options, .. } => native_options,
        FeatureOperation::SheetMetal(sheet) => &sheet.native_options,
        _ => panic!("expected contour flange"),
    }
}

fn length(options: &NativeOptions, name: &str) -> Option<f64> {
    let key = format!("solidedge:{name}");
    let (_, option) = options.iter().find(|(k, _)| k.as_str() == key)?;
    let NativeOption::Length(Dimension::Literal(length)) = option else {
        panic!("expected a literal length");
    };
    Some(length.get())
}

#[test]
fn contour_flange_states_its_profile_radius_and_extent_distance_natively() {
    let result = decode(&open_profile(), &full_slots());
    let options = options(&result);
    assert!(options
        .iter()
        .any(|(key, option)| key.as_str() == "solidedge:profile"
            && matches!(option, NativeOption::OrderedSelection(_))));
    assert!((length(options, "inside_bend_radius").unwrap() - 1.0).abs() <= EPS_VALUE);
    assert!((length(options, "extent_distance").unwrap() - 40.0).abs() <= EPS_VALUE);
    let neutral = options
        .iter()
        .find(|(key, _)| key.as_str() == "solidedge:neutral_factor");
    let Some((_, NativeOption::Real(Dimension::Literal(factor)))) = neutral else {
        panic!("expected the neutral factor, found {neutral:?}");
    };
    assert!((factor.get() - 0.33).abs() <= EPS_VALUE);
    assert_eq!(codes(&result), [ASSUMED, UNREAD]);
}

#[test]
fn a_profile_that_is_not_a_sketch_leaves_the_feature_unresolved() {
    let result = decode_operand(&Operand::None, &full_slots());
    assert!(matches!(
        result.ir().design.features[0].definition.operation,
        FeatureOperation::Unresolved {
            family: OperationFamily::SheetMetal,
            ..
        }
    ));
    let FeatureOperation::Unresolved { native_options, .. } =
        &result.ir().design.features[0].definition.operation
    else {
        panic!("expected an unresolved operation");
    };
    assert!((length(native_options, "inside_bend_radius").unwrap() - 1.0).abs() <= EPS_VALUE);
    assert!((length(native_options, "extent_distance").unwrap() - 40.0).abs() <= EPS_VALUE);
    assert!((length(native_options, "thickness").unwrap() - 2.0).abs() <= EPS_VALUE);
    assert_eq!(integer(native_options, "thickness_side"), Some(1));
    assert_eq!(integer(native_options, "projection_side"), Some(1));
    assert!(!native_options
        .keys()
        .any(|key| key.as_str() == "solidedge:profile"));
    assert_eq!(codes(&result), ["sheet-metal.contour-flange-unread"]);
}

fn integer(options: &NativeOptions, name: &str) -> Option<i64> {
    let key = format!("solidedge:{name}");
    let (_, option) = options.iter().find(|(k, _)| k.as_str() == key)?;
    let NativeOption::Integer(Dimension::Literal(value)) = option else {
        panic!("expected a literal integer");
    };
    Some(*value)
}

fn slots_with_sides(thickness: f64, projection: f64) -> Vec<(usize, Slot)> {
    let mut slots = full_slots();
    slots[0] = (124, Slot::Double(thickness));
    slots[1] = (180, Slot::Double(projection));
    slots
}

#[test]
fn contour_flange_projects_typed_profile_bend_and_symmetric_extent() {
    use cadmpeg_ir::design::ops::{shared::Span, sheet_metal::RadiusSide};
    let mut slots = full_slots();
    slots.retain(|(after, _)| *after != 180);
    slots.push((180, Slot::Double(3.0)));
    let result = decode(&open_profile(), &slots);
    let FeatureOperation::SheetMetal(sheet) = &result.ir().design.features[0].definition.operation
    else {
        panic!("expected sheet metal");
    };
    let SheetMetalKind::ContourFlange {
        bend,
        extent:
            Some(Span::Symmetric {
                amount: Some(Dimension::Literal(amount)),
                ..
            }),
        edges,
        ..
    } = &sheet.kind
    else {
        panic!("expected symmetric contour flange");
    };
    assert!(edges.is_none());
    assert_eq!(bend.radius_side, Some(RadiusSide::Inside));
    assert!((amount.get() - 40.0).abs() <= EPS_VALUE);
    let Some(Dimension::Literal(radius)) = &bend.radius else {
        panic!("expected radius");
    };
    assert!((radius.get() - 1.0).abs() <= EPS_VALUE);
}

#[test]
fn contour_flange_one_sided_extent_follows_the_projection_side() {
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    for side in [1.0, 2.0] {
        let result = decode(&open_profile(), &slots_with_sides(1.0, side));
        let FeatureOperation::SheetMetal(sheet) =
            &result.ir().design.features[0].definition.operation
        else {
            panic!("expected sheet metal");
        };
        let SheetMetalKind::ContourFlange {
            extent: Some(Span::Between { start, end }),
            ..
        } = &sheet.kind
        else {
            panic!("expected one-sided contour flange");
        };
        let (against, along) = (start.as_ref(), end.as_ref());
        let (origin, stated) = if side == 1.0 {
            (along, against)
        } else {
            (against, along)
        };
        assert!(matches!(origin, Limit::AtOrigin), "side {side}");
        let Limit::Amount(Dimension::Literal(amount)) = stated else {
            panic!("expected finite extent for side {side}");
        };
        assert!((amount.get() - 40.0).abs() <= EPS_VALUE);
    }
}

#[test]
fn contour_flange_uses_a_listed_standalone_profile() {
    let bytes = crate::test_support::standalone_profiles::standalone_profile_with_function(
        7,
        8,
        Some(("JMBaseContourFlangeFunction", 68)),
    );
    let result = crate::test_support::decode(bytes);
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| {
            matches!(
                &feature.definition.operation,
                FeatureOperation::Native { .. }
            )
        })
        .unwrap();
    let FeatureOperation::Native { native_options, .. } = &feature.definition.operation else {
        panic!("expected contour flange options");
    };
    assert!(native_options.iter().any(|(key, value)| {
        key.as_str() == "solidedge:profile" && matches!(value, NativeOption::OrderedSelection(_))
    }));
    assert_eq!(result.ir().design.sketches.len(), 1);
}

fn thickness(result: &DecodeResult) -> (Option<f64>, Option<WallSide>) {
    let FeatureOperation::SheetMetal(sheet) = &result.ir().design.features[0].definition.operation
    else {
        panic!("expected a contour flange");
    };
    let SheetMetalKind::ContourFlange { thickness, .. } = &sheet.kind else {
        panic!("expected a contour flange");
    };
    match thickness {
        None => (None, None),
        Some(Thickness::OneSide { value, side }) => {
            let value = value.as_ref().map(|value| {
                let Dimension::Literal(value) = value else {
                    panic!("expected a literal thickness");
                };
                value.get()
            });
            (value, side.clone())
        }
        Some(other) => panic!("expected a thickness on one side, found {other:?}"),
    }
}

fn without(after: usize) -> Vec<(usize, Slot)> {
    let mut slots = full_slots();
    slots.retain(|(at, _)| *at != after);
    slots
}

const ASSUMED: &str = "sheet-metal.contour-thickness-assumed";
const UNREAD: &str = "sheet-metal.contour-flange-unread";

#[test]
fn the_thickness_side_follows_the_walk_for_each_projection_side() {
    for projection in [1.0, 2.0, 3.0] {
        for (stored, expected) in [(1.0, WallSide::Left), (2.0, WallSide::Right)] {
            let result = decode(&open_profile(), &slots_with_sides(stored, projection));
            let (value, side) = thickness(&result);
            assert!((value.unwrap() - 2.0).abs() <= EPS_VALUE);
            assert_eq!(side, Some(expected));
            assert_eq!(codes(&result), [ASSUMED, UNREAD]);
        }
    }
}

#[test]
fn an_elliptical_arc_joins_the_walk_in_its_stored_direction() {
    let quarter = std::f64::consts::FRAC_PI_2;
    let line = || Member2d::Line([0.0, 0.0, 0.05, 0.0]);
    let arc = || Member2d::EllipticalArc([0.05, 0.01, 0.02, 0.0, 0.5, -quarter, 0.0], 1);
    for (members, expected) in [
        ([line(), arc()], WallSide::Left),
        ([arc(), line()], WallSide::Right),
        (
            [
                Member2d::EllipticalArc([0.05, -0.01, 0.02, 0.0, 0.5, quarter, 0.0], 0),
                Member2d::Line([0.05, 0.0, 0.0, 0.0]),
            ],
            WallSide::Left,
        ),
    ] {
        let result = decode(&members, &full_slots());
        assert_eq!(thickness(&result).1, Some(expected));
        assert_eq!(codes(&result), [ASSUMED, UNREAD]);
    }
}

#[test]
fn an_unread_thickness_takes_the_sheet_metal_rule_as_an_assumption() {
    let records = [
        (2, 7800.0),
        (3, 0.001),
        (4, 0.003),
        (5, 0.001),
        (6, 0.001),
        (7, 0.001),
        (8, 0.33),
        (9, 0.005),
        (10, 0.0001),
        (11, 0.0),
        (12, 0.0),
        (13, 0.0),
    ];
    let table = variable_table(12, &records);
    let members = open_profile();
    let result = decode_with(
        &Operand::Profile(&XZ, &members),
        &without(96),
        &[("CustomPropertyVariableInfo", table)],
    );
    let (value, side) = thickness(&result);
    assert!((value.unwrap() - 3.0).abs() <= EPS_VALUE);
    assert_eq!(side, Some(WallSide::Left));
    assert_eq!(codes(&result), [ASSUMED, ASSUMED, UNREAD]);
    assert!(result.ir().design.features[0].unstated.is_none());
    assert!(length(options(&result), "thickness").is_none());
}

#[test]
fn an_unread_thickness_without_a_rule_marks_the_feature_incomplete() {
    let result = decode(&open_profile(), &without(96));
    assert_eq!(thickness(&result), (None, Some(WallSide::Left)));
    assert_eq!(
        result.ir().design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert_eq!(codes(&result), [UNREAD, ASSUMED, UNREAD]);
}

fn control_slots() -> Vec<(usize, Slot)> {
    let mut slots = full_slots();
    slots.extend([
        (292, Slot::Double(57.0)),
        (320, Slot::Double(44.0)),
        (460, Slot::Double(79.0)),
        (488, Slot::Double(79.0)),
        (572, Slot::Double(80.0)),
        (628, Slot::Double(0.0)),
    ]);
    slots
}

#[test]
fn base_contour_methods_keep_the_selected_value_without_changing_folded_operands() {
    for (method, at, name, expected) in [
        (0, 264, "neutral_factor", 0.25),
        (1, 656, "bend_deduction", 12.0),
        (2, 684, "bend_allowance", 12.0),
    ] {
        let mut slots = control_slots();
        slots.retain(|(after, _)| *after != 628 && *after != at);
        slots.push((628, Slot::Double(f64::from(method))));
        slots.push((at, Slot::Double(if method == 0 { 0.25 } else { 0.012 })));
        let result = decode(&open_profile(), &slots);
        let options = options(&result);
        assert_eq!(integer(options, "bend_method"), Some(i64::from(method)));
        if method == 0 {
            let Some(NativeOption::Real(Dimension::Literal(value))) = options
                .iter()
                .find(|(key, _)| key.as_str() == "solidedge:neutral_factor")
                .map(|(_, value)| value)
            else {
                panic!("expected a factor");
            };
            assert!((value.get() - expected).abs() <= EPS_VALUE);
        } else {
            assert!((length(options, name).unwrap() - expected).abs() <= EPS_VALUE);
        }
        let FeatureOperation::SheetMetal(sheet) =
            &result.ir().design.features[0].definition.operation
        else {
            panic!("expected sheet metal");
        };
        assert!(matches!(
            sheet.kind,
            SheetMetalKind::ContourFlange {
                extent: Some(_),
                rule: None,
                ..
            }
        ));
        match &sheet.allowance {
            Some(BendAllowance::KFactor(Dimension::Literal(factor))) => {
                assert_eq!(method, 0);
                assert!((factor.get() - expected).abs() <= EPS_VALUE);
            }
            Some(BendAllowance::Equations(_)) => assert_ne!(method, 0),
            other => panic!("expected the bend allowance of method {method}: {other:?}"),
        }
    }
}

#[test]
fn base_contour_miter_states_both_end_sets_and_refuses_unknown_angle_kinds() {
    for position in [6, 29, 30] {
        for kind in [78, 79, 99] {
            let mut slots = control_slots();
            slots.retain(|(after, _)| ![320, 460].contains(after));
            slots.extend([
                (320, Slot::Double(f64::from(position))),
                (348, Slot::Double(77.0)),
                (376, Slot::Double(76.0)),
                (404, Slot::Double(1.0)),
                (432, Slot::Double(2.0)),
                (460, Slot::Double(f64::from(kind))),
                (516, Slot::Double(0.5)),
                (544, Slot::Double(0.25)),
            ]);
            let result = decode(&open_profile(), &slots);
            let options = options(&result);
            assert_eq!(
                integer(options, "miter_position"),
                Some(i64::from(position))
            );
            assert_eq!(integer(options, "miter_type_1"), Some(77));
            assert_eq!(
                options
                    .keys()
                    .any(|key| key.as_str() == "solidedge:miter_angle_1"),
                kind != 99
            );
            assert_eq!(
                result.ir().design.features[0].unstated,
                Some(cadmpeg_ir::topology::Unstated::Members)
            );
            assert!(codes(&result).iter().any(|code| code == UNREAD));
        }
    }
}

#[test]
fn base_contour_bad_method_or_selected_operand_keeps_the_neutral_factor_and_extent() {
    for (at, slot) in [
        (628, Slot::Double(99.0)),
        (628, Slot::Empty),
        (656, Slot::Empty),
    ] {
        let mut slots = control_slots();
        slots.retain(|(after, _)| *after != 628 && *after != at);
        slots.extend([(628, Slot::Double(1.0)), (656, Slot::Double(0.01))]);
        slots.retain(|(after, _)| *after != at);
        slots.push((at, slot));
        let members = open_profile();
        let result = decode_with(
            &Operand::Profile(&XZ, &members),
            &slots,
            &[(
                "CustomPropertyVariableInfo",
                variable_table(3, &[(4, 0.002), (8, 0.44), (13, 0.0)]),
            )],
        );
        let options = options(&result);
        assert!((length(options, "extent_distance").unwrap() - 40.0).abs() <= EPS_VALUE);
        assert!(options
            .keys()
            .any(|key| key.as_str() == "solidedge:neutral_factor"));
        assert!(codes(&result).iter().any(|code| code == UNREAD));
    }
}

#[test]
fn base_contour_document_method_requires_both_corresponding_variable_relations() {
    use crate::test_support::kinds::kind_document_bound;
    let members = open_profile();
    let slots = control_slots();
    let streams = [(
        "CustomPropertyVariableInfo",
        variable_table(3, &[(4, 0.002), (8, 0.33), (13, 0.0)]),
    )];
    for target in [1008, 9999] {
        let result = crate::test_support::decode(kind_document_bound(
            "JMBaseContourFlangeFunction",
            &Operand::Profile(&XZ, &members),
            &slots,
            &streams,
            &[(628, 1013), (264, target)],
        ));
        let FeatureOperation::SheetMetal(sheet) =
            &result.ir().design.features[0].definition.operation
        else {
            panic!("expected sheet metal");
        };
        let SheetMetalKind::ContourFlange { rule, .. } = &sheet.kind else {
            panic!("expected contour flange");
        };
        assert_eq!(rule.is_some(), target == 1008);
        assert_eq!(sheet.allowance.is_some(), target != 1008);
    }
}

#[test]
fn base_contour_without_miter_keeps_inactive_cut_type_without_loss() {
    let mut slots = control_slots();
    slots.retain(|(after, _)| *after != 572);
    slots.push((572, Slot::Double(1500.0)));
    let result = decode(&open_profile(), &slots);
    assert_eq!(integer(options(&result), "miter_position"), Some(44));
    assert_eq!(integer(options(&result), "miter_cut_type"), Some(1500));
    assert!(!codes(&result).iter().any(|code| code == UNREAD));
}

#[test]
fn base_contour_rejects_unknown_miter_codes_and_keeps_the_code() {
    for (at, name) in [
        (348, "miter_type_1"),
        (376, "miter_type_2"),
        (404, "miter_side_1"),
        (432, "miter_side_2"),
        (572, "miter_cut_type"),
        (292, "contour_code"),
    ] {
        let mut slots = control_slots();
        slots.retain(|(after, _)| ![320, 572, 460, 488].contains(after));
        slots.extend([
            (320, Slot::Double(6.0)),
            (348, Slot::Double(77.0)),
            (376, Slot::Double(77.0)),
            (404, Slot::Double(1.0)),
            (432, Slot::Double(2.0)),
            (460, Slot::Double(79.0)),
            (488, Slot::Double(78.0)),
            (516, Slot::Double(0.5)),
            (544, Slot::Double(0.25)),
            (572, Slot::Double(80.0)),
        ]);
        slots.retain(|(after, _)| *after != at);
        slots.push((at, Slot::Double(999.0)));
        let result = decode(&open_profile(), &slots);
        assert_eq!(integer(options(&result), name), Some(999));
        assert!(codes(&result).iter().any(|code| code == UNREAD));
    }
}

#[test]
fn contour_flange_links_document_sheet_metal_rule() {
    let records = [
        (2, 7800.0),
        (3, 0.001),
        (4, 0.003),
        (5, 0.001),
        (6, 0.001),
        (7, 0.001),
        (8, 0.33),
        (9, 0.005),
        (10, 0.0001),
        (11, 0.0),
        (12, 0.0),
        (13, 0.0),
    ];
    let table = variable_table(12, &records);
    let members = open_profile();
    let result = decode_with(
        &Operand::Profile(&XZ, &members),
        &full_slots(),
        &[("CustomPropertyVariableInfo", table)],
    );
    let rule_id = result.ir().design.sheet_metal_rules[0].id.clone();
    let FeatureOperation::SheetMetal(sm) = &result.ir().design.features[0].definition.operation
    else {
        panic!("expected sheet metal contour flange");
    };
    let SheetMetalKind::ContourFlange { rule, .. } = &sm.kind else {
        panic!("expected contour flange");
    };
    assert_eq!(rule.as_ref(), Some(&rule_id));
}

#[test]
fn a_contour_flange_with_a_sharp_bend_states_the_radius_zero() {
    let mut slots = full_slots();
    slots.retain(|(after, _)| *after != 236);
    slots.push((236, Slot::Double(0.0)));
    let result = decode(&open_profile(), &slots);
    assert_eq!(length(options(&result), "inside_bend_radius"), Some(0.0));
}

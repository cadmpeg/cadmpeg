// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use crate::test_support::kinds::kind_document_bound;
use crate::test_support::{variable_table, EdgeSpec, Member2d, Operand, ProfileFrame, Slot};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::{
    BendAllowance, ReliefShape, SheetMetal, SheetMetalKind,
};
use cadmpeg_ir::design::options::{NativeOption, Thickness, WallSide};
use cadmpeg_ir::topology::Unstated;

const EPS: f64 = 1e-9;
const FRAME: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, -1.0, 0.0],
    x_axis: [1.0, 0.0, 0.0],
};

fn slots() -> Vec<(usize, Slot)> {
    vec![
        (124, Slot::Double(1.0)),
        (152, Slot::Double(0.002)),
        (180, Slot::Double(14.0)),
        (208, Slot::Double(2.0)),
        (264, Slot::Double(0.001)),
        (292, Slot::Double(0.33)),
        (348, Slot::Double(51.0)),
        (376, Slot::Double(0.004)),
        (404, Slot::Double(0.005)),
        (432, Slot::Double(56.0)),
        (460, Slot::Double(44.0)),
        (828, Slot::Double(175.0)),
        (912, Slot::Double(0.0)),
    ]
}
fn set(slots: &mut Vec<(usize, Slot)>, at: usize, value: Slot) {
    slots.retain(|(after, _)| *after != at);
    slots.push((at, value));
}
fn decode(
    slots: &[(usize, Slot)],
    edge: Option<EdgeSpec>,
    rule: bool,
    bound: &[(usize, u32)],
) -> DecodeResult {
    let members = [
        Member2d::Line([0.0, 0.0, 0.05, 0.0]),
        Member2d::Line([0.05, 0.0, 0.05, 0.03]),
    ];
    decode_members(&members, slots, edge, rule, bound)
}
fn decode_members(
    members: &[Member2d],
    slots: &[(usize, Slot)],
    edge: Option<EdgeSpec>,
    rule: bool,
    bound: &[(usize, u32)],
) -> DecodeResult {
    let table: &[(u32, f64)] = if rule {
        &[
            (4, 0.002),
            (6, 0.006),
            (7, 0.007),
            (8, 0.44),
            (13, 0.0),
            (5, 0.001),
        ]
    } else {
        &[]
    };
    decode_with_variables(members, slots, edge, table, bound)
}
fn decode_with_variables(
    members: &[Member2d],
    slots: &[(usize, Slot)],
    edge: Option<EdgeSpec>,
    table: &[(u32, f64)],
    bound: &[(usize, u32)],
) -> DecodeResult {
    let streams = if table.is_empty() {
        Vec::new()
    } else {
        let count = u32::try_from(table.len()).unwrap();
        vec![("CustomPropertyVariableInfo", variable_table(count, table))]
    };
    crate::test_support::decode(kind_document_bound(
        "JMContourFlangeFunction",
        &Operand::Attached(&FRAME, members, edge),
        slots,
        &streams,
        bound,
    ))
}
fn edge() -> EdgeSpec {
    EdgeSpec {
        start: [0.0, 0.0, 0.0],
        direction: [0.0, -1.0, 0.0],
        length: 0.04,
    }
}
fn sheet(result: &DecodeResult) -> &SheetMetal {
    let FeatureOperation::SheetMetal(sheet) = &result.ir().design.features[0].definition.operation
    else {
        panic!("expected contour flange");
    };
    sheet
}
fn option<'a>(result: &'a DecodeResult, name: &str) -> Option<&'a NativeOption> {
    sheet(result)
        .native_options
        .iter()
        .find(|(key, _)| key.as_str() == format!("solidedge:{name}"))
        .map(|(_, v)| v)
}
fn integer(result: &DecodeResult, name: &str, expected: i64) {
    assert_eq!(
        option(result, name),
        Some(&NativeOption::Integer(Dimension::Literal(expected)))
    );
}
fn loss(result: &DecodeResult, code: &str) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == code)
}

#[test]
fn attached_contour_thickness_side_follows_the_walk_of_the_profile() {
    let along = Member2d::Line([0.0, 0.0, 0.05, 0.0]);
    let against = Member2d::Line([0.05, 0.0, 0.0, 0.0]);
    let next = Member2d::Line([0.05, 0.0, 0.05, 0.03]);
    for (first, code, expected) in [
        (along, 1.0, WallSide::Left),
        (along, 2.0, WallSide::Right),
        (against, 1.0, WallSide::Right),
        (against, 2.0, WallSide::Left),
    ] {
        let mut slots = slots();
        set(&mut slots, 124, Slot::Double(code));
        let result = decode_members(&[first, next], &slots, Some(edge()), false, &[]);
        let SheetMetalKind::ContourFlange {
            thickness: Some(Thickness::OneSide { side, .. }),
            ..
        } = &sheet(&result).kind
        else {
            panic!("expected a one-sided thickness");
        };
        assert_eq!(*side, Some(expected));
        assert!(loss(
            &result,
            "sheet-metal.contour-flange-attachment-assumed"
        ));
    }
}

#[test]
fn attached_contour_states_edge_width_radius_and_relief_dimensions() {
    for (code, expected) in [
        (
            51.0,
            ReliefShape::Native(NonBlankString::new("square".to_owned()).unwrap()),
        ),
        (52.0, ReliefShape::Obround),
    ] {
        let mut slots = slots();
        set(&mut slots, 348, Slot::Double(code));
        let result = decode(&slots, Some(edge()), false, &[]);
        let SheetMetalKind::ContourFlange {
            edges: Some(_),
            width: Some(_),
            bend,
            ..
        } = &sheet(&result).kind
        else {
            panic!("expected an attached contour");
        };
        let relief = bend.relief.as_ref().unwrap();
        assert_eq!(relief.shape, Some(expected));
        let Some(Dimension::Literal(width)) = relief.width else {
            panic!("expected width");
        };
        let Some(Dimension::Literal(depth)) = relief.depth else {
            panic!("expected depth");
        };
        assert!((width.get() - 4.0).abs() <= EPS);
        assert!((depth.get() - 5.0).abs() <= EPS);
        integer(&result, "bend_method", 0);
        assert!(!loss(&result, "sheet-metal.contour-flange-unread"));
    }
}
#[test]
fn attached_contour_explicit_method_selects_only_its_value_and_keeps_the_override() {
    for (code, after, name) in [
        (0, 292, "neutral_factor"),
        (1, 940, "bend_deduction"),
        (2, 968, "bend_allowance"),
    ] {
        let mut slots = slots();
        set(&mut slots, 912, Slot::Double(f64::from(code)));
        set(&mut slots, after, Slot::Double(0.012));
        let result = decode(&slots, Some(edge()), true, &[]);
        integer(&result, "bend_method", i64::from(code));
        assert!(option(&result, name).is_some());
        match &sheet(&result).allowance {
            Some(BendAllowance::KFactor(_)) => assert_eq!(code, 0),
            Some(BendAllowance::Equations(_)) => assert_ne!(code, 0),
            other => panic!("expected the bend allowance of method {code}: {other:?}"),
        }
    }
}
#[test]
fn attached_contour_without_a_method_follows_a_rule_that_states_only_the_neutral_factor() {
    let members = [
        Member2d::Line([0.0, 0.0, 0.05, 0.0]),
        Member2d::Line([0.05, 0.0, 0.05, 0.03]),
    ];
    let mut slots = slots();
    set(&mut slots, 348, Slot::Double(53.0));
    set(&mut slots, 912, Slot::Empty);
    let table = [(4, 0.002), (6, 0.006), (7, 0.007), (8, 0.44), (5, 0.001)];
    let result = decode_with_variables(&members, &slots, Some(edge()), &table, &[]);
    let SheetMetalKind::ContourFlange { rule, .. } = &sheet(&result).kind else {
        panic!("expected contour flange");
    };
    assert!(rule.is_some());
    assert!(sheet(&result).allowance.is_none());
    assert!(option(&result, "bend_method").is_none());
    assert!(!loss(&result, "sheet-metal.contour-flange-unread"));

    let result = decode(&slots, Some(edge()), false, &[]);
    let SheetMetalKind::ContourFlange { rule, .. } = &sheet(&result).kind else {
        panic!("expected contour flange");
    };
    assert!(rule.is_none());
}
#[test]
fn attached_contour_zero_radius_is_a_sharp_bend() {
    let mut slots = slots();
    set(&mut slots, 264, Slot::Double(0.0));
    let result = decode(&slots, Some(edge()), false, &[]);
    let SheetMetalKind::ContourFlange { bend, .. } = &sheet(&result).kind else {
        panic!("expected contour flange");
    };
    let Some(Dimension::Literal(radius)) = bend.radius else {
        panic!("expected radius");
    };
    assert!(radius.get().abs() <= EPS);
    assert_eq!(result.ir().design.features[0].unstated, None);
    assert!(!loss(&result, "sheet-metal.contour-flange-unread"));
}
#[test]
fn attached_contour_document_values_require_the_exact_relation_target() {
    for variable in [1006, 9999] {
        let result = decode(
            &slots(),
            Some(edge()),
            true,
            &[(376, variable), (404, 1007), (912, 1013), (292, 1008)],
        );
        let SheetMetalKind::ContourFlange {
            rule: Some(_),
            bend,
            ..
        } = &sheet(&result).kind
        else {
            panic!("expected a rule");
        };
        let relief = bend.relief.as_ref().unwrap();
        assert_eq!(relief.width.is_none(), variable == 1006);
        assert!(relief.depth.is_none());
        assert!(sheet(&result).allowance.is_none());
    }
}
#[test]
fn attached_contour_zero_relief_is_native_and_negative_relief_is_incomplete() {
    for (value, incomplete) in [(0.0, false), (-0.001, true)] {
        let mut slots = slots();
        set(&mut slots, 404, Slot::Double(value));
        let result = decode(&slots, Some(edge()), false, &[]);
        assert_eq!(
            result.ir().design.features[0].unstated.is_some(),
            incomplete
        );
        assert!(loss(&result, "sheet-metal.contour-flange-unread"));
        if value == 0.0 {
            assert!(option(&result, "relief_length").is_some());
        }
    }
}
#[test]
fn attached_contour_miter_and_corner_treatment_keep_native_controls() {
    for position in [6, 29, 30] {
        let mut slots = slots();
        set(&mut slots, 460, Slot::Double(f64::from(position)));
        slots.extend([
            (488, Slot::Double(77.0)),
            (516, Slot::Double(76.0)),
            (544, Slot::Double(1.0)),
            (572, Slot::Double(2.0)),
            (656, Slot::Double(0.5)),
            (684, Slot::Double(0.25)),
        ]);
        for treatment in [176, 177] {
            set(&mut slots, 828, Slot::Double(f64::from(treatment)));
            set(&mut slots, 884, Slot::Double(0.0015));
            let result = decode(&slots, Some(edge()), false, &[]);
            integer(&result, "miter_position", i64::from(position));
            integer(&result, "corner_treatment", i64::from(treatment));
            assert!(matches!(
                option(&result, "miter_angle_1"),
                Some(NativeOption::Angle(_))
            ));
            assert!(matches!(
                option(&result, "corner_gap"),
                Some(NativeOption::Length(_))
            ));
            assert_eq!(
                result.ir().design.features[0].unstated,
                Some(Unstated::Members)
            );
        }
    }
}
#[test]
fn attached_contour_invalid_options_keep_readable_siblings_and_charge_losses() {
    for (at, value) in [
        (348, 99.0),
        (432, 99.0),
        (460, 99.0),
        (828, 99.0),
        (912, 99.0),
        (124, 99.0),
        (264, -1.0),
        (152, -1.0),
    ] {
        let mut slots = slots();
        set(&mut slots, at, Slot::Double(value));
        let result = decode(&slots, Some(edge()), false, &[]);
        assert!(loss(&result, "sheet-metal.contour-flange-unread"), "{at}");
        assert_eq!(
            result.ir().design.features[0].unstated,
            Some(Unstated::Members)
        );
        assert!(matches!(
            sheet(&result).kind,
            SheetMetalKind::ContourFlange { .. }
        ));
    }
}
#[test]
fn attached_contour_missing_method_or_selected_value_is_incomplete() {
    for (at, value) in [(912, Slot::Empty), (292, Slot::Empty)] {
        let mut slots = slots();
        set(&mut slots, at, value);
        let result = decode(&slots, Some(edge()), true, &[]);
        assert!(loss(&result, "sheet-metal.contour-flange-unread"));
        assert_eq!(
            result.ir().design.features[0].unstated,
            Some(Unstated::Members)
        );
    }
}
#[test]
fn attached_contour_without_edges_uses_finite_projection_sides_and_refuses_bad_extents() {
    for side in [1, 2, 3] {
        let mut slots = slots();
        set(&mut slots, 180, Slot::Double(13.0));
        set(&mut slots, 208, Slot::Double(f64::from(side)));
        set(&mut slots, 236, Slot::Dim(0.04));
        let result = decode(&slots, None, false, &[]);
        assert!(matches!(
            sheet(&result).kind,
            SheetMetalKind::ContourFlange {
                edges: None,
                extent: Some(_),
                ..
            }
        ));
        set(&mut slots, 236, Slot::Dim(-0.04));
        let result = decode(&slots, None, false, &[]);
        assert!(matches!(
            result.ir().design.features[0].definition.operation,
            FeatureOperation::Unresolved { .. }
        ));
        assert!(loss(&result, "sheet-metal.contour-flange-unread"));
    }
}

#[test]
fn attached_contour_inactive_relief_dimensions_and_absent_corner_treatment_are_permitted() {
    let mut slots = slots();
    set(&mut slots, 348, Slot::Double(53.0));
    set(&mut slots, 376, Slot::Empty);
    set(&mut slots, 404, Slot::Empty);
    set(&mut slots, 828, Slot::Empty);
    let result = decode(&slots, Some(edge()), false, &[]);
    let SheetMetalKind::ContourFlange { bend, .. } = &sheet(&result).kind else {
        panic!("expected contour flange");
    };
    assert!(bend.relief.is_none());
    assert!(!loss(&result, "sheet-metal.contour-flange-unread"));
    assert!(loss(
        &result,
        "sheet-metal.contour-flange-attachment-assumed"
    ));
}

#[test]
fn attached_contour_refuses_each_unread_active_miter_field_and_keeps_the_other_end() {
    for at in [488, 516, 544, 572, 656, 684] {
        let mut slots = slots();
        set(&mut slots, 460, Slot::Double(6.0));
        slots.extend([
            (488, Slot::Double(77.0)),
            (516, Slot::Double(77.0)),
            (544, Slot::Double(1.0)),
            (572, Slot::Double(2.0)),
            (656, Slot::Double(0.5)),
            (684, Slot::Double(0.25)),
        ]);
        set(&mut slots, at, Slot::Empty);
        let result = decode(&slots, Some(edge()), false, &[]);
        assert!(loss(&result, "sheet-metal.contour-flange-unread"));
        assert_eq!(
            result.ir().design.features[0].unstated,
            Some(Unstated::Members)
        );
        integer(&result, "miter_position", 6);
    }
}

#[test]
fn attached_contour_unread_profile_or_missing_first_edge_stays_unresolved() {
    let slots = slots();
    let result = crate::test_support::decode(kind_document_bound(
        "JMContourFlangeFunction",
        &Operand::None,
        &slots,
        &[],
        &[],
    ));
    assert!(matches!(
        result.ir().design.features[0].definition.operation,
        FeatureOperation::Unresolved { .. }
    ));
    assert!(loss(&result, "sheet-metal.contour-flange-unread"));
    let mut slots = slots;
    set(&mut slots, 96, Slot::Double(1.0));
    let result = decode(&slots, Some(edge()), false, &[]);
    assert!(matches!(
        result.ir().design.features[0].definition.operation,
        FeatureOperation::Unresolved { .. }
    ));
    assert!(loss(&result, "sheet-metal.contour-flange-unread"));
}

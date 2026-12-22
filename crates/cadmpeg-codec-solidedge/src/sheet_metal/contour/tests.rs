// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};

use crate::test_support::{kind_document, Member2d, Operand, ProfileFrame, Slot};
use crate::SolidEdgeCodec;

/// Agreement of a computed millimetre value with the hand-computed one.
const EPS_VALUE: f64 = 1e-9;

const XZ: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, -1.0, 0.0],
    x_axis: [1.0, 0.0, 0.0],
};

fn decode_operand(operand: &Operand<'_>, slots: &[(usize, Slot)]) -> DecodeResult {
    SolidEdgeCodec
        .decode(
            &mut Cursor::new(kind_document(
                "JMBaseContourFlangeFunction",
                operand,
                slots,
                &[],
            )),
            &DecodeOptions::default(),
        )
        .unwrap()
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
    assert_eq!(codes(&result), ["sheet-metal.contour-flange-unread"]);
}

#[test]
fn a_missing_neutral_factor_adds_a_loss_that_names_it() {
    let mut slots = full_slots();
    slots.retain(|(after, _)| *after != 264);
    let result = decode(&open_profile(), &slots);
    assert!(!options(&result)
        .keys()
        .any(|key| key.as_str() == "solidedge:neutral_factor"));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("neutral factor")
            && loss.message.contains("does not state a field")));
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
    assert_eq!(integer(native_options, "thickness_side"), Some(1));
    assert_eq!(integer(native_options, "projection_side"), Some(1));
    assert!(!native_options
        .keys()
        .any(|key| key.as_str() == "solidedge:profile"));
    assert_eq!(codes(&result), ["sheet-metal.contour-flange-unread"]);
}

#[test]
fn an_unfinite_extent_kind_states_no_extent_distance() {
    let result = decode(
        &open_profile(),
        &[
            (124, Slot::Double(1.0)),
            (180, Slot::Double(1.0)),
            (152, Slot::Double(16.0)),
            (208, Slot::Dim(0.04)),
            (236, Slot::Double(0.001)),
            (264, Slot::Double(0.33)),
        ],
    );
    assert!(length(options(&result), "extent_distance").is_none());
    assert_eq!(codes(&result).len(), 2);
}

#[test]
fn a_missing_radius_is_unread_and_the_extent_is_still_stated() {
    let result = decode(
        &open_profile(),
        &[
            (124, Slot::Double(1.0)),
            (180, Slot::Double(1.0)),
            (152, Slot::Double(13.0)),
            (208, Slot::Dim(0.04)),
            (264, Slot::Double(0.33)),
        ],
    );
    let options = options(&result);
    assert!(length(options, "inside_bend_radius").is_none());
    assert!(length(options, "extent_distance").is_some());
    assert_eq!(codes(&result).len(), 2);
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
fn the_thickness_side_and_the_projection_side_are_stated_independently() {
    for (thickness, projection) in [(1, 1), (1, 2), (2, 1), (2, 2), (1, 3), (2, 3)] {
        let result = decode(
            &open_profile(),
            &slots_with_sides(f64::from(thickness), f64::from(projection)),
        );
        let options = options(&result);
        assert_eq!(
            integer(options, "thickness_side"),
            Some(i64::from(thickness))
        );
        assert_eq!(
            integer(options, "projection_side"),
            Some(i64::from(projection))
        );
        assert_eq!(codes(&result), ["sheet-metal.contour-flange-unread"]);
    }
}

#[test]
fn the_symmetric_extent_distance_is_the_stated_distance() {
    let result = decode(&open_profile(), &slots_with_sides(1.0, 3.0));
    assert!((length(options(&result), "extent_distance").unwrap() - 40.0).abs() <= EPS_VALUE);
}

#[test]
fn a_side_outside_its_values_is_unread_and_unstated() {
    for (thickness, projection) in [(3.0, 1.0), (1.0, 4.0), (0.0, 1.0)] {
        let result = decode(&open_profile(), &slots_with_sides(thickness, projection));
        let options = options(&result);
        assert_eq!(
            integer(options, "thickness_side").is_some(),
            thickness == 1.0
        );
        assert_eq!(
            integer(options, "projection_side").is_some(),
            projection == 1.0
        );
        assert_eq!(codes(&result).len(), 2);
    }
}

#[test]
fn unread_operands_mark_the_feature_incomplete() {
    let result = decode(&open_profile(), &[]);
    assert_eq!(
        result.ir().design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert!(!result.report().losses.is_empty());
}

#[test]
fn contour_flange_projects_typed_profile_bend_and_symmetric_extent() {
    use cadmpeg_ir::design::ops::{
        shared::Span,
        sheet_metal::{RadiusSide, SheetMetalKind},
    };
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
    use cadmpeg_ir::design::ops::{
        shared::{Limit, Span},
        sheet_metal::SheetMetalKind,
    };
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
fn contour_flange_validates_for_each_projection_side() {
    for side in [1.0, 2.0, 3.0] {
        let result = decode(&open_profile(), &slots_with_sides(1.0, side));
        assert!(matches!(
            result.ir().design.features[0].definition.operation,
            FeatureOperation::SheetMetal(_)
        ));
        let mut ir = result.ir().clone();
        ir.source = None;
        let report = cadmpeg_ir::validate::validate_neutral(&ir).unwrap();
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.severity < cadmpeg_ir::report::Severity::Error),
            "side {side}: {:?}",
            report.findings
        );
    }
}

#[test]
fn contour_flange_uses_a_listed_standalone_profile() {
    let bytes = crate::test_support::standalone_profiles::standalone_profile_with_function(
        7,
        8,
        Some(("JMBaseContourFlangeFunction", 68)),
    );
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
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

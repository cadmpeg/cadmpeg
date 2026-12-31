// SPDX-License-Identifier: Apache-2.0
//! Records with the operand count at 112, 100, 92 or 88 (§5.5).
#![allow(clippy::unwrap_used)]

use super::*;
use cadmpeg_ir::design::ops::sketch::{DistanceAxis, RadialMeasure};

/// The operand count offsets with their entry lengths.
const OLDER: [(usize, usize); 4] = [(112, 38), (100, 38), (92, 30), (88, 22)];
const CURRENT: [usize; 6] = [144, 140, 136, 124, 120, 104];

const HORIZONTAL: u8 = 0x00;
const ALIGNED: u8 = 0x01;
const VERTICAL: u8 = 0x04;

const SLANTED: u32 = 200;
const PARALLEL: u32 = 201;
const CIRCLE: u32 = 202;
const ARC: u32 = 203;
const FLAT: u32 = 204;
const DIMENSION: u32 = 300;

/// A record with driving state whose operands name whole curves or, where the
/// entry has room for it, the points of the selectors.
fn older_dim(
    (base, width): (usize, usize),
    kind: u8,
    orientation: u8,
    operands: &[(u32, u32)],
    value: f64,
) -> Vec<u8> {
    let mut body = vec![0_u8; 300 - 8];
    body[0] = kind;
    body[11 - 8] = orientation;
    body[15 - 8] = 1;
    put_older(&mut body, (base, width), operands, value);
    body
}

fn put_older(body: &mut [u8], (base, width): (usize, usize), operands: &[(u32, u32)], value: f64) {
    put_u32(body, base, u32::try_from(operands.len()).unwrap());
    for (index, &(entity, selector)) in operands.iter().enumerate() {
        let entry = base + 4 + index * width;
        put_u32(body, entry, entity);
        if width > 26 {
            put_u32(body, entry + 26, selector);
        }
    }
    put_f64(body, base + 20 + width * operands.len(), value);
}

/// A sketch with two parallel lines of length 5 mm at a distance of 2 mm, a
/// circle of radius 5 mm, an arc of radius 6 mm and a line of length 10 mm on
/// the x axis. The slanted line extends 3 mm along x and 4 mm along y.
fn older_doc(dimension: Vec<u8>) -> DecodeResult {
    decode(build_doc(
        &[SLANTED, PARALLEL, CIRCLE, ARC, FLAT, DIMENSION],
        vec![
            (SLANTED, "CLSID_JLine2d", line_body(0.0, 0.0, 0.003, 0.004)),
            (
                PARALLEL,
                "CLSID_JLine2d",
                line_body(-0.0016, 0.0012, 0.0014, 0.0052),
            ),
            (CIRCLE, "CLSID_JCircle2d", circle_body(0.02, 0.02, 0.005)),
            (
                ARC,
                "CLSID_JArc2d",
                arc_body(0.04, 0.04, 0.006, 1, 0.0, FRAC_PI_2),
            ),
            (FLAT, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
            (DIMENSION, "CLSID_JDim", dimension),
        ],
    ))
}

fn relation(result: &DecodeResult) -> &SketchRelation<Planar> {
    assert!(!charges(result, SolidEdgeLossCode::SketchRelationsUnread));
    assert!(!charges(result, SolidEdgeLossCode::SketchRelationDisagrees));
    assert_eq!(result.ir().design.sketch_constraints.len(), 1);
    &result.ir().design.sketch_constraints[0].relation
}

fn assert_refused(result: &DecodeResult, code: SolidEdgeLossCode) {
    assert!(charges(result, code));
    assert!(result.ir().design.sketch_constraints.is_empty());
    assert_eq!(result.ir().design.sketch_entities.len(), 5);
}

/// The axis, the value in millimetres and the operands of a distance.
fn distance(result: &DecodeResult) -> (DistanceAxis<Planar>, f64, [&Operand<Planar>; 2]) {
    let SketchRelation::Distance {
        a,
        b,
        along: Some(axis),
        value,
        ..
    } = relation(result)
    else {
        panic!("the dimension is not a distance")
    };
    let value = result.ir().dimension_value(value).unwrap().unwrap().get();
    (axis.clone(), value, [a, b])
}

fn assert_curve(operand: &Operand<Planar>, member: u32) {
    let Operand::Entity(id) = operand else {
        panic!("the operand is not a sketch entity")
    };
    assert!(id.as_str().ends_with(&format!("#{member}")));
}

fn assert_point(
    result: &DecodeResult,
    operand: &Operand<Planar>,
    member: u32,
    role: &DefiningRole,
) {
    let Operand::Entity(id) = operand else {
        panic!("the operand is not a sketch entity")
    };
    let point = result
        .ir()
        .design
        .sketch_entities
        .iter()
        .find(|entity| &entity.id == id)
        .unwrap();
    assert_eq!(point.roles.len(), 1);
    assert_eq!(&point.roles[0].role, role);
    assert!(point.roles[0].of.as_str().ends_with(&format!("#{member}")));
}

#[test]
fn one_line_states_its_length_or_its_extent_along_an_axis() {
    for form in OLDER {
        for (orientation, value, axis) in [
            (ALIGNED, 0.005, DistanceAxis::Aligned),
            (HORIZONTAL, 0.003, DistanceAxis::Horizontal),
            (VERTICAL, 0.004, DistanceAxis::Vertical),
        ] {
            let result = older_doc(older_dim(form, 1, orientation, &[(SLANTED, 0)], value));
            let (stated, length, [a, b]) = distance(&result);
            assert_eq!(stated, axis);
            assert!((length - value * 1000.0).abs() < 1e-9);
            assert_point(&result, a, SLANTED, &DefiningRole::Start);
            assert_point(&result, b, SLANTED, &DefiningRole::End);
            assert_eq!(
                charges(&result, SolidEdgeLossCode::SketchDimensionDrivingAssumed),
                matches!(form, (92, 30) | (88, 22)),
                "{form:?}"
            );
            assert_checks(&result);
        }
    }
}

#[test]
fn an_extent_against_the_axis_starts_at_the_end_of_the_line() {
    for form in OLDER {
        for (orientation, value, axis) in [
            (HORIZONTAL, 0.003, DistanceAxis::Horizontal),
            (VERTICAL, 0.004, DistanceAxis::Vertical),
        ] {
            let result = decode(build_doc(
                &[SLANTED, DIMENSION],
                vec![
                    (SLANTED, "CLSID_JLine2d", line_body(0.003, 0.004, 0.0, 0.0)),
                    (
                        DIMENSION,
                        "CLSID_JDim",
                        older_dim(form, 1, orientation, &[(SLANTED, 0)], value),
                    ),
                ],
            ));
            let (stated, length, [a, b]) = distance(&result);
            assert_eq!(stated, axis);
            assert!((length - value * 1000.0).abs() < 1e-9);
            assert_point(&result, a, SLANTED, &DefiningRole::End);
            assert_point(&result, b, SLANTED, &DefiningRole::Start);
            assert_checks(&result);
        }
    }
}

#[test]
fn one_line_refuses_a_value_that_is_not_its_length_or_the_selected_extent() {
    for form in OLDER {
        for (orientation, value) in [
            (ALIGNED, 0.003),
            (HORIZONTAL, 0.004),
            (VERTICAL, 0.003),
            (ALIGNED, 0.0061),
        ] {
            let result = older_doc(older_dim(form, 1, orientation, &[(SLANTED, 0)], value));
            assert_refused(&result, SolidEdgeLossCode::SketchRelationDisagrees);
        }
    }
}

#[test]
fn current_records_keep_the_refusal_of_an_extent() {
    for base in CURRENT {
        let dimension = older_dim((base, 38), 1, HORIZONTAL, &[(SLANTED, 0)], 0.003);
        let result = older_doc(dimension);
        assert_refused(&result, SolidEdgeLossCode::SketchRelationDisagrees);
    }
}

#[test]
fn a_radius_reads_from_the_value_after_the_operand() {
    for form in OLDER {
        for (curve, radius) in [(CIRCLE, 0.005), (ARC, 0.006)] {
            let result = older_doc(older_dim(form, 2, 0, &[(curve, 0)], radius));
            let SketchRelation::Radial {
                of,
                measure: RadialMeasure::Radius,
                value,
            } = relation(&result)
            else {
                panic!("the dimension is not a radius")
            };
            assert!(of.as_str().ends_with(&format!("#{curve}")));
            let value = result.ir().dimension_value(value).unwrap().unwrap().get();
            assert!((value - radius * 1000.0).abs() < 1e-9);
            assert_checks(&result);
        }
        let result = older_doc(older_dim(form, 2, 0, &[(CIRCLE, 0)], 0.0061));
        assert_refused(&result, SolidEdgeLossCode::SketchRelationDisagrees);
    }
}

#[test]
fn a_diameter_reads_the_radius_and_the_state_of_the_header() {
    for form in OLDER {
        for driving in [true, false] {
            let mut dimension = older_dim(form, 4, 0, &[(CIRCLE, 0)], 0.005);
            dimension[15 - 8] = u8::from(driving);
            let result = older_doc(dimension);
            let SketchRelation::Radial {
                measure: RadialMeasure::Diameter,
                value,
                ..
            } = relation(&result)
            else {
                panic!("the dimension is not a diameter")
            };
            let stated = result.ir().dimension_value(value).unwrap().unwrap().get();
            assert!((stated - 10.0).abs() < 1e-9);
            let parameters = &result.ir().design.parameters;
            if driving {
                assert!(matches!(value, Dimension::Literal(_)));
                assert!(parameters.is_empty());
            } else {
                assert!(matches!(value, Dimension::Parameter(id) if id == &parameters[0].id));
                assert!(matches!(
                    parameters[0].definition,
                    ParameterDefinition::Driven
                ));
            }
            assert_checks(&result);
        }
    }
}

#[test]
fn two_selected_points_state_the_distance_of_the_orientation() {
    for form in [(112, 38), (100, 38), (92, 30)] {
        for (orientation, value, axis) in [
            (ALIGNED, 0.005, DistanceAxis::Aligned),
            (HORIZONTAL, 0.003, DistanceAxis::Horizontal),
            (VERTICAL, 0.004, DistanceAxis::Vertical),
        ] {
            let operands = [(FLAT, 1), (SLANTED, 2)];
            let result = older_doc(older_dim(form, 1, orientation, &operands, value));
            let (stated, length, [a, b]) = distance(&result);
            assert_eq!(stated, axis);
            assert!((length - value * 1000.0).abs() < 1e-9);
            assert_point(&result, a, FLAT, &DefiningRole::Start);
            assert_point(&result, b, SLANTED, &DefiningRole::End);
            assert_checks(&result);
        }
        let operands = [(FLAT, 1), (SLANTED, 2)];
        let result = older_doc(older_dim(form, 1, ALIGNED, &operands, 0.0061));
        assert_refused(&result, SolidEdgeLossCode::SketchRelationDisagrees);
    }
}

#[test]
fn two_points_without_a_selector_stay_unread() {
    for (orientation, value) in [
        (ALIGNED, 0.005),
        (HORIZONTAL, 0.003),
        (VERTICAL, 0.004),
        (ALIGNED, 0.0061),
    ] {
        let operands = [(FLAT, 0), (SLANTED, 0)];
        let result = older_doc(older_dim((88, 22), 1, orientation, &operands, value));
        assert_refused(&result, SolidEdgeLossCode::SketchRelationsUnread);
    }
}

#[test]
fn parallel_lines_state_their_distance_in_each_form() {
    for form in OLDER {
        let operands = [(SLANTED, 0), (PARALLEL, 0)];
        let result = older_doc(older_dim(form, 1, ALIGNED, &operands, 0.002));
        let (axis, length, [a, b]) = distance(&result);
        assert_eq!(axis, DistanceAxis::Aligned);
        assert!((length - 2.0).abs() < 1e-9);
        assert_curve(a, SLANTED);
        assert_curve(b, PARALLEL);
        assert_checks(&result);
    }
    let operands = [(SLANTED, 0), (PARALLEL, 0)];
    let result = older_doc(older_dim((88, 22), 1, ALIGNED, &operands, 0.0025));
    assert_refused(&result, SolidEdgeLossCode::SketchRelationsUnread);
}

#[test]
fn entries_without_a_selector_that_name_one_line_state_its_length_or_its_extent() {
    let operands = [(SLANTED, 0), (SLANTED, 0)];
    for (orientation, value, axis) in [
        (ALIGNED, 0.005, DistanceAxis::Aligned),
        (HORIZONTAL, 0.003, DistanceAxis::Horizontal),
        (VERTICAL, 0.004, DistanceAxis::Vertical),
    ] {
        let result = older_doc(older_dim((88, 22), 1, orientation, &operands, value));
        let (stated, length, _) = distance(&result);
        assert_eq!(stated, axis);
        assert!((length - value * 1000.0).abs() < 1e-9);
    }
    let result = older_doc(older_dim((88, 22), 1, ALIGNED, &operands, 0.0025));
    assert_refused(&result, SolidEdgeLossCode::SketchRelationsUnread);
}

#[test]
fn an_angle_reads_only_where_the_entry_stores_a_selector() {
    let angle = 4.0_f64.atan2(3.0);
    for form in [(112, 38), (100, 38), (92, 30)] {
        let operands = [(FLAT, 0), (SLANTED, 0)];
        let result = older_doc(older_dim(form, 3, 0, &operands, angle));
        let SketchRelation::Angle { value, .. } = relation(&result) else {
            panic!("the dimension is not an angle")
        };
        let stated = result.ir().dimension_value(value).unwrap().unwrap().get();
        assert!((stated - angle).abs() < 1e-9);
    }
    let operands = [(FLAT, 0), (SLANTED, 0)];
    let result = older_doc(older_dim((88, 22), 3, 0, &operands, angle));
    assert_refused(&result, SolidEdgeLossCode::SketchRelationsUnread);
}

#[test]
fn a_reference_line_measures_to_the_selected_point_of_a_thirty_byte_entry() {
    let form = (92, 30);
    // The end of the flat line is 10 mm * 4/5 from the slanted line.
    let mut dimension = older_dim(form, 1, ALIGNED, &[(SLANTED, 0), (FLAT, 2)], 0.008);
    let reference = 92 + 4 + 2 * 30 + 8;
    put_u32(&mut dimension, reference, SLANTED);
    let result = older_doc(dimension.clone());
    let (_, length, [a, b]) = distance(&result);
    assert!((length - 8.0).abs() < 1e-9);
    assert_curve(a, SLANTED);
    assert_point(&result, b, FLAT, &DefiningRole::End);

    put_u32(&mut dimension, reference, 999);
    let result = older_doc(dimension);
    assert_refused(&result, SolidEdgeLossCode::SketchRelationsUnread);
}

#[test]
fn point_indices_precede_the_selectors_of_the_same_record() {
    let mut dimension = older_dim((112, 38), 1, ALIGNED, &[(SLANTED, 1), (FLAT, 1)], 0.01);
    put_u32(&mut dimension, 116 + 38 + 18, 1);
    let result = older_doc(dimension);
    let (_, length, [a, b]) = distance(&result);
    assert!((length - 10.0).abs() < 1e-9);
    assert_point(&result, a, SLANTED, &DefiningRole::Start);
    assert_point(&result, b, FLAT, &DefiningRole::End);
    assert!(!charges(
        &result,
        SolidEdgeLossCode::SketchDimensionPointsAssumed
    ));
}

#[test]
fn point_indices_use_the_measure_flags() {
    for (orientation, value, axis) in [
        (HORIZONTAL, 0.003, DistanceAxis::Horizontal),
        (VERTICAL, 0.004, DistanceAxis::Vertical),
    ] {
        let operands = [(FLAT, 0), (SLANTED, 0)];
        let mut dimension = older_dim((112, 38), 1, orientation, &operands, value);
        dimension[17 - 8] = 1;
        put_u32(&mut dimension, 116 + 38 + 18, 1);
        let result = older_doc(dimension);
        let (stated, length, [a, b]) = distance(&result);
        assert_eq!(stated, axis);
        assert!((length - value * 1000.0).abs() < 1e-9);
        assert_point(&result, a, FLAT, &DefiningRole::Start);
        assert_point(&result, b, SLANTED, &DefiningRole::End);
    }
}

/// The start of the flat line is 5 mm from the end of the slanted line. The
/// midpoint of the flat line is 5 mm from the start of the slanted line.
#[test]
fn selectors_that_give_the_value_at_other_points_charge_the_point_indices() {
    for (selectors, assumed) in [([0x20, 1], true), ([1, 2], false)] {
        let operands = [(FLAT, selectors[0]), (SLANTED, selectors[1])];
        let mut dimension = older_dim((112, 38), 1, ALIGNED, &operands, 0.005);
        put_u32(&mut dimension, 116 + 38 + 18, 1);
        let result = older_doc(dimension);
        let (_, length, [a, b]) = distance(&result);
        assert!((length - 5.0).abs() < 1e-9);
        assert_point(&result, a, FLAT, &DefiningRole::Start);
        assert_point(&result, b, SLANTED, &DefiningRole::End);
        assert_eq!(
            charges(&result, SolidEdgeLossCode::SketchDimensionPointsAssumed),
            assumed
        );
        assert_checks(&result);
    }
}

#[test]
fn parallel_lines_charge_no_points() {
    let operands = [(SLANTED, 1), (PARALLEL, 1)];
    let mut dimension = older_dim((112, 38), 1, ALIGNED, &operands, 0.002);
    put_u32(&mut dimension, 116 + 18, 1);
    put_u32(&mut dimension, 116 + 38 + 18, 1);
    let result = older_doc(dimension);
    let (_, _, [a, b]) = distance(&result);
    assert_curve(a, SLANTED);
    assert_curve(b, PARALLEL);
    assert!(!charges(
        &result,
        SolidEdgeLossCode::SketchDimensionPointsAssumed
    ));
}

/// The value of the older form overlaps the operand identifier of the forms at
/// 136 and 124. Its low two bytes are zero, so it keeps that identifier.
const DECOY_VALUE: f64 = 0.007_812_5;

/// Each current record also fits an older form, which names another line with an
/// agreeing value. The order of the forms selects the current one: it is the
/// first that has a count in range, a curve and a value in the record. The older
/// form of the records at 136 and 104 is the one at 92, because the count at 136
/// and the selector of the form at 104 overlap the value of the form at 88.
#[test]
fn a_current_record_that_also_fits_an_older_form_selects_the_current_form() {
    let document = |dimension: Vec<u8>| {
        decode(build_doc(
            &[200, 201, 300],
            vec![
                (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
                (201, "CLSID_JLine2d", line_body(0.0, 0.0, 0.0, DECOY_VALUE)),
                (300, "CLSID_JDim", dimension),
            ],
        ))
    };
    for base in CURRENT {
        let form = if matches!(base, 136 | 104) {
            (92, 30)
        } else {
            (88, 22)
        };
        let decoy = older_dim(form, 1, ALIGNED, &[(201, 0)], DECOY_VALUE);
        let result = document(decoy.clone());
        let (_, length, [a, _]) = distance(&result);
        assert!((length - DECOY_VALUE * 1000.0).abs() < 1e-9);
        assert_point(&result, a, 201, &DefiningRole::Start);
        for (value, agrees) in [(0.01, true), (0.02, false)] {
            let mut dimension = decoy.clone();
            put_older(&mut dimension, (base, 38), &[(200, 0)], value);
            let mut both = dimension.clone();
            put_older(&mut both, form, &[(201, 0)], DECOY_VALUE);
            assert_eq!(both, dimension, "the record fits both forms");
            let result = document(dimension);
            if agrees {
                let (_, length, [a, _]) = distance(&result);
                assert!((length - 10.0).abs() < 1e-9);
                assert_point(&result, a, 200, &DefiningRole::Start);
            } else {
                assert!(charges(&result, SolidEdgeLossCode::SketchRelationDisagrees));
                assert!(result.ir().design.sketch_constraints.is_empty());
            }
        }
    }
}

#[test]
fn an_older_record_that_fits_two_forms_selects_the_agreeing_value() {
    for (compact, reduced, expected) in [
        (0.0061, 0.005, Some((SLANTED, 5.0))),
        (0.01, 0.0061, Some((FLAT, 10.0))),
        (0.01, 0.005, Some((FLAT, 10.0))),
        (0.0061, 0.0062, None),
    ] {
        let mut dimension = older_dim((92, 30), 1, ALIGNED, &[(FLAT, 0)], compact);
        put_older(&mut dimension, (100, 38), &[(SLANTED, 0)], reduced);
        let result = older_doc(dimension);
        if let Some((line, expected)) = expected {
            let (_, length, [a, _]) = distance(&result);
            assert!((length - expected).abs() < 1e-9);
            assert_point(&result, a, line, &DefiningRole::Start);
        } else {
            assert_refused(&result, SolidEdgeLossCode::SketchRelationDisagrees);
        }
    }
}

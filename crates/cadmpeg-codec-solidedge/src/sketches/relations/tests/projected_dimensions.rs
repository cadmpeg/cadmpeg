// SPDX-License-Identifier: Apache-2.0
//! Dimensions between a sketch curve and the curve of a topology proxy (§5.5).
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, DistanceAxis, Operand, Planar, PlanarCurve, SketchRelation,
};
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::design::selection::PrincipalEntity;

use super::super::origin_proxy::{G2D_ARC_MARKER, G2D_CIRCLE_MARKER, G2D_LINE_MARKER};
use super::projected::{
    assumed_uses, line_proxy, plane_proxy, reading, related, relation, witness, Reading, ARC,
    EDGE_TAG, LINE, PLANE_BYTE, PROXY, PROXY_ID,
};
use super::sketch_dimensions::charges;
use super::{arc_body, build_doc, line_body, make_g2d_proxy, put_f64, put_u32};
use crate::loss::SolidEdgeLossCode;
use crate::test_support::decode;

pub(super) const DIM: &str = "CLSID_JDim";
pub(super) const CURVE: u32 = 200;
pub(super) const DIMENSION: u32 = 300;
const PLANE: u32 = 410;

pub(super) const LINEAR: u8 = 1;
const ANGLE: u8 = 3;
const TO_REFERENCE: u8 = 9;

pub(super) const HORIZONTAL: u8 = 0x00;
pub(super) const ALIGNED: u8 = 0x01;
pub(super) const VERTICAL: u8 = 0x04;

pub(super) const FIRST: u32 = 0x1;
pub(super) const SECOND: u32 = 0x2;
const CENTER: u32 = 0x4;
const MIDDLE: u32 = 0x20;

/// The offset of the operand count and the length of an entry.
pub(super) type Form = (usize, usize);
pub(super) const CURRENT: Form = (144, 38);

/// The projected line from (1, 2) to (9, 6) mm.
pub(super) const SLOPED: [f64; 4] = [0.001, 0.002, 0.009, 0.006];

/// The sketch line from (20, 7) to (30, 31) mm. From its start to the end of
/// [`SLOPED`] is 11 mm along x and 1 mm along y.
pub(super) fn steep() -> (u32, &'static str, Vec<u8>) {
    (CURVE, LINE, line_body(0.02, 0.007, 0.03, 0.031))
}

/// Metres from the start of [`steep`] to the line of [`SLOPED`].
fn start_to_sloped() -> f64 {
    0.009 / 5.0_f64.sqrt()
}

/// Metres from the end of [`SLOPED`] to the line of [`steep`].
fn end_to_steep() -> f64 {
    0.254 / 26.0
}

/// A driving dimension between two operands, with `reference` in the word before
/// the value.
pub(super) fn dimension(
    (base, width): Form,
    (kind, orientation): (u8, u8),
    operands: [(u32, u32); 2],
    value: f64,
    reference: u32,
) -> Vec<u8> {
    let mut body = vec![0_u8; 300 - 8];
    body[0] = kind;
    body[11 - 8] = orientation;
    body[15 - 8] = 1;
    put_u32(&mut body, base, 2);
    for (index, (entity, selector)) in operands.into_iter().enumerate() {
        let entry = base + 4 + index * width;
        put_u32(&mut body, entry, entity);
        if width > 26 {
            put_u32(&mut body, entry + 26, selector);
        }
    }
    let end = base + 4 + 2 * width;
    if reference != 0 {
        put_u32(&mut body, end + 8, reference);
    }
    put_f64(&mut body, end + 16, value);
    body
}

/// `curve` and `proxy` in both stored orders.
pub(super) fn both_orders(curve: u32, proxy: u32) -> [[(u32, u32); 2]; 2] {
    [
        [(CURVE, curve), (PROXY_ID, proxy)],
        [(PROXY_ID, proxy), (CURVE, curve)],
    ]
}

/// The distance of the one dimension: its axis, its value in millimetres and its
/// operands.
pub(super) fn distance(
    result: &DecodeResult,
) -> (DistanceAxis<Planar>, f64, [&Operand<Planar>; 2]) {
    assert_eq!(reading(result), Reading::Stated);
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

fn is_doubled(result: &DecodeResult) -> bool {
    matches!(
        relation(result),
        SketchRelation::Distance {
            doubled: Some(true),
            ..
        }
    )
}

/// The projected operand and the sketch operand of a distance.
pub(super) fn split([a, b]: [&Operand<Planar>; 2]) -> (&Operand<Planar>, &Operand<Planar>) {
    if matches!(a, Operand::Entity(_)) {
        (b, a)
    } else {
        (a, b)
    }
}

pub(super) fn assert_whole_curve(operand: &Operand<Planar>) {
    let Operand::Entity(id) = operand else {
        panic!("the operand is not a sketch entity")
    };
    assert!(id.as_str().ends_with(&format!("#{CURVE}")));
}

/// Checks that `operand` is a point of the sketch at `(u, v)` mm.
pub(super) fn assert_point(result: &DecodeResult, operand: &Operand<Planar>, [u, v]: [f64; 2]) {
    let Operand::Entity(id) = operand else {
        panic!("the operand is not a sketch entity")
    };
    let entities = &result.ir().design.sketch_entities;
    let entity = entities.iter().find(|entity| &entity.id == id).unwrap();
    let Some(PlanarCurve::Point(point)) = entity.definition.solved_curve() else {
        panic!("the operand is not a point")
    };
    assert!((point.get().u - u).abs() < 1e-9 && (point.get().v - v).abs() < 1e-9);
}

pub(super) fn assert_witness_point(operand: &Operand<Planar>, [u, v]: [f64; 2]) {
    let point = witness(operand).point.unwrap().get();
    assert!((point.x - u).abs() < 1e-9 && (point.y - v).abs() < 1e-9);
}

/// A dimension between a sketch line from (3, 4) to (9, 12) mm and the plane
/// y = 0, whose proxy holds `line`.
fn to_plane((last, line): (u8, [f64; 4]), body: Vec<u8>) -> DecodeResult {
    let mut plane = [0_u8; 100];
    plane[37 + 8..37 + 16].copy_from_slice(&(-1.0_f64).to_le_bytes());
    decode(build_doc(
        &[CURVE, DIMENSION],
        vec![
            (CURVE, LINE, line_body(0.003, 0.004, 0.009, 0.012)),
            (DIMENSION, DIM, body),
            (PROXY_ID, PROXY, plane_proxy(last, line)),
            (PLANE, "ReferencePlaneObject", plane[8..].to_vec()),
        ],
    ))
}

/// The drawn line of the plane, from (-5, 0) to (11, 0) mm.
const DRAWN: (u8, [f64; 4]) = (PLANE_BYTE, [-0.005, 0.0, 0.011, 0.0]);

#[test]
fn two_selected_points_state_the_distance_of_the_orientation() {
    for (orientation, value, axis) in [
        (HORIZONTAL, 0.011, DistanceAxis::Horizontal),
        (VERTICAL, 0.001, DistanceAxis::Vertical),
        (ALIGNED, 0.011_f64.hypot(0.001), DistanceAxis::Aligned),
    ] {
        for (operands, proxy_first) in both_orders(FIRST, SECOND).into_iter().zip([false, true]) {
            let body = dimension(CURRENT, (LINEAR, orientation), operands, value, 0);
            let result = related(vec![steep()], (DIM, body), line_proxy(SLOPED));
            let (stated, length, [a, b]) = distance(&result);
            assert_eq!(stated, axis);
            assert!((length - value * 1000.0).abs() < 1e-9);
            // The projected point has the lower x and y, so an axis distance
            // starts there.
            let projected_first = proxy_first || orientation != ALIGNED;
            assert_eq!(matches!(a, Operand::Model(_)), projected_first);
            let (projected, point) = split([a, b]);
            assert_witness_point(projected, [9.0, 6.0]);
            assert_point(&result, point, [20.0, 7.0]);
            assert_eq!(assumed_uses(&result), 0);
        }
    }
}

#[test]
fn a_reference_word_names_the_line_of_the_distance() {
    for form in [CURRENT, (124, 38)] {
        for operands in both_orders(FIRST, SECOND) {
            let state = |value, reference| {
                let body = dimension(form, (LINEAR, HORIZONTAL), operands, value, reference);
                related(vec![steep()], (DIM, body), line_proxy(SLOPED))
            };
            let from_proxy = state(start_to_sloped(), PROXY_ID);
            let (axis, _, stated) = distance(&from_proxy);
            assert_eq!(axis, DistanceAxis::Aligned);
            let (projected, point) = split(stated);
            assert!(witness(projected).point.is_none());
            assert_point(&from_proxy, point, [20.0, 7.0]);

            let from_curve = state(end_to_steep(), CURVE);
            let (axis, length, stated) = distance(&from_curve);
            assert_eq!(axis, DistanceAxis::Aligned);
            assert!((length - end_to_steep() * 1000.0).abs() < 1e-9);
            let (projected, line) = split(stated);
            assert_witness_point(projected, [9.0, 6.0]);
            assert_whole_curve(line);
            assert_eq!(assumed_uses(&from_curve), 0);

            // The distance along x does not apply with a reference line.
            for reference in [CURVE, PROXY_ID] {
                assert_eq!(reading(&state(0.011, reference)), Reading::Disagrees);
            }
            assert_eq!(reading(&state(end_to_steep(), 999)), Reading::Unread);
            assert_eq!(reading(&state(start_to_sloped(), 999)), Reading::Stated);
        }
    }
}

#[test]
fn a_projected_point_at_a_distance_from_the_sketch_line_is_assumed_without_a_reference() {
    let body = dimension(
        CURRENT,
        (LINEAR, HORIZONTAL),
        [(CURVE, FIRST), (PROXY_ID, SECOND)],
        end_to_steep(),
        0,
    );
    let result = related(vec![steep()], (DIM, body), line_proxy(SLOPED));
    let (_, _, [line, projected]) = distance(&result);
    assert_whole_curve(line);
    assert_witness_point(projected, [9.0, 6.0]);
    assert_eq!(assumed_uses(&result), 1);
}

#[test]
fn a_sketch_point_is_at_a_distance_from_a_projected_line_of_each_tag() {
    for (header, older) in [
        (EDGE_TAG, false),
        ([0xC8, 0x02, 0x93, 0x46, 0x02], false),
        ([0xC8, 0x04, 0x93, 0x49, 0x02], false),
        ([0xC8, 0x0B, 0x93, 0x07, 0x00], false),
        ([0xC8, 0x02, 0x93, 0x42, 0xFF], true),
        ([0xC8, 0x02, 0x93, 0x46, 0xFF], true),
        ([0xC8, 0x04, 0x93, 0x48, 0x03], true),
    ] {
        for operands in both_orders(FIRST, 0) {
            let body = dimension(
                CURRENT,
                (LINEAR, HORIZONTAL),
                operands,
                start_to_sloped(),
                0,
            );
            let proxy = make_g2d_proxy(header, &G2D_LINE_MARKER, &SLOPED, None);
            let result = related(vec![steep()], (DIM, body), proxy);
            let (axis, _, stated) = distance(&result);
            assert_eq!(axis, DistanceAxis::Aligned);
            let (projected, point) = split(stated);
            assert!(witness(projected).point.is_none());
            assert_point(&result, point, [20.0, 7.0]);
            assert_eq!(
                charges(&result, SolidEdgeLossCode::SketchProxyTagAssumed),
                older,
                "{header:02x?}"
            );
        }
    }
}

#[test]
fn parallel_lines_and_first_points_read_without_a_selector() {
    let level = (CURVE, LINE, line_body(0.0, 0.003, 0.02, 0.003));
    for (curve, value, expected) in [
        (level.clone(), 0.003, Reading::Stated),
        (level, 0.004, Reading::Disagrees),
        (steep(), 0.007, Reading::Stated),
        (steep(), 0.05, Reading::Disagrees),
    ] {
        for operands in both_orders(0, 0) {
            let body = dimension((88, 22), (LINEAR, ALIGNED), operands, value, 0);
            let proxy = line_proxy([0.001, 0.0, 0.009, 0.0]);
            let result = related(vec![curve.clone()], (DIM, body), proxy);
            assert_eq!(reading(&result), expected, "{value}");
        }
    }
}

/// A 22-byte form dimension with the point indices of the sketch line and of the
/// projected line.
fn indexed(
    orientation: u8,
    (curve, proxy): (u32, u32),
    proxy_first: bool,
    value: f64,
    reference: u32,
) -> DecodeResult {
    let operands = both_orders(0, 0)[usize::from(proxy_first)];
    let form = (88, 22);
    let mut body = dimension(form, (LINEAR, orientation), operands, value, reference);
    let indices = if proxy_first {
        [proxy, curve]
    } else {
        [curve, proxy]
    };
    put_u32(&mut body, 92 + 18, indices[0]);
    put_u32(&mut body, 92 + 22 + 18, indices[1]);
    related(vec![steep()], (DIM, body), line_proxy(SLOPED))
}

#[test]
fn a_short_entry_names_points_of_the_sketch_line_and_of_the_projected_line() {
    let points = SolidEdgeLossCode::SketchDimensionPointsAssumed;
    for proxy_first in [false, true] {
        for (orientation, indices, value, axis, at, projected_at) in [
            (
                HORIZONTAL,
                (0, 1),
                0.011,
                DistanceAxis::Horizontal,
                [20.0, 7.0],
                [9.0, 6.0],
            ),
            (
                VERTICAL,
                (0, 1),
                0.001,
                DistanceAxis::Vertical,
                [20.0, 7.0],
                [9.0, 6.0],
            ),
            (
                HORIZONTAL,
                (1, 0),
                0.029,
                DistanceAxis::Horizontal,
                [30.0, 31.0],
                [1.0, 2.0],
            ),
            // The middle of the projected line is at (5, 4) mm.
            (
                HORIZONTAL,
                (0, 2),
                0.015,
                DistanceAxis::Horizontal,
                [20.0, 7.0],
                [5.0, 4.0],
            ),
        ] {
            let result = indexed(orientation, indices, proxy_first, value, 0);
            let (stated, length, operands) = distance(&result);
            assert_eq!(stated, axis);
            assert!((length - value * 1000.0).abs() < 1e-9);
            let (projected, point) = split(operands);
            assert_witness_point(projected, projected_at);
            assert_point(&result, point, at);
            assert_eq!(charges(&result, points), indices.1 == 2);
            assert!(charges(
                &result,
                SolidEdgeLossCode::SketchDimensionDrivingAssumed
            ));
        }

        let from_proxy = indexed(HORIZONTAL, (0, 1), proxy_first, start_to_sloped(), PROXY_ID);
        let (projected, point) = split(distance(&from_proxy).2);
        assert!(witness(projected).point.is_none());
        assert_point(&from_proxy, point, [20.0, 7.0]);

        let from_curve = indexed(HORIZONTAL, (0, 1), proxy_first, end_to_steep(), CURVE);
        let (projected, line) = split(distance(&from_curve).2);
        assert_witness_point(projected, [9.0, 6.0]);
        assert_whole_curve(line);

        for (indices, value, expected) in [
            ((0, 0), 0.011, Reading::Disagrees),
            ((0, 2), 0.011, Reading::Unread),
            ((0, 5), 0.011, Reading::Unread),
        ] {
            let result = indexed(HORIZONTAL, indices, proxy_first, value, 0);
            assert_eq!(reading(&result), expected, "{indices:?}");
            assert!(!charges(&result, points));
        }
    }
}

#[test]
fn a_point_index_names_a_point_of_the_projected_curve() {
    let mut body = dimension(
        (112, 38),
        (LINEAR, HORIZONTAL),
        [(CURVE, 0), (PROXY_ID, 0)],
        0.011,
        0,
    );
    body[17 - 8] = 1;
    // Index 0 is the start of the sketch line, and 1 the end of the projected.
    put_u32(&mut body, 116 + 38 + 18, 1);
    let result = related(vec![steep()], (DIM, body), line_proxy(SLOPED));
    let (axis, _, stated) = distance(&result);
    assert_eq!(axis, DistanceAxis::Horizontal);
    let (projected, point) = split(stated);
    assert_witness_point(projected, [9.0, 6.0]);
    assert_point(&result, point, [20.0, 7.0]);
    assert!(!charges(
        &result,
        SolidEdgeLossCode::SketchDimensionPointsAssumed
    ));
}

/// Both ends of the sketch line are 3 mm from the projected line. The point
/// index is that of the start.
#[test]
fn the_selectors_precede_the_point_indices_of_a_projected_curve() {
    for (selector, at, assumed) in [(SECOND, -3.0, true), (FIRST, 3.0, false)] {
        let operands = [(CURVE, selector), (PROXY_ID, 0)];
        let body = dimension((112, 38), (LINEAR, ALIGNED), operands, 0.003, 0);
        let result = related(
            vec![(CURVE, LINE, line_body(0.005, 0.003, 0.005, -0.003))],
            (DIM, body),
            line_proxy([0.0, 0.0, 0.01, 0.0]),
        );
        let (_, _, [point, _]) = distance(&result);
        assert_point(&result, point, [5.0, at]);
        assert_eq!(
            charges(&result, SolidEdgeLossCode::SketchDimensionPointsAssumed),
            assumed
        );
    }
}

#[test]
fn an_angle_reads_between_a_sketch_line_and_a_projected_line() {
    let level = || vec![(CURVE, LINE, line_body(0.0, 0.03, 0.02, 0.03))];
    // The projected line rises 4 mm over 8 mm.
    let angle = 0.5_f64.atan();
    for (operands, proxy_first) in both_orders(0, 0).into_iter().zip([false, true]) {
        for (value, expected) in [
            (angle, Reading::Stated),
            (std::f64::consts::PI - angle, Reading::Stated),
            (0.25, Reading::Disagrees),
        ] {
            let body = dimension(CURRENT, (ANGLE, 0), operands, value, 0);
            let result = related(level(), (DIM, body), line_proxy(SLOPED));
            assert_eq!(reading(&result), expected, "{value}");
            if expected != Reading::Stated {
                continue;
            }
            let SketchRelation::Angle {
                between: AngleOperands::Between([a, b]),
                value: stated,
                ..
            } = relation(&result)
            else {
                panic!("the dimension is not an angle")
            };
            assert_eq!(matches!(a, Operand::Model(_)), proxy_first);
            let (projected, line) = split([a, b]);
            assert!(witness(projected).point.is_none());
            assert_whole_curve(line);
            let stated = result.ir().dimension_value(stated).unwrap().unwrap().get();
            assert!((stated - value).abs() < 1e-9);
        }
    }
}

#[test]
fn an_angle_reads_between_a_sketch_line_and_a_reference_plane() {
    let angle = 8.0_f64.atan2(6.0);
    for (last, older) in [(PLANE_BYTE, false), (0x01, true)] {
        let operands = [(CURVE, 0), (PROXY_ID, 0)];
        let body = dimension(CURRENT, (ANGLE, 0), operands, angle, 0);
        let result = to_plane((last, DRAWN.1), body);
        assert_eq!(reading(&result), Reading::Stated);
        let SketchRelation::Angle {
            between: AngleOperands::Between([Operand::Entity(_), plane]),
            ..
        } = relation(&result)
        else {
            panic!("the dimension is not an angle to a plane")
        };
        let resolved = matches!(plane, Operand::Frame(PrincipalEntity::XAxis));
        assert_eq!(resolved, !older);
        assert_eq!(
            charges(&result, SolidEdgeLossCode::SketchProxyTagAssumed),
            older
        );
    }
}

#[test]
fn an_angle_to_a_projected_arc_is_unread() {
    let arc = [0.009, 0.007, 0.002];
    let proxy = make_g2d_proxy(EDGE_TAG, &G2D_ARC_MARKER, &arc, Some((1, 0.0, 1.0)));
    let operands = [(CURVE, 0), (PROXY_ID, 0)];
    let body = dimension(CURRENT, (ANGLE, 0), operands, 1.0, 0);
    let result = related(vec![steep()], (DIM, body), proxy);
    assert_eq!(reading(&result), Reading::Unread);
}

#[test]
fn kind_nine_is_twice_the_distance_from_its_reference_line() {
    let assumed =
        |result: &DecodeResult| charges(result, SolidEdgeLossCode::SketchDimensionKindAssumed);
    for (orientation, value, reference, expected) in [
        (0x06, 0.004, PROXY_ID, Reading::Stated),
        (0x0E, 0.004, PROXY_ID, Reading::Stated),
        (0x06, 0.005, PROXY_ID, Reading::Disagrees),
        (0x08, 0.004, 0, Reading::Stated),
        (0x08, 0.005, 0, Reading::Disagrees),
        (0x06, 0.004, 999, Reading::Unread),
    ] {
        for operands in both_orders(FIRST, 0) {
            let kind = (TO_REFERENCE, orientation);
            let body = dimension(CURRENT, kind, operands, value, reference);
            let result = to_plane(DRAWN, body);
            assert_eq!(assumed(&result), expected == Reading::Stated);
            if expected != Reading::Stated {
                assert_eq!(reading(&result), expected, "{value} {reference}");
                continue;
            }
            let (axis, length, stated) = distance(&result);
            assert_eq!(axis, DistanceAxis::Aligned);
            assert!((length - 8.0).abs() < 1e-9);
            assert!(is_doubled(&result));
            let (plane, point) = split(stated);
            assert!(matches!(plane, Operand::Frame(PrincipalEntity::XAxis)));
            assert_point(&result, point, [3.0, 4.0]);
        }
    }
}

#[test]
fn kind_nine_without_a_reference_line_is_twice_the_distance_of_its_points() {
    for form in [CURRENT, (100, 38)] {
        for (orientation, value, axis) in [
            (0x08, 0.011, DistanceAxis::Horizontal),
            (0x04, 0.001, DistanceAxis::Vertical),
        ] {
            let operands = [(CURVE, FIRST), (201, SECOND)];
            let body = dimension(form, (TO_REFERENCE, orientation), operands, value, 0);
            let result = steep_and_sloped(body);
            let (stated, length, [a, b]) = distance(&result);
            assert_eq!(stated, axis);
            assert!((length - 2000.0 * value).abs() < 1e-9);
            assert!(is_doubled(&result));
            assert_point(&result, a, [9.0, 6.0]);
            assert_point(&result, b, [20.0, 7.0]);
        }
    }
}

#[test]
fn the_trailing_value_of_kind_nine_is_twice_its_distance() {
    let assumed = SolidEdgeLossCode::SketchDimensionKindAssumed;
    for (kind, trailing, expected, charged) in [
        (TO_REFERENCE, 0.008, Reading::Stated, false),
        (TO_REFERENCE, 0.0, Reading::Stated, true),
        (TO_REFERENCE, 0.004, Reading::Unread, false),
        (LINEAR, 0.004, Reading::Stated, false),
    ] {
        let operands = [(CURVE, FIRST), (PROXY_ID, 0)];
        let mut body = dimension(CURRENT, (kind, 0x06), operands, 0.004, PROXY_ID);
        body.extend_from_slice(&f64::to_le_bytes(trailing));
        body.extend_from_slice(&[0x01, 0x00, 0x01, 0x00]);
        let result = to_plane(DRAWN, body);
        assert_eq!(reading(&result), expected, "{kind} {trailing}");
        assert_eq!(charges(&result, assumed), charged, "{kind} {trailing}");
        if expected == Reading::Stated {
            let doubled = kind == TO_REFERENCE;
            let (_, length, _) = distance(&result);
            assert!((length - if doubled { 8.0 } else { 4.0 }).abs() < 1e-9);
            assert_eq!(is_doubled(&result), doubled);
        }
    }
}

#[test]
fn a_dimension_reads_a_proxy_with_an_older_variant() {
    for (header, form, value) in [
        ([0xC8, 0x02, 0x01, 0x42, 0xFF], CURRENT, start_to_sloped()),
        ([0xC8, 0x04, 0x00, 0x48, 0x01], (100, 38), start_to_sloped()),
        ([0xC8, 0x0B, 0x00, 0x07, 0xFF], (92, 30), start_to_sloped()),
    ] {
        for operands in both_orders(FIRST, 0) {
            let body = dimension(form, (LINEAR, HORIZONTAL), operands, value, 0);
            let proxy = make_g2d_proxy(header, &G2D_LINE_MARKER, &SLOPED, None);
            let result = related(vec![steep()], (DIM, body), proxy);
            let (axis, _, stated) = distance(&result);
            assert_eq!(axis, DistanceAxis::Aligned, "{header:02x?}");
            let (projected, point) = split(stated);
            assert!(witness(projected).point.is_none());
            assert_point(&result, point, [20.0, 7.0]);
            assert!(charges(&result, SolidEdgeLossCode::SketchProxyTagAssumed));
        }
    }
}

#[test]
fn kind_nine_reads_between_two_sketch_curves_with_a_reference_line() {
    let document = |reference| {
        let operands = [(CURVE, 0), (201, SECOND)];
        let kind = (TO_REFERENCE, 0x06);
        decode(build_doc(
            &[CURVE, 201, DIMENSION],
            vec![
                (CURVE, LINE, line_body(0.0, 0.0, 0.02, 0.0)),
                (201, LINE, line_body(0.001, 0.002, 0.004, 0.006)),
                (
                    DIMENSION,
                    DIM,
                    dimension(CURRENT, kind, operands, 0.006, reference),
                ),
            ],
        ))
    };
    let result = document(CURVE);
    let (_, length, [line, point]) = distance(&result);
    assert!((length - 12.0).abs() < 1e-9);
    assert!(is_doubled(&result));
    assert_whole_curve(line);
    assert_point(&result, point, [4.0, 6.0]);
    assert!(charges(
        &result,
        SolidEdgeLossCode::SketchDimensionKindAssumed
    ));
    assert_eq!(reading(&document(0)), Reading::Unread);
}

#[test]
fn a_drawn_end_of_a_reference_plane_states_no_distance() {
    // From the start of the sketch line to the drawn end is 8 mm along x. From
    // the drawn end to the sketch line is 8.8 mm.
    for (value, reference, expected) in [
        (0.008, 0, Reading::Unread),
        (0.0088, CURVE, Reading::Unread),
        (0.0088, 0, Reading::Unread),
        (0.004, 0, Reading::Stated),
        (0.009, 0, Reading::Disagrees),
    ] {
        for operands in both_orders(FIRST, SECOND) {
            let body = dimension(CURRENT, (LINEAR, HORIZONTAL), operands, value, reference);
            let result = to_plane(DRAWN, body);
            assert_eq!(reading(&result), expected, "{value} {reference}");
            if expected == Reading::Stated {
                let (_, _, stated) = distance(&result);
                let (plane, _) = split(stated);
                assert!(matches!(plane, Operand::Frame(PrincipalEntity::XAxis)));
            }
        }
    }
}

#[test]
fn the_middle_of_a_reference_plane_is_a_point() {
    // The middle is at (3, 0) mm, and the end of the sketch line at x = 9 mm.
    let operands = [(CURVE, SECOND), (PROXY_ID, MIDDLE)];
    let body = dimension(CURRENT, (LINEAR, HORIZONTAL), operands, 0.006, 0);
    let result = to_plane(DRAWN, body);
    let (axis, _, stated) = distance(&result);
    assert_eq!(axis, DistanceAxis::Horizontal);
    let (projected, point) = split(stated);
    assert_witness_point(projected, [3.0, 0.0]);
    assert_point(&result, point, [9.0, 12.0]);
}

#[test]
fn a_value_that_no_reading_gives_disagrees() {
    for form in [CURRENT, (124, 38), (112, 38), (100, 38), (92, 30)] {
        for selectors in [(FIRST, SECOND), (FIRST, 0), (0, SECOND), (0, 0)] {
            for operands in both_orders(selectors.0, selectors.1) {
                let body = dimension(form, (LINEAR, ALIGNED), operands, 0.05, 0);
                let result = related(vec![steep()], (DIM, body), line_proxy(SLOPED));
                assert_eq!(
                    reading(&result),
                    Reading::Disagrees,
                    "{form:?} {selectors:?}"
                );
            }
        }
    }
}

#[test]
fn the_center_and_an_extreme_point_of_a_projected_arc_are_points_by_assumption() {
    // The centre is 11 mm from the start of the sketch line along x.
    let arc = [0.009, 0.007, 0.002];
    for (selector, extreme) in [(CENTER, false), (0x100, true)] {
        let proxy = make_g2d_proxy(EDGE_TAG, &G2D_ARC_MARKER, &arc, Some((1, 0.0, 1.0)));
        let operands = [(CURVE, FIRST), (PROXY_ID, selector)];
        let body = dimension(CURRENT, (LINEAR, HORIZONTAL), operands, 0.011, 0);
        let result = related(vec![steep()], (DIM, body), proxy);
        let (axis, _, operands) = distance(&result);
        assert_eq!(axis, DistanceAxis::Horizontal);
        assert_witness_point(split(operands).0, [9.0, 7.0]);
        assert_eq!(assumed_uses(&result), 1);
        assert_eq!(
            charges(&result, SolidEdgeLossCode::SketchExtremePointAssumed),
            extreme
        );
    }
}

#[test]
fn an_aligned_distance_to_an_extreme_point_of_a_sketch_arc_is_unread() {
    let arc = arc_body(0.02, 0.007, 0.002, 1, 0.0, 1.0);
    for operands in both_orders(0x100, 0) {
        let body = dimension(CURRENT, (LINEAR, ALIGNED), operands, 0.05, 0);
        let result = related(
            vec![(CURVE, ARC, arc.clone())],
            (DIM, body),
            line_proxy(SLOPED),
        );
        assert_eq!(reading(&result), Reading::Unread);
    }
}

#[test]
fn a_proxy_without_one_marker_and_two_proxies_are_unread() {
    for (kind, value) in [(LINEAR, start_to_sloped()), (ANGLE, 0.5)] {
        let operands = [(CURVE, FIRST), (PROXY_ID, SECOND)];
        let body = dimension(CURRENT, (kind, ALIGNED), operands, value, 0);
        let mut twice = line_proxy(SLOPED);
        twice.extend_from_slice(&G2D_LINE_MARKER);
        twice.extend_from_slice(&[0_u8; 40]);
        for proxy in [make_g2d_proxy(EDGE_TAG, &[], &SLOPED, None), twice] {
            let result = related(vec![steep()], (DIM, body.clone()), proxy);
            assert_eq!(reading(&result), Reading::Unread);
        }

        let operands = [(PROXY_ID, FIRST), (401, FIRST)];
        let body = dimension(CURRENT, (kind, ALIGNED), operands, value, 0);
        let result = decode(build_doc(
            &[CURVE, DIMENSION],
            vec![
                steep(),
                (DIMENSION, DIM, body),
                (PROXY_ID, PROXY, line_proxy(SLOPED)),
                (401, PROXY, line_proxy([0.0, 0.0, 0.02, 0.0])),
            ],
        ));
        assert_eq!(reading(&result), Reading::Unread);
    }
}

#[test]
fn a_driven_dimension_to_a_projected_curve_keeps_its_state() {
    let operands = [(CURVE, FIRST), (PROXY_ID, SECOND)];
    let mut body = dimension(CURRENT, (LINEAR, HORIZONTAL), operands, 0.011, 0);
    body[15 - 8] = 0;
    let result = related(vec![steep()], (DIM, body), line_proxy(SLOPED));
    assert_eq!(reading(&result), Reading::Stated);
    assert!(matches!(
        result.ir().design.parameters[0].definition,
        ParameterDefinition::Driven
    ));
}

#[test]
fn an_older_record_measures_from_the_sketch_line_that_it_names() {
    for form in [(112, 38), (100, 38), (92, 30)] {
        for operands in both_orders(FIRST, SECOND) {
            let state = |value, reference| {
                let body = dimension(form, (LINEAR, HORIZONTAL), operands, value, reference);
                related(vec![steep()], (DIM, body), line_proxy(SLOPED))
            };
            let result = state(end_to_steep(), CURVE);
            let (axis, _, stated) = distance(&result);
            assert_eq!(axis, DistanceAxis::Aligned);
            let (projected, line) = split(stated);
            assert_witness_point(projected, [9.0, 6.0]);
            assert_whole_curve(line);
            assert_eq!(assumed_uses(&result), 0);
            assert_eq!(
                charges(&result, SolidEdgeLossCode::SketchDimensionDrivingAssumed),
                form == (92, 30)
            );

            // The start of the sketch line has this distance from the projected
            // line, but the record measures from the sketch line.
            let result = state(start_to_sloped(), CURVE);
            assert_eq!(reading(&result), Reading::Disagrees);
            let result = state(start_to_sloped(), PROXY_ID);
            assert_eq!(reading(&result), Reading::Stated);
            let result = state(start_to_sloped(), 999);
            assert_eq!(reading(&result), Reading::Unread);
        }
    }
}

#[test]
fn kind_nine_measures_from_the_sketch_line_that_it_names() {
    for (value, expected) in [
        (end_to_steep(), Reading::Stated),
        (start_to_sloped(), Reading::Disagrees),
    ] {
        for operands in both_orders(FIRST, SECOND) {
            let body = dimension(CURRENT, (TO_REFERENCE, 0x06), operands, value, CURVE);
            let result = related(vec![steep()], (DIM, body), line_proxy(SLOPED));
            assert_eq!(reading(&result), expected);
            let stated = expected == Reading::Stated;
            assert_eq!(
                charges(&result, SolidEdgeLossCode::SketchDimensionKindAssumed),
                stated
            );
            if stated {
                let (_, _, operands) = distance(&result);
                let (projected, line) = split(operands);
                assert_witness_point(projected, [9.0, 6.0]);
                assert_whole_curve(line);
            }
        }
    }
}

/// A dimension between [`steep`] and a sketch line with the ends of [`SLOPED`].
fn between_sketch_lines(
    form: Form,
    selectors: (u32, u32),
    value: f64,
    reference: u32,
) -> DecodeResult {
    let operands = [(CURVE, selectors.0), (201, selectors.1)];
    let kind = (LINEAR, HORIZONTAL);
    steep_and_sloped(dimension(form, kind, operands, value, reference))
}

/// The dimension `body` with [`steep`] and the sketch line 201 with the ends of
/// [`SLOPED`].
fn steep_and_sloped(body: Vec<u8>) -> DecodeResult {
    let [u0, v0, u1, v1] = SLOPED;
    decode(build_doc(
        &[CURVE, 201, DIMENSION],
        vec![
            steep(),
            (201, LINE, line_body(u0, v0, u1, v1)),
            (DIMENSION, DIM, body),
        ],
    ))
}

#[test]
fn a_reference_line_between_two_sketch_curves_is_assumed() {
    let assumed =
        |result: &DecodeResult| charges(result, SolidEdgeLossCode::SketchDimensionReferenceAssumed);
    for form in [CURRENT, (124, 38), (100, 38)] {
        for selectors in [(0, SECOND), (FIRST, SECOND)] {
            let result = between_sketch_lines(form, selectors, end_to_steep(), CURVE);
            let (axis, length, [line, point]) = distance(&result);
            assert_eq!(axis, DistanceAxis::Aligned);
            assert!((length - end_to_steep() * 1000.0).abs() < 1e-9);
            assert_whole_curve(line);
            assert_point(&result, point, [9.0, 6.0]);
            assert!(assumed(&result));
        }

        // The selected points give the value along x.
        let result = between_sketch_lines(form, (FIRST, SECOND), 0.011, CURVE);
        let (axis, _, _) = distance(&result);
        assert_eq!(axis, DistanceAxis::Horizontal);
        assert!(!assumed(&result));

        for (value, reference) in [(end_to_steep(), 0), (end_to_steep(), 999), (0.05, CURVE)] {
            let result = between_sketch_lines(form, (FIRST, SECOND), value, reference);
            assert_eq!(reading(&result), Reading::Disagrees);
            assert!(!assumed(&result));
        }
    }
    let result = between_sketch_lines((140, 38), (FIRST, SECOND), end_to_steep(), CURVE);
    assert_eq!(reading(&result), Reading::Disagrees);
}

#[test]
fn the_ends_of_a_projected_arc_follow_its_stored_direction() {
    // The arc has the centre (9, 7) mm and the radius 2 mm. The angle 0 is at
    // (11, 7) mm and a quarter turn at (9, 9) mm.
    let quarter = std::f64::consts::FRAC_PI_2;
    let (right, top) = (([11.0, 7.0], 0.009), ([9.0, 9.0], 0.011_f64.hypot(0.002)));
    for (tail, first, second) in [
        ((1, 0.0, quarter), right, top),
        ((0, quarter, 0.0), top, right),
    ] {
        for (selector, (point, value)) in [(FIRST, first), (SECOND, second)] {
            let arc = [0.009, 0.007, 0.002];
            let proxy = make_g2d_proxy(EDGE_TAG, &G2D_ARC_MARKER, &arc, Some(tail));
            let operands = [(CURVE, FIRST), (PROXY_ID, selector)];
            let body = dimension(CURRENT, (LINEAR, ALIGNED), operands, value, 0);
            let result = related(vec![steep()], (DIM, body), proxy);
            let (axis, _, operands) = distance(&result);
            assert_eq!(axis, DistanceAxis::Aligned);
            assert_witness_point(split(operands).0, point);
            assert_eq!(assumed_uses(&result), 1);
        }
    }
}

#[test]
fn the_center_of_a_projected_circle_is_a_point_by_assumption() {
    let circle = [0.009, 0.007, 0.002];
    for (selector, reference, expected) in [
        (CENTER, 0, Reading::Stated),
        (FIRST, 0, Reading::Unread),
        (CENTER, PROXY_ID, Reading::Unread),
    ] {
        let proxy = make_g2d_proxy(EDGE_TAG, &G2D_CIRCLE_MARKER, &circle, None);
        let operands = [(CURVE, FIRST), (PROXY_ID, selector)];
        let body = dimension(CURRENT, (LINEAR, HORIZONTAL), operands, 0.011, reference);
        let result = related(vec![steep()], (DIM, body), proxy);
        assert_eq!(reading(&result), expected, "{selector:#x} {reference}");
        let stated = expected == Reading::Stated;
        assert_eq!(assumed_uses(&result), usize::from(stated));
        if stated {
            let (_, _, operands) = distance(&result);
            assert_witness_point(split(operands).0, [9.0, 7.0]);
        }
    }
}

#[test]
fn a_reference_plane_that_does_not_resolve_is_a_line_without_ends() {
    // The part has no plane object, so the proxy keeps only its drawn line.
    for (value, expected) in [
        (start_to_sloped(), Reading::Stated),
        (0.011, Reading::Unread),
    ] {
        for operands in both_orders(FIRST, SECOND) {
            let body = dimension(CURRENT, (LINEAR, HORIZONTAL), operands, value, 0);
            let proxy = plane_proxy(PLANE_BYTE, SLOPED);
            let result = related(vec![steep()], (DIM, body), proxy);
            assert_eq!(reading(&result), expected);
            assert!(!charges(&result, SolidEdgeLossCode::SketchProxyTagAssumed));
            if expected == Reading::Stated {
                let (_, _, stated) = distance(&result);
                let (projected, point) = split(stated);
                assert!(witness(projected).point.is_none());
                assert_point(&result, point, [20.0, 7.0]);
            }
        }
    }
}

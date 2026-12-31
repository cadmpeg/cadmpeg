// SPDX-License-Identifier: Apache-2.0
//! Shorter relation records that name a projected curve (§5.5).
#![allow(clippy::unwrap_used)]

use super::super::origin_proxy::{G2D_ARC_MARKER, G2D_CIRCLE_MARKER, G2D_LINE_MARKER};
use super::projected::{
    assumed_uses, keypoint_body, plane_proxy, point_on_body, reading, related, relation, witness,
    Reading, COLLINEAR, CONCENTRIC, EQUAL, PARALLEL, PERPENDICULAR, PROXY, PROXY_ID, RELATION,
    TANGENT,
};
use super::*;
use crate::test_support::shorter_relations::{
    marked_orientation, numbered_align, numbered_point_on, numbered_points, plain_orientation,
    plain_pair,
};
use crate::test_support::spline_body;
use cadmpeg_ir::design::selection::PrincipalEntity;

const LINE: &str = "CLSID_JLine2d";
const CIRCLE: &str = "CLSID_JCircle2d";
const KEYPOINT: &str = "CLSID_JKeyPoint2d";
const POINT_ON: &str = "CLSID_JPointOn2d";
const ALIGN_HZ: &str = "CLSID_JAlignHz2d";
const ALIGN_VT: &str = "CLSID_JAlignVt2d";

/// The tag bytes that the shorter records name.
const STORED_TAGS: [[u8; 5]; 8] = [
    [0xC8, 0x04, 0x00, 0x48, 0x01],
    [0xC8, 0x04, 0x00, 0x48, 0x02],
    [0xC8, 0x04, 0x00, 0x48, 0x00],
    [0xC8, 0x04, 0x00, 0x49, 0x01],
    [0xC8, 0x04, 0x00, 0x49, 0x00],
    [0xC8, 0x0B, 0x00, 0x07, 0xFF],
    [0xC8, 0x02, 0x01, 0x42, 0xFF],
    [0xC8, 0x02, 0x01, 0x46, 0xFF],
];
const TAG: [u8; 5] = STORED_TAGS[6];
const ARC_TAG: [u8; 5] = STORED_TAGS[4];

/// The first point, the second point and the middle of [`sloped`], in metres.
const POINTS: [[f64; 2]; 3] = [[0.001, 0.002], [0.009, 0.006], [0.005, 0.004]];

fn line_proxy(tag: [u8; 5], line: [f64; 4]) -> Vec<u8> {
    make_g2d_proxy(tag, &G2D_LINE_MARKER, &line, None)
}

/// A projected line from (1, 2) to (9, 6) mm.
fn sloped(tag: [u8; 5]) -> Vec<u8> {
    line_proxy(tag, [0.001, 0.002, 0.009, 0.006])
}

/// A projected line of 20 mm on the x axis.
fn level(tag: [u8; 5]) -> Vec<u8> {
    line_proxy(tag, [0.0, 0.0, 0.020, 0.0])
}

/// The sketch line 200 from (`u`, `v`).
fn line_from([u, v]: [f64; 2]) -> Vec<(u32, &'static str, Vec<u8>)> {
    vec![(200, LINE, line_body(u, v, 0.050, 0.070))]
}

fn assumed_tags(result: &DecodeResult) -> usize {
    messages(result, "sketch.proxy-tag-assumed").len()
}

/// The first point of the line 200 and the point `number` of the proxy.
fn operands(number: u32, proxy_first: bool) -> [(u32, u32); 2] {
    let mut operands = [(200, 0), (PROXY_ID, number)];
    if proxy_first {
        operands.reverse();
    }
    operands
}

/// The alignment records of 26, 30 and 46 bytes on two lines.
fn align_records(points: [(u32, u32); 2]) -> [Vec<u8>; 3] {
    let selectors = points.map(|(_, number)| match number {
        0 => 0x1,
        1 => 0x2,
        2 => 0x20,
        _ => 0x40,
    });
    [
        numbered_points(26, points),
        numbered_points(30, points),
        numbered_align(points, selectors),
    ]
}

/// A record of each class and length that joins, aligns or places the first
/// point of the line 200, which is the first point of [`level`].
fn records() -> Vec<(&'static str, Vec<u8>)> {
    let points = operands(0, false);
    let mut records = vec![
        (KEYPOINT, numbered_points(26, points)),
        (KEYPOINT, numbered_points(30, points)),
        (POINT_ON, numbered_point_on(22, (200, 0), PROXY_ID)),
        (POINT_ON, numbered_point_on(26, (200, 0), PROXY_ID)),
    ];
    for class in [ALIGN_HZ, ALIGN_VT] {
        records.extend(align_records(points).map(|record| (class, record)));
    }
    records
}

fn assert_point(operand: &Operand<Planar>, [u, v]: [f64; 2]) {
    let point = witness(operand).point.unwrap().get();
    assert!((point.x - 1000.0 * u).abs() < 1e-9);
    assert!((point.y - 1000.0 * v).abs() < 1e-9);
}

#[test]
fn a_number_names_the_shared_point_of_a_projected_line() {
    for (number, at) in (0_u32..).zip(POINTS) {
        for len in [26, 30] {
            for proxy_first in [false, true] {
                for tag in STORED_TAGS {
                    let record = numbered_points(len, operands(number, proxy_first));
                    let result = related(line_from(at), (KEYPOINT, record), sloped(tag));
                    let case = format!("{tag:02x?}, {len}, number {number}");
                    assert_eq!(reading(&result), Reading::Stated, "{case}");
                    assert_eq!(assumed_tags(&result), 1, "{case}");
                    assert_eq!(assumed_uses(&result), 0, "{case}");
                    let SketchRelation::Coincident { a, b } = relation(&result) else {
                        panic!("expected coincident");
                    };
                    let (projected, sketched) = if proxy_first { (a, b) } else { (b, a) };
                    assert!(matches!(sketched, Operand::Entity(_)));
                    assert_point(projected, at);
                }
                for other in (0..3).filter(|other| *other != number) {
                    let record = numbered_points(len, operands(other, proxy_first));
                    let result = related(line_from(at), (KEYPOINT, record), sloped(TAG));
                    assert_eq!(reading(&result), Reading::Disagrees, "{other} at {number}");
                    assert_eq!(assumed_tags(&result), 0);
                }
            }
        }
    }
}

#[test]
fn a_number_names_the_aligned_point_of_a_projected_line() {
    for (number, [u, v]) in (0_u32..).zip(POINTS) {
        for (class, start, expected) in [
            (ALIGN_HZ, [0.030, v], Reading::Stated),
            (ALIGN_HZ, [u, 0.030], Reading::Disagrees),
            (ALIGN_VT, [u, 0.030], Reading::Stated),
            (ALIGN_VT, [0.030, v], Reading::Disagrees),
        ] {
            for proxy_first in [false, true] {
                for record in align_records(operands(number, proxy_first)) {
                    let case = format!("{class}, {}, number {number}", record.len() + 8);
                    let result = related(line_from(start), (class, record), sloped(TAG));
                    assert_eq!(reading(&result), expected, "{case}");
                    let stated = usize::from(expected == Reading::Stated);
                    assert_eq!(assumed_tags(&result), stated, "{case}");
                    assert_eq!(assumed_uses(&result), 0, "{case}");
                    if stated == 0 {
                        continue;
                    }
                    let (SketchRelation::Horizontal { a, b: Some(b) }
                    | SketchRelation::Vertical { a, b: Some(b) }) = relation(&result)
                    else {
                        panic!("expected an alignment");
                    };
                    assert_point(if proxy_first { a } else { b }, [u, v]);
                }
            }
        }
    }
}

#[test]
fn a_point_that_a_number_names_lies_on_a_projected_line() {
    for len in [22, 26] {
        for (start, expected) in [
            ([0.003, 0.0], Reading::Stated),
            ([0.055, 0.0], Reading::Stated),
            ([0.003, 0.002], Reading::Disagrees),
        ] {
            for tag in STORED_TAGS {
                let record = numbered_point_on(len, (200, 0), PROXY_ID);
                let result = related(line_from(start), (POINT_ON, record), level(tag));
                assert_eq!(reading(&result), expected, "{tag:02x?}, {start:?}");
                assert_eq!(assumed_uses(&result), 0);
                let stated = usize::from(expected == Reading::Stated);
                assert_eq!(assumed_tags(&result), stated, "{tag:02x?}, {start:?}");
            }
        }
    }
}

#[test]
fn a_projected_line_as_the_owner_of_a_point_is_assumed() {
    let through = |[u, v]: [f64; 2]| vec![(200, LINE, line_body(u, v - 0.030, u, v + 0.030))];
    for (number, at) in (0_u32..).zip(POINTS) {
        for len in [22, 26] {
            let record = numbered_point_on(len, (PROXY_ID, number), 200);
            let result = related(through(at), (POINT_ON, record.clone()), sloped(TAG));
            assert_eq!(reading(&result), Reading::Stated, "{number}");
            assert_eq!(assumed_uses(&result), 1);
            assert_eq!(assumed_tags(&result), 1);
            let SketchRelation::Coincident {
                a,
                b: Operand::Entity(_),
            } = relation(&result)
            else {
                panic!("expected coincident");
            };
            assert_point(a, at);

            let beside = [at[0] + 0.001, at[1]];
            let result = related(through(beside), (POINT_ON, record), sloped(TAG));
            assert_eq!(reading(&result), Reading::Disagrees, "{number}");
            assert_eq!(assumed_uses(&result), 0);
        }
    }
}

#[test]
fn a_number_that_a_projected_line_does_not_have_is_unread() {
    for proxy_first in [false, true] {
        let points = operands(3, proxy_first);
        let mut records = vec![
            (KEYPOINT, numbered_points(26, points)),
            (KEYPOINT, numbered_points(30, points)),
            (POINT_ON, numbered_point_on(22, (PROXY_ID, 3), 200)),
            (POINT_ON, numbered_point_on(26, (PROXY_ID, 3), 200)),
        ];
        records.extend(align_records(points).map(|record| (ALIGN_HZ, record)));
        for (class, record) in records {
            let result = related(line_from([0.0, 0.0]), (class, record), level(TAG));
            assert_eq!(reading(&result), Reading::Unread, "{class}");
        }
    }
}

#[test]
fn a_shorter_record_needs_its_zero_bytes_and_one_marker_in_the_proxy() {
    let mut two_lines = level(TAG);
    two_lines.extend_from_slice(&G2D_LINE_MARKER);
    let proxies = [
        ("no marker", make_g2d_proxy(TAG, &[], &[0.0; 4], None)),
        ("two markers", two_lines),
        ("another tag", level([0xC8, 0x02, 0x01, 0x42, 0x01])),
        ("another kind", level([0xC8, 0x03, 0x00, 0x48, 0x01])),
    ];
    for (class, record) in records() {
        let len = record.len() + 8;
        let read = |record: &[u8], proxy: &[u8]| {
            let relation = (class, record.to_vec());
            reading(&related(line_from([0.0, 0.0]), relation, proxy.to_vec()))
        };
        assert_eq!(read(&record, &level(TAG)), Reading::Stated, "{class} {len}");
        for (name, proxy) in &proxies {
            assert_eq!(read(&record, proxy), Reading::Unread, "{class} {name}");
        }
        if len == 46 {
            continue;
        }
        let first_zero = if class == POINT_ON { 20 } else { 24 };
        for at in first_zero..len {
            let mut nonzero = record.clone();
            nonzero[at - 8] = 1;
            assert_eq!(
                read(&nonzero, &level(TAG)),
                Reading::Unread,
                "{class} {len} at {at}"
            );
        }
    }
}

#[test]
fn the_number_and_the_selector_of_a_projected_point_must_agree() {
    let points = operands(0, false);
    let read = |record| {
        let relation = (ALIGN_HZ, record);
        reading(&related(line_from([0.0, 0.0]), relation, level(TAG)))
    };
    assert_eq!(read(numbered_align(points, [0x1, 0x1])), Reading::Stated);
    // The other points of the line have the same height, so only the numbers
    // and the selectors decide.
    for selector in [0x0, 0x2, 0x4, 0x20] {
        let record = numbered_align(points, [0x1, selector]);
        assert_eq!(read(record), Reading::Unread, "{selector:#x}");
    }
    let mut other_repeat = numbered_align(points, [0x1, 0x1]);
    put_u32(&mut other_repeat, 38, 1);
    assert_eq!(read(other_repeat), Reading::Unread);
}

#[test]
fn a_point_number_on_a_projected_arc_or_circle_is_assumed() {
    let quarter = FRAC_PI_2;
    let arc = |direction, first, last| {
        let tail = Some((direction, first, last));
        make_g2d_proxy(ARC_TAG, &G2D_ARC_MARKER, &[0.0, 0.0, 0.005], tail)
    };
    let circle = || make_g2d_proxy(ARC_TAG, &G2D_CIRCLE_MARKER, &[0.0, 0.0, 0.005], None);
    let (centre, right, top) = ([0.0, 0.0], [0.005, 0.0], [0.0, 0.005]);
    for (proxy, number, at, expected) in [
        (arc(1, 0.0, quarter), 0, centre, Reading::Stated),
        (arc(1, 0.0, quarter), 1, right, Reading::Stated),
        (arc(1, 0.0, quarter), 2, top, Reading::Stated),
        (arc(1, 0.0, quarter), 1, top, Reading::Disagrees),
        (arc(1, 0.0, quarter), 3, centre, Reading::Unread),
        // The stored start of a clockwise arc is its first stored point.
        (arc(0, quarter, 0.0), 1, top, Reading::Stated),
        (arc(0, quarter, 0.0), 2, right, Reading::Stated),
        (circle(), 0, centre, Reading::Stated),
        (circle(), 0, right, Reading::Disagrees),
        (circle(), 1, right, Reading::Unread),
    ] {
        for len in [26, 30] {
            let record = numbered_points(len, operands(number, false));
            let result = related(line_from(at), (KEYPOINT, record), proxy.clone());
            assert_eq!(reading(&result), expected, "{number} at {at:?}");
            let stated = usize::from(expected == Reading::Stated);
            assert_eq!(assumed_uses(&result), stated, "{number} at {at:?}");
            assert_eq!(assumed_tags(&result), stated, "{number} at {at:?}");
        }
    }
}

/// The arc runs from (5, 0) to (0, 5) mm about (0, 0).
#[test]
fn an_aligned_or_owned_point_of_a_projected_arc_is_assumed() {
    let arc = || {
        let tail = Some((1, 0.0, FRAC_PI_2));
        make_g2d_proxy(ARC_TAG, &G2D_ARC_MARKER, &[0.0, 0.0, 0.005], tail)
    };
    // A level line at the height of the end of the arc.
    let curves = || vec![(200, LINE, line_body(-0.010, 0.005, 0.020, 0.005))];
    for (number, selector, expected) in [
        (0, 0x4, Reading::Disagrees),
        (1, 0x1, Reading::Disagrees),
        (2, 0x2, Reading::Stated),
    ] {
        let points = operands(number, false);
        for (class, record) in [
            (ALIGN_HZ, numbered_points(26, points)),
            (ALIGN_HZ, numbered_points(30, points)),
            (ALIGN_HZ, numbered_align(points, [0x1, selector])),
            (POINT_ON, numbered_point_on(22, (PROXY_ID, number), 200)),
            (POINT_ON, numbered_point_on(26, (PROXY_ID, number), 200)),
        ] {
            let case = format!("{class}, {}, number {number}", record.len() + 8);
            let result = related(curves(), (class, record), arc());
            assert_eq!(reading(&result), expected, "{case}");
            let stated = usize::from(expected == Reading::Stated);
            assert_eq!(assumed_uses(&result), stated, "{case}");
            assert_eq!(assumed_tags(&result), stated, "{case}");
        }
    }
}

#[test]
fn a_shorter_record_between_two_projected_lines_is_unread() {
    let points = [(PROXY_ID, 0), (401, 0)];
    for (class, record) in [
        (KEYPOINT, numbered_points(26, points)),
        (ALIGN_HZ, numbered_points(30, points)),
        (ALIGN_VT, numbered_align(points, [0x1, 0x1])),
        (POINT_ON, numbered_point_on(22, (PROXY_ID, 0), 401)),
        (EQUAL, plain_pair(PROXY_ID, 401)),
    ] {
        let result = decode(build_doc(
            &[200, RELATION],
            vec![
                (200, LINE, line_body(0.0, 0.0, 0.050, 0.070)),
                (RELATION, class, record),
                (PROXY_ID, PROXY, level(TAG)),
                (401, PROXY, level(TAG)),
            ],
        ));
        assert_eq!(reading(&result), Reading::Unread, "{class}");
        assert_eq!(assumed_tags(&result), 0, "{class}");
    }
}

#[test]
fn the_older_class_names_state_the_same_relations() {
    let points = operands(0, false);
    for (class, record) in [
        ("KeyPoint Constraint", numbered_points(26, points)),
        ("AlignHorizontal Constraint", numbered_points(30, points)),
        (
            "AlignVertical Constraint",
            numbered_align(points, [0x1, 0x1]),
        ),
        (
            "OnElement Constraint",
            numbered_point_on(26, (200, 0), PROXY_ID),
        ),
    ] {
        let result = decode(build_doc(
            &[200, RELATION],
            vec![
                (200, LINE, line_body(0.0, 0.0, 0.050, 0.070)),
                (RELATION, class, record),
                (PROXY_ID, "TopologyProxyObject", level(TAG)),
            ],
        ));
        assert_eq!(reading(&result), Reading::Stated, "{class}");
        assert_eq!(assumed_tags(&result), 1, "{class}");
    }
}

/// The older variant changes only the charged assumption.
#[test]
fn the_variant_byte_does_not_change_the_relation() {
    for tag in STORED_TAGS {
        let mut newer = tag;
        newer[2] = 0x80;
        for (class, record) in records() {
            let state = |tag| {
                let relation = (class, record.clone());
                let result = related(line_from([0.0, 0.0]), relation, level(tag));
                assert_eq!(reading(&result), Reading::Stated, "{class} {tag:02x?}");
                result
            };
            let (older, newer) = (state(tag), state(newer));
            let (older, newer) = (&older.ir().design, &newer.ir().design);
            assert_eq!(older.sketch_constraints, newer.sketch_constraints);
            assert_eq!(older.sketch_entities, newer.sketch_entities);
        }
    }
}

#[test]
fn a_shorter_and_a_current_record_state_the_same_projected_point() {
    for ((number, selector), at) in [(0, 0x1), (1, 0x2), (2, 0x20)].into_iter().zip(POINTS) {
        let current = keypoint_body([(200, 0x1), (PROXY_ID, selector)]);
        let shorter = numbered_points(26, operands(number, false));
        let [current, shorter] = [current, shorter]
            .map(|record| related(line_from(at), (KEYPOINT, record), sloped(TAG)));
        for result in [&current, &shorter] {
            assert_eq!(reading(result), Reading::Stated, "{number}");
            assert_eq!(assumed_tags(result), 1, "{number}");
        }
        let (current, shorter) = (&current.ir().design, &shorter.ir().design);
        assert_eq!(current.sketch_constraints, shorter.sketch_constraints);
        assert_eq!(current.sketch_entities, shorter.sketch_entities);
    }
}

/// The proxy names the plane y = 0 in its source slots. The slots are known only
/// for the newer variants.
#[test]
fn a_reference_plane_with_an_older_variant_gives_its_drawn_line() {
    let mut plane = [0_u8; 100];
    plane[37 + 8..37 + 16].copy_from_slice(&(-1.0_f64).to_le_bytes());
    let state = |variant, class, record: Vec<u8>| {
        let mut proxy = plane_proxy(0x00, [-0.050, 0.0, 0.050, 0.0]);
        // The variant byte of an extended header, after the object frame.
        proxy[22 - 8] = variant;
        let result = decode(build_doc(
            &[200, RELATION],
            vec![
                (200, LINE, line_body(0.0, 0.0, 0.010, 0.010)),
                (RELATION, class, record),
                (PROXY_ID, PROXY, proxy),
                (410, "ReferencePlaneObject", plane[8..].to_vec()),
            ],
        ));
        assert_eq!(reading(&result), Reading::Stated, "{class} {variant:#x}");
        result
    };
    // Number 2 is the middle of the drawn line, which is the origin.
    let middle = state(0x00, KEYPOINT, numbered_points(26, operands(2, false)));
    let SketchRelation::Coincident { b, .. } = relation(&middle) else {
        panic!("expected coincident");
    };
    assert_point(b, [0.0, 0.0]);

    for record in [
        numbered_point_on(22, (200, 0), PROXY_ID),
        point_on_body(200, PROXY_ID, 0x1),
    ] {
        let older = state(0x00, POINT_ON, record.clone());
        let SketchRelation::Coincident { b, .. } = relation(&older) else {
            panic!("expected coincident");
        };
        assert!(witness(b).endpoints.is_some());
        assert_eq!(assumed_tags(&older), 1);

        let newer = state(0x93, POINT_ON, record);
        assert!(matches!(
            relation(&newer),
            SketchRelation::Coincident {
                b: Operand::Frame(PrincipalEntity::XAxis),
                ..
            }
        ));
        assert_eq!(assumed_tags(&newer), 0);
    }
}

#[test]
fn a_shorter_pair_record_relates_a_curve_to_a_projected_line() {
    let line = |u, v| (200, LINE, line_body(0.0, 0.003, u, v));
    let circle = |v| (200, CIRCLE, circle_body(0.005, v, 0.003));
    for (class, curve, expected, assumed) in [
        (PARALLEL, line(0.020, 0.003), Reading::Stated, 0),
        (PARALLEL, line(0.020, 0.004), Reading::Disagrees, 0),
        (PERPENDICULAR, line(0.0, 0.010), Reading::Stated, 0),
        (PERPENDICULAR, line(0.001, 0.010), Reading::Disagrees, 0),
        (PERPENDICULAR, circle(0.0), Reading::Stated, 0),
        (TANGENT, circle(0.003), Reading::Stated, 0),
        (TANGENT, circle(0.004), Reading::Disagrees, 0),
        (EQUAL, line(0.0, 0.023), Reading::Stated, 1),
        (EQUAL, line(0.0, 0.024), Reading::Disagrees, 0),
        // No 18-byte record of these classes is known.
        (COLLINEAR, line(0.020, 0.003), Reading::Unread, 0),
        (CONCENTRIC, circle(0.0), Reading::Unread, 0),
    ] {
        for (first, second) in [(200, PROXY_ID), (PROXY_ID, 200)] {
            let read = |record, proxy| related(vec![curve.clone()], (class, record), proxy);
            let result = read(plain_pair(first, second), level(TAG));
            assert_eq!(reading(&result), expected, "{class}, {first}");
            assert_eq!(assumed_uses(&result), assumed, "{class}, {first}");
            let stated = usize::from(expected == Reading::Stated);
            assert_eq!(assumed_tags(&result), stated, "{class}, {first}");

            let unmarked = make_g2d_proxy(TAG, &[], &[0.0; 4], None);
            let result = read(plain_pair(first, second), unmarked);
            assert_eq!(reading(&result), Reading::Unread, "{class}, {first}");
            let mut nonzero = plain_pair(first, second);
            nonzero[16 - 8] = 1;
            let result = read(nonzero, level(TAG));
            assert_eq!(reading(&result), Reading::Unread, "{class}, {first}");
        }
    }
}

/// The spline leaves (0, 0) along (1, 2) and has its middle at (5, 5) mm.
fn spline() -> Vec<(u32, &'static str, Vec<u8>)> {
    let poles = [[0.0, 0.0], [0.005, 0.010], [0.010, 0.0]];
    let body = spline_body(&poles, &[(3, 0.0), (3, 1.0)]);
    vec![(200, "CLSID_JBspCurve2d", body)]
}

#[test]
fn a_projected_point_that_a_number_names_lies_on_a_spline() {
    for (v, expected) in [(0.005, Reading::Stated), (0.006, Reading::Disagrees)] {
        let proxy = line_proxy(TAG, [0.005, v, 0.020, 0.030]);
        let record = numbered_point_on(22, (PROXY_ID, 0), 200);
        let result = related(spline(), (POINT_ON, record), proxy.clone());
        assert_eq!(reading(&result), expected, "{v}");
        let stated = usize::from(expected == Reading::Stated);
        assert_eq!(assumed_uses(&result), stated, "{v}");

        // A record of the current length does not decide a point on a spline.
        let record = point_on_body(PROXY_ID, 200, 0x1);
        let result = related(spline(), (POINT_ON, record), proxy);
        assert_eq!(reading(&result), Reading::Unread, "{v}");
    }
}

#[test]
fn a_shorter_tangent_of_a_spline_and_a_projected_line_is_decided_at_a_common_end() {
    for (line, expected) in [
        ([0.0, 0.0, -0.005, -0.010], Reading::Stated),
        ([0.0, 0.0, -0.005, 0.0], Reading::Disagrees),
        ([0.0, 0.050, 0.005, 0.060], Reading::Unread),
    ] {
        for (first, second) in [(200, PROXY_ID), (PROXY_ID, 200)] {
            let record = plain_pair(first, second);
            let result = related(spline(), (TANGENT, record), line_proxy(TAG, line));
            assert_eq!(reading(&result), expected, "{line:?}, {first}");
        }
        // The drawn ends of a reference plane have no meaning.
        let plane = line_proxy([0xC8, 0x04, 0x00, 0x48, 0x01], line);
        let result = related(spline(), (TANGENT, plain_pair(200, PROXY_ID)), plane);
        assert_eq!(reading(&result), Reading::Unread, "{line:?}");
    }
}

#[test]
fn a_listed_proxy_that_a_shorter_record_names_is_no_unread_member() {
    let mut cases: Vec<_> = records()
        .into_iter()
        .map(|(class, record)| (class, record, 1, 0))
        .collect();
    cases.extend([
        (EQUAL, plain_pair(200, PROXY_ID), 0, 0),
        // The orientation is unread, and the proxy is not counted again.
        ("CLSID_JHoriz2d", plain_orientation(PROXY_ID), 0, 1),
        ("CLSID_JVert2d", marked_orientation(PROXY_ID, 4), 0, 1),
        // This record does not name the proxy, which is thus unread.
        ("CLSID_JHoriz2d", plain_orientation(201), 1, 1),
    ]);
    for (class, record, stated, unread) in cases {
        let result = decode(build_doc(
            &[200, 201, RELATION, PROXY_ID],
            vec![
                (200, LINE, line_body(0.0, 0.0, 0.050, 0.070)),
                (201, LINE, line_body(0.0, 0.080, 0.050, 0.080)),
                (RELATION, class, record),
                (PROXY_ID, PROXY, level(TAG)),
            ],
        ));
        assert_checks(&result);
        let design = &result.ir().design;
        assert_eq!(design.sketch_constraints.len(), stated, "{class}");
        let losses = messages(&result, "sketch.relations-unread").len();
        assert_eq!(losses, unread, "{class}");
    }
}

/// A record of the current length reads the same proxies.
#[test]
fn a_current_record_reads_a_proxy_with_an_older_variant() {
    for tag in STORED_TAGS {
        for (start, expected) in [
            ([0.003, 0.0], Reading::Stated),
            ([0.003, 0.002], Reading::Disagrees),
        ] {
            let record = point_on_body(200, PROXY_ID, 0x1);
            let result = related(line_from(start), (POINT_ON, record), level(tag));
            assert_eq!(reading(&result), expected, "{tag:02x?}, {start:?}");
            let stated = usize::from(expected == Reading::Stated);
            assert_eq!(assumed_tags(&result), stated, "{tag:02x?}, {start:?}");
        }
        let unmarked = make_g2d_proxy(tag, &[], &[0.0; 4], None);
        let record = point_on_body(200, PROXY_ID, 0x1);
        let result = related(line_from([0.003, 0.0]), (POINT_ON, record), unmarked);
        assert_eq!(reading(&result), Reading::Unread, "{tag:02x?}");
    }
}

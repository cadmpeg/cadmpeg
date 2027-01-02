// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::ops::sketch::{Operand, Planar, SketchRelation};
use cadmpeg_ir::design::selection::{PickTarget, Picks, PrincipalEntity, Witness};
use cadmpeg_ir::scalar::FinitePoint3;

use super::super::origin_proxy::{G2D_ARC_MARKER, G2D_CIRCLE_MARKER, G2D_LINE_MARKER};
use super::{
    arc_body, assert_checks, build_doc, circle_body, line_body, make_g2d_proxy, pair_body, put_f64,
    put_u32,
};
use crate::test_support::{decode, messages};

pub(super) const LINE: &str = "CLSID_JLine2d";
const CIRCLE: &str = "CLSID_JCircle2d";
pub(super) const ARC: &str = "CLSID_JArc2d";
pub(super) const PROXY: &str = "CLSID_JMTopologyProxy";
pub(super) const PARALLEL: &str = "CLSID_JParallel2d";
pub(super) const PERPENDICULAR: &str = "CLSID_JPerpendicular2d";
pub(super) const TANGENT: &str = "CLSID_JTangent2d";
pub(super) const COLLINEAR: &str = "CLSID_JColinear2d";
pub(super) const CONCENTRIC: &str = "CLSID_JConcentric2d";
pub(super) const EQUAL: &str = "CLSID_JEqual2d";
pub(super) const EDGE_TAG: [u8; 5] = [0xC8, 0x02, 0x93, 0x42, 0x02];

pub(super) const RELATION: u32 = 300;
pub(super) const PROXY_ID: u32 = 400;

/// What the one relation of a sketch gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reading {
    Stated,
    Disagrees,
    Unread,
}

pub(super) fn reading(result: &DecodeResult) -> Reading {
    assert_checks(result);
    let counts = [
        result.ir().design.sketch_constraints.len(),
        messages(result, "sketch.relation-disagrees").len(),
        messages(result, "sketch.relations-unread").len(),
    ];
    match counts {
        [1, 0, 0] => Reading::Stated,
        [0, 1, 0] => Reading::Disagrees,
        [0, 0, 1] => Reading::Unread,
        other => panic!("one relation gives {other:?}"),
    }
}

/// A sketch with `curves`, the relation `(class, body)` and the proxy that it
/// names. The member list does not name the proxy.
pub(super) fn related(
    curves: Vec<(u32, &'static str, Vec<u8>)>,
    (class, body): (&'static str, Vec<u8>),
    proxy: Vec<u8>,
) -> DecodeResult {
    let mut members: Vec<u32> = curves.iter().map(|(id, _, _)| *id).collect();
    members.push(RELATION);
    let mut objects = curves;
    objects.push((RELATION, class, body));
    objects.push((PROXY_ID, PROXY, proxy));
    decode(build_doc(&members, objects))
}

pub(super) fn relation(result: &DecodeResult) -> &SketchRelation<Planar> {
    &result.ir().design.sketch_constraints[0].relation
}

pub(super) fn witness(operand: &Operand<Planar>) -> &Witness {
    let Operand::Model(selection) = operand else {
        panic!("expected a model operand, got {operand:?}");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected named picks");
    };
    let [pick] = picks.as_slice() else {
        panic!("expected one pick");
    };
    assert!(matches!(pick.target, PickTarget::Native { .. }));
    pick.witness.as_ref().unwrap()
}

pub(super) fn line_proxy(values: [f64; 4]) -> Vec<u8> {
    make_g2d_proxy(EDGE_TAG, &G2D_LINE_MARKER, &values, None)
}

fn circle_proxy(values: [f64; 3]) -> Vec<u8> {
    make_g2d_proxy(EDGE_TAG, &G2D_CIRCLE_MARKER, &values, None)
}

pub(super) fn assumed_uses(result: &DecodeResult) -> usize {
    messages(result, "sketch.projected-operand-assumed").len()
}

pub(super) fn point_on_body(owner: u32, curve: u32, selector: u32) -> Vec<u8> {
    let mut body = vec![0_u8; 34 - 8];
    put_u32(&mut body, 8, owner);
    put_u32(&mut body, 12, curve);
    put_u32(&mut body, 30, selector);
    body
}

pub(super) fn keypoint_body([first, second]: [(u32, u32); 2]) -> Vec<u8> {
    let mut body = vec![0_u8; 46 - 8];
    put_u32(&mut body, 8, first.0);
    put_u32(&mut body, 12, second.0);
    put_u32(&mut body, 34, first.1);
    put_u32(&mut body, 42, second.1);
    body
}

fn align_body([first, second]: [(u32, u32); 2]) -> Vec<u8> {
    let mut body = vec![0_u8; 74 - 8];
    put_u32(&mut body, 12, first.0);
    put_u32(&mut body, 16, second.0);
    put_u32(&mut body, 46, first.1);
    put_u32(&mut body, 54, second.1);
    put_f64(&mut body, 58, 1.0);
    body
}

pub(super) fn symmetric_body(axis: u32, first: u32, second: u32, selector: u32) -> Vec<u8> {
    let mut body = vec![0_u8; 26 - 8];
    put_u32(&mut body, 8, axis);
    put_u32(&mut body, 12, first);
    put_u32(&mut body, 16, second);
    put_u32(&mut body, 22, selector);
    body
}

/// A point of a sketch line 3 mm along a projected line.
fn point_on(proxy: Vec<u8>) -> DecodeResult {
    related(
        vec![(200, LINE, line_body(0.003, 0.0, 0.004, 0.007))],
        ("CLSID_JPointOn2d", point_on_body(200, PROXY_ID, 0x1)),
        proxy,
    )
}

#[test]
fn a_point_lies_on_a_projected_line_or_its_extension() {
    for (start, expected) in [
        ([0.003, 0.0], Reading::Stated),
        ([0.003, 0.002], Reading::Disagrees),
        ([0.055, 0.0], Reading::Stated),
    ] {
        let result = related(
            vec![(200, LINE, line_body(start[0], start[1], 0.004, 0.007))],
            ("CLSID_JPointOn2d", point_on_body(200, PROXY_ID, 0x1)),
            line_proxy([0.0, 0.0, 0.02, 0.0]),
        );
        assert_eq!(reading(&result), expected, "{start:?}");
        if expected == Reading::Stated {
            let SketchRelation::Coincident {
                a: Operand::Entity(_),
                b,
            } = relation(&result)
            else {
                panic!("expected coincident");
            };
            let [from, to] = witness(b).endpoints.unwrap().map(FinitePoint3::get);
            assert!((to.x - from.x - 20.0).abs() < 1e-9);
            assert!(from.y.abs() < 1e-9 && to.y.abs() < 1e-9);
        }
    }
}

#[test]
fn a_point_lies_on_a_projected_circle() {
    for (u, expected) in [(0.005, Reading::Stated), (0.006, Reading::Disagrees)] {
        let result = related(
            vec![(200, LINE, line_body(u, 0.0, 0.02, 0.007))],
            ("CLSID_JPointOn2d", point_on_body(200, PROXY_ID, 0x1)),
            circle_proxy([0.0, 0.0, 0.005]),
        );
        assert_eq!(reading(&result), expected, "{u}");
    }
}

#[test]
fn a_shared_point_is_the_first_second_or_middle_point_of_a_projected_line() {
    let ends = [
        (0x1, [0.001, 0.002]),
        (0x2, [0.009, 0.006]),
        (0x20, [0.005, 0.004]),
    ];
    for (selector, _) in ends {
        for (at, [u, v]) in ends {
            for proxy_first in [false, true] {
                let mut operands = [(200, 0x1), (PROXY_ID, selector)];
                if proxy_first {
                    operands.reverse();
                }
                let result = related(
                    vec![(200, LINE, line_body(u, v, 0.03, 0.03))],
                    ("CLSID_JKeyPoint2d", keypoint_body(operands)),
                    line_proxy([0.001, 0.002, 0.009, 0.006]),
                );
                let expected = if selector == at {
                    Reading::Stated
                } else {
                    Reading::Disagrees
                };
                assert_eq!(reading(&result), expected, "{selector:#x} at {at:#x}");
                if expected == Reading::Stated {
                    let SketchRelation::Coincident { a, b } = relation(&result) else {
                        panic!("expected coincident");
                    };
                    let point = witness(if proxy_first { a } else { b })
                        .point
                        .unwrap()
                        .get();
                    assert!((point.x - u * 1000.0).abs() < 1e-9);
                    assert!((point.y - v * 1000.0).abs() < 1e-9);
                }
            }
        }
    }
}

#[test]
fn a_selector_that_names_no_point_of_a_projected_line_is_unread() {
    let result = related(
        vec![(200, LINE, line_body(0.0, 0.0, 0.03, 0.03))],
        (
            "CLSID_JKeyPoint2d",
            keypoint_body([(200, 0x1), (PROXY_ID, 0x4)]),
        ),
        line_proxy([0.0, 0.0, 0.01, 0.0]),
    );
    assert_eq!(reading(&result), Reading::Unread);
}

#[test]
fn a_point_aligns_with_a_point_of_a_projected_line() {
    let tag = [0xC8, 0x02, 0x93, 0x46, 0x02];
    for (class, [u, v], expected) in [
        ("CLSID_JAlignHz2d", [0.03, 0.006], Reading::Stated),
        ("CLSID_JAlignHz2d", [0.009, 0.03], Reading::Disagrees),
        ("CLSID_JAlignVt2d", [0.009, 0.03], Reading::Stated),
        ("CLSID_JAlignVt2d", [0.03, 0.006], Reading::Disagrees),
    ] {
        let result = related(
            vec![(200, LINE, line_body(u, v, 0.05, 0.05))],
            (class, align_body([(200, 0x1), (PROXY_ID, 0x2)])),
            make_g2d_proxy(tag, &G2D_LINE_MARKER, &[0.001, 0.002, 0.009, 0.006], None),
        );
        assert_eq!(reading(&result), expected, "{class} at {u}, {v}");
    }
}

#[test]
fn a_curve_is_parallel_perpendicular_or_tangent_to_a_projected_curve() {
    let along = || line_proxy([0.0, 0.0, 0.02, 0.0]);
    let round = || circle_proxy([0.01, 0.01, 0.004]);
    let level = || (200, LINE, line_body(0.003, 0.008, 0.04, 0.008));
    let upright = || (200, LINE, line_body(0.01, 0.002, 0.01, 0.005));
    let sloped = || (200, LINE, line_body(0.0, 0.0, 0.01, 0.005));
    let circle = |v| (200, CIRCLE, circle_body(0.005, v, 0.003));
    let cases = [
        (PARALLEL, level(), along(), Reading::Stated),
        (PARALLEL, sloped(), along(), Reading::Disagrees),
        (PARALLEL, level(), round(), Reading::Unread),
        (PERPENDICULAR, upright(), along(), Reading::Stated),
        (PERPENDICULAR, sloped(), along(), Reading::Disagrees),
        (PERPENDICULAR, upright(), round(), Reading::Stated),
        (PERPENDICULAR, level(), round(), Reading::Disagrees),
        (PERPENDICULAR, circle(0.0), along(), Reading::Stated),
        (PERPENDICULAR, circle(0.001), along(), Reading::Disagrees),
        (TANGENT, circle(0.003), along(), Reading::Stated),
        (TANGENT, circle(0.004), along(), Reading::Disagrees),
        (TANGENT, level(), along(), Reading::Unread),
    ];
    for (index, (class, curve, proxy, expected)) in cases.into_iter().enumerate() {
        let result = related(vec![curve], (class, pair_body(200, PROXY_ID)), proxy);
        assert_eq!(reading(&result), expected, "{class}, case {index}");
        if expected == Reading::Stated {
            let (SketchRelation::Parallel { a, b }
            | SketchRelation::Perpendicular { a, b }
            | SketchRelation::Tangent { a, b, .. }) = relation(&result)
            else {
                panic!("expected a pair relation");
            };
            assert!(matches!(a, Operand::Entity(_)));
            witness(b);
        }
    }
}

#[test]
fn a_pair_keeps_the_stored_order_of_its_operands() {
    let result = related(
        vec![(200, LINE, line_body(0.0, 0.003, 0.02, 0.003))],
        ("CLSID_JParallel2d", pair_body(PROXY_ID, 200)),
        line_proxy([0.0, 0.0, 0.02, 0.0]),
    );
    assert_eq!(reading(&result), Reading::Stated);
    assert!(matches!(
        relation(&result),
        SketchRelation::Parallel {
            a: Operand::Model(_),
            b: Operand::Entity(_),
        }
    ));
}

#[test]
fn two_curves_are_symmetric_about_a_projected_line() {
    let lines = |v: f64| {
        vec![
            (200, LINE, line_body(0.001, 0.002, 0.009, 0.005)),
            (201, LINE, line_body(0.001, -0.002, 0.009, v)),
        ]
    };
    let circles = vec![
        (200, CIRCLE, circle_body(0.004, 0.006, 0.002)),
        (201, CIRCLE, circle_body(0.004, -0.006, 0.002)),
    ];
    let axis = || line_proxy([0.0, 0.0, 0.02, 0.0]);
    for (curves, selector, proxy, expected) in [
        (lines(-0.005), 0x0, axis(), Reading::Stated),
        (lines(-0.006), 0x0, axis(), Reading::Disagrees),
        (circles.clone(), 0x4, axis(), Reading::Stated),
        (circles.clone(), 0x6, axis(), Reading::Unread),
        (
            circles,
            0x4,
            circle_proxy([0.0, 0.0, 0.005]),
            Reading::Unread,
        ),
    ] {
        let body = symmetric_body(PROXY_ID, 200, 201, selector);
        let result = related(curves, ("CLSID_JSymmetric2d", body), proxy);
        assert_eq!(reading(&result), expected, "selector {selector:#x}");
        if expected == Reading::Stated {
            let SketchRelation::Symmetric {
                a: Operand::Entity(_),
                b: Operand::Entity(_),
                about,
            } = relation(&result)
            else {
                panic!("expected symmetric");
            };
            witness(about);
        }
    }
}

#[test]
fn a_proxy_without_one_finite_marker_of_a_read_class_is_unread() {
    let along = [0.0, 0.0, 0.02, 0.0];
    let mut another_class = G2D_LINE_MARKER;
    another_class[1] ^= 0xFF;
    let with = |marker: &[u8]| {
        let mut proxy = line_proxy(along);
        proxy.extend_from_slice(marker);
        proxy.extend_from_slice(&[0_u8; 40]);
        proxy
    };
    assert_eq!(reading(&point_on(line_proxy(along))), Reading::Stated);
    for (case, proxy) in [
        ("no marker", make_g2d_proxy(EDGE_TAG, &[], &along, None)),
        ("two lines", with(&G2D_LINE_MARKER)),
        ("a line and a circle", with(&G2D_CIRCLE_MARKER)),
        ("a line and another class", with(&another_class)),
        (
            "another class",
            make_g2d_proxy(EDGE_TAG, &another_class, &along, None),
        ),
        ("not finite", line_proxy([0.0, 0.0, f64::NAN, 0.0])),
        ("infinite", line_proxy([0.0, 0.0, f64::INFINITY, 0.0])),
        ("no length", line_proxy([0.003, 0.0, 0.003, 0.0])),
    ] {
        assert_eq!(reading(&point_on(proxy)), Reading::Unread, "{case}");
    }
}

#[test]
fn an_older_tag_is_read_with_a_marker_and_charges_the_assumption() {
    const STATED: [[u8; 3]; 11] = [
        [0x02, 0x42, 0x02],
        [0x02, 0x43, 0x02],
        [0x02, 0x46, 0x02],
        [0x02, 0x4E, 0x02],
        [0x04, 0x48, 0x00],
        [0x04, 0x49, 0x02],
        [0x04, 0x49, 0x00],
        [0x0B, 0x07, 0x00],
        [0x0B, 0x03, 0x00],
        [0x0B, 0x05, 0x00],
        [0x0B, 0x09, 0x00],
    ];
    const OLDER: [[u8; 3]; 7] = [
        [0x02, 0x42, 0xFF],
        [0x02, 0x46, 0xFF],
        [0x0B, 0x07, 0xFF],
        [0x04, 0x48, 0x01],
        [0x04, 0x48, 0x02],
        [0x04, 0x48, 0x03],
        [0x04, 0x49, 0x01],
    ];
    const OTHER: [[u8; 3]; 2] = [[0x02, 0x42, 0x01], [0x03, 0x42, 0x02]];
    let assumed = |result: &DecodeResult| messages(result, "sketch.proxy-tag-assumed").len();
    let cases = STATED
        .map(|tag| (tag, Reading::Stated, 0))
        .into_iter()
        .chain(OLDER.map(|tag| (tag, Reading::Stated, 1)))
        .chain(OTHER.map(|tag| (tag, Reading::Unread, 0)));
    for ([kind, tag, layout], expected, charged) in cases {
        let header = [0xC8, kind, 0x93, tag, layout];
        let along = [0.0, 0.0, 0.02, 0.0];
        let result = point_on(make_g2d_proxy(header, &G2D_LINE_MARKER, &along, None));
        assert_eq!(reading(&result), expected, "{header:02x?}");
        assert_eq!(assumed(&result), charged, "{header:02x?}");

        let unmarked = point_on(make_g2d_proxy(header, &[], &along, None));
        assert_eq!(reading(&unmarked), Reading::Unread, "{header:02x?}");
        assert_eq!(assumed(&unmarked), 0, "{header:02x?}");
    }
}

#[test]
fn a_listed_proxy_is_no_unread_relation_when_a_relation_uses_it() {
    let line = || (200, LINE, line_body(0.003, 0.0, 0.004, 0.007));
    let proxy = || line_proxy([0.0, 0.0, 0.02, 0.0]);
    let on = |curve| (RELATION, "CLSID_JPointOn2d", point_on_body(200, curve, 0x1));
    for (objects, stated, unread) in [
        // The relation reads.
        (vec![line(), on(PROXY_ID), (PROXY_ID, PROXY, proxy())], 1, 0),
        // The relation is itself unread: only the relation counts.
        (
            vec![
                line(),
                (RELATION, TANGENT, pair_body(200, PROXY_ID)),
                (PROXY_ID, PROXY, proxy()),
            ],
            0,
            1,
        ),
        // No relation uses the proxy 401.
        (
            vec![
                line(),
                on(PROXY_ID),
                (PROXY_ID, PROXY, proxy()),
                (401, PROXY, proxy()),
            ],
            1,
            1,
        ),
    ] {
        let members: Vec<u32> = objects.iter().map(|(id, _, _)| *id).collect();
        let result = decode(build_doc(&members, objects));
        assert_checks(&result);
        assert_eq!(result.ir().design.sketch_constraints.len(), stated);
        assert_eq!(messages(&result, "sketch.relations-unread").len(), unread);
    }
}

/// The fifth tag byte of a reference plane proxy in newer saves.
pub(super) const PLANE_BYTE: u8 = 0x00;

/// A proxy of the reference plane 410 with the fifth tag byte `last` that holds
/// `line` in the sketch.
pub(super) fn plane_proxy(last: u8, line: [f64; 4]) -> Vec<u8> {
    let mut proxy = vec![0_u8; 673];
    proxy[8..12].copy_from_slice(&0x8000_0025_u32.to_le_bytes());
    proxy[20..25].copy_from_slice(&[0xC8, 0x04, 0x93, 0x48, last]);
    let marker_end = 100 + G2D_LINE_MARKER.len();
    proxy[100..marker_end].copy_from_slice(&G2D_LINE_MARKER);
    for (index, value) in line.into_iter().enumerate() {
        let at = marker_end + 8 * index;
        proxy[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    for slot in [673 - 176, 673 - 148] {
        proxy[slot..slot + 4].copy_from_slice(&0x10_u32.to_le_bytes());
        proxy[slot + 4..slot + 8].copy_from_slice(&0x8000_0000_u32.to_le_bytes());
        proxy[slot + 8..slot + 12].copy_from_slice(&410_u32.to_le_bytes());
    }
    proxy[8..].to_vec()
}

/// A relation of a sketch line of 6 mm on the x axis to the plane y = 0, whose
/// proxy holds `line`. The curve 201 is another sketch line.
fn related_to_plane(
    (last, line): (u8, [f64; 4]),
    class: &'static str,
    body: Vec<u8>,
) -> DecodeResult {
    let mut plane = [0_u8; 100];
    plane[37 + 8..37 + 16].copy_from_slice(&(-1.0_f64).to_le_bytes());
    decode(build_doc(
        &[200, 201, RELATION],
        vec![
            (200, LINE, line_body(0.003, 0.0, 0.009, 0.0)),
            (201, LINE, line_body(0.001, 0.002, 0.009, 0.002)),
            (RELATION, class, body),
            (PROXY_ID, PROXY, plane_proxy(last, line)),
            (410, "ReferencePlaneObject", plane[8..].to_vec()),
        ],
    ))
}

#[test]
fn the_drawn_length_of_a_reference_plane_is_no_operand_of_an_equal_relation() {
    for last in [PLANE_BYTE, 0x01, 0x02, 0x03] {
        for line in [
            [-0.003, 0.0, 0.003, 0.0],
            [-0.003, 0.004, 0.003, 0.004],
            [0.0, 0.0, 0.0, 0.006],
        ] {
            let body = pair_body(200, PROXY_ID);
            let result = related_to_plane((last, line), EQUAL, body);
            assert_eq!(reading(&result), Reading::Unread, "{last} {line:?}");
            assert_eq!(assumed_uses(&result), 0, "{last} {line:?}");
        }
    }
}

#[test]
fn a_reference_plane_is_no_mirror_image_of_a_sketch_line() {
    for last in [PLANE_BYTE, 0x01, 0x02, 0x03] {
        for (first, second) in [(201, PROXY_ID), (PROXY_ID, 201)] {
            let body = symmetric_body(200, first, second, 0x0);
            let line = [0.001, -0.002, 0.009, -0.002];
            let result = related_to_plane((last, line), "CLSID_JSymmetric2d", body);
            assert_eq!(reading(&result), Reading::Unread, "{last} {first}");
            assert_eq!(assumed_uses(&result), 0, "{last} {first}");
        }
    }
}

#[test]
fn a_reference_plane_that_holds_the_projected_line_is_the_operand() {
    let parallel = || ("CLSID_JParallel2d", pair_body(200, PROXY_ID));
    let point_on = || ("CLSID_JPointOn2d", point_on_body(200, PROXY_ID, 0x1));

    for (class, body) in [parallel(), point_on()] {
        let result = related_to_plane((PLANE_BYTE, [-0.05, 0.0, 0.05, 0.0]), class, body);
        assert_eq!(reading(&result), Reading::Stated);
        assert!(matches!(
            relation(&result),
            SketchRelation::Parallel {
                b: Operand::Frame(PrincipalEntity::XAxis),
                ..
            } | SketchRelation::Coincident {
                b: Operand::Frame(PrincipalEntity::XAxis),
                ..
            }
        ));
    }

    // The projected line is off the plane, so the plane is not its operand.
    let (class, body) = parallel();
    let result = related_to_plane((PLANE_BYTE, [-0.05, 0.004, 0.05, 0.004]), class, body);
    assert_eq!(reading(&result), Reading::Stated);
    let SketchRelation::Parallel { b, .. } = relation(&result) else {
        panic!("expected parallel");
    };
    witness(b);
}

#[test]
fn the_keypoints_of_a_projected_arc_follow_its_stored_direction() {
    // A quarter of the circle of radius 5 mm about the origin. The stored
    // start of a clockwise arc is its first point in stored order.
    let half = 0.005 * std::f64::consts::FRAC_1_SQRT_2;
    let quarter = std::f64::consts::FRAC_PI_2;
    for (direction, first, last) in [(1, 0.0, quarter), (0, quarter, 0.0)] {
        let ends = if direction == 1 {
            [[0.005, 0.0], [0.0, 0.005]]
        } else {
            [[0.0, 0.005], [0.005, 0.0]]
        };
        for (selector, [u, v]) in [
            (0x1, ends[0]),
            (0x2, ends[1]),
            (0x4, [0.0, 0.0]),
            (0x20, [half, half]),
        ] {
            let mut proxy = make_g2d_proxy(
                [0xC8, 0x04, 0x93, 0x49, 0x00],
                &G2D_ARC_MARKER,
                &[0.0, 0.0, 0.005],
                Some((direction, first, last)),
            );
            let operands = [(200, 0x1), (PROXY_ID, selector)];
            let on_point = related(
                vec![(200, LINE, line_body(u, v, 0.03, 0.04))],
                ("CLSID_JKeyPoint2d", keypoint_body(operands)),
                proxy.clone(),
            );
            assert_eq!(
                reading(&on_point),
                Reading::Stated,
                "{selector:#x}, direction {direction}"
            );
            // The direction byte follows the marker and three values.
            proxy[100 - 8 + G2D_ARC_MARKER.len() + 24] = 2;
            let no_direction = related(
                vec![(200, LINE, line_body(u, v, 0.03, 0.04))],
                ("CLSID_JKeyPoint2d", keypoint_body(operands)),
                proxy,
            );
            assert_eq!(reading(&no_direction), Reading::Unread);
        }
    }
}

#[test]
fn a_relation_of_another_length_does_not_use_a_projected_curve() {
    let mut body = point_on_body(200, PROXY_ID, 0x1);
    body.extend_from_slice(&[0; 4]);
    let result = related(
        vec![(200, LINE, line_body(0.003, 0.0, 0.004, 0.007))],
        ("CLSID_JPointOn2d", body),
        line_proxy([0.0, 0.0, 0.02, 0.0]),
    );
    assert_eq!(reading(&result), Reading::Unread);
}

#[test]
fn a_curve_is_collinear_concentric_or_equal_to_a_projected_curve() {
    let along = || line_proxy([0.0, 0.0, 0.02, 0.0]);
    let ring = || circle_proxy([0.01, 0.01, 0.004]);
    let line = |u, v| (200, LINE, line_body(0.03, 0.0, u, v));
    let disc = |u, r| (200, CIRCLE, circle_body(u, 0.01, r));
    let arc = || (200, ARC, arc_body(0.01, 0.01, 0.004, 1, 0.0, 1.0));
    let cases = [
        (COLLINEAR, line(0.05, 0.0), along(), Reading::Stated),
        (COLLINEAR, line(0.05, 0.01), along(), Reading::Disagrees),
        (COLLINEAR, line(0.05, 0.0), ring(), Reading::Unread),
        (CONCENTRIC, disc(0.01, 0.002), ring(), Reading::Stated),
        (CONCENTRIC, arc(), ring(), Reading::Stated),
        (CONCENTRIC, disc(0.02, 0.002), ring(), Reading::Disagrees),
        (CONCENTRIC, disc(0.01, 0.002), along(), Reading::Unread),
        (EQUAL, line(0.03, 0.02), along(), Reading::Stated),
        (EQUAL, line(0.03, 0.03), along(), Reading::Disagrees),
        (EQUAL, disc(0.03, 0.004), ring(), Reading::Stated),
        (EQUAL, disc(0.03, 0.005), ring(), Reading::Disagrees),
        (EQUAL, disc(0.03, 0.004), along(), Reading::Unread),
    ];
    for (index, (class, curve, proxy, expected)) in cases.into_iter().enumerate() {
        let result = related(vec![curve], (class, pair_body(200, PROXY_ID)), proxy);
        assert_eq!(reading(&result), expected, "{class}, case {index}");
        let stated = expected == Reading::Stated;
        assert_eq!(assumed_uses(&result), usize::from(stated), "case {index}");
        if !stated {
            continue;
        }
        let projected = match relation(&result) {
            SketchRelation::Collinear { b, .. } | SketchRelation::Concentric { b, .. } => b,
            SketchRelation::Equal { members } => &members[1],
            other => panic!("expected a pair relation, got {other:?}"),
        };
        witness(projected);
    }
}

#[test]
fn a_point_of_a_projected_line_lies_on_a_sketch_curve() {
    let across = |u| (200, LINE, line_body(u, -0.01, u, 0.01));
    for (selector, u, expected) in [
        (0x1, 0.002, Reading::Stated),
        (0x2, 0.02, Reading::Stated),
        (0x2, 0.002, Reading::Disagrees),
        (0x4, 0.002, Reading::Unread),
    ] {
        let result = related(
            vec![across(u)],
            ("CLSID_JPointOn2d", point_on_body(PROXY_ID, 200, selector)),
            line_proxy([0.002, 0.0, 0.02, 0.0]),
        );
        assert_eq!(reading(&result), expected, "{selector:#x} at {u}");
        let stated = expected == Reading::Stated;
        assert_eq!(assumed_uses(&result), usize::from(stated));
        if stated {
            let SketchRelation::Coincident {
                a,
                b: Operand::Entity(_),
            } = relation(&result)
            else {
                panic!("expected coincident");
            };
            let point = witness(a).point.unwrap().get();
            assert!((point.x - u * 1000.0).abs() < 1e-9 && point.y.abs() < 1e-9);
        }
    }
}

#[test]
fn a_point_lies_at_the_intersection_of_a_sketch_curve_and_a_projected_line() {
    for (start, constraints, disagrees) in [
        ([0.004, 0.0], 2, 0),
        ([0.004, 0.002], 0, 1),
        ([0.005, 0.0], 0, 1),
    ] {
        let mut body = vec![0_u8; 38 - 8];
        put_u32(&mut body, 8, 200);
        put_u32(&mut body, 12, 201);
        put_u32(&mut body, 16, PROXY_ID);
        put_u32(&mut body, 34, 0x1);
        let result = related(
            vec![
                (200, LINE, line_body(start[0], start[1], 0.03, 0.04)),
                (201, LINE, line_body(0.004, -0.01, 0.004, 0.01)),
            ],
            ("CLSID_JIntersect2d", body),
            line_proxy([0.0, 0.0, 0.02, 0.0]),
        );
        assert_checks(&result);
        let relations = &result.ir().design.sketch_constraints;
        assert_eq!(relations.len(), constraints, "{start:?}");
        assert_eq!(
            messages(&result, "sketch.relation-disagrees").len(),
            disagrees,
            "{start:?}"
        );
        assert!(messages(&result, "sketch.relations-unread").is_empty());
        assert_eq!(assumed_uses(&result), usize::from(constraints > 0));
        let projected = relations.iter().filter_map(|constraint| {
            let SketchRelation::Coincident {
                a: Operand::Entity(_),
                b: b @ Operand::Model(_),
            } = &constraint.relation
            else {
                return None;
            };
            Some(witness(b))
        });
        assert_eq!(projected.count(), constraints / 2);
    }
}

#[test]
fn a_projected_line_is_the_mirror_image_of_a_sketch_line() {
    for (v, expected) in [(-0.005, Reading::Stated), (-0.006, Reading::Disagrees)] {
        let result = related(
            vec![
                (200, LINE, line_body(0.0, 0.0, 0.02, 0.0)),
                (201, LINE, line_body(0.001, 0.002, 0.009, 0.005)),
            ],
            (
                "CLSID_JSymmetric2d",
                symmetric_body(200, 201, PROXY_ID, 0x0),
            ),
            line_proxy([0.001, -0.002, 0.009, v]),
        );
        assert_eq!(reading(&result), expected, "{v}");
        assert_eq!(
            assumed_uses(&result),
            usize::from(expected == Reading::Stated)
        );
        if expected == Reading::Stated {
            let SketchRelation::Symmetric {
                a: Operand::Entity(_),
                b,
                about: Operand::Entity(_),
            } = relation(&result)
            else {
                panic!("expected symmetric");
            };
            witness(b);
        }
    }
}

#[test]
fn the_settled_uses_of_a_projected_curve_charge_no_assumption() {
    let result = point_on(line_proxy([0.0, 0.0, 0.02, 0.0]));
    assert_eq!(reading(&result), Reading::Stated);
    assert_eq!(assumed_uses(&result), 0);
}

#[test]
fn a_fillet_arc_is_tangent_to_a_sketch_line_and_a_projected_line() {
    let half_turn = std::f64::consts::PI;
    // The arc has its centre at (2, 2) mm and touches x = 0 and y = 0.
    let arc = arc_body(0.002, 0.002, 0.002, 1, half_turn, 1.5 * half_turn);
    for (class, v, constraints) in [
        ("CLSID_JFilletCns2d", 0.0, 2),
        ("CLSID_JFilletCns2d", 0.001, 0),
        ("FilletCns", 0.0, 2),
        ("FilletCns", 0.001, 0),
    ] {
        let mut body = vec![0_u8; 62 - 8];
        put_u32(&mut body, 8, 200);
        put_u32(&mut body, 12, 201);
        put_u32(&mut body, 16, PROXY_ID);
        let result = related(
            vec![
                (200, LINE, line_body(0.0, 0.01, 0.0, 0.002)),
                (201, ARC, arc.clone()),
            ],
            (class, body),
            line_proxy([0.002, v, 0.02, v]),
        );
        assert_checks(&result);
        let relations = &result.ir().design.sketch_constraints;
        assert_eq!(relations.len(), constraints);
        assert_eq!(
            messages(&result, "sketch.relation-disagrees").len(),
            usize::from(constraints == 0)
        );
        assert!(messages(&result, "sketch.relations-unread").is_empty());
        assert_eq!(assumed_uses(&result), usize::from(constraints > 0));
        for constraint in relations {
            let SketchRelation::Tangent { b, contact, .. } = &constraint.relation else {
                panic!("expected tangent");
            };
            // Only the two sketch curves share an end of the sketch.
            assert_eq!(contact.is_some(), matches!(b, Operand::Entity(_)));
        }
    }
}

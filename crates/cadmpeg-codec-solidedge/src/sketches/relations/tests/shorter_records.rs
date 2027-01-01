// SPDX-License-Identifier: Apache-2.0
//! The shorter relation records of older saves (§5.5).

use super::projected::keypoint_body;
use super::*;
use crate::test_support::shorter_relations::{
    marked_orientation, numbered_align, numbered_point_on, numbered_points, plain_orientation,
    plain_pair,
};
use crate::test_support::spline_body;

type Curve = (u32, &'static str, Vec<u8>);

const RELATION: u32 = 300;

#[derive(Debug, PartialEq, Clone, Copy)]
enum Outcome {
    Stated,
    Disagrees,
    Unread,
}

/// Decode `curves` with one relation record.
fn decoded(curves: &[Curve], class: &'static str, body: &[u8]) -> DecodeResult {
    let mut members = curves
        .iter()
        .filter(|(_, class, _)| !matches!(*class, "CLSID_JMTopologyProxy" | "ReferencePlaneObject"))
        .map(|(id, _, _)| *id)
        .collect::<Vec<_>>();
    members.push(RELATION);
    let mut objects = curves.to_vec();
    objects.push((RELATION, class, body.to_vec()));
    let result = decode(build_doc(&members, objects));
    assert_checks(&result);
    result
}

fn outcome(result: &DecodeResult) -> Outcome {
    let stated = result.ir().design.sketch_constraints.len();
    let disagrees = messages(result, "sketch.relation-disagrees").len();
    let unread = messages(result, "sketch.relations-unread").len();
    match (stated, disagrees, unread) {
        (0, 1, 0) => Outcome::Disagrees,
        (0, 0, 1) => Outcome::Unread,
        (1.., 0, 0) => Outcome::Stated,
        other => panic!("unexpected counts {other:?}"),
    }
}

fn outcome_of(curves: &[Curve], class: &'static str, body: &[u8]) -> Outcome {
    outcome(&decoded(curves, class, body))
}

/// In millimetres: 200 from (0, 0) to (10, 0), 201 from (10, 0) to (10, 10),
/// 202 from (0, 20) to (10, 20), 209 from (0, 40) to (5, 45), and the circle
/// 203 of radius 5 about (15, 10).
fn curves() -> Vec<Curve> {
    vec![
        (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.010, 0.0)),
        (201, "CLSID_JLine2d", line_body(0.010, 0.0, 0.010, 0.010)),
        (202, "CLSID_JLine2d", line_body(0.0, 0.020, 0.010, 0.020)),
        (203, "CLSID_JCircle2d", circle_body(0.015, 0.010, 0.005)),
        (209, "CLSID_JLine2d", line_body(0.0, 0.040, 0.005, 0.045)),
    ]
}

/// The classes of one relation: the current name and the older name.
struct Row {
    classes: [&'static str; 2],
    holds: Vec<u8>,
    misses: Vec<u8>,
    unknown_number: Option<Vec<u8>>,
}

fn rows() -> Vec<Row> {
    let mut rows = Vec::new();
    let point_rows = [
        (
            ["CLSID_JKeyPoint2d", "KeyPoint Constraint"],
            [(200, 1), (201, 0)],
            [(200, 0), (201, 0)],
        ),
        (
            ["CLSID_JAlignHz2d", "AlignHorizontal Constraint"],
            [(200, 0), (201, 0)],
            [(200, 0), (201, 1)],
        ),
        (
            ["CLSID_JAlignVt2d", "AlignVertical Constraint"],
            [(200, 1), (201, 1)],
            [(200, 0), (201, 1)],
        ),
    ];
    for (classes, holds, misses) in point_rows {
        for len in [26, 30] {
            rows.push(Row {
                classes,
                holds: numbered_points(len, holds),
                misses: numbered_points(len, misses),
                unknown_number: Some(numbered_points(len, [(200, 3), (201, 0)])),
            });
        }
        if classes[0] != "CLSID_JKeyPoint2d" {
            let align = |points: [(u32, u32); 2]| {
                numbered_align(points, points.map(|(_, number)| number + 1))
            };
            rows.push(Row {
                classes,
                holds: align(holds),
                misses: align(misses),
                unknown_number: Some(align([(200, 3), (201, 0)])),
            });
        }
    }
    for len in [22, 26] {
        rows.push(Row {
            classes: ["CLSID_JPointOn2d", "OnElement Constraint"],
            holds: numbered_point_on(len, (200, 1), 201),
            misses: numbered_point_on(len, (200, 0), 201),
            unknown_number: Some(numbered_point_on(len, (200, 3), 201)),
        });
    }
    for (classes, along, across) in [
        (["CLSID_JHoriz2d", "Horizontal Constraint"], 200, 201),
        (["CLSID_JVert2d", "Vertical Constraint"], 201, 200),
    ] {
        rows.push(Row {
            classes,
            holds: plain_orientation(along),
            misses: plain_orientation(across),
            unknown_number: None,
        });
        for mark in [0, 4] {
            rows.push(Row {
                classes,
                holds: marked_orientation(along, mark),
                misses: marked_orientation(across, mark),
                unknown_number: None,
            });
        }
    }
    for (classes, holds, misses) in [
        (
            ["CLSID_JEqual2d", "Equal Constraint"],
            (200, 202),
            (200, 209),
        ),
        (
            ["CLSID_JTangent2d", "Tangent Constraint"],
            (201, 203),
            (209, 203),
        ),
        (
            ["CLSID_JPerpendicular2d", "Perpendicular Constraint"],
            (200, 201),
            (200, 209),
        ),
        (
            ["CLSID_JParallel2d", "Parallel Constraint"],
            (200, 202),
            (200, 209),
        ),
    ] {
        rows.push(Row {
            classes,
            holds: plain_pair(holds.0, holds.1),
            misses: plain_pair(misses.0, misses.1),
            unknown_number: None,
        });
    }
    rows
}

#[test]
fn a_shorter_record_states_only_a_relation_that_the_saved_curves_have() {
    for row in rows() {
        for class in row.classes {
            let len = row.holds.len() + 8;
            let result = decoded(&curves(), class, &row.holds);
            assert_eq!(outcome(&result), Outcome::Stated, "{class} {len}");
            assert_eq!(
                messages(&result, "feature.legacy-operands-assumed").is_empty(),
                class.starts_with("CLSID_"),
                "{class} {len}"
            );
            assert_eq!(
                outcome_of(&curves(), class, &row.misses),
                Outcome::Disagrees,
                "{class} {len}"
            );
            if let Some(unknown) = &row.unknown_number {
                assert_eq!(
                    outcome_of(&curves(), class, unknown),
                    Outcome::Unread,
                    "{class} {len}"
                );
            }
        }
    }
}

#[test]
fn a_record_one_byte_longer_than_a_shorter_record_stays_unread() {
    for row in rows() {
        let mut longer = row.holds;
        longer.push(0);
        let class = row.classes[1];
        assert_eq!(
            outcome_of(&curves(), class, &longer),
            Outcome::Unread,
            "{class} {}",
            longer.len() + 8
        );
    }
}

#[test]
fn a_shorter_record_with_a_nonzero_tail_stays_unread() {
    for row in rows() {
        // The 46-byte record ends with a selector and the marked record with a word.
        let mut body = row.holds;
        if let Some(last) = body.last_mut() {
            *last = 1;
        }
        let class = row.classes[0];
        assert_eq!(
            outcome_of(&curves(), class, &body),
            Outcome::Unread,
            "{class}"
        );
    }
}

/// The current and the shorter record give the same constraint, points and ids.
#[test]
fn a_shorter_record_states_what_the_current_record_states() {
    let mut keypoint = vec![0_u8; 46 - 8];
    put_u32(&mut keypoint, 8, 200);
    put_u32(&mut keypoint, 12, 201);
    put_u32(&mut keypoint, 34, 0x2);
    put_u32(&mut keypoint, 42, 0x1);
    let mut align = vec![0_u8; 74 - 8];
    put_u32(&mut align, 12, 200);
    put_u32(&mut align, 16, 202);
    put_u32(&mut align, 46, 0x20);
    put_u32(&mut align, 54, 0x20);
    put_f64(&mut align, 58, 1.0);
    let mut on = vec![0_u8; 34 - 8];
    put_u32(&mut on, 8, 200);
    put_u32(&mut on, 12, 201);
    put_u32(&mut on, 30, 0x2);
    let mut horizontal = vec![0_u8; 38 - 8];
    put_u32(&mut horizontal, 8, 200);
    put_f64(&mut horizontal, 22, 1.0);
    let middles = [(200, 2), (202, 2)];
    for (class, current, shorter) in [
        (
            "CLSID_JKeyPoint2d",
            keypoint,
            numbered_points(26, [(200, 1), (201, 0)]),
        ),
        (
            "CLSID_JAlignVt2d",
            align.clone(),
            numbered_points(30, middles),
        ),
        (
            "CLSID_JAlignVt2d",
            align,
            numbered_align(middles, [0x20, 0x20]),
        ),
        ("CLSID_JPointOn2d", on, numbered_point_on(22, (200, 1), 201)),
        ("CLSID_JHoriz2d", horizontal, plain_orientation(200)),
        (
            "CLSID_JTangent2d",
            pair_body(201, 203),
            plain_pair(201, 203),
        ),
    ] {
        let current = decoded(&curves(), class, &current);
        let shorter = decoded(&curves(), class, &shorter);
        let (current, shorter) = (&current.ir().design, &shorter.ir().design);
        assert!(!current.sketch_constraints.is_empty(), "{class}");
        assert_eq!(current.sketch_constraints, shorter.sketch_constraints);
        assert_eq!(current.sketch_entities, shorter.sketch_entities);
    }
}

/// Numbers 1 and 2 name the stored ends of an arc, in both directions.
#[test]
fn a_line_joins_an_arc_at_the_stored_end_that_the_number_names() {
    use DefiningRole::{End, Start};
    let ends = [(0.010, 0.0), (0.0, 0.010)];
    for (direction, roles) in [(0, [End, Start]), (1, [Start, End])] {
        for (index, (u, v)) in ends.into_iter().enumerate() {
            let curves = vec![
                (
                    200,
                    "CLSID_JArc2d",
                    arc_body(0.0, 0.0, 0.010, direction, 0.0, FRAC_PI_2),
                ),
                (201, "CLSID_JLine2d", line_body(u, v, u + 0.005, v + 0.005)),
            ];
            let class = "KeyPoint Constraint";
            let numbers = if index == 0 { [1, 2] } else { [2, 1] };
            let named = numbered_points(30, [(200, numbers[0]), (201, 0)]);
            let result = decoded(&curves, class, &named);
            assert_eq!(outcome(&result), Outcome::Stated);
            let design = &result.ir().design;
            let SketchRelation::Coincident {
                a: Operand::Entity(a),
                ..
            } = &design.sketch_constraints[0].relation
            else {
                panic!("expected a coincidence");
            };
            let entity = design
                .sketch_entities
                .iter()
                .find(|entity| &entity.id == a)
                .unwrap();
            assert_eq!(entity.roles[0].role, roles[index]);
            let Some(PlanarCurve::Point(point)) = entity.definition.solved_curve() else {
                panic!("expected a point");
            };
            assert!((point.get().u - 1000.0 * u).abs() < 1e-6);
            assert!((point.get().v - 1000.0 * v).abs() < 1e-6);

            let other = numbered_points(30, [(200, numbers[1]), (201, 0)]);
            assert_eq!(outcome_of(&curves, class, &other), Outcome::Disagrees);
        }
    }
}

#[test]
fn number_zero_names_the_centre_of_a_curve_and_the_point_of_a_hole_or_sketch_point() {
    let mut hole = vec![0_u8; 24 - 8];
    put_f64(&mut hole, 8, 0.010);
    let mut point = vec![0_u8; 30 - 8];
    put_f64(&mut point, 10, 0.010);
    let line = (201, "CLSID_JLine2d", line_body(0.010, 0.0, 0.020, 0.0));
    let arc = arc_body(0.010, 0.0, 0.003, 1, 0.0, FRAC_PI_2);
    for (class, body, number, expected) in [
        ("CLSID_JArc2d", arc.clone(), 0, Outcome::Stated),
        ("CLSID_JArc2d", arc, 3, Outcome::Unread),
        (
            "CLSID_JCircle2d",
            circle_body(0.010, 0.0, 0.003),
            0,
            Outcome::Stated,
        ),
        (
            "CLSID_JCircle2d",
            circle_body(0.010, 0.0, 0.003),
            1,
            Outcome::Unread,
        ),
        ("CLSID_JHole2d", hole.clone(), 0, Outcome::Stated),
        ("CLSID_JHole2d", hole, 1, Outcome::Unread),
        ("CLSID_JPoint2d", point.clone(), 0, Outcome::Stated),
        ("CLSID_JPoint2d", point.clone(), 1, Outcome::Unread),
        ("Point Object", point, 0, Outcome::Stated),
    ] {
        let curves = [(200, class, body), line.clone()];
        let record = numbered_points(26, [(200, number), (201, 0)]);
        assert_eq!(
            outcome_of(&curves, "CLSID_JKeyPoint2d", &record),
            expected,
            "{class} {number}"
        );
    }
}

#[test]
fn the_point_selector_joins_a_sketch_point_to_a_line_end() {
    let curves = |x| {
        let mut point = vec![0_u8; 30 - 8];
        put_f64(&mut point, 10, x);
        let line = line_body(0.010, 0.0, 0.020, 0.0);
        [(200, "CLSID_JPoint2d", point), (201, "CLSID_JLine2d", line)]
    };
    let joins = |x, selector| {
        let record = keypoint_body([(200, selector), (201, 0x1)]);
        outcome_of(&curves(x), "CLSID_JKeyPoint2d", &record)
    };
    assert_eq!(joins(0.010, 0x40), Outcome::Stated);
    assert_eq!(joins(0.012, 0x40), Outcome::Disagrees);
    assert_eq!(joins(0.010, 0x20), Outcome::Unread);

    let mut hole = vec![0_u8; 24 - 8];
    put_f64(&mut hole, 8, 0.010);
    let mut curves = curves(0.010);
    curves[0] = (200, "CLSID_JHole2d", hole);
    let record = keypoint_body([(200, 0x40), (201, 0x1)]);
    assert_eq!(
        outcome_of(&curves, "CLSID_JKeyPoint2d", &record),
        Outcome::Unread
    );
}

/// The spline runs from (0, 0) to (10, 0) mm with its middle at (5, 5) mm.
fn spline() -> Curve {
    let poles = [[0.0, 0.0], [0.005, 0.010], [0.010, 0.0]];
    let body = spline_body(&poles, &[(3, 0.0), (3, 1.0)]);
    (200, "CLSID_JBspCurve2d", body)
}

#[test]
fn a_shorter_record_reads_a_point_on_a_spline_but_no_point_number_of_it() {
    let on = numbered_point_on(22, (201, 0), 200);
    for (v, expected) in [(0.005, Outcome::Stated), (0.006, Outcome::Disagrees)] {
        let line = (201, "CLSID_JLine2d", line_body(0.005, v, 0.020, 0.030));
        assert_eq!(
            outcome_of(&[spline(), line], "CLSID_JPointOn2d", &on),
            expected
        );
    }
    let line = (201, "CLSID_JLine2d", line_body(0.0, 0.0, 0.020, 0.030));
    let end = numbered_points(26, [(200, 0), (201, 0)]);
    assert_eq!(
        outcome_of(&[spline(), line], "CLSID_JKeyPoint2d", &end),
        Outcome::Unread
    );
}

/// The first quarter of the ellipse about (0, 0) with the radii 20 mm along x
/// and 10 mm along y.
fn quarter_ellipse_body() -> Vec<u8> {
    let mut arc = vec![0_u8; 71 - 8];
    put_f64(&mut arc, 26, 0.020);
    put_f64(&mut arc, 42, 0.5);
    arc[50 - 8] = 1;
    put_f64(&mut arc, 59, FRAC_PI_2);
    arc
}

#[test]
fn a_shorter_record_reads_a_point_on_the_ellipse_of_an_arc() {
    let arc = quarter_ellipse_body();
    let on = numbered_point_on(26, (201, 0), 200);
    for (u, v, expected) in [
        (0.0, 0.010, Outcome::Stated),
        (-0.020, 0.0, Outcome::Stated),
        (0.0, 0.011, Outcome::Disagrees),
    ] {
        let curves = [
            (200, "CLSID_JEllipArc2d", arc.clone()),
            (201, "CLSID_JLine2d", line_body(u, v, 0.050, 0.050)),
        ];
        assert_eq!(
            outcome_of(&curves, "OnElement Constraint", &on),
            expected,
            "{u} {v}"
        );
    }
}

/// The spline leaves (0, 0) along (1, 2).
#[test]
fn a_shorter_tangent_to_a_spline_needs_a_common_end_and_direction() {
    for (line, expected) in [
        (line_body(0.0, 0.0, -0.005, -0.010), Outcome::Stated),
        (line_body(0.0, 0.0, -0.005, 0.0), Outcome::Disagrees),
        (line_body(0.0, 0.050, 0.005, 0.060), Outcome::Unread),
    ] {
        let curves = [spline(), (201, "CLSID_JLine2d", line)];
        let tangent = plain_pair(200, 201);
        assert_eq!(outcome_of(&curves, "CLSID_JTangent2d", &tangent), expected);
    }
}

#[test]
fn a_shorter_perpendicular_line_runs_through_the_centre_of_a_circle() {
    for (v, expected) in [(0.010, Outcome::Stated), (0.011, Outcome::Disagrees)] {
        let curves = [
            (200, "CLSID_JCircle2d", circle_body(0.015, 0.010, 0.005)),
            (201, "CLSID_JLine2d", line_body(0.0, v, 0.005, v)),
        ];
        for pair in [plain_pair(200, 201), plain_pair(201, 200)] {
            assert_eq!(
                outcome_of(&curves, "Perpendicular Constraint", &pair),
                expected
            );
        }
    }
}

#[test]
fn a_shorter_record_with_an_undecided_or_unsupported_operand_stays_unread() {
    let null = numbered_points(26, [(0, 0), (201, 0)]);
    let same_point = numbered_points(26, [(200, 1), (200, 1)]);
    let contradiction = numbered_align([(200, 0), (201, 0)], [0x2, 0x1]);
    for (class, body) in [
        ("CLSID_JKeyPoint2d", null),
        ("CLSID_JAlignHz2d", same_point),
        ("CLSID_JAlignHz2d", contradiction),
        ("CLSID_JHoriz2d", marked_orientation(200, 5)),
        ("CLSID_JHoriz2d", plain_orientation(203)),
        ("CLSID_JParallel2d", plain_pair(200, 203)),
        ("CLSID_JConcentric2d", plain_pair(203, 203)),
        ("CLSID_JColinear2d", plain_pair(200, 202)),
    ] {
        assert_eq!(
            outcome_of(&curves(), class, &body),
            Outcome::Unread,
            "{class}"
        );
    }
}

/// The proxy names a plane that cuts the sketch along v = 0, on which each
/// longer record would state its relation.
#[test]
fn a_shorter_record_with_a_proxy_operand_stays_unread() {
    let mut plane = [0_u8; 100];
    plane[37 + 8..37 + 16].copy_from_slice(&(-1.0_f64).to_le_bytes());
    let mut proxy = [0_u8; 673];
    proxy[8..12].copy_from_slice(&0x8000_0025_u32.to_le_bytes());
    proxy[20..25].copy_from_slice(&[0xC8, 0x04, 0x93, 0x48, 0x00]);
    for slot in [673 - 176, 673 - 148] {
        proxy[slot..slot + 4].copy_from_slice(&0x10_u32.to_le_bytes());
        proxy[slot + 4..slot + 8].copy_from_slice(&0x8000_0000_u32.to_le_bytes());
        proxy[slot + 8..slot + 12].copy_from_slice(&400_u32.to_le_bytes());
    }
    let curves = [
        (200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.020, 0.0)),
        (202, "CLSID_JCircle2d", circle_body(0.0, 0.005, 0.005)),
        (400, "ReferencePlaneObject", plane[8..].to_vec()),
        (401, "CLSID_JMTopologyProxy", proxy[8..].to_vec()),
    ];
    let mut on = vec![0_u8; 34 - 8];
    put_u32(&mut on, 8, 200);
    put_u32(&mut on, 12, 401);
    put_u32(&mut on, 30, 0x1);
    for (class, current, shorter) in [
        ("CLSID_JPointOn2d", on, numbered_point_on(22, (200, 0), 401)),
        (
            "CLSID_JTangent2d",
            pair_body(202, 401),
            plain_pair(202, 401),
        ),
    ] {
        assert_eq!(outcome_of(&curves, class, &current), Outcome::Stated);
        assert_eq!(outcome_of(&curves, class, &shorter), Outcome::Unread);
    }
}

/// The arc runs clockwise from (10, 0) to (0, 10) about (0, 0).
#[test]
fn an_alignment_with_selectors_reads_the_stored_ends_of_a_clockwise_arc() {
    let curves = [
        (
            200,
            "CLSID_JArc2d",
            arc_body(0.0, 0.0, 0.010, 0, 0.0, FRAC_PI_2),
        ),
        (201, "CLSID_JLine2d", line_body(0.005, 0.010, 0.010, 0.030)),
    ];
    for (class, number, expected) in [
        ("CLSID_JAlignHz2d", 2, Outcome::Stated),
        ("CLSID_JAlignHz2d", 1, Outcome::Disagrees),
        ("CLSID_JAlignVt2d", 2, Outcome::Disagrees),
    ] {
        let record = numbered_align([(200, number), (201, 0)], [number, 0x1]);
        assert_eq!(
            outcome_of(&curves, class, &record),
            expected,
            "{class} {number}"
        );
    }
    let record = numbered_align([(200, 1), (201, 1)], [0x1, 0x2]);
    assert_eq!(
        outcome_of(&curves, "CLSID_JAlignVt2d", &record),
        Outcome::Stated
    );
}

#[test]
fn an_alignment_with_selectors_needs_equal_point_numbers_only() {
    let class = "AlignHorizontal Constraint";
    let points = [(200, 0), (201, 0)];
    let mut unnamed_bytes = numbered_align(points, [0x1, 0x1]);
    unnamed_bytes[24 - 8..30 - 8].fill(0xAA);
    assert_eq!(
        outcome_of(&curves(), class, &unnamed_bytes),
        Outcome::Stated
    );
    for repeat_at in [30, 38] {
        let mut other_number = numbered_align(points, [0x1, 0x1]);
        put_u32(&mut other_number, repeat_at, 1);
        assert_eq!(
            outcome_of(&curves(), class, &other_number),
            Outcome::Unread,
            "{repeat_at}"
        );
    }
}

#[test]
fn a_shorter_record_aligns_the_ends_of_one_line_but_joins_no_curve_to_itself() {
    let ends = [(200, 0), (200, 1)];
    for (class, body, expected) in [
        (
            "CLSID_JAlignHz2d",
            numbered_points(26, ends),
            Outcome::Stated,
        ),
        (
            "CLSID_JAlignHz2d",
            numbered_align(ends, [0x1, 0x2]),
            Outcome::Stated,
        ),
        (
            "CLSID_JAlignVt2d",
            numbered_points(26, ends),
            Outcome::Disagrees,
        ),
        (
            "CLSID_JKeyPoint2d",
            numbered_points(26, ends),
            Outcome::Unread,
        ),
        (
            "CLSID_JPointOn2d",
            numbered_point_on(22, (200, 0), 200),
            Outcome::Unread,
        ),
        ("CLSID_JEqual2d", plain_pair(200, 200), Outcome::Unread),
    ] {
        assert_eq!(outcome_of(&curves(), class, &body), expected, "{class}");
    }
}

#[test]
fn a_shorter_record_with_an_absent_operand_stays_unread() {
    for absent in [0, 999] {
        for (class, body) in [
            (
                "CLSID_JKeyPoint2d",
                numbered_points(30, [(200, 1), (absent, 0)]),
            ),
            (
                "CLSID_JAlignVt2d",
                numbered_align([(absent, 0), (201, 0)], [0x1, 0x1]),
            ),
            ("CLSID_JPointOn2d", numbered_point_on(22, (absent, 0), 200)),
            ("CLSID_JPointOn2d", numbered_point_on(26, (200, 0), absent)),
            ("CLSID_JHoriz2d", plain_orientation(absent)),
            ("CLSID_JVert2d", marked_orientation(absent, 4)),
            ("CLSID_JTangent2d", plain_pair(201, absent)),
        ] {
            assert_eq!(
                outcome_of(&curves(), class, &body),
                Outcome::Unread,
                "{class} {absent}"
            );
        }
    }
}

#[test]
fn a_marked_orientation_record_needs_zero_bytes_before_the_mark() {
    for at in [12, 13] {
        let mut body = marked_orientation(200, 4);
        body[at - 8] = 1;
        assert_eq!(
            outcome_of(&curves(), "Horizontal Constraint", &body),
            Outcome::Unread,
            "{at}"
        );
    }
}

/// The line 210 starts at (5, 0), the middle of the line 200.
#[test]
fn number_two_names_the_middle_of_a_line() {
    let mut curves = curves();
    curves.push((210, "CLSID_JLine2d", line_body(0.005, 0.0, 0.005, 0.030)));
    for (class, body) in [
        (
            "CLSID_JKeyPoint2d",
            numbered_points(26, [(200, 2), (210, 0)]),
        ),
        ("CLSID_JPointOn2d", numbered_point_on(22, (200, 2), 210)),
    ] {
        let result = decoded(&curves, class, &body);
        assert_eq!(outcome(&result), Outcome::Stated, "{class}");
        let middles = result
            .ir()
            .design
            .sketch_constraints
            .iter()
            .filter(|constraint| matches!(constraint.relation, SketchRelation::Midpoint { .. }))
            .count();
        assert_eq!(middles, 1, "{class}");
    }
}

/// The elliptical arc runs along y at its start (20, 0). Each circular arc has
/// a radius of 5 mm: the first runs along y at (20, 0), the second along x at
/// (20, 0), and the third has no end in common.
#[test]
fn a_shorter_tangent_of_two_arcs_is_decided_at_their_common_end() {
    for (center, expected) in [
        ((0.015, 0.0), Outcome::Stated),
        ((0.020, 0.005), Outcome::Disagrees),
        ((0.100, 0.0), Outcome::Unread),
    ] {
        let curves = [
            (200, "CLSID_JEllipArc2d", quarter_ellipse_body()),
            (
                201,
                "CLSID_JArc2d",
                arc_body(center.0, center.1, 0.005, 1, -FRAC_PI_2, 0.0),
            ),
        ];
        for pair in [plain_pair(200, 201), plain_pair(201, 200)] {
            assert_eq!(
                outcome_of(&curves, "Tangent Constraint", &pair),
                expected,
                "{center:?}"
            );
        }
    }
}

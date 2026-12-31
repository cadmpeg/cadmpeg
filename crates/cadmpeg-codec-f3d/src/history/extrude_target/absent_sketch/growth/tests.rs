// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_ir::scalar::PositiveLength;

fn line(start: (f64, f64), end: (f64, f64)) -> PlanarSegment {
    PlanarSegment::Line {
        start: Point2::new(start.0, start.1),
        end: Point2::new(end.0, end.1),
    }
}

fn arc(start_angle: f64, end_angle: f64) -> PlanarSegment {
    PlanarSegment::Arc {
        center: Point2::new(0.0, 0.0),
        radius: PositiveLength::try_from(2.0).unwrap(),
        start_angle,
        end_angle,
    }
}

#[test]
fn the_rest_of_a_line_is_what_no_other_line_runs_along() {
    let others = [
        line((4.0, 0.0), (3.0, 0.0)),
        line((7.0, 0.0), (12.0, 0.0)),
        line((0.0, 1.0), (10.0, 1.0)),
    ];
    let rest = uncovered(&line((0.0, 0.0), (10.0, 0.0)), &others, 1e-6);
    assert_eq!(
        rest,
        [line((0.0, 0.0), (3.0, 0.0)), line((4.0, 0.0), (7.0, 0.0))]
    );
}

#[test]
fn the_rest_of_an_arc_runs_over_the_zero_angle() {
    let rest = uncovered(&arc(5.0, 8.0), &[arc(0.5, 0.0)], 1e-6);
    let [PlanarSegment::Arc {
        start_angle: first,
        end_angle: second,
        ..
    }, PlanarSegment::Arc {
        start_angle: third,
        end_angle: fourth,
        ..
    }] = rest[..]
    else {
        panic!("two arcs")
    };
    for (angle, expected) in [
        (first, 5.0),
        (second, TAU),
        (third, TAU + 0.5),
        (fourth, 8.0),
    ] {
        assert!((angle - expected).abs() < 1e-9, "{angle} {expected}");
    }
}

#[test]
fn pieces_join_to_rings_only_where_each_end_meets_one_other() {
    let square = [
        line((0.0, 0.0), (1.0, 0.0)),
        line((1.0, 1.0), (1.0, 0.0)),
        line((1.0, 1.0), (0.0, 1.0)),
        line((0.0, 1.0), (0.0, 0.0)),
    ];
    let joined = rings(square.to_vec(), 1e-6).unwrap();
    assert_eq!(joined.iter().map(Vec::len).collect::<Vec<_>>(), [4]);
    assert!(rings(square[..3].to_vec(), 1e-6).is_none());
    assert_eq!(rings(vec![arc(0.0, TAU)], 1e-6).unwrap().len(), 1);
}

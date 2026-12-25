// SPDX-License-Identifier: Apache-2.0

use super::*;

fn triangle() -> [Point2; 3] {
    [
        Point2::new(0.0, 0.0),
        Point2::new(3.0, 0.0),
        Point2::new(0.0, 3.0),
    ]
}

#[test]
fn certified_boundary_borrows_its_loop() {
    let loop_ = super::super::CertifiedProfileLoop::from_vertices(&triangle()).unwrap();
    let boundary = super::super::ProfileBoundary::CertifiedLoop(loop_);
    assert!(matches!(
        boundary.certified_loop(),
        Some(std::borrow::Cow::Borrowed(_))
    ));
}

fn tube_square(
    center: Point2,
    half: f64,
    per_side: usize,
    error: f64,
) -> Vec<super::super::CertifiedPiece> {
    let corners = [
        Point2::new(center.u - half, center.v - half),
        Point2::new(center.u + half, center.v - half),
        Point2::new(center.u + half, center.v + half),
        Point2::new(center.u - half, center.v + half),
    ];
    let steps = f64::from(u32::try_from(per_side).unwrap());
    let mut pieces = Vec::new();
    for (index, start) in corners.iter().enumerate() {
        let end = corners[(index + 1) % corners.len()];
        for step in 0..per_side {
            let at = |ordinal: usize| {
                let fraction = f64::from(u32::try_from(ordinal).unwrap()) / steps;
                Point2::new(
                    start.u + (end.u - start.u) * fraction,
                    start.v + (end.v - start.v) * fraction,
                )
            };
            pieces.push(super::super::CertifiedPiece::Tube(
                super::super::CertifiedCurveTube {
                    start: at(step),
                    end: at(step + 1),
                    error,
                },
            ));
        }
    }
    pieces
}

fn all_pairs_separated(
    left: &[super::super::CertifiedPiece],
    right: &[super::super::CertifiedPiece],
) -> bool {
    left.iter()
        .all(|left| right.iter().all(|right| left.separated_from(right)))
}

#[test]
fn certified_pieces_separated_matches_every_pair_test() {
    let origin = Point2::new(0.0, 0.0);
    let outer = tube_square(origin, 10.0, 40, 0.01);
    let cases = [
        tube_square(origin, 5.0, 40, 0.01),
        tube_square(origin, 9.995, 40, 0.01),
        tube_square(Point2::new(4.0, 0.0), 6.5, 40, 0.01),
        tube_square(Point2::new(30.0, 30.0), 5.0, 40, 0.01),
        tube_square(origin, 10.0, 40, 0.0),
    ];
    let expected = [true, false, false, true, false];
    for (inner, expected) in cases.iter().zip(expected) {
        assert_eq!(all_pairs_separated(&outer, inner), expected);
        assert_eq!(
            super::super::certified_pieces_separated(&outer, inner),
            expected
        );
        assert_eq!(
            super::super::certified_pieces_separated(inner, &outer),
            expected
        );
    }
}

#[test]
fn certified_pieces_separated_rejects_exact_lines_that_share_an_endpoint() {
    let shared = Point2::new(1.0, 1.0);
    let left = [super::super::CertifiedPiece::Exact(
        cadmpeg_ir::math::planar::segment::PlanarSegment::Line {
            start: Point2::new(0.0, 0.0),
            end: shared,
        },
    )];
    let right = [super::super::CertifiedPiece::Exact(
        cadmpeg_ir::math::planar::segment::PlanarSegment::Line {
            start: shared,
            end: Point2::new(2.0, 0.0),
        },
    )];
    assert!(!super::super::certified_pieces_separated(&left, &right));
}

#[test]
fn certified_loops_apart_are_disjoint_and_nested_or_crossing_ones_are_not() {
    use super::super::{CertifiedProfileLoop, ProfileBoundary};
    let loop_at = |offset: f64, scale: f64| {
        let vertices =
            triangle().map(|at| Point2::new(offset + scale * at.u, offset + scale * at.v));
        ProfileBoundary::CertifiedLoop(CertifiedProfileLoop::from_vertices(&vertices).unwrap())
    };
    let first = loop_at(0.0, 1.0);
    for (offset, scale, apart) in [
        (5.0, 1.0, true),
        (-0.5, 0.1, true),
        (0.5, 0.2, false),
        (0.5, 1.0, false),
    ] {
        let other = loop_at(offset, scale);
        assert_eq!(first.is_provably_disjoint(&other), apart, "{offset}");
        assert_eq!(other.is_provably_disjoint(&first), apart, "{offset}");
    }
}

#[test]
fn a_whole_circle_holds_the_points_inside_it_at_the_height_of_its_ends() {
    use std::f64::consts::TAU;
    let center = Point2::new(14.0, 5.0);
    let radius = PositiveLength::new(3.0).unwrap();
    for first in [0.0, 0.3, 4.0] {
        for (start_angle, end_angle) in [(first, first + TAU), (first + TAU, first)] {
            let circle = super::super::CertifiedProfileLoop::from_segments([PlanarSegment::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            }])
            .unwrap();
            let height = 3.0 * first.sin();
            for v in [height.next_down(), height, height.next_up()] {
                for (u, inside) in [(-9.0, false), (0.0, true), (9.0, false)] {
                    let point = Point2::new(center.u + u, center.v + v);
                    assert_eq!(
                        circle.contains_point(point),
                        Some(inside),
                        "{point:?} from {start_angle} to {end_angle}"
                    );
                }
            }
        }
    }
}

// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::math::{Point2, Point3};

fn linear_weld<P: Copy + Into<[f64; N]>, const N: usize>(
    points: &mut Vec<P>,
    point: P,
    tolerance: f64,
) -> usize {
    points
        .iter()
        .position(|held| distance((*held).into(), point.into()) <= tolerance)
        .unwrap_or_else(|| {
            points.push(point);
            points.len() - 1
        })
}

#[test]
fn node_index_matches_linear_arrangement_node_order() {
    let tol = 1.0e-5;
    let pts = [
        Point2::new(0.0, 0.0),
        Point2::new(4.0e-5, 0.0),
        Point2::new(4.0e-5 - 0.5e-5, 0.2e-5),
        Point2::new(-1.0e-6, 1.0e-6),
        Point2::new(0.2e-5, -0.3e-5),
        Point2::new(10.0, -20.0),
        Point2::new(10.0 + 0.9e-5, -20.0),
        Point2::new(10.0 + 1.5e-5, -20.0),
        Point2::new(10.0 + 0.4e-5, -20.0),
        Point2::new(-4.0e-5, -4.0e-5),
        Point2::new(-4.0e-5 + 0.6e-5, -4.0e-5 + 0.6e-5),
    ];
    let mut linear = Vec::new();
    let mut indexed = PointGrid::<_, 2>::new(tol);
    for pt in pts {
        let a = linear_weld(&mut linear, pt, tol);
        let b = indexed.weld(pt);
        assert_eq!(a, b);
    }
    assert_eq!(indexed.points().len(), linear.len());
    for (a, b) in indexed.points().iter().zip(linear.iter()) {
        assert_eq!(a.u.to_bits(), b.u.to_bits());
        assert_eq!(a.v.to_bits(), b.v.to_bits());
    }
}

#[test]
fn a_crowd_of_points_welds_as_a_search_of_every_point_does() {
    for tolerance in [0.0, 1.0e-9, 1.0e-3, 7.0] {
        let sparse = tolerance * 2.0_f64.powi(54);
        for center in [0.0, 4.0 * tolerance, -1.0e4, 1.0e25, f64::INFINITY, sparse] {
            let mut linear = Vec::new();
            let mut grid = PointGrid::<_, 3>::new(tolerance);
            for step in 0..125 {
                let step = f64::from(step * 31 % 125);
                let at = |unit: f64| center + 0.7 * tolerance * ((step / unit).floor() % 5.0 - 2.0);
                let point = Point3::new(at(1.0), at(5.0), at(25.0));
                assert_eq!(
                    grid.weld(point),
                    linear_weld(&mut linear, point, tolerance),
                    "{tolerance} {center} {step}"
                );
            }
        }
    }
}

#[test]
fn near_points_come_by_number_and_a_chain_is_not_followed() {
    let mut grid = PointGrid::<_, 2>::new(1.0);
    for u in [2.4, 0.0, 0.8, 1.6, 0.8] {
        grid.push(Point2::new(u, 0.0));
    }
    assert_eq!(grid.near(Point2::new(0.8, 0.0)), vec![1, 2, 3, 4]);
    assert_eq!(grid.first_near(Point2::new(3.0, 0.0)), Some(0));
    assert_eq!(grid.first_near(Point2::new(0.8, 1.5)), None);
}

#[test]
fn nearby_points_come_with_their_distance_and_the_cells_hold_more() {
    let grid = PointGrid::<_, 2>::of(1.0, [0.0, 0.5, 1.25, 9.0].map(|u| Point2::new(u, 0.0)));
    let origin = Point2::new(0.0, 0.0);
    let mut nearby = grid.nearby(origin).collect::<Vec<_>>();
    nearby.sort_unstable_by_key(|(number, _)| *number);
    assert_eq!(nearby, [(0, 0.0), (1, 0.5)]);
    let mut around = grid.around(origin).collect::<Vec<_>>();
    around.sort_unstable();
    assert_eq!(around, [0, 1, 2]);
}

#[test]
fn the_first_near_point_is_the_first_of_a_scan() {
    for tolerance in [0.5, 1e-6, 0.0] {
        let steps = [-2.0, -1.0, -0.5, -0.0, 0.0, 0.5, 1.0, 2.0, 3.0];
        let mut points = Vec::new();
        for x in steps {
            for y in steps {
                points.push([x * tolerance, y * tolerance, -x * tolerance]);
            }
        }
        points.push([1e300, 0.0, 0.0]);
        points.push([f64::INFINITY, 0.0, 0.0]);
        points.extend(points.clone());
        let mut grid = PointGrid::<_, 3>::new(tolerance);
        for point in points {
            let scanned = grid
                .points()
                .iter()
                .position(|known| distance(*known, point) <= tolerance);
            assert_eq!(grid.first_near(point), scanned, "{point:?}");
            grid.push(point);
        }
    }
}

#[test]
fn cell_range_does_not_overflow_to_infinity_bits() {
    let tolerance = 1.0e307;
    let reach = 1.5 * tolerance;
    let grid = PointGrid::<[f64; 1], 1>::new(tolerance);
    let low = grid.grid.cell_at([1.75e308], -reach);
    let high = grid.grid.cell_at([1.75e308], reach);
    assert!(
        high[0].saturating_sub(low[0]) <= 16,
        "low={low:?}, high={high:?}"
    );
}

#[test]
fn cell_grid_indexes_cells_and_neighbors_respect_i64_bounds() {
    let mut grid = CellGrid::<[f64; 2], 2>::new(2.0);
    assert_eq!(grid.push([0.5, 1.5]), 0);
    assert_eq!(grid.push([1.9, 0.1]), 1);
    assert_eq!(grid.push([2.5, 0.5]), 2);
    let home = grid.cell_of([0.0, 0.0]);
    assert_eq!(home, [0, 0]);
    let mut members: Vec<_> = grid.in_cell(home).collect();
    members.sort_unstable();
    assert_eq!(members, [0, 1]);
    assert_eq!(grid.in_cell([1, 0]).collect::<Vec<_>>(), [2]);
    assert_eq!(neighbor_cells([0, 0]).count(), 9);
    let mut at_corner: Vec<_> = neighbor_cells([i64::MIN, i64::MAX]).collect();
    at_corner.sort_unstable();
    assert_eq!(
        at_corner,
        [
            [i64::MIN, i64::MAX - 1],
            [i64::MIN, i64::MAX],
            [i64::MIN + 1, i64::MAX - 1],
            [i64::MIN + 1, i64::MAX],
        ]
    );
    assert_eq!(range_cells([2, 0], [1, 3]).count(), 0);
}

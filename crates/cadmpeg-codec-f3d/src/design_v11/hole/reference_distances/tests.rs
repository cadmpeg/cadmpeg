// SPDX-License-Identifier: Apache-2.0

use super::*;

const UP: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};

fn row(origin: [f64; 2], direction: [f64; 2], distance: f64) -> Row {
    Row {
        origin: Point3::new(origin[0], origin[1], 3.0),
        direction: UnitVector3::normalized(Vector3::new(direction[0], direction[1], 0.0)).unwrap(),
        distance,
    }
}

fn moved(stored: [f64; 2], rows: &[Row; 2]) -> Option<[f64; 2]> {
    let stored = Point3::new(stored[0], stored[1], 7.0);
    measured(UP, stored, rows, 1.0e-6).map(|point| {
        assert!((point.z - 7.0).abs() < 1.0e-9);
        [point.x, point.y]
    })
}

#[test]
fn the_distances_move_the_position_on_its_side_of_each_edge() {
    let square = |first: f64, second: f64| {
        [
            row([0.0, 0.0], [0.0, 1.0], first),
            row([0.0, 0.0], [-1.0, 0.0], second),
        ]
    };
    for (stored, distances, expected) in [
        ([-0.25, 11.0], [0.0, 12.0], [0.0, 12.0]),
        ([-5.0, 11.0], [6.0, 11.0], [-6.0, 11.0]),
        ([5.0, -2.0], [6.0, 3.0], [6.0, -3.0]),
    ] {
        let [x, y] = moved(stored, &square(distances[0], distances[1])).unwrap();
        assert!((x - expected[0]).abs() < 1.0e-9, "{x} {expected:?}");
        assert!((y - expected[1]).abs() < 1.0e-9, "{y} {expected:?}");
    }
    let slanted = [
        row([0.0, 0.0], [1.0, 0.0], 2.0),
        row([0.0, 0.0], [1.0, 1.0], 1.0),
    ];
    let [x, y] = moved([5.0, 2.5], &slanted).unwrap();
    assert!((y - 2.0).abs() < 1.0e-9);
    assert!((x - y - 2.0_f64.sqrt()).abs() < 1.0e-9);
}

#[test]
fn a_position_with_its_distances_or_without_a_known_side_stays() {
    let rows = |first: f64, direction: [f64; 2]| {
        [
            row([0.0, 0.0], [0.0, 1.0], first),
            row([0.0, 0.0], direction, 4.0),
        ]
    };
    assert_eq!(moved([6.0, 4.0], &rows(6.0, [1.0, 0.0])), None);
    assert_eq!(moved([0.0, 4.0], &rows(6.0, [1.0, 0.0])), None);
    assert_eq!(moved([6.0, 4.0], &rows(-7.0, [1.0, 0.0])), None);
    assert_eq!(moved([6.0, 4.0], &rows(7.0, [0.0, 1.0])), None);
}

#[test]
fn an_edge_that_leaves_its_chord_has_no_line() {
    let point = |x: f64, y: f64| FinitePoint3::new(Point3::new(x, y, 0.0)).unwrap();
    let edge = |middle: f64, slope: f64| Witness {
        point: Some(point(5.0, middle)),
        direction: UnitVector3::normalized(Vector3::new(-1.0, slope, 0.0)),
        endpoints: Some([point(0.0, 0.0), point(10.0, 0.0)]),
        ..Witness::default()
    };
    assert!(line(&edge(0.0, 0.0), 1.0e-6).is_some());
    assert!(line(&edge(1.0, 0.0), 1.0e-6).is_none());
    assert!(line(&edge(0.0, 1.0), 1.0e-6).is_none());
}

//! The radius of a circle stated by a six-point grid.

use crate::records::SketchInputKind;
use crate::test_support::sketch_records::{coded_record_head, lane_marker};

use super::super::coordinate_circle_radius;

/// One coordinate of a 3 by 2 grid sits a last bit off its line. The radius is
/// still the radius of the exact grid.
/// The radius that the grid states for a circle at (1, 1).
fn radius_of(grid: [[f64; 2]; 6]) -> Option<f64> {
    let mut payload = Vec::new();
    coded_record_head(&mut payload, 2, 4);
    payload.extend_from_slice(&0x1eu16.to_le_bytes());
    payload.extend_from_slice(&[0; 16]);
    payload.extend_from_slice(&1u32.to_le_bytes());
    payload.extend_from_slice(&[0; 6]);
    payload.extend_from_slice(&(-2i32).to_le_bytes());
    payload.extend_from_slice(&[0; 42]);
    payload.extend_from_slice(&[0; 4]);
    payload.extend_from_slice(crate::resolved_features::SKETCH_MARKER);

    let circle = lane_marker(
        "circle",
        "sketch",
        0,
        0,
        SketchInputKind::LineOrCircle,
        Some([1.0, 1.0]),
    );
    let points = grid
        .into_iter()
        .enumerate()
        .map(|(index, point)| {
            lane_marker(
                &format!("p{index}"),
                "sketch",
                u32::try_from(index).unwrap() + 1,
                200 + u64::try_from(index).unwrap(),
                SketchInputKind::Point,
                Some(point),
            )
        })
        .collect::<Vec<_>>();
    let markers = points.iter().collect::<Vec<_>>();
    coordinate_circle_radius(&payload, &circle, &markers)
}

#[test]
fn a_grid_circle_keeps_its_radius_when_one_coordinate_moves_by_a_last_bit() {
    let grid = [
        [0.0, 0.0],
        [1.0 + 1.0e-12, 0.0],
        [2.0, 0.0],
        [0.0, 2.0],
        [1.0, 2.0],
        [2.0, 2.0],
    ];
    assert_eq!(radius_of(grid), Some(1.0));
}

/// Two markers a last bit apart are one point of the grid, so five points
/// state no grid.
#[test]
fn a_grid_of_five_points_and_a_copy_states_no_radius() {
    let grid = [
        [0.0, 0.0],
        [1.0, 0.0],
        [2.0, 0.0],
        [0.0, 2.0],
        [2.0, 2.0],
        [2.0, 2.0 + 1.0e-12],
    ];
    assert_eq!(radius_of(grid), None);
}

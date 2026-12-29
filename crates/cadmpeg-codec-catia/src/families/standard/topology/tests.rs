// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::scalar::FinitePoint3;

use super::{Boundary, StandardTopology};

const TRIANGLE: [[usize; 2]; 3] = [[0, 1], [1, 2], [2, 0]];

fn topology(
    faces: &[Vec<Vec<(usize, bool)>>],
    edge_vertices: &[[usize; 2]],
    vertices: usize,
) -> Option<StandardTopology> {
    StandardTopology::new(
        faces,
        edge_vertices.to_vec(),
        vec![FinitePoint3::ZERO; vertices],
    )
}

#[test]
fn a_boundary_returns_to_its_first_vertex() {
    let closes = |rows: &[(usize, bool)]| Boundary::new(rows, &TRIANGLE).is_some();
    assert!(closes(&[(0, false), (1, false), (2, false)]));
    assert!(closes(&[(2, true), (1, true), (0, true)]));
    assert!(!closes(&[(0, false), (1, false)]));
    assert!(!closes(&[(0, false), (1, true), (2, false)]));
    assert!(!closes(&[]));
}

#[test]
fn a_row_or_vertex_outside_its_table_is_refused() {
    let triangle = vec![vec![(0, false), (1, false), (2, false)]];
    assert!(topology(std::slice::from_ref(&triangle), &TRIANGLE, 3).is_some());
    assert!(topology(std::slice::from_ref(&triangle), &TRIANGLE, 2).is_none());
    assert!(topology(&[triangle], &TRIANGLE[..2], 3).is_none());
}

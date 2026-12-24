// SPDX-License-Identifier: Apache-2.0
use super::transform_from_stored;
use cadmpeg_ir::transform::Transform;

/// The stored triples are the images of X, Y, and Z, then the translation.
#[test]
fn the_occurrence_rows_are_the_transpose_of_the_stored_rotation() {
    let stored = [
        0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 10.0, 20.0, 30.0,
    ];
    let expected = Transform::affine([
        [0.0, -1.0, 0.0, 10.0],
        [1.0, 0.0, 0.0, 20.0],
        [0.0, 0.0, 1.0, 30.0],
    ]);
    assert!(expected.is_some());
    assert_eq!(transform_from_stored(&stored), expected);
}

#[test]
fn a_scaled_matrix_is_not_a_placement() {
    let scaled = [2.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
    assert_eq!(transform_from_stored(&scaled), None);
}

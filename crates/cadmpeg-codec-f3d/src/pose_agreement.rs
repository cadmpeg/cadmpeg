// SPDX-License-Identifier: Apache-2.0
//! Compare two poses element by element.

use cadmpeg_ir::transform::Transform;

/// Whether each translation element of `left` and `right` differs by at most
/// `translation_mm`, and each other element by at most `rotation`.
pub(crate) fn transforms_agree(
    left: Transform,
    right: Transform,
    translation_mm: f64,
    rotation: f64,
) -> bool {
    left.rows()
        .iter()
        .flatten()
        .zip(right.rows().iter().flatten())
        .enumerate()
        .all(|(at, (a, b))| {
            let tolerance = if at % 4 == 3 {
                translation_mm
            } else {
                rotation
            };
            (a - b).abs() <= tolerance
        })
}

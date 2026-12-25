// SPDX-License-Identifier: Apache-2.0

use super::alignment;
use cadmpeg_ir::design::construction::FrameAxis;

#[test]
fn alignment_places_the_motion_axis_on_z() {
    for (axis, row) in [(FrameAxis::X, 0), (FrameAxis::Y, 1), (FrameAxis::Z, 2)] {
        let turn = alignment(axis).affine_rows();
        for (i, values) in turn.iter().enumerate() {
            assert_eq!(values[2], if i == row { 1.0 } else { 0.0 });
        }
    }
}

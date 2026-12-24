// SPDX-License-Identifier: Apache-2.0
//! The frame of a solved direction with two turned components.

use crate::records::feature::direction_frame::{DesignDirectionFrame, DesignDirectionLocator};

/// The frame of a direction of a component with a quarter turn about Y, for a
/// feature of a component with a quarter turn about X.
pub(crate) fn located_direction() -> DesignDirectionFrame {
    let locator = |record_index, [x, y, z]: [[f64; 4]; 3]| {
        let pose = [x, y, z, [0.0, 0.0, 0.0, 1.0]].try_into().unwrap();
        Box::new(DesignDirectionLocator { record_index, pose })
    };
    DesignDirectionFrame::Located {
        owner: locator(
            140,
            [
                [1.0, 0.0, 0.0, 5.0],
                [0.0, 0.0, -1.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
            ],
        ),
        source: locator(
            141,
            [
                [0.0, 0.0, 1.0, 10.0],
                [0.0, 1.0, 0.0, 0.0],
                [-1.0, 0.0, 0.0, 0.0],
            ],
        ),
    }
}

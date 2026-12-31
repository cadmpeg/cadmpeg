// SPDX-License-Identifier: Apache-2.0
//! The frame of a solved direction with two components.

use crate::records::feature::direction_frame::{DesignDirectionFrame, DesignDirectionLocator};

const ABOUT_X: [[f64; 4]; 3] = [
    [1.0, 0.0, 0.0, 5.0],
    [0.0, 0.0, -1.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
];
const ABOUT_Y: [[f64; 4]; 3] = [
    [0.0, 0.0, 1.0, 10.0],
    [0.0, 1.0, 0.0, 0.0],
    [-1.0, 0.0, 0.0, 0.0],
];
const UPRIGHT: [[f64; 4]; 3] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];
const OBLIQUE: [[f64; 4]; 3] = [
    [1.0, 0.0, 0.0, 5.0],
    [0.0, 0.6, -0.8, 0.0],
    [0.0, 0.8, 0.6, 0.0],
];

fn located(owner: [[f64; 4]; 3], source: [[f64; 4]; 3], assumed: bool) -> DesignDirectionFrame {
    let locator = |record_index, [x, y, z]: [[f64; 4]; 3]| {
        let pose = [x, y, z, [0.0, 0.0, 0.0, 1.0]].try_into().unwrap();
        Box::new(DesignDirectionLocator { record_index, pose })
    };
    DesignDirectionFrame::Located {
        owner: locator(140, owner),
        source: locator(141, source),
        assumed,
    }
}

pub(crate) fn located_direction() -> DesignDirectionFrame {
    located(ABOUT_X, ABOUT_Y, false)
}

pub(crate) fn assumed_direction() -> DesignDirectionFrame {
    located(ABOUT_X, ABOUT_Y, true)
}

pub(crate) fn root_direction() -> DesignDirectionFrame {
    located(ABOUT_X, UPRIGHT, false)
}

pub(crate) fn own_direction() -> DesignDirectionFrame {
    located(OBLIQUE, OBLIQUE, true)
}

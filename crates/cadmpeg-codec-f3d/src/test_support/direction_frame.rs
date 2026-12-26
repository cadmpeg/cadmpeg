// SPDX-License-Identifier: Apache-2.0
//! The frame of a solved direction with two components.

use crate::test_support::{indexed_header, push_reference_u64};
use cadmpeg_f3d_native::records::feature::direction_frame::{
    DesignDirectionFrame, DesignDirectionLocator,
};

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

#[derive(Clone, Copy)]
pub(crate) struct Locator {
    /// The u32 at offset 39 of the wide form. The version-3 form has none.
    pub(crate) prefix: Option<u32>,
    pub(crate) table: Option<u64>,
    pub(crate) pose: Option<[[f64; 4]; 4]>,
}

pub(crate) fn push_locator(bytes: &mut Vec<u8>, record: u32, scope: u64, locator: Locator) {
    indexed_header(bytes, *b"329", record);
    if let Some(prefix) = locator.prefix {
        bytes.extend_from_slice(&[0; 28]);
        bytes.extend_from_slice(&prefix.to_le_bytes());
        bytes.extend_from_slice(&[0; 13]);
    } else {
        bytes.extend_from_slice(&[0; 10]);
    }
    match locator.table {
        Some(table) => push_reference_u64(bytes, table),
        None => bytes.push(0),
    }
    bytes.push(u8::from(locator.pose.is_none()));
    for value in locator.pose.iter().flatten().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.push(0);
    push_reference_u64(bytes, scope);
    push_reference_u64(bytes, 7);
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
}

// SPDX-License-Identifier: Apache-2.0
//! Bodies of the shorter sketch relation records (§5.5), without the object
//! frame.

use crate::layout::{
    numbered_align_2d, numbered_point_on_2d, numbered_points_2d, object_frame,
    plain_orientation_2d, plain_orientation_2d_marked, plain_pair_2d,
};

fn record(len: usize, words: &[(usize, u32)]) -> Vec<u8> {
    let mut bytes = vec![0_u8; len];
    for &(at, word) in words {
        bytes[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }
    bytes.split_off(object_frame::LEN)
}

/// A shared-point or alignment record. Each point is a curve and a point number.
pub(crate) fn numbered_points(len: usize, [first, second]: [(u32, u32); 2]) -> Vec<u8> {
    record(
        len,
        &[
            (numbered_points_2d::FIRST, first.0),
            (numbered_points_2d::SECOND, second.0),
            (numbered_points_2d::FIRST_NUMBER, first.1),
            (numbered_points_2d::SECOND_NUMBER, second.1),
        ],
    )
}

/// An alignment record that repeats each point number beside its selector.
pub(crate) fn numbered_align(points: [(u32, u32); 2], selectors: [u32; 2]) -> Vec<u8> {
    let [first, second] = points;
    record(
        numbered_align_2d::LEN,
        &[
            (numbered_align_2d::FIRST, first.0),
            (numbered_align_2d::SECOND, second.0),
            (numbered_align_2d::FIRST_NUMBER, first.1),
            (numbered_align_2d::SECOND_NUMBER, second.1),
            (numbered_align_2d::FIRST_NUMBER_REPEAT, first.1),
            (numbered_align_2d::FIRST_SELECTOR, selectors[0]),
            (numbered_align_2d::SECOND_NUMBER_REPEAT, second.1),
            (numbered_align_2d::SECOND_SELECTOR, selectors[1]),
        ],
    )
}

pub(crate) fn numbered_point_on(len: usize, (owner, number): (u32, u32), host: u32) -> Vec<u8> {
    record(
        len,
        &[
            (numbered_point_on_2d::POINT_OWNER, owner),
            (numbered_point_on_2d::CURVE, host),
            (numbered_point_on_2d::POINT_NUMBER, number),
        ],
    )
}

pub(crate) fn plain_orientation(line: u32) -> Vec<u8> {
    record(
        plain_orientation_2d::LEN,
        &[(plain_orientation_2d::ENTITY, line)],
    )
}

pub(crate) fn marked_orientation(line: u32, mark: u32) -> Vec<u8> {
    record(
        plain_orientation_2d_marked::LEN,
        &[
            (plain_orientation_2d_marked::ENTITY, line),
            (plain_orientation_2d_marked::MARK, mark),
        ],
    )
}

pub(crate) fn plain_pair(first: u32, second: u32) -> Vec<u8> {
    record(
        plain_pair_2d::LEN,
        &[
            (plain_pair_2d::FIRST, first),
            (plain_pair_2d::SECOND, second),
        ],
    )
}

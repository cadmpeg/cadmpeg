// SPDX-License-Identifier: Apache-2.0
//! The record lengths of an arc member (`docs/formats/solidedge.md` §5.2).

use cadmpeg_core::decode::View;

use crate::layout::{arc_2d, arc_2d_long};

/// The length of an arc object that ends before the role flags.
const LEN_WITHOUT_FLAGS: usize = arc_2d::FLAGS;

/// The object offsets of the fields of one arc record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArcLayout {
    pub(crate) center_x: usize,
    pub(crate) radius: usize,
    pub(crate) start_angle: usize,
    pub(crate) end_angle: usize,
    /// The role flags, which lie past the end of an object without them.
    pub(crate) flags: usize,
    direction: usize,
    /// The field between the radius and the direction, whose meaning is not
    /// known.
    unidentified: Option<usize>,
}

impl ArcLayout {
    /// The layout that the length of the arc object `bytes` selects. An object
    /// of another length has no layout.
    pub(crate) fn of(bytes: &[u8]) -> Option<Self> {
        match bytes.len() {
            LEN_WITHOUT_FLAGS | arc_2d::LEN => Some(Self {
                center_x: arc_2d::CENTER_X,
                radius: arc_2d::RADIUS,
                start_angle: arc_2d::START_ANGLE,
                end_angle: arc_2d::END_ANGLE,
                flags: arc_2d::FLAGS,
                direction: arc_2d::DIRECTION,
                unidentified: None,
            }),
            arc_2d_long::LEN => Some(Self {
                center_x: arc_2d_long::CENTER_X,
                radius: arc_2d_long::RADIUS,
                start_angle: arc_2d_long::START_ANGLE,
                end_angle: arc_2d_long::END_ANGLE,
                flags: arc_2d_long::FLAGS,
                direction: arc_2d_long::DIRECTION,
                unidentified: Some(arc_2d_long::UNIDENTIFIED),
            }),
            _ => None,
        }
    }

    pub(crate) fn direction(&self, bytes: &[u8]) -> Option<u8> {
        bytes.get(self.direction).copied()
    }

    /// Whether the field of unknown meaning holds a value other than zero.
    pub(crate) fn unidentified_value(&self, bytes: &[u8]) -> bool {
        self.unidentified
            .and_then(|at| View::f64_le_at(bytes, at))
            .is_some_and(|value| value != 0.0)
    }
}

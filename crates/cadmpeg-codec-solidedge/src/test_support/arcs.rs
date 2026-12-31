// SPDX-License-Identifier: Apache-2.0
//! Arc records of a chosen length (`docs/formats/solidedge.md` §5.2).

use crate::layout::{arc_2d, arc_2d_long, object_frame};

/// An arc record written field by field: the centre x and y, the radius, the
/// start angle and the end angle in `values`.
#[derive(Clone, Copy)]
pub(crate) struct ArcRecord {
    pub(crate) values: [f64; 5],
    pub(crate) direction: u8,
    /// The value between the radius and the direction. `None` leaves the field
    /// out.
    pub(crate) unidentified: Option<f64>,
    pub(crate) flags: u32,
    /// The length of the object. A record that is longer than its fields ends
    /// in zero bytes, and a shorter one is cut.
    pub(crate) len: usize,
}

impl ArcRecord {
    /// The 51-byte record, which ends before the role flags.
    pub(crate) const fn without_flags(values: [f64; 5], direction: u8) -> Self {
        Self {
            len: 51,
            ..Self::short(values, direction)
        }
    }

    pub(crate) const fn short(values: [f64; 5], direction: u8) -> Self {
        Self {
            values,
            direction,
            unidentified: None,
            flags: 0,
            len: arc_2d::LEN,
        }
    }

    pub(crate) const fn long(values: [f64; 5], direction: u8) -> Self {
        Self {
            values,
            direction,
            unidentified: Some(0.0),
            flags: 0,
            len: arc_2d_long::LEN,
        }
    }

    pub(crate) fn body(&self) -> Vec<u8> {
        let mut body = vec![0_u8; 10 - object_frame::LEN];
        for value in self.values[..3].iter().chain(&self.unidentified) {
            body.extend_from_slice(&value.to_le_bytes());
        }
        body.push(self.direction);
        for value in &self.values[3..] {
            body.extend_from_slice(&value.to_le_bytes());
        }
        body.extend_from_slice(&self.flags.to_le_bytes());
        body.resize(self.len - object_frame::LEN, 0);
        body
    }
}

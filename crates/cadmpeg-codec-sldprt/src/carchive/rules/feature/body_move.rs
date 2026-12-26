// SPDX-License-Identifier: Apache-2.0
//! The transform block of a move or copy of bodies (`moMoveCopyBodyData_c`).

use crate::carchive::reader::{BodyMotion, Reader, TurnReference, WalkedBodyMove};
use crate::layout::body_move_transform as block;

/// How far a row of the stored rotation can lie from a unit row at right angles
/// to the others.
const EPS_ROTATION: f64 = 1.0e-6;

/// Keep the transform block at `at` of the move or copy whose data starts at
/// `data`, where its fields hold what they must. `reference` is the point or the
/// line of the turn that the data names.
pub(super) fn note(
    reader: &mut Reader<'_>,
    data: usize,
    at: usize,
    reference: Option<TurnReference>,
) {
    if let Some(motion) = motion(reader, at, reference) {
        reader.body_moves.push(WalkedBodyMove { at: data, motion });
    }
}

fn motion(reader: &Reader<'_>, at: usize, reference: Option<TurnReference>) -> Option<BodyMotion> {
    let triple = |offset: usize| {
        let value = |index: usize| {
            let value = reader.pf64(at + offset + 8 * index).ok()?;
            value.is_finite().then_some(value)
        };
        Some([value(0)?, value(1)?, value(2)?])
    };
    let rotation = [
        triple(block::ROTATION)?,
        triple(block::ROTATION + 24)?,
        triple(block::ROTATION + 48)?,
    ];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let square = (0..3).all(|row| {
        (0..3).all(|other| {
            let unit = f64::from(u8::from(row == other));
            (dot(rotation[row], rotation[other]) - unit).abs() <= EPS_ROTATION
        })
    });
    let fixed = reader.pf64(at + block::UNIT).ok()? == block::UNIT_VALUE
        && reader.eq(at + block::ZEROS, &block::ZEROS_VALUE)
        && reader.eq(at + block::ZERO, &block::ZERO_VALUE);
    if !square || !fixed {
        return None;
    }
    let count = reader.pu32(at + block::COPIES).ok()?;
    let copies = match reader.pu32(at + block::COPY).ok()? {
        0 => None,
        1 => Some(count),
        _ => return None,
    };
    Some(BodyMotion {
        rotation,
        shift_m: triple(block::SHIFT)?,
        center_m: triple(block::CENTER)?,
        angles: triple(block::ANGLES)?,
        delta_m: triple(block::DELTA)?,
        copies,
        reference,
    })
}

#[cfg(test)]
mod tests {
    use super::{block, motion};
    use crate::carchive::reader::BodyMotion;
    use crate::test_support::carchive::read_with;

    fn stream(edit: impl FnOnce(&mut Vec<u8>)) -> Option<BodyMotion> {
        let mut bytes = vec![0; block::LEN];
        let mut put = |at: usize, values: &[f64]| {
            for (index, value) in values.iter().enumerate() {
                bytes[at + 8 * index..][..8].copy_from_slice(&value.to_le_bytes());
            }
        };
        // A quarter turn about z through (1, 0, 0), then a move along z.
        put(
            block::ROTATION,
            &[0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
        );
        put(block::SHIFT, &[1.0, -1.0, 0.5]);
        put(block::UNIT, &[1.0]);
        put(block::CENTER, &[1.0, 0.0, 0.0]);
        put(block::ANGLES, &[0.0, 0.0, std::f64::consts::FRAC_PI_2]);
        put(block::DELTA, &[0.0, 0.0, 0.5]);
        bytes[block::COPY] = 1;
        bytes[block::COPIES] = 3;
        edit(&mut bytes);
        read_with(&bytes, None, |reader| motion(reader, 0, None))
    }

    #[test]
    fn a_transform_block_holds_the_turn_the_shift_and_the_copies() {
        let read = stream(|_| {}).expect("the block");
        assert_eq!(read.rotation[0], [0.0, 1.0, 0.0]);
        assert_eq!(read.shift_m, [1.0, -1.0, 0.5]);
        assert_eq!(read.center_m, [1.0, 0.0, 0.0]);
        assert_eq!(read.angles, [0.0, 0.0, std::f64::consts::FRAC_PI_2]);
        assert_eq!(read.delta_m, [0.0, 0.0, 0.5]);
        assert_eq!(read.copies, Some(3));
        let moved = stream(|bytes| bytes[block::COPY] = 0).expect("the block");
        assert_eq!(moved.copies, None);
    }

    #[test]
    fn a_block_whose_fields_do_not_hold_is_none() {
        for at in [block::COPY, block::ZEROS, block::ZERO, block::UNIT + 6] {
            assert_eq!(stream(|bytes| bytes[at] = 2), None, "{at}");
        }
        let skewed = stream(|bytes| {
            bytes[block::ROTATION..][..8].copy_from_slice(&0.5_f64.to_le_bytes());
        });
        assert_eq!(skewed, None);
    }
}

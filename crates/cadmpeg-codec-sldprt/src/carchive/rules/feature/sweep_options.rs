// SPDX-License-Identifier: Apache-2.0
//! The options of a sweep that the archive walk reads in place.

use super::super::super::reader::{Ptr, Reader, WalkedSweepCurve, WalkedSweepOptions};
use crate::layout::sweep_options as options;

/// The bytes that can precede the options.
const LEADS: [usize; 2] = [0, 6];

/// The options that start at `at`, or after the bytes that can precede them.
pub(super) fn at(reader: &Reader<'_>, at: usize) -> Option<WalkedSweepOptions> {
    let start = LEADS.map(|lead| at + lead).into_iter().find(|start| {
        reader
            .pf64(start + options::SCALE)
            .is_ok_and(|scale| scale == options::SCALE_VALUE)
    })?;
    let thin = match reader.byte(start + options::THIN).ok()? {
        0 => None,
        1 => Some(reader.pu32(start + options::WALL_TYPE).ok()?),
        _ => return None,
    };
    let diameter_m = match reader.pu16(start + options::CIRCULAR_SECTION).ok()? {
        0 => None,
        1 => Some(reader.pf64(start + options::DIAMETER).ok()?)
            .filter(|diameter| diameter.is_finite() && *diameter > 0.0),
        _ => return None,
    };
    Some(WalkedSweepOptions { thin, diameter_m })
}

/// Where the reference before the options ends in `span`: after f64 `1`, a flag byte and two i32
/// `-1`.
pub(super) fn after(reader: &Reader<'_>, span: std::ops::Range<usize>) -> Option<usize> {
    let scaled = |scale: usize| reader.pf64(scale).is_ok_and(|scale| scale == 1.0);
    let mut ends = span
        .filter(|&scale| scaled(scale) && reader.ffs(scale + 9, 8))
        .map(|scale| scale + 17);
    ends.find(|&end| at(reader, end).is_some())
}

/// Keep that the sweep read last has no curve of its own, where the pointer after its options,
/// which stand after the six bytes at the read position, is null.
pub(super) fn note_null_curve(reader: &mut Reader<'_>) {
    let pointer = reader.p + LEADS[1] + options::LEN;
    if reader.pu16(pointer).is_ok_and(|pointer| pointer == 0) {
        note_curve(reader, &Ptr::Null);
    }
}

/// Keep the curve feature that `curve` refers to, for the sweep read last.
pub(super) fn note_curve(reader: &mut Reader<'_>, curve: &Ptr) {
    let curve = match (curve.is_null(), curve.class()) {
        (true, _) => WalkedSweepCurve::None,
        (false, Some(class)) => WalkedSweepCurve::Class(class.to_owned()),
        (false, None) => WalkedSweepCurve::Unread,
    };
    if let Some(sweep) = reader.sweeps.last_mut() {
        sweep.curve = curve;
    }
}

#[cfg(test)]
mod tests {
    use super::{at, options, WalkedSweepOptions};
    use crate::test_support::carchive::reader_over;

    fn read(edit: impl FnOnce(&mut Vec<u8>)) -> Option<WalkedSweepOptions> {
        let mut bytes = vec![0; options::LEN];
        bytes[options::SCALE..options::SCALE + 8].copy_from_slice(&1.0_f64.to_le_bytes());
        edit(&mut bytes);
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        at(&reader_over(&ctx, &bytes), 0)
    }

    #[test]
    fn the_options_state_a_wall_only_with_the_thin_byte() {
        let plain = WalkedSweepOptions {
            thin: None,
            diameter_m: None,
        };
        assert_eq!(read(|_| {}), Some(plain));
        assert_eq!(read(|bytes| bytes[options::WALL_TYPE] = 1), Some(plain));
        let thin = read(|bytes| {
            bytes[options::THIN] = 1;
            bytes[options::WALL_TYPE] = 1;
        });
        assert_eq!(thin.expect("options").thin, Some(1));
        assert_eq!(read(|bytes| bytes[options::THIN] = 2), None);
    }

    #[test]
    fn the_options_state_a_diameter_only_for_a_circular_section() {
        let sized = |selector| {
            read(|bytes| {
                bytes[options::CIRCULAR_SECTION] = selector;
                bytes[options::DIAMETER..options::DIAMETER + 8]
                    .copy_from_slice(&0.007_f64.to_le_bytes());
            })
        };
        assert_eq!(sized(1).expect("options").diameter_m, Some(0.007));
        assert_eq!(sized(0).expect("options").diameter_m, None);
    }

    #[test]
    fn six_bytes_can_precede_the_options() {
        assert!(read(|bytes| drop(bytes.splice(0..0, [0; 6]))).is_some());
        assert!(read(|bytes| drop(bytes.splice(0..0, [0; 4]))).is_none());
    }

    #[test]
    fn the_options_of_a_surface_sweep_stand_after_the_reference_of_its_path() {
        let mut bytes = vec![0; 20];
        let component = bytes.len();
        bytes.extend_from_slice(&[0xff; 16]);
        bytes.extend_from_slice(&[0; 9]);
        bytes.extend_from_slice(&1.0_f64.to_le_bytes());
        bytes.push(0);
        bytes.extend_from_slice(&[0xff; 8]);
        let end = bytes.len();
        bytes.extend_from_slice(&[0; 6]);
        let mut fields = vec![0; options::LEN];
        fields[options::SCALE..options::SCALE + 8].copy_from_slice(&1.0_f64.to_le_bytes());
        bytes.extend_from_slice(&fields);
        bytes.extend_from_slice(&[0; 17]);
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let reader = reader_over(&ctx, &bytes);
        let len = bytes.len();
        assert_eq!(super::after(&reader, component..len), Some(end));
        assert_eq!(super::after(&reader, end..len), None);
    }
}

// SPDX-License-Identifier: Apache-2.0
//! The options of a sweep that the archive walk reads in place.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::super::reader::{
    Ptr, Reader, WalkedSweep, WalkedSweepCurve, WalkedSweepOptions, WalkedSweepSection, V,
};
use crate::layout::sweep_options as options;
use crate::sole::unanimous;
use cadmpeg_core::decode::View;

const LEADS: [usize; 2] = [0, 6];

/// Validate and decode a 105-byte `sweep_options` record at `offset` in `payload`.
pub(crate) fn decode(payload: &[u8], offset: usize) -> Option<WalkedSweepOptions> {
    let frame = payload.get(offset..offset.checked_add(options::LEN)?)?;
    if View::f64_le_at(frame, options::SCALE)? != options::SCALE_VALUE {
        return None;
    }
    let thin = match *frame.get(options::THIN)? {
        0 => None,
        1 => Some(View::u32_le_at(frame, options::WALL_TYPE)?),
        _ => return None,
    };
    let diameter_m = match View::u16_le_at(frame, options::CIRCULAR_SECTION)? {
        0 => None,
        1 => {
            if View::u16_le_at(frame, options::SECTION_WORD)? != options::SECTION_WORD_VALUE {
                return None;
            }
            let diameter = View::f64_le_at(frame, options::DIAMETER)?;
            (diameter.is_finite() && diameter > 0.0).then_some(diameter)
        }
        _ => return None,
    };
    Some(WalkedSweepOptions { thin, diameter_m })
}

/// Find and decode a `sweep_options` record starting at `at` or after 6 zero bytes.
pub(crate) fn at_slice(payload: &[u8], at: usize) -> Option<(usize, WalkedSweepOptions)> {
    LEADS.into_iter().find_map(|lead| {
        let start = at.checked_add(lead)?;
        let prefix = payload.get(at..start)?;
        prefix.iter().all(|&byte| byte == 0).then_some(())?;
        Some((start, decode(payload, start)?))
    })
}

pub(super) fn at(reader: &Reader<'_>, at: usize) -> Option<(usize, WalkedSweepOptions)> {
    at_slice(reader.b, at)
}

/// The options of a surface sweep in `span`, which stand after the reference of its path: f64 `1`,
/// a flag byte and two i32 `-1` end that reference.
pub(super) fn after(
    reader: &Reader<'_>,
    mut span: std::ops::Range<usize>,
) -> Option<(usize, WalkedSweepOptions)> {
    let limit = span.end;
    let scaled = |scale: usize| reader.pf64(scale).is_ok_and(|scale| scale == 1.0);
    span.find_map(|scale| {
        if !scaled(scale) {
            return None;
        }
        let ffs_at = scale.checked_add(9)?;
        let end = scale.checked_add(17)?;
        if !reader.ffs(ffs_at, 8) {
            return None;
        }
        let (start, opts) = at(reader, end)?;
        start
            .checked_add(options::LEN)
            .filter(|&opt_end| opt_end <= limit)
            .map(|_| (start, opts))
    })
}

pub(super) fn null_curve(reader: &Reader<'_>, start: usize, limit: usize) -> bool {
    let Some(pointer) = start.checked_add(options::LEN) else {
        return false;
    };
    let Some(end) = pointer.checked_add(2) else {
        return false;
    };
    end <= limit && reader.pu16(pointer).is_ok_and(|pointer| pointer == 0)
}

pub(super) fn note_curve(reader: &mut Reader<'_>, sweep: Option<usize>, curve: &Ptr) {
    let curve = match (curve.is_null(), curve.class()) {
        (true, _) => WalkedSweepCurve::None,
        (false, Some(class)) => WalkedSweepCurve::Class(class.to_owned()),
        (false, None) => WalkedSweepCurve::Unread,
    };
    if let Some(sweep) = sweep.and_then(|sweep| reader.sweeps.get_mut(sweep)) {
        sweep.curve = curve;
    }
}

/// The feature that the curve reference `section` of a sweep names.
pub(super) fn source_section(section: &Ptr) -> WalkedSweepSection {
    let source = section.value().and_then(curve_source);
    source.map_or(WalkedSweepSection::Unread, WalkedSweepSection::Source)
}

/// Notes the `section`, the feature of the `path` and the `options` of the sweep whose feature
/// head is `head`, where it has a name. The path was read from `path_at` on, and the chains in it
/// that name curves name the same ones. The result is its place in the list of the reader.
pub(super) fn note_sweep(
    reader: &mut Reader<'_>,
    head: &V,
    section: WalkedSweepSection,
    (path, path_at): (&Ptr, usize),
    options: Option<WalkedSweepOptions>,
) -> Option<usize> {
    let V::Str(name) = head.get("name") else {
        return None;
    };
    let chosen = reader.contours.iter().any(|(end, _)| *end > path_at);
    let linked = reader.sketch_chains.iter().any(|chain| chain.end > path_at);
    let partial = chosen || linked;
    let chains = reader
        .sketch_chains
        .iter()
        .filter(|chain| chain.end > path_at)
        .map(|chain| &chain.curves);
    let chain = unanimous(chains).filter(|chain| !chain.is_empty());
    let chain = chain.cloned();
    reader.sweeps.push(WalkedSweep {
        name: name.clone(),
        section,
        path: path.value().and_then(curve_source),
        chain,
        partial,
        options,
        curve: WalkedSweepCurve::Unread,
    });
    reader.sweeps.len().checked_sub(1)
}

pub(super) fn curve_source(value: &V) -> Option<u32> {
    match value {
        V::Map(_) => value
            .get("fid")
            .as_int()
            .and_then(|fid| u32::try_from(fid).ok())
            .filter(|fid| *fid != 0)
            .or_else(|| curve_source(value.get("entry"))),
        V::List(values) => curve_source(values.first()?),
        V::Ptr(pointer) => curve_source(pointer.value()?),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{at, options, WalkedSweepOptions};
    use crate::test_support::carchive::reader_over;
    use cadmpeg_test_support::bytes::push_fields;

    fn read(edit: impl FnOnce(&mut Vec<u8>)) -> Option<WalkedSweepOptions> {
        let mut bytes = vec![0; options::LEN];
        bytes[options::SCALE..options::SCALE + 8].copy_from_slice(&1.0_f64.to_le_bytes());
        edit(&mut bytes);
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        at(&reader_over(&ctx, &bytes), 0).map(|(_, options)| options)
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
    fn a_nonzero_section_word_is_rejected_for_a_circular_section() {
        let bad_word = read(|bytes| {
            bytes[options::CIRCULAR_SECTION] = 1;
            bytes[options::SECTION_WORD..options::SECTION_WORD + 2]
                .copy_from_slice(&1_u16.to_le_bytes());
            bytes[options::DIAMETER..options::DIAMETER + 8]
                .copy_from_slice(&0.01_f64.to_le_bytes());
        });
        assert_eq!(bad_word, None);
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
        push_fields(&mut bytes, "ff*16 00*9 f64:1.0");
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
        let plain = WalkedSweepOptions {
            thin: None,
            diameter_m: None,
        };
        assert_eq!(
            super::after(&reader, component..len),
            Some((end + 6, plain))
        );
        assert_eq!(super::after(&reader, end..len), None);
        // The options and the pointer after them end in the object.
        let last = end + 6 + options::LEN;
        assert!(super::after(&reader, component..last).is_some());
        assert_eq!(super::after(&reader, component..last - 1), None);
        assert!(super::null_curve(&reader, end + 6, last + 2));
        assert!(!super::null_curve(&reader, end + 6, last + 1));
    }

    #[test]
    fn a_curve_after_options_without_leading_bytes_is_not_null() {
        let mut bytes = vec![0; options::LEN];
        bytes.extend_from_slice(&[0x12, 0x80, 0, 0, 0, 0, 0, 0]);
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let reader = reader_over(&ctx, &bytes);
        assert!(!super::null_curve(&reader, 0, bytes.len()));
    }

    #[test]
    fn the_curve_of_a_sweep_stays_with_its_entry() {
        use crate::carchive::reader::{Ptr, WalkedSweep, WalkedSweepCurve, WalkedSweepSection};
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut reader = reader_over(&ctx, &[]);
        reader.sweeps.push(WalkedSweep {
            chain: None,
            partial: false,
            name: "Sweep1".to_owned(),
            section: WalkedSweepSection::Unread,
            path: None,
            options: None,
            curve: WalkedSweepCurve::Unread,
        });
        super::note_curve(&mut reader, None, &Ptr::Null);
        assert_eq!(reader.sweeps[0].curve, WalkedSweepCurve::Unread);
        super::note_curve(&mut reader, Some(0), &Ptr::Null);
        assert_eq!(reader.sweeps[0].curve, WalkedSweepCurve::None);
    }

    /// A chooser or a chain after the start of the path tells that the path can be
    /// a part of its sketch, also where no chain names its curves.
    #[test]
    fn a_path_with_a_chooser_or_a_chain_can_be_a_part_of_its_sketch() {
        use crate::carchive::reader::{Ptr, SketchChain, WalkedSweepSection, V};

        let chain = |end, curves: &[u32]| SketchChain {
            end,
            contour: 1,
            curves: curves.to_vec(),
        };
        for (chains, contours, named, partial) in [
            (vec![], vec![], None, false),
            (vec![chain(9, &[1])], vec![(9, 1)], None, false),
            (vec![chain(20, &[1])], vec![], Some(vec![1]), true),
            (vec![chain(20, &[1]), chain(30, &[2])], vec![], None, true),
            (vec![chain(20, &[])], vec![], None, true),
            (vec![], vec![(20, 1)], None, true),
        ] {
            let ctx = cadmpeg_core::decode::test_support::service_decode_context();
            let mut reader = reader_over(&ctx, &[]);
            reader.sketch_chains = chains;
            reader.contours = contours;
            let head = V::map([("name", V::from("Sweep1"))]);
            let section = WalkedSweepSection::Unread;
            super::note_sweep(&mut reader, &head, section, (&Ptr::Null, 10), None).unwrap();
            let sweep = &reader.sweeps[0];
            assert_eq!((&sweep.chain, sweep.partial), (&named, partial));
        }
    }
}

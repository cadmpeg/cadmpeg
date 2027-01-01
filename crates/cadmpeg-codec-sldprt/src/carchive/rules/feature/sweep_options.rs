// SPDX-License-Identifier: Apache-2.0
//! The options of a sweep that the archive walk reads in place.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::super::reader::{
    Ptr, Reader, SweepTwist, WalkedSweep, WalkedSweepCurve, WalkedSweepOptions, WalkedSweepSection,
    V,
};
use crate::layout::sweep_options as options;
use crate::sole::unanimous;
use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::Angle;
use std::ops::Range;

const LEADS: [usize; 2] = [0, 6];

const TWIST_LEAD: u8 = 0x08;
const TWIST_MARK: u8 = 0x02;
const TWIST_WORD: u32 = 1;

/// The bytes that no field of the options holds.
const UNNAMED: [Range<usize>; 5] = [
    0..options::TWIST_LEAD,
    options::TWIST_LEAD + 1..options::SCALE,
    options::SCALE + 8..options::TWIST_MARK,
    options::TURNS + 8..options::CIRCULAR_SECTION,
    options::DIAMETER + 8..options::LEN,
];

/// How far apart two statements of one twist can lie, in radians, for each radian above the first.
const EPS_TWIST: f64 = 1.0e-9;

fn same_twist(one: f64, other: f64) -> bool {
    (one - other).abs() <= EPS_TWIST * one.abs().max(1.0)
}

impl SweepTwist {
    /// What the options `self` and `other` of two configurations state together. Options that
    /// state no twist are read as a twist of zero, so they agree with one.
    pub(crate) fn with(self, other: Self) -> Self {
        let turns = |twist: Self| match twist {
            Self::Unstated => false,
            Self::Angle(angle) => !same_twist(0.0, angle.get()),
            Self::Conflicting => true,
        };
        match (self, other) {
            (Self::Unstated, twist) | (twist, Self::Unstated) if !turns(twist) => Self::Unstated,
            (Self::Angle(one), Self::Angle(two)) if same_twist(one.get(), two.get()) => self,
            _ => Self::Conflicting,
        }
    }
}

fn holds_twist(frame: &[u8]) -> Option<bool> {
    let marked = *frame.get(options::TWIST_LEAD)? == TWIST_LEAD
        && *frame.get(options::TWIST_MARK)? == TWIST_MARK
        && View::u32_le_at(frame, options::TWIST_FIRST_WORD)? == TWIST_WORD
        && View::u32_le_at(frame, options::TWIST_SECOND_WORD)? == TWIST_WORD;
    let zero = |range: Range<usize>| {
        let bytes = frame.get(range);
        bytes.is_some_and(|bytes| bytes.iter().all(|&byte| byte == 0))
    };
    Some(marked && UNNAMED.into_iter().all(zero))
}

fn twist(frame: &[u8]) -> Option<SweepTwist> {
    if !holds_twist(frame)? {
        return Some(SweepTwist::Unstated);
    }
    let twist = View::f64_le_at(frame, options::TWIST)?;
    let turns = View::f64_le_at(frame, options::TURNS)?;
    // Which way a negative value turns is not established.
    let angle = (twist >= 0.0 && same_twist(twist, turns * std::f64::consts::TAU))
        .then_some(twist)
        .and_then(Angle::new);
    Some(angle.map_or(SweepTwist::Conflicting, SweepTwist::Angle))
}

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
    Some(WalkedSweepOptions {
        thin,
        diameter_m,
        twist: twist(frame)?,
    })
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
    mut span: Range<usize>,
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
    use super::{at, options, SweepTwist, WalkedSweepOptions};
    use crate::test_support::carchive::reader_over;
    use crate::test_support::sweeps::put_sweep_twist;
    use cadmpeg_ir::scalar::Angle;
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
            twist: SweepTwist::Unstated,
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

    fn twist_of(twist: f64, turns: f64, edit: impl FnOnce(&mut Vec<u8>)) -> SweepTwist {
        let options = read(|bytes| {
            put_sweep_twist(bytes, twist, turns);
            edit(bytes);
        });
        options.expect("options").twist
    }

    #[test]
    fn the_options_state_a_twist_that_agrees_with_its_turns() {
        use std::f64::consts::{FRAC_PI_2, PI};
        for (twist, turns) in [(FRAC_PI_2, 0.25), (5.0 * PI, 2.5), (0.0, 0.0)] {
            let stated = SweepTwist::Angle(Angle::new(twist).unwrap());
            assert_eq!(twist_of(twist, turns, |_| {}), stated);
        }
        for (twist, turns) in [
            (-3.0 * PI, -1.5),
            (FRAC_PI_2, 0.5),
            (FRAC_PI_2, -0.25),
            (FRAC_PI_2, 0.0),
            (f64::NAN, 0.25),
            (f64::INFINITY, f64::INFINITY),
        ] {
            assert_eq!(twist_of(twist, turns, |_| {}), SweepTwist::Conflicting);
        }
    }

    #[test]
    fn options_agree_on_a_twist_in_any_order() {
        use SweepTwist::{Conflicting, Unstated};
        let zero = SweepTwist::Angle(Angle::ZERO);
        let quarter = SweepTwist::Angle(Angle::QUARTER_TURN);
        for (one, other, both) in [
            (Unstated, Unstated, Unstated),
            (Unstated, zero, Unstated),
            (zero, zero, zero),
            (quarter, quarter, quarter),
            (zero, quarter, Conflicting),
            (Unstated, quarter, Conflicting),
            (Unstated, Conflicting, Conflicting),
            (quarter, Conflicting, Conflicting),
        ] {
            assert_eq!(one.with(other), both);
            assert_eq!(other.with(one), both);
        }
    }

    #[test]
    fn options_of_another_form_state_no_twist() {
        let twist = std::f64::consts::PI;
        for at in [0, 3, 4, 5, 7, 16, 33, 34, 56, 59, 60, 63, 80, 85, 98, 104] {
            let other = twist_of(twist, 0.5, |bytes| bytes[at] ^= 4);
            assert_eq!(other, SweepTwist::Unstated, "+{at}");
        }
        assert_eq!(read(|_| {}).expect("options").twist, SweepTwist::Unstated);
    }

    #[test]
    fn the_wall_and_the_circle_do_not_change_the_twist() {
        let twist = twist_of(std::f64::consts::PI, 0.5, |bytes| {
            bytes[35] = 1;
            bytes[36..44].copy_from_slice(&0.001_f64.to_le_bytes());
            bytes[44..52].copy_from_slice(&0.002_f64.to_le_bytes());
            bytes[52] = 1;
            bytes[86] = 1;
            bytes[90..98].copy_from_slice(&0.007_f64.to_le_bytes());
        });
        assert_eq!(twist, SweepTwist::Angle(Angle::HALF_TURN));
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
            twist: SweepTwist::Unstated,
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

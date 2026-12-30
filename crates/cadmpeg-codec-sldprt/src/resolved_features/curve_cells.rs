// SPDX-License-Identifier: Apache-2.0
//! The cells that the sketch curve records share (`docs/formats/sldprt.md` §2).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::markers::{marker_native_code, sketch_marker_follows};
use super::MINUS_TWO_QUAD;
use crate::brep::feature_source::FeatureSourceId;
use crate::layout::current_extended_zero_tail_92_profile_curve as wide;
use crate::layout::extended_geometry_104_indexed_arc as arc;
use crate::layout::sketch_record_head_48 as head48;
use cadmpeg_core::decode::View;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Locus {
    Profile,
    Geometry,
}

/// The locus of a record with a 64-byte head.
pub(super) fn marker_locus(payload: &[u8], offset: usize) -> Option<Locus> {
    locus_at(payload, offset.checked_add(wide::PROFILE_LOCUS)?)
}

/// The locus of a record with a 48-byte or a 42-byte head.
pub(super) fn shorter_head_locus(payload: &[u8], offset: usize) -> Option<Locus> {
    locus_at(payload, offset.checked_add(head48::LOCUS)?)
}

pub(super) fn locus_at(payload: &[u8], at: usize) -> Option<Locus> {
    match payload.get(at..)?.first_chunk()? {
        [0x04, 0x00, 0x02, 0x00] => Some(Locus::Profile),
        [0x05 | 0x06, 0x00, 0x01, 0x00] => Some(Locus::Geometry),
        _ => None,
    }
}

/// The native value, locus, role, state and selector byte of a record with a
/// 64-byte head. A value exists only where the head holds the f32 -1.0 before
/// the selector and the f64 1.0 at its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CurveHead(
    pub(super) u32,
    pub(super) Locus,
    pub(super) u16,
    pub(super) u16,
    pub(super) u8,
);

impl CurveHead {
    pub(super) fn at(payload: &[u8], offset: usize) -> Option<Self> {
        let selector_at = offset.checked_add(wide::SELECTOR)?;
        let cells = payload.get(selector_at..)?.first_chunk()?;
        let [0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, selector, 0x00] = *cells else {
            return None;
        };
        if View::f64_le_at(payload, offset.checked_add(wide::STATE_SCALAR)?)
            != Some(wide::STATE_SCALAR_VALUE)
        {
            return None;
        }
        Some(Self(
            marker_native_code(payload, offset)?,
            marker_locus(payload, offset)?,
            View::u16_le_at(payload, offset.checked_add(wide::ROLE)?)?,
            View::u16_le_at(payload, offset.checked_add(wide::STATE)?)?,
            selector,
        ))
    }
}

/// Whether the 64-byte head is a selected construction line: value 2, profile
/// locus, role 2, state 0 and selector byte `0x0c`.
pub(super) fn construction_line_head(payload: &[u8], offset: usize) -> bool {
    CurveHead::at(payload, offset) == Some(CurveHead(2, Locus::Profile, 2, 0, 0x0c))
}

/// Whether the two endpoint words at `ends` precede the word `selector` and
/// the f64 -1.0.
pub(super) fn curve_body(payload: &[u8], offset: usize, ends: usize, selector: u32) -> bool {
    let Some(at) = offset.checked_add(ends) else {
        return false;
    };
    let Some(selector_offset) = arc::ENDPOINT_SELECTOR
        .checked_sub(arc::ENDPOINT_FIRST)
        .and_then(|delta| at.checked_add(delta))
    else {
        return false;
    };
    let Some(radius_offset) = arc::SIGNED_RADIUS_SELECTOR
        .checked_sub(arc::ENDPOINT_FIRST)
        .and_then(|delta| at.checked_add(delta))
    else {
        return false;
    };
    View::u32_le_at(payload, selector_offset) == Some(selector)
        && View::f64_le_at(payload, radius_offset) == Some(-1.0)
}

/// [`curve_body`] after the eight zero bytes of a wide record.
pub(super) fn wide_curve_body(payload: &[u8], offset: usize, selector: u32) -> bool {
    offset
        .checked_add(wide::ZERO_ENDPOINT_PREFIX)
        .zip(offset.checked_add(wide::ENDPOINT_FIRST))
        .and_then(|(start, end)| payload.get(start..end))
        == Some(&wide::ZERO_ENDPOINT_PREFIX_VALUE)
        && curve_body(payload, offset, wide::ENDPOINT_FIRST, selector)
}

/// A [`curve_body`] with selector 0 whose trailer opens with `trailer` and whose
/// record ends 28 bytes after its endpoint words.
pub(super) fn zero_selector_record(
    payload: &[u8],
    offset: usize,
    ends: usize,
    trailer: &[u8],
) -> bool {
    let Some(at) = offset.checked_add(ends).and_then(|v| v.checked_add(16)) else {
        return false;
    };
    let Some(at_end) = at.checked_add(trailer.len()) else {
        return false;
    };
    let Some(marker_offset) = ends.checked_add(28) else {
        return false;
    };
    curve_body(payload, offset, ends, 0)
        && payload.get(at..at_end) == Some(trailer)
        && sketch_marker_follows(payload, offset, marker_offset)
}

/// The sense word, the centre index and the terminator of the arc tail that
/// follows a [`curve_body`]. A value exists only where the tail holds its four
/// i32 -2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ArcTail(pub(super) i32, pub(super) u16, pub(super) u16);

impl ArcTail {
    pub(super) fn at(payload: &[u8], offset: usize, ends: usize) -> Option<Self> {
        let cell = |field: usize| {
            field
                .checked_sub(arc::ENDPOINT_FIRST)
                .and_then(|delta| offset.checked_add(ends)?.checked_add(delta))
        };
        if payload.get(cell(arc::REFERENCE_SENTINELS)?..cell(arc::TERMINATOR)?)
            != Some(&MINUS_TWO_QUAD)
        {
            return None;
        }
        Some(Self(
            View::i32_le_at(payload, cell(arc::ARC_SELECTOR)?)?,
            View::u16_le_at(payload, cell(arc::CENTER_INDEX)?)?,
            View::u16_le_at(payload, cell(arc::TERMINATOR)?)?,
        ))
    }
}

pub(super) fn is_identity(word: u32) -> bool {
    FeatureSourceId::try_from(word).is_ok()
}

/// The identity word at `at`; `0` and `0xffffffff` are none.
pub(super) fn identity(payload: &[u8], at: usize) -> Option<u32> {
    View::u32_le_at(payload, at).filter(|word| is_identity(*word))
}

/// Whether the record repeats its identity word at `at` in the next word.
pub(super) fn repeated_identity(payload: &[u8], at: usize) -> bool {
    identity(payload, at).is_some_and(|first| {
        at.checked_add(4).and_then(|next| identity(payload, next)) == Some(first)
    })
}

/// Whether the words at `first` and `second` are two different identities.
pub(super) fn distinct_identities(payload: &[u8], first: usize, second: usize) -> bool {
    let [first, second] = [first, second].map(|at| identity(payload, at));
    first.is_some() && second.is_some() && first != second
}

/// Whether the trailer at `at` is the word `0x00010000`, a zero word and an
/// identity, or a zero word and a [`repeated_identity`].
pub(super) fn counted_or_repeated_identity(payload: &[u8], at: usize) -> bool {
    let Some(end) = at.checked_add(4) else {
        return false;
    };
    match payload.get(at..end) {
        Some([0x00, 0x00, 0x01, 0x00]) => {
            View::u32_le_at(payload, end) == Some(0)
                && at
                    .checked_add(8)
                    .and_then(|id_at| identity(payload, id_at))
                    .is_some()
        }
        Some([0x00, 0x00, 0x00, 0x00]) => repeated_identity(payload, end),
        _ => false,
    }
}

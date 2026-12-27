// SPDX-License-Identifier: Apache-2.0
//! The cells that the sketch curve records share (`docs/formats/sldprt.md` §2).

use super::markers::{marker_native_code, sketch_marker_follows};
use super::MINUS_TWO_QUAD;
use crate::layout::current_extended_zero_tail_92_profile_curve as wide;
use crate::layout::extended_geometry_104_indexed_arc as arc;
use cadmpeg_core::decode::View;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Locus {
    Profile,
    Geometry,
}

/// The locus of a record with a 64-byte head.
pub(super) fn marker_locus(payload: &[u8], offset: usize) -> Option<Locus> {
    match payload.get(offset + wide::PROFILE_LOCUS..offset + wide::ROLE)? {
        [0x04, 0x00, 0x02, 0x00] => Some(Locus::Profile),
        [0x05, 0x00, 0x01, 0x00] => Some(Locus::Geometry),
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
        let cells = payload.get(offset + wide::SELECTOR..)?.first_chunk()?;
        let [0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, selector, 0x00] = *cells else {
            return None;
        };
        if View::f64_le_at(payload, offset + wide::STATE_SCALAR) != Some(wide::STATE_SCALAR_VALUE) {
            return None;
        }
        Some(Self(
            marker_native_code(payload, offset)?,
            marker_locus(payload, offset)?,
            View::u16_le_at(payload, offset + wide::ROLE)?,
            View::u16_le_at(payload, offset + wide::STATE)?,
            selector,
        ))
    }
}

/// Whether the two endpoint words at `ends` precede the word `selector` and
/// the f64 -1.0.
pub(super) fn curve_body(payload: &[u8], offset: usize, ends: usize, selector: u32) -> bool {
    let at = offset + ends;
    View::u32_le_at(payload, at + arc::ENDPOINT_SELECTOR - arc::ENDPOINT_FIRST) == Some(selector)
        && View::f64_le_at(
            payload,
            at + arc::SIGNED_RADIUS_SELECTOR - arc::ENDPOINT_FIRST,
        ) == Some(-1.0)
}

/// [`curve_body`] after the eight zero bytes of a wide record.
pub(super) fn wide_curve_body(payload: &[u8], offset: usize, selector: u32) -> bool {
    payload.get(offset + wide::ZERO_ENDPOINT_PREFIX..offset + wide::ENDPOINT_FIRST)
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
    let at = offset + ends + 16;
    curve_body(payload, offset, ends, 0)
        && payload.get(at..at + trailer.len()) == Some(trailer)
        && sketch_marker_follows(payload, offset, ends + 28)
}

/// The sense word, the centre index and the terminator of the arc tail that
/// follows a [`curve_body`]. A value exists only where the tail holds its four
/// i32 -2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ArcTail(pub(super) i32, pub(super) u16, pub(super) u16);

impl ArcTail {
    pub(super) fn at(payload: &[u8], offset: usize, ends: usize) -> Option<Self> {
        let cell = |field: usize| offset + ends + field - arc::ENDPOINT_FIRST;
        if payload.get(cell(arc::REFERENCE_SENTINELS)..cell(arc::TERMINATOR))
            != Some(&MINUS_TWO_QUAD)
        {
            return None;
        }
        Some(Self(
            View::i32_le_at(payload, cell(arc::ARC_SELECTOR))?,
            View::u16_le_at(payload, cell(arc::CENTER_INDEX))?,
            View::u16_le_at(payload, cell(arc::TERMINATOR))?,
        ))
    }
}

/// The identity word at `at`; `0` and `0xffffffff` are none.
pub(super) fn identity(payload: &[u8], at: usize) -> Option<u32> {
    View::u32_le_at(payload, at).filter(|identity| !matches!(*identity, 0 | u32::MAX))
}

/// Whether the record repeats its identity word at `at` in the next word.
pub(super) fn repeated_identity(payload: &[u8], at: usize) -> bool {
    identity(payload, at).is_some_and(|first| identity(payload, at + 4) == Some(first))
}

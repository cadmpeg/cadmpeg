// SPDX-License-Identifier: Apache-2.0
//! Generic CATIA record-walking and wire-shape record decoding.
//!
//! The family-independent scan layer: length-closed A/B record framing
//! (`consolidated_records` and its `a_family_frames`/`b_family_frames` views),
//! the `05 08 01` vertex-coordinate scanner (`scan_vertex_records`), and the
//! degree-5 UV jet decoder (`parse_consolidated_pcurve`). Nothing here depends
//! on a `families` module; the family decoders consume it downward.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use cadmpeg_core::bytes::take_at;
use cadmpeg_ir::native::bytes::NativeBytes;

use cadmpeg_core::decode::u64_from_index;

type NativePcurveLanes = (
    Vec<FiniteReal>,
    Vec<FiniteVector<2>>,
    Vec<FiniteVector<2>>,
    Vec<FiniteVector<2>>,
);

use std::borrow::{Borrow, Cow};
use std::ops::Range;

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::FiniteVector;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use serde::{Deserialize, Serialize};

use crate::layout::a_family_frame as a_frame;
use crate::layout::allocation_journal_preface_frame as journal_preface;
use crate::layout::b_family_frame as b_frame;

use super::bytes::{
    allocation_reference, compact_int, f64_le, u32_le_24, AllocationReferenceEncoding,
};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConsolidatedPcurveSite {
    pub(crate) knot: FiniteReal,
    pub(crate) point: FiniteVector<2>,
    pub(crate) first_derivatives: FiniteVector<2>,
    pub(crate) second_derivatives: FiniteVector<2>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OrderedPcurveSites(Vec<ConsolidatedPcurveSite>);

impl TryFrom<Vec<ConsolidatedPcurveSite>> for OrderedPcurveSites {
    type Error = &'static str;
    fn try_from(sites: Vec<ConsolidatedPcurveSite>) -> Result<Self, Self::Error> {
        if sites.len() < 2
            || sites
                .windows(2)
                .any(|pair| pair[0].knot.get() >= pair[1].knot.get())
        {
            return Err("pcurve sites require at least two strictly increasing knots");
        }
        Ok(Self(sites))
    }
}

impl std::ops::Deref for OrderedPcurveSites {
    type Target = [ConsolidatedPcurveSite];
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<'a> IntoIterator for &'a OrderedPcurveSites {
    type Item = &'a ConsolidatedPcurveSite;
    type IntoIter = std::slice::Iter<'a, ConsolidatedPcurveSite>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// Degree-5 UV jet stored in an A- or B-family class-`0x20` consolidated record.
#[derive(Debug, Clone)]
pub(crate) struct ConsolidatedPcurve {
    pub(crate) pos: usize,
    pub(crate) support_id: u32,
    pub(crate) extrapolation_sites: u32,
    pub(crate) sites: OrderedPcurveSites,
    pub(crate) range: IncreasingParameterInterval,
    pub(crate) tail: Vec<u8>,
}

/// Decode class-`0x20` UV jets from one framed record family.
pub(crate) fn family_pcurves_from_records(
    data: &[u8],
    records: &[ConsolidatedRecord],
    family: ConsolidatedFamily,
) -> Vec<ConsolidatedPcurve> {
    let mut pcurves = Vec::new();
    for frame in family_frames_from_records(records, family, 0x20) {
        if let Some(pcurve) =
            parse_consolidated_pcurve(data, frame.pos, frame.payload, frame.end, false)
        {
            pcurves.push(pcurve);
        }
    }
    pcurves
}

pub(crate) fn owned_pcurve_from_record(
    data: &[u8],
    record: &ConsolidatedRecord,
) -> Option<ConsolidatedPcurve> {
    let frame =
        family_frames_from_records(std::slice::from_ref(record), record.family(), 0x20).next()?;
    parse_consolidated_pcurve(data, frame.pos, frame.payload, frame.end, true)
}

/// Decode one class-`0x20` UV jet from a contiguous or spanning record.
pub(crate) fn family_pcurve_from_record_in_sources(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    record: &ConsolidatedRecord,
    family: ConsolidatedFamily,
) -> Option<ConsolidatedPcurve> {
    if record.family() != family || record.class() != 0x20 {
        return None;
    }
    let payload = record.payload_bytes(data, sources)?;
    parse_consolidated_pcurve(&payload, record.byte_offset(), 0, payload.len(), false)
}

impl ConsolidatedPcurve {
    pub(crate) const DEGREE: u32 = 5;

    pub(crate) fn native_lanes(&self) -> NativePcurveLanes {
        let mut knots = Vec::new();
        let mut points = Vec::new();
        let mut first = Vec::new();
        let mut second = Vec::new();

        for site in &self.sites {
            knots.push(site.knot);
            points.push(site.point);
            first.push(site.first_derivatives);
            second.push(site.second_derivatives);
        }
        (knots, points, first, second)
    }
}

fn parse_consolidated_pcurve(
    data: &[u8],
    pos: usize,
    payload: usize,
    end: usize,
    owned: bool,
) -> Option<ConsolidatedPcurve> {
    let (support_id, count, extrapolation_sites, lanes, range, tail_at) =
        pcurve_layout(data, payload, end, owned).or_else(|| {
            if owned {
                uncompressed_pcurve_layout(data, payload, end)
            } else {
                None
            }
        })?;

    let mut sites = Vec::new();

    for index in 0..count {
        let offset = index.checked_mul(8)?;
        let mut values = [None; 7];
        for (slot, lane) in values.iter_mut().zip(lanes) {
            *slot = f64_le(data, lane.checked_add(offset)?);
        }
        let [Some(knot), Some(u), Some(v), Some(du), Some(dv), Some(ddu), Some(ddv)] = values
        else {
            return None;
        };
        sites.push(ConsolidatedPcurveSite {
            knot,
            point: [u, v].into(),
            first_derivatives: [du, dv].into(),
            second_derivatives: [ddu, ddv].into(),
        });
    }

    let sites = OrderedPcurveSites::try_from(sites).ok()?;
    let knots = [sites.first()?.knot.get(), sites.last()?.knot.get()];
    if !crate::math::range_in_knots([range.lower(), range.upper()], knots) {
        return None;
    }
    Some(ConsolidatedPcurve {
        pos,
        support_id,
        extrapolation_sites,
        sites,
        range,
        tail: data[tail_at..end].to_vec(),
    })
}

fn pcurve_layout(
    data: &[u8],
    payload: usize,
    end: usize,
    owned: bool,
) -> Option<(
    u32,
    usize,
    u32,
    [usize; 7],
    IncreasingParameterInterval,
    usize,
)> {
    use crate::layout::owned_pcurve_wide_channel_header as wide_channel;

    let mut at = payload;
    let support_id = compact_int(data, &mut at)?;
    let degree = compact_int(data, &mut at)?;
    let count = usize::try_from(compact_int(data, &mut at)?).ok()?;
    if degree != 5 || count < 2 {
        return None;
    }
    let mut wide_extrapolation = None;
    let mut paired_header = false;
    let extrapolation_sites = match *data.get(at)? {
        0x0c => {
            at = at.checked_add(1)?;
            0
        }
        0x08 => {
            let encoded = *data.get(at.checked_add(1)?)?;
            match encoded {
                0x06 if owned => {
                    let count = data
                        .get(at.checked_add(2)?)
                        .copied()
                        .filter(|&count| count >= 0x40)?;
                    wide_extrapolation = Some(count);
                    at = at.checked_add(3)?;
                    u32::from(count)
                }
                code if matches!(code % 4, 1 | 3) => {
                    at = at.checked_add(2)?;
                    u32::from(code.checked_sub(1)? / 4)
                }
                _ => return None,
            }
        }
        _ => return None,
    };
    let knot_bytes = count.checked_mul(8)?;
    if at.checked_add(knot_bytes.checked_add(20)?)? > end {
        return None;
    }
    let knot_at = at;
    at = at.checked_add(knot_bytes)?;
    if owned && wide_extrapolation.is_none() && data.get(at) == Some(&wide_channel::MARKER_VALUE) {
        let repeated = usize::from(View::u16_le_at(
            data.get(at..end)?,
            wide_channel::SITE_COUNT,
        )?);
        if repeated != count {
            if !(256..512).contains(&count)
                || repeated % 256 != count % 256
                || repeated / 256
                    != usize::try_from(extrapolation_sites)
                        .ok()?
                        .checked_mul(4)?
                        .checked_add(1)?
            {
                return None;
            }
            paired_header = true;
        }
        at = at.checked_add(wide_channel::LEN)?;
    } else {
        if usize::try_from(compact_int(data, &mut at)?).ok()? != count {
            return None;
        }
        at = if let Some(count) = wide_extrapolation {
            if data.get(at..at.checked_add(2)?)? != [0x06, count] {
                return None;
            }
            at.checked_add(2)?
        } else {
            at.checked_add(1)?
        };
    }
    if at > end {
        return None;
    }
    let remaining_array_bytes = count.checked_mul(8)?.checked_mul(6)?;
    if at.checked_add(remaining_array_bytes.checked_add(18)?)? > end {
        return None;
    }
    let u_at = at;
    at = at.checked_add(knot_bytes)?;
    let v_at = at;
    at = at.checked_add(knot_bytes)?;
    let du_at = at;
    at = at.checked_add(knot_bytes)?;
    let dv_at = at;
    at = at.checked_add(knot_bytes)?;
    if data.get(at) != Some(&0x05) {
        return None;
    }
    at = at.checked_add(1)?;
    let ddu_at = at;
    at = at.checked_add(knot_bytes)?;
    let ddv_at = at;
    at = at.checked_add(knot_bytes)?;
    let range = IncreasingParameterInterval::new([
        f64_le(data, at)?.get(),
        f64_le(data, at.checked_add(8)?)?.get(),
    ])?;
    at = at.checked_add(16)?;
    let lanes = [knot_at, u_at, v_at, du_at, dv_at, ddu_at, ddv_at];
    if paired_header {
        let [7, 1, 4, trailing, 0] = data.get(at..end)? else {
            return None;
        };
        let first = usize::try_from(extrapolation_sites).ok()?;
        let last = count.checked_sub(usize::from(*trailing))?.checked_sub(1)?;
        let knot = |i: usize| {
            f64_le(data, knot_at.checked_add(i.checked_mul(8)?)?)
                .map(cadmpeg_ir::scalar::FiniteReal::get)
        };
        if first >= last || knot(first)? != range.lower() || knot(last)? != range.upper() {
            return None;
        }
        return Some((support_id, count, extrapolation_sites, lanes, range, at));
    }
    match data.get(at..end)? {
        [0x07] | [0x07, 0x00] => {}
        [0x07, 0x01, terminal, 0x00] if owned && terminal % 2 == 1 => {}
        _ => return None,
    }
    Some((support_id, count, extrapolation_sites, lanes, range, at))
}

fn uncompressed_pcurve_layout(
    data: &[u8],
    payload: usize,
    end: usize,
) -> Option<(
    u32,
    usize,
    u32,
    [usize; 7],
    IncreasingParameterInterval,
    usize,
)> {
    let mut at = payload;
    let support_id = compact_int(data, &mut at)?;
    let degree = View::u32_le_at(data, at)?;
    let count = usize::try_from(View::u32_le_at(data, at.checked_add(4)?)?).ok()?;
    at = at.checked_add(8)?;
    if degree != 5 || count < 2 {
        return None;
    }
    let extrapolation_sites = match *data.get(at)? {
        0x04 => {
            at = at.checked_add(1)?;
            0
        }
        0x00 => {
            let extrap = View::u32_le_at(data, at.checked_add(1)?)?;
            at = at.checked_add(5)?;
            extrap
        }
        _ => return None,
    };
    let knot_bytes = count.checked_mul(8)?;
    let knot_at = at;
    at = at.checked_add(knot_bytes)?;
    if data.get(at) != Some(&0x01)
        || usize::from(View::u16_le_at(data, at.checked_add(1)?)?) != count
        || u32::from(View::u16_le_at(data, at.checked_add(3)?)?) != extrapolation_sites
    {
        return None;
    }
    at = at.checked_add(5)?;
    let u_at = at;
    let v_at = u_at.checked_add(knot_bytes)?;
    let du_at = v_at.checked_add(knot_bytes)?;
    let dv_at = du_at.checked_add(knot_bytes)?;
    at = dv_at.checked_add(knot_bytes)?;
    if take_at(data, &mut at, 2)? != [0x01, 0x00] {
        return None;
    }
    let ddu_at = at;
    let ddv_at = ddu_at.checked_add(knot_bytes)?;
    at = ddv_at.checked_add(knot_bytes)?;
    let range = IncreasingParameterInterval::new([
        f64_le(data, at)?.get(),
        f64_le(data, at.checked_add(8)?)?.get(),
    ])?;
    at = at.checked_add(16)?;
    if data.get(at..end)? != [0xfe, 0xff] {
        return None;
    }
    let lanes = [knot_at, u_at, v_at, du_at, dv_at, ddu_at, ddv_at];
    Some((support_id, count, extrapolation_sites, lanes, range, at))
}

/// Header-token width of a length-closed A/B-family frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::WireCode)]
#[serde(try_from = "u8", into = "u8")]
#[wire(repr = u8, start = 1, error_fmt = "width {value} is not 1..=4")]
pub(crate) enum ConsolidatedFrameWidth {
    /// One-byte header token.
    One,
    /// Two-byte header token.
    Two,
    /// Three-byte header token.
    Three,
    /// Four-byte header token in an allocation run.
    Four,
}

/// Length of the header suffix that flag bit `0x08` states.
const FRAME_SUFFIX_LEN: usize = 2;

/// Independent framing flag of a length-closed A/B-family frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub(crate) enum ConsolidatedFrameFlag {
    /// Flag `0x03`.
    Flag03,
    /// Flag `0x13`.
    Flag13,
    /// Flag `0x83`.
    Flag83,
    /// Flag `0x93`: datum bit `0x80` combined with `0x13`.
    Flag93,
    /// Flag `0x0b`: `0x03` with a header suffix.
    Flag0B,
    /// Flag `0x1b`: `0x13` with a header suffix.
    Flag1B,
    /// Flag `0x8b`: `0x83` with a header suffix.
    Flag8B,
}

impl From<ConsolidatedFrameFlag> for u8 {
    fn from(value: ConsolidatedFrameFlag) -> Self {
        match value {
            ConsolidatedFrameFlag::Flag03 => 0x03,
            ConsolidatedFrameFlag::Flag13 => 0x13,
            ConsolidatedFrameFlag::Flag83 => 0x83,
            ConsolidatedFrameFlag::Flag93 => 0x93,
            ConsolidatedFrameFlag::Flag0B => 0x0b,
            ConsolidatedFrameFlag::Flag1B => 0x1b,
            ConsolidatedFrameFlag::Flag8B => 0x8b,
        }
    }
}

impl ConsolidatedFrameFlag {
    fn from_byte(value: u8) -> Option<Self> {
        match value {
            0x03 => Some(Self::Flag03),
            0x13 => Some(Self::Flag13),
            0x83 => Some(Self::Flag83),
            0x93 => Some(Self::Flag93),
            0x0b => Some(Self::Flag0B),
            0x1b => Some(Self::Flag1B),
            0x8b => Some(Self::Flag8B),
            _ => None,
        }
    }

    pub(crate) fn base(self) -> Self {
        match self {
            Self::Flag03 | Self::Flag0B => Self::Flag03,
            Self::Flag13 | Self::Flag1B => Self::Flag13,
            Self::Flag83 | Self::Flag8B => Self::Flag83,
            Self::Flag93 => Self::Flag93,
        }
    }

    pub(crate) fn suffix_len(self) -> usize {
        match self {
            Self::Flag03 | Self::Flag13 | Self::Flag83 | Self::Flag93 => 0,
            Self::Flag0B | Self::Flag1B | Self::Flag8B => FRAME_SUFFIX_LEN,
        }
    }
}

impl TryFrom<u8> for ConsolidatedFrameFlag {
    type Error = String;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        Self::from_byte(value).ok_or_else(|| {
            format!("flag {value:#x} is not 0x03, 0x13, 0x83, 0x93, 0x0b, 0x1b, or 0x8b")
        })
    }
}

/// A token that fits its declared one- to four-byte width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "WidthCodedTokenWire", into = "WidthCodedTokenWire")]
pub(crate) struct WidthCodedToken {
    width: ConsolidatedFrameWidth,
    value: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WidthCodedTokenWire {
    width: ConsolidatedFrameWidth,
    header_token: u32,
}

impl TryFrom<WidthCodedTokenWire> for WidthCodedToken {
    type Error = &'static str;
    fn try_from(wire: WidthCodedTokenWire) -> Result<Self, Self::Error> {
        Self::new(wire.width, wire.header_token)
    }
}

impl From<WidthCodedToken> for WidthCodedTokenWire {
    fn from(value: WidthCodedToken) -> Self {
        Self {
            width: value.width,
            header_token: value.value,
        }
    }
}

impl WidthCodedToken {
    pub(crate) fn new(width: ConsolidatedFrameWidth, value: u32) -> Result<Self, &'static str> {
        let maximum = match width {
            ConsolidatedFrameWidth::One => 0xff,
            ConsolidatedFrameWidth::Two => 0xffff,
            ConsolidatedFrameWidth::Three => 0xff_ffff,
            ConsolidatedFrameWidth::Four => u32::MAX,
        };
        if value > maximum {
            return Err("header token does not fit its declared width");
        }
        Ok(Self { width, value })
    }
    pub(crate) fn compact_operand(self) -> Option<crate::wire::compact_unsigned::CompactUnsigned> {
        let bytes = self.value.to_le_bytes();
        let bytes = bytes.get(..usize::from(u8::from(self.width)))?;
        let mut at = 0;
        let operand = crate::wire::compact_unsigned::CompactUnsigned::read(bytes, &mut at)?;
        (at == bytes.len()).then_some(operand)
    }
    pub(crate) fn allocation_delta(self) -> Option<i64> {
        let raw = self.value.to_le_bytes();
        let bytes = raw.get(..usize::from(u8::from(self.width)))?;
        if bytes.len() == 4 && bytes[0] == 0x0e {
            return i64::from(u32_le_24(bytes, 1)?)
                .checked_add(1)?
                .checked_neg();
        }
        let mut at = 0_usize;
        let reference = allocation_reference(bytes, &mut at)?;
        if at != bytes.len() {
            return None;
        }
        match reference.encoding {
            AllocationReferenceEncoding::BackwardDistance
            | AllocationReferenceEncoding::WidthCoded => Some(i64::from(reference.value)),
            AllocationReferenceEncoding::OwnedChild
            | AllocationReferenceEncoding::TaggedU8
            | AllocationReferenceEncoding::TaggedU16
            | AllocationReferenceEncoding::TaggedU24 => {
                i64::from(reference.value).checked_add(1)?.checked_neg()
            }
            AllocationReferenceEncoding::Selector2 => None,
        }
    }
    pub(crate) fn width(self) -> ConsolidatedFrameWidth {
        self.width
    }
    pub(crate) fn value(self) -> u32 {
        self.value
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConsolidatedRawFrame<Offset = usize> {
    pub(crate) pos: Offset,
    token: WidthCodedToken,
    pub(crate) flag: ConsolidatedFrameFlag,
    pub(crate) payload: cadmpeg_ir::native::bytes::NativeBytes<Vec<u8>>,
}

#[derive(Deserialize)]
struct RawFrameWire<Offset> {
    byte_offset: Offset,
    width: ConsolidatedFrameWidth,
    flag: ConsolidatedFrameFlag,
    header_token: u32,
    payload: NativeBytes<Vec<u8>>,
}

fn token_len_of(width: ConsolidatedFrameWidth, flag: ConsolidatedFrameFlag) -> usize {
    const W1_S: usize = 1 + FRAME_SUFFIX_LEN;
    const W2_S: usize = 2 + FRAME_SUFFIX_LEN;
    const W3_S: usize = 3 + FRAME_SUFFIX_LEN;
    const W4_S: usize = 4 + FRAME_SUFFIX_LEN;
    let base = u8::from(width);
    match flag {
        ConsolidatedFrameFlag::Flag03
        | ConsolidatedFrameFlag::Flag13
        | ConsolidatedFrameFlag::Flag83
        | ConsolidatedFrameFlag::Flag93 => usize::from(base),
        ConsolidatedFrameFlag::Flag0B
        | ConsolidatedFrameFlag::Flag1B
        | ConsolidatedFrameFlag::Flag8B => match base {
            1 => W1_S,
            2 => W2_S,
            3 => W3_S,
            4 => W4_S,
            _ => usize::from(base),
        },
    }
}

impl<Offset> ConsolidatedRawFrame<Offset> {
    pub(crate) fn new(
        pos: Offset,
        width: ConsolidatedFrameWidth,
        flag: ConsolidatedFrameFlag,
        header_token: u32,
        payload: Vec<u8>,
    ) -> Result<Self, &'static str> {
        Ok(Self {
            pos,
            token: WidthCodedToken::new(width, header_token)?,
            flag,
            payload: (payload).into(),
        })
    }
    pub(crate) fn width(&self) -> ConsolidatedFrameWidth {
        self.token.width()
    }
    pub(crate) fn header_token(&self) -> u32 {
        self.token.value()
    }
    pub(crate) fn token_len(&self) -> usize {
        token_len_of(self.token.width(), self.flag)
    }
    pub(crate) fn byte_len(&self) -> Option<u64> {
        4u64.checked_add(u64_from_index(self.token_len()))?
            .checked_add(u64_from_index(self.payload.len()))
    }
}

impl<Offset: Serialize> Serialize for ConsolidatedRawFrame<Offset> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut wire = serializer.serialize_struct("ConsolidatedRawFrame", 5)?;
        wire.serialize_field("byte_offset", &self.pos)?;
        wire.serialize_field("width", &self.width())?;
        wire.serialize_field("flag", &self.flag)?;
        wire.serialize_field("header_token", &self.header_token())?;
        wire.serialize_field("payload", &self.payload)?;
        wire.end()
    }
}

impl<'de, Offset: Deserialize<'de>> Deserialize<'de> for ConsolidatedRawFrame<Offset> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        cadmpeg_core::absent_key::deserialize_admitted(
            deserializer,
            |wire: RawFrameWire<Offset>| {
                Self::new(
                    wire.byte_offset,
                    wire.width,
                    wire.flag,
                    wire.header_token,
                    wire.payload.into_inner(),
                )
            },
        )
    }
}

impl ConsolidatedRawFrame {
    pub(crate) fn from_record(
        record: &ConsolidatedRecord,
        payload: Vec<u8>,
    ) -> Result<Self, CodecError> {
        Self::new(
            record.byte_offset(),
            record.width(),
            record.flag,
            record.header_token(),
            payload,
        )
        .map_err(CodecError::malformed)
    }
}

impl From<ConsolidatedRawFrame> for ConsolidatedRawFrame<u64> {
    fn from(frame: ConsolidatedRawFrame) -> Self {
        Self {
            pos: u64_from_index(frame.pos),
            token: frame.token,
            flag: frame.flag,
            payload: (frame.payload),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ConsolidatedFrame {
    pub(crate) pos: usize,
    pub(crate) payload: usize,
    pub(crate) end: usize,
    pub(crate) header_token: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConsolidatedFamily {
    A,
    B,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConsolidatedRecord {
    source_index: usize,
    source_range: Range<usize>,
    placement: ConsolidatedPlacement,
    family: ConsolidatedFamily,
    token: WidthCodedToken,
    flag: ConsolidatedFrameFlag,
    class: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ConsolidatedPlacement {
    Contiguous {
        range: Range<usize>,
        payload: Range<usize>,
    },
    Spanning {
        byte_offset: usize,
    },
}

impl ConsolidatedRecord {
    pub(crate) fn width(&self) -> ConsolidatedFrameWidth {
        self.token.width()
    }
    pub(crate) fn header_token(&self) -> u32 {
        self.token.value()
    }
    pub(crate) fn token(&self) -> WidthCodedToken {
        self.token
    }
    pub(crate) fn token_len(&self) -> usize {
        token_len_of(self.token.width(), self.flag)
    }
    pub(crate) fn source_index(&self) -> usize {
        self.source_index
    }
    pub(crate) fn is_body_group(&self) -> bool {
        matches!(self.family, ConsolidatedFamily::A | ConsolidatedFamily::B)
            && self.class == 0x5b
            && self.flag == ConsolidatedFrameFlag::Flag13
    }
    pub(crate) fn payload_bytes<'a>(
        &self,
        data: &'a [u8],
        sources: &[Vec<SourceExtent>],
    ) -> Option<std::borrow::Cow<'a, [u8]>> {
        self.payload_prefix(data, sources, usize::MAX)
    }

    pub(crate) fn payload_bytes_charged<'a>(
        &self,
        ctx: &DecodeContext<'_>,
        data: &'a [u8],
        sources: &[Vec<SourceExtent>],
        operation: &'static str,
    ) -> Result<Option<std::borrow::Cow<'a, [u8]>>, CodecError> {
        self.payload_prefix_inner(Some((ctx, operation)), data, sources, usize::MAX)
    }

    pub(crate) fn payload_prefix<'a>(
        &self,
        data: &'a [u8],
        sources: &[Vec<SourceExtent>],
        max_len: usize,
    ) -> Option<std::borrow::Cow<'a, [u8]>> {
        self.payload_prefix_inner(None, data, sources, max_len)
            .ok()
            .flatten()
    }

    fn payload_prefix_inner<'a>(
        &self,
        charge: Option<(&DecodeContext<'_>, &'static str)>,
        data: &'a [u8],
        sources: &[Vec<SourceExtent>],
        max_len: usize,
    ) -> Result<Option<std::borrow::Cow<'a, [u8]>>, CodecError> {
        match &self.placement {
            ConsolidatedPlacement::Contiguous { payload, .. } => {
                let Some(slice) = data.get(payload.clone()) else {
                    return Ok(None);
                };
                Ok(slice
                    .get(..slice.len().min(max_len))
                    .map(std::borrow::Cow::Borrowed))
            }
            ConsolidatedPlacement::Spanning { .. } => {
                let header_len = match self.family {
                    ConsolidatedFamily::A => a_frame::LEN,
                    ConsolidatedFamily::B => b_frame::LEN,
                };
                let Some(prefix) = header_len.checked_add(self.token_len()) else {
                    return Ok(None);
                };
                let Some(payload_start) = self.source_range.start.checked_add(prefix) else {
                    return Ok(None);
                };
                let full_end = self.source_range.end;
                if payload_start > full_end {
                    return Ok(None);
                }
                let payload_end = payload_start
                    .checked_add(max_len)
                    .map_or(full_end, |end| full_end.min(end));
                let Some(extents) = sources.get(self.source_index) else {
                    return Ok(None);
                };
                stream_bytes_inner(
                    charge,
                    data,
                    extents.iter().map(SourceExtent::range),
                    payload_start..payload_end,
                )
            }
        }
    }
    pub(crate) fn source_range(&self) -> &Range<usize> {
        &self.source_range
    }
    pub(crate) fn family(&self) -> ConsolidatedFamily {
        self.family
    }
    pub(crate) fn flag(&self) -> ConsolidatedFrameFlag {
        self.flag.base()
    }
    pub(crate) fn frame_flag(&self) -> ConsolidatedFrameFlag {
        self.flag
    }
    pub(crate) fn class(&self) -> u8 {
        self.class
    }

    pub(crate) fn byte_offset(&self) -> usize {
        match &self.placement {
            ConsolidatedPlacement::Contiguous { range, .. } => range.start,
            ConsolidatedPlacement::Spanning { byte_offset } => *byte_offset,
        }
    }

    fn contiguous(&self) -> Option<(&Range<usize>, &Range<usize>)> {
        match &self.placement {
            ConsolidatedPlacement::Contiguous { range, payload } => Some((range, payload)),
            ConsolidatedPlacement::Spanning { .. } => None,
        }
    }

    pub(crate) fn range(&self) -> Option<Range<usize>> {
        self.contiguous().map(|(range, _)| range.clone())
    }

    pub(crate) fn payload(&self) -> Option<Range<usize>> {
        self.contiguous().map(|(_, payload)| payload.clone())
    }
}

pub(crate) fn records_are_contiguous(records: &[ConsolidatedRecord]) -> bool {
    records.windows(2).all(|pair| {
        pair[0].source_index == pair[1].source_index
            && pair[0].source_range.end == pair[1].source_range.start
    })
}

#[must_use]
#[cfg(test)]
pub(crate) fn consolidated_records(data: &[u8]) -> Vec<ConsolidatedRecord> {
    consolidated_records_in_image(data).expect("read the consolidated records from the sources")
}

pub(crate) fn consolidated_records_in_image(
    data: &[u8],
) -> Result<Vec<ConsolidatedRecord>, CodecError> {
    consolidated_records_in_sources(
        data,
        std::iter::once(std::iter::once(SourceExtent::whole(data))),
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct SourceExtent(Range<usize>);

impl SourceExtent {
    #[must_use]
    pub(crate) fn whole(data: &[u8]) -> Self {
        Self(0..data.len())
    }

    #[must_use]
    pub(crate) fn within(data: &[u8], start: usize, end: usize) -> Option<Self> {
        (start <= end && end <= data.len()).then_some(Self(start..end))
    }

    #[must_use]
    pub(crate) fn range(&self) -> Range<usize> {
        self.0.clone()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct LogicalExtents {
    pub(crate) ranges: Vec<Range<usize>>,
    starts: Vec<usize>,
    length: usize,
}

impl LogicalExtents {
    pub(crate) fn of_source(source: &[SourceExtent]) -> Result<Self, CodecError> {
        Self::from_ranges(source.iter().map(SourceExtent::range).collect())
            .ok_or_else(|| CodecError::malformed("CATIA logical source length overflow"))
    }

    pub(crate) fn from_ranges(ranges: Vec<Range<usize>>) -> Option<Self> {
        let mut starts = Vec::new();
        starts.try_reserve_exact(ranges.len()).ok()?;
        let mut length = 0usize;
        for range in &ranges {
            starts.push(length);
            length = length.checked_add(range.len())?;
        }
        Some(Self {
            ranges,
            starts,
            length,
        })
    }

    pub(crate) fn len(&self) -> usize {
        self.length
    }

    pub(crate) fn contiguous_range(&self) -> Option<Range<usize>> {
        let first = self.ranges.first()?;
        let mut end = first.end;
        for range in &self.ranges[1..] {
            if range.start != end {
                return None;
            }
            end = range.end;
        }
        Some(first.start..end)
    }

    pub(crate) fn extent_at(&self, position: usize) -> usize {
        self.starts
            .get(1..)
            .map_or(0, |later| later.partition_point(|&start| start <= position))
    }

    pub(crate) fn physical(&self, logical: usize) -> Option<usize> {
        let index = self.extent_at(logical);
        let range = self.ranges.get(index)?;
        let offset = range
            .start
            .checked_add(logical.checked_sub(*self.starts.get(index)?)?)?;
        (offset < range.end).then_some(offset)
    }

    pub(crate) fn logical(&self, physical: usize) -> Option<usize> {
        let (index, range) = self
            .ranges
            .iter()
            .enumerate()
            .find(|(_, range)| range.contains(&physical))?;
        self.starts
            .get(index)?
            .checked_add(physical.checked_sub(range.start)?)
    }

    pub(crate) fn read_all<'a>(&self, data: &'a [u8]) -> Option<Cow<'a, [u8]>> {
        if let Some(slice) = self.borrowed(data) {
            return Some(Cow::Borrowed(slice));
        }
        let mut bytes = Vec::new();
        self.append_to(&mut bytes, data)?;
        Some(Cow::Owned(bytes))
    }

    pub(crate) fn append_to(&self, bytes: &mut Vec<u8>, data: &[u8]) -> Option<()> {
        append_ranges(bytes, data, self.ranges.iter().cloned())
    }

    /// The bytes of the stream, borrowed where they are one range of `data`.
    pub(crate) fn read<'a>(
        &self,
        ctx: &DecodeContext<'_>,
        data: &'a [u8],
        operation: &'static str,
    ) -> Result<Cow<'a, [u8]>, CodecError> {
        if let Some(slice) = self.borrowed(data) {
            return Ok(Cow::Borrowed(slice));
        }
        let mut bytes = ctx.alloc_filled(self.length, 0, operation)?;
        bytes.clear();
        self.append_to(&mut bytes, data)
            .ok_or_else(|| CodecError::malformed("CATIA stream extent is outside the image"))?;
        Ok(Cow::Owned(bytes))
    }

    /// [`Self::read`] of bytes that the session keeps: it charges a copy
    /// before it makes one.
    pub(crate) fn read_retained<'a>(
        &self,
        ctx: &DecodeContext<'_>,
        data: &'a [u8],
        operation: &'static str,
    ) -> Result<Cow<'a, [u8]>, CodecError> {
        if self.borrowed(data).is_none() {
            ctx.retain_bytes(u64_from_index(self.length), operation)?;
        }
        self.read(ctx, data, operation)
    }

    /// The stream as one range of `data`, where it is one.
    pub(crate) fn borrowed<'a>(&self, data: &'a [u8]) -> Option<&'a [u8]> {
        if self.ranges.is_empty() {
            Some(&[])
        } else {
            data.get(self.contiguous_range()?)
        }
    }
}

pub(crate) fn image_ranges(
    extents: impl IntoIterator<Item = Range<usize>>,
    range: Range<usize>,
) -> impl Iterator<Item = Range<usize>> {
    let mut next = 0_usize;
    extents
        .into_iter()
        .map_while(move |extent| {
            let before = next;
            next = before.checked_add(extent.len())?;
            if before >= range.end {
                return None;
            }
            let held = range.start.max(before)..range.end.min(next);
            if held.is_empty() {
                Some(held)
            } else {
                let start = extent.start.checked_add(held.start.checked_sub(before)?)?;
                let end = extent.start.checked_add(held.end.checked_sub(before)?)?;
                Some(start..end)
            }
        })
        .filter(|piece| !piece.is_empty())
}

fn append_ranges(
    bytes: &mut Vec<u8>,
    data: &[u8],
    ranges: impl IntoIterator<Item = Range<usize>>,
) -> Option<()> {
    for range in ranges {
        bytes.extend_from_slice(data.get(range)?);
    }
    Some(())
}

/// The bytes of `range` of the stream that `extents` hold, borrowed where one
/// extent holds them.
pub(crate) fn stream_bytes(
    data: &[u8],
    extents: impl IntoIterator<Item = Range<usize>>,
    range: Range<usize>,
) -> Option<Cow<'_, [u8]>> {
    stream_bytes_inner(None, data, extents, range)
        .ok()
        .flatten()
}

fn stream_bytes_inner<'a>(
    charge: Option<(&DecodeContext<'_>, &'static str)>,
    data: &'a [u8],
    extents: impl IntoIterator<Item = Range<usize>>,
    range: Range<usize>,
) -> Result<Option<Cow<'a, [u8]>>, CodecError> {
    let Some(length) = range.end.checked_sub(range.start) else {
        return Ok(None);
    };
    let mut pieces = image_ranges(extents, range);
    let Some(first) = data.get(pieces.next().unwrap_or_default()) else {
        return Ok(None);
    };
    if first.len() == length {
        return Ok(Some(Cow::Borrowed(first)));
    }
    if length > data.len() {
        return Ok(None);
    }
    if let Some((ctx, operation)) = charge {
        ctx.retain_bytes(u64_from_index(length), operation)?;
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|_| CodecError::malformed("CATIA logical range allocation failed"))?;
    bytes.extend_from_slice(first);
    if append_ranges(&mut bytes, data, pieces).is_none() || bytes.len() != length {
        return Ok(None);
    }
    Ok(Some(Cow::Owned(bytes)))
}

#[must_use]
#[cfg(test)]
pub(crate) fn consolidated_records_in_ranges(
    data: &[u8],
    ranges: impl IntoIterator<Item = Range<usize>>,
) -> Vec<ConsolidatedRecord> {
    consolidated_records_in_sources(
        data,
        ranges
            .into_iter()
            .filter_map(|range| SourceExtent::within(data, range.start, range.end))
            .map(std::iter::once),
    )
    .expect("read the consolidated records from the sources")
}

#[cfg(test)]
pub(crate) fn consolidated_records_in_range_sources<S, R>(
    data: &[u8],
    sources: S,
) -> Vec<ConsolidatedRecord>
where
    S: IntoIterator<Item = R>,
    R: IntoIterator<Item = Range<usize>>,
{
    consolidated_records_in_sources(
        data,
        sources.into_iter().map(|ranges| {
            ranges
                .into_iter()
                .filter_map(|range| SourceExtent::within(data, range.start, range.end))
                .collect::<Vec<_>>()
        }),
    )
    .expect("read the consolidated records from the sources")
}

pub(crate) fn consolidated_records_in_sources<S, R>(
    data: &[u8],
    sources: S,
) -> Result<Vec<ConsolidatedRecord>, CodecError>
where
    S: IntoIterator<Item = R>,
    R: IntoIterator,
    R::Item: Borrow<SourceExtent>,
{
    let mut records = Vec::new();
    for (source_index, extents) in sources.into_iter().enumerate() {
        let mut source_ranges = Vec::new();
        for extent in extents {
            let range = extent.borrow().range();
            if range.end > data.len() || range.start > range.end {
                return Err(CodecError::malformed(
                    "record source extent is outside the supplied image",
                ));
            }
            if range.start < range.end {
                source_ranges.push(range);
            }
        }
        let Some(source) = LogicalSource::new(data, source_ranges) else {
            return Ok(records);
        };
        match stated_journal(&source, &journal_budget(&source), steps_address) {
            Some(journal) => records.extend(
                journal
                    .frames
                    .into_iter()
                    .filter(|record| {
                        record.flag() != ConsolidatedFrameFlag::Flag13
                            || record.width() != ConsolidatedFrameWidth::Four
                    })
                    .map(|record| ConsolidatedRecord {
                        source_index,
                        ..record
                    }),
            ),
            None => scan_source_records(&source, source_index, &mut records),
        }
    }
    Ok(records)
}

pub(crate) fn stated_journal_start(data: &[u8], extents: &[SourceExtent]) -> Option<usize> {
    let ranges = extents
        .iter()
        .map(SourceExtent::range)
        .filter(|range| !range.is_empty() && range.end <= data.len())
        .collect();
    let source = LogicalSource::new(data, ranges)?;
    let journal = stated_journal(&source, &journal_budget(&source), steps_address)?;
    Some(journal.start)
}

pub(crate) fn stated_journal_records(stream: &[u8]) -> Option<Vec<ConsolidatedRecord>> {
    let source = LogicalSource::new(stream, std::iter::once(0..stream.len()).collect())?;
    [steps_address, holds_identity]
        .into_iter()
        .find_map(|admits| stated_journal(&source, &journal_budget(&source), admits))
        .map(|journal| journal.frames)
}

fn steps_address(token: WidthCodedToken) -> bool {
    token.allocation_delta().is_some()
}

fn holds_identity(token: WidthCodedToken) -> bool {
    token.width() == ConsolidatedFrameWidth::Four
}

fn journal_budget(source: &LogicalSource<'_>) -> WorkBudget {
    WorkBudget::new(source.extents.len())
}

fn scan_source_records(
    source: &LogicalSource<'_>,
    source_index: usize,
    records: &mut Vec<ConsolidatedRecord>,
) {
    let mut run_end = None;
    let mut extent = 0_usize;
    let mut position = 0_usize;
    while position < source.extents.len() {
        while source
            .extents
            .starts
            .get(extent)
            .zip(source.extents.ranges.get(extent))
            .and_then(|(start, range)| start.checked_add(range.len()))
            .is_some_and(|end| end <= position)
        {
            let Some(next_extent) = extent.checked_add(1_usize) else {
                return;
            };
            extent = next_extent;
        }
        let (Some(range), Some(&start)) = (
            source.extents.ranges.get(extent),
            source.extents.starts.get(extent),
        ) else {
            return;
        };
        let Some(physical) = position
            .checked_sub(start)
            .and_then(|offset| range.start.checked_add(offset))
        else {
            return;
        };
        let Some(&lead) = source.data.get(physical) else {
            return;
        };
        let continuing_run = run_end == Some(position);
        let Some(next_position) = position.checked_add(1_usize) else {
            return;
        };
        if !consolidated_frame_lead(lead, continuing_run) {
            position = next_position;
            continue;
        }
        let Some(record) = source
            .frame(position, extent, false)
            .or_else(|| {
                continuing_run
                    .then(|| source.frame(position, extent, true))?
                    .filter(run_frame_admitted)
            })
            .filter(|record| continuing_run || record.range().is_some())
        else {
            position = next_position;
            continue;
        };
        position = record.source_range.end;
        run_end = Some(position);
        records.push(ConsolidatedRecord {
            source_index,
            ..record
        });
    }
}

fn run_frame_admitted(record: &ConsolidatedRecord) -> bool {
    match record.width() {
        ConsolidatedFrameWidth::Four => {
            record.flag() == ConsolidatedFrameFlag::Flag03
                && record
                    .token()
                    .compact_operand()
                    .is_some_and(|operand| operand.value() > 0)
        }
        ConsolidatedFrameWidth::One
        | ConsolidatedFrameWidth::Two
        | ConsolidatedFrameWidth::Three => record.token().allocation_delta().is_some(),
    }
}

struct LogicalSource<'a> {
    data: &'a [u8],
    extents: LogicalExtents,
}

impl<'a> LogicalSource<'a> {
    fn new(data: &'a [u8], ranges: Vec<Range<usize>>) -> Option<Self> {
        Some(Self {
            data,
            extents: LogicalExtents::from_ranges(ranges)?,
        })
    }

    fn window(&self, position: usize, extent: usize, length: usize) -> Option<Cow<'a, [u8]>> {
        let extent_start = *self.extents.starts.get(extent)?;
        let start = position.checked_sub(extent_start)?;
        let end = start
            .checked_add(length)?
            .min(self.extents.len().checked_sub(extent_start)?);
        let extents = self.extents.ranges.get(extent..)?.iter().cloned();
        stream_bytes(self.data, extents, start..end)
    }

    fn frame(
        &self,
        position: usize,
        extent: usize,
        allocation_run: bool,
    ) -> Option<ConsolidatedRecord> {
        let header = FrameHeader::read(
            &self.window(position, extent, LONGEST_FRAME_HEADER)?,
            allocation_run,
        )?;
        let source_end = position
            .checked_add(header.payload_at)?
            .checked_add(header.payload_len)?;
        if source_end > self.extents.len() {
            return None;
        }
        let range = self.extents.ranges.get(extent)?;
        let extent_start = *self.extents.starts.get(extent)?;
        let physical = range
            .start
            .checked_add(position.checked_sub(extent_start)?)?;
        let extent_end = extent_start.checked_add(range.len())?;
        let placement = if source_end <= extent_end {
            let span_len = source_end.checked_sub(position)?;
            let frame_end = physical.checked_add(span_len)?;
            let payload_start = physical.checked_add(header.payload_at)?;
            ConsolidatedPlacement::Contiguous {
                range: physical..frame_end,
                payload: payload_start..frame_end,
            }
        } else {
            ConsolidatedPlacement::Spanning {
                byte_offset: physical,
            }
        };
        Some(header.record(position..source_end, placement))
    }
}

const JOURNAL_PREFACE_WINDOW: usize = 65_536;

struct StatedJournal {
    start: usize,
    frames: Vec<ConsolidatedRecord>,
}

/// The journal that a source states in its preface.
///
/// The preface starts with `01 <remaining length:u32le>` and two
/// length-prefixed version strings. It ends with
/// `a8 06 7a <u32le> <journal length:u32le>`. Length-closed frames whose tokens
/// `admits` accepts fill the journal exactly. The preface can hold other bytes
/// that read as its end, and `budget` covers the walks from all of them.
fn stated_journal(
    source: &LogicalSource<'_>,
    budget: &WorkBudget,
    admits: fn(WidthCodedToken) -> bool,
) -> Option<StatedJournal> {
    if source.extents.len() < 5 {
        return None;
    }
    let head = source.window(0, 0, JOURNAL_PREFACE_WINDOW)?;
    let mut view = View::over_retained(&head);
    if view.u8()? != 1
        || usize::try_from(view.u32_le()?).ok()? != source.extents.len().checked_sub(5)?
    {
        return None;
    }
    for _ in 0..2 {
        let length = usize::try_from(view.u32_le()?).ok()?;
        if !view
            .take(length)?
            .iter()
            .all(|byte| (0x20..0x7f).contains(byte))
        {
            return None;
        }
    }
    let strings_end = head.len().checked_sub(view.remaining())?;
    memchr::memmem::find_iter(head.get(strings_end..)?, &journal_preface::LEAD_VALUE).find_map(
        |found| {
            let at = strings_end.checked_add(found)?;
            let length = usize::try_from(View::u32_le_at(
                &head,
                at.checked_add(journal_preface::JOURNAL_LENGTH)?,
            )?)
            .ok()?;
            let start = at.checked_add(journal_preface::LEN)?;
            let end = start.checked_add(length)?;
            if length == 0 || end > source.extents.len() {
                return None;
            }
            let frames = closed_journal_frames(source, start..end, budget, admits)?;
            Some(StatedJournal { start, frames })
        },
    )
}

fn closed_journal_frames(
    source: &LogicalSource<'_>,
    journal: Range<usize>,
    budget: &WorkBudget,
    admits: fn(WidthCodedToken) -> bool,
) -> Option<Vec<ConsolidatedRecord>> {
    let mut frames = Vec::new();
    let mut position = journal.start;
    while position < journal.end {
        if !budget.charge() {
            return None;
        }
        let record = source.frame(position, source.extents.extent_at(position), true)?;
        if !admits(record.token()) {
            return None;
        }
        position = record.source_range.end;
        frames.push(record);
    }
    (position == journal.end).then_some(frames)
}

pub(crate) fn consolidated_frame_lead(byte: u8, allocation_run: bool) -> bool {
    matches!(byte, 0xa5 | 0xa6 | 0xa7 | 0xb2 | 0xb3 | 0xb4)
        || (allocation_run && matches!(byte, 0xa8..=0xaa | 0xb5..=0xb7))
}

const LONGEST_FRAME_HEADER: usize = a_frame::LEN + 4 + FRAME_SUFFIX_LEN;

pub(crate) struct FrameHeader {
    pub(crate) family: ConsolidatedFamily,
    pub(crate) token: WidthCodedToken,
    pub(crate) flag: ConsolidatedFrameFlag,
    pub(crate) class: u8,
    pub(crate) payload_at: usize,
    pub(crate) payload_len: usize,
}

impl FrameHeader {
    pub(crate) fn read(bytes: &[u8], allocation_run: bool) -> Option<Self> {
        let byte = *bytes.first()?;
        let (family, raw_width, token_at, payload_len) = match byte {
            0xa5..=0xaa => (
                ConsolidatedFamily::A,
                byte.checked_sub(0xa4)?,
                a_frame::LEN,
                usize::try_from(View::u32_le_at(bytes, a_frame::PAYLOAD_LEN)?).ok()?,
            ),
            0xb2..=0xb7 => (
                ConsolidatedFamily::B,
                byte.checked_sub(0xb1)?,
                b_frame::LEN,
                usize::from(*bytes.get(b_frame::PAYLOAD_LEN)?),
            ),
            _ => return None,
        };
        let flag = ConsolidatedFrameFlag::from_byte(*bytes.get(a_frame::FLAG)?)?;
        let token_len = usize::from(raw_width).checked_sub(flag.suffix_len())?;
        let width = ConsolidatedFrameWidth::try_from(u8::try_from(token_len).ok()?).ok()?;
        if !allocation_run && (width == ConsolidatedFrameWidth::Four || flag.suffix_len() != 0) {
            return None;
        }
        let token = bytes
            .get(token_at..token_at.checked_add(token_len)?)?
            .iter()
            .enumerate()
            .try_fold(0_u32, |value, (shift, byte)| {
                let bits = u32::try_from(shift).ok()?.checked_mul(8_u32)?;
                Some(value | u32::from(*byte).checked_shl(bits)?)
            })?;
        Some(Self {
            family,
            token: WidthCodedToken::new(width, token).ok()?,
            flag,
            class: *bytes.get(a_frame::CLASS)?,
            payload_at: token_at.checked_add(usize::from(raw_width))?,
            payload_len,
        })
    }

    fn record(
        self,
        source_range: Range<usize>,
        placement: ConsolidatedPlacement,
    ) -> ConsolidatedRecord {
        ConsolidatedRecord {
            source_index: 0,
            source_range,
            placement,
            family: self.family,
            token: self.token,
            flag: self.flag,
            class: self.class,
        }
    }
}

pub(crate) fn closed_frames(
    data: &[u8],
    family: ConsolidatedFamily,
    class: u8,
) -> impl Iterator<Item = ConsolidatedRecord> + '_ {
    let classes = data.get(a_frame::CLASS..).unwrap_or_default();
    memchr::memchr_iter(class, classes)
        .filter_map(|pos| parse_consolidated_allocation_record(data, pos, data.len()))
        .filter(move |record| record.family() == family)
}

pub(crate) fn parse_consolidated_record(
    data: &[u8],
    pos: usize,
    source_end: usize,
) -> Option<ConsolidatedRecord> {
    parse_record(data, pos, source_end, false)
}

pub(crate) fn parse_consolidated_allocation_record(
    data: &[u8],
    pos: usize,
    source_end: usize,
) -> Option<ConsolidatedRecord> {
    parse_record(data, pos, source_end, true)
}

fn parse_record(
    data: &[u8],
    pos: usize,
    source_end: usize,
    allocation_run: bool,
) -> Option<ConsolidatedRecord> {
    let bytes = data.get(pos..source_end.min(data.len()))?;
    let header = FrameHeader::read(bytes, allocation_run)?;
    let payload_start = pos.checked_add(header.payload_at)?;
    let end = payload_start.checked_add(header.payload_len)?;
    if end > source_end || end > data.len() {
        return None;
    }
    Some(header.record(
        pos..end,
        ConsolidatedPlacement::Contiguous {
            range: pos..end,
            payload: payload_start..end,
        },
    ))
}

pub(crate) fn family_frames_from_records(
    records: &[ConsolidatedRecord],
    family: ConsolidatedFamily,
    class: u8,
) -> impl Iterator<Item = ConsolidatedFrame> + '_ {
    records
        .iter()
        .filter(move |record| record.family == family && record.class == class)
        .filter_map(consolidated_frame)
}

pub(crate) fn consolidated_frame(record: &ConsolidatedRecord) -> Option<ConsolidatedFrame> {
    Some(ConsolidatedFrame {
        pos: record.byte_offset(),
        payload: record.payload()?.start,
        end: record.range()?.end,
        header_token: record.header_token(),
    })
}

pub(crate) const VERTEX_TABLE: [u8; 2] = [0x01, 0x06];
pub(crate) const VERTEX_ROW: [u8; 3] = [0x05, 0x08, 0x01];
pub(crate) const VERTEX_ROW_BYTES: usize = VERTEX_ROW.len() + 3 * size_of::<f32>();

/// Scan every `05 08 01` coordinate row in `bytes`, returning the decoded
/// vertex points in stream order.
pub(crate) fn scan_vertex_records(bytes: &[u8]) -> impl Iterator<Item = FinitePoint3> + '_ {
    scan_vertex_rows(bytes).map(|(_, point)| point)
}

/// Locate every finite `05 08 01` coordinate row in `bytes`.
pub(crate) fn scan_vertex_record_ranges(bytes: &[u8]) -> impl Iterator<Item = Range<usize>> + '_ {
    scan_vertex_rows(bytes).map(|(range, _)| range)
}

/// Every `05 08 01` row whose three coordinates are finite, with its byte
/// range and admitted point.
fn scan_vertex_rows(bytes: &[u8]) -> impl Iterator<Item = (Range<usize>, FinitePoint3)> + '_ {
    let mut p = 0_usize;
    std::iter::from_fn(move || loop {
        p = p.checked_add(memchr::memmem::find(bytes.get(p..)?, &VERTEX_ROW)?)?;
        let start = p;
        let point = vertex_row_point(take_at(bytes, &mut p, VERTEX_ROW_BYTES)?);
        if let Some(point) = point {
            return Some((start..p, point));
        }
    })
}

/// The point of one `05 08 01` row, when its three coordinates are finite.
fn vertex_row_point(row: &[u8]) -> Option<FinitePoint3> {
    let row = row.strip_prefix(&VERTEX_ROW)?;
    let [x, y, z] = [0, 4, 8].map(|at| View::f32_le_at(row, at).map(f64::from));
    FinitePoint3::new(Point3::new(x?, y?, z?))
}

/// The points of the counted `01 06` vertex table at `position`, and the end of
/// the table. Each row states finite coordinates.
pub(crate) enum VertexTableRead {
    Points(Vec<FinitePoint3>, usize),
    Rejected,
    Exhausted,
}

pub(crate) fn vertex_table_charged(
    bytes: &[u8],
    position: usize,
    budget: &cadmpeg_core::decode::WorkBudget,
) -> VertexTableRead {
    let Some(mut start) = position.checked_add(VERTEX_TABLE.len()) else {
        return VertexTableRead::Rejected;
    };
    if bytes.get(position..start) != Some(&VERTEX_TABLE) {
        return VertexTableRead::Rejected;
    }
    let Some(count) = super::bytes::parse_count(bytes, &mut start) else {
        return VertexTableRead::Rejected;
    };
    let Some(consumed) = start.checked_sub(position) else {
        return VertexTableRead::Rejected;
    };
    if !budget.charge_by(consumed.max(1)) {
        return VertexTableRead::Exhausted;
    }
    let Some(len) = count.checked_mul(VERTEX_ROW_BYTES) else {
        return VertexTableRead::Rejected;
    };
    let Some(end) = start.checked_add(len) else {
        return VertexTableRead::Rejected;
    };
    let Some(rows) = bytes.get(start..end) else {
        return VertexTableRead::Rejected;
    };
    let mut points = Vec::new();
    for row in rows.chunks_exact(VERTEX_ROW_BYTES) {
        if !budget.charge_by(VERTEX_ROW_BYTES) {
            return VertexTableRead::Exhausted;
        }
        let Some(point) = vertex_row_point(row) else {
            return VertexTableRead::Rejected;
        };
        points.push(point);
    }
    VertexTableRead::Points(points, end)
}

pub(crate) fn vertex_table(bytes: &[u8], position: usize) -> Option<(Vec<FinitePoint3>, usize)> {
    let budget = cadmpeg_core::decode::WorkBudget::new(usize::MAX);
    match vertex_table_charged(bytes, position, &budget) {
        VertexTableRead::Points(points, end) => Some((points, end)),
        VertexTableRead::Rejected | VertexTableRead::Exhausted => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        consolidated_records, consolidated_records_in_range_sources,
        consolidated_records_in_ranges, family_frames_from_records, scan_vertex_records,
        ConsolidatedFamily, ConsolidatedFrameFlag, ConsolidatedFrameWidth, ConsolidatedPlacement,
        ConsolidatedRecord,
    };
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn raw_frame_token_fit_is_checked_in_construction_and_serde() {
        use super::ConsolidatedRawFrame;
        for (width, maximum) in [
            (ConsolidatedFrameWidth::One, 0xff),
            (ConsolidatedFrameWidth::Two, 0xffff),
            (ConsolidatedFrameWidth::Three, 0xff_ffff),
        ] {
            let frame = ConsolidatedRawFrame::new(
                12_u64,
                width,
                ConsolidatedFrameFlag::Flag03,
                maximum,
                vec![1],
            )
            .expect("fitting token");
            let bytes = json::to_vec(&frame).expect("frame JSON");
            assert_eq!(
                json::from_slice::<ConsolidatedRawFrame<u64>>(&bytes).expect("checked frame JSON"),
                frame
            );
            assert!(ConsolidatedRawFrame::new(
                12_u64,
                width,
                ConsolidatedFrameFlag::Flag03,
                maximum + 1,
                vec![1]
            )
            .is_err());
            let mut wire = json::to_value(&frame).expect("frame wire");
            wire["header_token"] = cadmpeg_core::json!(maximum + 1);
            assert!(json::from_value::<ConsolidatedRawFrame<u64>>(wire).is_err());
        }
        let frame = ConsolidatedRawFrame::new(
            12_u64,
            ConsolidatedFrameWidth::One,
            ConsolidatedFrameFlag::Flag03,
            5,
            vec![1],
        )
        .expect("frame");
        assert_eq!(
            json::to_string(&frame).expect("frame bytes"),
            r#"{"byte_offset":12,"width":1,"flag":3,"header_token":5,"payload":"01"}"#
        );
    }

    #[test]
    fn ordered_pcurve_sites_reject_empty_singleton_and_nonincreasing_knots() {
        let site = |knot| super::ConsolidatedPcurveSite {
            knot: cadmpeg_ir::scalar::FiniteReal::new(knot).expect("finite knot"),
            point: [cadmpeg_ir::scalar::FiniteReal::ZERO; 2].into(),
            first_derivatives: [cadmpeg_ir::scalar::FiniteReal::ZERO; 2].into(),
            second_derivatives: [cadmpeg_ir::scalar::FiniteReal::ZERO; 2].into(),
        };
        for sites in [
            vec![],
            vec![site(0.0)],
            vec![site(0.0), site(0.0)],
            vec![site(1.0), site(0.0)],
        ] {
            assert!(super::OrderedPcurveSites::try_from(sites).is_err());
        }
        let sites =
            super::OrderedPcurveSites::try_from(vec![site(0.0), site(1.0)]).expect("ordered knots");
        assert_eq!(
            sites.iter().map(|site| site.knot.get()).collect::<Vec<_>>(),
            [0.0, 1.0]
        );
    }

    #[test]
    fn frame_states_admit_only_defined_widths_and_flags() {
        for byte in u8::MIN..=u8::MAX {
            let width = json::from_value::<ConsolidatedFrameWidth>(cadmpeg_core::json!(byte));
            assert_eq!(width.is_ok(), matches!(byte, 1..=4));
            if let Ok(width) = width {
                assert_eq!(
                    json::to_value(width).expect("serialize frame width"),
                    cadmpeg_core::json!(byte)
                );
            }
            let flag = json::from_value::<ConsolidatedFrameFlag>(cadmpeg_core::json!(byte));
            assert_eq!(
                flag.is_ok(),
                matches!(byte, 0x03 | 0x13 | 0x83 | 0x93 | 0x0b | 0x1b | 0x8b)
            );
            if let Ok(flag) = flag {
                assert_eq!(
                    json::to_value(flag).expect("serialize frame flag"),
                    cadmpeg_core::json!(byte)
                );
            }
        }
    }

    #[test]
    fn record_walk_does_not_rescan_a_wide_header_token() {
        let mut bytes = vec![0xa7, 0x03, 0x20];
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&[0xa5, 0x03, 0x20]);
        bytes.extend_from_slice(&[0; 8]);

        let records = consolidated_records(&bytes);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].family, ConsolidatedFamily::A);
        assert_eq!(records[0].range(), Some(0..18));
    }

    #[test]
    fn bounded_record_walk_does_not_cross_an_extent_boundary() {
        let mut bytes = vec![0xa5, 0x03, 0x20];
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&[0x05, 0, 0, 0, 0, 0, 0, 0]);
        bytes.extend_from_slice(&[0xb2, 0x03, 0x20, 0x01, 0x05, 0]);

        let records = consolidated_records_in_ranges(&bytes, [0..12, 12..bytes.len()]);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].range(), Some(15..21));
        assert_eq!(records[0].source_index, 1);
        assert_eq!(records[0].family, ConsolidatedFamily::B);
    }

    #[test]
    fn bounded_record_walk_ignores_unselected_file_regions() {
        let mut bytes = vec![0xa5, 0x03, 0x20];
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[0x05, 0]);
        bytes.extend_from_slice(&[0xa5, 0x03, 0x20]);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[0x05, 0]);

        let records = consolidated_records_in_ranges(&bytes, std::iter::once(9..bytes.len()));
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].range(), Some(9..18));
    }

    #[test]
    fn logical_walk_retains_a_frame_that_spans_physical_extents() {
        let mut bytes = vec![0xb2, 0x03, 0x20, 0x01, 0x05, 0];
        let spanning_start = bytes.len();
        bytes.extend_from_slice(&[0xa5, 0x03, 0x34]);
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&[0x05, 0, 1, 2, 3, 4, 5, 6, 7]);
        let split = spanning_start + 10;

        let records =
            consolidated_records_in_range_sources(&bytes, [[0..split, split..bytes.len()]]);

        assert_eq!(records.len(), 2);
        assert_eq!(records[1].family, ConsolidatedFamily::A);
        assert_eq!(records[1].class, 0x34);
        assert_eq!(records[1].source_range, spanning_start..bytes.len());
        assert!(records[1].range().is_none());
        assert!(
            family_frames_from_records(&records, ConsolidatedFamily::A, 0x34)
                .next()
                .is_none()
        );
    }

    #[test]
    fn record_runs_require_logical_source_adjacency() {
        let first = ConsolidatedRecord {
            source_index: 0,
            source_range: 0..4,
            family: ConsolidatedFamily::A,
            token: super::WidthCodedToken::new(ConsolidatedFrameWidth::One, 0)
                .expect("width-coded token"),
            flag: ConsolidatedFrameFlag::Flag03,
            class: 0x20,
            placement: ConsolidatedPlacement::Contiguous {
                range: 0..4,
                payload: 3..4,
            },
        };
        let adjacent = ConsolidatedRecord {
            source_range: 4..8,
            placement: ConsolidatedPlacement::Contiguous {
                range: 4..8,
                payload: 7..8,
            },
            ..first.clone()
        };
        let separated = ConsolidatedRecord {
            source_range: 5..9,
            placement: ConsolidatedPlacement::Contiguous {
                range: 5..9,
                payload: 7..8,
            },
            ..first.clone()
        };
        let adjacent_other_source = ConsolidatedRecord {
            source_index: 1,
            source_range: 4..8,
            placement: ConsolidatedPlacement::Contiguous {
                range: 4..8,
                payload: 7..8,
            },
            ..first.clone()
        };

        assert!(super::records_are_contiguous(&[first.clone(), adjacent]));
        assert!(!super::records_are_contiguous(&[
            first.clone(),
            adjacent_other_source
        ]));
        assert!(!super::records_are_contiguous(&[first, separated]));
    }

    #[test]
    fn vertex_scanner_accepts_finite_coordinates_without_model_size_cutoff() {
        let mut bytes = vec![0x05, 0x08, 0x01];
        for value in [2_000_000.0_f32, -2_000_000.0, 2_000_000.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }

        let [point] = { scan_vertex_records(&bytes).collect::<Vec<_>>() }
            .try_into()
            .expect("one vertex row");
        assert_eq!(point.x, 2_000_000.0);
        assert_eq!(point.y, -2_000_000.0);
        assert_eq!(point.z, 2_000_000.0);
    }

    #[test]
    fn pcurve_with_a_nan_in_its_last_site_is_dropped() {
        let mut bytes = crate::test_support::test_a5a8::a5_pcurve_stream();
        let records = consolidated_records(&bytes);
        let record = &records[0];
        let payload = record.payload().expect("payload");
        let (_, count, _, lanes, _, _) =
            super::pcurve_layout(&bytes, payload.start, payload.end, false).expect("layout");
        let late = lanes[6] + (count - 1) * 8;
        bytes[late..late + 8].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(
            super::family_pcurves_from_records(&bytes, &records, ConsolidatedFamily::A).is_empty()
        );
    }

    #[test]
    fn a5_pcurve_accepts_owned_array_marker_with_same_extrapolation_count() {
        let mut bytes = crate::test_support::test_a5a8::a5_pcurve_stream();
        bytes[14] = 0x0b;
        let records = consolidated_records(&bytes);
        let pcurves = super::family_pcurves_from_records(&bytes, &records, ConsolidatedFamily::A);
        assert_eq!(pcurves.len(), 1);
        assert_eq!(pcurves[0].extrapolation_sites, 2);
    }

    #[test]
    fn owned_pcurve_wide_extrapolation_requires_a_matching_wide_count() {
        for (leading, repeated, expected) in [(64, 64, Some(64)), (64, 65, None), (63, 63, None)] {
            let mut bytes = crate::test_support::test_a5a8::a5_pcurve_stream();
            bytes.splice(32..33, [0x06, repeated]);
            bytes.splice(14..15, [0x06, leading]);
            let length = u32::try_from(bytes.len() - 8).expect("small frame");
            bytes[3..7].copy_from_slice(&length.to_le_bytes());

            let records = consolidated_records(&bytes);
            let parsed = super::owned_pcurve_from_record(&bytes, &records[0]);
            assert_eq!(parsed.map(|curve| curve.extrapolation_sites), expected);
            assert!(
                super::family_pcurves_from_records(&bytes, &records, ConsolidatedFamily::A)
                    .is_empty()
            );
        }
    }

    #[test]
    fn owned_pcurve_repeats_the_site_count_with_a_wide_channel_header() {
        for (repeated, accepted) in [(2_u16, true), (3, false)] {
            let mut bytes = crate::test_support::test_a5a8::a5_pcurve_stream();
            let [low, high] = repeated.to_le_bytes();
            bytes.splice(31..33, [0x14, low, high]);
            let length = u32::try_from(bytes.len() - 8).expect("small frame");
            bytes[3..7].copy_from_slice(&length.to_le_bytes());

            let records = consolidated_records(&bytes);
            let parsed = super::owned_pcurve_from_record(&bytes, &records[0]);
            assert_eq!(parsed.map(|curve| curve.sites.len()), accepted.then_some(2));
        }
    }

    #[test]
    fn wide_owned_channels_require_matching_extrapolation_counts() {
        let mut data = vec![5, 21, 8, 2, 1, 8, 13];
        for i in 0..258 {
            data.extend_from_slice(&f64::from(i).to_le_bytes());
        }
        let header = data.len();
        data.extend_from_slice(&[0x14, 2, 13]);
        data.extend_from_slice(&[0; 4 * 258 * 8]);
        data.push(5);
        data.extend_from_slice(&[0; 2 * 258 * 8]);
        data.extend_from_slice(&3.0_f64.to_le_bytes());
        data.extend_from_slice(&192.0_f64.to_le_bytes());
        data.extend_from_slice(&[7, 1, 4, 65, 0]);
        let parse = |b: &[u8], owned| super::parse_consolidated_pcurve(b, 0, 0, b.len(), owned);
        let curve = parse(&data, true).expect("paired channel marker");
        assert_eq!(curve.sites.len(), 258);
        assert_eq!(curve.tail, [7, 1, 4, 65, 0]);
        assert!(parse(&data, false).is_none());
        for i in [header + 1, header + 2, data.len() - 2] {
            let mut bad = data.clone();
            bad[i] ^= 1;
            assert!(parse(&bad, true).is_none());
        }
    }

    #[test]
    fn owned_pcurve_retains_odd_trailer_controls() {
        for control in [0x03, 0x25, 0xf9, 0x06] {
            let mut bytes = crate::test_support::test_a5a8::a5_pcurve_stream();
            bytes.extend([0x01, control, 0x00]);
            let length = u32::try_from(bytes.len() - 8).expect("small frame");
            bytes[3..7].copy_from_slice(&length.to_le_bytes());
            let records = consolidated_records(&bytes);
            let parsed = super::owned_pcurve_from_record(&bytes, &records[0]);
            if control == 0x06 {
                assert!(parsed.is_none());
            } else {
                assert_eq!(
                    parsed.expect("odd owned control").tail,
                    [0x07, 0x01, control, 0x00]
                );
            }
            assert!(
                super::family_pcurves_from_records(&bytes, &records, ConsolidatedFamily::A)
                    .is_empty()
            );
        }
    }

    #[test]
    fn uncompressed_pcurve_reads_u32_header_and_extrapolation_forms() {
        for extrap in [None, Some(3_u32)] {
            let mut payload = vec![0x05];
            payload.extend(5_u32.to_le_bytes());
            payload.extend(2_u32.to_le_bytes());
            if let Some(count) = extrap {
                payload.push(0x00);
                payload.extend(count.to_le_bytes());
            } else {
                payload.push(0x04);
            }
            for knot in [0.0_f64, 1.0] {
                payload.extend(knot.to_le_bytes());
            }
            payload.push(0x01);
            payload.extend(2_u16.to_le_bytes());
            payload.extend(
                u16::try_from(extrap.unwrap_or(0))
                    .expect("small extrap")
                    .to_le_bytes(),
            );
            for value in [0.0_f64, 1.0, 2.0, 3.0, 1.0, 1.0, 1.0, 1.0] {
                payload.extend(value.to_le_bytes());
            }
            payload.extend([0x01, 0x00]);
            for value in [0.0_f64, 0.0, 0.0, 0.0, 0.0, 1.0] {
                payload.extend(value.to_le_bytes());
            }
            payload.extend([0xfe, 0xff]);
            let mut frame = vec![0xa5, 0x03, 0x20];
            frame.extend(
                u32::try_from(payload.len())
                    .expect("small frame")
                    .to_le_bytes(),
            );
            frame.push(0x05);
            frame.extend_from_slice(&payload);
            let records = consolidated_records(&frame);
            let parsed =
                super::owned_pcurve_from_record(&frame, &records[0]).expect("uncompressed pcurve");
            assert_eq!(parsed.sites.len(), 2);
            assert_eq!(parsed.extrapolation_sites, extrap.unwrap_or(0));
            assert_eq!(parsed.range.endpoints(), [0.0, 1.0]);
            assert_eq!(parsed.tail, [0xfe, 0xff]);
        }
    }
}

#[cfg(test)]
mod source_image_admission_tests {
    #[test]
    fn record_sources_reject_extents_from_a_larger_image() {
        let larger = [0_u8; 260];
        let short = [0xb2, 0x03, 0x24, 0xff, 0x01];
        let result =
            super::consolidated_records_in_sources(&short, [[super::SourceExtent::whole(&larger)]]);
        assert!(matches!(
            result,
            Err(cadmpeg_core::CodecError::Malformed(_))
        ));
        assert!(super::parse_consolidated_record(&short, 0, larger.len()).is_none());
    }
}

#[cfg(test)]
mod width_token_admission_tests {
    #[test]
    fn consolidated_record_retains_an_immutable_width_coded_token() {
        for (marker, width, maximum) in [
            (0xb2, super::ConsolidatedFrameWidth::One, 0xff),
            (0xb3, super::ConsolidatedFrameWidth::Two, 0xffff),
            (0xb4, super::ConsolidatedFrameWidth::Three, 0xff_ffff),
        ] {
            let mut bytes = vec![marker, 3, 0x24, 0];
            bytes.resize(4 + usize::from(u8::from(width)), 0xff);
            let record =
                super::parse_consolidated_record(&bytes, 0, bytes.len()).expect("complete frame");
            assert_eq!(record.width(), width);
            assert_eq!(record.header_token(), maximum);
            assert!(super::WidthCodedToken::new(width, maximum + 1).is_err());
        }
    }

    #[test]
    fn width_four_allocation_record_continues_contiguous_journal() {
        let bytes = [
            0xb2, 0x03, 0x24, 0x00, 0x05, 0xb5, 0x03, 0x20, 0x00, 0x0c, 0x00, 0x01, 0x00, 0xb2,
            0x03, 0x5f, 0x00, 0x05,
        ];
        let records = super::consolidated_records(&bytes);
        assert_eq!(records.len(), 3);
        assert_eq!(records[1].width(), super::ConsolidatedFrameWidth::Four);
        let journal = crate::families::consolidated::allocation::AllocationJournal::new(&records);
        assert_eq!(journal.absolute_address(0), Some(1));
        assert_eq!(journal.absolute_address(1), Some(257));
        assert_eq!(journal.absolute_address(2), Some(258));
    }

    #[test]
    fn suffixed_frame_continues_a_run_and_keeps_its_token() {
        let suffixed = [0xb4, 0x0b, 0x5e, 0x01, 0x09, 0x70, 0x70, 0xaa];
        let next = [0xb2, 0x03, 0x5f, 0x00, 0x05];
        let bytes = [&[0xb2, 0x03, 0x24, 0x00, 0x05][..], &suffixed, &next].concat();
        let records = super::consolidated_records(&bytes);
        assert_eq!(records.len(), 3);
        assert_eq!(records[1].width(), super::ConsolidatedFrameWidth::One);
        assert_eq!(records[1].header_token(), 0x09);
        assert_eq!(records[1].flag(), super::ConsolidatedFrameFlag::Flag03);
        assert_eq!(
            records[1].frame_flag(),
            super::ConsolidatedFrameFlag::Flag0B
        );
        assert_eq!(
            records[1].payload_bytes(&bytes, &[]).as_deref(),
            Some(&[0xaa][..])
        );
        let journal = crate::families::consolidated::allocation::AllocationJournal::new(&records);
        assert_eq!(journal.absolute_address(2), Some(4));

        assert!(super::consolidated_records(&suffixed).is_empty());
    }

    fn journal_source(journal: &[u8], stated: usize, trailer: &[u8]) -> Vec<u8> {
        let mut rest = Vec::new();
        for version in ["VERSION A", "VERSION BB"] {
            rest.extend_from_slice(&u32::try_from(version.len()).expect("length").to_le_bytes());
            rest.extend_from_slice(version.as_bytes());
        }
        rest.extend_from_slice(&[0xb2, 0x03, 0x18, 0x00, 0x29, 0x17, 0x00]);
        rest.extend_from_slice(&[0xa8, 0x06, 0x7a, 1, 0, 0, 0]);
        rest.extend_from_slice(&u32::try_from(stated).expect("length").to_le_bytes());
        rest.extend_from_slice(journal);
        rest.extend_from_slice(trailer);
        let mut bytes = vec![1];
        bytes.extend_from_slice(&u32::try_from(rest.len()).expect("length").to_le_bytes());
        bytes.extend_from_slice(&rest);
        bytes
    }

    #[test]
    fn stated_journal_extent_bounds_the_records_and_sets_the_address_origin() {
        let journal = [
            &[0xb2, 0x03, 0x27, 0x00, 0x05][..],
            &[0xb5, 0x13, 0x5b, 0x00, 0x0c, 0x00, 0x01, 0x00],
            &[0xb2, 0x03, 0x5f, 0x00, 0x05],
        ]
        .concat();
        let trailer = [0xb2, 0x03, 0x5e, 0x00, 0x05];
        let addresses = |bytes: &[u8]| {
            let records = super::consolidated_records(bytes);
            let sources = [vec![super::SourceExtent::whole(bytes)]];
            let journal =
                crate::families::consolidated::allocation::AllocationJournal::with_sources(
                    bytes, &sources, &records,
                );
            (0..records.len())
                .map(|index| (records[index].class(), journal.absolute_address(index)))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            addresses(&journal_source(&journal, journal.len(), &trailer)),
            [(0x27, Some(1)), (0x5f, Some(258))]
        );
        let wide_first = [&journal[5..], &journal[..5]].concat();
        assert_eq!(
            addresses(&journal_source(&wide_first, wide_first.len(), &trailer)),
            [(0x5f, Some(257)), (0x27, Some(258))]
        );
        assert_eq!(
            addresses(&journal_source(&journal, journal.len() - 1, &trailer))[0],
            (0x18, Some(10))
        );
    }

    fn journal_source_with_decoys(decoys: usize, frames: usize) -> Vec<u8> {
        const BLOCK: usize = 16;
        let mut preface = Vec::new();
        let journal = [0xb2, 0x03, 0x27, 0x00, 0x05].repeat(frames);
        for decoy in (0..decoys).rev() {
            let rest = decoy * BLOCK + 11;
            preface.extend_from_slice(&[0xa8, 0x06, 0x7a, 1, 0, 0, 0]);
            let length = u32::try_from(5 + rest + journal.len() - 1).expect("length");
            preface.extend_from_slice(&length.to_le_bytes());
            let skipped = u8::try_from(rest).expect("short preface");
            preface.extend_from_slice(&[0xb2, 0x03, 0x27, skipped, 0x05]);
        }
        preface.extend_from_slice(&[0xa8, 0x06, 0x7a, 1, 0, 0, 0]);
        let length = u32::try_from(journal.len()).expect("length");
        preface.extend_from_slice(&length.to_le_bytes());
        let mut bytes = vec![1];
        let remaining = u32::try_from(8 + preface.len() + journal.len()).expect("length");
        bytes.extend_from_slice(&remaining.to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&preface);
        bytes.extend_from_slice(&journal);
        bytes
    }

    #[test]
    fn the_search_for_a_stated_journal_ends_with_its_budget() {
        const FRAMES: usize = 2_000;
        let search = |decoys: usize| {
            let bytes = journal_source_with_decoys(decoys, FRAMES);
            let source =
                super::LogicalSource::new(&bytes, std::iter::once(0..bytes.len()).collect())
                    .expect("one extent");
            let budget = super::journal_budget(&source);
            let journal = super::stated_journal(&source, &budget, super::steps_address);
            let start = bytes.len() - 5 * FRAMES;
            let closed = journal.map(|journal| {
                journal.start == start
                    && journal
                        .frames
                        .last()
                        .is_some_and(|frame| frame.source_range.end == bytes.len())
            });
            (closed, budget)
        };
        let (journal, budget) = search(0);
        assert_eq!(journal, Some(true));
        assert_eq!(budget.consumed(), FRAMES);
        let (journal, budget) = search(2);
        assert_eq!(journal, Some(true));
        assert!(!budget.exhausted());
        let (journal, budget) = search(12);
        assert_eq!(journal, None);
        assert!(budget.exhausted());
    }

    #[test]
    fn spanning_record_skips_interior_marker_and_preserves_journal() {
        let mut bytes = vec![0xb2, 0x03, 0x20, 0x01, 0x05, 0xaa];
        let spanning_start = bytes.len();
        let payload = [0x11, 0x22, 0xb2, 0x03, 0x5f, 0x00, 0x05, 0x33];
        bytes.extend_from_slice(&[0xa5, 0x03, 0x34]);
        bytes.extend_from_slice(
            &u32::try_from(payload.len())
                .expect("payload len fits in u32")
                .to_le_bytes(),
        );
        bytes.push(0x05);
        bytes.extend_from_slice(&payload);
        let split = spanning_start + 9;
        let after_start = bytes.len();
        bytes.extend_from_slice(&[0xb2, 0x03, 0x5f, 0x01, 0x05, 0xbb]);

        let sources = [vec![
            super::SourceExtent::within(&bytes, 0, split).expect("ext 0"),
            super::SourceExtent::within(&bytes, split, bytes.len()).expect("ext 1"),
        ]];
        let records =
            super::consolidated_records_in_sources(&bytes, &sources).expect("scan spanning source");
        assert_eq!(records.len(), 3);
        assert_eq!(records[1].source_range(), &(spanning_start..after_start));
        assert_eq!(
            records[1].payload_bytes(&bytes, &sources).as_deref(),
            Some(payload.as_slice())
        );
        let journal = crate::families::consolidated::allocation::AllocationJournal::new(&records);
        assert_eq!(journal.absolute_address(0), Some(1));
        assert_eq!(journal.absolute_address(1), Some(2));
        assert_eq!(journal.absolute_address(2), Some(3));
    }

    #[test]
    fn logical_extents_maps_offsets_windows_and_retains_before_copy() {
        let data = b"0123456789abcdef";
        let fragmented = super::LogicalExtents::from_ranges(vec![1..4, 8..11]).expect("bounded");
        assert_eq!(fragmented.len(), 6);
        assert_eq!(fragmented.contiguous_range(), None);
        assert_eq!(fragmented.physical(0), Some(1));
        assert_eq!(fragmented.physical(2), Some(3));
        assert_eq!(fragmented.physical(3), Some(8));
        assert_eq!(fragmented.physical(6), None);
        assert_eq!(fragmented.logical(3), Some(2));
        assert_eq!(fragmented.logical(8), Some(3));
        assert_eq!(fragmented.logical(5), None);
        assert_eq!(
            super::image_ranges(fragmented.ranges.iter().cloned(), 2..5).collect::<Vec<_>>(),
            vec![3..4, 8..10]
        );
        assert_eq!(
            super::stream_bytes(data, fragmented.ranges.iter().cloned(), 2..5).as_deref(),
            Some(b"389".as_slice())
        );
        assert_eq!(
            fragmented.read_all(data).as_deref(),
            Some(b"12389a".as_slice())
        );

        let refused = crate::test_support::with_retained_limit(5, |ctx| {
            fragmented.read_retained(ctx, data, "catia_logical_stream_bytes")
        });
        assert!(matches!(
            refused,
            Err(cadmpeg_core::CodecError::ResourceLimit(limit))
                if limit.operation == "catia_logical_stream_bytes"
        ));

        let adjacent = super::LogicalExtents::from_ranges(vec![1..4, 4..7]).expect("adjacent");
        assert_eq!(adjacent.contiguous_range(), Some(1..7));
        let borrowed = crate::test_support::with_retained_limit(0, |ctx| {
            adjacent.read_retained(ctx, data, "catia_logical_stream_bytes")
        })
        .expect("contiguous multi-extent borrows");
        assert!(matches!(borrowed, std::borrow::Cow::Borrowed(b"123456")));
    }

    #[test]
    fn spanning_payload_copy_charges_retained_budget() {
        let mut bytes = vec![0xb2, 0x03, 0x20, 0x01, 0x05, 0xaa];
        let payload = [1_u8, 2, 3, 4, 5, 6, 7, 8];
        let spanning_start = bytes.len();
        bytes.extend_from_slice(&[0xa5, 0x03, 0x34]);
        bytes.extend_from_slice(
            &u32::try_from(payload.len())
                .expect("payload len fits in u32")
                .to_le_bytes(),
        );
        bytes.push(0x05);
        bytes.extend_from_slice(&payload);
        let split = spanning_start + 9;
        let sources = vec![vec![
            super::SourceExtent::within(&bytes, 0, split).expect("first extent"),
            super::SourceExtent::within(&bytes, split, bytes.len()).expect("second extent"),
        ]];
        let records =
            super::consolidated_records_in_sources(&bytes, &sources).expect("scan spanning");
        assert_eq!(records.len(), 2);
        let refused = crate::test_support::with_retained_limit(7, |ctx| {
            records[1].payload_bytes_charged(ctx, &bytes, &sources, "catia_spanning_payload")
        });
        assert!(matches!(
            refused,
            Err(cadmpeg_core::CodecError::ResourceLimit(limit))
                if limit.operation == "catia_spanning_payload"
        ));
    }
}

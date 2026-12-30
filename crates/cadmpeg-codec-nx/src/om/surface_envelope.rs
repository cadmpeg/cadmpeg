// SPDX-License-Identifier: Apache-2.0
//! Surface construction envelopes and derived token positions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::core_reader::Reader;
use super::operation_record::OperationPayload;
use super::reference_index::{relocate_token_field, PayloadIndexToken};
use super::thru_curve_controls::ThruCurveControls;
use std::num::NonZeroU8;

const TRAILING_PREFIX: [u8; 10] = [0x03, 0x03, 0x2f, 0xa4, 0x7a, 0xe1, 0x47, 0xae, 0x14, 0x7b];
const TRAILING_SUFFIX: [u8; 17] = [
    0x01, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0x01,
    0x02,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SurfaceFeaturePayloadReferenceField {
    origin: u64,
    trailing_start: usize,
    tokens: [PayloadIndexToken; 14],
    offsets: [u64; 14],
}

fn surface_offsets(
    origin: u64,
    trailing_start: usize,
    tokens: &[PayloadIndexToken; 14],
) -> Option<[u64; 14]> {
    let mut at = origin.checked_add(5)?;
    let trailing = origin.checked_add(cadmpeg_core::decode::u64_from_index(trailing_start))?;
    let mut offsets = [0_u64; 14];
    for (slot, (dst, token)) in offsets.iter_mut().zip(tokens.iter()).enumerate() {
        if slot == 3 {
            at = at.checked_add(12)?;
        } else if slot == 11 {
            at = trailing;
        }
        *dst = at;
        at = at.checked_add(cadmpeg_core::decode::u64_from_index(token.raw().len()))?;
    }
    Some(offsets)
}

fn thru_curve_offsets(origin: u64, tokens: &[PayloadIndexToken; 9]) -> Option<[u64; 9]> {
    let mut at = origin.checked_add(5)?;
    let mut offsets = [0_u64; 9];
    for (slot, (dst, token)) in offsets.iter_mut().zip(tokens.iter()).enumerate() {
        if slot == 3 {
            at = at.checked_add(11)?;
        }
        *dst = at;
        at = at.checked_add(cadmpeg_core::decode::u64_from_index(token.raw().len()))?;
    }
    Some(offsets)
}

impl SurfaceFeaturePayloadReferenceField {
    pub(crate) fn relocate(mut self, base: u64) -> Option<Self> {
        let origin = relocate_token_field(self.origin, base, 17, &self.tokens[..11])?;
        let trailing =
            origin.checked_add(cadmpeg_core::decode::u64_from_index(self.trailing_start))?;
        relocate_token_field(
            trailing,
            0,
            cadmpeg_core::decode::u64_from_index(TRAILING_SUFFIX.len()),
            &self.tokens[11..],
        )?;
        self.offsets = surface_offsets(origin, self.trailing_start, &self.tokens)?;
        self.origin = origin;
        Some(self)
    }
    pub(crate) fn references(&self) -> [(PayloadIndexToken, u64); 14] {
        std::array::from_fn(|slot| (self.tokens[slot], self.offsets[slot]))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ThruCurvePayloadReferenceField {
    pub(crate) discriminator: NonZeroU8,
    pub(crate) controls: ThruCurveControls,
    pub(crate) trailing_control: NonZeroU8,
    pub(crate) trailing_value: [u8; 2],
    origin: u64,
    tokens: [PayloadIndexToken; 9],
    offsets: [u64; 9],
}

impl ThruCurvePayloadReferenceField {
    pub(crate) fn origin(&self) -> u64 {
        self.origin
    }
    pub(super) fn byte_len(&self) -> usize {
        [
            23_usize,
            self.tokens
                .iter()
                .map(|token| token.raw().len())
                .sum::<usize>(),
        ]
        .into_iter()
        .sum()
    }
    pub(crate) fn relocate(mut self, base: u64) -> Option<Self> {
        let origin = relocate_token_field(self.origin, base, 23, &self.tokens)?;
        self.offsets = thru_curve_offsets(origin, &self.tokens)?;
        self.origin = origin;
        Some(self)
    }
    pub(crate) fn references(&self) -> [(PayloadIndexToken, u64); 9] {
        std::array::from_fn(|slot| (self.tokens[slot], self.offsets[slot]))
    }
}

pub(crate) fn skin_parameter_class_index(record: OperationPayload<'_>) -> Option<NonZeroU8> {
    if record.name() != "SKIN" || record.payload().get(1..5) != Some(&[0, 0, 1, 0]) {
        return None;
    }
    NonZeroU8::new(*record.payload().first()?)
}

pub(crate) fn surface_feature_payload_references(
    record: OperationPayload<'_>,
) -> Option<SurfaceFeaturePayloadReferenceField> {
    let payload = record.payload();
    let discriminator = *payload.first()?;
    match record.name() {
        "SKIN" if matches!(discriminator, 0x3e | 0x3f) => {}
        "Studio Surface" if discriminator == 0x14 => {}
        _ => return None,
    }
    let mut r = Reader {
        bytes: payload,
        at: 1,
    };
    r.fixed(&[0, 0, 1, 0])?;
    let first = r.payload()?;
    let mut tokens = [first; 14];
    for (slot, token) in tokens[..11].iter_mut().enumerate().skip(1) {
        if slot == 3 {
            r.fixed(&[1, 9])?;
            r.take(8)?;
            r.fixed(&[1, 9])?;
        }
        *token = r.payload()?;
    }
    let trailing_start =
        super::unique_candidate(super::scan::prefix_matches(payload, &TRAILING_PREFIX))?
            .checked_add(TRAILING_PREFIX.len())?;
    r.at = trailing_start;
    for token in &mut tokens[11..] {
        *token = r.payload()?;
    }
    r.fixed(&TRAILING_SUFFIX)?;
    let origin = cadmpeg_core::decode::u64_from_index(record.payload_offset());
    let offsets = surface_offsets(origin, trailing_start, &tokens)?;
    Some(SurfaceFeaturePayloadReferenceField {
        origin,
        trailing_start,
        tokens,
        offsets,
    })
}

pub(crate) fn thru_curve_payload_references(
    record: OperationPayload<'_>,
) -> Option<ThruCurvePayloadReferenceField> {
    let payload = record.payload();
    if record.name() != "THRU_CURVE" {
        return None;
    }
    let mut r = Reader {
        bytes: payload,
        at: 0,
    };
    let discriminator = NonZeroU8::new(r.byte()?)?;
    r.fixed(&[0, 0, 1, 0])?;
    let leading = [r.payload()?, r.payload()?, r.payload()?];
    r.fixed(&[1, 8])?;
    let controls = ThruCurveControls::try_from(<[u8; 9]>::try_from(r.take(9)?).ok()?).ok()?;
    let tokens = [
        leading[0],
        leading[1],
        leading[2],
        r.payload()?,
        r.payload()?,
        r.payload()?,
        r.payload()?,
        r.payload()?,
        r.payload()?,
    ];
    r.fixed(&[4])?;
    let trailing_control = NonZeroU8::new(r.byte()?)?;
    r.fixed(&[0xa0])?;
    let trailing_value = r.take(2)?.try_into().ok()?;
    r.fixed(&[0x13, 1])?;
    let origin = cadmpeg_core::decode::u64_from_index(record.payload_offset());
    let offsets = thru_curve_offsets(origin, &tokens)?;
    Some(ThruCurvePayloadReferenceField {
        discriminator,
        controls,
        trailing_control,
        trailing_value,
        origin,
        tokens,
        offsets,
    })
}

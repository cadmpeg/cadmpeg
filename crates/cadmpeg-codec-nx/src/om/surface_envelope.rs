// SPDX-License-Identifier: Apache-2.0
//! Surface construction envelopes and derived token positions.

use super::core_reader::Reader;
use super::operation_record::OperationPayload;
use super::reference_index::{located_tokens, relocate_token_field, PayloadIndexToken};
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
        self.origin = origin;
        Some(self)
    }
    pub(crate) fn references(&self) -> [(PayloadIndexToken, u64); 14] {
        located_tokens(&self.tokens, self.origin + 5, |slot, at| match slot {
            3 => at + 12,
            11 => self.origin + cadmpeg_core::decode::u64_from_index(self.trailing_start),
            _ => at,
        })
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
}

impl ThruCurvePayloadReferenceField {
    pub(crate) fn origin(&self) -> u64 {
        self.origin
    }
    pub(super) fn byte_len(&self) -> usize {
        23 + self
            .tokens
            .iter()
            .map(|token| token.raw().len())
            .sum::<usize>()
    }
    pub(crate) fn relocate(mut self, base: u64) -> Option<Self> {
        self.origin = relocate_token_field(self.origin, base, 23, &self.tokens)?;
        Some(self)
    }
    pub(crate) fn references(&self) -> [(PayloadIndexToken, u64); 9] {
        located_tokens(&self.tokens, self.origin + 5, |slot, at| {
            if slot == 3 {
                at + 11
            } else {
                at
            }
        })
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
    let trailing_start = super::unique_candidate(
        payload
            .windows(TRAILING_PREFIX.len())
            .enumerate()
            .filter_map(|(start, bytes)| (bytes == TRAILING_PREFIX).then_some(start)),
    )? + TRAILING_PREFIX.len();
    r.at = trailing_start;
    for token in &mut tokens[11..] {
        *token = r.payload()?;
    }
    r.fixed(&TRAILING_SUFFIX)?;
    Some(SurfaceFeaturePayloadReferenceField {
        origin: cadmpeg_core::decode::u64_from_index(record.payload_offset()),
        trailing_start,
        tokens,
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
    Some(ThruCurvePayloadReferenceField {
        discriminator,
        controls,
        trailing_control,
        trailing_value,
        origin: cadmpeg_core::decode::u64_from_index(record.payload_offset()),
        tokens,
    })
}

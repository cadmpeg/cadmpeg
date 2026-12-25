// SPDX-License-Identifier: Apache-2.0
//! Surface construction envelopes and derived token positions.

use super::operation_record::OperationPayload;
use super::reference_index::PayloadIndexToken;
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
        let origin = base.checked_add(self.origin)?;
        let leading_len = 17
            + self.tokens[..11]
                .iter()
                .map(|token| cadmpeg_core::decode::u64_from_index(token.raw().len()))
                .sum::<u64>();
        let trailing_len = self.tokens[11..]
            .iter()
            .map(|token| cadmpeg_core::decode::u64_from_index(token.raw().len()))
            .sum::<u64>()
            + cadmpeg_core::decode::u64_from_index(TRAILING_SUFFIX.len());
        origin.checked_add(leading_len)?;
        origin
            .checked_add(cadmpeg_core::decode::u64_from_index(self.trailing_start))?
            .checked_add(trailing_len)?;
        self.origin = origin;
        Some(self)
    }
    pub(crate) fn references(&self) -> [(PayloadIndexToken, u64); 14] {
        let mut at = self.origin + 5;
        std::array::from_fn(|slot| {
            if slot == 3 {
                at += 12;
            }
            if slot == 11 {
                at = self.origin + cadmpeg_core::decode::u64_from_index(self.trailing_start);
            }
            let token = self.tokens[slot];
            let offset = at;
            at += cadmpeg_core::decode::u64_from_index(token.raw().len());
            (token, offset)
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
        let origin = base.checked_add(self.origin)?;
        origin.checked_add(cadmpeg_core::decode::u64_from_index(self.byte_len()))?;
        self.origin = origin;
        Some(self)
    }
    pub(crate) fn references(&self) -> [(PayloadIndexToken, u64); 9] {
        let mut at = self.origin + 5;
        std::array::from_fn(|slot| {
            if slot == 3 {
                at += 11;
            }
            let token = self.tokens[slot];
            let offset = at;
            at += cadmpeg_core::decode::u64_from_index(token.raw().len());
            (token, offset)
        })
    }
}

/// The one-based parameter-class selector at the start of a bounded `SKIN`
/// payload.
pub(crate) fn skin_parameter_class_index(record: OperationPayload<'_>) -> Option<NonZeroU8> {
    if record.name() != "SKIN" || record.payload().get(1..5) != Some(&[0, 0, 1, 0]) {
        return None;
    }
    NonZeroU8::new(*record.payload().first()?)
}

pub(crate) fn surface_feature_payload_references(
    record: OperationPayload<'_>,
) -> Option<SurfaceFeaturePayloadReferenceField> {
    let discriminator = *record.payload().first()?;
    match record.name() {
        "SKIN" if matches!(discriminator, 0x3e | 0x3f) => {}
        "Studio Surface" if discriminator == 0x14 => {}
        _ => return None,
    }
    if record.payload().get(1..5) != Some(&[0, 0, 1, 0]) {
        return None;
    }
    let mut at = 5;
    let first = PayloadIndexToken::read(record.payload().get(at..)?)?;
    at += first.raw().len();
    let mut tokens = [first; 14];
    for (slot, token) in tokens[..11].iter_mut().enumerate().skip(1) {
        if slot == 3 {
            if record.payload().get(at..at + 2) != Some(&[1, 9])
                || record.payload().get(at + 10..at + 12) != Some(&[1, 9])
            {
                return None;
            }
            at += 12;
        }
        *token = PayloadIndexToken::read(record.payload().get(at..)?)?;
        at += token.raw().len();
    }
    let trailing_start = super::unique_candidate(
        record
            .payload()
            .windows(TRAILING_PREFIX.len())
            .enumerate()
            .filter_map(|(start, bytes)| (bytes == TRAILING_PREFIX).then_some(start)),
    )? + TRAILING_PREFIX.len();
    at = trailing_start;
    for token in &mut tokens[11..] {
        *token = PayloadIndexToken::read(record.payload().get(at..)?)?;
        at += token.raw().len();
    }
    if record.payload().get(at..at + TRAILING_SUFFIX.len()) != Some(&TRAILING_SUFFIX) {
        return None;
    }
    Some(SurfaceFeaturePayloadReferenceField {
        origin: cadmpeg_core::decode::u64_from_index(record.payload_offset()),
        trailing_start,
        tokens,
    })
}

pub(crate) fn thru_curve_payload_references(
    record: OperationPayload<'_>,
) -> Option<ThruCurvePayloadReferenceField> {
    if record.name() != "THRU_CURVE" || record.payload().get(1..5) != Some(&[0, 0, 1, 0]) {
        return None;
    }
    let discriminator = NonZeroU8::new(*record.payload().first()?)?;
    let read = |at: &mut usize| {
        let token = PayloadIndexToken::read(record.payload().get(*at..)?)?;
        *at += token.raw().len();
        Some(token)
    };
    let mut at = 5;
    let leading = [read(&mut at)?, read(&mut at)?, read(&mut at)?];
    if record.payload().get(at..at + 2) != Some(&[1, 8]) {
        return None;
    }
    let controls = ThruCurveControls::try_from(
        <[u8; 9]>::try_from(record.payload().get(at + 2..at + 11)?).ok()?,
    )
    .ok()?;
    at += 11;
    let tokens = [
        leading[0],
        leading[1],
        leading[2],
        read(&mut at)?,
        read(&mut at)?,
        read(&mut at)?,
        read(&mut at)?,
        read(&mut at)?,
        read(&mut at)?,
    ];
    if record.payload().get(at) != Some(&4)
        || record.payload().get(at + 2) != Some(&0xa0)
        || record.payload().get(at + 5..at + 7) != Some(&[0x13, 1])
    {
        return None;
    }
    let trailing_control = NonZeroU8::new(*record.payload().get(at + 1)?)?;
    let trailing_value = record.payload().get(at + 3..at + 5)?.try_into().ok()?;
    Some(ThruCurvePayloadReferenceField {
        discriminator,
        controls,
        trailing_control,
        trailing_value,
        origin: cadmpeg_core::decode::u64_from_index(record.payload_offset()),
        tokens,
    })
}

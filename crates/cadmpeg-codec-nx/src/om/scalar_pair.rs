// SPDX-License-Identifier: Apache-2.0
//! Closed discriminators for fixed scalar pairs.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::compact::CheckedOffset;
use std::borrow::Cow;

const THREE_MEMBER_DISCRIMINATOR: [u8; 15] = [
    0x0b, 0x02, 0x03, 0x01, 0x03, 0x01, 0xc0, 0x45, 0x04, 0x00, 0x80, 0x86, 0x02, 0x00, 0x03,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SketchPairForm {
    Legacy,
    Short,
    Extended,
    ThreeMember,
}

impl SketchPairForm {
    pub(super) const ALL: [Self; 4] =
        [Self::Legacy, Self::Short, Self::Extended, Self::ThreeMember];
    pub(super) fn discriminator(self) -> &'static [u8] {
        const LEGACY: [u8; 8] = [0x04, 0xe0, 0x48, 0x0e, 0x02, 0x03, 0x80, 0x84];
        const SHORT: [u8; 15] = [
            0x08, 0x02, 0x03, 0x01, 0x03, 0x01, 0xc0, 0x45, 0x04, 0x00, 0x80, 0x86, 0x02, 0x00,
            0x01,
        ];
        const EXTENDED: [u8; 17] = [
            0x08, 0x02, 0x03, 0x01, 0xc0, 0x40, 0x02, 0x01, 0xc0, 0x45, 0x04, 0x00, 0x80, 0x86,
            0x02, 0x00, 0x01,
        ];
        match self {
            Self::Legacy => &LEGACY,
            Self::Short => &SHORT,
            Self::Extended => &EXTENDED,
            Self::ThreeMember => &THREE_MEMBER_DISCRIMINATOR,
        }
    }
    pub(super) fn separator_width(self) -> usize {
        match self {
            Self::Legacy | Self::ThreeMember => 1,
            Self::Short | Self::Extended => 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DatumPairForm {
    Initial,
    Continuation,
}

impl DatumPairForm {
    pub(super) const ALL: [Self; 2] = [Self::Initial, Self::Continuation];
    pub(super) fn discriminator(self) -> &'static [u8] {
        const CONTINUATION: [u8; 34] = [
            0x80, 0x8d, 0x00, 0xff, 0x80, 0x81, 0x01, 0x02, 0x01, 0x00, 0x00, 0x00, 0x87, 0xd7,
            0x01, 0x01, 0x01, 0x01, 0x02, 0xa5, 0x30, 0x21, 0xa5, 0x30, 0x21, 0x01, 0x00, 0x01,
            0xaf, 0xff, 0xdf, 0x02, 0x01, 0x02,
        ];
        match self {
            Self::Initial => &THREE_MEMBER_DISCRIMINATOR,
            Self::Continuation => &CONTINUATION,
        }
    }
    pub(super) fn separator_width(self) -> usize {
        match self {
            Self::Initial | Self::Continuation => 1,
        }
    }
}

/// The offsets of the two values of a pair frame at `offset`: a discriminator,
/// an eight-byte value, the separator and an eight-byte value.
pub(super) fn pair_value_offsets<O: CheckedOffset>(
    offset: O,
    discriminator_len: usize,
    separator_width: usize,
) -> Option<[O; 2]> {
    let first = offset.checked_add_usize(discriminator_len)?;
    let second = first
        .checked_add_usize(8)?
        .checked_add_usize(separator_width)?;
    Some([first, second])
}

/// Whether the bytes between the two values of a pair are zero.
pub(super) fn zero_separated(bytes: &[u8], [first, second]: [usize; 2]) -> bool {
    first
        .checked_add(8_usize)
        .and_then(|end| bytes.get(end..second))
        .is_some_and(|separator| separator.iter().all(|byte| *byte == 0))
}

/// The bytes that open a pair frame and the width between its values.
pub(crate) trait PairLayout: Copy {
    fn discriminator(self) -> Cow<'static, [u8]>;
    fn separator_width(self) -> usize;
}

/// A layout whose forms are a closed set.
pub(crate) trait PairForm: PairLayout + 'static {
    const ALL_FORMS: &'static [Self];
}
impl PairLayout for SketchPairForm {
    fn discriminator(self) -> Cow<'static, [u8]> {
        Cow::Borrowed(self.discriminator())
    }
    fn separator_width(self) -> usize {
        self.separator_width()
    }
}
impl PairForm for SketchPairForm {
    const ALL_FORMS: &'static [Self] = &Self::ALL;
}
impl PairLayout for DatumPairForm {
    fn discriminator(self) -> Cow<'static, [u8]> {
        Cow::Borrowed(self.discriminator())
    }
    fn separator_width(self) -> usize {
        self.separator_width()
    }
}
impl PairForm for DatumPairForm {
    const ALL_FORMS: &'static [Self] = &Self::ALL;
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MixedPairForm;
impl PairLayout for MixedPairForm {
    fn discriminator(self) -> Cow<'static, [u8]> {
        PairLayout::discriminator(SketchPairForm::Legacy)
    }
    fn separator_width(self) -> usize {
        SketchPairForm::Legacy.separator_width()
    }
}
impl PairForm for MixedPairForm {
    const ALL_FORMS: &'static [Self] = &[Self];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PairPosition<F> {
    form: F,
    offset: u64,
    value_offsets: [u64; 2],
}

#[derive(serde::Serialize, serde::Deserialize)]
struct PairPositionWire<D> {
    discriminator: D,
    payload_offset: u64,
    value_payload_offsets: [u64; 2],
}

impl<F: PairForm> serde::Serialize for PairPosition<F> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        PairPositionWire {
            discriminator: cadmpeg_ir::native::bytes::NativeBytes::from(self.discriminator()),
            payload_offset: self.offset(),
            value_payload_offsets: self.value_offsets(),
        }
        .serialize(serializer)
    }
}

impl<'de, F: PairForm> serde::Deserialize<'de> for PairPosition<F> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        cadmpeg_core::absent_key::deserialize_admitted(
            deserializer,
            |wire: PairPositionWire<cadmpeg_ir::native::bytes::NativeBytes<Vec<u8>>>| {
                Self::from_wire(
                    &wire.discriminator,
                    wire.payload_offset,
                    wire.value_payload_offsets,
                )
            },
        )
    }
}
impl<F: PairForm> PairPosition<F> {
    pub(crate) fn new(form: F, offset: u64) -> Option<Self> {
        let value_offsets =
            pair_value_offsets(offset, form.discriminator().len(), form.separator_width())?;
        Some(Self {
            form,
            offset,
            value_offsets,
        })
    }
    pub(crate) fn from_wire(
        discriminator: &[u8],
        offset: u64,
        values: [u64; 2],
    ) -> Result<Self, String> {
        let form = F::ALL_FORMS
            .iter()
            .copied()
            .find(|form| form.discriminator().as_ref() == discriminator)
            .ok_or("discriminator: unsupported scalar-pair framing")?;
        let position = super::check_wire(
            Self::new(form, offset),
            |p| p.value_offsets() == values,
            "payload_offset: scalar-pair offsets overflow",
            "value_payload_offsets: differ from scalar-pair framing",
        )?;
        Ok(position)
    }
    pub(crate) fn form(self) -> F {
        self.form
    }
    pub(crate) fn discriminator(self) -> Cow<'static, [u8]> {
        self.form.discriminator()
    }
    pub(crate) fn offset(self) -> u64 {
        self.offset
    }
    pub(crate) fn value_offsets(self) -> [u64; 2] {
        self.value_offsets
    }
}

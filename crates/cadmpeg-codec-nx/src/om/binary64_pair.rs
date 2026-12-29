// SPDX-License-Identifier: Apache-2.0
//! Fixed binary64 pairs with derived payload positions.

use super::scalar::ShiftedBinary64;
use std::borrow::Cow;
use std::num::NonZeroU8;
use std::ops::Add;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ObjectPairForm {
    Short,
    Extended,
}

impl ObjectPairForm {
    const ALL: [Self; 2] = [Self::Short, Self::Extended];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DatumPlanePairForm;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SketchBinary64PairForm {
    Object(ObjectPairForm),
    Repeated(NonZeroU8),
}

pub(crate) trait Binary64PairForm: Copy {
    fn discriminator(self) -> Cow<'static, [u8]>;
    fn separator_width(self) -> usize;
}

impl Binary64PairForm for ObjectPairForm {
    fn discriminator(self) -> Cow<'static, [u8]> {
        Cow::Borrowed(match self {
            Self::Short => &[8, 2, 3, 1, 3, 1, 0xc0, 0x45, 4, 0, 0x80, 0x86, 2, 0, 3],
            Self::Extended => &[
                8, 2, 3, 1, 0x81, 2, 1, 0xc0, 0x45, 4, 0, 0x80, 0x86, 2, 0, 3,
            ],
        })
    }
    fn separator_width(self) -> usize {
        1
    }
}

impl Binary64PairForm for DatumPlanePairForm {
    fn discriminator(self) -> Cow<'static, [u8]> {
        Cow::Borrowed(&[
            0x6d, 0, 0xf0, 8, 2, 3, 1, 3, 1, 0xc0, 0x45, 4, 0, 0x80, 0x86, 2, 0, 3,
        ])
    }
    fn separator_width(self) -> usize {
        1
    }
}

impl Binary64PairForm for SketchBinary64PairForm {
    fn discriminator(self) -> Cow<'static, [u8]> {
        match self {
            Self::Object(form) => form.discriminator(),
            Self::Repeated(code) => Cow::Owned(vec![
                code.get(),
                code.get(),
                0x41,
                0,
                3,
                1,
                3,
                1,
                0xc0,
                0x45,
                4,
                0,
                0x80,
                0x86,
                2,
                0,
                3,
            ]),
        }
    }
    fn separator_width(self) -> usize {
        match self {
            Self::Object(form) => form.separator_width(),
            Self::Repeated(_) => 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Binary64Pair<F, O = usize> {
    form: F,
    offset: O,
    values: [ShiftedBinary64; 2],
    discriminator_byte_len: u16,
    separator_width: u16,
}

impl<F: Binary64PairForm> Binary64Pair<F> {
    fn read(bytes: &[u8], offset: usize, form: F) -> Option<Self> {
        let discriminator = form.discriminator();
        let discriminator_byte_len = u16::try_from(discriminator.len()).ok()?;
        let separator_width = u16::try_from(form.separator_width()).ok()?;
        let first = offset.checked_add(discriminator.len())?;
        (bytes.get(offset..first)? == discriminator.as_ref()).then_some(())?;
        let separator = first.checked_add(8)?;
        let second = separator.checked_add(form.separator_width())?;
        if form.separator_width() == 1 && bytes.get(separator) != Some(&0) {
            return None;
        }
        let end = second.checked_add(8)?;
        let values = [
            ShiftedBinary64::read(bytes.get(first..separator)?)?,
            ShiftedBinary64::read(bytes.get(second..end)?)?,
        ];
        Some(Self {
            form,
            offset,
            values,
            discriminator_byte_len,
            separator_width,
        })
    }

    pub(crate) fn into_wire_frame(self) -> Option<Binary64Pair<F, u64>> {
        Binary64Pair::new(self.form, u64::try_from(self.offset).ok()?, self.values)
    }
}

impl<F: Binary64PairForm, O: Copy + Add<Output = O> + From<u16>> Binary64Pair<F, O> {
    pub(crate) fn offset(&self) -> O {
        self.offset
    }
    pub(crate) fn discriminator(&self) -> Cow<'static, [u8]> {
        self.form.discriminator()
    }
    pub(crate) fn atoms(&self) -> [ShiftedBinary64; 2] {
        self.values
    }
    pub(crate) fn value_offsets(&self) -> [O; 2] {
        super::scalar_pair::value_offsets(
            self.offset,
            O::from(self.discriminator_byte_len),
            O::from(8 + self.separator_width),
        )
    }
}

impl<F: Binary64PairForm> Binary64Pair<F, u64> {
    pub(crate) fn new(form: F, offset: u64, values: [ShiftedBinary64; 2]) -> Option<Self> {
        let discriminator_byte_len = u16::try_from(form.discriminator().len()).ok()?;
        let separator_width = u16::try_from(form.separator_width()).ok()?;
        offset.checked_add(
            cadmpeg_core::decode::u64_from_index(form.discriminator().len())
                + 16
                + cadmpeg_core::decode::u64_from_index(form.separator_width()),
        )?;
        Some(Self {
            form,
            offset,
            values,
            discriminator_byte_len,
            separator_width,
        })
    }
}

impl TryFrom<&[u8]> for ObjectPairForm {
    type Error = &'static str;
    fn try_from(bytes: &[u8]) -> Result<Self, Self::Error> {
        Self::ALL
            .into_iter()
            .find(|form| form.discriminator().as_ref() == bytes)
            .ok_or("discriminator must name an object binary64 pair form")
    }
}

impl TryFrom<&[u8]> for SketchBinary64PairForm {
    type Error = &'static str;
    fn try_from(bytes: &[u8]) -> Result<Self, Self::Error> {
        if let Ok(form) = ObjectPairForm::try_from(bytes) {
            return Ok(Self::Object(form));
        }
        if let Some(code) = bytes.first().copied().and_then(NonZeroU8::new) {
            let form = Self::Repeated(code);
            if form.discriminator().as_ref() == bytes {
                return Ok(form);
            }
        }
        Err("discriminator must name a sketch binary64 pair form")
    }
}

fn push_pairs<F: Binary64PairForm>(bytes: &[u8], form: F, pairs: &mut Vec<Binary64Pair<F>>) {
    for offset in 0..bytes.len() {
        if let Some(pair) = Binary64Pair::read(bytes, offset, form) {
            pairs.push(pair);
        }
    }
}

pub(crate) fn datum_plane_pairs(bytes: &[u8]) -> Vec<Binary64Pair<DatumPlanePairForm>> {
    let mut pairs = Vec::new();
    push_pairs(bytes, DatumPlanePairForm, &mut pairs);
    pairs
}

pub(crate) fn object_pairs(bytes: &[u8]) -> Vec<Binary64Pair<ObjectPairForm>> {
    let mut pairs = Vec::new();
    for form in ObjectPairForm::ALL {
        push_pairs(bytes, form, &mut pairs);
    }
    pairs.sort_by_key(Binary64Pair::offset);
    pairs
}

pub(crate) fn sketch_pairs(bytes: &[u8]) -> Vec<Binary64Pair<SketchBinary64PairForm>> {
    let mut pairs = Vec::new();
    for pair in object_pairs(bytes) {
        pairs.push(Binary64Pair {
            form: SketchBinary64PairForm::Object(pair.form),
            offset: pair.offset,
            values: pair.values,
            discriminator_byte_len: pair.discriminator_byte_len,
            separator_width: pair.separator_width,
        });
    }
    for (offset, window) in bytes.windows(3).enumerate() {
        let [code, repeated, 0x41] = window else {
            continue;
        };
        let Some(code) = NonZeroU8::new(*code) else {
            continue;
        };
        if code.get() != *repeated || offset == 0 || bytes.get(offset - 1) != Some(&0) {
            continue;
        }
        if let Some(pair) =
            Binary64Pair::read(bytes, offset, SketchBinary64PairForm::Repeated(code))
        {
            pairs.push(pair);
        }
    }
    pairs.sort_by_key(Binary64Pair::offset);
    pairs
}

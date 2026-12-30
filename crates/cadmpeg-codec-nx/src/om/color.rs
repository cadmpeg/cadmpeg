// SPDX-License-Identifier: Apache-2.0
//! Palette indices and exact normalized color atoms.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;

use super::pattern::PatternAtom;
use super::ColorTable;
use crate::layout::segment_table_end as table_end;
use crate::layout::segment_table_header as table_header;
use crate::layout::segment_table_row as table_row;

const MODEL_SEGMENT: u32 = 1;
pub(crate) const PALETTE_SIZE: usize = 216;
pub(crate) const BACKGROUND_NAME: &str = "Background";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct PaletteIndex(u8);

impl PaletteIndex {
    pub(crate) fn new(value: u16) -> Option<Self> {
        if !(1..=216).contains(&value) {
            return None;
        }
        Some(Self(u8::try_from(value).ok()?))
    }

    pub(crate) fn all() -> [Self; PALETTE_SIZE] {
        let mut all = [Self(1); PALETTE_SIZE];
        for (slot, value) in all.iter_mut().zip(1u8..=216) {
            *slot = Self(value);
        }
        all
    }

    pub(crate) fn value(self) -> u16 {
        u16::from(self.0)
    }

    pub(crate) fn display_byte_len(self) -> u8 {
        if self.0 < 128 {
            1
        } else {
            2
        }
    }

    pub(crate) fn display_token(self) -> ([u8; 2], usize) {
        if self.0 < 128 {
            ([self.0, 0], 1)
        } else {
            ([0x80, self.0], 2)
        }
    }

    #[cfg(test)]
    pub(crate) fn display_raw(self) -> Vec<u8> {
        let (raw, width) = self.display_token();
        raw[..width].to_vec()
    }

    pub(super) fn read_display(raw: &[u8]) -> Option<Self> {
        match raw {
            [value @ 1..=127] | [0x80, value @ 128..=216] => Some(Self(*value)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColorAtom {
    Zero,
    One,
    Scaled(PatternAtom, u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ColorComponent(ColorAtom);

impl ColorComponent {
    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        Some(Self(match bytes.first()? {
            0 => ColorAtom::Zero,
            1 => ColorAtom::One,
            _ => {
                let atom = PatternAtom::read(bytes)?;
                let value = atom.value().get();
                if !(0.0..=1.0).contains(&value) {
                    return None;
                }
                let value = cadmpeg_core::convert::f32_from_f64(value)?;
                ColorAtom::Scaled(atom, value.to_bits())
            }
        }))
    }

    pub(crate) fn value(self) -> f32 {
        match self.0 {
            ColorAtom::Zero => 0.0,
            ColorAtom::One => 1.0,
            ColorAtom::Scaled(_, bits) => f32::from_bits(bits),
        }
    }

    pub(crate) fn raw(&self) -> &[u8] {
        match &self.0 {
            ColorAtom::Zero => &[0],
            ColorAtom::One => &[1],
            ColorAtom::Scaled(atom, _) => atom.raw(),
        }
    }

    pub(crate) fn from_wire(value: f32, raw: &[u8]) -> Result<Self, &'static str> {
        super::check_wire(
            Self::read(raw).filter(|c| c.raw().len() == raw.len()),
            |c| c.value() == value,
            "raw_components: invalid or trailing bytes after color atom",
            "rgb: differs from raw_components",
        )
    }
}

/// Parses every valid 217-entry NX color table in `bytes`, accepting both
/// inline/forward-roster (`0..=216`) and reverse-roster (`216..=0`) palettes.
pub(crate) fn color_tables(bytes: &[u8]) -> Vec<ColorTable<'_>> {
    super::color_tables_with_reverse(bytes, true)
}

pub(crate) struct Segment {
    pub(crate) kind: u32,
    pub(crate) offset: usize,
}

/// The rows of the segment index, keyed by segment identity.
pub(crate) fn segments(payload: &[u8]) -> Option<BTreeMap<u32, Segment>> {
    if View::u32_le_at(payload, table_header::VERSION)? != table_header::VERSION_VALUE {
        return None;
    }
    let count = usize::try_from(View::u32_le_at(payload, table_header::ROW_COUNT)?).ok()?;
    let end = count
        .checked_mul(table_row::LEN)?
        .checked_add(table_header::LEN)?;
    if !payload.get(end..)?.starts_with(&table_end::MAGIC_VALUE) {
        return None;
    }
    let mut map = BTreeMap::new();
    for row in payload
        .get(table_header::LEN..end)?
        .chunks_exact(table_row::LEN)
    {
        let offset = usize::try_from(View::u64_le_at(row, table_row::OFFSET)?).ok()?;
        let segment = Segment {
            kind: View::u32_le_at(row, table_row::SEGMENT_TYPE)?,
            offset,
        };
        if offset >= payload.len()
            || map
                .insert(View::u32_le_at(row, table_row::SEGMENT_ID)?, segment)
                .is_some()
        {
            return None;
        }
    }
    Some(map)
}

/// The byte span of the unique model section inside a segment-indexed payload.
pub(crate) fn model_section_span<'a>(
    payload: &'a [u8],
    segments: &BTreeMap<u32, Segment>,
) -> Option<(usize, &'a [u8])> {
    let model = super::unique_candidate(
        segments
            .values()
            .filter(|segment| segment.kind == MODEL_SEGMENT),
    )?;
    let end = segments
        .values()
        .map(|segment| segment.offset)
        .filter(|offset| *offset > model.offset)
        .min()
        .unwrap_or(payload.len());
    Some((model.offset, payload.get(model.offset..end)?))
}

/// The byte span of the unique model section inside a segment-indexed payload.
pub(crate) fn model_section_bytes(payload: &[u8]) -> Option<(usize, &[u8])> {
    let segments = segments(payload)?;
    model_section_span(payload, &segments)
}

#[cfg(test)]
mod tests;

// SPDX-License-Identifier: Apache-2.0
//! Palette indices and exact normalized color atoms.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;

use super::pattern::PatternAtom;
use super::registry::registry_token_at;
use super::{ColorTable, ColorTableDefinition};
use crate::layout::segment_table_end as table_end;
use crate::layout::segment_table_header as table_header;
use crate::layout::segment_table_row as table_row;

const MODEL_SEGMENT: u32 = 1;
pub(crate) const PALETTE_SIZE: usize = 216;
pub(crate) const BACKGROUND_NAME: &str = "Background";
const COLOR_TABLE_ENTRY_COUNT: usize = PALETTE_SIZE + 1;
/// The start of the name roster: a counted list of 217 color names, ordered
/// either forward (`0..=216`) or in reverse (`216..=0`).
const COLOR_NAME_ROSTER: &[u8] = &[0x02, 0x80, 0xd9, 0x01];
/// The fixed bytes of the palette record, through its entry count of 217.
const COLOR_TABLE_ENTRIES: &[u8] = &[0x00, 0xc0, 0x13, 0x0a, 0xc6, 0x01, 0x80, 0xd9];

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
        let component = Self::read(raw).ok_or("raw_components: invalid normalized color atom")?;
        if component.raw().len() != raw.len() {
            return Err("raw_components: trailing bytes after color atom");
        }
        if value != component.value() {
            return Err("rgb: differs from raw_components");
        }
        Ok(component)
    }
}

fn color_components(bytes: &[u8], at: &mut usize) -> Option<[(ColorComponent, usize); 3]> {
    super::read_fixed_array(bytes, at, |bytes, offset| {
        let component = ColorComponent::read(bytes.get(offset..)?)?;
        let width = component.raw().len();
        Some(((component, offset), width))
    })
}

fn color_name_frame(bytes: &[u8], offset: usize) -> Option<(&str, usize)> {
    let byte_len = usize::from(bytes.get(offset).copied()?);
    if byte_len < 2 {
        return None;
    }
    let end = offset.checked_add(byte_len)?;
    let text = bytes
        .get(offset.checked_add(1_usize)?..end)?
        .strip_suffix(&[0])?;
    if text.is_empty()
        || !text
            .iter()
            .all(|byte| byte.is_ascii_graphic() || *byte == b' ')
    {
        return None;
    }
    Some((std::str::from_utf8(text).ok()?, byte_len))
}

struct ColorNameRosters<'a>(Vec<(usize, Option<Vec<&'a str>>)>);

impl<'a> ColorNameRosters<'a> {
    fn read(bytes: &'a [u8]) -> Self {
        Self(
            memchr::memmem::find_iter(bytes, COLOR_NAME_ROSTER)
                .map(|start| {
                    let names = start
                        .checked_add(COLOR_NAME_ROSTER.len())
                        .and_then(|mut at| {
                            (0..COLOR_TABLE_ENTRY_COUNT)
                                .map(|_| {
                                    let (name, width) = color_name_frame(bytes, at)?;
                                    at = at.checked_add(width)?;
                                    Some(name)
                                })
                                .collect()
                        });
                    (start, names)
                })
                .collect(),
        )
    }

    fn name(&self, offset: usize, index: usize) -> Option<&'a str> {
        let last = self
            .0
            .partition_point(|(start, _)| *start < offset)
            .checked_sub(1)?;
        self.0.get(last)?.1.as_ref()?.get(index).copied()
    }
}

fn reversed_color_table_at<'a>(
    bytes: &'a [u8],
    rosters: &ColorNameRosters<'a>,
    first: usize,
) -> Option<ColorTable<'a>> {
    let mut at = first;
    let class_end = at.checked_add(registry_token_at(bytes, at)?.width())?;
    let class = bytes.get(at..class_end)?;
    let mut entry = |ordinal: usize| {
        let offset = at;
        if !bytes.get(at..)?.starts_with(class) {
            return None;
        }
        at = at.checked_add(class.len())?;
        let components = color_components(bytes, &mut at)?;
        if bytes.get(at)? != &0x05 {
            return None;
        }
        let token = registry_token_at(bytes, at.checked_add(1_usize)?)?;
        let index = usize::try_from(token.value()).ok()?.checked_sub(1)?;
        if PALETTE_SIZE.checked_sub(ordinal) != Some(index) {
            return None;
        }
        at = at.checked_add(1_usize)?.checked_add(token.width())?;
        let name = rosters.name(first, index)?;
        if bytes.get(at) != Some(&0x01) {
            return None;
        }
        at = at.checked_add(1_usize)?;
        Some(ColorTableDefinition {
            name,
            components,
            offset,
        })
    };
    let background = entry(0).filter(|entry| entry.name == BACKGROUND_NAME)?;
    let definitions = (1..COLOR_TABLE_ENTRY_COUNT)
        .map(entry)
        .collect::<Option<Vec<_>>>()?;
    Some(ColorTable {
        offset: background.offset,
        background: background.components,
        definitions: definitions.try_into().ok()?,
    })
}

/// Parses every valid 217-entry NX color table in `bytes`, delegating inline
/// and forward-roster (`0..=216`) palettes to [`super::color_tables`] and
/// additionally accepting preceding name rosters referenced strictly in reverse
/// (`216..=0`).
pub(crate) fn color_tables(bytes: &[u8]) -> Vec<ColorTable<'_>> {
    let mut tables = super::color_tables(bytes);
    let mut anchors = memchr::memmem::find_iter(bytes, COLOR_TABLE_ENTRIES).peekable();
    if anchors.peek().is_some() {
        let rosters = ColorNameRosters::read(bytes);
        for start in anchors {
            if let Some(table) = start
                .checked_add(COLOR_TABLE_ENTRIES.len())
                .and_then(|first| reversed_color_table_at(bytes, &rosters, first))
            {
                tables.push(table);
            }
        }
        tables.sort_by_key(|table| table.offset);
    }
    tables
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

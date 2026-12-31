// SPDX-License-Identifier: Apache-2.0
//! The attribute stream (§5): appearance values, appearance references, and
//! the appearance table a tessellation patch indexes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::btree_map::Entry;
use std::collections::BTreeMap;

use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;

use super::{add_count, MemberResidue, UnreadReference};
use crate::layout::{appearance_values, token};
use crate::loss::PvzLossCode;
use crate::read::{at, f32x3};
use crate::tlv::{self, Record};

/// Tag of the texture reference that can stand between appearance values and
/// their appearance reference (§5.3).
const TEXTURE_REFERENCE: u32 = 6;
/// Bytes of the `tail` of an appearance reference (§5.2).
const REFERENCE_TAIL_LEN: usize = 17;
/// Bytes of the trailing filler in a §5.2 appearance-reference tail.
const REFERENCE_TAIL_TRAILER_LEN: usize = 12;
const REFERENCE_TAIL_NONE: u32 = 0xffff_ffff;
const REFERENCE_TAIL_FILLER: u8 = 0xff;

/// Counts of documented §5.2 appearance-reference tail shapes decoded from
/// tag-7 records. Because `PVZ-12` semantics remain open, every reference
/// still reports `pvz/attributes.appearance-tail-undecoded`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AppearanceTailSummary {
    pub(crate) total: usize,
    pub(crate) word_none: usize,
    pub(crate) word_zero: usize,
    pub(crate) flag_zero: usize,
    pub(crate) flag_one: usize,
    pub(crate) canonical: usize,
    pub(crate) other: usize,
}

impl AppearanceTailSummary {
    fn record(&mut self, tail: AppearanceTail) -> Result<(), CodecError> {
        add_count(&mut self.total, 1)?;
        let known_word = matches!(tail.word, REFERENCE_TAIL_NONE | 0);
        let known_flag = tail.flag <= 1;
        let known_trailer = tail
            .trailer
            .iter()
            .all(|&byte| byte == REFERENCE_TAIL_FILLER);
        if known_word && known_flag && known_trailer {
            add_count(&mut self.canonical, 1)?;
            if tail.word == REFERENCE_TAIL_NONE {
                add_count(&mut self.word_none, 1)?;
            } else {
                add_count(&mut self.word_zero, 1)?;
            }
            if tail.flag == 0 {
                add_count(&mut self.flag_zero, 1)?;
            } else {
                add_count(&mut self.flag_one, 1)?;
            }
        } else {
            add_count(&mut self.other, 1)?;
        }
        Ok(())
    }

    pub(crate) fn absorb(&mut self, other: &Self) -> Result<(), CodecError> {
        add_count(&mut self.total, other.total)?;
        add_count(&mut self.word_none, other.word_none)?;
        add_count(&mut self.word_zero, other.word_zero)?;
        add_count(&mut self.flag_zero, other.flag_zero)?;
        add_count(&mut self.flag_one, other.flag_one)?;
        add_count(&mut self.canonical, other.canonical)?;
        add_count(&mut self.other, other.other)?;
        Ok(())
    }

    pub(crate) fn describe(&self) -> String {
        let end = if self.other == 0 {
            "all 12-byte trailers 0xff".to_owned()
        } else {
            format!("{} outside §5.2 pattern", self.other)
        };
        format!(
            "{} §5.2 tails decoded (word 0xffffffff x{}, 0x0 x{}; flag 0 x{}, 1 x{}; {end})",
            self.canonical, self.word_none, self.word_zero, self.flag_zero, self.flag_one
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AppearanceTail {
    word: u32,
    flag: u8,
    trailer: [u8; REFERENCE_TAIL_TRAILER_LEN],
}

/// The colour and shading values of one appearance (§5.1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AppearanceValues {
    pub(crate) base: [f32; 3],
    pub(crate) diffuse: [f32; 3],
    pub(crate) specular: [f32; 3],
    pub(crate) shininess: f32,
    pub(crate) emissive: [f32; 3],
    pub(crate) opacity: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Appearance {
    pub(crate) name: String,
    pub(crate) values: AppearanceValues,
}

/// The appearance table of one member (§5.3).
#[derive(Debug, Default)]
pub(crate) struct AppearanceTable {
    entries: Vec<Option<u32>>,
    pub(crate) defined: BTreeMap<u32, Appearance>,
}

impl AppearanceTable {
    pub(crate) fn resolve(&self, index: u32) -> Option<u32> {
        self.entries
            .get(index_from_u32(index))
            .copied()
            .flatten()
            .filter(|base| self.defined.contains_key(base))
    }
}

pub(crate) fn read(
    ctx: &DecodeContext<'_>,
    mut stream: View<'_>,
    stream_id: u32,
    residue: &mut MemberResidue,
) -> Result<AppearanceTable, CodecError> {
    tlv::stream_index(&mut stream, stream_id)?;
    let mut table = AppearanceTable::default();
    let mut pending: Option<AppearanceValues> = None;
    while let Some(record) = tlv::next(&mut stream)? {
        let values = pending.take();
        match record.tag {
            tag if tag == u32::from(token::ATTR_APPEARANCE_VALUES)
                && record.payload.window().len() == appearance_values::LEN =>
            {
                if values.is_some() {
                    add_count(&mut residue.appearance_orphan_values, 1)?;
                }
                pending = Some(read_values(record.payload)?);
            }
            tag if tag == u32::from(token::ATTR_APPEARANCE_REFERENCE) => {
                table_reference(ctx, &mut table, record, values, residue)?;
            }
            TEXTURE_REFERENCE => {
                pending = values;
                residue.attribute_records.count(record.tag)?;
            }
            _ if record.is_terminator() => {
                if values.is_some() {
                    add_count(&mut residue.appearance_orphan_values, 1)?;
                }
            }
            tag => {
                if values.is_some() {
                    add_count(&mut residue.appearance_orphan_values, 1)?;
                }
                residue.attribute_records.count(tag)?;
            }
        }
    }
    if pending.is_some() {
        add_count(&mut residue.appearance_orphan_values, 1)?;
    }
    Ok(table)
}

fn table_reference(
    ctx: &DecodeContext<'_>,
    table: &mut AppearanceTable,
    record: Record<'_>,
    values: Option<AppearanceValues>,
    residue: &mut MemberResidue,
) -> Result<(), CodecError> {
    let (name, base_index, tail) = match read_reference(record) {
        Ok(reference) => reference,
        Err(error) => {
            let reason = error.to_string();
            ctx.charge_entities(1, "pvz unread appearance reference")?;
            ctx.retain_bytes(u64_from_index(reason.len()), "pvz_unread_reference")?;
            residue.unread_references.push(UnreadReference {
                entry: table.entries.len(),
                offset: record.payload.start(),
                reason,
            });
            table.entries.push(None);
            if values.is_some() {
                add_count(&mut residue.appearance_orphan_values, 1)?;
            }
            return Ok(());
        }
    };
    residue.tally.add(PvzLossCode::AttributeAppearanceTail, 1);
    residue.appearance_tail.record(tail)?;
    table.entries.push(Some(base_index));
    let Some(values) = values else {
        return Ok(());
    };
    match table.defined.entry(base_index) {
        Entry::Occupied(_) => add_count(&mut residue.appearance_redefinitions, 1)?,
        Entry::Vacant(slot) => {
            slot.insert(Appearance { name, values });
        }
    }
    Ok(())
}

fn read_reference(record: Record<'_>) -> Result<(String, u32, AppearanceTail), CodecError> {
    let mut payload = record.payload;
    let name_len = index_from_u32(payload.req_u32_le()?);
    let name_bytes = payload.req_take(name_len)?;
    let base_index = payload.req_u32_le()?;
    if payload.remaining() != REFERENCE_TAIL_LEN {
        return Err(CodecError::malformed(format_args!(
            "appearance reference at offset {} has a {}-byte tail",
            record.payload.start(),
            payload.remaining()
        )));
    }
    let word = payload.req_u32_le()?;
    let flag = payload.req_u8()?;
    let trailer_bytes = payload.req_take(REFERENCE_TAIL_TRAILER_LEN)?;
    let trailer: [u8; REFERENCE_TAIL_TRAILER_LEN] = trailer_bytes
        .try_into()
        .map_err(|_| CodecError::malformed("appearance reference tail trailer length mismatch"))?;
    let name_end = name_bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(name_bytes.len());
    let name = String::from_utf8_lossy(&name_bytes[..name_end]).into_owned();
    Ok((
        name,
        base_index,
        AppearanceTail {
            word,
            flag,
            trailer,
        },
    ))
}

fn read_values(payload: View<'_>) -> Result<AppearanceValues, CodecError> {
    Ok(AppearanceValues {
        base: f32x3(&mut at(payload, appearance_values::BASE_RGB)?)?,
        diffuse: f32x3(&mut at(payload, appearance_values::DIFFUSE_RGB)?)?,
        specular: f32x3(&mut at(payload, appearance_values::SPECULAR_RGB)?)?,
        shininess: at(payload, appearance_values::SHININESS)?.req_f32_le()?,
        emissive: f32x3(&mut at(payload, appearance_values::EMISSIVE_RGB)?)?,
        opacity: at(payload, appearance_values::OPACITY)?.req_f32_le()?,
    })
}

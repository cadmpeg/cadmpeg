// SPDX-License-Identifier: Apache-2.0
//! Pre-R13 (`MC0.0`, `AC1.2` through `AC1009`) legacy DWG reader.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod eed;
pub(crate) mod entities;
pub(crate) mod header;
pub(crate) mod sentinels;
pub(crate) mod tables;
pub(crate) mod to_model;

use std::collections::BTreeMap;

use cadmpeg_core::decode::{index_from_u32, View, WorkBudget};

use self::entities::{
    parse_entity_section, LegacyEntity, LegacyEntityKind, LegacyEntitySection, LegacySectionSpan,
};
use self::header::{
    parse_aux_header, parse_header, probe_table_dir_looks_valid, LegacyFileHeader,
    LegacyHeaderVars, LEGACY_EARLY_VARS_OFFSET,
};
use self::tables::{parse_tables, LegacyTables};

/// Recognized pre-R13 `AutoCAD` `.dwg` version signatures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum LegacyVersion {
    Mc00,
    Ac12,
    Ac140,
    Ac150,
    Ac210,
    Ac221,
    Ac222,
    Ac1001,
    Ac1002,
    Ac1003,
    Ac1004,
    Ac1005,
    Ac1006,
    Ac1007,
    Ac1008,
    Ac1009,
}

impl LegacyVersion {
    /// Parses the 6-byte ASCII version tag at offset `0x00` (with trailing NULs
    /// permitted for 5-byte tags such as `MC0.0\0` and `AC1.2\0`).
    pub(crate) const fn from_tag(tag: [u8; 6]) -> Option<Self> {
        match &tag {
            b"MC0.0\0" => Some(Self::Mc00),
            b"AC1.2\0" => Some(Self::Ac12),
            b"AC1.40" => Some(Self::Ac140),
            b"AC1.50" => Some(Self::Ac150),
            b"AC2.10" => Some(Self::Ac210),
            b"AC2.21" => Some(Self::Ac221),
            b"AC2.22" => Some(Self::Ac222),
            b"AC1001" => Some(Self::Ac1001),
            b"AC1002" => Some(Self::Ac1002),
            b"AC1003" => Some(Self::Ac1003),
            b"AC1004" => Some(Self::Ac1004),
            b"AC1005" => Some(Self::Ac1005),
            b"AC1006" => Some(Self::Ac1006),
            b"AC1007" => Some(Self::Ac1007),
            b"AC1008" => Some(Self::Ac1008),
            b"AC1009" => Some(Self::Ac1009),
            _ => None,
        }
    }

    /// Whether the version carries a 5-entry table directory at `0x2C`.
    pub(crate) const fn has_table_directory(self) -> bool {
        matches!(
            self,
            Self::Ac210
                | Self::Ac221
                | Self::Ac222
                | Self::Ac1001
                | Self::Ac1002
                | Self::Ac1003
                | Self::Ac1004
                | Self::Ac1005
                | Self::Ac1006
                | Self::Ac1007
                | Self::Ac1008
                | Self::Ac1009
        )
    }

    /// Whether entity records use 2-byte types with no record size header.
    pub(crate) const fn uses_2byte_entity_type(self) -> bool {
        matches!(self, Self::Mc00 | Self::Ac12 | Self::Ac140 | Self::Ac150)
    }

    /// Whether the version uses R10+ 3D entity rules and `VIEW`/`PLINEGEN` layout.
    pub(crate) const fn is_r10_or_later(self) -> bool {
        matches!(
            self,
            Self::Ac1006 | Self::Ac1007 | Self::Ac1008 | Self::Ac1009
        )
    }

    /// Whether headers, tables, entities, and aux headers carry CRC-16 and
    /// 16-byte section sentinels.
    pub(crate) const fn has_r11_framing(self) -> bool {
        matches!(self, Self::Ac1007 | Self::Ac1008 | Self::Ac1009)
    }

    /// Canonical 6-byte ASCII version signature label.
    pub(crate) const fn tag(self) -> &'static str {
        match self {
            Self::Mc00 => "MC0.0",
            Self::Ac12 => "AC1.2",
            Self::Ac140 => "AC1.40",
            Self::Ac150 => "AC1.50",
            Self::Ac210 => "AC2.10",
            Self::Ac221 => "AC2.21",
            Self::Ac222 => "AC2.22",
            Self::Ac1001 => "AC1001",
            Self::Ac1002 => "AC1002",
            Self::Ac1003 => "AC1003",
            Self::Ac1004 => "AC1004",
            Self::Ac1005 => "AC1005",
            Self::Ac1006 => "AC1006",
            Self::Ac1007 => "AC1007",
            Self::Ac1008 => "AC1008",
            Self::Ac1009 => "AC1009",
        }
    }

    /// Maps a verified pre-R13 legacy version to its registered dialect version.
    pub(crate) const fn to_dwg_version(self) -> Option<crate::dialect::DwgVersion> {
        use crate::dialect::DwgVersion;
        match self {
            Self::Ac140 => Some(DwgVersion::Ac140),
            Self::Ac210 => Some(DwgVersion::Ac210),
            Self::Ac1003 => Some(DwgVersion::Ac1003),
            Self::Ac1004 => Some(DwgVersion::Ac1004),
            Self::Ac1006 => Some(DwgVersion::Ac1006),
            Self::Ac1009 => Some(DwgVersion::Ac1009),
            _ => None,
        }
    }

    /// Returns the error used when a recognized pre-R13 signature has no registered dialect.
    pub(crate) fn unsupported_error(self) -> cadmpeg_core::CodecError {
        cadmpeg_core::CodecError::NotImplemented(format!(
            "pre-R13 AutoCAD DWG version {} is recognized but not yet supported",
            self.tag()
        ))
    }
}

/// Complete parsed pre-R13 drawing database prior to shared-model conversion.
#[derive(Debug, Clone)]
pub(crate) struct LegacyDocument {
    pub(crate) header: LegacyFileHeader,
    pub(crate) vars: LegacyHeaderVars,
    pub(crate) tables: LegacyTables,
    pub(crate) entities: Vec<LegacyEntity>,
    pub(crate) block_entities: Vec<LegacyEntity>,
    pub(crate) extra_entities: Vec<LegacyEntity>,
    pub(crate) header_crc_ok: Option<bool>,
    pub(crate) entities_sentinel_ok: Option<bool>,
    /// Resolved anonymous block names keyed by 0-based `BLOCK` table index.
    pub(crate) resolved_block_names: BTreeMap<u16, String>,
    pub(crate) warnings: Vec<String>,
}

impl LegacyDocument {
    /// Returns entities in logical drawing order by following `JUMP` links
    /// between `ENTITIES` and `EXTRAS` while preventing cycles.
    pub(crate) fn logical_entity_order(&self) -> Vec<&LegacyEntity> {
        let ent_by_off: BTreeMap<u32, usize> = self
            .entities
            .iter()
            .enumerate()
            .map(|(idx, ent)| (ent.common.offset, idx))
            .collect();
        let ext_by_rel: BTreeMap<u32, usize> = self
            .extra_entities
            .iter()
            .enumerate()
            .filter_map(|(idx, ent)| {
                ent.common
                    .offset
                    .checked_sub(self.header.extras_start)
                    .map(|rel| (rel, idx))
            })
            .collect();
        let ext_by_abs: BTreeMap<u32, usize> = self
            .extra_entities
            .iter()
            .enumerate()
            .map(|(idx, ent)| (ent.common.offset, idx))
            .collect();

        let mut out = Vec::with_capacity(
            self.entities
                .len()
                .checked_add(self.extra_entities.len())
                .unwrap_or(self.entities.len()),
        );
        let mut visited = std::collections::BTreeSet::new();
        let mut in_extras = false;
        let mut cursor = 0_usize;
        let mut resume_entity_cursor: Option<usize> = None;

        loop {
            let list = if in_extras {
                &self.extra_entities
            } else {
                &self.entities
            };
            let Some(ent) = list.get(cursor) else {
                if in_extras {
                    if let Some(resume) = resume_entity_cursor.take() {
                        in_extras = false;
                        cursor = resume;
                        continue;
                    }
                }
                break;
            };
            let key = (in_extras, ent.common.offset);
            if !visited.insert(key) {
                if in_extras {
                    if let Some(resume) = resume_entity_cursor.take() {
                        in_extras = false;
                        cursor = resume;
                        continue;
                    }
                }
                break;
            }
            if let LegacyEntityKind::Jump { target } = ent.kind {
                if (target & 0x8000_0000) != 0 {
                    let rel = target & 0x3FFF_FFFF;
                    if let Some(&next_idx) = ext_by_rel.get(&rel) {
                        if !in_extras {
                            resume_entity_cursor = cursor.checked_add(1);
                        }
                        in_extras = true;
                        cursor = next_idx;
                        continue;
                    }
                } else if let Some(&next_idx) = ent_by_off.get(&target) {
                    resume_entity_cursor = None;
                    in_extras = false;
                    cursor = next_idx;
                    continue;
                } else if let Some(&next_idx) = ext_by_abs.get(&target) {
                    if !in_extras {
                        resume_entity_cursor = cursor.checked_add(1);
                    }
                    in_extras = true;
                    cursor = next_idx;
                    continue;
                }
                let Some(next) = cursor.checked_add(1) else {
                    break;
                };
                cursor = next;
                continue;
            }
            out.push(ent);
            let Some(next) = cursor.checked_add(1) else {
                break;
            };
            cursor = next;
        }

        // Append any extra entities not reached via JUMP so nothing is dropped silently.
        for ent in &self.extra_entities {
            if !matches!(ent.kind, LegacyEntityKind::Jump { .. })
                && visited.insert((true, ent.common.offset))
            {
                out.push(ent);
            }
        }
        out
    }
}

/// Lightweight structural probe for `detect()`.
pub(crate) fn probe_version(prefix: View<'_>) -> Option<LegacyVersion> {
    const LEGACY_EARLY_VARS_END: usize = LEGACY_EARLY_VARS_OFFSET + 0x100;
    let window = prefix.window();
    if window.len() < 12 {
        return None;
    }
    let tag: [u8; 6] = window.get(..6)?.try_into().ok()?;
    let version = LegacyVersion::from_tag(tag)?;
    let zeros = window.get(6..11)?;
    if zeros != [0, 0, 0, 0, 0] {
        return None;
    }
    if !version.has_table_directory() {
        // Early R1.1..R1.4 files store dwg_size at 0x24 and num_entities at 0x28.
        if window.len() < 0x2A || window.get(11).copied()? != 0 {
            return None;
        }
        let dwg_size = View::u32_le_at(window, 0x24).map(index_from_u32)?;
        if dwg_size < LEGACY_EARLY_VARS_END || dwg_size > window.len() {
            return None;
        }
        return Some(version);
    }
    if !probe_table_dir_looks_valid(window, window.len()) {
        return None;
    }
    Some(version)
}

/// Parses an entire pre-R13 DWG file from `root`.
pub(crate) fn parse_legacy(root: View<'_>, work: &WorkBudget) -> Option<LegacyDocument> {
    let window = root.window();
    let tag: [u8; 6] = window.get(..6)?.try_into().ok()?;
    let version = LegacyVersion::from_tag(tag)?;

    let parsed_hdr = parse_header(root, version)?;
    let mut warnings = parsed_hdr.warnings;
    let header = parsed_hdr.header;
    let vars = parsed_hdr.vars;
    let table_locators = parsed_hdr.table_locators;

    let tables = if version.has_table_directory() {
        parse_tables(root, &header, &table_locators, work, &mut warnings)
    } else {
        LegacyTables::default()
    };

    let ent_size = header.entities_end.checked_sub(header.entities_start)?;
    let entities = parse_entity_section(
        root,
        &header,
        LegacySectionSpan {
            section: LegacyEntitySection::Entities,
            start: header.entities_start,
            size: ent_size,
            num_entities_hint: vars.num_entities,
        },
        work,
        &mut warnings,
    );
    let block_entities = parse_entity_section(
        root,
        &header,
        LegacySectionSpan {
            section: LegacyEntitySection::Blocks,
            start: header.blocks_start,
            size: header.blocks_size,
            num_entities_hint: None,
        },
        work,
        &mut warnings,
    );
    let extra_entities = parse_entity_section(
        root,
        &header,
        LegacySectionSpan {
            section: LegacyEntitySection::Extras,
            start: header.extras_start,
            size: header.extras_size,
            num_entities_hint: None,
        },
        work,
        &mut warnings,
    );

    let _aux_header = parse_aux_header(root, &header, &table_locators, &mut warnings);
    let resolved_block_names = resolve_anonymous_block_names(&header, &tables, &block_entities);

    Some(LegacyDocument {
        header,
        vars,
        tables,
        entities,
        block_entities,
        extra_entities,
        header_crc_ok: parsed_hdr.header_crc_ok,
        entities_sentinel_ok: parsed_hdr.entities_sentinel_ok,
        resolved_block_names,
        warnings,
    })
}

/// Resolves unique names for anonymous pre-R13 blocks (`*D`, `*X`, `*U`, ...).
///
/// Pre-R13 `BLOCK` table headers store the bare two-character prefix while the
/// corresponding `BLOCK` entity inside the `BLOCKS` section stores the numbered
/// name (for example `*D0`, `*D1`). Entries without a numbered `BLOCK` entity
/// receive sequential numbers past the highest number seen for that prefix.
fn resolve_anonymous_block_names(
    header: &LegacyFileHeader,
    tables: &LegacyTables,
    block_entities: &[LegacyEntity],
) -> BTreeMap<u16, String> {
    let mut by_rel_offset: BTreeMap<u32, &str> = BTreeMap::new();
    for entity in block_entities {
        if let LegacyEntityKind::Block {
            name: Some(name), ..
        } = &entity.kind
        {
            if let Some(rel) = entity.common.offset.checked_sub(header.blocks_start) {
                by_rel_offset.insert(rel, name.as_str());
            }
        }
    }

    let mut max_per_letter = [0_u64; 26];
    let mut update_max = |name: &str| {
        if let Some((letter_idx, num)) = parse_numbered_anon(name) {
            if num > max_per_letter[letter_idx] {
                max_per_letter[letter_idx] = num;
            }
        }
    };

    for blk in &tables.blocks {
        update_max(&blk.common.name);
        let rel = blk.block_offset_raw & 0x3FFF_FFFF;
        if let Some(ent_name) = by_rel_offset.get(&rel) {
            update_max(ent_name);
        }
    }

    let mut resolved = BTreeMap::new();
    for blk in &tables.blocks {
        let name = blk.common.name.as_str();
        let bytes = name.as_bytes();
        if bytes.len() == 2 && bytes[0] == b'*' && bytes[1].is_ascii_uppercase() {
            let letter = bytes[1];
            let Some(letter_off) = letter.checked_sub(b'A') else {
                continue;
            };
            let letter_idx = usize::from(letter_off);
            let rel = blk.block_offset_raw & 0x3FFF_FFFF;
            if let Some(ent_name) = by_rel_offset.get(&rel) {
                if let Some((ent_letter_idx, _)) = parse_numbered_anon(ent_name) {
                    if ent_letter_idx == letter_idx {
                        resolved.insert(blk.common.index, (*ent_name).to_owned());
                        continue;
                    }
                }
            }
            let Some(next) = max_per_letter[letter_idx].checked_add(1) else {
                continue;
            };
            max_per_letter[letter_idx] = next;
            resolved.insert(blk.common.index, format!("*{}{next}", char::from(letter)));
        } else {
            resolved.insert(blk.common.index, blk.common.name.clone());
        }
    }
    resolved
}

fn parse_numbered_anon(name: &str) -> Option<(usize, u64)> {
    let bytes = name.as_bytes();
    if bytes.len() < 3 || bytes[0] != b'*' || !bytes[1].is_ascii_uppercase() {
        return None;
    }
    let digits = name.get(2..)?;
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num = digits.parse::<u64>().ok()?;
    Some((usize::from(bytes[1].checked_sub(b'A')?), num))
}

#[cfg(test)]
pub(crate) mod tests;

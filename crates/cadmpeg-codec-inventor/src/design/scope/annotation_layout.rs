// SPDX-License-Identifier: Apache-2.0
//! Detached annotation-layout parameter tables in `PmDc` segments.
//!
//! Some documents with 3D annotations retain a `PmDcParameterTable` with
//! `flags == 0x20`, null `context`, null `next`, and a 52-byte suffix whose
//! parameters are referenced only by unreferenced dimension-layout sub-records.
//! These parameters are not model parameters and are kept native without
//! reporting `parameter.scope-unresolved`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::View;

use super::{ParameterScope, ParameterScopes, PmDcParameterTable};
use crate::design::is_parameter_support_type;
use crate::rse::{RseInventory, SegmentKind};

const STYLE_HOLDER_TYPE: [u8; 16] = [
    0xb0, 0x38, 0xb9, 0x99, 0xd2, 0x11, 0xc3, 0x5b, 0x60, 0x00, 0xb3, 0x85, 0x6c, 0x23, 0x87, 0xb0,
];
const LINEAR_LAYOUT_TYPE: [u8; 16] = [
    0x23, 0xd0, 0xd3, 0xe1, 0xd2, 0x11, 0x7b, 0x5d, 0x60, 0x00, 0x14, 0x88, 0x28, 0x26, 0xef, 0xb0,
];
const DIAMETER_LAYOUT_TYPE: [u8; 16] = [
    0x30, 0x3e, 0x4a, 0x7f, 0xd2, 0x11, 0xd6, 0x5e, 0x60, 0x00, 0xb3, 0x85, 0x6c, 0x23, 0x87, 0xb0,
];
const ANGULAR_LAYOUT_TYPE: [u8; 16] = [
    0x92, 0x1f, 0x10, 0xae, 0xd2, 0x11, 0x02, 0x5f, 0x60, 0x00, 0xb3, 0x85, 0x6c, 0x23, 0x87, 0xb0,
];

const LAYOUT_TABLE_FLAGS: u32 = 0x20;
const LAYOUT_TABLE_SUFFIX_LEN: u32 = 52;
const STYLE_HOLDER_FLAGS: u32 = 0x200;
const QUALIFIED_BIT: u32 = 0x8000_0000;
const INDEX_MASK: u32 = 0x7fff_ffff;
const LIST_MARKER_U32_HEADER: u32 = 0x3000_0006;
const LIST_MARKER_REFS_HEADER: u32 = 0x3000_0002;

#[derive(Clone, Copy)]
struct VersionOffsets {
    style_holder_len: usize,
    has_flags_extension: bool,
    context_offset: usize,
    param_offset: usize,
    layout_style_offset: usize,
}

const fn version_offsets(version: u8) -> Option<VersionOffsets> {
    match version {
        25 => Some(VersionOffsets {
            style_holder_len: 222,
            has_flags_extension: false,
            context_offset: 14,
            param_offset: 194,
            layout_style_offset: 34,
        }),
        28 => Some(VersionOffsets {
            style_holder_len: 226,
            has_flags_extension: true,
            context_offset: 18,
            param_offset: 198,
            layout_style_offset: 38,
        }),
        _ => None,
    }
}

const fn is_layout_type(type_id: [u8; 16]) -> bool {
    matches!(
        type_id,
        LINEAR_LAYOUT_TYPE | DIAMETER_LAYOUT_TYPE | ANGULAR_LAYOUT_TYPE
    )
}

fn is_candidate(table: &PmDcParameterTable) -> bool {
    if version_offsets(table.save_version_major).is_none()
        || table.flags != LAYOUT_TABLE_FLAGS
        || table.flags_extension.unwrap_or(0) != 0
        || table.context.index() != 0
        || table.next.index() != 0
        || table.suffix_len != LAYOUT_TABLE_SUFFIX_LEN
        || table.names.is_empty()
        || table.members.references().len() != table.names.len()
    {
        return false;
    }
    let mut members = HashSet::new();
    for reference in table.members.references() {
        let Some(ordinal) = reference.record_ordinal() else {
            return false;
        };
        if !members.insert(ordinal) {
            return false;
        }
    }
    let mut named = HashSet::new();
    for entry in &table.names {
        let Some(ordinal) = entry.reference.record_ordinal() else {
            return false;
        };
        if !named.insert(ordinal) || !members.contains(&ordinal) {
            return false;
        }
    }
    true
}

fn suffix_matches(payload: &[u8], count: usize) -> bool {
    let Ok(count_u32) = u32::try_from(count) else {
        return false;
    };
    let Some(last_index) = count_u32.checked_add(1) else {
        return false;
    };
    let Some(suffix) = payload
        .len()
        .checked_sub(52)
        .and_then(|start| payload.get(start..))
    else {
        return false;
    };
    let expected = [
        0,
        0,
        0,
        last_index,
        1,
        LIST_MARKER_U32_HEADER,
        0,
        LIST_MARKER_U32_HEADER,
        0,
        0,
        LIST_MARKER_REFS_HEADER,
        0,
        0,
    ];
    expected.iter().enumerate().all(|(index, value)| {
        index
            .checked_mul(4)
            .and_then(|offset| View::u32_le_at(suffix, offset))
            == Some(*value)
    })
}

fn qualified_target(bytes: &[u8], offset: usize) -> Option<u32> {
    let word = View::u32_le_at(bytes, offset)?;
    if word & QUALIFIED_BIT == 0 {
        return None;
    }
    (word & INDEX_MASK).checked_sub(1)
}

fn scan_qualified_refs(bytes: &[u8], mut visit: impl FnMut(usize, u32)) {
    let Some(limit) = bytes.len().checked_sub(3) else {
        return;
    };
    for offset in 0..limit {
        if let Some(target) = qualified_target(bytes, offset) {
            visit(offset, target);
        }
    }
}

fn valid_style_holder_header(bytes: &[u8], offsets: VersionOffsets) -> bool {
    bytes.len() == offsets.style_holder_len
        && View::u32_le_at(bytes, 6) == Some(0)
        && View::u32_le_at(bytes, 10) == Some(STYLE_HOLDER_FLAGS)
        && (!offsets.has_flags_extension || View::u32_le_at(bytes, 14) == Some(0))
        && View::u32_le_at(bytes, offsets.context_offset) == Some(0)
}

#[derive(Clone, Copy)]
struct RawRecord<'a> {
    ordinal: u32,
    type_id: [u8; 16],
    bytes: &'a [u8],
}

fn is_detached_layout_table(
    table: &PmDcParameterTable,
    offsets: VersionOffsets,
    records: &[RawRecord<'_>],
    by_ordinal: &HashMap<u32, RawRecord<'_>>,
) -> bool {
    let table_ordinal = table.identity.record_ordinal;
    let Some(table_record) = by_ordinal.get(&table_ordinal) else {
        return false;
    };
    if !suffix_matches(table_record.bytes, table.names.len()) {
        return false;
    }
    let params: HashSet<u32> = table
        .names
        .iter()
        .filter_map(|entry| entry.reference.record_ordinal())
        .collect();
    // Collect style-holder records that target a parameter of this table.
    let mut style_holders = HashSet::new();
    for record in records {
        if record.type_id != STYLE_HOLDER_TYPE || record.bytes.len() != offsets.style_holder_len {
            continue;
        }
        let Some(target) = qualified_target(record.bytes, offsets.param_offset) else {
            continue;
        };
        if !params.contains(&target) {
            continue;
        }
        if !valid_style_holder_header(record.bytes, offsets) {
            return false;
        }
        style_holders.insert(record.ordinal);
    }
    if style_holders.is_empty() {
        return false;
    }
    // Check that no other qualified reference targets the table or its parameters.
    for record in records {
        if record.ordinal == table_ordinal || params.contains(&record.ordinal) {
            continue;
        }
        let is_support = is_parameter_support_type(record.type_id);
        let is_holder = style_holders.contains(&record.ordinal);
        let mut rejected = false;
        scan_qualified_refs(record.bytes, |offset, target| {
            if target == table_ordinal
                || (params.contains(&target)
                    && !is_support
                    && !(is_holder && offset == offsets.param_offset))
            {
                rejected = true;
            }
        });
        if rejected {
            return false;
        }
    }
    // Each style holder must have exactly one qualified referrer: a layout record
    // referencing it at `layout_style_offset`.
    let mut holder_referrers: HashMap<u32, usize> = HashMap::new();
    let mut layouts = HashSet::new();
    for record in records {
        if style_holders.contains(&record.ordinal) {
            continue;
        }
        let mut rejected = false;
        scan_qualified_refs(record.bytes, |offset, target| {
            if !style_holders.contains(&target) {
                return;
            }
            if !is_layout_type(record.type_id) || offset != offsets.layout_style_offset {
                rejected = true;
                return;
            }
            let entry = holder_referrers.entry(target).or_insert(0_usize);
            let Some(next) = entry.checked_add(1) else {
                rejected = true;
                return;
            };
            *entry = next;
            layouts.insert(record.ordinal);
        });
        if rejected {
            return false;
        }
    }
    if layouts.len() != style_holders.len()
        || style_holders
            .iter()
            .any(|holder| holder_referrers.get(holder).copied() != Some(1))
    {
        return false;
    }
    // None of the layout records may have any qualified referrer in the segment.
    for record in records {
        if layouts.contains(&record.ordinal) || style_holders.contains(&record.ordinal) {
            continue;
        }
        let mut referenced = false;
        scan_qualified_refs(record.bytes, |_, target| {
            if layouts.contains(&target) {
                referenced = true;
            }
        });
        if referenced {
            return false;
        }
    }
    true
}

pub(crate) fn resolve(
    rse: &RseInventory<'_>,
    tables: &[PmDcParameterTable],
    scopes: &mut ParameterScopes,
) {
    let mut candidates: HashMap<&str, Vec<&PmDcParameterTable>> = HashMap::new();
    for table in tables {
        let token = table.identity.segment_token.as_str();
        if scopes.has_table(token, table.identity.record_ordinal) || !is_candidate(table) {
            continue;
        }
        candidates.entry(token).or_default().push(table);
    }
    if candidates.is_empty() {
        return;
    }
    for (segment, version, table) in rse.readable_tables(&[SegmentKind::PmDc]) {
        let token = segment.pair.token.as_str();
        let Some(segment_candidates) = candidates.get(token) else {
            continue;
        };
        let Some(offsets) = version_offsets(version) else {
            continue;
        };
        let raw: Vec<RawRecord<'_>> = table
            .records
            .iter()
            .map(|record| RawRecord {
                ordinal: record.ordinal,
                type_id: record.type_id,
                bytes: record.payload.window(),
            })
            .collect();
        let by_ordinal: HashMap<u32, RawRecord<'_>> = raw
            .iter()
            .copied()
            .map(|record| (record.ordinal, record))
            .collect();
        for candidate in segment_candidates {
            if candidate.save_version_major != version {
                continue;
            }
            if is_detached_layout_table(candidate, offsets, &raw, &by_ordinal) {
                scopes.insert(
                    token,
                    candidate.identity.record_ordinal,
                    ParameterScope::AnnotationLayout,
                    &candidate.names,
                    false,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::scope::{parse_parameter_table, PARAMETER_TABLE_TYPE};
    use crate::test_support::located;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    fn table_bytes(
        version: u8,
        flags: u32,
        context: u32,
        next: u32,
        count: usize,
        bad_suffix: bool,
    ) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0u32.to_le_bytes()); // header_value
        bytes.extend_from_slice(&1u16.to_le_bytes()); // header_id
        bytes.extend_from_slice(&next.to_le_bytes());
        bytes.extend_from_slice(&flags.to_le_bytes());
        if version >= 28 {
            bytes.extend_from_slice(&0u32.to_le_bytes()); // flags_extension
        }
        bytes.extend_from_slice(&context.to_le_bytes());
        // members: type-2 list
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&0x3000u16.to_le_bytes());
        bytes.extend_from_slice(&u32::try_from(count).expect("count").to_le_bytes());
        if count > 0 {
            bytes.extend_from_slice(&u32::try_from(count).expect("count").to_le_bytes());
            bytes.extend_from_slice(&0u32.to_le_bytes());
        }
        for i in 0..count {
            let packed = QUALIFIED_BIT | (u32::try_from(100 + i).expect("ord") + 1);
            bytes.extend_from_slice(&packed.to_le_bytes());
        }
        // names: type-6 list
        bytes.extend_from_slice(&6u16.to_le_bytes());
        bytes.extend_from_slice(&0x3000u16.to_le_bytes());
        bytes.extend_from_slice(&u32::try_from(count).expect("count").to_le_bytes());
        if count > 0 {
            bytes.extend_from_slice(&0u32.to_le_bytes());
            bytes.extend_from_slice(&0u32.to_le_bytes());
        }
        for i in 0..count {
            let name = format!("d{i}");
            bytes.extend_from_slice(&u32::try_from(name.len()).expect("len").to_le_bytes());
            for ch in name.encode_utf16() {
                bytes.extend_from_slice(&ch.to_le_bytes());
            }
            let packed = QUALIFIED_BIT | (u32::try_from(100 + i).expect("ord") + 1);
            bytes.extend_from_slice(&packed.to_le_bytes());
        }
        let last_index = u32::try_from(count + 1).expect("last_index");
        let words = [
            0,
            0,
            0,
            if bad_suffix {
                last_index + 1
            } else {
                last_index
            },
            1,
            LIST_MARKER_U32_HEADER,
            0,
            LIST_MARKER_U32_HEADER,
            0,
            0,
            LIST_MARKER_REFS_HEADER,
            0,
            0,
        ];
        for word in words {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes
    }

    fn style_holder_bytes(version: u8, flags: u32, param_ordinal: u32) -> Vec<u8> {
        let offsets = version_offsets(version).expect("version");
        let mut bytes = vec![0u8; offsets.style_holder_len];
        bytes[10..14].copy_from_slice(&flags.to_le_bytes());
        let packed = QUALIFIED_BIT | (param_ordinal + 1);
        bytes[offsets.param_offset..offsets.param_offset + 4]
            .copy_from_slice(&packed.to_le_bytes());
        bytes
    }

    fn layout_bytes(version: u8, holder_ordinal: u32) -> Vec<u8> {
        let offsets = version_offsets(version).expect("version");
        let mut bytes = vec![0u8; offsets.layout_style_offset + 8];
        let packed = QUALIFIED_BIT | (holder_ordinal + 1);
        bytes[offsets.layout_style_offset..offsets.layout_style_offset + 4]
            .copy_from_slice(&packed.to_le_bytes());
        bytes
    }

    fn parse_table(version: u8, bytes: &[u8]) -> PmDcParameterTable {
        let arena = DecodeArena::new();
        let (ctx, view) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service())
            .expect("context");
        let payload = parse_parameter_table(&ctx, view, version).expect("parse");
        located(payload, PARAMETER_TABLE_TYPE, 50)
    }

    fn check(
        version: u8,
        count: usize,
        layout_type: [u8; 16],
        extra: &[(u32, [u8; 16], Vec<u8>)],
    ) -> bool {
        let bytes = table_bytes(version, LAYOUT_TABLE_FLAGS, 0, 0, count, false);
        let table = parse_table(version, &bytes);
        if !is_candidate(&table) {
            return false;
        }
        let offsets = version_offsets(version).expect("version");
        let mut holders = Vec::new();
        let mut layouts = Vec::new();
        for i in 0..count {
            let param_ord = u32::try_from(100 + i).expect("ord");
            let holder_ord = u32::try_from(200 + i).expect("ord");
            let layout_ord = u32::try_from(300 + i).expect("ord");
            holders.push((
                holder_ord,
                STYLE_HOLDER_TYPE,
                style_holder_bytes(version, STYLE_HOLDER_FLAGS, param_ord),
            ));
            layouts.push((layout_ord, layout_type, layout_bytes(version, holder_ord)));
        }
        let mut all_owned: Vec<(u32, [u8; 16], Vec<u8>)> = vec![(50, PARAMETER_TABLE_TYPE, bytes)];
        all_owned.extend(holders);
        all_owned.extend(layouts);
        all_owned.extend(extra.iter().cloned());
        let raw: Vec<RawRecord<'_>> = all_owned
            .iter()
            .map(|(ordinal, type_id, bytes)| RawRecord {
                ordinal: *ordinal,
                type_id: *type_id,
                bytes,
            })
            .collect();
        let by_ordinal: HashMap<u32, RawRecord<'_>> = raw
            .iter()
            .copied()
            .map(|record| (record.ordinal, record))
            .collect();
        is_detached_layout_table(&table, offsets, &raw, &by_ordinal)
    }

    #[test]
    fn admits_detached_annotation_layout_tables_across_versions_and_types() {
        for version in [25, 28] {
            for count in [2, 12] {
                for layout_type in [
                    LINEAR_LAYOUT_TYPE,
                    DIAMETER_LAYOUT_TYPE,
                    ANGULAR_LAYOUT_TYPE,
                ] {
                    assert!(check(version, count, layout_type, &[]));
                }
            }
            // A unit record referencing a parameter does not disqualify the table.
            let mut unit_bytes = vec![0u8; 16];
            unit_bytes[4..8].copy_from_slice(&(QUALIFIED_BIT | 0x0065).to_le_bytes());
            assert!(check(
                version,
                2,
                LINEAR_LAYOUT_TYPE,
                &[(400, crate::design::UNIT_TYPE, unit_bytes)]
            ));
        }
    }

    #[test]
    fn refuses_tables_failing_any_structural_or_isolation_check() {
        // Wrong flags / nonzero context / nonzero next / bad suffix / unsupported version.
        assert!(!is_candidate(&parse_table(
            25,
            &table_bytes(25, 0x100, 0, 0, 2, false)
        )));
        assert!(!is_candidate(&parse_table(
            25,
            &table_bytes(25, LAYOUT_TABLE_FLAGS, 1, 0, 2, false)
        )));
        assert!(!is_candidate(&parse_table(
            25,
            &table_bytes(25, LAYOUT_TABLE_FLAGS, 0, 1, 2, false)
        )));
        assert!(!is_candidate(&parse_table(
            23,
            &table_bytes(23, LAYOUT_TABLE_FLAGS, 0, 0, 2, false)
        )));
        let bad_suf = table_bytes(28, LAYOUT_TABLE_FLAGS, 0, 0, 2, true);
        let table = parse_table(28, &bad_suf);
        let offsets = version_offsets(28).expect("v28");
        let rec = RawRecord {
            ordinal: 50,
            type_id: PARAMETER_TABLE_TYPE,
            bytes: &bad_suf,
        };
        assert!(!is_detached_layout_table(
            &table,
            offsets,
            &[rec],
            &HashMap::from([(50, rec)])
        ));

        // Non-layout record with a qualified ref to a parameter, layout, or table.
        let mut ref_param = vec![0u8; 8];
        ref_param[0..4].copy_from_slice(&(QUALIFIED_BIT | 0x0065).to_le_bytes());
        assert!(!check(
            28,
            2,
            LINEAR_LAYOUT_TYPE,
            &[(400, [0xaa; 16], ref_param)]
        ));

        let mut ref_layout = vec![0u8; 8];
        ref_layout[0..4].copy_from_slice(&(QUALIFIED_BIT | 0x012d).to_le_bytes());
        assert!(!check(
            28,
            2,
            LINEAR_LAYOUT_TYPE,
            &[(401, [0xbb; 16], ref_layout)]
        ));

        let mut ref_table = vec![0u8; 8];
        ref_table[0..4].copy_from_slice(&(QUALIFIED_BIT | 0x0033).to_le_bytes());
        assert!(!check(
            28,
            2,
            LINEAR_LAYOUT_TYPE,
            &[(402, [0xcc; 16], ref_table)]
        ));

        // Wrong style-holder flags.
        let bytes = table_bytes(25, LAYOUT_TABLE_FLAGS, 0, 0, 2, false);
        let table = parse_table(25, &bytes);
        let offsets = version_offsets(25).expect("v25");
        let records_owned = [
            (50, PARAMETER_TABLE_TYPE, bytes),
            (200, STYLE_HOLDER_TYPE, style_holder_bytes(25, 0x100, 100)),
            (
                201,
                STYLE_HOLDER_TYPE,
                style_holder_bytes(25, STYLE_HOLDER_FLAGS, 101),
            ),
            (300, LINEAR_LAYOUT_TYPE, layout_bytes(25, 200)),
            (301, LINEAR_LAYOUT_TYPE, layout_bytes(25, 201)),
        ];
        let raw: Vec<RawRecord<'_>> = records_owned
            .iter()
            .map(|(ordinal, type_id, bytes)| RawRecord {
                ordinal: *ordinal,
                type_id: *type_id,
                bytes,
            })
            .collect();
        let by_ordinal: HashMap<u32, RawRecord<'_>> = raw
            .iter()
            .copied()
            .map(|record| (record.ordinal, record))
            .collect();
        assert!(!is_detached_layout_table(
            &table,
            offsets,
            &raw,
            &by_ordinal
        ));

        // External qualified reference to a style holder.
        let mut ref_holder = vec![0u8; 8];
        ref_holder[0..4].copy_from_slice(&(QUALIFIED_BIT | 0x00c9).to_le_bytes());
        assert!(!check(
            25,
            2,
            LINEAR_LAYOUT_TYPE,
            &[(403, [0xdd; 16], ref_holder)]
        ));

        // Two style holders pointing to the same parameter still require 1:1 layouts,
        // and a missing layout disqualifies the table.
        let bytes = table_bytes(28, LAYOUT_TABLE_FLAGS, 0, 0, 2, false);
        let table = parse_table(28, &bytes);
        let offsets = version_offsets(28).expect("v28");
        let records_owned = [
            (50, PARAMETER_TABLE_TYPE, bytes),
            (
                200,
                STYLE_HOLDER_TYPE,
                style_holder_bytes(28, STYLE_HOLDER_FLAGS, 100),
            ),
            (
                201,
                STYLE_HOLDER_TYPE,
                style_holder_bytes(28, STYLE_HOLDER_FLAGS, 101),
            ),
            (300, LINEAR_LAYOUT_TYPE, layout_bytes(28, 200)),
        ];
        let raw: Vec<RawRecord<'_>> = records_owned
            .iter()
            .map(|(ordinal, type_id, bytes)| RawRecord {
                ordinal: *ordinal,
                type_id: *type_id,
                bytes,
            })
            .collect();
        let by_ordinal: HashMap<u32, RawRecord<'_>> = raw
            .iter()
            .copied()
            .map(|record| (record.ordinal, record))
            .collect();
        assert!(!is_detached_layout_table(
            &table,
            offsets,
            &raw,
            &by_ordinal
        ));
    }
}

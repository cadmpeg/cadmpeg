// SPDX-License-Identifier: Apache-2.0
//! Current-entry dimensional tables for simple drilled-hole recipes.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::ops::Range;

use crate::container::ContainerScan;
use crate::feature::definitions::FeatureDimensionTable;
use crate::feature::entity::FeatureEntityTable;
use crate::feature::schema::SchemaClass;
use crate::psb;
use cadmpeg_core::decode::View;

use super::super::super::feature_history::dimensions::feature_dimension_table_complete;
use super::SimpleDrilledDimensionFamily;
use cadmpeg_core::decode::exactly_one;

const ARRAY: &[u8] = b"\xe0\x00feat_defs_911\0";
const NEXT_ARRAY: &[u8] = b"\xe0\x00feat_defs_";
const ENTRY_END: &[u8] = b"\xe3\x00\x00\xe2\x00\x18\xe5\xe2\x18\x18\x18";

fn first_entry(data: &[u8], at: usize) -> Option<(usize, u32, usize)> {
    let count_at = at.checked_add(3_usize)?;
    (data.get(at..count_at) == Some(&[0xf4, 0x06, 0xf8])).then_some(())?;
    let (_, after_count) = psb::compact_int(data, count_at)?;
    (data.get(after_count) == Some(&0xf7)).then_some(())?;
    let (_, after_class) = psb::reference_id(data, after_count.checked_add(1_usize)?).ok()?;
    let key_at = after_class.checked_add(4_usize)?;
    (data.get(after_class..key_at) == Some(&[0xfb, 0xe3, 0xf7, 0x03])).then_some(())?;
    let (key, end) = psb::compact_int(data, key_at)?;
    let after_marker = end.checked_add(2_usize)?;
    (data.get(end..after_marker) == Some(&[0xf6, 0x02])).then_some((key_at, key, after_marker))
}

fn entry_range(data: &[u8], key: u32, entry_limit: usize) -> Option<Range<usize>> {
    let array = cadmpeg_core::bytes::find(data, ARRAY).filter(|&first| {
        first
            .checked_add(1_usize)
            .is_some_and(|next| cadmpeg_core::bytes::find_from(data, ARRAY, next).is_none())
    })?;
    let after_name = array.checked_add(ARRAY.len())?;
    let end = cadmpeg_core::bytes::find_from(data, NEXT_ARRAY, after_name).unwrap_or(data.len());
    let data = &data[..end];
    let (first_at, first_key, first_end) = first_entry(data, after_name)?;
    let mut entries = vec![(first_at, first_key, first_end, true)];
    for at in first_end..data.len() {
        if data.get(at) != Some(&0xe3) {
            continue;
        }
        let Some((candidate, after)) = at
            .checked_add(1_usize)
            .and_then(|next| psb::compact_int(data, next))
        else {
            continue;
        };
        let Some(after_marker) = after.checked_add(2_usize) else {
            continue;
        };
        if data.get(after..after_marker) != Some(&[0xf6, 0x02]) {
            continue;
        }
        if entries.len() >= entry_limit {
            return None;
        }
        let preceding = &data[..at];
        let authenticated = preceding.ends_with(ENTRY_END)
            || preceding
                .strip_suffix(&[0xf4, 0x05])
                .is_some_and(|bytes| bytes.ends_with(ENTRY_END));
        entries.push((at, candidate, after_marker, authenticated));
    }
    let index = exactly_one(
        entries
            .iter()
            .enumerate()
            .filter_map(|(index, (_, candidate, _, _))| (*candidate == key).then_some(index)),
    )?;
    entries[index].3.then_some(())?;
    let end = index
        .checked_add(1_usize)
        .and_then(|next| entries.get(next))
        .map_or(data.len(), |entry| entry.0);
    let start = entries[index].2;
    let footer = cadmpeg_core::bytes::find_in(data, ENTRY_END, start, end).filter(|&first| {
        first
            .checked_add(1_usize)
            .is_some_and(|next| cadmpeg_core::bytes::find_in(data, ENTRY_END, next, end).is_none())
    })?;
    Some(start..footer.checked_add(ENTRY_END.len())?)
}

fn dimension_core_is_bounded(
    data: &[u8],
    range: &Range<usize>,
    row: &crate::feature::definitions::FeatureDimension,
) -> bool {
    let Some(end) = row
        .offset
        .checked_add(3)
        .and_then(|end| end.checked_add(row.value_body.len()))
        .and_then(|end| end.checked_add(row.auxiliary_body.len()))
        .filter(|end| row.offset >= range.start && *end <= range.end)
    else {
        return false;
    };
    let Some(mut view) = View::over_retained(data).child(row.offset, end) else {
        return false;
    };
    view.u8().map(u32::from) == Some(row.dimension_type)
        && view.take(row.value_body.len()) == Some(row.value_body.as_slice())
        && view.u8() == Some(row.direction_byte)
        && view.take(row.auxiliary_body.len()) == Some(row.auxiliary_body.as_slice())
        && view.u8().map(u32::from) == Some(row.external_id)
}

pub(in crate::decode::holes) fn current_entry_range(
    scan: &ContainerScan<'_>,
    feature_id: u32,
) -> Option<Range<usize>> {
    let definitions = exactly_one(
        scan.framing
            .sections
            .iter()
            .filter(|section| section.name() == "FeatDefs"),
    )?;
    let source = scan.framing.data.as_ref();
    let section = source.get(definitions.offset()..definitions.end())?;
    let local = entry_range(section, feature_id, scan.features.rows.len())?;
    Some(
        definitions.offset().checked_add(local.start)?
            ..definitions.offset().checked_add(local.end)?,
    )
}

pub(super) fn current_dimension_table<'a>(
    scan: &'a ContainerScan<'_>,
    recipe: &FeatureEntityTable,
    family: SimpleDrilledDimensionFamily,
) -> Option<&'a FeatureDimensionTable> {
    let all_features = exactly_one(
        scan.framing
            .sections
            .iter()
            .filter(|section| section.name() == "AllFeatur"),
    )?;
    let row = exactly_one(scan.features.rows.iter().filter(|row| {
        row.feature_id == recipe.feature_id
            && row.root_schema_class == Some(SchemaClass::Hole)
            && row.stream_offset == all_features.offset()
    }))?;
    (all_features.contains(recipe.offset)
        && recipe.offset >= row.body_offset
        && recipe.offset < row.body_offset.checked_add(row.body.len())?)
    .then_some(())?;
    let source = scan.framing.data.as_ref();
    let range = current_entry_range(scan, recipe.feature_id)?;
    let depth = family.depth_external_id();
    let mut tables = BTreeMap::new();
    for definition in &scan.features.definitions {
        if definition
            .identity
            .schema_id()
            .map(std::num::NonZeroU32::get)
            != Some(911)
            || !range.contains(&definition.offset)
            || definition
                .offset
                .checked_add(4_usize)
                .and_then(|end| source.get(definition.offset..end))
                != Some(b"\xe3S2D")
        {
            continue;
        }
        let Some(table) = definition.dimensions.as_ref() else {
            continue;
        };
        if !feature_dimension_table_complete(table)
            || table.rows.len() != 3
            || !range.contains(&table.offset)
            || ![(0, 2), (1, 10), (depth, 2)].into_iter().all(|(id, kind)| {
                table
                    .rows
                    .iter()
                    .filter(|row| row.external_id == id && row.dimension_type == kind)
                    .count()
                    == 1
            })
            || !table
                .rows
                .iter()
                .all(|row| dimension_core_is_bounded(source, &range, row))
        {
            continue;
        }
        match tables.entry(table.offset) {
            std::collections::btree_map::Entry::Occupied(entry) => {
                (*entry.get() == table).then_some(())?;
            }
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(table);
            }
        }
    }
    exactly_one(tables.into_values())
}

// SPDX-License-Identifier: Apache-2.0
//! Selection of the nested stream store.
//!
//! The store is the content of one stream of the outer directory. Its catalog
//! offset and its extent offsets count bytes of that logical stream. The file
//! can hold the stream in several extents.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::Cell;
use std::collections::HashSet;

use cadmpeg_core::bytes::find_from;
use cadmpeg_core::decode::{index_from_u32, View, WorkBudget};

use super::{parse_directory, parse_directory_region, Extent, InnerDir, DIR_MAGIC, OUTER_MAGIC};
use crate::layout::catalog_entry0_discriminator as catalog_entry0;
use crate::layout::inner_header as header;
use crate::wire::records::{image_ranges, stream_bytes, LogicalExtents};

const EMBEDDED_ENTRY0: u32 = 94;
const HEADER_FILL: [u8; 8] = [0xff; 8];
const STORE_HEAD_LEN: usize = header::LEN + HEADER_FILL.len();

pub(crate) fn select(data: &[u8], outer: Option<&InnerDir>) -> Option<InnerDir> {
    select_status(data, outer).0
}

pub(crate) fn select_status(data: &[u8], outer: Option<&InnerDir>) -> (Option<InnerDir>, bool) {
    if let Some(outer) = outer {
        let (found, bounded) = catalogued_store(data, outer);
        if found.is_some() {
            return (found, bounded);
        }
        return (first_exact_store(data), bounded);
    }
    (first_exact_store(data), false)
}

pub(super) fn stores<'a>(
    data: &'a [u8],
    outer: &'a InnerDir,
) -> impl Iterator<Item = InnerDir> + 'a {
    stores_within(data, outer, None)
}

fn stores_within<'a>(
    data: &'a [u8],
    outer: &'a InnerDir,
    bounded: Option<&'a Cell<bool>>,
) -> impl Iterator<Item = InnerDir> + 'a {
    let budget = WorkBudget::new(data.len());
    let mut seen = HashSet::new();
    outer.descriptors.iter().filter_map(move |descriptor| {
        let extents = descriptor.logical_extents(outer.inner, data.len())?;
        if !seen.insert(extents.clone()) {
            return None;
        }
        store_in_stream(data, &extents, &budget, bounded)
    })
}

fn catalogued_store(data: &[u8], outer: &InnerDir) -> (Option<InnerDir>, bool) {
    let bounded = Cell::new(false);
    let mut first = None;
    for store in stores_within(data, outer, Some(&bounded)) {
        if [super::STREAM_MAIN_DATA, super::STREAM_SURFACIC_REPS]
            .into_iter()
            .all(|name| {
                store
                    .descriptors
                    .iter()
                    .any(|descriptor| descriptor.name == name)
            })
        {
            return (Some(store), bounded.get());
        }
        first.get_or_insert(store);
    }
    (first, bounded.get())
}

fn store_in_stream(
    data: &[u8],
    extents: &LogicalExtents,
    budget: &WorkBudget,
    bounded: Option<&Cell<bool>>,
) -> Option<InnerDir> {
    let ranges = || extents.ranges.iter().cloned();
    let head = stream_bytes(data, ranges(), 0..STORE_HEAD_LEN)?;
    let (words, fill) = head.split_at(header::LEN);
    if !words.starts_with(OUTER_MAGIC) || fill != HEADER_FILL {
        return None;
    }
    let word = |at| View::u32_be_at(words, at).map(index_from_u32);
    let start = word(header::DIRECTORY_OFFSET_DELTA)?;
    let length = word(header::DIRECTORY_LENGTH)?;
    let end = start.checked_add(length)?;
    if !budget.charge_by(head.len()) || !budget.charge_by(length) {
        if let Some(bounded) = bounded {
            bounded.set(true);
        }
        return None;
    }
    let header_offset = extents.ranges.first()?.start;
    if extents.contiguous_range().is_some() {
        let catalog = header_offset.checked_add(start)?;
        return (entry0(data.get(catalog..)?) != Some(EMBEDDED_ENTRY0))
            .then(|| parse_directory_region(data, header_offset, catalog, length))
            .flatten();
    }
    let catalog = stream_bytes(data, ranges(), start..end)?;
    if entry0(&catalog) == Some(EMBEDDED_ENTRY0) {
        return None;
    }
    let mut store = parse_directory(&catalog, 0, extents.len())?;
    store.header_offset = header_offset;
    for stream in &mut store.descriptors {
        let mut placed = Vec::new();
        for extent in &stream.extents {
            for piece in image_ranges(ranges(), extent.range(0)?) {
                placed.push(Extent {
                    phys_off: u32::try_from(piece.start).ok()?,
                    phys_len: u32::try_from(piece.len()).ok()?,
                    trailing_word: extent.trailing_word,
                });
            }
        }
        stream.extents = placed;
    }
    Some(store)
}

fn first_exact_store(data: &[u8]) -> Option<InnerDir> {
    let store = find_from(data, OUTER_MAGIC, OUTER_MAGIC.len())?;
    let word = |delta: usize| View::u32_be_at(data, store.checked_add(delta)?).map(index_from_u32);
    let catalog = store.checked_add(word(header::DIRECTORY_OFFSET_DELTA)?)?;
    parse_directory_region(data, store, catalog, word(header::DIRECTORY_LENGTH)?)
}

fn entry0(catalog: &[u8]) -> Option<u32> {
    let at = catalog_entry0::ENTRY0;
    if !catalog.starts_with(DIR_MAGIC) || catalog.get(at) != Some(&0x01) {
        return None;
    }
    (View::u32_be_at(catalog, at.checked_add(5)?)? == 0)
        .then(|| View::u32_be_at(catalog, at.checked_add(1)?))
        .flatten()
}

#[cfg(test)]
mod tests;

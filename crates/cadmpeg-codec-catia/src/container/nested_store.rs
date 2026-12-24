// SPDX-License-Identifier: Apache-2.0
//! Selection of the nested stream store.
//!
//! The store is the content of one stream of the outer directory. Its catalog
//! offset and its extent offsets count bytes of that logical stream. The file
//! can hold the stream in several extents.

use std::collections::HashSet;
use std::ops::Range;

use cadmpeg_core::bytes::find_from;
use cadmpeg_core::decode::{index_from_u32, View, WorkBudget};

use super::{
    contiguous_descriptor_range, logical_extents, parse_directory, parse_directory_region,
    Descriptor, Extent, InnerDir, DIR_MAGIC, OUTER_MAGIC,
};
use crate::layout::catalog_entry0_discriminator as catalog_entry0;
use crate::layout::inner_header as header;

/// Entry-0 value of the catalog of an embedded document.
const EMBEDDED_ENTRY0: u32 = 94;
/// Fill bytes that follow the catalog words of a store header.
const HEADER_FILL: [u8; 8] = [0xff; 8];

/// The directory of the nested stream store.
///
/// A file without a store in a stream of its outer directory can still hold
/// one header whose catalog lies at the stated offset.
pub(crate) fn select(data: &[u8], outer: Option<&InnerDir>) -> Option<InnerDir> {
    outer
        .and_then(|outer| catalogued_store(data, outer))
        .or_else(|| first_exact_store(data))
}

/// The stores in the streams of the outer directory, in directory order.
/// Descriptors with equal extents give one store.
///
/// The streams of a file do not overlap. The headers and catalogs of their
/// stores are together not longer than the file, and that length limits the
/// bytes read.
pub(super) fn stores<'a>(
    data: &'a [u8],
    outer: &'a InnerDir,
) -> impl Iterator<Item = InnerDir> + 'a {
    let budget = WorkBudget::new(data.len());
    let mut seen = HashSet::new();
    outer.descriptors.iter().filter_map(move |descriptor| {
        let extents = logical_extents(descriptor, outer.inner)?;
        if !seen.insert(extents.clone()) {
            return None;
        }
        store_in_stream(data, outer, descriptor, &extents, &budget)
    })
}

/// The first store that catalogs both B-rep streams, or else the first store.
fn catalogued_store(data: &[u8], outer: &InnerDir) -> Option<InnerDir> {
    let mut first = None;
    for store in stores(data, outer) {
        if ["MainDataStream", "SurfacicReps"].into_iter().all(|name| {
            store
                .descriptors
                .iter()
                .any(|descriptor| descriptor.name == name)
        }) {
            return Some(store);
        }
        first.get_or_insert(store);
    }
    first
}

fn store_in_stream(
    data: &[u8],
    outer: &InnerDir,
    descriptor: &Descriptor,
    extents: &[(usize, Range<usize>)],
    budget: &WorkBudget,
) -> Option<InnerDir> {
    let head = logical_bytes(data, extents, 0..header::LEN + HEADER_FILL.len())?;
    let (words, fill) = head.split_at(header::LEN);
    if !words.starts_with(OUTER_MAGIC) || fill != HEADER_FILL {
        return None;
    }
    let word = |at| View::u32_be_at(words, at).map(index_from_u32);
    let start = word(header::DIRECTORY_OFFSET_DELTA)?;
    let end = start.checked_add(word(header::DIRECTORY_LENGTH)?)?;
    if !budget.charge_by(head.len()) || !budget.charge_by(end - start) {
        return None;
    }
    let header_offset = extents.first()?.1.start;
    if contiguous_descriptor_range(descriptor, outer.inner, data.len()).is_some() {
        let catalog = header_offset.checked_add(start)?;
        return (entry0(data.get(catalog..)?) != Some(EMBEDDED_ENTRY0))
            .then(|| parse_directory_region(data, header_offset, catalog, end - start))
            .flatten();
    }
    let catalog = logical_bytes(data, extents, start..end)?;
    if entry0(&catalog) == Some(EMBEDDED_ENTRY0) {
        return None;
    }
    let length = extents.last().map(|(at, extent)| at + extent.len())?;
    let mut store = parse_directory(&catalog, 0, length)?;
    store.header_offset = header_offset;
    for stream in &mut store.descriptors {
        let mut placed = Vec::new();
        for extent in &stream.extents {
            let start = index_from_u32(extent.phys_off);
            let end = start.checked_add(index_from_u32(extent.phys_len))?;
            for piece in file_ranges(extents, start..end) {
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

/// The file ranges that hold the stream bytes of `range`, in stream order.
fn file_ranges(
    extents: &[(usize, Range<usize>)],
    range: Range<usize>,
) -> impl Iterator<Item = Range<usize>> + '_ {
    extents.iter().filter_map(move |(before, extent)| {
        let start = range.start.max(*before);
        let end = range.end.min(before + extent.len());
        (start < end).then(|| extent.start + (start - before)..extent.start + (end - before))
    })
}

fn logical_bytes(
    data: &[u8],
    extents: &[(usize, Range<usize>)],
    range: Range<usize>,
) -> Option<Vec<u8>> {
    let length = range.end.checked_sub(range.start)?;
    if length > data.len() {
        return None;
    }
    let mut bytes = Vec::new();
    for piece in file_ranges(extents, range) {
        bytes.extend_from_slice(data.get(piece)?);
    }
    (bytes.len() == length).then_some(bytes)
}

fn first_exact_store(data: &[u8]) -> Option<InnerDir> {
    let store = find_from(data, OUTER_MAGIC, OUTER_MAGIC.len())?;
    let word = |delta: usize| View::u32_be_at(data, store.checked_add(delta)?).map(index_from_u32);
    let catalog = store.checked_add(word(header::DIRECTORY_OFFSET_DELTA)?)?;
    parse_directory_region(data, store, catalog, word(header::DIRECTORY_LENGTH)?)
}

/// The entry-0 value of a catalog.
fn entry0(catalog: &[u8]) -> Option<u32> {
    let at = catalog_entry0::ENTRY0;
    if !catalog.starts_with(DIR_MAGIC) || catalog.get(at) != Some(&0x01) {
        return None;
    }
    (View::u32_be_at(catalog, at + 5)? == 0)
        .then(|| View::u32_be_at(catalog, at + 1))
        .flatten()
}

#[cfg(test)]
mod tests;

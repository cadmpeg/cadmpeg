// SPDX-License-Identifier: Apache-2.0
//! Resolve declaration metadata to its explicitly named content stream.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use super::{Descriptor, InnerDir};
use crate::layout::{container_property_header as header, container_property_record as record};
use cadmpeg_core::decode::{bounded_len, index_from_u32, View};

use std::collections::BTreeMap;

const CONTENT_PREFIX: &str = "Cont_";

pub(super) struct DirectoryNames {
    directory: usize,
    preceding_ends: BTreeMap<usize, usize>,
}

impl DirectoryNames {
    pub(super) fn new(data: &[u8], outer: &InnerDir) -> Option<Self> {
        if outer.inner != 0 {
            return None;
        }
        let directory = index_from_u32(View::u32_be_at(
            data,
            crate::layout::outer_header::DIRECTORY_OFFSET,
        )?);
        let mut ends = BTreeMap::<usize, usize>::new();
        for descriptor in &outer.descriptors {
            let end = directory
                .checked_add(descriptor.desc_offset)?
                .checked_add(crate::layout::stream_descriptor_header::LEN)?
                .checked_add(
                    descriptor
                        .extents
                        .len()
                        .checked_mul(crate::layout::extent_struct::LEN)?,
                )?;
            ends.entry(descriptor.desc_offset)
                .and_modify(|previous| *previous = (*previous).max(end))
                .or_insert(end);
        }
        let mut previous = directory.checked_add(super::DIR_MAGIC.len())?;
        for end in ends.values_mut() {
            let current = *end;
            *end = previous;
            previous = previous.max(current);
        }
        Some(Self {
            directory,
            preceding_ends: ends,
        })
    }

    fn matches(&self, data: &[u8], descriptor: &Descriptor, name: &str) -> bool {
        if !name.bytes().all(|byte| byte.is_ascii_graphic()) {
            return false;
        }
        let Some(end) = self.directory.checked_add(descriptor.desc_offset) else {
            return false;
        };
        let Some(width) = name.len().checked_mul(2).and_then(|n| n.checked_add(2)) else {
            return false;
        };
        let Some(start) = width.checked_add(3).and_then(|span| end.checked_sub(span)) else {
            return false;
        };
        let Some(length) = View::u16_le_at(data, start) else {
            return false;
        };
        let Some(trailer_start) = end.checked_sub(3) else {
            return false;
        };
        if usize::from(length) != width || data.get(trailer_start..end) != Some(&[0, 0, 0]) {
            return false;
        }
        let Some(text_start) = start.checked_add(2) else {
            return false;
        };
        if !(data.get(text_start..trailer_start).is_some_and(|bytes| {
            bytes
                .chunks_exact(2)
                .zip(name.bytes())
                .all(|(pair, expected)| pair == [expected, 0])
        })) {
            return false;
        }
        self.preceding_ends
            .get(&descriptor.desc_offset)
            .is_some_and(|end| start >= *end)
    }
}

fn text_records(data: &[u8]) -> Option<Vec<&[u8]>> {
    if index_from_u32(View::u32_be_at(data, header::TOTAL_SIZE)?) != data.len() {
        return None;
    }
    let count = View::u32_be_at(data, header::COUNT)?;
    let count = bounded_len(
        u64::from(count),
        record::LEN,
        data.len().checked_sub(header::LEN)?,
    )?;
    let mut at = header::LEN;
    let mut texts = Vec::new();
    texts.try_reserve_exact(count).ok()?;
    for _ in 0..count {
        let size = index_from_u32(View::u32_be_at(data, at.checked_add(record::SIZE)?)?);
        let kind = View::u16_be_at(data, at.checked_add(record::VALUE_TYPE)?)?;
        let width = index_from_u32(View::u32_be_at(data, at.checked_add(record::VALUE_BYTES)?)?);
        if size != record::LEN.checked_add(width)?
            || kind != 2
            || width < 2
            || !width.is_multiple_of(2)
        {
            return None;
        }
        let end = at.checked_add(size)?;
        let value = data.get(at.checked_add(record::LEN)?..end)?;
        let (text, nul) = value.split_at(width.checked_sub(2)?);
        if nul != [0, 0] {
            return None;
        }
        texts.push(text);
        at = end;
    }
    (at == data.len()).then_some(texts)
}

fn is_property(text: &[u8], name: &str) -> bool {
    let units = std::iter::once(3u16).chain(name.encode_utf16());
    text.iter().copied().eq(units.flat_map(u16::to_be_bytes))
}

fn printable_name(text: &[u8]) -> Option<String> {
    (!text.is_empty()
        && text
            .chunks_exact(2)
            .all(|pair| matches!(pair, [0, byte] if byte.is_ascii_graphic())))
    .then(|| {
        text.chunks_exact(2)
            .filter_map(|pair| match pair {
                [0, byte] => Some(char::from(*byte)),
                _ => None,
            })
            .collect()
    })
}

fn content_name(data: &[u8], uuid_name: &str) -> Option<String> {
    let own = format!("{CONTENT_PREFIX}{uuid_name}");
    let (mut storages, mut sets, mut contents) = (0_usize, 0_usize, 0_usize);
    for text in text_records(data)? {
        if is_property(text, "CATStorageProperty") {
            storages = storages.checked_add(1)?;
        } else if is_property(text, "CATPropertySets") {
            sets = sets.checked_add(1)?;
        } else {
            let name = printable_name(text)?;
            name.strip_prefix(CONTENT_PREFIX)
                .filter(|identifier| !identifier.is_empty())?;
            contents = contents.checked_add(usize::from(name == own))?;
        }
    }
    (storages == 1 && sets <= 1 && contents == 1).then_some(own)
}

pub(super) fn resolve(
    data: &[u8],
    outer: &InnerDir,
    names: &DirectoryNames,
    uuid_name: &str,
) -> Option<String> {
    let mut metadata = outer
        .descriptors
        .iter()
        .filter(|descriptor| names.matches(data, descriptor, uuid_name));
    let descriptor = metadata.next()?;
    if metadata.next().is_some() {
        return None;
    }
    let range = descriptor
        .logical_extents(outer.inner, data.len())?
        .contiguous_range()?;
    let target = content_name(data.get(range)?, uuid_name)?;
    let mut streams = outer
        .descriptors
        .iter()
        .filter(|descriptor| names.matches(data, descriptor, &target));
    let content = streams.next()?;
    if streams.next().is_some() || content.desc_offset == descriptor.desc_offset {
        return None;
    }
    Some(content.name.clone())
}

#[cfg(test)]
mod tests;

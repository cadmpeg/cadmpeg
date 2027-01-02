// SPDX-License-Identifier: Apache-2.0
//! The other parts to whose sections the link rows of a part lead
//! (`siemens_nx.md` §9.1).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::index_from_u32;

use super::{extref_entries, extref_strings, is_part_name, parse_extref_record_index};

/// The ID slots of an entry.
type Slots = [u32; 4];

/// The external references of a part. The strings are read once, and the
/// entries of a record once when a row leads to them.
pub(crate) struct LinkedParts<'a> {
    strings: Vec<LinkedString<'a>>,
    /// The bytes of each record, by its ID.
    records: BTreeMap<u32, &'a [u8]>,
    entries: BTreeMap<u32, Option<Vec<Slots>>>,
}

struct LinkedString<'a> {
    text: &'a str,
    /// The place of the first string with this text.
    first: usize,
    names_part: bool,
}

/// A part file, by the places of its name and of its directory. Equal texts
/// have one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct LinkedPart {
    name: usize,
    directory: Option<usize>,
}

impl<'a> LinkedParts<'a> {
    pub(super) fn read(payload: &'a [u8]) -> Option<Self> {
        let mut places = BTreeMap::new();
        let (_, texts) = extref_strings(payload)?;
        let strings = texts
            .into_iter()
            .enumerate()
            .map(|(place, (_, text))| LinkedString {
                text,
                first: *places.entry(text).or_insert(place),
                names_part: is_part_name(text),
            })
            .collect();
        let records = parse_extref_record_index(payload)?
            .into_iter()
            .map(|record| {
                let end = record.offset.checked_add(record.byte_len)?;
                Some((record.record_id, payload.get(record.offset..end)?))
            })
            .collect::<Option<_>>()?;
        Some(Self {
            strings,
            records,
            entries: BTreeMap::new(),
        })
    }

    /// The part to whose section a link row of the segment `segment` leads.
    /// Rows count the sections from one.
    pub(crate) fn part(&mut self, segment: u32, section: u8) -> Option<LinkedPart> {
        let records = &self.records;
        let entries = self
            .entries
            .entry(segment)
            .or_insert_with(|| extref_entries::record_entries(records.get(&segment)?))
            .as_ref()?;
        let [name, _, directory, _] = *entries.get(usize::from(section).checked_sub(1)?)?;
        let string = |place| self.strings.get(index_from_u32(place));
        // The first string is the name of the part itself.
        let name = string(name).filter(|named| name != 0 && named.names_part)?;
        Some(LinkedPart {
            name: name.first,
            directory: string(directory).map(|directory| directory.first),
        })
    }

    /// The file name of a part.
    pub(crate) fn name(&self, part: LinkedPart) -> Option<&'a str> {
        self.strings.get(part.name).map(|name| name.text)
    }

    /// The number of the records whose entries were read.
    #[cfg(test)]
    pub(crate) fn records_read(&self) -> usize {
        self.entries.len()
    }
}

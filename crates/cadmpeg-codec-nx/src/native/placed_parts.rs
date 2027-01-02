// SPDX-License-Identifier: Apache-2.0
//! The child part that the link of each assembly placement leads to
//! (`siemens_nx.md` §2.3).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use crate::container::linked_parts::{LinkedPart, LinkedParts};
use crate::container::{Container, EntryContent};
use crate::om::payload_sections::{LinkRows, PayloadSections};

use super::assembly_placement::AssemblyPlacement;

/// The parts that the placements of an assembly link to.
pub(super) struct PlacedParts<'a> {
    /// The file name of each part, in the order of the first placements. Two
    /// parts can have one name in two directories.
    names: Vec<&'a str>,
    /// The place in `names` of the part of each placement, or `None` where its
    /// link does not lead to a part.
    pub(super) placed: Vec<Option<usize>>,
}

impl<'a> PlacedParts<'a> {
    pub(super) fn read(container: &'a Container<'_>, placements: &[AssemblyPlacement]) -> Self {
        let mut names = Vec::new();
        let mut places = BTreeMap::<LinkedPart, usize>::new();
        let mut links = Links::read(container);
        let placed = placements
            .iter()
            .map(|placement| {
                let links = links.as_mut()?;
                let part = links.part_of(placement)?;
                if let Some(place) = places.get(&part) {
                    return Some(*place);
                }
                let place = names.len();
                names.push(links.parts.name(part)?);
                places.insert(part, place);
                Some(place)
            })
            .collect();
        Self { names, placed }
    }

    pub(super) fn name(&self, part: usize) -> Option<&'a str> {
        self.names.get(part).copied()
    }
}

struct Links<'a> {
    start: u64,
    sections: PayloadSections<'a>,
    /// The link rows of the segments that hold a placement.
    rows: BTreeMap<usize, Option<LinkRows>>,
    parts: LinkedParts<'a>,
}

impl<'a> Links<'a> {
    fn read(container: &'a Container<'_>) -> Option<Self> {
        let entry = crate::om::unique_candidate(
            container
                .entries
                .iter()
                .filter(|entry| entry.content() == EntryContent::PartPayload),
        )?;
        let (start, payload) = entry.payload_in(&container.data)?;
        Some(Self {
            start,
            sections: PayloadSections::read(payload)?,
            rows: BTreeMap::new(),
            parts: container.linked_parts()?,
        })
    }

    fn part_of(&mut self, placement: &AssemblyPlacement) -> Option<LinkedPart> {
        let at = placement.source_offset.checked_sub(self.start)?;
        let at = usize::try_from(at).ok()?;
        let frame = at..at.checked_add(placement.frame_len())?;
        let number = self.sections.segment_at(at)?;
        let sections = &self.sections;
        let rows = self
            .rows
            .entry(number)
            .or_insert_with(|| sections.link_rows(number))
            .as_ref()
            .filter(|rows| rows.holds(&frame))?;
        let linked = rows.row(placement.part_reference)?.section_kind;
        self.parts.part(rows.segment, linked)
    }
}

#[cfg(test)]
mod tests;

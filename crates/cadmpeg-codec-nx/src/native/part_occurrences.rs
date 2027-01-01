// SPDX-License-Identifier: Apache-2.0
//! The one section of a part payload that holds the occurrences.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;

use crate::container::{Container, EntryContent};
use crate::om::model_objects::{scan_om_sections, ExtLink};
use crate::om::occurrences::{declares_occurrences, occurrences, Occurrences};
use crate::om::section_frame::FramedSection;

pub(crate) struct PartOccurrences {
    pub(crate) stated: Occurrences,
    segment: Option<u32>,
}

impl PartOccurrences {
    /// `None` for a part without exactly one such section.
    pub(crate) fn read(container: &Container<'_>) -> Result<Option<Self>, CodecError> {
        let sections = container.om_sections()?;
        let Some((entry, section)) =
            crate::om::unique_candidate(sections.iter().filter(|(entry, section)| {
                entry.content() == EntryContent::PartPayload && declares_occurrences(&section.types)
            }))
        else {
            return Ok(None);
        };
        let Some((start, payload)) = entry.payload_in(&container.data) else {
            return Ok(None);
        };
        let place = crate::om::checked_relocate(start, section.offset);
        let framed = scan_om_sections(payload, start)
            .into_iter()
            .find(|span| Some(span.file_offset) == place)
            .and_then(FramedSection::parse);
        let segment = crate::om::color::segments(payload).and_then(|segments| {
            crate::om::unique_candidate(
                segments
                    .into_iter()
                    .filter(|(_, segment)| segment.offset == section.offset),
            )
        });
        Ok(Some(Self {
            stated: occurrences(framed.as_ref(), &section.types),
            segment: segment.map(|(id, _)| id),
        }))
    }

    /// The name of the other part that holds the object of a link row.
    pub(crate) fn part_of(&self, container: &Container<'_>, row: ExtLink) -> Option<String> {
        container.linked_part(self.segment?, row.section_kind)
    }
}

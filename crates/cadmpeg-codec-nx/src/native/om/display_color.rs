// SPDX-License-Identifier: Apache-2.0
//! Display colors preceding complete linked or target-index row frames.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{rmfastload_target_object_id, PartColorDefinition, RmFastLoadObjectId};
use crate::container::Container;
use crate::loss::NxLossCode;
use crate::om::color::PaletteIndex;
use crate::om::column_row::{scan, LinkedRow, TargetRow};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use serde::{Deserialize, Serialize};

mod borrowed_wires;
mod wire;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "wire::EncodingWire")]
pub(in crate::native) enum RmDisplayColorAssignmentEncoding {
    Linked(LinkedRow<(), u64>),
    Target(TargetRow<(), u64>),
}

impl RmDisplayColorAssignmentEncoding {
    fn offset(&self) -> u64 {
        match self {
            Self::Linked(row) => row.offset(),
            Self::Target(row) => row.offset(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::native) struct DisplayColorFrame {
    encoding: RmDisplayColorAssignmentEncoding,
    color_index: PaletteIndex,
    offset: u64,
}

impl DisplayColorFrame {
    pub(in crate::native) fn new(
        encoding: RmDisplayColorAssignmentEncoding,
        color_index: PaletteIndex,
    ) -> Option<Self> {
        let color_len = u64::from(color_index.display_byte_len());
        let prefix_len = color_len.checked_add(cadmpeg_core::decode::u64_from_index(
            crate::om::column_row::ROW_SUFFIX.len(),
        ))?;
        encoding.offset().checked_sub(prefix_len)?;
        let offset = encoding.offset().checked_sub(color_len)?;
        Some(Self {
            encoding,
            color_index,
            offset,
        })
    }
    pub(in crate::native) fn offset(&self) -> u64 {
        self.offset
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "wire::RmDisplayColorAssignmentWire")]
pub(in crate::native) struct RmDisplayColorAssignment {
    pub(in crate::native) id: String,
    pub(in crate::native) ordinal: u32,
    pub(in crate::native) frame: DisplayColorFrame,
    pub(in crate::native) target_object_id: Option<String>,
    pub(in crate::native) color_definition: String,
    pub(in crate::native) source_entry: String,
}

fn push_assignment(
    assignments: &mut Vec<RmDisplayColorAssignment>,
    frame: DisplayColorFrame,
    target_object_id: Option<String>,
    color_definition: &str,
    source_entry: &str,
) {
    assignments.push(RmDisplayColorAssignment {
        id: String::new(),
        ordinal: 0,
        frame,
        target_object_id,
        color_definition: color_definition.to_owned(),
        source_entry: source_entry.to_owned(),
    });
}

fn finalize_assignments(
    assignments: Vec<RmDisplayColorAssignment>,
) -> Result<Vec<RmDisplayColorAssignment>, CodecError> {
    super::finalize_rm_records(
        assignments,
        |assignment| assignment.frame.offset(),
        "nx:rm-display-color-assignments:assignment#",
        "NX display color ordinal overflows u32",
        |assignment, ordinal, id| {
            assignment.ordinal = ordinal;
            assignment.id = id;
        },
    )
}

pub(in crate::native) fn rm_display_color_assignments(
    container: &Container,
    color_definitions: &[PartColorDefinition],
    object_ids: &[RmFastLoadObjectId],
    losses: &mut Vec<LossNote>,
) -> Result<Vec<RmDisplayColorAssignment>, CodecError> {
    let mut assignments = Vec::new();
    let mut missing_or_ambiguous = 0_usize;
    let mut invalid_encoding = 0_usize;
    for (entry, section) in container
        .om_sections()?
        .into_iter()
        .filter(|(entry, _)| entry.name == "/Root/FastLoad/RMFastLoad")
    {
        let Some(record_area) = section.record_area else {
            continue;
        };
        let record_area_offset = record_area.offset;
        let record_area = record_area.bytes;
        let source_base = entry
            .file_span()
            .map_or(0, |(offset, _)| offset)
            .checked_add(cadmpeg_core::decode::u64_from_index(record_area_offset))
            .ok_or_else(|| CodecError::malformed("NX display color source base overflows"))?;
        let linked = scan::linked_rows(record_area).into_iter().map(|row| {
            let at = (row.offset(), row.target_index().atom.value());
            let row = row.into_absolute(source_base);
            (at, row.map(RmDisplayColorAssignmentEncoding::Linked))
        });
        let target = scan::target_rows(record_area).into_iter().map(|row| {
            let at = (row.offset(), row.target_index().atom.value());
            let row = row.into_absolute(source_base);
            (at, row.map(RmDisplayColorAssignmentEncoding::Target))
        });
        for ((row_offset, target_index), encoding) in linked.chain(target) {
            let Some(color) = scan::preceding_color(record_area, row_offset) else {
                continue;
            };
            let Some(definition) = crate::om::unique_candidate(
                color_definitions
                    .iter()
                    .filter(|definition| definition.color_index == color),
            ) else {
                missing_or_ambiguous = missing_or_ambiguous
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("NX display color count overflows"))?;
                continue;
            };
            let Some(frame) = encoding.and_then(|encoding| DisplayColorFrame::new(encoding, color))
            else {
                invalid_encoding = invalid_encoding
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("NX display color count overflows"))?;
                continue;
            };
            push_assignment(
                &mut assignments,
                frame,
                rmfastload_target_object_id(object_ids, target_index),
                &definition.id,
                &entry.name,
            );
        }
    }
    if missing_or_ambiguous != 0 {
        losses.push(NxLossCode::DisplayColorUnresolved.note(format!(
            "{missing_or_ambiguous} RMFastLoad display-color row(s) reference a missing or ambiguous palette definition and were dropped."
        )));
    }
    if invalid_encoding != 0 {
        losses.push(NxLossCode::DisplayColorUnresolved.note(format!(
            "{invalid_encoding} RMFastLoad display-color row(s) have an unrepresentable source offset or frame and were dropped."
        )));
    }
    finalize_assignments(assignments)
}

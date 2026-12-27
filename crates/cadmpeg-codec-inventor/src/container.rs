// SPDX-License-Identifier: Apache-2.0
//! The Inventor compound container and the streams that it opens.

use cadmpeg_container::compound::ledger::StreamLedger;
use cadmpeg_container::compound::{
    CompoundEntry, CompoundPaths, CompoundSnapshot, CompoundStreamId,
};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::unknown::part::GivenUpPart;

use crate::external_reference::{parse as parse_ufrx, UfrxState};
use crate::property_set::{inventory as property_set_inventory, PropertySetDescriptor};
use crate::protein::{parse as parse_protein, ProteinState};
use crate::rse::{database_band, RseInventory, SegmentMetaState};

use crate::streams::stream_part;

pub(crate) struct InventorContainer<'a> {
    pub(crate) snapshot: CompoundSnapshot<'a>,
    pub(crate) rse: RseInventory<'a>,
    pub(crate) property_sets: Vec<PropertySetDescriptor<'a>>,
    pub(crate) protein: ProteinState<'a>,
    pub(crate) ufrx: UfrxState<'a>,
    pub(crate) streams: StreamLedger<'a>,
}

impl<'a> InventorContainer<'a> {
    pub(crate) fn open(ctx: &DecodeContext<'a>, root: View<'a>) -> Result<Self, CodecError> {
        let snapshot = CompoundSnapshot::new(ctx, root)?;
        if !matches!(
            snapshot.entry("RSeStorage"),
            Some(CompoundEntry::Storage(_))
        ) {
            return Err(CodecError::WrongFormat(
                "not an Inventor document: the compound file has no RSeStorage storage".into(),
            ));
        }
        let mut streams = StreamLedger::default();
        let rse = RseInventory::build(ctx, &snapshot, &mut streams)?;
        let protein = parse_protein(ctx, &snapshot, &mut streams)?;
        let ufrx = parse_ufrx(ctx, &snapshot, &mut streams, &rse.document_kind())?;
        let property_sets = property_set_inventory(ctx, &snapshot, &mut streams)?;
        streams.inventory_rest(&snapshot, |entry, bytes| {
            stream_part(entry, "compound-stream")(bytes)
        })?;
        Ok(Self {
            snapshot,
            rse,
            property_sets,
            protein,
            ufrx,
            streams,
        })
    }

    pub(crate) fn give_ups(
        &self,
        ctx: &DecodeContext<'_>,
        inspect: bool,
    ) -> Result<Vec<GivenUpPart>, CodecError> {
        let mut parts = self.streams.give_ups(ctx, inspect)?;
        for segment in &self.rse.segments {
            if let SegmentMetaState::Parsed(meta) = &segment.meta {
                parts.extend(meta.tables.block_table.give_up(ctx, inspect)?);
                parts.extend(meta.tables.type_table.give_up(ctx, inspect)?);
                for reference in &meta.tables.references {
                    parts.extend(reference.outcome.give_up(ctx, inspect)?);
                }
            }
        }
        Ok(parts)
    }
}

pub(crate) fn deviation_losses(
    snapshot: &CompoundSnapshot<'_>,
    given_up: &[CompoundStreamId],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    snapshot
        .deviation_notes(|id| given_up.contains(&id))
        .map(|note| crate::loss::InventorLossCode::ContainerNoncanonical.note(note))
        .collect()
}

pub(crate) fn has_inventor_evidence(paths: &CompoundPaths) -> bool {
    paths.has("RSeStorage")
        && paths.any(|path| {
            path.eq_ignore_ascii_case("RSeStorage/RSeSegInfo") || database_band(path).is_some()
        })
}

#[cfg(test)]
mod tests;

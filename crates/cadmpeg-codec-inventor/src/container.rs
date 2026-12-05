// SPDX-License-Identifier: Apache-2.0
//! Inventor compound-container classification.

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::ContainerEntry;

use cadmpeg_container::compound::{
    CompoundDeviation, CompoundEntry, CompoundSnapshot, CompoundStreamId,
};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::ContainerSummary;

use crate::external_reference::{parse as parse_ufrx, UfrxState};
use crate::property_set::{inventory as property_set_inventory, PropertySetDescriptor};
use crate::protein::{parse as parse_protein, ProteinState};
use crate::rse::SegmentBulkState;
use crate::rse::{
    band_storage, database_band, segment_stream_child, RseInventory, SegmentMetaState, StorageBand,
};

pub(crate) mod streams;
use streams::Streams;

/// One parsed Inventor compound container.
pub(crate) struct InventorContainer<'a> {
    pub(crate) snapshot: CompoundSnapshot<'a>,
    pub(crate) rse: RseInventory<'a>,
    pub(crate) property_sets: Vec<PropertySetDescriptor<'a>>,
    pub(crate) protein: ProteinState<'a>,
    pub(crate) ufrx: UfrxState<'a>,
    pub(crate) streams: Streams<'a>,
}

impl<'a> InventorContainer<'a> {
    pub(crate) fn open(ctx: &DecodeContext<'a>, root: View<'a>) -> Result<Self, CodecError> {
        let snapshot = CompoundSnapshot::new(ctx, root)?;
        if !matches!(
            snapshot.entry("RSeStorage"),
            Some(CompoundEntry::Storage(_))
        ) {
            return Err(CodecError::Malformed(
                "Inventor document has no RSeStorage storage".into(),
            ));
        }
        let mut streams = Streams::default();
        let rse = RseInventory::build(ctx, &snapshot, &mut streams)?;
        let protein = parse_protein(ctx, &snapshot, &mut streams)?;
        let ufrx = parse_ufrx(ctx, &snapshot, &mut streams, &rse.document_kind())?;
        let property_sets = property_set_inventory(ctx, &snapshot, &mut streams)?;
        for entry in snapshot.entries() {
            if let CompoundEntry::Stream(stream) = entry {
                if !streams.has_outcome(stream.id()) {
                    streams.inventory(&snapshot, stream, "compound-stream", None)?;
                }
            }
        }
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

    pub(crate) fn summary(&self, ctx: &DecodeContext<'_>) -> Result<ContainerSummary, CodecError> {
        let segment_bands = self.rse.segment_bands();
        let mut entries = self
            .snapshot
            .container_entries(|entry| classify(entry, &segment_bands));
        for segment in &self.rse.segments {
            let Some(entry) =
                find_summary_entry(&mut entries, segment.pair.metadata.directory_id())
            else {
                continue;
            };
            match &segment.meta {
                SegmentMetaState::Parsed(meta) => {
                    insert_attribute(entry, "inner_framing", "zlib");
                    insert_attribute(entry, "expanded_size", meta.body.window().len());
                    insert_attribute(entry, "meta_marker", &meta.declared.marker);
                    insert_attribute(entry, "meta_stream_version", meta.declared.version);
                    insert_attribute(entry, "segment_kind", segment.kind.label());
                    insert_attribute(entry, "display_name", &meta.display_name);
                }
                SegmentMetaState::Malformed { declared, detail } => {
                    if let Some(declared) = declared {
                        insert_attribute(entry, "meta_marker", &declared.marker);
                        insert_attribute(entry, "meta_stream_version", declared.version);
                    }
                    insert_attribute(entry, "framing_error", detail);
                }
            }
            let Some(bulk_entry) =
                find_summary_entry(&mut entries, segment.pair.bulk.directory_id())
            else {
                continue;
            };
            match &segment.bulk {
                SegmentBulkState::Framed(bulk) => {
                    insert_attribute(bulk_entry, "inner_framing", "zlib");
                    insert_attribute(
                        bulk_entry,
                        "bulk_form",
                        format_args!("0x{:04x}", bulk.form.value()),
                    );
                    insert_attribute(bulk_entry, "expanded_size", bulk.expanded.window().len());
                }
                SegmentBulkState::Malformed(error) => {
                    insert_attribute(bulk_entry, "framing_error", error);
                }
            }
        }
        let recovery = crate::dialect::DialectRecovery::of(self);
        let matched = recovery.classify();
        let skipped = self.streams.damaged().collect::<Vec<_>>();
        let mut losses = deviation_losses(&self.snapshot, &skipped);
        let mut parts = self.give_ups(ctx, true)?;
        parts.extend(self.protein.read_instances(ctx)?.give_ups(ctx)?);
        parts.extend(crate::drawing::inventory(ctx, self, None)?.section_give_ups(ctx, true)?);
        losses.extend(parts.iter().map(GivenUpPart::loss));
        if let Some(loss) = crate::dialect::dialect_loss(&matched, &recovery) {
            losses.push(loss);
        }
        let dialects = crate::dialect::layers(&matched, &self.rse.active_carrier)?;
        if let Some(kernel) = dialects
            .iter()
            .find(|matched| matched.format() == cadmpeg_asm::dialect::registry_ids::FORMAT)
        {
            if let Some(loss) = crate::dialect::kernel_dialect_loss(kernel) {
                losses.push(loss);
            }
        }
        let note = format!(
            "CFB v{} with {} RSe segment pair(s) and {} versioned database(s)",
            self.snapshot.major_version(),
            self.rse.segments.len(),
            self.rse.databases.len(),
        );
        Ok(ContainerSummary::classified(
            dialects,
            cadmpeg_ir::ContainerKind::Cfb,
            entries,
            losses,
            vec![note],
        ))
    }
}

/// One loss per noncanonical encoding the compound reader admitted. The
/// give-up of a stream in `given_up` charges its broken chain.
pub(crate) fn deviation_losses(
    snapshot: &CompoundSnapshot<'_>,
    given_up: &[CompoundStreamId],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    snapshot
        .deviations()
        .filter(|deviation| {
            !matches!(deviation, CompoundDeviation::StreamChainBroken(id) if given_up.contains(id))
        })
        .map(|deviation| {
            let message = match deviation.stream().and_then(|id| snapshot.stream_by_id(id)) {
                Some(stream) => format!("{}: {}", stream.path(), deviation.description()),
                None => deviation.description().to_owned(),
            };
            crate::loss::InventorLossCode::ContainerNoncanonical.note(message)
        })
        .collect()
}

fn find_summary_entry(
    entries: &mut [ContainerEntry],
    directory_id: u32,
) -> Option<&mut ContainerEntry> {
    entries.iter_mut().find(|entry| {
        entry
            .attributes
            .get("directory_id")
            .is_some_and(|value| value.parse::<u32>() == Ok(directory_id))
    })
}

fn insert_attribute(entry: &mut ContainerEntry, key: &str, value: impl std::fmt::Display) {
    entry.attributes.insert(key.to_owned(), value.to_string());
}

pub(crate) fn has_inventor_evidence(paths: &[String]) -> bool {
    let mut has_storage = false;
    for path in paths {
        if path.eq_ignore_ascii_case("RSeStorage") {
            has_storage = true;
            break;
        }
    }
    for path in paths {
        if path.eq_ignore_ascii_case("RSeStorage/RSeSegInfo") || database_band(path).is_some() {
            return has_storage;
        }
    }
    false
}

/// The role of `entry`. A stream in a band storage takes a segment or
/// revision-table role only when its band is one of `segment_bands`.
fn classify(entry: &CompoundEntry, segment_bands: &[StorageBand]) -> ContainerRole {
    let path = entry.path();
    if path.eq_ignore_ascii_case("RSeStorage") {
        return ContainerRole::RseStorage;
    }
    if database_band(path).is_some() {
        return ContainerRole::RseDatabase;
    }
    if path.eq_ignore_ascii_case("RSeStorage/RSeSegInfo") {
        return ContainerRole::RseSegmentRegistry;
    }
    if path.eq_ignore_ascii_case("RSeStorage/RSeDbRevisionInfo")
        || is_band_revision_table(path, segment_bands)
    {
        return ContainerRole::RseRevisionTable;
    }
    if path.eq_ignore_ascii_case("Protein") {
        return ContainerRole::Protein;
    }
    if path.eq_ignore_ascii_case("UFRxDoc") || is_reference_file(path) {
        return ContainerRole::ExternalReference;
    }
    if let Some((_, name)) =
        segment_stream_child(path).filter(|(storage, _)| storage.holds_segments(segment_bands))
    {
        if name.starts_with('M') {
            return ContainerRole::RseSegmentMetadata;
        }
        if name.starts_with('B') {
            return ContainerRole::RseSegmentBulk;
        }
    }
    match entry {
        CompoundEntry::Storage(_) => ContainerRole::Storage,
        CompoundEntry::Stream(_) => ContainerRole::Stream,
    }
}

fn is_band_revision_table(path: &str, segment_bands: &[StorageBand]) -> bool {
    path.rsplit_once('/').is_some_and(|(parent, name)| {
        name.eq_ignore_ascii_case("RSeDbRevisionInfo")
            && band_storage(parent).is_some_and(|band| segment_bands.contains(&band))
    })
}

fn is_reference_file(path: &str) -> bool {
    let mut components = path.split('/');
    components
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("RSeStorage"))
        && components
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case("RefdFiles"))
        && components.next().is_some()
}

#[cfg(test)]
mod tests;

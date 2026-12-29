// SPDX-License-Identifier: Apache-2.0
//! The inspection summary of an Inventor compound container: its entries, the
//! framing of its segment streams, and the dialects that admit it.

use cadmpeg_container::compound::CompoundEntry;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_core::ContainerEntry;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::ContainerSummary;

use crate::container::{deviation_losses, InventorContainer};
use crate::rse::{
    band_storage, database_band, segment_stream_child, DocumentKind, SegmentBulkState,
    SegmentMetaState, StorageBand,
};

pub(crate) fn summary(
    container: &InventorContainer<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<ContainerSummary, CodecError> {
    let segment_bands = container.rse.segment_bands();
    let mut entries = container
        .snapshot
        .container_entries(|entry| classify(entry, &segment_bands));
    for segment in &container.rse.segments {
        let Some(entry) = find_summary_entry(&mut entries, segment.pair.metadata.directory_id())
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
        let Some(bulk_entry) = find_summary_entry(&mut entries, segment.pair.bulk.directory_id())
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
    let classified = crate::dialect::classify_container(container)?;
    let skipped = container.streams.damaged().collect::<Vec<_>>();
    let mut losses = deviation_losses(&container.snapshot, &skipped);
    let mut parts = container.give_ups(ctx, true)?;
    parts.extend(container.protein.read_instances(ctx)?.give_ups(ctx)?);
    parts.extend(crate::drawing::inventory(ctx, container, None)?.section_give_ups(ctx, true)?);
    losses.extend(parts.iter().map(GivenUpPart::loss));
    losses.extend(classified.losses);
    let dialects = classified.layers;
    let note = format!(
        "CFB v{} with {} RSe segment pair(s) and {} versioned database(s)",
        container.snapshot.major_version(),
        container.rse.segments.len(),
        container.rse.databases.len(),
    );
    let mut notes = vec![note];
    match container.document_kind() {
        DocumentKind::Drawing => {
            notes.push(
                "Autodesk Inventor drawing document (.idw): container, RSe segments, OLE \
                 properties, and model references are inspectable; 2D sheets, views, and \
                 annotations remain unmodeled"
                    .to_owned(),
            );
        }
        DocumentKind::Presentation => {
            notes.push(
                "Autodesk Inventor presentation document (.ipn): container, RSe segments, OLE \
                 properties, and model references are inspectable; exploded-view tweaks, \
                 trails, and storyboards remain unmodeled"
                    .to_owned(),
            );
        }
        _ => {}
    }
    Ok(ContainerSummary::new(
        dialects,
        cadmpeg_ir::ContainerKind::Cfb,
        entries,
        losses,
        notes,
    ))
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

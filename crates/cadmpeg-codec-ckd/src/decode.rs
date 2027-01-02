// SPDX-License-Identifier: Apache-2.0
//! Kubotek `KeyCreator` / CADKEY (`.ckd`) container inspection and L0 CADIR v11
//! decode.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::{CadIr, ContainerKind, ContainerSummary, SourceFidelity, SourceMeta};

use crate::acis::AcisSegment;
use crate::container::{self, ContainerFraming, OpenedCkd};
use crate::dialect::CkdDialect;
use crate::loss::CkdLossCode;
use crate::metadata::{CkdMetadata, DOC_SUMMARY_INFO_STREAM, SUMMARY_INFO_STREAM};

// resource-cap: MAX_ACIS_ATTRIBUTE_ENTRIES = 1
const MAX_ACIS_ATTRIBUTE_ENTRIES: usize = 16;

/// Builds a [`ContainerSummary`] for `CkdCodec::inspect`.
pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let opened = container::open(ctx, root, false)?;
    let dialect = dialect_for(opened.framing);
    let container_kind = container_kind_for(opened.framing);
    let entries = build_container_entries(&opened);
    let notes = build_summary_notes(&opened, dialect);
    let declared = build_declared_entries(&opened);

    Ok(ContainerSummary::new(
        dialect.layers(declared),
        container_kind,
        entries,
        opened
            .losses
            .into_iter()
            .chain(opened.given_up.iter().map(GivenUpPart::loss))
            .collect(),
        notes,
    ))
}

/// Decodes a Kubotek `KeyCreator` / CADKEY (`.ckd`) container into validated
/// CADIR v11 `SourceMeta` and explicit typed L0 `ckd/*` losses.
pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let mut opened = container::open(ctx, root, ctx.container_only())?;
    let dialect = dialect_for(opened.framing);

    let mut attributes = BTreeMap::new();
    record_container_attributes(&opened, &mut attributes);

    if !ctx.container_only() {
        record_metadata_attributes(&opened.metadata, &mut attributes);
        record_acis_attributes(&opened.acis_segments, &mut attributes);
        record_pending_losses(&mut opened);
    }

    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(
        dialect.layers(build_declared_entries(&opened)),
        attributes,
    ));
    ir.finalize();

    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    body.losses = opened.losses;
    let mut source_fidelity = SourceFidelity::for_root(root);
    GivenUpPart::commit_all(
        opened.given_up,
        ctx,
        &mut ir,
        &mut source_fidelity,
        &mut body.losses,
    )?;

    Ok(Decoded {
        ir,
        source_fidelity,
        body,
    })
}

const fn dialect_for(framing: ContainerFraming) -> CkdDialect {
    match framing {
        ContainerFraming::Cfb => CkdDialect::Cfb,
        ContainerFraming::Binary => CkdDialect::Binary,
    }
}

const fn container_kind_for(framing: ContainerFraming) -> ContainerKind {
    match framing {
        ContainerFraming::Cfb => ContainerKind::Cfb,
        ContainerFraming::Binary => ContainerKind::Stream,
    }
}

fn build_declared_entries(opened: &OpenedCkd) -> Vec<(NonBlankString, String)> {
    let mut declared = Vec::new();
    if let Some(version) = opened.metadata.application_version.as_deref().or_else(|| {
        opened
            .binary_header
            .as_ref()
            .and_then(|h| h.version.as_deref())
    }) {
        declared.push((cadmpeg_core::nonblank_const!("version"), version.to_owned()));
    }
    if let Some(app) = opened.metadata.application.as_deref() {
        declared.push((cadmpeg_core::nonblank_const!("application"), app.to_owned()));
    }
    declared
}

fn build_container_entries(opened: &OpenedCkd) -> Vec<ContainerEntry> {
    let mut entries = Vec::new();

    if opened.framing == ContainerFraming::Cfb {
        for item in &opened.cfb_entries {
            let role = if item.is_storage {
                ContainerRole::Storage
            } else {
                cfb_stream_role(&item.path)
            };
            entries.push(ContainerEntry {
                name: item.path.clone(),
                role,
                storage: EntryStorage::verbatim(VerbatimLabel::None, item.size),
                attributes: BTreeMap::new(),
            });
        }
    } else if let Some(header) = &opened.binary_header {
        let mut attrs = BTreeMap::new();
        attrs.insert("vendor".to_owned(), header.vendor.to_owned());
        if let Some(ver) = &header.version {
            attrs.insert("version".to_owned(), ver.clone());
        }
        entries.push(ContainerEntry {
            name: "header".to_owned(),
            role: ContainerRole::Metadata,
            storage: EntryStorage::verbatim(
                VerbatimLabel::None,
                u64_from_index(header.body_offset),
            ),
            attributes: attrs,
        });
        if opened.payload_bytes > 0 {
            entries.push(ContainerEntry {
                name: "body".to_owned(),
                role: ContainerRole::ModelData,
                storage: EntryStorage::verbatim(
                    VerbatimLabel::None,
                    u64_from_index(opened.payload_bytes),
                ),
                attributes: BTreeMap::new(),
            });
        }
    }

    for (idx, seg) in opened.acis_segments.iter().enumerate() {
        let mut attrs = BTreeMap::new();
        attrs.insert("source_stream".to_owned(), seg.stream.clone());
        attrs.insert("offset".to_owned(), seg.offset.to_string());
        attrs.insert("size".to_owned(), seg.size.to_string());
        attrs.insert("acis_kind".to_owned(), seg.kind.as_str().to_owned());
        attrs.insert("terminated".to_owned(), seg.terminated.to_string());
        if let Some(ver) = seg.save_format_version {
            attrs.insert("acis_version".to_owned(), ver.to_string());
        }
        if let Some(scale) = &seg.units_per_mm {
            attrs.insert("units_per_mm".to_owned(), scale.clone());
        }
        entries.push(ContainerEntry {
            name: format!("acis/{idx:03}-{}", seg.kind.as_str()),
            role: ContainerRole::ModelData,
            storage: EntryStorage::verbatim(VerbatimLabel::None, u64_from_index(seg.size)),
            attributes: attrs,
        });
    }

    entries
}

fn cfb_stream_role(path: &str) -> ContainerRole {
    if path == SUMMARY_INFO_STREAM || path == DOC_SUMMARY_INFO_STREAM {
        return ContainerRole::Metadata;
    }
    let lower = path.to_ascii_lowercase();
    if lower.contains("header") || lower.contains("summary") || lower.contains("meta") {
        ContainerRole::Metadata
    } else if lower.contains("acis")
        || lower.contains("partdata")
        || lower.contains("modeldata")
        || lower.contains("brep")
    {
        ContainerRole::ModelData
    } else if lower.contains("layout") || lower.contains("drawing") || lower.contains("sheet") {
        ContainerRole::Section
    } else if lower.contains("level")
        || lower.contains("layer")
        || lower.contains("note")
        || lower.contains("prop")
    {
        ContainerRole::Properties
    } else {
        ContainerRole::CompoundStream
    }
}

fn build_summary_notes(opened: &OpenedCkd, dialect: CkdDialect) -> Vec<String> {
    let mut notes = vec![format!(
        "Kubotek KeyCreator / CADKEY {} container (dialect: {}, payload: {} byte(s), ACIS segments: {})",
        opened.framing.as_str(),
        dialect.as_str(),
        opened.payload_bytes,
        opened.acis_segments.len(),
    )];
    if let Some(header) = &opened.binary_header {
        if !header.header_line.is_empty() {
            notes.push(format!("header: {}", header.header_line));
        }
    }
    if let Some(units) = &opened.metadata.units {
        notes.push(format!("units: {units}"));
    }
    notes
}

fn insert_attribute(
    attributes: &mut BTreeMap<NonBlankString, String>,
    key: NonBlankString,
    value: String,
) {
    if !value.is_empty() {
        attributes.insert(key, value);
    }
}

fn record_container_attributes(
    opened: &OpenedCkd,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("ckd.container_framing"),
        opened.framing.as_str().to_owned(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("ckd.payload_bytes"),
        opened.payload_bytes.to_string(),
    );
    if opened.scan_capped {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("ckd.scan_capped"),
            "true".to_owned(),
        );
    }
    if !opened.cfb_entries.is_empty() {
        let stream_count = opened.cfb_entries.iter().filter(|e| !e.is_storage).count();
        let storage_count = opened.cfb_entries.iter().filter(|e| e.is_storage).count();
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("ckd.cfb_stream_count"),
            stream_count.to_string(),
        );
        if storage_count > 0 {
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("ckd.cfb_storage_count"),
                storage_count.to_string(),
            );
        }
    }
    if let Some(header) = &opened.binary_header {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("ckd.header_vendor"),
            header.vendor.to_owned(),
        );
        if let Some(ver) = &header.version {
            insert_attribute(
                attributes,
                cadmpeg_core::nonblank_const!("ckd.header_version"),
                ver.clone(),
            );
        }
    }
}

fn record_metadata_attributes(
    meta: &CkdMetadata,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    if let Some(title) = &meta.title {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("ckd.title"),
            title.clone(),
        );
    }
    if let Some(subject) = &meta.subject {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("ckd.subject"),
            subject.clone(),
        );
    }
    if let Some(author) = &meta.author {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("ckd.author"),
            author.clone(),
        );
    }
    if let Some(last_author) = &meta.last_author {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("ckd.last_author"),
            last_author.clone(),
        );
    }
    if let Some(keywords) = &meta.keywords {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("ckd.keywords"),
            keywords.clone(),
        );
    }
    if let Some(comments) = &meta.comments {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("ckd.comments"),
            comments.clone(),
        );
    }
    if let Some(revision) = &meta.revision {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("ckd.revision"),
            revision.clone(),
        );
    }
    if let Some(application) = &meta.application {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("ckd.application"),
            application.clone(),
        );
    }
    if let Some(version) = &meta.application_version {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("ckd.application_version"),
            version.clone(),
        );
    }
    if let Some(company) = &meta.company {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("ckd.company"),
            company.clone(),
        );
    }
    if let Some(units) = &meta.units {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("ckd.units"),
            units.clone(),
        );
    }
}

fn record_acis_attributes(
    segments: &[AcisSegment],
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("ckd.acis_segment_count"),
        segments.len().to_string(),
    );
    if segments.is_empty() {
        return;
    }

    let summary_list: Vec<String> = segments
        .iter()
        .take(MAX_ACIS_ATTRIBUTE_ENTRIES)
        .map(AcisSegment::compact_descriptor)
        .collect();
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("ckd.acis_segments"),
        summary_list.join("; "),
    );

    for (idx, seg) in segments.iter().take(MAX_ACIS_ATTRIBUTE_ENTRIES).enumerate() {
        if let Some(k) = NonBlankString::new(format!("ckd.acis.{idx}.stream")) {
            insert_attribute(attributes, k, seg.stream.clone());
        }
        if let Some(k) = NonBlankString::new(format!("ckd.acis.{idx}.offset")) {
            insert_attribute(attributes, k, seg.offset.to_string());
        }
        if let Some(k) = NonBlankString::new(format!("ckd.acis.{idx}.size")) {
            insert_attribute(attributes, k, seg.size.to_string());
        }
        if let Some(k) = NonBlankString::new(format!("ckd.acis.{idx}.kind")) {
            insert_attribute(attributes, k, seg.kind.as_str().to_owned());
        }
        if let Some(ver) = seg.save_format_version {
            if let Some(k) = NonBlankString::new(format!("ckd.acis.{idx}.version")) {
                insert_attribute(attributes, k, ver.to_string());
            }
        }
    }
}

fn record_pending_losses(opened: &mut OpenedCkd) {
    let has_payload = opened.payload_bytes > 0 || !opened.cfb_entries.is_empty();

    if opened.subsystems.has_entity_tables() || has_payload {
        opened.losses.push(CkdLossCode::EntityTablesDecodePending.note(
            "opaque KeyCreator / CADKEY entity tables and wireframe records are not decoded into neutral geometry",
        ));
    }

    if !opened.acis_segments.is_empty() {
        opened.losses.push(CkdLossCode::AcisBrepDecodePending.note(format!(
            "{} embedded ACIS SAT/SAB B-rep segment(s) were probed but not lowered into neutral B-rep bodies",
            opened.acis_segments.len()
        )));
    } else if opened.subsystems.has_acis_brep() || has_payload {
        opened.losses.push(CkdLossCode::AcisBrepDecodePending.note(
            "KeyCreator / CADKEY embedded ACIS B-rep solid bodies are not decoded into neutral geometry",
        ));
    }

    if opened.subsystems.has_layers() || has_payload {
        opened.losses.push(
            CkdLossCode::LayersDecodePending.note(
                "KeyCreator / CADKEY level/layer tables and visibility states are not decoded",
            ),
        );
    }

    if opened.subsystems.has_layouts() || has_payload {
        opened.losses.push(CkdLossCode::LayoutsDecodePending.note(
            "KeyCreator / CADKEY 2D layouts, detail views, and drawing sheets are not decoded",
        ));
    }

    if opened.subsystems.has_notes() || has_payload {
        opened.losses.push(CkdLossCode::NotesDecodePending.note(
            "KeyCreator / CADKEY notes, dimensions, and drafting annotations are not decoded",
        ));
    }
}

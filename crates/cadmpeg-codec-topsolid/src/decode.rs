// SPDX-License-Identifier: Apache-2.0
//! `TopSolid` 7 (`.TopPrt`, `.TopAsm`) and `TopSolid` 6 (`.top`) container
//! inspection and L0 CADIR v11 decode.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::{ArchiveSnapshot, ZipCompression};
use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::{CadIr, ContainerKind, ContainerSummary, SourceFidelity, SourceMeta};

use crate::container::{
    self, CfbStreamRecord, OpenedContainer, OpenedSource, ParsedStreamHeader,
    MAX_BINARY_MEMBER_BYTES, MAX_XML_MEMBER_BYTES,
};
use crate::dialect::TopSolidDialect;
use crate::loss::TopSolidLossCode;
use crate::metadata::{self, SubsystemFlags, TopSolidMetadata};
use crate::parasolid::{self, ParasolidPayload, ParasolidScanReport, MAX_PARASOLID_WORK};

// resource-cap: MAX_ZIP_MEMBERS_INSPECTED = 4
const MAX_ZIP_MEMBERS_INSPECTED: usize = 128;

// resource-cap: MAX_RECORDED_PAYLOAD_ATTRS = 4
const MAX_RECORDED_PAYLOAD_ATTRS: usize = 16;

/// Builds a [`ContainerSummary`] for `TopSolidCodec::inspect`.
pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let mut opened = container::open(ctx, root)?;
    let analysis = analyze_container(
        ctx,
        &opened.source,
        &mut opened.losses,
        &mut opened.given_up,
    )?;
    let dialect = container::resolve_dialect(&opened.source, analysis.flags);
    let container_kind = container_kind_for(&opened.source);
    let entries = build_container_entries(&opened.source, &analysis.parasolid.payloads);
    let notes = build_summary_notes(&opened, &analysis, dialect);

    Ok(ContainerSummary::new(
        dialect.layers(build_declared_entries(&opened.source, &analysis)),
        container_kind,
        entries,
        opened.losses,
        notes,
    ))
}

/// Decodes a `TopSolid` 7 or `TopSolid` 6 container into validated CADIR v11
/// `SourceMeta` and explicit typed `topsolid/*` losses.
pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let mut opened = container::open(ctx, root)?;
    let analysis = if ctx.container_only() {
        lightweight_analysis(&opened.source)
    } else {
        analyze_container(
            ctx,
            &opened.source,
            &mut opened.losses,
            &mut opened.given_up,
        )?
    };

    let dialect = container::resolve_dialect(&opened.source, analysis.flags);
    let mut attributes = BTreeMap::new();
    record_container_attributes(&opened.source, &analysis, &mut attributes);

    if !ctx.container_only() {
        record_metadata_attributes(&analysis.metadata, &mut attributes);
        record_parasolid_attributes(&analysis.parasolid, &mut attributes);
        record_pending_losses(dialect, &opened.source, &analysis, &mut opened.losses);
    }

    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(
        dialect.layers(build_declared_entries(&opened.source, &analysis)),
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

#[derive(Debug, Default)]
struct ContainerAnalysis {
    metadata: TopSolidMetadata,
    flags: SubsystemFlags,
    parasolid: ParasolidScanReport,
    member_count: usize,
    xml_members_parsed: usize,
    body_bytes: usize,
    scan_capped: bool,
}

fn container_kind_for(source: &OpenedSource<'_>) -> ContainerKind {
    match source {
        OpenedSource::V7Zip { .. } => ContainerKind::Zip,
        OpenedSource::BinaryStream { .. } => ContainerKind::Stream,
        OpenedSource::V6Cfb { .. } => ContainerKind::Cfb,
    }
}

fn lightweight_analysis(source: &OpenedSource<'_>) -> ContainerAnalysis {
    match source {
        OpenedSource::V7Zip { snapshot, .. } => {
            let mut flags = SubsystemFlags::default();
            let mut member_count = 0usize;
            for entry in snapshot.entries() {
                if !entry.is_folder() {
                    if let Some(next) = member_count.checked_add(1) {
                        member_count = next;
                    }
                    classify_member_name_flags(&entry.name, &mut flags);
                }
            }
            ContainerAnalysis {
                flags,
                member_count,
                ..ContainerAnalysis::default()
            }
        }
        OpenedSource::BinaryStream { header, root } => {
            let mut meta = TopSolidMetadata::default();
            seed_stream_header_metadata(header, &mut meta);
            let body_bytes = root
                .window()
                .get(header.body_offset..)
                .map_or(0, <[u8]>::len);
            ContainerAnalysis {
                metadata: meta,
                body_bytes,
                ..ContainerAnalysis::default()
            }
        }
        OpenedSource::V6Cfb { streams, .. } => {
            let mut flags = SubsystemFlags::default();
            for stream in streams {
                classify_member_name_flags(&stream.path, &mut flags);
            }
            ContainerAnalysis {
                flags,
                member_count: streams.len(),
                ..ContainerAnalysis::default()
            }
        }
    }
}

fn analyze_container(
    ctx: &DecodeContext<'_>,
    source: &OpenedSource<'_>,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<ContainerAnalysis, CodecError> {
    let budget = WorkBudget::new(MAX_PARASOLID_WORK);
    let mut analysis = ContainerAnalysis::default();

    match source {
        OpenedSource::V7Zip { snapshot, .. } => {
            analyze_v7_zip(ctx, snapshot, &budget, &mut analysis, losses, given_up)?;
        }
        OpenedSource::BinaryStream { header, root } => {
            analyze_binary_stream(header, *root, &budget, &mut analysis);
        }
        OpenedSource::V6Cfb {
            streams,
            summary_info,
            doc_summary_info,
            stream_scan_capped,
        } => {
            analyze_v6_cfb(
                streams,
                summary_info.as_deref(),
                doc_summary_info.as_deref(),
                *stream_scan_capped,
                &budget,
                &mut analysis,
            );
        }
    }

    if !analysis.parasolid.payloads.is_empty() {
        analysis.flags.set_parasolid();
        analysis.flags.set_brep();
    }
    if analysis.parasolid.capped || analysis.scan_capped {
        losses.push(TopSolidLossCode::ScanCapped.note(
            "TopSolid container member or Parasolid payload scan reached its bounded work/size cap",
        ));
    }

    Ok(analysis)
}

fn analyze_v7_zip(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    budget: &WorkBudget,
    analysis: &mut ContainerAnalysis,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<(), CodecError> {
    let mut inspected = 0usize;

    for entry in snapshot.entries() {
        if entry.is_folder() {
            continue;
        }
        if let Some(next) = analysis.member_count.checked_add(1) {
            analysis.member_count = next;
        }
        classify_member_name_flags(&entry.name, &mut analysis.flags);

        if inspected >= MAX_ZIP_MEMBERS_INSPECTED {
            analysis.scan_capped = true;
            continue;
        }
        if entry.encrypted
            || !matches!(
                entry.compression,
                ZipCompression::Stored | ZipCompression::Deflate | ZipCompression::Zstd
            )
        {
            losses.push(TopSolidLossCode::MetadataUnreadable.note(format!(
                "ZIP member `{}` is encrypted or uses an unsupported compression method",
                entry.name
            )));
            continue;
        }

        let is_xml = container::has_extension(&entry.name, "xml")
            || container::has_extension(&entry.name, "manifest");
        let max_bytes = if is_xml {
            MAX_XML_MEMBER_BYTES
        } else {
            MAX_BINARY_MEMBER_BYTES
        };

        if entry.uncompressed_size > max_bytes {
            analysis.scan_capped = true;
            continue;
        }

        let Some(next_inspected) = inspected.checked_add(1) else {
            analysis.scan_capped = true;
            continue;
        };
        inspected = next_inspected;
        let view = match ctx.run_part(|| snapshot.open(ctx, &entry.name))? {
            Ok(view) => view,
            Err(error) => {
                let code = if is_xml && entry.name.to_ascii_lowercase().contains("manifest") {
                    TopSolidLossCode::ManifestUnreadable
                } else {
                    TopSolidLossCode::MetadataUnreadable
                };
                let part = Part::at(
                    "topsolid",
                    "zip-member",
                    0,
                    &[],
                    [cadmpeg_core::decode::ArenaClass::Model],
                )
                .named(&entry.name)
                .digest_only();
                given_up.push(ctx.give_up_part(part, Cause::Unreadable, error.clone())?);
                losses.push(code.note(format!(
                    "ZIP member `{}` could not be expanded: {error}",
                    entry.name
                )));
                continue;
            }
        };

        let bytes = view.window();
        if let Some(next_bytes) = analysis.body_bytes.checked_add(bytes.len()) {
            analysis.body_bytes = next_bytes;
        }

        if is_xml {
            match ctx.run_part(|| {
                metadata::parse_xml_document(
                    budget,
                    bytes,
                    &mut analysis.metadata,
                    &mut analysis.flags,
                )
            })? {
                Ok(xml_capped) => {
                    if let Some(next_xml) = analysis.xml_members_parsed.checked_add(1) {
                        analysis.xml_members_parsed = next_xml;
                    }
                    if xml_capped {
                        analysis.scan_capped = true;
                    }
                }
                Err(error) => {
                    let code = if entry.name.to_ascii_lowercase().contains("manifest") {
                        TopSolidLossCode::ManifestUnreadable
                    } else {
                        TopSolidLossCode::MetadataUnreadable
                    };
                    losses.push(code.note(format!(
                        "XML member `{}` could not be parsed: {error}",
                        entry.name
                    )));
                    metadata::scan_payload_metadata(
                        bytes,
                        &mut analysis.metadata,
                        &mut analysis.flags,
                    );
                }
            }
        } else {
            metadata::scan_payload_metadata(bytes, &mut analysis.metadata, &mut analysis.flags);
        }

        parasolid::scan_carrier(&entry.name, bytes, 0, budget, &mut analysis.parasolid);
    }

    Ok(())
}

fn analyze_binary_stream(
    header: &ParsedStreamHeader,
    root: View<'_>,
    budget: &WorkBudget,
    analysis: &mut ContainerAnalysis,
) {
    seed_stream_header_metadata(header, &mut analysis.metadata);
    let full = root.window();
    let body_start = header.body_offset.min(full.len());
    let body = full.get(body_start..).unwrap_or(&[]);
    analysis.body_bytes = body.len();
    analysis.member_count = 1;

    metadata::scan_payload_metadata(body, &mut analysis.metadata, &mut analysis.flags);
    parasolid::scan_carrier("stream", body, body_start, budget, &mut analysis.parasolid);
}

fn analyze_v6_cfb(
    streams: &[CfbStreamRecord],
    summary_info: Option<&[u8]>,
    doc_summary_info: Option<&[u8]>,
    stream_scan_capped: bool,
    budget: &WorkBudget,
    analysis: &mut ContainerAnalysis,
) {
    analysis.member_count = streams.len();
    analysis.scan_capped = stream_scan_capped;
    if analysis.metadata.application.is_none() {
        analysis.metadata.application = Some("Missler TopSolid 6".to_owned());
    }

    if let Some(bytes) = summary_info {
        metadata::parse_ole_summary_information(bytes, &mut analysis.metadata);
    }
    if let Some(bytes) = doc_summary_info {
        metadata::parse_ole_doc_summary_information(bytes, &mut analysis.metadata);
    }

    for stream in streams {
        classify_member_name_flags(&stream.path, &mut analysis.flags);
        if let Some(bytes) = stream.bytes.as_deref() {
            if let Some(next_bytes) = analysis.body_bytes.checked_add(bytes.len()) {
                analysis.body_bytes = next_bytes;
            }
            if stream.path != container::SUMMARY_INFO_STREAM
                && stream.path != container::DOC_SUMMARY_INFO_STREAM
            {
                metadata::scan_payload_metadata(bytes, &mut analysis.metadata, &mut analysis.flags);
                parasolid::scan_carrier(&stream.path, bytes, 0, budget, &mut analysis.parasolid);
            }
        }
    }
}

fn seed_stream_header_metadata(header: &ParsedStreamHeader, meta: &mut TopSolidMetadata) {
    if meta.version.is_none() {
        meta.version.clone_from(&header.version);
    }
    if meta.application.is_none() {
        meta.application.clone_from(&header.application);
    }
}

fn classify_member_name_flags(name: &str, flags: &mut SubsystemFlags) {
    let lower = container::normalize_path(name).to_ascii_lowercase();
    if lower.contains("feature") || lower.contains("history") || lower.contains("operation") {
        flags.set_feature_tree();
    }
    if lower.contains("brep") || lower.contains("solid") {
        flags.set_brep();
    }
    if lower.contains("parasolid")
        || container::has_extension(&lower, "x_t")
        || container::has_extension(&lower, "x_b")
    {
        flags.set_parasolid();
        flags.set_brep();
    }
    if lower.contains("constraint")
        || lower.contains("occurrence")
        || lower.contains("assembly")
        || container::has_extension(&lower, "topasm")
    {
        flags.set_assembly_constraints();
        flags.set_assembly_document();
    }
    if lower.contains("pdm") || lower.contains("properties") {
        flags.set_pdm_properties();
    }
    if lower.contains("preview") || lower.contains("thumb") {
        flags.set_preview();
    }
    if container::has_extension(&lower, "topprt") {
        flags.set_part_document();
    }
}

fn build_declared_entries(
    source: &OpenedSource<'_>,
    analysis: &ContainerAnalysis,
) -> Vec<(NonBlankString, String)> {
    let mut declared = Vec::new();
    if let Some(version) = &analysis.metadata.version {
        declared.push((cadmpeg_core::nonblank_const!("version"), version.clone()));
    }
    if let Some(app) = &analysis.metadata.application {
        declared.push((cadmpeg_core::nonblank_const!("application"), app.clone()));
    }
    let framing = match source {
        OpenedSource::V7Zip { .. } => "zip",
        OpenedSource::BinaryStream { header, .. } => header.framing,
        OpenedSource::V6Cfb { .. } => "cfb",
    };
    declared.push((cadmpeg_core::nonblank_const!("framing"), framing.to_owned()));
    declared
}

fn build_container_entries(
    source: &OpenedSource<'_>,
    payloads: &[ParasolidPayload],
) -> Vec<ContainerEntry> {
    let mut by_carrier: BTreeMap<&str, Vec<&ParasolidPayload>> = BTreeMap::new();
    for payload in payloads {
        by_carrier
            .entry(payload.carrier.as_str())
            .or_default()
            .push(payload);
    }

    match source {
        OpenedSource::V7Zip { snapshot, .. } => {
            let mut entries = snapshot.container_entries(container::zip_entry_role);
            for entry in &mut entries {
                if let Some(found) = by_carrier.get(entry.name.as_str()) {
                    annotate_entry_parasolid(entry, found);
                }
            }
            entries
        }
        OpenedSource::V6Cfb { streams, .. } => {
            let mut entries = Vec::new();
            for stream in streams {
                let mut entry = ContainerEntry {
                    name: stream.path.clone(),
                    role: stream.role,
                    storage: EntryStorage::verbatim(VerbatimLabel::None, stream.size),
                    attributes: BTreeMap::new(),
                };
                if let Some(found) = by_carrier.get(stream.path.as_str()) {
                    annotate_entry_parasolid(&mut entry, found);
                }
                entries.push(entry);
            }
            entries
        }
        OpenedSource::BinaryStream { header, root } => {
            let mut entries = Vec::new();
            let header_len = header.body_offset.min(root.window().len());
            let mut header_attrs = BTreeMap::new();
            header_attrs.insert("framing".to_owned(), header.framing.to_owned());
            if let Some(ver) = &header.version {
                header_attrs.insert("version".to_owned(), ver.clone());
            }
            entries.push(ContainerEntry {
                name: "header".to_owned(),
                role: ContainerRole::Metadata,
                storage: EntryStorage::verbatim(VerbatimLabel::None, u64_from_index(header_len)),
                attributes: header_attrs,
            });

            let body_len = root.window().get(header_len..).map_or(0, <[u8]>::len);
            let mut body_entry = ContainerEntry {
                name: "stream".to_owned(),
                role: ContainerRole::Stream,
                storage: EntryStorage::verbatim(VerbatimLabel::None, u64_from_index(body_len)),
                attributes: BTreeMap::new(),
            };
            if let Some(found) = by_carrier.get("stream") {
                annotate_entry_parasolid(&mut body_entry, found);
            }
            entries.push(body_entry);

            for (idx, payload) in payloads.iter().enumerate() {
                let mut attrs = BTreeMap::new();
                attrs.insert("offset".to_owned(), payload.offset.to_string());
                attrs.insert("size".to_owned(), payload.size.to_string());
                attrs.insert("kind".to_owned(), payload.kind.as_str().to_owned());
                if let Some(schema) = &payload.schema {
                    attrs.insert("schema".to_owned(), schema.clone());
                }
                entries.push(ContainerEntry {
                    name: format!("parasolid/{idx:03}"),
                    role: ContainerRole::ParasolidStream,
                    storage: EntryStorage::verbatim(
                        VerbatimLabel::None,
                        u64_from_index(payload.size),
                    ),
                    attributes: attrs,
                });
            }
            entries
        }
    }
}

fn annotate_entry_parasolid(entry: &mut ContainerEntry, payloads: &[&ParasolidPayload]) {
    if payloads.is_empty() {
        return;
    }
    entry.role = ContainerRole::ParasolidStream;
    entry
        .attributes
        .insert("parasolid_count".to_owned(), payloads.len().to_string());
    if let Some(first) = payloads.first() {
        entry
            .attributes
            .insert("parasolid_offset".to_owned(), first.offset.to_string());
        entry
            .attributes
            .insert("parasolid_size".to_owned(), first.size.to_string());
        entry
            .attributes
            .insert("parasolid_kind".to_owned(), first.kind.as_str().to_owned());
        if let Some(schema) = &first.schema {
            entry
                .attributes
                .insert("parasolid_schema".to_owned(), schema.clone());
        }
    }
}

fn build_summary_notes(
    opened: &OpenedContainer<'_>,
    analysis: &ContainerAnalysis,
    dialect: TopSolidDialect,
) -> Vec<String> {
    let mut notes = Vec::new();
    let envelope = match &opened.source {
        OpenedSource::V7Zip { .. } => "ZIP package",
        OpenedSource::BinaryStream { header, .. } => header.framing,
        OpenedSource::V6Cfb { .. } => "OLE2 CFB",
    };
    notes.push(format!(
        "TopSolid {envelope} (dialect: {}, members/streams: {}, embedded Parasolid payloads: {})",
        dialect.as_str(),
        analysis.member_count,
        analysis.parasolid.payloads.len(),
    ));
    if let OpenedSource::BinaryStream { header, .. } = &opened.source {
        if !header.header_line.is_empty() {
            notes.push(format!("header: {}", header.header_line));
        }
    }
    for payload in analysis
        .parasolid
        .payloads
        .iter()
        .take(MAX_RECORDED_PAYLOAD_ATTRS)
    {
        let schema_suffix = payload
            .schema
            .as_deref()
            .map_or(String::new(), |s| format!(", schema={s}"));
        notes.push(format!(
            "embedded Parasolid {} in `{}` at offset {} ({} byte(s){schema_suffix})",
            payload.kind.as_str(),
            payload.carrier,
            payload.offset,
            payload.size,
        ));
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
    source: &OpenedSource<'_>,
    analysis: &ContainerAnalysis,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    let framing = match source {
        OpenedSource::V7Zip { .. } => "zip",
        OpenedSource::BinaryStream { header, .. } => header.framing,
        OpenedSource::V6Cfb { .. } => "cfb",
    };
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("topsolid.container_framing"),
        framing.to_owned(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("topsolid.member_count"),
        analysis.member_count.to_string(),
    );
    if analysis.xml_members_parsed > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("topsolid.xml_members_parsed"),
            analysis.xml_members_parsed.to_string(),
        );
    }
    if analysis.body_bytes > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("topsolid.inspected_bytes"),
            analysis.body_bytes.to_string(),
        );
    }
}

fn record_metadata_attributes(
    meta: &TopSolidMetadata,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    if let Some(version) = &meta.version {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("topsolid.version"),
            version.clone(),
        );
    }
    if let Some(app) = &meta.application {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("topsolid.application"),
            app.clone(),
        );
    }
    if let Some(author) = &meta.author {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("topsolid.author"),
            author.clone(),
        );
    }
    if let Some(title) = &meta.title {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("topsolid.title"),
            title.clone(),
        );
    }
    if let Some(subject) = &meta.subject {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("topsolid.subject"),
            subject.clone(),
        );
    }
    if let Some(company) = &meta.company {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("topsolid.company"),
            company.clone(),
        );
    }
    if let Some(comments) = &meta.comments {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("topsolid.comments"),
            comments.clone(),
        );
    }
    if let Some(keywords) = &meta.keywords {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("topsolid.keywords"),
            keywords.clone(),
        );
    }
    if let Some(doc_type) = &meta.document_type {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("topsolid.document_type"),
            doc_type.clone(),
        );
    }
    if let Some(doc_id) = &meta.document_id {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("topsolid.document_id"),
            doc_id.clone(),
        );
    }
    if let Some(units) = &meta.units {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("topsolid.units"),
            units.clone(),
        );
    }
    if let Some(pn) = &meta.pdm_part_number {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("topsolid.pdm.part_number"),
            pn.clone(),
        );
    }
    if let Some(rev) = &meta.pdm_revision {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("topsolid.pdm.revision"),
            rev.clone(),
        );
    }
    if let Some(state) = &meta.pdm_state {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("topsolid.pdm.state"),
            state.clone(),
        );
    }
    if let Some(project) = &meta.pdm_project {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("topsolid.pdm.project"),
            project.clone(),
        );
    }
}

fn record_parasolid_attributes(
    report: &ParasolidScanReport,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("topsolid.parasolid_payload_count"),
        report.payloads.len().to_string(),
    );
    if report.payloads.is_empty() {
        return;
    }

    let mut total_bytes = 0usize;
    let mut schemas = BTreeSet::new();
    let mut descriptors = Vec::new();
    for payload in &report.payloads {
        if let Some(next_total) = total_bytes.checked_add(payload.size) {
            total_bytes = next_total;
        }
        if let Some(schema) = &payload.schema {
            schemas.insert(schema.clone());
        }
        if descriptors.len() < MAX_RECORDED_PAYLOAD_ATTRS {
            let schema_part = payload
                .schema
                .as_deref()
                .map_or(String::new(), |s| format!(",{s}"));
            descriptors.push(format!(
                "{}@{}+{}({}{schema_part})",
                payload.carrier,
                payload.offset,
                payload.size,
                payload.kind.as_str(),
            ));
        }
    }

    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("topsolid.parasolid_total_bytes"),
        total_bytes.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("topsolid.parasolid_payloads"),
        descriptors.join("; "),
    );
    if !schemas.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("topsolid.parasolid_schemas"),
            schemas.into_iter().collect::<Vec<_>>().join(", "),
        );
    }
}

fn record_pending_losses(
    dialect: TopSolidDialect,
    source: &OpenedSource<'_>,
    analysis: &ContainerAnalysis,
    losses: &mut Vec<LossNote>,
) {
    let has_body = analysis.body_bytes > 0 || analysis.member_count > 0;

    if analysis.flags.has_feature_tree() || has_body {
        losses.push(TopSolidLossCode::FeatureTreeDecodePending.note(
            "TopSolid parametric feature tree and operation history are not decoded into neutral design records",
        ));
    }

    if !analysis.parasolid.payloads.is_empty() {
        let summary = analysis
            .parasolid
            .payloads
            .iter()
            .take(4)
            .map(|p| format!("{}@{}+{}", p.carrier, p.offset, p.size))
            .collect::<Vec<_>>()
            .join(", ");
        losses.push(TopSolidLossCode::ParasolidBodyDecodePending.note(format!(
            "detected {} embedded Parasolid payload(s) ({summary}); Parasolid body lowering is not yet wired for TopSolid",
            analysis.parasolid.payloads.len(),
        )));
    } else if analysis.flags.has_parasolid() {
        losses.push(TopSolidLossCode::ParasolidBodyDecodePending.note(
            "TopSolid container references Parasolid kernel geometry whose body lowering is not yet wired",
        ));
    }

    if analysis.flags.has_brep() || has_body {
        losses.push(
            TopSolidLossCode::BrepDecodePending.note(
                "TopSolid B-rep solid and surface bodies are not decoded into neutral geometry",
            ),
        );
    }

    if dialect == TopSolidDialect::V7Asm || analysis.flags.has_assembly_constraints() {
        losses.push(TopSolidLossCode::AssemblyConstraintsDecodePending.note(
            "TopSolid assembly component occurrences, transforms, and mating constraints are not decoded",
        ));
    }

    let is_v7 = matches!(
        source,
        OpenedSource::V7Zip { .. }
            | OpenedSource::BinaryStream {
                header: ParsedStreamHeader {
                    generation: container::StreamGeneration::V7,
                    ..
                },
                ..
            }
    );
    if analysis.flags.has_pdm_properties() || is_v7 {
        losses.push(TopSolidLossCode::PdmPropertiesDecodePending.note(
            "TopSolid PDM custom properties, revisions, and vault link bindings are not transferred beyond summary SourceMeta",
        ));
    }

    if analysis.flags.has_preview() {
        losses.push(
            TopSolidLossCode::PreviewDecodePending
                .note("TopSolid embedded preview/thumbnail image assets are not transferred"),
        );
    }
}

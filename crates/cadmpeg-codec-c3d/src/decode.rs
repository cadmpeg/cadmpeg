// SPDX-License-Identifier: Apache-2.0
//! C3D Labs geometric modeling kernel (`.c3d`) container inspection and L0 CADIR decode.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{CompressionMethod, ContainerEntry, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::{CadIr, ContainerKind, ContainerSummary, SourceFidelity, SourceMeta};

use crate::dialect::C3dDialect;
use crate::header::{self, Endianness, HeaderFraming, OpenedContainer, ParsedHeader};
use crate::loss::C3dLossCode;
use crate::streams::{self, BodyScanResult, ModelMetadata};

/// Builds a [`ContainerSummary`] for `C3dCodec::inspect`.
pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let mut opened = header::open(ctx, root)?;
    let container_kind = container_kind_for(opened.header.framing);
    let layers = opened
        .dialect
        .layers(build_declared_entries(&opened.header));

    if opened.dialect == C3dDialect::Unknown {
        let mut entries = Vec::new();
        for member in &opened.zip_members {
            entries.push(header::zip_member_entry(member));
        }
        let reason = opened
            .header
            .refusal_reason
            .clone()
            .unwrap_or_else(|| "unsupported or noncanonical C3D stream header".to_owned());
        let notes = vec![format!(
            "C3D {} container refused under {}: {reason}",
            opened.header.framing.as_str(),
            opened.dialect.as_str()
        )];
        return Ok(ContainerSummary::new(
            layers,
            container_kind,
            entries,
            opened.losses,
            notes,
        ));
    }

    let scan = streams::scan_body(
        ctx,
        opened.payload_view,
        opened.payload_offset,
        opened.header.encoding,
        opened.header.endianness.unwrap_or(Endianness::Little),
        opened.header.compressed_flag,
        &mut opened.losses,
    )?;

    let entries = build_container_entries(&opened, &scan);
    let notes = build_summary_notes(&opened, &scan);

    Ok(ContainerSummary::new(
        layers,
        container_kind,
        entries,
        opened.losses,
        notes,
    ))
}

/// Decodes a C3D Labs `.c3d` stream or ZIP-wrapped archive into CADIR v11
/// metadata and explicit typed L0 losses.
///
/// Refuses unrecognized or unsupported C3D framing (`c3d:unknown`) with
/// [`CodecError::UnsupportedDialect`].
pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let mut opened = header::open(ctx, root)?;
    let layers = opened
        .dialect
        .layers(build_declared_entries(&opened.header));

    if opened.dialect == C3dDialect::Unknown {
        let message = opened.header.refusal_reason.clone().unwrap_or_else(|| {
            "C3D stream header does not match a supported framing dialect (c3d:unknown)".to_owned()
        });
        return Err(CodecError::UnsupportedDialect {
            dialects: Box::new(layers),
            message,
        });
    }

    let scan = if ctx.container_only() {
        let body_len = opened
            .payload_view
            .window()
            .get(opened.payload_offset..)
            .map_or(0, <[u8]>::len);
        BodyScanResult {
            body_len,
            ..BodyScanResult::default()
        }
    } else {
        streams::scan_body(
            ctx,
            opened.payload_view,
            opened.payload_offset,
            opened.header.encoding,
            opened.header.endianness.unwrap_or(Endianness::Little),
            opened.header.compressed_flag,
            &mut opened.losses,
        )?
    };

    let mut attributes = BTreeMap::new();
    record_header_attributes(&opened.header, &mut attributes);
    record_inventory_attributes(&opened, &scan, &mut attributes);

    if !ctx.container_only() {
        record_metadata_attributes(&scan.metadata, &mut attributes);
        record_object_attributes(&scan, &mut attributes);
        record_pending_losses(&opened.header, &scan, &mut opened.losses);
    }

    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(layers, attributes));
    let mut source_fidelity = SourceFidelity::for_root(root);
    GivenUpPart::commit_all(
        scan.given_up,
        ctx,
        &mut ir,
        &mut source_fidelity,
        &mut opened.losses,
    )?;
    ir.finalize();

    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    body.losses = opened.losses;

    Ok(Decoded {
        ir,
        source_fidelity,
        body,
    })
}

fn container_kind_for(framing: HeaderFraming) -> ContainerKind {
    match framing {
        HeaderFraming::VersionedBinary | HeaderFraming::LabeledStream => ContainerKind::Stream,
        HeaderFraming::ZipArchive => ContainerKind::Zip,
    }
}

fn build_declared_entries(header: &ParsedHeader) -> Vec<(NonBlankString, String)> {
    let mut declared = Vec::new();
    if let Some(ver) = &header.kernel_version {
        declared.push((cadmpeg_core::nonblank_const!("version"), ver.clone()));
    }
    declared.push((
        cadmpeg_core::nonblank_const!("encoding"),
        header.encoding.as_str().to_owned(),
    ));
    if let Some(endian) = header.endianness {
        declared.push((
            cadmpeg_core::nonblank_const!("endianness"),
            endian.as_str().to_owned(),
        ));
    }
    declared
}

fn build_container_entries(
    opened: &OpenedContainer<'_>,
    scan: &BodyScanResult,
) -> Vec<ContainerEntry> {
    let mut entries = Vec::new();

    for member in &opened.zip_members {
        entries.push(header::zip_member_entry(member));
    }

    if let Some(hdr) = header::header_entry(opened) {
        entries.push(hdr);
    }

    for sec in &scan.sections {
        let mut attrs = BTreeMap::new();
        attrs.insert("offset".to_owned(), sec.offset.to_string());
        attrs.insert("subsystem".to_owned(), sec.label.to_owned());
        if let Some(kind) = sec.kind_code {
            attrs.insert("kind_code".to_owned(), format!("0x{kind:04x}"));
        }
        let storage = if sec.compressed {
            EntryStorage::Compressed {
                method: CompressionMethod::Zlib,
                stored: Some(u64_from_index(sec.stored_len)),
                expanded: sec.expanded_len.map(u64_from_index),
            }
        } else {
            EntryStorage::verbatim(VerbatimLabel::None, u64_from_index(sec.stored_len))
        };
        entries.push(ContainerEntry {
            name: sec.name.clone(),
            role: sec.role,
            storage,
            attributes: attrs,
        });
    }

    for (idx, seg) in scan.raw_segments.iter().enumerate() {
        let mut attrs = BTreeMap::new();
        attrs.insert("offset".to_owned(), seg.offset.to_string());
        attrs.insert("subsystem".to_owned(), seg.label.to_owned());
        entries.push(ContainerEntry {
            name: format!("segment/{idx:03}-{}", seg.label),
            role: seg.role,
            storage: EntryStorage::verbatim(VerbatimLabel::None, u64_from_index(seg.len)),
            attributes: attrs,
        });
    }

    for (idx, z) in scan.zlib_streams.iter().enumerate() {
        let mut attrs = BTreeMap::new();
        attrs.insert("offset".to_owned(), z.offset.to_string());
        attrs.insert("zlib_header".to_owned(), z.header_hex.clone());
        attrs.insert("subsystem".to_owned(), z.label.to_owned());
        entries.push(ContainerEntry {
            name: format!("zlib/{idx:03}-{}", z.label),
            role: z.role,
            storage: EntryStorage::Compressed {
                method: CompressionMethod::Zlib,
                stored: Some(u64_from_index(z.compressed_len)),
                expanded: Some(u64_from_index(z.uncompressed_len)),
            },
            attributes: attrs,
        });
    }

    entries
}

fn build_summary_notes(opened: &OpenedContainer<'_>, scan: &BodyScanResult) -> Vec<String> {
    let mut notes = Vec::new();
    notes.push(format!(
        "C3D Labs {} container (dialect: {}, encoding: {}, body: {} byte(s), sections: {}, zlib streams: {}, raw segments: {})",
        opened.header.framing.as_str(),
        opened.dialect.as_str(),
        opened.header.encoding.as_str(),
        scan.body_len,
        scan.sections.len(),
        scan.zlib_streams.len(),
        scan.raw_segments.len(),
    ));
    if let Some(member) = &opened.zip_primary_member {
        notes.push(format!("primary ZIP .c3d member: {member}"));
    }
    if !opened.header.header_text.is_empty() {
        notes.push(format!("header: {}", opened.header.header_text));
    }
    if !scan.discovered_classes.is_empty() {
        let list = scan
            .discovered_classes
            .iter()
            .copied()
            .collect::<Vec<_>>()
            .join(", ");
        notes.push(format!("C3D object classes observed: {list}"));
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

fn record_header_attributes(
    header: &ParsedHeader,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("c3d.container_framing"),
        header.framing.as_str().to_owned(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("c3d.stream_encoding"),
        header.encoding.as_str().to_owned(),
    );
    if let Some(endian) = header.endianness {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("c3d.endianness"),
            endian.as_str().to_owned(),
        );
    }
    if let Some(ver) = &header.kernel_version {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("c3d.kernel_version"),
            ver.clone(),
        );
    }
    if let Some(build) = &header.build_tag {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("c3d.build"),
            build.clone(),
        );
    }
    if let Some(precision) = &header.precision {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("c3d.precision"),
            precision.clone(),
        );
    }
    if let Some(flags) = header.flags_byte {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("c3d.header_flags"),
            format!("0x{flags:02x}"),
        );
    }
    if header.compressed_flag {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("c3d.compression"),
            "zlib".to_owned(),
        );
    }
    if let Some(count) = header.declared_section_count {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("c3d.declared_section_count"),
            count.to_string(),
        );
    }
}

fn record_inventory_attributes(
    opened: &OpenedContainer<'_>,
    scan: &BodyScanResult,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("c3d.body_bytes"),
        scan.body_len.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("c3d.section_count"),
        scan.sections.len().to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("c3d.zlib_stream_count"),
        scan.zlib_streams.len().to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("c3d.raw_segment_count"),
        scan.raw_segments.len().to_string(),
    );
    if !opened.zip_members.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("c3d.zip_member_count"),
            opened.zip_members.len().to_string(),
        );
    }
    if let Some(primary) = &opened.zip_primary_member {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("c3d.zip_primary_member"),
            primary.clone(),
        );
    }
}

fn record_metadata_attributes(
    meta: &ModelMetadata,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    if let Some(name) = &meta.model_name {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("c3d.model_name"),
            name.clone(),
        );
    }
    if let Some(author) = &meta.author {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("c3d.author"),
            author.clone(),
        );
    }
    if let Some(app) = &meta.application {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("c3d.application"),
            app.clone(),
        );
    }
    if let Some(units) = &meta.units {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("c3d.units"),
            units.clone(),
        );
    }
    if let Some(schema) = &meta.schema {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("c3d.schema"),
            schema.clone(),
        );
    }
    if let Some(created) = &meta.created {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("c3d.created"),
            created.clone(),
        );
    }
    if let Some(comments) = &meta.comments {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("c3d.comments"),
            comments.clone(),
        );
    }
    if let Some(source_file) = &meta.source_file {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("c3d.source_file"),
            source_file.clone(),
        );
    }
}

fn record_object_attributes(
    scan: &BodyScanResult,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    if !scan.discovered_classes.is_empty() {
        let joined = scan
            .discovered_classes
            .iter()
            .copied()
            .collect::<Vec<_>>()
            .join(",");
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("c3d.object_classes"),
            joined,
        );
    }
}

fn record_pending_losses(header: &ParsedHeader, scan: &BodyScanResult, losses: &mut Vec<LossNote>) {
    let has_opaque_payload =
        scan.body_len > 0 || !scan.sections.is_empty() || !scan.zlib_streams.is_empty();
    if !has_opaque_payload {
        return;
    }

    let any_specific_family = scan.families.has_brep()
        || scan.families.has_curves()
        || scan.families.has_mesh()
        || scan.families.has_assembly()
        || scan.families.has_attributes();

    if scan.families.has_brep() || (header.canonical && !any_specific_family) {
        losses.push(C3dLossCode::BrepDecodePending.note(
            "C3D Labs B-rep topology and surfaces (MbSolid/MbFace/MbSurface) are not decoded into neutral geometry",
        ));
    }
    if scan.families.has_curves() {
        losses.push(C3dLossCode::CurvesDecodePending.note(
            "C3D Labs curves and wireframes (MbCurve/MbCurve3D/MbWireFrame) are not decoded into neutral geometry",
        ));
    }
    if scan.families.has_mesh() {
        losses.push(C3dLossCode::MeshDecodePending.note(
            "C3D Labs polygonal mesh payloads (MbMesh/MbGrid) are not decoded into neutral tessellation",
        ));
    }
    if scan.families.has_assembly() {
        losses.push(C3dLossCode::AssemblyDecodePending.note(
            "C3D Labs assembly hierarchy and instances (MbAssembly/MbInstance) are not decoded into neutral structure",
        ));
    }
    if scan.families.has_attributes() || (header.canonical && !any_specific_family) {
        losses.push(C3dLossCode::AttributesDecodePending.note(
            "C3D Labs object attributes, visual properties, and PMI (MbAttribute/MbColor/MbPmi) are not decoded",
        ));
    }
}

// SPDX-License-Identifier: Apache-2.0
//! Autodesk Navisworks (`.nwd`, `.nwc`) container inspection and L0 CADIR decode.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use std::collections::BTreeMap;

use cadmpeg_core::container::{
    CompressionMethod, ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel,
};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::{CadIr, ContainerKind, ContainerSummary, SourceFidelity, SourceMeta};

use crate::dialect::NwdDialect;
use crate::header::{self, ExplicitKind, HeaderFraming, OpenedContainer, ParsedHeader};
use crate::loss::NwdLossCode;
use crate::streams::{self, PublishMetadata, StreamScanResult};

/// Builds a [`ContainerSummary`] for `NwdCodec::inspect`.
pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let mut opened = header::open(ctx, root)?;
    let scan = streams::scan_body(
        ctx,
        opened.payload_view,
        opened.payload_offset,
        opened.header.has_lizlib,
        opened.summary_info_bytes.as_deref(),
        opened.publish_info_bytes.as_deref(),
        &mut opened.losses,
    )?;
    let dialect = classify_dialect(&opened.header, &scan);
    let container_kind = container_kind_for(opened.header.framing);
    let entries = build_container_entries(&opened, &scan);
    let notes = build_summary_notes(&opened, &scan, dialect);

    Ok(ContainerSummary::new(
        dialect.layers(build_declared_entries(&opened.header)),
        container_kind,
        entries,
        opened.losses,
        notes,
    ))
}

/// Decodes a Navisworks `.nwd` or `.nwc` container into CADIR v11 metadata
/// and explicit typed L0 losses.
pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let mut opened = header::open(ctx, root)?;
    let scan = if ctx.container_only() {
        let body_len = opened
            .payload_view
            .window()
            .get(opened.payload_offset..)
            .map_or(0, <[u8]>::len);
        StreamScanResult {
            body_len,
            ..StreamScanResult::default()
        }
    } else {
        streams::scan_body(
            ctx,
            opened.payload_view,
            opened.payload_offset,
            opened.header.has_lizlib,
            opened.summary_info_bytes.as_deref(),
            opened.publish_info_bytes.as_deref(),
            &mut opened.losses,
        )?
    };

    let dialect = classify_dialect(&opened.header, &scan);
    let mut attributes = BTreeMap::new();
    record_header_attributes(&opened.header, &mut attributes);
    record_inventory_attributes(&opened, &scan, &mut attributes);

    if !ctx.container_only() {
        record_metadata_attributes(&scan.metadata, &mut attributes);
        record_pending_losses(dialect, &opened.header, &scan, &mut opened.losses);
    }

    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(
        dialect.layers(build_declared_entries(&opened.header)),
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

fn container_kind_for(framing: HeaderFraming) -> ContainerKind {
    match framing {
        HeaderFraming::LcUStream | HeaderFraming::LabeledBinary => ContainerKind::Stream,
        HeaderFraming::CompoundFile => ContainerKind::Cfb,
    }
}

fn classify_dialect(header: &ParsedHeader, scan: &StreamScanResult) -> NwdDialect {
    if !header.canonical {
        return NwdDialect::Unknown;
    }
    match header.explicit_kind {
        Some(ExplicitKind::Nwc) => NwdDialect::Nwc,
        Some(ExplicitKind::Nwd) => NwdDialect::Nwd,
        None => {
            if scan.subsystems.has_cache_markers()
                && !scan.subsystems.has_publish_markers()
                && !scan.subsystems.has_viewpoints()
                && !scan.subsystems.has_clash_tests()
            {
                NwdDialect::Nwc
            } else {
                // PRONOM fmt/857..fmt/860 maps canonical `#LcUStream-V1.1 ... lichunk-...`
                // without cache-only indicators to Navisworks Document (.nwd).
                NwdDialect::Nwd
            }
        }
    }
}

fn build_declared_entries(header: &ParsedHeader) -> Vec<(NonBlankString, String)> {
    let mut declared = Vec::new();
    if let Some(ver) = &header.stream_version {
        declared.push((cadmpeg_core::nonblank_const!("version"), ver.clone()));
    }
    if let Some(chunk) = &header.chunk_format {
        declared.push((cadmpeg_core::nonblank_const!("chunk"), chunk.clone()));
    }
    if let Some(schema) = &header.product_schema {
        declared.push((cadmpeg_core::nonblank_const!("schema"), schema.clone()));
    }
    declared
}

fn build_container_entries(
    opened: &OpenedContainer<'_>,
    scan: &StreamScanResult,
) -> Vec<ContainerEntry> {
    let mut entries = Vec::new();

    if opened.header.framing == HeaderFraming::CompoundFile {
        for stream in &opened.cfb_streams {
            let role = if stream.path == header::SUMMARY_INFO_STREAM
                || stream.path == header::PUBLISH_INFO_STREAM
            {
                ContainerRole::Metadata
            } else {
                ContainerRole::CompoundStream
            };
            entries.push(ContainerEntry {
                name: stream.path.clone(),
                role,
                storage: EntryStorage::verbatim(VerbatimLabel::None, stream.size),
                attributes: BTreeMap::new(),
            });
        }
    }

    if opened.payload_offset > 0 {
        let mut attrs = BTreeMap::new();
        attrs.insert(
            "framing".to_owned(),
            opened.header.framing.as_str().to_owned(),
        );
        if let Some(ver) = &opened.header.stream_version {
            attrs.insert("stream_version".to_owned(), ver.clone());
        }
        entries.push(ContainerEntry {
            name: "header".to_owned(),
            role: ContainerRole::Metadata,
            storage: EntryStorage::verbatim(
                VerbatimLabel::None,
                u64_from_index(opened.payload_offset),
            ),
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

fn build_summary_notes(
    opened: &OpenedContainer<'_>,
    scan: &StreamScanResult,
    dialect: NwdDialect,
) -> Vec<String> {
    let mut notes = Vec::new();
    notes.push(format!(
        "Navisworks {} container (dialect: {}, body: {} byte(s), zlib streams: {}, raw segments: {})",
        opened.header.framing.as_str(),
        dialect.as_str(),
        scan.body_len,
        scan.zlib_streams.len(),
        scan.raw_segments.len(),
    ));
    if !opened.header.header_line.is_empty() {
        notes.push(format!("header: {}", opened.header.header_line));
    }
    if scan.metadata.password_protected {
        notes.push("document declares password protection (not decrypted)".to_owned());
    }
    if let Some(expiry) = &scan.metadata.expiry_date {
        notes.push(format!("document declares publish expiry: {expiry}"));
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
        cadmpeg_core::nonblank_const!("nwd.container_framing"),
        header.framing.as_str().to_owned(),
    );
    if let Some(ver) = &header.stream_version {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.stream_version"),
            ver.clone(),
        );
    }
    if let Some(mode) = &header.mode {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.stream_mode"),
            mode.clone(),
        );
    }
    if let Some(precision) = &header.precision {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.precision"),
            precision.clone(),
        );
    }
    if let Some(build) = &header.build {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.build"),
            build.clone(),
        );
    }
    if let Some(chunk) = &header.chunk_format {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.chunk_format"),
            chunk.clone(),
        );
    }
    if let Some(schema) = &header.product_schema {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.product_schema"),
            schema.clone(),
        );
    }
    if header.has_lizlib {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.compression"),
            "lizlib".to_owned(),
        );
    }
}

fn record_inventory_attributes(
    opened: &OpenedContainer<'_>,
    scan: &StreamScanResult,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("nwd.body_bytes"),
        scan.body_len.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("nwd.zlib_stream_count"),
        scan.zlib_streams.len().to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("nwd.raw_segment_count"),
        scan.raw_segments.len().to_string(),
    );
    if !opened.cfb_streams.is_empty() {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.cfb_stream_count"),
            opened.cfb_streams.len().to_string(),
        );
    }
}

fn record_metadata_attributes(
    meta: &PublishMetadata,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    if let Some(title) = &meta.title {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.title"),
            title.clone(),
        );
    }
    if let Some(author) = &meta.author {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.author"),
            author.clone(),
        );
    }
    if let Some(publisher) = &meta.publisher {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.publisher"),
            publisher.clone(),
        );
    }
    if let Some(copyright) = &meta.copyright {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.copyright"),
            copyright.clone(),
        );
    }
    if let Some(subject) = &meta.subject {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.subject"),
            subject.clone(),
        );
    }
    if let Some(published_for) = &meta.published_for {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.published_for"),
            published_for.clone(),
        );
    }
    if let Some(comments) = &meta.comments {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.comments"),
            comments.clone(),
        );
    }
    if let Some(keywords) = &meta.keywords {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.keywords"),
            keywords.clone(),
        );
    }
    if let Some(source_file) = &meta.source_file {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.source_file"),
            source_file.clone(),
        );
    }
    if meta.password_protected {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.password_protected"),
            "true".to_owned(),
        );
    }
    if let Some(display) = meta.display_at_password {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.display_at_password"),
            display.to_string(),
        );
    }
    if let Some(expiry) = &meta.expiry_date {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.expiry_date"),
            expiry.clone(),
        );
    }
    if let Some(resave) = meta.may_be_resaved {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.may_be_resaved"),
            resave.to_string(),
        );
    }
    if let Some(prevent) = meta.prevent_property_export {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("nwd.prevent_property_export"),
            prevent.to_string(),
        );
    }
}

fn record_pending_losses(
    dialect: NwdDialect,
    header: &ParsedHeader,
    scan: &StreamScanResult,
    losses: &mut Vec<LossNote>,
) {
    if scan.metadata.password_protected {
        losses.push(NwdLossCode::PasswordProtected.note(
            "Navisworks document declares password protection; protected payload is not decrypted",
        ));
    }
    if let Some(expiry) = &scan.metadata.expiry_date {
        losses.push(NwdLossCode::ExpiryPresent.note(format!(
            "Navisworks document declares publish expiry date `{expiry}`"
        )));
    }

    let has_opaque_payload = scan.body_len > 0 || !scan.zlib_streams.is_empty();
    if dialect == NwdDialect::Unknown {
        losses.push(NwdLossCode::SourceDialectUnverified.note(
            "Navisworks header is not a canonical verified dialect; read with residual framing",
        ));
        if !has_opaque_payload {
            return;
        }
    }

    if scan.subsystems.has_scene_graph() || (header.canonical && has_opaque_payload) {
        losses.push(NwdLossCode::SceneGraphDecodePending.note(
            "Navisworks opaque scene graph and model hierarchy are not decoded into neutral structure",
        ));
    }
    if scan.subsystems.has_geometry() || (header.canonical && has_opaque_payload) {
        losses.push(NwdLossCode::GeometryDecodePending.note(
            "Navisworks tessellated geometry fragments and bounding volumes are not decoded into neutral geometry",
        ));
    }
    if scan.subsystems.has_viewpoints() {
        losses.push(
            NwdLossCode::ViewpointsDecodePending
                .note("Navisworks saved viewpoints, animations, and redlines are not decoded"),
        );
    }
    if scan.subsystems.has_clash_tests() {
        losses.push(
            NwdLossCode::ClashTestsDecodePending
                .note("Navisworks Clash Detective test definitions and results are not decoded"),
        );
    }
    if scan.subsystems.has_property_tables() || (header.canonical && has_opaque_payload) {
        losses
            .push(NwdLossCode::PropertyTablesDecodePending.note(
                "Navisworks object property categories and attribute tables are not decoded",
            ));
    }
}

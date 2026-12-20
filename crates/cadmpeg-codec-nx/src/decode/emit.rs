// SPDX-License-Identifier: Apache-2.0
//! Source metadata and retained XT stream records for NX decode.
//!
//! Topology projection, annotation emission, and the unknown-record builder
//! live in `cadmpeg_parasolid::xt::project`. This module keeps the NX container
//! census, the retained-byte charges, and the source metadata built from the
//! container scan.

use super::jpeg::jpeg_dimensions;
use super::Scan;
use crate::parasolid::{Stream, StreamKind};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::SourceMeta;
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_parasolid::xt::graph::ParsedStreams;
use cadmpeg_parasolid::xt::identity::XtIdScope;
use cadmpeg_parasolid::xt::project::unknown_stream_record;
use std::collections::BTreeMap;
use std::fmt::Display;

/// Identity scope of the retained stream records in this container.
fn retained_stream_scope() -> Result<XtIdScope, CodecError> {
    XtIdScope::new("nx", "container")
}

pub(super) fn unknown_stream(
    ctx: &DecodeContext<'_>,
    si: usize,
    stream: &Stream,
) -> Result<UnknownRecord, CodecError> {
    ctx.retain_bytes(
        cadmpeg_core::decode::u64_from_index(stream.inflated.len()),
        "retain NX unknown stream",
    )?;
    unknown_stream_record(
        &retained_stream_scope()?,
        super::xt_host::NX_PROFILES
            .identity
            .kind(cadmpeg_parasolid::xt::identity::XtIdentityKind::RetainedStream),
        si,
        stream.file_offset,
        &stream.inflated,
        Some(stream.inflated.clone()),
    )
}

pub(super) fn retain_unknown_stream_data(
    ctx: &DecodeContext<'_>,
    stream: &Stream,
    unknown: &mut UnknownRecord,
) -> Result<(), CodecError> {
    if unknown.data().is_none() {
        ctx.retain_bytes(
            cadmpeg_core::decode::u64_from_index(stream.inflated.len()),
            "retain NX unknown stream",
        )?;
        unknown.retain_data(stream.inflated.clone());
    }
    Ok(())
}

/// Builds source metadata from classified layers and the container scan.
pub(super) fn source_meta(
    scan: &Scan,
    dialects: &DialectLayers,
    parsed: Option<&ParsedStreams<'_>>,
) -> Result<SourceMeta, cadmpeg_core::CodecError> {
    let mut attributes = BTreeMap::new();
    for (index, path) in scan
        .container
        .external_reference_paths()
        .into_iter()
        .enumerate()
    {
        insert_source_attribute(
            &mut attributes,
            format_args!("external_reference.{index}"),
            path,
        );
    }
    let mut preview_count = 0usize;
    for entry in scan
        .container
        .entries
        .iter()
        .filter(|entry| entry.name == "/Root/images/preview")
    {
        let Some((offset, size)) = entry.file_span() else {
            continue;
        };
        let (Ok(start), Ok(size)) = (usize::try_from(offset), usize::try_from(size)) else {
            continue;
        };
        let Some(end) = start.checked_add(size) else {
            continue;
        };
        let Some(payload) = scan.container.data.get(start..end) else {
            continue;
        };
        let Some((width, height, precision, components)) = jpeg_dimensions(payload) else {
            continue;
        };
        insert_source_attribute(
            &mut attributes,
            format_args!("jpeg_preview_{preview_count}_width"),
            width,
        );
        insert_source_attribute(
            &mut attributes,
            format_args!("jpeg_preview_{preview_count}_height"),
            height,
        );
        insert_source_attribute(
            &mut attributes,
            format_args!("jpeg_preview_{preview_count}_precision"),
            precision,
        );
        insert_source_attribute(
            &mut attributes,
            format_args!("jpeg_preview_{preview_count}_components"),
            components,
        );
        preview_count += 1;
    }
    for (index, (ordinal, stream)) in scan
        .streams
        .iter()
        .enumerate()
        .filter(|(_, stream)| stream.kind() == StreamKind::Deltas)
        .enumerate()
    {
        let uncached;
        let owner = if let Some(owner) = parsed.and_then(|parsed| parsed.deltas(ordinal)) {
            owner
        } else {
            uncached = cadmpeg_parasolid::records::DeltasRecords::read(&stream.inflated)?;
            &uncached
        };
        insert_source_attribute(
            &mut attributes,
            format_args!("deltas.{index}.grammar"),
            "sequential_owned_records",
        );
        if let cadmpeg_parasolid::records::deltas::DeltasEnd::Stopped { reason, .. } = owner.end() {
            insert_source_attribute(
                &mut attributes,
                format_args!("deltas.{index}.stop_reason"),
                format_args!("{reason:?}"),
            );
        }
    }
    Ok(SourceMeta::classified(
        dialects.clone(),
        cadmpeg_core::text::named_entries("the nx part", attributes)?,
    ))
}

fn insert_source_attribute(
    attributes: &mut BTreeMap<String, String>,
    key: impl Display,
    value: impl Display,
) {
    attributes.insert(key.to_string(), value.to_string());
}

#[cfg(test)]
mod tests {
    use super::{retained_stream_scope, source_meta, unknown_stream, ParsedStreams};
    use crate::container::Container;
    use crate::decode::Scan;
    use crate::parasolid::Stream;
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_core::CodecError;

    fn empty_source_scan() -> Scan<'static> {
        Scan {
            container: Container {
                data: Vec::new().into(),
                layout: crate::container::test_modern_layout(0x06),
                entries: Vec::new(),
                fastload_table: None,
                indexed_section_layouts: std::sync::OnceLock::new(),
                om_section_cache: std::sync::OnceLock::new(),
            },
            streams: Vec::new(),
            untyped: std::cell::RefCell::default(),
        }
    }

    #[test]
    fn unknown_stream_metadata_preserves_identity_and_digest() {
        let scope = retained_stream_scope().expect("container identity scope");
        let bytes = vec![7];

        let unknown = cadmpeg_parasolid::xt::project::unknown_stream_record(
            &scope,
            "parasolid",
            0,
            0,
            &bytes,
            None,
        )
        .expect("unknown stream record");
        assert_eq!(unknown.id().as_str(), "nx:container:parasolid#0");
        assert_eq!(unknown.offset(), 0);
        assert_eq!(unknown.data(), None);
        let wire = json::to_value(&unknown).unwrap();
        assert_eq!(
            wire["retention"]["sha256"],
            cadmpeg_ir::hash::sha256_hex(&bytes)
        );
    }

    #[test]
    fn source_meta_reuses_the_prepared_delta_census() {
        let mut scan = empty_source_scan();
        scan.streams.push(Stream {
            mesh_file: None,
            file_offset: 0,
            consumed: 0,
            compressed: true,
            inflated: Vec::new(),
            body: crate::parasolid::StreamBody::Preview,
        });
        scan.streams.push(Stream {
            mesh_file: None,
            file_offset: 0,
            consumed: 0,
            compressed: true,
            inflated: vec![0xaa; 50_000],
            body: crate::parasolid::StreamBody::Parasolid {
                subtype: cadmpeg_parasolid::xt::XtKind::Deltas,
                schema: None,
            },
        });
        let (dialects, _) = crate::dialect::classify_layers(&scan).into_report_parts();
        let xt_streams = crate::parasolid::xt_streams(&scan.streams);
        let parsed = ParsedStreams::parse(
            &xt_streams,
            &cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout,
        )
        .expect("prepared delta census");
        let expected = source_meta(&scan, &dialects, None).expect("uncached source metadata");
        let actual = source_meta(&scan, &dialects, Some(&parsed))
            .expect("source metadata reads the existing census");
        assert_eq!(
            json::to_value(actual).expect("source metadata"),
            json::to_value(expected).expect("source metadata")
        );
    }

    #[test]
    fn unknown_stream_copy_refuses_when_retained_budget_is_exhausted() {
        crate::test_support::with_decode_context_over(
            &[0],
            |policy| {
                policy.limits.max_retained_bytes = 2;
            },
            |ctx| {
                let stream = Stream {
                    mesh_file: None,
                    file_offset: 0,
                    consumed: 0,
                    compressed: true,
                    inflated: vec![1, 2, 3],
                    body: crate::parasolid::StreamBody::Parasolid {
                        subtype: cadmpeg_parasolid::xt::XtKind::Partition,
                        schema: None,
                    },
                };

                assert!(matches!(
                    unknown_stream(ctx, 0, &stream),
                    Err(CodecError::ResourceLimit(limit))
                        if limit.dimension == cadmpeg_core::decode::ResourceDimension::RetainedBytes
                            && limit.operation == "retain NX unknown stream"
                ));
            },
        );
    }
}

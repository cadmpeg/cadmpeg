// SPDX-License-Identifier: Apache-2.0
//! Source metadata and retained XT stream records for NX decode.
//!
//! Topology projection, annotation emission, and the unknown-record builder
//! live in `cadmpeg_parasolid::xt::project`. This module keeps the NX container
//! census, the retained-byte charges, and the source metadata built from the
//! container scan.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::parasolid::{Stream, StreamKind};
use crate::scan::Scan;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::SourceMeta;
use cadmpeg_parasolid::xt::graph::ParsedStreams;
use cadmpeg_parasolid::xt::identity::XtIdScope;
use cadmpeg_parasolid::xt::project::unknown_stream_record;
use std::collections::BTreeMap;
use std::fmt::Display;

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
    let mut retained = false;
    cadmpeg_parasolid::xt::XtDecode::retain_stream_once(
        ctx,
        &mut retained,
        &stream.inflated,
        "retain NX unknown stream",
        unknown,
    )
}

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
        let Some((_, payload)) = entry.payload_in(&scan.container.data) else {
            continue;
        };
        let Some(frame) = cadmpeg_core::image::JpegFrame::read(payload) else {
            continue;
        };
        insert_source_attribute(
            &mut attributes,
            format_args!("jpeg_preview_{preview_count}_width"),
            frame.width,
        );
        insert_source_attribute(
            &mut attributes,
            format_args!("jpeg_preview_{preview_count}_height"),
            frame.height,
        );
        insert_source_attribute(
            &mut attributes,
            format_args!("jpeg_preview_{preview_count}_precision"),
            frame.precision,
        );
        insert_source_attribute(
            &mut attributes,
            format_args!("jpeg_preview_{preview_count}_components"),
            frame.components,
        );
        preview_count = preview_count
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("NX JPEG preview count overflow"))?;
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
    use super::unknown_stream;
    use crate::parasolid::Stream;
    use cadmpeg_core::CodecError;

    #[test]
    fn unknown_stream_copy_refuses_when_retained_budget_is_exhausted() {
        cadmpeg_core::decode::test_support::with_decode_context_over(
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

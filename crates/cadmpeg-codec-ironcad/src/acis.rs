// SPDX-License-Identifier: Apache-2.0
//! ACIS kernel records of `Brep Data`.

use cadmpeg_asm::brep::{decode_with_header, AsmBrep, DecodePurpose};
use cadmpeg_asm::ids::IdFormat;
use cadmpeg_asm::kernel_header::{BinaryHeader, KernelFamily, KernelHeader};
use cadmpeg_asm::sab::{frame_solved, PartitionEnd};
use cadmpeg_asm::sat;
use cadmpeg_asm::stream_error::{StreamError, StreamFailure, StreamFormat};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::unknown::part::Cause;

pub(crate) const ID_FORMAT: IdFormat = cadmpeg_asm::asm_format!("ironcad");

pub(crate) struct AcisFailure {
    pub(crate) cause: Cause,
    pub(crate) error: CodecError,
}

impl AcisFailure {
    fn unreadable(error: CodecError) -> Self {
        Self {
            cause: Cause::Unreadable,
            error,
        }
    }
}

pub(crate) struct DecodedAcis {
    pub(crate) brep: AsmBrep,
    pub(crate) extensions: Option<String>,
    pub(crate) unread: Option<usize>,
}

pub(crate) struct DecodedTextAcis {
    pub(crate) brep: AsmBrep,
    pub(crate) header: KernelHeader,
    pub(crate) terminator: KernelFamily,
    pub(crate) unread: Option<usize>,
}

pub(crate) fn decode_text(
    ctx: &DecodeContext<'_>,
    bytes: View<'_>,
    stream: &str,
) -> Result<DecodedTextAcis, AcisFailure> {
    let bytes = bytes.window();
    let parsed = sat::parse(ctx, bytes).map_err(|failure| {
        AcisFailure::unreadable(failure.into_codec_error(ctx, |error| {
            CodecError::malformed(format_args!("ACIS SAT framing failed: {error}"))
        }))
    })?;
    let header = parsed.header.as_kernel_header();
    let brep = decode_with_header(
        ctx,
        &parsed.records,
        bytes,
        Some(&header),
        stream,
        ID_FORMAT,
        DecodePurpose::Model,
    )
    .map_err(|error| AcisFailure {
        cause: Cause::Undecoded,
        error,
    })?;
    Ok(DecodedTextAcis {
        brep,
        header,
        terminator: parsed.terminator,
        unread: parsed.unread.map(|span| span.start),
    })
}

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    bytes: View<'_>,
    header: &BinaryHeader,
    stream: &str,
) -> Result<DecodedAcis, AcisFailure> {
    let bytes = bytes.window();
    let start = header.record_stream_start(bytes).ok_or_else(|| {
        AcisFailure::unreadable(CodecError::malformed("ACIS record has no record stream"))
    })?;
    let solved = frame_solved(ctx, bytes, start, header)
        .and_then(|solved| {
            if solved.end == PartitionEnd::Unmarked && header.metadata.has_extended_records() {
                return Err(StreamFailure::from(StreamError {
                    format: StreamFormat::Binary,
                    offset: solved.limit,
                    reason: format!(
                        "record stream ends without `{}`",
                        header.family.end_record()
                    ),
                }));
            }
            Ok(solved)
        })
        .map_err(|failure| {
            AcisFailure::unreadable(failure.into_codec_error(ctx, |error| {
                CodecError::malformed(format_args!("ACIS SAB framing failed: {error}"))
            }))
        })?;
    let brep = decode_with_header(
        ctx,
        &solved.records,
        bytes,
        Some(&header.metadata),
        stream,
        ID_FORMAT,
        DecodePurpose::Model,
    )
    .map_err(|error| AcisFailure {
        cause: Cause::Undecoded,
        error,
    })?;
    Ok(DecodedAcis {
        brep,
        extensions: solved.removed.loss_text(),
        unread: solved.unread(),
    })
}

pub(crate) fn qualify(
    ctx: &DecodeContext<'_>,
    brep: AsmBrep,
    namespace: &str,
) -> Result<AsmBrep, CodecError> {
    let prefix = format!("{ID_FORMAT}:");
    let mut map = IdentityMap::new(|source: &str| {
        let suffix = source.strip_prefix(prefix.as_str()).unwrap_or(source);
        Ok(format!("{ID_FORMAT}:brep/{namespace}/{suffix}"))
    });
    let rewritten = brep.rewrite_identities(ctx, &mut map);
    map.finish()?;
    rewritten
}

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
    pub(crate) unread_tail: Option<String>,
}

pub(crate) struct DecodedTextAcis {
    pub(crate) brep: AsmBrep,
    pub(crate) header: KernelHeader,
    pub(crate) terminator: KernelFamily,
    pub(crate) extensions: Option<String>,
    pub(crate) unread: Option<usize>,
    pub(crate) framing: Vec<sat::StreamDiagnostic>,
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
        extensions: parsed.removed.loss_text(),
        unread: parsed.unread.map(|span| span.start),
        framing: parsed.framing,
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
        unread_tail: solved.unread_tail_loss(),
    })
}

#[cfg(test)]
mod tests {
    use super::{decode, decode_text};
    use cadmpeg_asm::sat::StreamDiagnosticKind;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    #[test]
    fn decode_text_forwards_shared_pcurve_unit_conflict_diagnostic() {
        let source = "700 0 1 0\n\
4 ACIS 3 7.0 9 Synthetic\n\
25.4 1e-6 1e-10\n\
body $-1 -1 $-1 $1 $-1 $-1 #\n\
lump $-1 -1 $-1 $-1 $2 $0 #\n\
shell $-1 -1 $-1 $-1 $-1 $3 $-1 $1 #\n\
face $-1 -1 $-1 $4 $5 $2 $-1 $7 forward single #\n\
face $-1 -1 $-1 $-1 $6 $2 $-1 $8 forward single #\n\
loop $-1 -1 $-1 $-1 $9 $3 #\n\
loop $-1 -1 $-1 $-1 $10 $4 #\n\
plane-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #\n\
cone-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0 1 I I 0 1 1 forward I I I I #\n\
coedge $-1 -1 $-1 $9 $9 $-1 $-1 forward $5 $11 #\n\
coedge $-1 -1 $-1 $10 $10 $-1 $-1 forward $6 $11 #\n\
pcurve $-1 -1 $-1 0 forward { exp_par_cur nubs 1 open 2 0 1 1 1 0 0 1 0 0 null_surface } 0 0 #\n\
End-of-ACIS-data\n"
            .as_bytes();
        let arena = DecodeArena::new();
        let (ctx, view) =
            DecodeContext::from_root_bytes(source, &arena, &DecodePolicy::service()).unwrap();
        let decoded = decode_text(&ctx, view, "stream").unwrap_or_else(|_| panic!("decodes"));
        assert!(
            decoded
                .framing
                .iter()
                .any(|d| d.kind == StreamDiagnosticKind::SharedPcurveUnit),
            "expected SharedPcurveUnit diagnostic, got {:?}",
            decoded.framing
        );
    }

    #[test]
    fn decode_reports_unread_tail_loss_on_truncated_sab() {
        let mut bytes = Vec::from(cadmpeg_asm::acis_header::MAGIC.as_slice());
        for value in [21_800_u32, 0, 2, 0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in ["ACIS", "218.0 synthetic", "Synthetic"] {
            bytes.push(0x07);
            bytes.push(u8::try_from(value.len()).expect("short string"));
            bytes.extend_from_slice(value.as_bytes());
        }
        for value in [10.0_f64, 1.0e-6, 1.0e-10] {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(b"\x0d\x04body\x0c");
        bytes.extend_from_slice(&(-1_i32).to_le_bytes());
        bytes.push(0x11);
        bytes.extend_from_slice(b"\x0d\x05point\x06\x00\x01\x02");
        let header = cadmpeg_asm::acis_header::parse(&bytes).expect("ACIS header");
        let arena = DecodeArena::new();
        let (ctx, view) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();
        let decoded = decode(&ctx, view, &header, "stream").unwrap_or_else(|_| panic!("decodes"));
        assert!(
            decoded
                .unread_tail
                .is_some_and(|msg| msg.contains("truncated")),
            "expected unread tail loss mentioning truncation"
        );
    }

    #[test]
    fn decode_keeps_extended_records_and_reports_unmarked_end() {
        let mut bytes = Vec::from(cadmpeg_asm::acis_header::MAGIC.as_slice());
        for value in [2_200_u32, 0, 2, 0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in ["ACIS", "22.0 synthetic", "Synthetic"] {
            bytes.push(0x07);
            bytes.push(u8::try_from(value.len()).expect("short string"));
            bytes.extend_from_slice(value.as_bytes());
        }
        for value in [10.0_f64, 1.0e-6, 1.0e-10] {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(0x0a);
        bytes.push(0x07);
        bytes.push(0);
        bytes.extend_from_slice(b"\x0d\x09body%");
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.push(0x0c);
        bytes.extend_from_slice(&(-1_i32).to_le_bytes());
        bytes.push(0x11);
        let header = cadmpeg_asm::acis_header::parse(&bytes).expect("extended ACIS header");
        assert!(header.metadata.has_extended_records());
        let arena = DecodeArena::new();
        let (ctx, view) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();
        let decoded = decode(&ctx, view, &header, "stream").expect("keeps complete record");
        assert!(decoded.unread_tail.is_some());
        assert!(decoded.unread.is_some());
    }
}

// SPDX-License-Identifier: Apache-2.0
//! SLDPRT target resolution, write dispatch, and the row each write is.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    carried_source_losses, edit_dropped, edit_dropped_note,
    target::{ResolvedWrite, WrittenRow},
    EncodeInput, ExportBody, WritePath,
};
use cadmpeg_ir::diff::ArenaKind;
use cadmpeg_ir::document::{ArenaName, CadIr};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::export::SynthesisCause;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::EntityKind;

use crate::loss::SldprtLossCode;
use crate::writer::SourceInput;
use crate::{
    source_records, HistoryDropped, ReplaySkipped, RetainedRecords, SemanticFidelity, SemanticPath,
    SldprtCodec, Written,
};

/// Resolve the request against the source, then plan the export it names.
///
/// `Explicit(id)` refuses an id outside the synthesis catalog, and is
/// otherwise the replay law's compare: replaying the retained image is
/// eligible exactly when `id` is the source's dialect.
///
/// `Inherit` asks for preservation instead: a valid retained image replays
/// whatever dialect the source is, every versioned row included, which this
/// writer could never synthesize. Where the image is not usable the semantic
/// writer still preserves the dialect whenever the retained blocks carry the
/// source's own `swSolidWorks` envelope, because that envelope is passed
/// through unchanged. Where neither holds, the write lands on the row the
/// emitted envelope states, and the sealed encoder names that row and charges
/// the displacement (§3.4, Refusals).
///
/// The catalog default supplies the target only when there is nothing to
/// inherit: the document has no source, or a source of another format.
///
/// A part given no sidecar is synthesized.
pub(crate) fn plan(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    input: EncodeInput<'_>,
    resolved: &ResolvedWrite<'_>,
) -> Result<ExportBody, CodecError> {
    let source = input
        .fidelity
        .and_then(|fidelity| fidelity.retained_record(crate::SOURCE_IMAGE_ID))
        .and_then(|record| record.data())
        .map(SourceInput::new);
    let (written, bytes, declined) = write(ctx, token, input, resolved, source.as_ref())?;
    Ok(finish(input, declined, &written, bytes))
}

/// Write the file in the first path of §3.4 that writes it: replay, patch,
/// synthesis, then the source part as stored.
///
/// [`write_first`] replays, patches, or synthesizes. Where it refuses for any
/// reason but a resource ceiling or the destination, or where it misses the
/// source dialect, the writer uses the synthesis without `SolidWorks` history.
/// Where that refuses too, or misses the dialect, a preserved source is written as
/// its retained image, without the document's edits, and charges
/// `export:edit.dropped` naming each edited record ([`stored_losses`]).
/// Without a retained image the first write's result stands. The third value
/// is why the patch declined the document a synthesis wrote. `source` is the
/// retained source image as input of the encode.
fn write(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    input: EncodeInput<'_>,
    resolved: &ResolvedWrite<'_>,
    source: Option<&SourceInput<'_>>,
) -> Result<(Written, Vec<u8>, Option<String>), CodecError> {
    let target = resolved.target_id();
    let preserves = resolved.preserves_source();
    let attempt = || write_first(ctx, token, input, resolved, source);
    let (first, reusable) = if preserves && input.fidelity.is_none() {
        // A second parse of generated XML can exhaust the session. Only an
        // empty trace lets us omit the retry without changing its charges.
        let (first, trace) = ctx.record_trace(attempt);
        let uncharged = ctx.resource_refusal().is_none() && trace.retained_bytes_estimate() == 0;
        (first, uncharged)
    } else {
        (attempt(), false)
    };
    let first = first.map(|(written, bytes)| (written, bytes, None));
    let reason = match &first {
        Ok((Written::Semantic { dialect, .. }, _, _)) if preserves && dialect != target => Some(
            format!("lands on dialect {dialect}, not the source's {target}"),
        ),
        Ok(_) | Err(CodecError::ResourceLimit(_)) => None,
        Err(error) => Some(format!("refuses it ({error})")),
    };
    let Some(reason) = reason else {
        return first;
    };
    let stored = source.filter(|_| preserves);
    let declined = if preserves {
        format!("the write onto the retained source {reason}")
    } else {
        format!("the write with the SolidWorks history {reason}")
    };
    if reusable {
        if let Ok((mut written, bytes, _)) = first {
            drop_history(&mut written, false);
            return Ok((written, bytes, Some(declined)));
        }
    }
    let synthesis =
        match SldprtCodec::synthesize(input.ir, SemanticFidelity::NotConsumed, ctx, token) {
            Ok((Written::Semantic { dialect, .. }, _))
                if stored.is_some() && dialect != *target =>
            {
                format!("lands on dialect {dialect}")
            }
            Ok((mut written, bytes)) => {
                drop_history(&mut written, preserves && input.fidelity.is_some());
                return Ok((written, bytes, Some(declined)));
            }
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => format!("refuses it ({error})"),
        };
    let Some(image) = stored else {
        return first;
    };
    let why = format!("{declined}, and the synthesis without the SolidWorks history {synthesis}");
    let losses = stored_losses(ctx, token, input.ir, image, &why)?;
    Ok((Written::Stored { losses }, image.bytes().to_vec(), None))
}

/// The `export:edit.dropped` losses of `ir` written as its stored part
/// `image` for the reason `why`: one per arena, naming each record that `ir`
/// adds, removes or edits against the stored part as a full decode reads it.
/// Where the image does not decode for any reason
/// but a resource ceiling, or no record differs, one loss names the file.
fn stored_losses(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
    image: &SourceInput<'_>,
    why: &str,
) -> Result<Vec<LossNote>, CodecError> {
    let reason = format!(
        "keeps the edits of these records as stored ({}): {why}",
        crate::SOURCE_IMAGE_ID
    );
    let source = image
        .baseline(ctx, token)
        .and_then(|source| source.comparison(ctx));
    let losses = match source {
        Ok(source) => cadmpeg_ir::diff::diff(source.ir(), ir)
            .per_arena
            .into_iter()
            .filter_map(|arena| {
                let kind = match arena.kind {
                    ArenaKind::Registered(name) => ArenaName::ALL
                        .iter()
                        .position(|candidate| *candidate == name)
                        .map_or(EntityKind::DesignFeature, |index| EntityKind::ALL[index]),
                    _ => EntityKind::DesignFeature,
                };
                edit_dropped(
                    kind,
                    "SLDPRT",
                    &reason,
                    arena
                        .added
                        .into_iter()
                        .chain(arena.removed)
                        .chain(arena.modified.into_iter().map(|entity| entity.id)),
                )
            })
            .collect::<Vec<_>>(),
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => Vec::new(),
    };
    if !losses.is_empty() {
        return Ok(losses);
    }
    Ok(vec![edit_dropped_note(
        EntityKind::DesignFeature,
        format!(
            "The SLDPRT output is the source part as stored ({}), without the document's edits: \
             {why}.",
            crate::SOURCE_IMAGE_ID
        ),
    )])
}

fn drop_history(written: &mut Written, sidecar: bool) {
    if let Written::Semantic {
        fidelity,
        history_dropped,
        ..
    } = written
    {
        *fidelity = SemanticFidelity::NotConsumed;
        *history_dropped = Some(Box::new(HistoryDropped { sidecar }));
    }
}

/// Run replay when the target equals the source row; otherwise run the
/// semantic writer and let its emitted envelope state the resulting row.
fn write_first(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    input: EncodeInput<'_>,
    resolved: &ResolvedWrite<'_>,
    source: Option<&SourceInput<'_>>,
) -> Result<(Written, Vec<u8>), CodecError> {
    let replay_eligible = resolved.preserves_source();
    match input.fidelity {
        Some(value) if replay_eligible => {
            let records = source_records(input.ir, value)?;
            let edited = input.edited(ctx)?;
            let mut bytes = Vec::new();
            let written = SldprtCodec::write_preserved_with_annotations(
                input.ir,
                value,
                edited,
                RetainedRecords {
                    records: &records,
                    input: source,
                },
                ctx,
                token,
                &mut bytes,
            )?;
            Ok((written, bytes))
        }
        None if replay_eligible => SldprtCodec::synthesize(
            input.ir,
            SemanticFidelity::ReplaySkipped(ReplaySkipped::ImageMissing),
            ctx,
            token,
        ),
        _ => SldprtCodec::synthesize(input.ir, SemanticFidelity::NotConsumed, ctx, token),
    }
}

/// The row a semantic write is: the dialect its emitted `swSolidWorks`
/// envelope states.
fn written_row(written: &Written) -> Option<WrittenRow> {
    let Written::Semantic { dialect, .. } = written else {
        return None;
    };
    Some(WrittenRow {
        target: dialect.clone(),
        reason: "the swSolidWorks envelope this writer emits states this row".to_owned(),
    })
}

fn finish(
    input: EncodeInput<'_>,
    declined: Option<String>,
    written: &Written,
    bytes: Vec<u8>,
) -> ExportBody {
    let write_path = written.path();
    let mut losses: Vec<_> = written
        .replay_skipped()
        .filter(|(path, reason)| {
            *path == SemanticPath::Patched && *reason == ReplaySkipped::ImageMissing
        })
        .map(|_| {
            SldprtLossCode::SourcePreservedImageUnavailable.note(
                "preserved SLDPRT source image is unavailable; wrote from retained source records with semantic patches, without the edits of design records",
            )
        })
        .into_iter()
        .collect();
    if let Written::Semantic {
        coverage,
        unwritten,
        losses: written_losses,
        ..
    } = written
    {
        losses.extend(written_losses.iter().cloned());
        // An unknown carrier cannot be generated. A successful semantic write
        // with one therefore retained or patched its native partition.
        let regenerated_brep = coverage.pcurves
            != cadmpeg_ir::codec::write::ArenaDisposition::Written
            && !super::requires_native_partition(input.ir);
        losses.extend(super::accounting::losses(input.ir, regenerated_brep));
        losses.extend(unwritten.notes());
    }
    if let Written::Stored { losses: stored } = written {
        losses.extend(stored.iter().cloned());
    }
    let synthesis_cause = declined
        .filter(|_| matches!(write_path, WritePath::Synthesized { .. }))
        .map(|reason| SynthesisCause::PatchDeclined { reason });
    losses.extend(carried_source_losses(input.fidelity, &write_path));
    let path_note = match &write_path {
        WritePath::VerbatimReplay if matches!(written, Written::Stored { .. }) => {
            "preserved source part replayed verbatim without the document's edits"
        }
        WritePath::VerbatimReplay => "preserved source container replayed verbatim",
        WritePath::Patched { .. } => "preserved source container replayed with semantic patches",
        WritePath::Synthesized { .. } => "source container regenerated from IR",
    };
    // The SLDPRT form holds no cage, so the census counts no cage body (§5.6).
    let cageless = cadmpeg_ir::codec::write::without_cage_bodies(input.ir);
    {
        let mut body = ExportBody::new(
            bytes,
            cadmpeg_ir::report::export::EntityCensus {
                basis: cadmpeg_ir::report::export::CensusBasis::IrArenas,
                counts: cageless.as_ref().unwrap_or(input.ir).census(),
            },
            write_path,
            written.coverage(),
            written.native(),
        );
        body.synthesis_cause = synthesis_cause;
        body.losses = losses;
        body.notes = vec![
            path_note.into(),
            "entity counts are derived from the IR".into(),
        ];
        body.written_row = written_row(written);
        body
    }
}

#[cfg(test)]
mod tests;

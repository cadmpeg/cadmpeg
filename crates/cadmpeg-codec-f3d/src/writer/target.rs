// SPDX-License-Identifier: Apache-2.0
//! F3D target resolution, preservation dispatch, and export reporting.

use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    carried_source_losses, target::ResolvedWrite, ArenaCoverage, Consumption, EncodeInput,
    ExportBody, NativeDisposition, NativeDispositions, PatchConsumption, WritePath,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;

use crate::ids;
use crate::loss::F3dLossCode;
use crate::writer::patch::design::{dropped_losses, Dropped};

/// Plan the export the resolved request names.
///
/// `Explicit(id)` refuses an id outside the synthesis catalog, and is
/// otherwise the replay law's compare: preserving the retained archive is
/// eligible exactly when `id` is the source's dialect.
///
/// `Inherit` asks for preservation instead: a valid retained baseline
/// replays or patches whatever dialect the source is, the F3Z
/// multi-document row and the recovery row included, which the generator
/// could never synthesize. Where the baseline is not usable, or the patch
/// cannot carry an edit, the document is synthesized; an off-catalog source
/// is then written as the catalog default, and the sealed encoder charges
/// the displacement.
///
/// The catalog default supplies the target only when there is nothing to
/// inherit: the document has no source, or a source of another format.
///
/// The sealed encoder stamps the target identity and maps
/// [`Consumption`] onto the report; this body states only what was done.
pub(crate) fn plan(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    token: NativeToken,
    input: EncodeInput<'_>,
    target: &ResolvedWrite<'_>,
) -> Result<ExportBody, CodecError> {
    let off_catalog = target.entry().is_none();
    if off_catalog || target.preserves_source() {
        let consumption = match preserve(ctx, token, input) {
            Ok(Preservation::Written(preserved)) if preserved.dropped.is_empty() => {
                return Ok(preserved_body(input, preserved));
            }
            Ok(Preservation::Written(preserved)) => {
                let edits = preserved
                    .dropped
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>();
                let consumption = Consumption::Degraded {
                    reason: format!(
                        "the F3D patch holds no byte patch for these design edits: {}",
                        edits.join(", ")
                    ),
                };
                return match synthesized_body(ctx, token, input, consumption) {
                    Err(error @ CodecError::ResourceLimit(_)) => Err(error),
                    Err(_) => Ok(preserved_body(input, preserved)),
                    Ok(body) => Ok(body),
                };
            }
            Ok(Preservation::SourceImageUnavailable) => source_image_unavailable(),
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => Consumption::Degraded {
                reason: error.to_string(),
            },
        };
        return synthesized_body(ctx, token, input, consumption);
    }
    let consumption = if target.source_preservation_eligible()
        && input
            .fidelity
            .and_then(|fidelity| fidelity.retained_record(ids::FILE_SOURCE_IMAGE_ID))
            .is_none()
    {
        source_image_unavailable()
    } else {
        Consumption::NotConsumed
    };
    synthesized_body(ctx, token, input, consumption)
}

enum Preservation {
    Written(Preserved),
    /// No retained source image, or one without bytes.
    SourceImageUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PreservedWritePath {
    Patched,
    VerbatimReplay,
}

struct Preserved {
    bytes: Vec<u8>,
    write_path: PreservedWritePath,
    notes: Vec<String>,
    /// What the patch writes otherwise than the document states.
    losses: Vec<LossNote>,
    /// The design edits that the patch leaves as the archive stores them.
    dropped: Vec<Dropped>,
}

/// Replays the retained source bytes when the document is the one the decode
/// returned (§3.1, Rule B). Otherwise patches them, and states what the patch
/// writes otherwise and the design edits that it leaves as the archive stores
/// them.
fn preserve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    token: NativeToken,
    input: EncodeInput<'_>,
) -> Result<Preservation, CodecError> {
    let Some(record) = input
        .fidelity
        .and_then(|sidecar| sidecar.retained_record(ids::FILE_SOURCE_IMAGE_ID))
    else {
        return Ok(Preservation::SourceImageUnavailable);
    };
    let Some(data) = record.data() else {
        return Ok(Preservation::SourceImageUnavailable);
    };
    let (mut bytes, mut notes, mut losses) = (Vec::new(), Vec::new(), Vec::new());
    let (write_path, dropped) = if input.edited(ctx)? {
        let dropped = super::patch::write_semantic(
            ctx,
            token,
            input.ir,
            data,
            &mut bytes,
            &mut notes,
            &mut losses,
        )?;
        (PreservedWritePath::Patched, dropped)
    } else {
        bytes.extend_from_slice(data);
        (PreservedWritePath::VerbatimReplay, Vec::new())
    };
    Ok(Preservation::Written(Preserved {
        bytes,
        write_path,
        notes,
        losses,
        dropped,
    }))
}

fn preserved_body(input: EncodeInput<'_>, preserved: Preserved) -> ExportBody {
    let write_path = match preserved.write_path {
        PreservedWritePath::Patched => WritePath::Patched {
            consumption: PatchConsumption::Replayed,
        },
        PreservedWritePath::VerbatimReplay => WritePath::VerbatimReplay,
    };
    // Replay runs only while the document digest matches its decode baseline.
    // The patcher refuses unless the patched baseline digests equal to the
    // target document outside the design, and names each design edit it leaves
    // out, so every arena is carried; the configuration tables it writes
    // report what they state otherwise. Bytes the decode kept without decoding
    // are carried too, and reported.
    let mut losses = carried_source_losses(input.fidelity, &write_path);
    losses.extend(preserved.losses);
    losses.extend(dropped_losses(&preserved.dropped));
    let mut native = NativeDispositions::dropped("which the F3D writer does not write");
    native.namespace("f3d", NativeDisposition::Written);
    let mut body = body(
        input.ir,
        write_path,
        ArenaCoverage::Complete,
        native,
        losses,
        preserved.bytes,
    );
    body.notes.extend(preserved.notes);
    body
}

/// How a synthesis consumed a fidelity that holds no F3D source image. The
/// export wrapper takes the reason as the synthesis cause of a same-format
/// source.
fn source_image_unavailable() -> Consumption {
    Consumption::Degraded {
        reason: "the source fidelity holds no F3D source image".into(),
    }
}

/// `ir` with any source-image-backed native arenas (including ASM history
/// bulletin boards, entity changes, and history records) restored from the
/// retained `source_image` for the generator; `None` where `ir` already holds
/// them or has no source image.
pub(super) fn with_history_children(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    token: NativeToken,
    input: EncodeInput<'_>,
) -> Result<Option<CadIr>, CodecError> {
    with_source_image_native(ctx, token, input)
}

pub(crate) fn with_source_image_native(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    token: NativeToken,
    input: EncodeInput<'_>,
) -> Result<Option<CadIr>, CodecError> {
    let Some(namespace) = input.ir.native.own(token) else {
        return Ok(None);
    };
    let arena_len = |name: &str| namespace.arenas().get(name).map_or(0, Vec::len);
    let needs_history_children =
        arena_len("asm_histories") != 0 && arena_len("asm_history_records") == 0;
    let maybe_compacted = !crate::native::F3D_ARENA_NAMES.iter().any(|name| {
        crate::native::F3dNative::is_never_linked_source_backed(name)
            && namespace.arenas().contains_key(*name)
    });
    if !needs_history_children && !maybe_compacted {
        return Ok(None);
    }
    let Some(source_image) = input
        .fidelity
        .and_then(|fidelity| fidelity.retained_record(ids::FILE_SOURCE_IMAGE_ID))
        .and_then(cadmpeg_ir::source_fidelity::RetainedSourceRecord::data)
    else {
        return Ok(None);
    };
    let arena = cadmpeg_core::decode::DecodeArena::new();
    ctx.with_arena(&arena, |ctx| {
        if maybe_compacted {
            let source = match super::RetainedArchive::read(ctx, token, source_image) {
                Ok(source) => source,
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(_) => return Ok(None),
            };
            let Some(baseline_native) =
                crate::writer::primitives::f3d_native(ctx, token, source.decoded.ir())?
            else {
                return Ok(None);
            };
            let compacted =
                crate::native::F3dNative::is_source_image_compacted(&baseline_native, namespace);
            let mut native = crate::native::F3dNative::load_inner(ctx, namespace)?;
            let mut changed = false;
            if compacted {
                native.merge_missing_source_backed(&baseline_native);
                changed = true;
            }
            if needs_history_children {
                crate::history::restore_state_children(
                    ctx,
                    &source.scan,
                    &mut native.asm_histories,
                )?;
                if !native
                    .asm_histories
                    .iter()
                    .all(crate::history_records::AsmHistory::holds_state_headers_only)
                {
                    changed = true;
                }
            }
            if !changed {
                return Ok(None);
            }
            let mut ir = input.ir.clone();
            native.store(ctx, ir.native.own_mut(token))?;
            return Ok(Some(ir));
        }
        let scan = match ctx
            .open_input(source_image, "F3D retained source archive")
            .and_then(|root| crate::container::scan_for_write(ctx, root))
        {
            Ok(scan) => scan,
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(_) => return Ok(None),
        };
        let mut native = crate::native::F3dNative::load_inner(ctx, namespace)?;
        crate::history::restore_state_children(ctx, &scan, &mut native.asm_histories)?;
        if native
            .asm_histories
            .iter()
            .all(crate::history_records::AsmHistory::holds_state_headers_only)
        {
            return Ok(None);
        }
        let mut ir = input.ir.clone();
        native.store_history_children(ctx, ir.native.own_mut(token))?;
        Ok(Some(ir))
    })
}

fn synthesized_body(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    token: NativeToken,
    input: EncodeInput<'_>,
    consumption: Consumption,
) -> Result<ExportBody, CodecError> {
    let restored = with_history_children(ctx, token, input)?;
    let mut input = input;
    if let Some(restored) = &restored {
        input.ir = restored;
    }
    let mut bytes = Vec::new();
    let generated =
        super::generate::write_new(ctx, token, input.ir, input.missing_states, &mut bytes)?;
    let geometry_true = generated.geometry_true;
    let mut losses = generated.losses;
    let toleranced: Vec<_> = input
        .ir
        .design
        .parameters
        .iter()
        .filter(|parameter| parameter.tolerance.is_some())
        .map(|parameter| parameter.id.as_str())
        .collect();
    if !toleranced.is_empty() {
        losses.push(F3dLossCode::WriterParameterToleranceOmitted.note(format!(
            "Fusion writes no tolerance for these parameters: {}",
            toleranced.join(" ")
        )));
    }
    for appearance in &input.ir.model.appearances {
        let written: &[&str] = match appearance.schema.as_deref().unwrap_or("GenericSchema") {
            "GenericSchema" => &["reflectivity_at_0deg", "refraction_index"],
            "PrismOpaqueSchema" | "PrismMetalSchema" => &["surface_roughness"],
            "PrismTransparentSchema" => &["refraction_index"],
            _ => &[],
        };
        let omitted = appearance
            .properties
            .keys()
            .filter(|key| !written.contains(&key.as_str()))
            .collect::<Vec<_>>();
        if !omitted.is_empty() {
            losses.push(F3dLossCode::WriterAppearancePropertiesOmitted.note(format!(
                    "{} appearance property record(s) of {} were not written: {}",
                    omitted.len(),
                    appearance.id,
                    omitted
                        .iter()
                        .map(|key| key.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )));
        }
    }
    // The generator writes no cage, so the census counts no cage body (§5.6).
    let cageless = cadmpeg_ir::codec::write::without_cage_bodies(input.ir);
    let mut body = body(
        cageless.as_ref().unwrap_or(input.ir),
        WritePath::Synthesized { consumption },
        ArenaCoverage::Declared(generated.coverage),
        generated.native,
        losses,
        bytes,
    );
    if geometry_true {
        body.notes.push(
            "the F3D writer writes no design timeline, so the file holds the current geometry \
             in the geometry-true form and not the history-true form the request names"
                .to_owned(),
        );
    }
    Ok(body)
}

fn body(
    ir: &CadIr,
    write_path: WritePath,
    coverage: ArenaCoverage,
    native: NativeDispositions,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    bytes: Vec<u8>,
) -> ExportBody {
    let path_note = match &write_path {
        WritePath::VerbatimReplay => "preserved source container replayed verbatim",
        WritePath::Patched { .. } => "preserved source container replayed with semantic patches",
        WritePath::Synthesized { .. } => "source container regenerated from IR",
    };
    {
        let mut body = ExportBody::new(
            bytes,
            cadmpeg_ir::report::export::EntityCensus {
                basis: cadmpeg_ir::report::export::CensusBasis::IrArenas,
                counts: ir.census(),
            },
            write_path,
            coverage,
            native,
        );
        body.losses = losses;
        body.notes = vec![
            path_note.into(),
            "entity counts are derived from the IR".into(),
        ];
        body
    }
}

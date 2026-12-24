// SPDX-License-Identifier: Apache-2.0
//! F3D target resolution, preservation dispatch, and export reporting.

use cadmpeg_core::decode::{DecodeArena, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    carried_source_losses,
    edits::{dropped_edits, DesignEdit},
    kept_source::KeptSource,
    target::ResolvedWrite,
    ArenaCoverage, Consumption, EncodeInput, ExportBody, NativeDisposition, NativeDispositions,
    PatchConsumption, WritePath,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;

use crate::ids;
use crate::loss::F3dLossCode;
use crate::writer::KeptArchive;

/// The name of the format in the reasons of a report.
const LABEL: &str = "F3D";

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
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    input: EncodeInput<'_>,
    target: &ResolvedWrite<'_>,
) -> Result<ExportBody, CodecError> {
    let arena = DecodeArena::new();
    let source = input
        .kept_image(ids::FILE_SOURCE_IMAGE_ID)
        .map(|bytes| KeptArchive::new(bytes, &arena));
    let off_catalog = target.entry().is_none();
    if off_catalog || target.preserves_source() {
        let consumption = match preserve(ctx, token, input, source.as_ref()) {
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
                        "the F3D patch does not write these design edits: {}",
                        edits.join(", ")
                    ),
                };
                return match synthesized_body(ctx, token, input, source, consumption) {
                    Err(error @ CodecError::ResourceLimit(_)) => Err(error),
                    Err(_) => Ok(preserved_body(input, preserved)),
                    Ok(body) => Ok(body),
                };
            }
            Ok(Preservation::SourceImageUnavailable) => Consumption::source_unavailable(LABEL),
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => Consumption::Degraded {
                reason: error.to_string(),
            },
        };
        return synthesized_body(ctx, token, input, source, consumption);
    }
    let consumption = input.without_source(target, ids::FILE_SOURCE_IMAGE_ID, LABEL);
    synthesized_body(ctx, token, input, source, consumption)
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
    dropped: Vec<DesignEdit>,
}

/// Replays the retained source bytes when the document is the one the decode
/// returned (§3.1, Rule B). Otherwise patches them, and states what the patch
/// writes otherwise and the design edits that it leaves as the archive stores
/// them.
fn preserve<'c: 'a, 'a>(
    ctx: &DecodeContext<'c>,
    token: NativeToken,
    input: EncodeInput<'_>,
    source: Option<&KeptArchive<'a>>,
) -> Result<Preservation, CodecError> {
    let (mut bytes, mut notes, mut losses) = (Vec::new(), Vec::new(), Vec::new());
    let kept = input.kept_source(ctx, ids::FILE_SOURCE_IMAGE_ID)?;
    let (write_path, dropped) = match (kept, source) {
        (KeptSource::Unavailable, _) | (KeptSource::Edited(_), None) => {
            return Ok(Preservation::SourceImageUnavailable)
        }
        (KeptSource::Unedited(image), _) => {
            bytes.extend_from_slice(image);
            (PreservedWritePath::VerbatimReplay, Vec::new())
        }
        (KeptSource::Edited(_), Some(archive)) => {
            let dropped = super::patch::write_semantic(
                ctx,
                token,
                input.ir,
                archive,
                &mut bytes,
                &mut notes,
                &mut losses,
            )?;
            (PreservedWritePath::Patched, dropped)
        }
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
    losses.extend(dropped_edits(LABEL, &preserved.dropped));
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

/// `ir` with the native arenas that its decode left in the source archive
/// `source`, the bulletin boards, entity changes and records of the ASM
/// history included; `None` where `ir` holds them or `source` does not read.
pub(crate) fn with_source_native<'c: 'a, 'a>(
    ctx: &DecodeContext<'c>,
    token: NativeToken,
    ir: &CadIr,
    source: Option<&KeptArchive<'a>>,
) -> Result<Option<CadIr>, CodecError> {
    let (Some(namespace), Some(source)) = (ir.native.own(token), source) else {
        return Ok(None);
    };
    let arena_len = |name: &str| namespace.arenas().get(name).map_or(0, Vec::len);
    let needs_history_children =
        arena_len("asm_histories") != 0 && arena_len("asm_history_records") == 0;
    let maybe_compacted = crate::native::F3dNative::is_namespace_compacted(namespace);
    if !needs_history_children && !maybe_compacted {
        return Ok(None);
    }
    let headers_only = |native: &crate::native::F3dNative| {
        native
            .asm_histories
            .iter()
            .all(crate::history_records::AsmHistory::holds_state_headers_only)
    };
    if maybe_compacted {
        let baseline = match source.decoded(ctx, token) {
            Ok(baseline) => baseline,
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(_) => return Ok(None),
        };
        let Some(baseline) = crate::writer::primitives::f3d_native(ctx, token, baseline.ir())?
        else {
            return Ok(None);
        };
        let compacted = crate::native::F3dNative::is_source_image_compacted(&baseline, namespace);
        let mut native = crate::native::F3dNative::load_inner(ctx, namespace)?;
        if compacted {
            native.merge_missing_source_backed(&baseline);
        }
        if needs_history_children {
            crate::history::restore_state_children(
                ctx,
                source.scan(ctx)?,
                &mut native.asm_histories,
            )?;
        }
        if !compacted && !(needs_history_children && !headers_only(&native)) {
            return Ok(None);
        }
        let mut ir = ir.clone();
        native.store(ctx, ir.native.own_mut(token))?;
        return Ok(Some(ir));
    }
    let scan = match source.scan(ctx) {
        Ok(scan) => scan,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(None),
    };
    let mut native = crate::native::F3dNative::load_inner(ctx, namespace)?;
    crate::history::restore_state_children(ctx, scan, &mut native.asm_histories)?;
    if headers_only(&native) {
        return Ok(None);
    }
    let mut ir = ir.clone();
    native.store_history_children(ctx, ir.native.own_mut(token))?;
    Ok(Some(ir))
}

fn synthesized_body<'c: 'a, 'a>(
    ctx: &DecodeContext<'c>,
    token: NativeToken,
    input: EncodeInput<'_>,
    source: Option<KeptArchive<'a>>,
    consumption: Consumption,
) -> Result<ExportBody, CodecError> {
    let restored = with_source_native(ctx, token, input.ir, source.as_ref())?;
    drop(source);
    let mut input = input;
    if let Some(restored) = &restored {
        input.ir = restored;
    }
    let mut bytes = Vec::new();
    let generated =
        super::generate::write_new(ctx, token, input.ir, input.missing_states, &mut bytes)?;
    let geometry_true = generated.geometry_true;
    let lowering = generated.lowering;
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
    body.lowering = lowering;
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

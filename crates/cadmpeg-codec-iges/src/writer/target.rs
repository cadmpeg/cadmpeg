// SPDX-License-Identifier: Apache-2.0
//! IGES target planning and retained-image replay.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    carried_source_losses, kept_source::KeptSource, target::ResolvedWrite, ArenaCoverage,
    Consumption, EncodeInput, ExportBody, NativeDisposition, NativeDispositions, WritePath,
};
use cadmpeg_ir::display::with_own_display;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::CadIr;

use super::dispositions::appearances::AppearanceDrops;
use crate::loss::IgesLossCode;

/// The name of the format in the reasons of a report.
const LABEL: &str = "IGES";

/// Write the resolved version. A source of an off-catalog version is replayed
/// when its retained image is intact and otherwise written as the catalog
/// default (§3.4, Refusals, `Inherit`).
pub(crate) fn plan(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    input: EncodeInput<'_>,
    resolved: &ResolvedWrite<'_>,
) -> Result<ExportBody, CodecError> {
    let version = resolved
        .synthesized_row()
        .and_then(|(index, _)| crate::IgesVersion::ALL.get(index).copied());
    debug_assert!(
        version.is_some(),
        "the IGES catalog declares a default and is projected from IgesVersion::ALL"
    );
    let version = version.unwrap_or(crate::IgesVersion::V5_3);
    let consumption = if resolved.preserves_source() {
        match input.kept_source(ctx, crate::SOURCE_IMAGE_ID)? {
            KeptSource::Unedited(image) => return Ok(replayed_body(token, input, image.to_vec())),
            KeptSource::Edited(_) => Consumption::source_edited(LABEL),
            KeptSource::Unavailable => Consumption::source_unavailable(LABEL),
        }
    } else {
        input.without_source(resolved, crate::SOURCE_IMAGE_ID, LABEL)
    };
    synthesized_body(ctx, token, input, version, consumption)
}

fn replayed_body(token: NativeToken, input: EncodeInput<'_>, bytes: Vec<u8>) -> ExportBody {
    let mut native = NativeDispositions::dropped("which the IGES writer does not write");
    native.namespace("iges", NativeDisposition::Written);
    super::body(
        bytes,
        WritePath::VerbatimReplay,
        // Replay runs only while the document digest matches its decode baseline.
        ArenaCoverage::Complete,
        native,
        carried_source_losses(input.fidelity, &WritePath::VerbatimReplay),
        "preserved source container replayed verbatim",
        super::counts_for_ir(token, input.ir),
    )
}

fn synthesized_body(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    input: EncodeInput<'_>,
    version: crate::IgesVersion,
    consumption: Consumption,
) -> Result<ExportBody, CodecError> {
    let mut losses = Vec::new();
    let recovered = cadmpeg_ir::codec::write::edge_recovery::recover_edge_curves(input.ir, ctx)?;
    let (synthesis, native) = synthesis_and_dispositions(ctx, token, &recovered.document, version)?;
    losses.extend(synthesis.losses.clone());
    if !recovered.sampled_agreements.is_empty() {
        losses.push(IgesLossCode::EdgePcurveAgreementSampled.note(format!(
            "{} recovered edge(s) have coedge curves compared at five parameters; agreement between samples is not established",
            recovered.sampled_agreements.len()
        )));
    }
    if !recovered.sampled_fits.is_empty() {
        losses.push(IgesLossCode::EdgePcurveSampledToBspline.note(format!(
            "{} recovered edge(s) were fitted as B-splines with sampled residual at most {} model length units",
            recovered.sampled_fits.len(), recovered.residual_limit
        )));
    }
    Ok(super::body(
        synthesis.bytes,
        WritePath::Synthesized { consumption },
        ArenaCoverage::Declared(super::SYNTHESIS_COVERAGE),
        native,
        losses,
        "IGES Fixed ASCII container regenerated from supported neutral geometry",
        synthesis.counts,
    ))
}

/// The file synthesized from `document` with the losses of the body names,
/// the colours, the opacities, the appearances, and the appearance bindings
/// it does not state, and what it does with each native record of
/// `document`.
pub(super) fn synthesis_and_dispositions(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    document: &CadIr,
    version: crate::IgesVersion,
) -> Result<(super::Synthesis, NativeDispositions), CodecError> {
    let displayed = with_own_display(document);
    let document = displayed.as_ref().unwrap_or(document);
    let mut synthesis = super::degrade::synthesize_dropping(ctx, token, document, version)?;
    let native = super::dispositions::native_dispositions(token, document, &synthesis, version);
    let appearances = AppearanceDrops::of(document, &synthesis);
    let presentation =
        super::dispositions::presentation::losses(document, &synthesis, &appearances);
    synthesis
        .losses
        .extend(presentation.into_iter().chain(appearances.losses()));
    Ok((synthesis, native))
}

#[cfg(test)]
mod tests;

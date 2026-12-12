// SPDX-License-Identifier: Apache-2.0
//! STEP target resolution and export reporting.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    target::ResolvedWrite, ArenaCoverage, ArenaDisposition, ArenaDispositions, Consumption,
    EncodeInput, ExportBody, NativeDispositions, WritePath,
};

use crate::export::write_step_outcome;
use crate::loss::StepLossCode;
use crate::options::StepSchema;
use crate::StepCodec;

/// Resolve the request against the source and synthesize the selected
/// schema in the encode's session `context`.
///
/// STEP has no retained-image path, so a source schema outside the catalog
/// is written as the catalog default (§3.4, Refusals, `Inherit`).
pub(crate) fn plan(
    codec: &StepCodec,
    context: &DecodeContext<'_>,
    input: EncodeInput<'_>,
    resolved: &ResolvedWrite<'_>,
) -> Result<ExportBody, CodecError> {
    let schema = resolved
        .synthesized_row()
        .and_then(|(index, _)| StepSchema::from_target_index(index));
    debug_assert!(
        schema.is_some(),
        "the STEP catalog declares a default and is projected from StepSchema::ALL"
    );
    let schema = schema.unwrap_or(StepSchema::DEFAULT);
    let mut bytes = Vec::new();
    let recovered = recover_tolerant_edges(input.ir, context)?;
    let outcome = write_step_outcome(
        &recovered.document,
        &mut bytes,
        schema,
        &codec.options,
        recovered.recovered_edges,
        context,
    )?;
    let mut losses = outcome.losses;
    if !recovered.sampled_agreements.is_empty() {
        losses.push(StepLossCode::EdgePcurveAgreementSampled.note(format!(
            "{} recovered edge(s) have coedge curves compared at five parameters; agreement between samples is not established",
            recovered.sampled_agreements.len()
        )));
    }
    if !recovered.sampled_fits.is_empty() {
        losses.push(StepLossCode::EdgePcurveSampledToBspline.note(format!(
            "{} recovered edge(s) were fitted as B-splines with sampled residual at most {} model length units",
            recovered.sampled_fits.len(), recovered.residual_limit
        )));
    }
    Ok({
        // STEP holds no native record of any format.
        let mut body = ExportBody::new(
            bytes,
            outcome.census,
            WritePath::Synthesized {
                // STEP has no retained image: a provided fidelity is never replayed.
                consumption: Consumption::NotConsumed,
            },
            ArenaCoverage::Declared(coverage(schema)),
            NativeDispositions::dropped("which the STEP writer does not write"),
        );
        body.losses = losses;
        body.notes = outcome.notes;
        body
    })
}

pub(crate) fn recover_tolerant_edges<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    context: &DecodeContext<'_>,
) -> Result<
    cadmpeg_ir::codec::write::edge_recovery::EdgeRecovery<'a>,
    cadmpeg_core::decode::ResourceLimit,
> {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::topology::EdgeCarrier;
    let pcurve_edges: std::collections::HashSet<_> = ir
        .geometry
        .coedges
        .iter()
        .filter(|coedge| !coedge.pcurves.is_empty())
        .map(|coedge| &coedge.edge)
        .collect();
    let unknown_curves: std::collections::HashSet<_> = ir
        .geometry
        .curves
        .iter()
        .filter(|curve| {
            matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
            )
        })
        .map(|curve| &curve.id)
        .collect();
    let replaced: Vec<_> = ir
        .geometry
        .edges
        .iter()
        .enumerate()
        .filter(|(_, edge)| {
            edge.tolerance.is_some()
                && pcurve_edges.contains(&edge.id)
                && edge
                    .curve()
                    .is_some_and(|curve| unknown_curves.contains(curve))
        })
        .map(|(ordinal, _)| ordinal)
        .collect();
    if replaced.is_empty() {
        return cadmpeg_ir::codec::write::edge_recovery::recover_edge_curves(ir, context);
    }
    let mut working = ir.clone();
    for ordinal in &replaced {
        working.geometry.edges[*ordinal].carrier = EdgeCarrier::Free;
    }
    let recovered =
        cadmpeg_ir::codec::write::edge_recovery::recover_edge_curves(&working, context)?;
    let recovered_edges = recovered.recovered_edges;
    let mut document = recovered.document.into_owned();
    for ordinal in replaced {
        if !recovered_edges.contains(&document.geometry.edges[ordinal].id) {
            document.geometry.edges[ordinal].carrier = ir.geometry.edges[ordinal].carrier.clone();
        }
    }
    Ok(cadmpeg_ir::codec::write::edge_recovery::EdgeRecovery {
        document: std::borrow::Cow::Owned(document),
        recovered_edges,
        sampled_agreements: recovered.sampled_agreements,
        sampled_fits: recovered.sampled_fits,
        residual_limit: recovered.residual_limit,
    })
}

/// What the STEP writer does with each model arena.
///
/// `Builder::note_unrepresented` in `export.rs` charges a specific loss for
/// every arena or record the graph does not carry. Arenas charged as a whole
/// are `Dropped`. Design records are counted there from `design`, so the
/// wrapper does not charge them again.
fn coverage(schema: StepSchema) -> ArenaDispositions {
    use ArenaDisposition::{Dropped, Omitted, Reported, Written};
    let ap242 = |supported: bool| if supported { Written } else { Reported };
    ArenaDispositions {
        bodies: Written,
        regions: Written,
        shells: Written,
        faces: Written,
        loops: Written,
        coedges: Written,
        edges: Written,
        vertices: Written,
        points: Written,
        surfaces: Written,
        curves: Written,
        subds: Dropped,
        pcurves: Written,
        procedural_surfaces: Written,
        procedural_curves: Written,
        assets: Dropped,
        product_definitions: Written,
        occurrences: Written,
        drawings: Reported,
        tessellations: ap242(schema.supports_tessellation()),
        point_clouds: Omitted,
        appearances: Written,
        appearance_bindings: Written,
        attributes: Dropped,
        pmi: ap242(schema.supports_semantic_pmi()),
        presentation_layers: Written,
        physical_materials: Omitted,
        mass_properties: Omitted,
        rigid_bodies: Omitted,
        colliders: Omitted,
        articulations: Omitted,
        physics_scenes: Omitted,
        solver_settings: Omitted,
        declared_measures: Reported,
        design: cadmpeg_ir::codec::write::DesignArenaDispositions::uniform(Dropped),
        process: cadmpeg_ir::codec::write::ProcessArenaDispositions::uniform(Omitted),
    }
}

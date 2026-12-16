// SPDX-License-Identifier: Apache-2.0
//! STEP target resolution and export reporting.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    target::ResolvedWrite, ArenaCoverage, ArenaDisposition, ArenaDispositions, Consumption,
    EncodeInput, ExportBody, NativeDisposition, NativeDispositions, WritePath,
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
        let mut native_dispositions =
            NativeDispositions::dropped("which the STEP writer does not write");
        native_dispositions.arena(
            "step",
            crate::native::LENGTH_UNITS_ARENA,
            NativeDisposition::Regenerated,
        );
        if let Some(arena) = input
            .ir
            .native
            .namespace("step")
            .and_then(|namespace| namespace.arenas().get(crate::native::LENGTH_UNITS_ARENA))
        {
            let dropped: Vec<String> = arena
                .iter()
                .filter(|record| {
                    !cadmpeg_core::serde_erase::json::to_value(record)
                        .ok()
                        .and_then(|value| {
                            cadmpeg_core::serde_erase::json::from_value::<
                                crate::native::StepLengthUnitRecord,
                            >(value)
                            .ok()
                        })
                        .is_some_and(|parsed| parsed.is_si_millimetre())
                })
                .map(|record| record.id().to_owned())
                .collect();
            if !dropped.is_empty() {
                native_dispositions.drop_records(
                    "step",
                    "because the STEP writer normalizes coordinates to millimetres",
                    dropped,
                );
            }
        }
        let mut body = ExportBody::new(
            bytes,
            outcome.census,
            WritePath::Synthesized {
                // STEP has no retained image: a provided fidelity is never replayed.
                consumption: Consumption::NotConsumed,
            },
            ArenaCoverage::Declared(coverage(schema)),
            native_dispositions,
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
    use cadmpeg_ir::index::FastBuildHasher;
    use cadmpeg_ir::topology::EdgeCarrier;
    use std::collections::{HashMap, HashSet};

    let pcurve_edges: HashSet<_, FastBuildHasher> = ir
        .geometry
        .coedges
        .iter()
        .filter(|coedge| !coedge.pcurves.is_empty())
        .map(|coedge| &coedge.edge)
        .collect();
    let mut curves_by_id =
        HashMap::with_capacity_and_hasher(ir.geometry.curves.len(), FastBuildHasher::default());
    let mut unknown_curves = HashSet::with_hasher(FastBuildHasher::default());
    for curve in &ir.geometry.curves {
        curves_by_id.entry(&curve.id).or_insert(curve);
        if matches!(
            curve.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
        ) {
            unknown_curves.insert(&curve.id);
        }
    }
    let mut proc_curves_by_id = HashMap::with_capacity_and_hasher(
        ir.geometry.procedural_curves.len(),
        FastBuildHasher::default(),
    );
    for procedural in &ir.geometry.procedural_curves {
        proc_curves_by_id
            .entry(&procedural.id)
            .or_insert(procedural);
    }
    let replaced: Vec<_> = ir
        .geometry
        .edges
        .iter()
        .enumerate()
        .filter(|(_, edge)| {
            edge.tolerance.is_some()
                && pcurve_edges.contains(&edge.id)
                && edge.curve().is_some_and(|curve| {
                    unknown_curves.contains(curve)
                        || curves_by_id.get(curve).copied().is_some_and(|c| {
                            if let CurveGeometry::Procedural { construction, .. } = &c.geometry {
                                proc_curves_by_id
                                    .get(construction)
                                    .copied()
                                    .and_then(
                                        cadmpeg_ir::geometry::ProceduralCurve::cache_fit_tolerance,
                                    )
                                    .is_some_and(|fit| {
                                        edge.tolerance.is_some_and(|t| fit.get() > t.get())
                                    })
                            } else {
                                false
                            }
                        })
                })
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
    let mut recovered_edges = recovered.recovered_edges;
    let mut document = recovered.document.into_owned();
    let mut new_index: Option<cadmpeg_ir::index::ModelIndex<'_>> = None;
    let mut restore_ordinals = Vec::new();
    for ordinal in replaced {
        let original = &ir.geometry.edges[ordinal];
        let unknown = original
            .curve()
            .is_some_and(|id| unknown_curves.contains(id));
        if !unknown && recovered_edges.contains(&original.id) {
            let replacement = &document.geometry.edges[ordinal];
            let refusal = std::cell::Cell::new(None);
            let disagrees = (|| {
                let old_range = original.param_range()?.get();
                let new_range = replacement.param_range()?.get();
                let tolerance = original.tolerance?.get();
                let old_solved = original
                    .curve()
                    .and_then(|id| curves_by_id.get(id).copied())?
                    .geometry
                    .solved_cache()?;
                let replacement_curve = replacement.curve()?;
                let index = new_index.get_or_insert_with(|| {
                    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&document);
                    index.warm_geometry();
                    index
                });
                for fraction in [0.0, 0.25, 0.5, 0.75, 1.0] {
                    let at = |index: &cadmpeg_ir::index::ModelIndex<'_>, id, range: [f64; 2]| {
                        cadmpeg_ir::eval::finite_or_refusal(
                            cadmpeg_ir::eval::model_curve_point_by_id(
                                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(context),
                                index,
                                id,
                                range[0] * (1.0 - fraction) + range[1] * fraction,
                            ),
                        )
                        .unwrap_or_else(|limit| {
                            refusal.set(Some(limit));
                            None
                        })
                        .map(cadmpeg_ir::units::FinitePoint3::get)
                    };
                    let old = cadmpeg_ir::eval::finite_or_refusal(
                        cadmpeg_ir::eval::decode::curve_point_solved(
                            cadmpeg_ir::eval::admission::EvaluationAdmission::Write(context),
                            old_solved,
                            old_range[0] * (1.0 - fraction) + old_range[1] * fraction,
                        ),
                    )
                    .unwrap_or_else(|limit| {
                        refusal.set(Some(limit));
                        None
                    })?
                    .get();
                    if old.distance(at(index, replacement_curve, new_range)?) > 2.0 * tolerance {
                        return Some(true);
                    }
                }
                Some(false)
            })()
            .unwrap_or(false);
            if let Some(limit) = refusal.get() {
                return Err(limit);
            }
            if !disagrees || recovered.sampled_fits.contains(&original.id) {
                recovered_edges.remove(&original.id);
            }
        }
        if !recovered_edges.contains(&document.geometry.edges[ordinal].id) {
            restore_ordinals.push(ordinal);
        }
    }
    drop(new_index);
    for ordinal in restore_ordinals {
        document.geometry.edges[ordinal].carrier = ir.geometry.edges[ordinal].carrier.clone();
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

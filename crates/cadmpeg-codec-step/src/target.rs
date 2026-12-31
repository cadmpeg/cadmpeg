// SPDX-License-Identifier: Apache-2.0
//! STEP target resolution and export reporting.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{DecodeContext, DecodeDemand, DecodeDepth};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    target::{Catalog, ResolvedWrite},
    ArenaCoverage, ArenaDisposition, ArenaDispositions, Consumption, EditSupport, EncodeInput,
    EncoderBackend, ExportBody, NativeDisposition, NativeDispositions, WritePath,
};
use cadmpeg_ir::codec::CodecBackend;
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;

use crate::dialect::{StepSchema, StepWriteTarget};
use crate::export::spline_pieces::uses_on_pieces;
use crate::export::{
    write_step_member_with_refs, write_step_outcome_overlay_sink_with_native,
    write_step_outcome_overlay_with_native, EdgeRecoveryOverlay, StepNativeExportData,
};
use crate::loss::StepLossCode;
use crate::stpx::{write_stpx_package, StpxWriteProfile, WrittenPartMember};
use crate::StepCodec;

use crate::writer::placement::placed_bodies;

/// Resolve the request against the source and synthesize the selected
/// target in the encode's session `context`.
///
/// STEP has no retained-image path, so a source schema outside the catalog
/// is written as the catalog default (§3.4, Refusals, `Inherit`).
pub(crate) fn plan(
    codec: &StepCodec,
    context: &DecodeContext<'_>,
    token: NativeToken,
    input: EncodeInput<'_>,
    resolved: &ResolvedWrite<'_>,
) -> Result<ExportBody, CodecError> {
    let target = resolved
        .synthesized_row()
        .and_then(|(index, _)| StepWriteTarget::from_target_index(index));
    debug_assert!(
        target.is_some(),
        "the STEP catalog declares a default and is projected from StepWriteTarget::ALL"
    );
    let schema = match target.unwrap_or(StepWriteTarget::DEFAULT) {
        StepWriteTarget::Part21(schema) => schema,
        StepWriteTarget::Ap242BoModelXml => {
            return plan_stpx(codec, context, input, StpxWriteProfile::BoModel);
        }
        StepWriteTarget::Ap242DomainModelXml => {
            return plan_stpx(codec, context, input, StpxWriteProfile::DomainModel);
        }
    };
    let mut bytes = Vec::new();
    let local_splines = crate::export::locally_refined::load_records(input.ir().native.own(token));
    let local_spline_losses = crate::export::locally_refined::plan_losses(
        &local_splines,
        schema,
        codec.options.refuse_lossy_local_splines,
    )?;
    let mfg_histories = crate::export::manufacturing::load_histories(input.ir().native.own(token));
    let task_graphs = crate::export::manufacturing::load_task_graphs(input.ir().native.own(token));
    let mfg_losses = crate::export::manufacturing::plan_losses(
        &mfg_histories,
        &task_graphs,
        schema,
        codec.options.manufacturing_links_policy.refuse_lossy(),
    )?;
    let design_recipes = crate::export::design_recipe::load_recipes(input.ir().native.own(token));
    let design_recipe_losses = crate::export::design_recipe::plan_losses(
        &design_recipes,
        schema,
        codec.options.design_recipe_policy.refuse_lossy(),
    )?;
    let configuration_control =
        crate::export::configuration_control::load_records(input.ir().native.own(token));
    let configuration_control_losses = crate::export::configuration_control::plan_losses(
        &configuration_control,
        schema,
        codec.options.configuration_control_policy.refuse_lossy(),
    )?;
    let kinematics = crate::export::kinematics::load_records(input.ir().native.own(token));
    let kinematics_losses = crate::export::kinematics::plan_losses(
        &kinematics,
        schema,
        codec.options.kinematics_policy.refuse_lossy(),
    )?;
    let harness = crate::export::harness::load_records(input.ir().native.own(token));
    let harness_losses = crate::export::harness::plan_losses(
        &harness,
        schema,
        codec.options.harness_policy.refuse_lossy(),
    )?;
    let additive_manufacturing =
        crate::export::additive_manufacturing::load_records(input.ir().native.own(token));
    let additive_losses = crate::export::additive_manufacturing::plan_losses(
        &additive_manufacturing,
        schema,
        codec.options.additive_manufacturing_policy.refuse_lossy(),
    )?;
    let laminate = crate::export::laminate::load_records(input.ir().native.own(token));
    let laminate_losses = crate::export::laminate::plan_losses(
        &laminate,
        schema,
        codec.options.laminate_policy.refuse_lossy(),
    )?;
    let (placed, placement_losses) = placed_bodies(context, input.ir(), schema)?;
    let placed = uses_on_pieces(context, placed, schema.supports_operator_3d())?;
    let recovered = recover_tolerant_edges_overlay(&placed, context)?;
    let sampled = recovered.sampled;
    let native_export = StepNativeExportData {
        locally_refined: &local_splines,
        manufacturing_histories: &mfg_histories,
        design_recipes: &design_recipes,
        configuration_control: &configuration_control,
        kinematics: &kinematics,
        harness: &harness,
        additive_manufacturing: &additive_manufacturing,
        laminate: &laminate,
    };
    let (outcome, spooled_digest) = if let Some(spool) = input.spool {
        let mut sink = cadmpeg_ir::codec::write::SpoolSink::new(spool);
        let outcome = write_step_outcome_overlay_sink_with_native(
            &placed,
            &mut sink,
            schema,
            &codec.options,
            recovered.overlay,
            native_export,
            context,
        )?;
        (outcome, Some(sink.finish()))
    } else {
        let outcome = write_step_outcome_overlay_with_native(
            &placed,
            &mut bytes,
            schema,
            &codec.options,
            recovered.overlay,
            native_export,
            context,
        )?;
        (outcome, None)
    };
    let mut losses = outcome.losses;
    losses.extend(placement_losses);
    losses.extend(local_spline_losses);
    losses.extend(mfg_losses);
    losses.extend(design_recipe_losses);
    losses.extend(configuration_control_losses);
    losses.extend(kinematics_losses);
    losses.extend(harness_losses);
    losses.extend(additive_losses);
    losses.extend(laminate_losses);
    losses.extend(sampled.losses(
        |text| StepLossCode::EdgePcurveAgreementSampled.note(text),
        |text| StepLossCode::EdgePcurveSampledToBspline.note(text),
    ));
    Ok({
        let mut native_dispositions =
            NativeDispositions::dropped("which the STEP writer does not write");
        native_dispositions.arena(
            "step",
            crate::native::LENGTH_UNITS_ARENA,
            NativeDisposition::Regenerated,
        );
        if schema.supports_locally_refined_splines() {
            native_dispositions.arena(
                "step",
                crate::native::LOCALLY_REFINED_SPLINES_ARENA,
                NativeDisposition::Regenerated,
            );
        }
        if !mfg_histories.is_empty() {
            native_dispositions.arena(
                "step",
                crate::native::MANUFACTURING_OPERATIONS_ARENA,
                NativeDisposition::Regenerated,
            );
        }
        if !design_recipes.is_empty() && schema.supports_design_recipes() {
            native_dispositions.arena(
                "step",
                crate::native::DESIGN_RECIPES_ARENA,
                NativeDisposition::Regenerated,
            );
        }
        if !configuration_control.is_empty() {
            native_dispositions.arena(
                "step",
                crate::native::CONFIGURATION_CONTROL_ARENA,
                NativeDisposition::Regenerated,
            );
        }
        if !kinematics.is_empty() && schema.supports_kinematics() {
            native_dispositions.arena(
                "step",
                crate::native::KINEMATICS_ARENA,
                NativeDisposition::Regenerated,
            );
        }
        if !harness.is_empty() && schema.supports_harness() {
            native_dispositions.arena(
                "step",
                crate::native::HARNESS_ARENA,
                NativeDisposition::Regenerated,
            );
        }
        if !additive_manufacturing.is_empty() && schema.supports_additive_manufacturing() {
            native_dispositions.arena(
                "step",
                crate::native::ADDITIVE_MANUFACTURING_ARENA,
                NativeDisposition::Regenerated,
            );
        }
        if !laminate.is_empty() && schema.supports_laminate_tables() {
            native_dispositions.arena(
                "step",
                crate::native::LAMINATE_ARENA,
                NativeDisposition::Regenerated,
            );
        }
        if let Some(arena) = input
            .ir()
            .native
            .own(token)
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
                consumption: Consumption::NotConsumed,
            },
            ArenaCoverage::Declared(coverage(schema)),
            native_dispositions,
        );
        body.losses = losses;
        body.notes = outcome.notes;
        match spooled_digest {
            Some(digest) => body.with_spooled(digest),
            None => body,
        }
    })
}

struct TolerantEdgePrep<'a> {
    records: cadmpeg_ir::index::records::TopologyRecords<'a>,
    unknown_curves: std::collections::HashSet<
        &'a cadmpeg_ir::ids::CurveId,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    >,
    replaced: Vec<usize>,
}

fn prepare_tolerant_edges(ir: &cadmpeg_ir::CadIr) -> TolerantEdgePrep<'_> {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::identity_hash::FastBuildHasher;
    use std::collections::HashSet;

    let pcurve_edges: HashSet<_, FastBuildHasher> = ir
        .geometry
        .coedges
        .iter()
        .filter(|coedge| !coedge.pcurves.is_empty())
        .map(|coedge| &coedge.edge)
        .collect();
    let records = cadmpeg_ir::index::records::TopologyRecords::new(&ir.geometry);
    let mut unknown_curves = HashSet::with_hasher(FastBuildHasher::default());
    for curve in &ir.geometry.curves {
        if matches!(
            curve.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
        ) {
            unknown_curves.insert(&curve.id);
        }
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
                        || records.curves(curve.as_str()).is_some_and(|c| {
                            if let CurveGeometry::Procedural { construction, .. } = &c.geometry {
                                records
                                    .procedural_curves(construction.as_str())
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
    TolerantEdgePrep {
        records,
        unknown_curves,
        replaced,
    }
}

struct ReplacedAgreementCheck<'a, 'ir> {
    ir: &'a cadmpeg_ir::CadIr,
    prep: &'a TolerantEdgePrep<'ir>,
    replaced_pairs: &'a [(usize, usize)],
    sampled_fits: &'a [cadmpeg_ir::ids::EdgeId],
    context: &'a DecodeContext<'a>,
}

fn check_replaced_agreements(
    ir: &cadmpeg_ir::CadIr,
    prep: &TolerantEdgePrep<'_>,
    replaced_pairs: &[(usize, usize)],
    document: &mut cadmpeg_ir::CadIr,
    recovered_edges: &mut std::collections::HashSet<cadmpeg_ir::ids::EdgeId>,
    sampled_fits: &[cadmpeg_ir::ids::EdgeId],
    context: &DecodeContext<'_>,
) -> Result<(), cadmpeg_core::decode::ResourceLimit> {
    let check = ReplacedAgreementCheck {
        ir,
        prep,
        replaced_pairs,
        sampled_fits,
        context,
    };
    check_replaced_agreements_on(
        &check,
        document,
        recovered_edges,
        cadmpeg_core::parallelism(),
    )
}

fn check_replaced_agreements_on(
    check: &ReplacedAgreementCheck<'_, '_>,
    document: &mut cadmpeg_ir::CadIr,
    recovered_edges: &mut std::collections::HashSet<cadmpeg_ir::ids::EdgeId>,
    workers: usize,
) -> Result<(), cadmpeg_core::decode::ResourceLimit> {
    use cadmpeg_ir::identity_hash::FastBuildHasher;
    use std::collections::HashSet;

    enum EvalErr {
        Limit(cadmpeg_core::decode::ResourceLimit),
        NonFinite,
    }

    const FRACTIONS: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];
    const SEARCH_SAMPLES: u32 = 32;

    let ir = check.ir;
    let prep = check.prep;
    let replaced_pairs = check.replaced_pairs;
    let sampled_fits = check.sampled_fits;
    let context = check.context;

    let sampled_fit_set: HashSet<&cadmpeg_ir::ids::EdgeId, FastBuildHasher> =
        sampled_fits.iter().collect();
    let needs_check = replaced_pairs.iter().any(|&(orig_ordinal, _)| {
        let original = &ir.geometry.edges[orig_ordinal];
        let unknown = original
            .curve()
            .is_some_and(|id| prep.unknown_curves.contains(id));
        !unknown && recovered_edges.contains(&original.id)
    });
    let new_index = needs_check.then(|| {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(document);
        index.warm_geometry();
        index
    });
    let check_one = |ctx: &DecodeContext<'_>,
                     orig_ordinal: usize,
                     doc_ordinal: usize|
     -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
        let original = &ir.geometry.edges[orig_ordinal];
        let replacement = &document.geometry.edges[doc_ordinal];
        let Some(old_range) = original
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get)
        else {
            return Ok(false);
        };
        let Some(new_range) = replacement
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get)
        else {
            return Ok(false);
        };
        let Some(tolerance) = original
            .tolerance
            .map(cadmpeg_ir::scalar::PositiveLength::get)
        else {
            return Ok(false);
        };
        let Some(old_solved) = original
            .curve()
            .and_then(|id| prep.records.curves(id.as_str()))
            .and_then(|c| c.geometry.solved_cache())
        else {
            return Ok(false);
        };
        let Some(replacement_curve) = replacement.curve() else {
            return Ok(false);
        };
        let Some(index) = new_index.as_ref() else {
            return Ok(false);
        };
        let eval_old = |fraction: f64| {
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
                old_solved,
                old_range[0] * (1.0 - fraction) + old_range[1] * fraction,
            ))
        };
        let eval_new = |fraction: f64| {
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::model_curve_point_by_id(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
                index,
                replacement_curve,
                new_range[0] * (1.0 - fraction) + new_range[1] * fraction,
            ))
        };
        let limit = 2.0 * tolerance;
        let Some(old0) = eval_old(0.0)? else {
            return Ok(false);
        };
        let Some(new0) = eval_new(0.0)? else {
            return Ok(false);
        };
        let Some(new1) = eval_new(1.0)? else {
            return Ok(false);
        };
        if old0.get().distance(new0.get()) > limit && old0.get().distance(new1.get()) > limit {
            return Ok(true);
        }
        let mut old_pts = [old0.get(); 5];
        let mut new_pts = [new0.get(); 5];
        new_pts[4] = new1.get();
        for (i, &fraction) in FRACTIONS.iter().enumerate().skip(1) {
            let Some(old) = eval_old(fraction)? else {
                return Ok(false);
            };
            old_pts[i] = old.get();
            if i < 4 {
                let Some(new_pt) = eval_new(fraction)? else {
                    return Ok(false);
                };
                new_pts[i] = new_pt.get();
            }
        }
        let close_forward = old_pts
            .iter()
            .zip(&new_pts)
            .all(|(a, b)| a.distance(*b) <= limit);
        if close_forward {
            return Ok(false);
        }
        let close_reverse = old_pts
            .iter()
            .zip(new_pts.iter().rev())
            .all(|(a, b)| a.distance(*b) <= limit);
        if close_reverse {
            return Ok(false);
        }
        let min_distance = |target: cadmpeg_ir::math::Point3,
                            eval: &dyn Fn(
            f64,
        ) -> Result<
            Option<cadmpeg_ir::scalar::FinitePoint3>,
            cadmpeg_core::decode::ResourceLimit,
        >|
         -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
            match cadmpeg_ir::numeric::minimum::sampled(
                [0.0, 1.0],
                SEARCH_SAMPLES,
                40,
                limit,
                |f| {
                    eval(f)
                        .map_err(EvalErr::Limit)?
                        .map(|pt| pt.get().distance(target))
                        .ok_or(EvalErr::NonFinite)
                },
            ) {
                Ok(found) => Ok(found.map(|m| m.value)),
                Err(EvalErr::NonFinite) => Ok(None),
                Err(EvalErr::Limit(limit)) => Err(limit),
            }
        };
        for &target in &old_pts {
            let Some(d) = min_distance(target, &eval_new)? else {
                return Ok(false);
            };
            if d > limit {
                return Ok(true);
            }
        }
        for &target in &new_pts {
            let Some(d) = min_distance(target, &eval_old)? else {
                return Ok(false);
            };
            if d > limit {
                return Ok(true);
            }
        }
        Ok(false)
    };

    let eligible_indices: Vec<usize> = replaced_pairs
        .iter()
        .enumerate()
        .filter(|&(_, &(orig_ordinal, _))| {
            let original = &ir.geometry.edges[orig_ordinal];
            let unknown = original
                .curve()
                .is_some_and(|id| prep.unknown_curves.contains(id));
            !unknown && recovered_edges.contains(&original.id)
        })
        .map(|(idx, _)| idx)
        .collect();
    let checked = context.try_map_ordered_with(
        Schedule::at_once(workers),
        &eligible_indices,
        |ctx, &pair_idx| {
            let (orig_ordinal, doc_ordinal) = replaced_pairs[pair_idx];
            check_one(ctx, orig_ordinal, doc_ordinal)
        },
    )?;
    let mut agreements = vec![None; replaced_pairs.len()];
    for (&pair_idx, disagrees) in eligible_indices.iter().zip(checked) {
        agreements[pair_idx] = Some(disagrees);
    }

    let mut restore = Vec::new();
    for (pair_idx, &(orig_ordinal, doc_ordinal)) in replaced_pairs.iter().enumerate() {
        let original = &ir.geometry.edges[orig_ordinal];
        if let Some(disagrees) = agreements[pair_idx] {
            if !disagrees || sampled_fit_set.contains(&original.id) {
                recovered_edges.remove(&original.id);
            }
        }
        if !recovered_edges.contains(&document.geometry.edges[doc_ordinal].id) {
            restore.push((orig_ordinal, doc_ordinal));
        }
    }
    drop(new_index);
    for (orig_ordinal, doc_ordinal) in restore {
        document.geometry.edges[doc_ordinal].carrier =
            ir.geometry.edges[orig_ordinal].carrier.clone();
    }
    Ok(())
}

struct CarrierClosureSeeds<'a, 's> {
    candidate_edges: &'s std::collections::HashSet<
        &'a cadmpeg_ir::ids::EdgeId,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    >,
    loops: &'s std::collections::HashSet<
        &'a cadmpeg_ir::ids::LoopId,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    >,
    faces: &'s std::collections::HashSet<
        &'a cadmpeg_ir::ids::FaceId,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    >,
    surfaces: &'s std::collections::HashSet<
        &'a cadmpeg_ir::ids::SurfaceId,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    >,
    curves: &'s std::collections::HashSet<
        &'a cadmpeg_ir::ids::CurveId,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    >,
    pcurves: &'s std::collections::HashSet<
        &'a cadmpeg_ir::ids::PcurveId,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    >,
}

fn clone_carrier_closure<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    seeds: &CarrierClosureSeeds<'a, '_>,
    vertex_ids: &mut std::collections::HashSet<
        &'a cadmpeg_ir::ids::VertexId,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    >,
    point_ids: &mut std::collections::HashSet<
        &'a cadmpeg_ir::ids::PointId,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    >,
    subset: &mut cadmpeg_ir::CadIr,
    context: &DecodeContext<'_>,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    use cadmpeg_ir::identity_hash::FastBuildHasher;
    use cadmpeg_ir::schema::rewrite::typed::RewriteIdentities;
    use std::collections::HashMap;

    #[derive(Clone, Copy)]
    enum Node {
        Surface(usize),
        ProcSurface(usize),
        Curve(usize),
        ProcCurve(usize),
        Pcurve(usize),
        Edge(usize),
        Face(usize),
        Loop(usize),
        Coedge(usize),
        Vertex(usize),
    }

    struct ExtraMaps<'a> {
        edges: HashMap<&'a str, usize, FastBuildHasher>,
        faces: HashMap<&'a str, usize, FastBuildHasher>,
        loops: HashMap<&'a str, usize, FastBuildHasher>,
        coedges: HashMap<&'a str, usize, FastBuildHasher>,
        vertices: HashMap<&'a str, usize, FastBuildHasher>,
        points: HashMap<&'a str, usize, FastBuildHasher>,
    }

    fn build_map<'a, T>(
        items: &'a [T],
        id_of: impl Fn(&'a T) -> &'a str,
    ) -> HashMap<&'a str, usize, FastBuildHasher> {
        let mut map = HashMap::with_capacity_and_hasher(items.len(), FastBuildHasher::default());
        for (idx, item) in items.iter().enumerate() {
            map.insert(id_of(item), idx);
        }
        map
    }

    let CarrierClosureSeeds {
        candidate_edges: candidate_edge_ids,
        loops: loop_ids,
        faces: face_ids,
        surfaces: surface_ids,
        curves: curve_ids,
        pcurves: pcurve_ids,
    } = *seeds;

    let geom = &ir.geometry;
    let surface_map = build_map(&geom.surfaces, |s| s.id.as_str());
    let proc_surface_map = build_map(&geom.procedural_surfaces, |s| s.id.as_str());
    let curve_map = build_map(&geom.curves, |c| c.id.as_str());
    let proc_curve_map = build_map(&geom.procedural_curves, |c| c.id.as_str());
    let pcurve_map = build_map(&geom.pcurves, |p| p.id.as_str());
    let mut extra_maps: Option<ExtraMaps<'a>> = None;

    let mut seen_surfaces = vec![false; geom.surfaces.len()];
    let mut seen_proc_surfaces = vec![false; geom.procedural_surfaces.len()];
    let mut seen_curves = vec![false; geom.curves.len()];
    let mut seen_proc_curves = vec![false; geom.procedural_curves.len()];
    let mut seen_pcurves = vec![false; geom.pcurves.len()];
    let mut seen_edges = vec![false; geom.edges.len()];
    let mut seen_faces = vec![false; geom.faces.len()];
    let mut seen_loops = vec![false; geom.loops.len()];
    let mut seen_coedges = vec![false; geom.coedges.len()];
    let mut seen_vertices = vec![false; geom.vertices.len()];
    let mut seen_points = vec![false; geom.points.len()];
    let mut discovered_vertex_ids: Vec<&'a cadmpeg_ir::ids::VertexId> = Vec::new();
    let mut queue = Vec::new();

    for (idx, s) in geom.surfaces.iter().enumerate() {
        if surface_ids.contains(&s.id) || s.id.as_str().starts_with("cadmpeg:export:") {
            seen_surfaces[idx] = true;
            queue.push(Node::Surface(idx));
        }
    }
    for (idx, s) in geom.procedural_surfaces.iter().enumerate() {
        if s.id.as_str().starts_with("cadmpeg:export:") {
            seen_proc_surfaces[idx] = true;
            queue.push(Node::ProcSurface(idx));
        }
    }
    for (idx, c) in geom.curves.iter().enumerate() {
        if curve_ids.contains(&c.id) || c.id.as_str().starts_with("cadmpeg:export:") {
            seen_curves[idx] = true;
            queue.push(Node::Curve(idx));
        }
    }
    for (idx, c) in geom.procedural_curves.iter().enumerate() {
        if c.id.as_str().starts_with("cadmpeg:export:") {
            seen_proc_curves[idx] = true;
            queue.push(Node::ProcCurve(idx));
        }
    }
    for (idx, p) in geom.pcurves.iter().enumerate() {
        if pcurve_ids.contains(&p.id) || p.id.as_str().starts_with("cadmpeg:export:") {
            seen_pcurves[idx] = true;
            queue.push(Node::Pcurve(idx));
        }
    }
    for (idx, e) in geom.edges.iter().enumerate() {
        if e.id.as_str().starts_with("cadmpeg:export:") && !candidate_edge_ids.contains(&e.id) {
            seen_edges[idx] = true;
            queue.push(Node::Edge(idx));
        }
    }
    for (idx, f) in geom.faces.iter().enumerate() {
        if f.id.as_str().starts_with("cadmpeg:export:") && !face_ids.contains(&f.id) {
            seen_faces[idx] = true;
            queue.push(Node::Face(idx));
        }
    }

    while !queue.is_empty() {
        let mut discovered = Vec::new();
        let mut visit_id = |id: &str| -> Result<(), CodecError> {
            if let Some(&idx) = surface_map.get(id) {
                if !seen_surfaces[idx] {
                    seen_surfaces[idx] = true;
                    discovered.push(Node::Surface(idx));
                }
                return Ok(());
            }
            if let Some(&idx) = proc_surface_map.get(id) {
                if !seen_proc_surfaces[idx] {
                    seen_proc_surfaces[idx] = true;
                    discovered.push(Node::ProcSurface(idx));
                }
                return Ok(());
            }
            if let Some(&idx) = curve_map.get(id) {
                if !seen_curves[idx] {
                    seen_curves[idx] = true;
                    discovered.push(Node::Curve(idx));
                }
                return Ok(());
            }
            if let Some(&idx) = proc_curve_map.get(id) {
                if !seen_proc_curves[idx] {
                    seen_proc_curves[idx] = true;
                    discovered.push(Node::ProcCurve(idx));
                }
                return Ok(());
            }
            if let Some(&idx) = pcurve_map.get(id) {
                if !seen_pcurves[idx] {
                    seen_pcurves[idx] = true;
                    discovered.push(Node::Pcurve(idx));
                }
                return Ok(());
            }
            let maps = extra_maps.get_or_insert_with(|| ExtraMaps {
                edges: build_map(&geom.edges, |e| e.id.as_str()),
                faces: build_map(&geom.faces, |f| f.id.as_str()),
                loops: build_map(&geom.loops, |l| l.id.as_str()),
                coedges: build_map(&geom.coedges, |c| c.id.as_str()),
                vertices: build_map(&geom.vertices, |v| v.id.as_str()),
                points: build_map(&geom.points, |p| p.id.as_str()),
            });
            if let Some(&idx) = maps.edges.get(id) {
                if !seen_edges[idx] {
                    seen_edges[idx] = true;
                    if !candidate_edge_ids.contains(&geom.edges[idx].id) {
                        discovered.push(Node::Edge(idx));
                    }
                }
            } else if let Some(&idx) = maps.faces.get(id) {
                if !seen_faces[idx] {
                    seen_faces[idx] = true;
                    if !face_ids.contains(&geom.faces[idx].id) {
                        discovered.push(Node::Face(idx));
                    }
                }
            } else if let Some(&idx) = maps.loops.get(id) {
                if !seen_loops[idx] {
                    seen_loops[idx] = true;
                    if !loop_ids.contains(&geom.loops[idx].id) {
                        discovered.push(Node::Loop(idx));
                    }
                }
            } else if let Some(&idx) = maps.coedges.get(id) {
                if !seen_coedges[idx] {
                    seen_coedges[idx] = true;
                    if !candidate_edge_ids.contains(&geom.coedges[idx].edge) {
                        discovered.push(Node::Coedge(idx));
                    }
                }
            } else if let Some(&idx) = maps.vertices.get(id) {
                if !seen_vertices[idx] {
                    seen_vertices[idx] = true;
                    discovered.push(Node::Vertex(idx));
                }
            } else if let Some(&idx) = maps.points.get(id) {
                seen_points[idx] = true;
            }
            Ok(())
        };

        for node in queue {
            let walked = match node {
                Node::Surface(idx) => geom.surfaces[idx]
                    .geometry
                    .visit_identity_references(context, &mut visit_id),
                Node::ProcSurface(idx) => geom.procedural_surfaces[idx]
                    .definition()
                    .visit_identity_references(context, &mut visit_id),
                Node::Curve(idx) => geom.curves[idx]
                    .geometry
                    .visit_identity_references(context, &mut visit_id),
                Node::ProcCurve(idx) => geom.procedural_curves[idx]
                    .definition()
                    .visit_identity_references(context, &mut visit_id),
                Node::Pcurve(idx) => {
                    geom.pcurves[idx].visit_identity_references(context, &mut visit_id)
                }
                Node::Edge(idx) => {
                    let edge = &geom.edges[idx];
                    discovered_vertex_ids.extend(edge.vertices());
                    edge.visit_identity_references(context, &mut visit_id)
                }
                Node::Face(idx) => {
                    geom.faces[idx].visit_identity_references(context, &mut visit_id)
                }
                Node::Loop(idx) => {
                    geom.loops[idx].visit_identity_references(context, &mut visit_id)
                }
                Node::Coedge(idx) => {
                    geom.coedges[idx].visit_identity_references(context, &mut visit_id)
                }
                Node::Vertex(idx) => {
                    let vertex = &geom.vertices[idx];
                    discovered_vertex_ids.push(&vertex.id);
                    vertex.visit_identity_references(context, &mut visit_id)
                }
            };
            match walked {
                Ok(()) => {}
                Err(CodecError::ResourceLimit(limit)) => return Err(limit),
                Err(_) => return Ok(false),
            }
        }
        queue = discovered;
    }

    for (idx, p) in geom.pcurves.iter().enumerate() {
        if seen_pcurves[idx] {
            subset.geometry.pcurves.push(p.clone());
        }
    }
    for (idx, s) in geom.surfaces.iter().enumerate() {
        if seen_surfaces[idx] {
            subset.geometry.surfaces.push(s.clone());
        }
    }
    for (idx, s) in geom.procedural_surfaces.iter().enumerate() {
        if seen_proc_surfaces[idx] {
            subset.geometry.procedural_surfaces.push(s.clone());
        }
    }
    for (idx, c) in geom.curves.iter().enumerate() {
        if seen_curves[idx] {
            subset.geometry.curves.push(c.clone());
        }
    }
    for (idx, c) in geom.procedural_curves.iter().enumerate() {
        if seen_proc_curves[idx] {
            subset.geometry.procedural_curves.push(c.clone());
        }
    }
    for (idx, e) in geom.edges.iter().enumerate() {
        if seen_edges[idx] && !candidate_edge_ids.contains(&e.id) {
            subset.geometry.edges.push(e.clone());
        }
    }
    for (idx, f) in geom.faces.iter().enumerate() {
        if seen_faces[idx] && !face_ids.contains(&f.id) {
            subset.geometry.faces.push(f.clone());
        }
    }
    for (idx, lp) in geom.loops.iter().enumerate() {
        if seen_loops[idx] && !loop_ids.contains(&lp.id) {
            subset.geometry.loops.push(lp.clone());
        }
    }
    for (idx, c) in geom.coedges.iter().enumerate() {
        if seen_coedges[idx] && !candidate_edge_ids.contains(&c.edge) {
            subset.geometry.coedges.push(c.clone());
        }
    }
    vertex_ids.extend(discovered_vertex_ids);
    for (idx, p) in geom.points.iter().enumerate() {
        if seen_points[idx] {
            point_ids.insert(&p.id);
        }
    }
    Ok(true)
}

pub(crate) struct EdgeRecoveryOverlayPlan {
    pub(crate) overlay: EdgeRecoveryOverlay,
    pub(crate) sampled: cadmpeg_lower::edge_recovery::SampledRecovery,
}

pub(crate) fn recover_tolerant_edges_overlay(
    ir: &cadmpeg_ir::CadIr,
    context: &DecodeContext<'_>,
) -> Result<EdgeRecoveryOverlayPlan, cadmpeg_core::decode::ResourceLimit> {
    use cadmpeg_ir::geometry::{CurveGeometry, SurfaceGeometry};
    use cadmpeg_ir::identity_hash::FastBuildHasher;
    use cadmpeg_ir::topology::EdgeCarrier;
    use std::collections::HashSet;

    let prep = prepare_tolerant_edges(ir);
    let mut replaced_flags = vec![false; ir.geometry.edges.len()];
    for &ordinal in &prep.replaced {
        replaced_flags[ordinal] = true;
    }
    let candidate_ordinals: Vec<usize> = ir
        .geometry
        .edges
        .iter()
        .enumerate()
        .filter(|&(ordinal, edge)| {
            replaced_flags[ordinal]
                || (edge.curve().is_none()
                    && edge
                        .ends
                        .as_ref()
                        .is_some_and(|ends| ends.start != ends.end))
        })
        .map(|(ordinal, _)| ordinal)
        .collect();
    if candidate_ordinals.is_empty() {
        let mut empty = cadmpeg_ir::CadIr::empty();
        empty.tolerances = ir.tolerances;
        let recovered = cadmpeg_lower::edge_recovery::recover_edge_curves(&empty, context)?;
        return Ok(EdgeRecoveryOverlayPlan {
            overlay: EdgeRecoveryOverlay {
                recovered_edges: HashSet::new(),
                edge_overrides: Vec::new(),
                coedge_overrides: Vec::new(),
                extra_curves: Vec::new(),
            },
            sampled: recovered.sampled,
        });
    }

    let mut subset = cadmpeg_ir::CadIr::empty();
    subset.tolerances = ir.tolerances;
    let mut candidate_edge_ids =
        HashSet::with_capacity_and_hasher(candidate_ordinals.len(), FastBuildHasher::default());
    let mut vertex_ids = match candidate_ordinals.len().checked_mul(2_usize) {
        Some(vertex_cap) => {
            HashSet::with_capacity_and_hasher(vertex_cap, FastBuildHasher::default())
        }
        None => HashSet::with_hasher(FastBuildHasher::default()),
    };
    let mut replaced_pairs = Vec::with_capacity(prep.replaced.len());
    subset.geometry.edges.reserve(candidate_ordinals.len());
    for (doc_ordinal, &orig_ordinal) in candidate_ordinals.iter().enumerate() {
        let mut edge = ir.geometry.edges[orig_ordinal].clone();
        if replaced_flags[orig_ordinal] {
            edge.carrier = EdgeCarrier::Free;
            replaced_pairs.push((orig_ordinal, doc_ordinal));
        }
        candidate_edge_ids.insert(&ir.geometry.edges[orig_ordinal].id);
        for vid in ir.geometry.edges[orig_ordinal].vertices() {
            vertex_ids.insert(vid);
        }
        subset.geometry.edges.push(edge);
    }

    let mut loop_ids = HashSet::with_hasher(FastBuildHasher::default());
    let mut pcurve_ids = HashSet::with_hasher(FastBuildHasher::default());
    let mut curve_ids = HashSet::with_hasher(FastBuildHasher::default());
    for coedge in &ir.geometry.coedges {
        if candidate_edge_ids.contains(&coedge.edge) {
            loop_ids.insert(&coedge.owner_loop);
            for pcurve in &coedge.pcurves {
                pcurve_ids.insert(&pcurve.pcurve);
            }
            if let Some(use_curve) = &coedge.use_curve {
                curve_ids.insert(&use_curve.curve);
            }
            subset.geometry.coedges.push(coedge.clone());
        }
    }
    let mut face_ids = HashSet::with_hasher(FastBuildHasher::default());
    for lp in &ir.geometry.loops {
        if loop_ids.contains(&lp.id) {
            face_ids.insert(&lp.face);
            subset.geometry.loops.push(lp.clone());
        }
    }
    let mut surface_ids = HashSet::with_hasher(FastBuildHasher::default());
    for face in &ir.geometry.faces {
        if face_ids.contains(&face.id) {
            surface_ids.insert(&face.surface);
            subset.geometry.faces.push(face.clone());
        }
    }

    let needs_full_carriers = ir.geometry.surfaces.iter().any(|s| {
        surface_ids.contains(&s.id) && matches!(s.geometry, SurfaceGeometry::Procedural { .. })
    }) || ir.geometry.curves.iter().any(|c| {
        curve_ids.contains(&c.id) && matches!(c.geometry, CurveGeometry::Procedural { .. })
    });

    let mut point_ids = HashSet::with_hasher(FastBuildHasher::default());
    if needs_full_carriers {
        let seeds = CarrierClosureSeeds {
            candidate_edges: &candidate_edge_ids,
            loops: &loop_ids,
            faces: &face_ids,
            surfaces: &surface_ids,
            curves: &curve_ids,
            pcurves: &pcurve_ids,
        };
        let closure_complete = clone_carrier_closure(
            ir,
            &seeds,
            &mut vertex_ids,
            &mut point_ids,
            &mut subset,
            context,
        )?;
        if !closure_complete {
            let existing_edge_ids: HashSet<_, FastBuildHasher> = subset
                .geometry
                .edges
                .iter()
                .map(|edge| edge.id.clone())
                .collect();
            for edge in &ir.geometry.edges {
                if edge.curve().is_some() && !existing_edge_ids.contains(&edge.id) {
                    for vid in edge.vertices() {
                        vertex_ids.insert(vid);
                    }
                    subset.geometry.edges.push(edge.clone());
                }
            }
            let existing_face_ids: HashSet<_, FastBuildHasher> = subset
                .geometry
                .faces
                .iter()
                .map(|face| face.id.clone())
                .collect();
            let proc_surface_ids: HashSet<_, FastBuildHasher> = ir
                .geometry
                .surfaces
                .iter()
                .filter(|s| matches!(s.geometry, SurfaceGeometry::Procedural { .. }))
                .map(|s| &s.id)
                .collect();
            for face in &ir.geometry.faces {
                if proc_surface_ids.contains(&face.surface) && !existing_face_ids.contains(&face.id)
                {
                    subset.geometry.faces.push(face.clone());
                }
            }
            subset.geometry.surfaces.clone_from(&ir.geometry.surfaces);
            subset
                .geometry
                .procedural_surfaces
                .clone_from(&ir.geometry.procedural_surfaces);
            subset.geometry.curves.clone_from(&ir.geometry.curves);
            subset
                .geometry
                .procedural_curves
                .clone_from(&ir.geometry.procedural_curves);
            subset.geometry.pcurves.clone_from(&ir.geometry.pcurves);
        }
    } else {
        for pcurve in &ir.geometry.pcurves {
            if pcurve_ids.contains(&pcurve.id) {
                subset.geometry.pcurves.push(pcurve.clone());
            }
        }
        for surface in &ir.geometry.surfaces {
            if surface_ids.contains(&surface.id) {
                subset.geometry.surfaces.push(surface.clone());
            }
        }
        for curve in &ir.geometry.curves {
            if curve_ids.contains(&curve.id) || curve.id.as_str().starts_with("cadmpeg:export:") {
                subset.geometry.curves.push(curve.clone());
            }
        }
        for procedural in &ir.geometry.procedural_curves {
            if procedural.id.as_str().starts_with("cadmpeg:export:") {
                subset.geometry.procedural_curves.push(procedural.clone());
            }
        }
    }
    for vertex in &ir.geometry.vertices {
        if vertex_ids.contains(&vertex.id) {
            point_ids.insert(&vertex.point);
            subset.geometry.vertices.push(vertex.clone());
        }
    }
    for point in &ir.geometry.points {
        if point_ids.contains(&point.id) {
            subset.geometry.points.push(point.clone());
        }
    }

    let initial_curve_len = subset.geometry.curves.len();
    let recovered = cadmpeg_lower::edge_recovery::recover_edge_curves(&subset, context)?;
    let mut recovered_edges = recovered.recovered_edges;
    let mut sampled = recovered.sampled;
    if recovered_edges.is_empty() {
        return Ok(EdgeRecoveryOverlayPlan {
            overlay: EdgeRecoveryOverlay {
                recovered_edges: HashSet::new(),
                edge_overrides: Vec::new(),
                coedge_overrides: Vec::new(),
                extra_curves: Vec::new(),
            },
            sampled,
        });
    }
    let mut document = recovered.document.into_owned();
    verify_replaced_agreements(
        ir,
        &prep,
        &replaced_pairs,
        &mut document,
        &mut recovered_edges,
        &mut sampled,
        context,
    )?;
    let edge_overrides = document
        .geometry
        .edges
        .into_iter()
        .take(candidate_ordinals.len())
        .filter(|edge| recovered_edges.contains(&edge.id))
        .collect::<Vec<_>>();
    let coedge_overrides = document
        .geometry
        .coedges
        .into_iter()
        .filter(|coedge| recovered_edges.contains(&coedge.edge))
        .collect::<Vec<_>>();
    let used: HashSet<_, FastBuildHasher> = edge_overrides
        .iter()
        .filter_map(cadmpeg_ir::topology::Edge::curve)
        .collect();
    let extra_curves = (document.geometry.curves.into_iter())
        .skip(initial_curve_len)
        .filter(|curve| used.contains(&curve.id))
        .collect();
    Ok(EdgeRecoveryOverlayPlan {
        overlay: EdgeRecoveryOverlay {
            recovered_edges,
            edge_overrides,
            coedge_overrides,
            extra_curves,
        },
        sampled,
    })
}

impl EncoderBackend for StepCodec {
    const FORMAT: FormatId = <Self as CodecBackend>::FORMAT;
    const NAME: &'static str = "STEP";
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Geometry);
    const REUSES_SOURCE: bool = false;
    const EDIT_SUPPORT: EditSupport = EditSupport::EvaluatedOnly;
    const USES_SPOOL: bool = true;
    const APPLIES_DEACTIVATION: bool = true;
    type Target = Catalog;
    const TARGET: Catalog = cadmpeg_ir::write_catalog!(
        StepWriteTarget::TARGETS,
        Some(StepWriteTarget::DEFAULT_INDEX)
    );

    fn plan_resolved(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        input: EncodeInput<'_>,
        target: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        plan(self, ctx, token, input, &target)
    }
}

fn verify_replaced_agreements(
    ir: &cadmpeg_ir::CadIr,
    prep: &TolerantEdgePrep<'_>,
    replaced_pairs: &[(usize, usize)],
    document: &mut cadmpeg_ir::CadIr,
    recovered_edges: &mut std::collections::HashSet<cadmpeg_ir::ids::EdgeId>,
    sampled: &mut cadmpeg_lower::edge_recovery::SampledRecovery,
    context: &DecodeContext<'_>,
) -> Result<(), cadmpeg_core::decode::ResourceLimit> {
    if !replaced_pairs.is_empty() {
        check_replaced_agreements(
            ir,
            prep,
            replaced_pairs,
            document,
            recovered_edges,
            &sampled.fits,
            context,
        )?;
        sampled.retain(|edge| recovered_edges.contains(edge));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn recover_tolerant_edges<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    context: &DecodeContext<'_>,
) -> Result<cadmpeg_lower::edge_recovery::EdgeRecovery<'a>, cadmpeg_core::decode::ResourceLimit> {
    use cadmpeg_ir::topology::EdgeCarrier;

    let prep = prepare_tolerant_edges(ir);
    if prep.replaced.is_empty() {
        return cadmpeg_lower::edge_recovery::recover_edge_curves(ir, context);
    }
    let mut working = ir.clone();
    for ordinal in &prep.replaced {
        working.geometry.edges[*ordinal].carrier = EdgeCarrier::Free;
    }
    let recovered = cadmpeg_lower::edge_recovery::recover_edge_curves(&working, context)?;
    let mut recovered_edges = recovered.recovered_edges;
    let mut sampled = recovered.sampled;
    let mut document = recovered.document.into_owned();
    let replaced_pairs: Vec<_> = prep.replaced.iter().map(|&o| (o, o)).collect();
    verify_replaced_agreements(
        ir,
        &prep,
        &replaced_pairs,
        &mut document,
        &mut recovered_edges,
        &mut sampled,
        context,
    )?;
    Ok(cadmpeg_lower::edge_recovery::EdgeRecovery {
        document: std::borrow::Cow::Owned(document),
        recovered_edges,
        sampled,
    })
}

fn plan_stpx(
    codec: &StepCodec,
    context: &DecodeContext<'_>,
    input: EncodeInput<'_>,
    profile: StpxWriteProfile,
) -> Result<ExportBody, CodecError> {
    let outcome = write_stpx_package(
        input.ir(),
        profile,
        &codec.options,
        context,
        |part_ir, part21_schema, part_opts, ctx| {
            let recovered = recover_tolerant_edges_overlay(part_ir, ctx)?;
            let mut bytes = Vec::new();
            let member = write_step_member_with_refs(
                part_ir,
                &mut bytes,
                part21_schema,
                part_opts,
                recovered.overlay,
                ctx,
            )?;
            let mut losses = member.outcome.losses;
            losses.extend(recovered.sampled.losses(
                |text| StepLossCode::EdgePcurveAgreementSampled.note(text),
                |text| StepLossCode::EdgePcurveSampledToBspline.note(text),
            ));
            Ok(WrittenPartMember {
                bytes,
                losses,
                refs: member.refs,
            })
        },
    )?;
    let part21_schema = codec
        .options
        .xml
        .part21_schema
        .unwrap_or(StepSchema::Ap242Edition3);
    let mut body = ExportBody::new(
        outcome.bytes,
        outcome.census,
        WritePath::Synthesized {
            consumption: Consumption::NotConsumed,
        },
        ArenaCoverage::Declared(coverage_stpx(profile, part21_schema)),
        NativeDispositions::dropped("which the AP242 XML package writer does not write"),
    );
    body.losses = outcome.losses;
    body.notes = outcome.notes;
    Ok(body)
}

fn coverage_stpx(profile: StpxWriteProfile, part21_schema: StepSchema) -> ArenaDispositions {
    use ArenaDisposition::{Reported, Written};
    ArenaDispositions {
        tessellations: if part21_schema.supports_tessellation() {
            Written
        } else {
            Reported
        },
        pmi: match profile {
            StpxWriteProfile::DomainModel => Written,
            StpxWriteProfile::BoModel => Reported,
        },
        ..coverage(part21_schema)
    }
}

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
        saved_views: Omitted,
        appearances: Written,
        appearance_bindings: Written,
        attributes: Dropped,
        pmi: ap242(schema.supports_semantic_pmi()),
        presentation_layers: Written,
        physical_materials: Reported,
        mass_properties: Reported,
        rigid_bodies: Omitted,
        colliders: Omitted,
        articulations: Omitted,
        physics_scenes: Omitted,
        solver_settings: Omitted,
        declared_measures: Reported,
        design: cadmpeg_ir::codec::write::DesignArenaDispositions {
            features: Dropped,
            ..cadmpeg_ir::codec::write::DesignArenaDispositions::uniform(Omitted)
        },
        process: cadmpeg_ir::codec::write::ProcessArenaDispositions::uniform(Omitted),
    }
}

#[cfg(test)]
mod tests {
    use super::{recover_tolerant_edges, recover_tolerant_edges_overlay};
    use crate::dialect::StepSchema;
    use crate::export::{write_step_outcome, write_step_outcome_overlay};
    use crate::options::StepWriteOptions;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
    use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
    use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::{Point2, Point3};
    use cadmpeg_ir::scalar::DirectedParameterRange;
    use cadmpeg_ir::topology::{EdgeCarrier, PcurveUse};

    #[test]
    fn recover_tolerant_edges_overlay_matches_cloned_recovery() {
        for mode in 0..=2 {
            let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
            let edge_id = ir.geometry.edges[0].id.clone();
            let coedge_idx = ir
                .geometry
                .coedges
                .iter()
                .position(|c| c.edge == edge_id)
                .unwrap();
            let loop_id = ir.geometry.coedges[coedge_idx].owner_loop.clone();
            let face_id = ir
                .geometry
                .loops
                .iter()
                .find(|l| l.id == loop_id)
                .unwrap()
                .face
                .clone();
            let surface_id = ir
                .geometry
                .faces
                .iter()
                .find(|f| f.id == face_id)
                .unwrap()
                .surface
                .clone();
            let pcurve_geom = PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
            );
            let pcurve_id: cadmpeg_ir::ids::PcurveId = "test:overlay:pcurve#0".try_into().unwrap();
            ir.geometry.pcurves.push(Pcurve {
                id: pcurve_id.clone(),
                geometry: pcurve_geom.clone(),
                metadata: PcurveMetadata::default(),
            });
            ir.geometry.coedges[coedge_idx].pcurves.push(PcurveUse {
                parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
                ..PcurveUse::new(pcurve_id)
            });
            ir.geometry.edges[0].tolerance = cadmpeg_ir::scalar::PositiveLength::new(1.0e-5);
            if mode == 0 {
                ir.geometry.edges[0].carrier = EdgeCarrier::Free;
            } else if mode == 1 {
                let cid = ir.geometry.edges[0].curve().unwrap().clone();
                ir.geometry
                    .curves
                    .iter_mut()
                    .find(|c| c.id == cid)
                    .unwrap()
                    .geometry =
                    CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None });
            } else {
                let construction: cadmpeg_ir::ids::ProceduralCurveId =
                    "test:overlay:construction#0".try_into().unwrap();
                let support_ctx = IntcurveSupportContext::without_discontinuities(
                    [
                        IntcurveSupportSide {
                            surface: Some(surface_id),
                            pcurve: Some(SupportPcurve::new(
                                pcurve_geom,
                                Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
                            )),
                            ..IntcurveSupportSide::new()
                        },
                        IntcurveSupportSide::new(),
                    ],
                    [0.0, 1.0],
                )
                .unwrap();
                ir.geometry
                    .procedural_curves
                    .push(cadmpeg_ir::geometry::ProceduralCurve::new(
                        construction.clone(),
                        ProceduralCurveDefinition::SurfaceCurve {
                            family: SurfaceCurveFamily::Parametric {
                                context: support_ctx,
                                tail: None,
                            },
                            fit_tolerance: Some(
                                cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(0.1)
                                    .unwrap(),
                            ),
                        },
                    ));
                let cid = ir.geometry.edges[0].curve().unwrap().clone();
                let cache = SolvedCurveGeometry::Nurbs(
                    cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial {
                            points: vec![
                                Point3::new(20.0, 20.0, 20.0),
                                Point3::new(21.0, 20.0, 20.0),
                            ],
                        },
                        false,
                    )
                    .unwrap(),
                );
                ir.geometry
                    .curves
                    .iter_mut()
                    .find(|c| c.id == cid)
                    .unwrap()
                    .geometry = CurveGeometry::Procedural {
                    construction,
                    cache: Some(cache),
                };
            }

            let arena = DecodeArena::new();
            let policy = DecodePolicy::default();
            let context = DecodeContext::new(&arena, &policy, DecodeDepth::Design);

            let cloned = recover_tolerant_edges(&ir, &context).unwrap();
            let overlay = recover_tolerant_edges_overlay(&ir, &context).unwrap();
            assert_eq!(cloned.recovered_edges, overlay.overlay.recovered_edges);
            assert_eq!(cloned.sampled, overlay.sampled);

            let opts = StepWriteOptions::default();
            let mut cloned_bytes = Vec::new();
            write_step_outcome(
                &cloned.document,
                &mut cloned_bytes,
                StepSchema::DEFAULT,
                &opts,
                cloned.recovered_edges,
                &context,
            )
            .unwrap();
            let mut overlay_bytes = Vec::new();
            write_step_outcome_overlay(
                &ir,
                &mut overlay_bytes,
                StepSchema::DEFAULT,
                &opts,
                overlay.overlay,
                &context,
            )
            .unwrap();
            assert_eq!(cloned_bytes, overlay_bytes, "mismatch on mode {mode}");
        }
    }

    #[test]
    fn check_replaced_agreements_parallel_matches_serial() {
        use super::{check_replaced_agreements_on, prepare_tolerant_edges, ReplacedAgreementCheck};
        use std::collections::HashSet;

        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let edge_ids: Vec<_> = ir
            .geometry
            .edges
            .iter()
            .take(4)
            .map(|e| e.id.clone())
            .collect();
        let pcurve_geom = PcurveGeometry::Line(
            LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
        );
        let pcurve_id: cadmpeg_ir::ids::PcurveId = "test:par:pcurve#0".try_into().unwrap();
        ir.geometry.pcurves.push(Pcurve {
            id: pcurve_id.clone(),
            geometry: pcurve_geom,
            metadata: PcurveMetadata::default(),
        });
        for (edge_idx, edge_id) in edge_ids.iter().enumerate() {
            ir.geometry.edges[edge_idx].tolerance = cadmpeg_ir::scalar::PositiveLength::new(1e-5);
            if let Some(coedge) = ir.geometry.coedges.iter_mut().find(|c| c.edge == *edge_id) {
                coedge.pcurves.push(PcurveUse {
                    parameter_range: Some(DirectedParameterRange::new([0.0, 1.0]).unwrap()),
                    ..PcurveUse::new(pcurve_id.clone())
                });
            }
        }
        let prep = prepare_tolerant_edges(&ir);
        let pairs: Vec<(usize, usize)> = (0..4).map(|i| (i, i)).collect();
        let run = |workers: usize| {
            let mut doc = ir.clone();
            let mut rec: HashSet<_> = edge_ids.iter().cloned().collect();
            let arena = DecodeArena::new();
            let policy = DecodePolicy::default();
            let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
            let check = ReplacedAgreementCheck {
                ir: &ir,
                prep: &prep,
                replaced_pairs: &pairs,
                sampled_fits: &[],
                context: &ctx,
            };
            check_replaced_agreements_on(&check, &mut doc, &mut rec, workers).unwrap();
            let mut out: Vec<_> = rec.into_iter().collect();
            out.sort();
            (out, doc.geometry.edges)
        };
        assert_eq!(run(1), run(4));
    }

    #[test]
    fn check_replaced_agreements_accepts_reversed_and_nonuniform_equal_curves() {
        use super::{check_replaced_agreements_on, prepare_tolerant_edges, ReplacedAgreementCheck};
        use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
        use std::collections::HashSet;

        for (case, reversed, offset, expect_replaced) in [
            ("nonuniform_equal", false, 0.0, false),
            ("reversed_equal", true, 0.0, false),
            ("bowed_same_endpoints", false, 0.01, true),
        ] {
            let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
            let arena = DecodeArena::new();
            let policy = DecodePolicy::default();
            let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
            let edge_id = ir.geometry.edges[0].id.clone();
            let curve_id = ir.geometry.edges[0].curve().unwrap().clone();
            let (p0, p1) = {
                let edge = &ir.geometry.edges[0];
                let range = edge.param_range().unwrap().get();
                let solved = ir
                    .geometry
                    .curves
                    .iter()
                    .find(|c| c.id == curve_id)
                    .unwrap()
                    .geometry
                    .solved()
                    .unwrap();
                let a = cadmpeg_ir::eval::decode::curve_point(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Write(&ctx),
                    solved,
                    range[0],
                )
                .unwrap()
                .get();
                let b = cadmpeg_ir::eval::decode::curve_point(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Write(&ctx),
                    solved,
                    range[1],
                )
                .unwrap()
                .get();
                (a, b)
            };
            let mut doc = ir.clone();
            let new_poles = if reversed {
                vec![p1, p0]
            } else {
                let mid = Point3::new(
                    p0.x + 0.1 * (p1.x - p0.x),
                    p0.y + 0.1 * (p1.y - p0.y) + offset,
                    p0.z + 0.1 * (p1.z - p0.z) + offset,
                );
                vec![p0, mid, p1]
            };
            let new_nurbs = if reversed {
                NurbsCurve::new(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    NurbsPoles3::Polynomial { points: new_poles },
                    false,
                )
                .unwrap()
            } else {
                NurbsCurve::new(
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    NurbsPoles3::Polynomial { points: new_poles },
                    false,
                )
                .unwrap()
            };
            let new_curve_id: cadmpeg_ir::ids::CurveId = "test:reparam:curve#0".try_into().unwrap();
            doc.geometry.curves.push(cadmpeg_ir::geometry::Curve::new(
                new_curve_id.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(new_nurbs)),
            ));
            doc.geometry.edges[0].carrier =
                EdgeCarrier::new(Some(new_curve_id), Some([0.0, 1.0])).unwrap();

            ir.geometry.edges[0].tolerance = cadmpeg_ir::scalar::PositiveLength::new(1e-5);
            let construction: cadmpeg_ir::ids::ProceduralCurveId =
                "test:reparam:construction#0".try_into().unwrap();
            ir.geometry
                .procedural_curves
                .push(cadmpeg_ir::geometry::ProceduralCurve::new(
                    construction.clone(),
                    ProceduralCurveDefinition::SurfaceCurve {
                        family: SurfaceCurveFamily::Parametric {
                            context: IntcurveSupportContext::without_discontinuities(
                                [IntcurveSupportSide::new(), IntcurveSupportSide::new()],
                                [0.0, 1.0],
                            )
                            .unwrap(),
                            tail: None,
                        },
                        fit_tolerance: Some(
                            cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(0.1).unwrap(),
                        ),
                    },
                ));
            let old_solved = ir
                .geometry
                .curves
                .iter()
                .find(|c| c.id == curve_id)
                .unwrap()
                .geometry
                .solved()
                .unwrap()
                .clone();
            ir.geometry
                .curves
                .iter_mut()
                .find(|c| c.id == curve_id)
                .unwrap()
                .geometry = CurveGeometry::Procedural {
                construction,
                cache: Some(old_solved),
            };
            let prep = prepare_tolerant_edges(&ir);
            let pairs = [(0, 0)];
            let mut rec = HashSet::from([edge_id.clone()]);
            let check = ReplacedAgreementCheck {
                ir: &ir,
                prep: &prep,
                replaced_pairs: &pairs,
                sampled_fits: &[],
                context: &ctx,
            };
            check_replaced_agreements_on(&check, &mut doc, &mut rec, 1).unwrap();
            assert_eq!(
                rec.contains(&edge_id),
                expect_replaced,
                "case {case}: expected replaced={expect_replaced}"
            );
        }
    }
}

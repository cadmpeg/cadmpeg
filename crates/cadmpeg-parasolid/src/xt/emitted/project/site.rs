// SPDX-License-Identifier: Apache-2.0
//! The neutral per-site material and preparation the projected site starts
//! from.

type HashMap<K, V> = std::collections::HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;
type HashSet<T> = std::collections::HashSet<T, cadmpeg_ir::index::FastBuildHasher>;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::{EmittedProjectionHost, ProjectedBrep, ProjectedSink};
use crate::xt::emitted::replay_solves::{
    CompactInputKey, KeySink, ReplaySolves, SupportEndpointKey, SurfaceDigestScope,
};
use crate::xt::identity::XtScopeRole;
use cadmpeg_ir::annotations::AnnotationBuilder;

fn ordered_fits<I: Sync, T: Send>(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    inputs: &[I],
    evaluate: impl Fn(&DecodeContext<'_>, &I) -> Result<T, CodecError> + Sync,
) -> Result<Vec<T>, CodecError> {
    super::ordered_on_workers(ctx, solves, MAX_FIT_WORKERS, inputs, evaluate)
}

/// Fit the solved cache of every parametric surface curve that states a
/// support surface and pcurve but no cache, so the carrier evaluates without
/// its construction. Returns the number of caches fitted. `solves` shares
/// the fits with the other decodes of the site.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
pub fn complete_parametric_curve_caches(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    brep: &mut ProjectedBrep,
) -> Result<usize, CodecError> {
    use cadmpeg_ir::geometry::{
        procedural_curves::ProceduralCurveDefinition, surface_curves::SurfaceCurveFamily,
        CurveGeometry, SolvedCurveGeometry,
    };
    let surfaces: HashMap<_, _> = brep
        .surfaces
        .iter()
        .map(|surface| (&surface.id, &surface.geometry))
        .collect();
    let constructions: HashMap<_, _> = brep
        .procedural_curves
        .iter()
        .map(|procedural| (&procedural.id, procedural.definition()))
        .collect();
    let mut fitted = 0;
    let mut ends = Vec::new();
    let mut inputs = Vec::new();
    let mut slots = Vec::new();
    for curve in &mut brep.curves {
        let CurveGeometry::Procedural {
            construction,
            cache: cache @ None,
        } = &mut curve.geometry
        else {
            continue;
        };
        let Some(ProceduralCurveDefinition::SurfaceCurve {
            family: SurfaceCurveFamily::Parametric { context, .. },
            ..
        }) = constructions.get(&*construction)
        else {
            continue;
        };
        let side = &context.sides()[0];
        let (Some(surface), Some(pcurve)) = (
            side.surface
                .as_ref()
                .and_then(|surface| surfaces.get(surface).copied()),
            side.pcurve.as_ref(),
        ) else {
            continue;
        };
        let support = super::super::carrier::Support::Surface(surface);
        let breaks: &[f64] = match &pcurve.geometry {
            cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs } => nurbs.knots(),
            _ => &[],
        };
        inputs.push((
            support,
            &pcurve.geometry,
            context.parameter_range().endpoints(),
            breaks,
        ));
        slots.push((&curve.id, cache));
    }
    let fits = ordered_fits(
        ctx,
        solves,
        &inputs,
        |ctx, &(support, pcurve, range, breaks)| {
            ReplaySolves::fit_surface_curve(solves, ctx, support, pcurve, range, breaks)
        },
    )?;
    for ((id, cache), fit) in slots.into_iter().zip(fits) {
        if let Some(nurbs) = fit {
            let poles = nurbs.control_points();
            if let (Some(first), Some(last)) = (poles.first(), poles.last()) {
                ends.push((id.clone(), first.get(), last.get()));
            }
            *cache = Some(SolvedCurveGeometry::Nurbs(nurbs));
            fitted += 1;
        }
    }
    if !ends.is_empty() {
        orient_edges_along_fitted_curves(brep, &ends);
    }
    Ok(fitted)
}

/// Run each edge without a parameter range along its fitted curve: an edge
/// whose vertices lie nearer the reversed curve ends swaps its vertices and
/// the sense of every coedge on it. A closed curve keeps its edges.
fn orient_edges_along_fitted_curves(
    brep: &mut ProjectedBrep,
    ends: &[(
        cadmpeg_ir::ids::CurveId,
        cadmpeg_ir::math::Point3,
        cadmpeg_ir::math::Point3,
    )],
) {
    use cadmpeg_ir::math::Point3;
    let points: HashMap<_, _> = brep
        .points
        .iter()
        .map(|point| (&point.id, point.position().get()))
        .collect();
    let positions: HashMap<_, _> = brep
        .vertices
        .iter()
        .filter_map(|vertex| Some((vertex.id.clone(), *points.get(&vertex.point)?)))
        .collect();
    let ends: HashMap<_, _> = ends
        .iter()
        .filter(|(_, first, last)| Point3::distance(*first, *last) > 0.0)
        .map(|(curve, first, last)| (curve, (*first, *last)))
        .collect();
    let mut reversed = std::collections::HashSet::new();
    for edge in &mut brep.edges {
        if edge.param_range().is_some() {
            continue;
        }
        let Some((first, last)) = edge.curve().and_then(|curve| ends.get(curve)).copied() else {
            continue;
        };
        let (Some(start), Some(end)) = (
            edge.start().and_then(|vertex| positions.get(vertex)),
            edge.end().and_then(|vertex| positions.get(vertex)),
        ) else {
            continue;
        };
        let along = Point3::distance(*start, first) + Point3::distance(*end, last);
        let against = Point3::distance(*start, last) + Point3::distance(*end, first);
        if against < along {
            if let Some(ends) = edge.ends.as_mut() {
                std::mem::swap(&mut ends.start, &mut ends.end);
            }
            reversed.insert(edge.id.clone());
        }
    }
    for coedge in &mut brep.coedges {
        if reversed.contains(&coedge.edge) {
            coedge.sense = coedge.sense.reversed();
        }
    }
}

/// Worker threads for the intersection charts or blend faces of one B-rep.
// resource-cap: MAX_FIT_WORKERS = N
const MAX_FIT_WORKERS: usize = 16;

/// Refine every degree-one surface-intersection chart, and every copy of one
/// in [`ProjectedBrep::bounded_charts`], onto the exact intersection of its two
/// supports. A refinement replaces the chart when
/// its ends and chord error lie within the chart's stored fit tolerance; the
/// chart's parameterization is unchanged, and its construction states the
/// refined chord error, at least the linear resolution, as the cache's fit
/// tolerance. Returns each refined curve and that tolerance. `solves`
/// shares the refinements with the other decodes of the site.
///
/// # Errors
///
/// Propagates the evaluator's refusal.
pub fn refine_intersection_charts(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    brep: &mut ProjectedBrep,
) -> Result<Vec<(cadmpeg_ir::ids::CurveId, f64)>, CodecError> {
    use super::super::chart_refine::{Support, REFINED_CHORD_TOLERANCE_MM};
    use cadmpeg_ir::geometry::{
        blends::BlendRadiusLaw, procedural_curves::ProceduralCurveDefinition, CurveGeometry,
        SolvedCurveGeometry, SurfaceGeometry,
    };

    /// One side of a chart: a surface, or the construction of a
    /// constant-radius rolling-ball blend.
    #[derive(Clone, Copy)]
    enum Side<'a> {
        Surface(&'a SurfaceGeometry),
        Ball(&'a cadmpeg_ir::ids::ProceduralSurfaceId),
    }

    let rolling_index = RollingIndex::new(brep);
    let side_of = |surface: &cadmpeg_ir::ids::SurfaceId| -> Option<Side<'_>> {
        let geometry = *rolling_index.surfaces.get(surface)?;
        let SurfaceGeometry::Procedural { construction, .. } = geometry else {
            return Some(Side::Surface(geometry));
        };
        let (&id, blend) = rolling_index.blends.get_key_value(construction)?;
        let BlendRadiusLaw::Constant { signed_radius } = blend.radius() else {
            return None;
        };
        (signed_radius.magnitude().get() != 0.0).then_some(Side::Ball(id))
    };
    let mut targets = HashMap::default();
    for procedural in &brep.procedural_curves {
        let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
        else {
            continue;
        };
        let Some(tolerance) = procedural
            .cache_fit_tolerance()
            .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get)
            .filter(|&tolerance| tolerance > REFINED_CHORD_TOLERANCE_MM)
        else {
            continue;
        };
        let [Some(first), Some(second)] =
            context.sides().each_ref().map(|side| side.surface.as_ref())
        else {
            continue;
        };
        let (Some(first_side), Some(second_side)) = (side_of(first), side_of(second)) else {
            continue;
        };
        targets.insert(
            procedural.id.clone(),
            ([first_side, second_side], tolerance),
        );
    }
    let ends = |nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve| {
        let cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } = nurbs.pole_rows()
        else {
            return None;
        };
        Some([points.first()?.get(), points.last()?.get()])
    };
    let mut charts = Vec::new();
    for (index, curve) in brep.curves.iter().enumerate() {
        let (stored, sides, tolerance) = match &curve.geometry {
            CurveGeometry::Procedural {
                construction,
                cache: Some(SolvedCurveGeometry::Nurbs(stored)),
            } => {
                let Some(&(sides, tolerance)) = targets.get(construction) else {
                    continue;
                };
                (stored, sides, tolerance)
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(stored)) => {
                let Some(chart) = brep.bounded_charts.get(&curve.id) else {
                    continue;
                };
                let [first, second] = &chart.supports;
                let (Some(first), Some(second)) = (side_of(first), side_of(second)) else {
                    continue;
                };
                if chart.fit_tolerance <= REFINED_CHORD_TOLERANCE_MM {
                    continue;
                }
                (stored, [first, second], chart.fit_tolerance)
            }
            _ => continue,
        };
        if stored.degree() != 1 {
            continue;
        }
        charts.push((index, stored, sides, tolerance));
    }
    let local_spines = super::super::blend_fit::SolvedSpines::default();
    let solved_spines = solves.map_or(&local_spines, ReplaySolves::spines);
    let chart_key = |key: &mut CompactInputKey,
                     stored: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
                     sides: [Side<'_>; 2],
                     tolerance: f64|
     -> Option<()> {
        key.clear();
        key.nurbs_curve(stored)?;
        key.numbers(&[tolerance])?;
        for (slot, side) in sides.into_iter().enumerate() {
            match side {
                Side::Surface(surface) => {
                    key.add([0].into_iter())?;
                    key.surface_geometry(surface)?;
                }
                Side::Ball(id) => {
                    key.add([1].into_iter())?;
                    let touched = match sides[1 - slot] {
                        Side::Surface(other) => rolling_index
                            .blends
                            .get(id)?
                            .supports()
                            .iter()
                            .position(|support| {
                                support.as_ref().and_then(|support| {
                                    rolling_index.surfaces.get(&support.surface)
                                }) == Some(&other)
                            }),
                        Side::Ball(_) => None,
                    };
                    match touched {
                        Some(pos) => {
                            key.add([1, cadmpeg_core::decode::u64_from_index(pos)].into_iter())?;
                        }
                        None => key.add([0].into_iter())?,
                    }
                    rolling_index.blend_inputs(key, id, 0, true, true)?;
                }
            }
        }
        Some(())
    };
    let _digest_scope = SurfaceDigestScope::for_surfaces(&brep.surfaces);
    let refined = {
        let keyed: Vec<_> = charts
            .iter()
            .map(|chart| {
                let key = solves.and_then(|_| {
                    let mut key = CompactInputKey::default();
                    chart_key(&mut key, chart.1, chart.2, chart.3).map(|()| key)
                });
                (chart, key)
            })
            .collect();
        ordered_fits(ctx, solves, &keyed, |ctx, &(chart, key)| {
            let _worker_digest_scope = SurfaceDigestScope::for_surfaces(&brep.surfaces);
            let eval = || {
                let rolling = RollingSides {
                    ctx,
                    index: &rolling_index,
                    solved_spines,
                };
                let vertices = ends(chart.1).map_or_else(Vec::new, Vec::from);
                let memo: RollingMemo<'_, '_> = std::cell::RefCell::default();
                let mut balls = [None, None];
                for (slot, side) in chart.2.iter().enumerate() {
                    if let Side::Ball(construction) = side {
                        let Some(ball) = rolling.blend(construction, &vertices, 0, &memo)? else {
                            return Ok(None);
                        };
                        balls[slot] = Some(ball);
                    }
                }
                for blend in memo.borrow().values().flatten() {
                    blend.reset_seed();
                }
                let support = |slot: usize| -> Option<Support<'_, '_, '_>> {
                    Some(match chart.2[slot] {
                        Side::Surface(surface) => Support::Analytic(surface),
                        Side::Ball(construction) => {
                            let ball = balls[slot].as_deref()?;
                            let Side::Surface(other) = chart.2[1 - slot] else {
                                return Some(Support::Pipe(ball));
                            };
                            let touched = rolling_index
                                .blends
                                .get(construction)?
                                .supports()
                                .iter()
                                .position(|support| {
                                    support.as_ref().and_then(|support| {
                                        rolling_index.surfaces.get(&support.surface)
                                    }) == Some(&other)
                                });
                            match touched {
                                Some(touched) => Support::Track(ball, touched),
                                None => Support::Pipe(ball),
                            }
                        }
                    })
                };
                let (Some(first), Some(second)) = (support(0), support(1)) else {
                    return Ok(None);
                };
                let (on_sup, first_feet) =
                    super::super::chart_refine::stored_on_supports_with_feet(
                        ctx,
                        chart.1,
                        [first, second],
                    )?;
                if on_sup {
                    return Ok(None);
                }
                for blend in memo.borrow().values().flatten() {
                    blend.reset_seed();
                }
                let ch = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(chart.1.clone()));
                let Some(solved) = super::super::chart_refine::refine_with_feet(
                    ctx,
                    &ch,
                    [first, second],
                    first_feet,
                )?
                .map(std::sync::Arc::new) else {
                    return Ok(None);
                };
                let reaches = match (ends(chart.1), ends(&solved.curve)) {
                    (Some(stored), Some(solved)) => {
                        stored[0].distance(solved[0]) <= chart.3
                            && stored[1].distance(solved[1]) <= chart.3
                    }
                    _ => false,
                };
                Ok((reaches && solved.chord_error_mm <= chart.3).then_some(solved))
            };
            let solved = match solves {
                Some(solves) => solves.chart_arc_shared(ctx, key, eval)?,
                None => eval()?,
            };
            Ok::<_, CodecError>(solved.map(|solved| (chart.0, solved)))
        })?
    }
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    let points: HashMap<_, _> = brep
        .points
        .iter()
        .map(|point| (&point.id, point.position().get()))
        .collect();
    let vertices: HashMap<_, _> = brep
        .vertices
        .iter()
        .filter_map(|vertex| Some((&vertex.id, *points.get(&vertex.point)?)))
        .collect();
    let kept = if refined.is_empty() {
        Vec::new()
    } else {
        let proc_by_id: HashMap<_, _> = brep
            .procedural_curves
            .iter()
            .enumerate()
            .map(|(slot, procedural)| (&procedural.id, slot))
            .collect();
        let has_support_pcurves = refined.iter().any(|(index, _)| {
            support_pcurve_context(&brep.curves[*index], &brep.procedural_curves, &proc_by_id)
                .is_some()
        });
        let mut kept = Vec::with_capacity(refined.len());
        if has_support_pcurves {
            let mut check_ir = cadmpeg_ir::CadIr::empty();
            check_ir.geometry.surfaces = std::mem::take(&mut brep.surfaces);
            check_ir.geometry.procedural_surfaces = std::mem::take(&mut brep.procedural_surfaces);
            check_ir.geometry.edges = std::mem::take(&mut brep.edges);
            check_ir.geometry.coedges = std::mem::take(&mut brep.coedges);
            let result = (|| -> Result<(), CodecError> {
                let mut edges: HashMap<_, Vec<_>> = HashMap::default();
                for edge in &check_ir.geometry.edges {
                    if let Some(curve) = edge.curve() {
                        edges.entry(curve).or_default().push(edge);
                    }
                }
                let index = cadmpeg_ir::index::ModelIndex::new_model_only(&check_ir);
                for (curve_slot, solved) in refined {
                    let curve = &brep.curves[curve_slot];
                    let carried = edges.get(&curve.id).map_or(&[][..], Vec::as_slice);
                    if keeps_vertices(ctx, &curve.geometry, &solved.curve, carried, &vertices)?
                        && keeps_support_pcurves(
                            ctx,
                            &index,
                            curve,
                            &brep.procedural_curves,
                            &proc_by_id,
                            &solved,
                        )?
                    {
                        kept.push((curve_slot, solved));
                    }
                }
                Ok(())
            })();
            brep.surfaces = check_ir.geometry.surfaces;
            brep.procedural_surfaces = check_ir.geometry.procedural_surfaces;
            brep.edges = check_ir.geometry.edges;
            brep.coedges = check_ir.geometry.coedges;
            result?;
        } else {
            let mut edges: HashMap<_, Vec<_>> = HashMap::default();
            for edge in &brep.edges {
                if let Some(curve) = edge.curve() {
                    edges.entry(curve).or_default().push(edge);
                }
            }
            for (curve_slot, solved) in refined {
                let curve = &brep.curves[curve_slot];
                let carried = edges.get(&curve.id).map_or(&[][..], Vec::as_slice);
                if keeps_vertices(ctx, &curve.geometry, &solved.curve, carried, &vertices)? {
                    kept.push((curve_slot, solved));
                }
            }
        }
        kept
    };
    drop(vertices);
    drop(points);
    let mut tolerances = HashMap::default();
    let mut out = Vec::with_capacity(kept.len());
    for (index, solved) in kept {
        let curve = &mut brep.curves[index];
        let tolerance = solved.chord_error_mm.max(REFINED_CHORD_TOLERANCE_MM);
        match &mut curve.geometry {
            CurveGeometry::Procedural {
                construction,
                cache,
            } => {
                *cache = Some(SolvedCurveGeometry::Nurbs(solved.curve.clone()));
                tolerances.insert(construction.clone(), tolerance);
                out.push((curve.id.clone(), tolerance));
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
                *nurbs = solved.curve.clone();
                out.push((curve.id.clone(), tolerance));
            }
            CurveGeometry::Solved(_) => {}
        }
    }
    for procedural in &mut brep.procedural_curves {
        if let Some(&tolerance) = tolerances.get(&procedural.id) {
            procedural
                .set_cache_fit_tolerance(Some(tolerance))
                .map_err(CodecError::malformed)?;
        }
    }
    Ok(out)
}

fn support_pcurve_context<'a>(
    curve: &cadmpeg_ir::geometry::Curve,
    procedural_curves: &'a [cadmpeg_ir::geometry::ProceduralCurve],
    proc_by_id: &HashMap<&cadmpeg_ir::ids::ProceduralCurveId, usize>,
) -> Option<(
    &'a cadmpeg_ir::geometry::ProceduralCurve,
    &'a cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext,
)> {
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    let construction = curve.geometry.procedural_construction()?;
    let &proc_slot = proc_by_id.get(construction)?;
    let procedural = &procedural_curves[proc_slot];
    let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition() else {
        return None;
    };
    context
        .sides()
        .iter()
        .any(|side| side.pcurve.is_some())
        .then_some((procedural, context))
}

/// Whether every support pcurve whose ends meet the stored chart within its
/// tolerance still meets the refined chart within the refined tolerance.
fn keeps_support_pcurves(
    ctx: &DecodeContext<'_>,
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    curve: &cadmpeg_ir::geometry::Curve,
    procedural_curves: &[cadmpeg_ir::geometry::ProceduralCurve],
    proc_by_id: &HashMap<&cadmpeg_ir::ids::ProceduralCurveId, usize>,
    refined: &super::super::chart_refine::RefinedChart,
) -> Result<bool, CodecError> {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    let Some((procedural, context)) = support_pcurve_context(curve, procedural_curves, proc_by_id)
    else {
        return Ok(true);
    };
    let stored_failures =
        cadmpeg_ir::validate::geometry_consistency::cache_support_endpoint_failures(
            ctx,
            index,
            curve,
            context,
            Some(
                procedural
                    .cache_fit_tolerance()
                    .map_or(0.0, cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
            ),
        )?;
    let refined_curve = cadmpeg_ir::geometry::Curve {
        id: curve.id.clone(),
        source_object: curve.source_object.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(refined.curve.clone())),
        parameter_range: curve.parameter_range,
    };
    let refined_failures =
        cadmpeg_ir::validate::geometry_consistency::cache_support_endpoint_failures(
            ctx,
            index,
            &refined_curve,
            context,
            Some(
                refined
                    .chord_error_mm
                    .max(super::super::chart_refine::REFINED_CHORD_TOLERANCE_MM),
            ),
        )?;
    Ok(refined_failures
        .iter()
        .all(|side| stored_failures.contains(side)))
}

/// Whether the refined chart passes each vertex of the `edges` the stored
/// chart carries within the linear resolution of the distance at which the
/// stored chart passes that vertex.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
fn keeps_vertices(
    ctx: &DecodeContext<'_>,
    stored: &cadmpeg_ir::geometry::CurveGeometry,
    refined: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    edges: &[&cadmpeg_ir::topology::Edge],
    vertices: &HashMap<&cadmpeg_ir::ids::VertexId, cadmpeg_ir::math::Point3>,
) -> Result<bool, CodecError> {
    use super::super::chart_refine::REFINED_CHORD_TOLERANCE_MM;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    let Some(cache @ SolvedCurveGeometry::Nurbs(stored_nurbs)) = stored.solved() else {
        return Ok(true);
    };
    let (Some(stored_domain), Some(refined_domain)) = (
        cadmpeg_ir::eval::nurbs_curve_parameter_domain(stored_nurbs),
        cadmpeg_ir::eval::nurbs_curve_parameter_domain(refined),
    ) else {
        return Ok(true);
    };
    let stored = CurveGeometry::Solved(cache.clone());
    let refined_geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(refined.clone()));
    for edge in edges {
        let seeds = edge.param_range().map_or(
            stored_domain.endpoints(),
            cadmpeg_ir::units::FiniteVector::get,
        );
        for (seed, vertex) in seeds.into_iter().zip([edge.start(), edge.end()]) {
            let Some(&position) = vertex.and_then(|vertex| vertices.get(vertex)) else {
                continue;
            };
            let (Some((_, before)), Some((_, after))) = (
                nearest_chart_parameter(ctx, &stored, stored_domain.endpoints(), seed, position)?,
                nearest_chart_parameter(
                    ctx,
                    &refined_geometry,
                    refined_domain.endpoints(),
                    seed,
                    position,
                )?,
            ) else {
                continue;
            };
            if after > before + REFINED_CHORD_TOLERANCE_MM {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Newton steps that move an edge end to the nearest point of its refined
/// chart.
const REFINED_END_STEPS: usize = 16;
/// Central-difference step of the refined chart's derivatives, as a share of
/// its parameter domain.
const REFINED_END_DIFFERENCE: f64 = 1.0e-7;

/// Re-reads each edge on a refined chart against the refined chart: each end
/// of a bounded edge moves to the chart parameter nearest its vertex, and an
/// edge whose tolerance the stored chart raised states the refined chart's
/// fit tolerance, the gap between its vertices and the chart, and the
/// tolerance the EDGE record states, whichever is largest.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
pub(crate) fn restate_refined_chart_edges(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    brep: &mut ProjectedBrep,
    refined: &[(cadmpeg_ir::ids::CurveId, f64)],
    chart_edges: &std::collections::BTreeMap<
        cadmpeg_ir::ids::EdgeId,
        Option<cadmpeg_ir::scalar::PositiveLength>,
    >,
) -> Result<(), CodecError> {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    type EdgeRestatement = (usize, Option<[f64; 2]>, Option<f64>);
    if refined.is_empty() {
        return Ok(());
    }
    let refined: HashMap<_, _> = refined
        .iter()
        .map(|(id, tolerance)| (id, *tolerance))
        .collect();
    let refined_ids = refined.clone();
    let curves: HashMap<_, _> = brep
        .curves
        .iter()
        .map(|curve| (&curve.id, &curve.geometry))
        .collect();
    let points: HashMap<_, _> = brep
        .points
        .iter()
        .map(|point| (&point.id, point.position().get()))
        .collect();
    let vertex_points: HashMap<_, _> = brep
        .vertices
        .iter()
        .filter_map(|vertex| Some((&vertex.id, *points.get(&vertex.point)?)))
        .collect();
    let compute_edge = |ctx: &DecodeContext<'_>,
                        geometry: &CurveGeometry,
                        domain: [f64; 2],
                        stated_range: Option<[f64; 2]>,
                        endpoint_positions: [Option<cadmpeg_ir::math::Point3>; 2]|
     -> Result<(Option<[f64; 2]>, f64), CodecError> {
        // An edge without a range is closed: its one vertex is searched for
        // from both ends of the chart, and the nearer foot counts.
        let mut ends = stated_range.unwrap_or(domain);
        let mut gaps = Vec::with_capacity(2);
        for (end, position) in ends.iter_mut().zip(endpoint_positions) {
            let Some(position) = position else {
                continue;
            };
            let Some((parameter, distance)) =
                nearest_chart_parameter(ctx, geometry, domain, *end, position)?
            else {
                continue;
            };
            *end = parameter;
            gaps.push(distance);
        }
        let gap = if stated_range.is_some() {
            gaps.iter().copied().fold(0.0, f64::max)
        } else {
            gaps.iter().copied().reduce(f64::min).unwrap_or(0.0)
        };
        let range = stated_range.map(|stated| if ends[0] < ends[1] { ends } else { stated });
        let mut gap = gap;
        if let Some(range) = range.filter(|range| *range != ends) {
            // A re-read that would reverse the range keeps the stated one,
            // and the gap is read at its ends.
            for (parameter, position) in range.into_iter().zip(endpoint_positions) {
                let (Some(position), Some(point)) = (
                    position,
                    super::super::evaluate::curve_point(ctx, geometry, parameter)?,
                ) else {
                    continue;
                };
                gap = gap.max(point.get().distance(position));
            }
        }
        Ok((range, gap))
    };
    let mut edge_tasks = Vec::new();
    for (index, edge) in brep.edges.iter().enumerate() {
        let Some(curve) = edge.curve() else {
            continue;
        };
        let Some(&chart_tolerance) = refined.get(curve) else {
            continue;
        };
        let Some(&geometry) = curves.get(curve) else {
            continue;
        };
        let Some(SolvedCurveGeometry::Nurbs(nurbs)) = geometry.solved() else {
            continue;
        };
        let Some(domain) = cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs)
            .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
        else {
            continue;
        };
        let stated_range = edge.param_range().map(cadmpeg_ir::units::FiniteVector::get);
        let endpoint_positions = [edge.start(), edge.end()]
            .map(|vertex| vertex.and_then(|vertex| vertex_points.get(vertex).copied()));
        edge_tasks.push((
            index,
            &edge.id,
            geometry,
            domain,
            stated_range,
            endpoint_positions,
            chart_tolerance,
        ));
    }
    let mut restated: Vec<EdgeRestatement> = Vec::with_capacity(edge_tasks.len());
    if let Some(solves) = solves {
        let mut results: Vec<Option<EdgeRestatement>> = vec![None; edge_tasks.len()];
        let mut misses = Vec::new();
        let mut scratch_key = CompactInputKey::default();
        for (
            slot,
            &(index, edge_id, geometry, domain, stated_range, endpoint_positions, chart_tolerance),
        ) in edge_tasks.iter().enumerate()
        {
            if endpoint_positions.iter().all(Option::is_none) {
                misses.push((
                    slot,
                    index,
                    edge_id,
                    geometry,
                    domain,
                    stated_range,
                    endpoint_positions,
                    chart_tolerance,
                    None,
                ));
                continue;
            }
            scratch_key.clear();
            let keyed = (|| {
                scratch_key.solved_curve(geometry.solved()?)?;
                scratch_key.numbers(&domain)?;
                match stated_range {
                    Some(r) => {
                        scratch_key.add([1].into_iter())?;
                        scratch_key.numbers(&r)?;
                    }
                    None => scratch_key.add([0].into_iter())?,
                }
                for pos in endpoint_positions {
                    match pos {
                        Some(p) => {
                            scratch_key.add([1].into_iter())?;
                            scratch_key.points(&[p])?;
                        }
                        None => scratch_key.add([0].into_iter())?,
                    }
                }
                Some(())
            })()
            .is_some();
            if keyed {
                if let Some((range, gap)) = solves.lookup_restate_chart_edge(ctx, &scratch_key) {
                    let tolerance = chart_edges.get(edge_id).map(|stated| {
                        let mut tolerance = chart_tolerance.max(gap);
                        if let Some(stated) = stated {
                            tolerance = tolerance.max(stated.get());
                        }
                        tolerance
                    });
                    results[slot] = Some((index, range, tolerance));
                    continue;
                }
            }
            misses.push((
                slot,
                index,
                edge_id,
                geometry,
                domain,
                stated_range,
                endpoint_positions,
                chart_tolerance,
                keyed.then_some(scratch_key),
            ));
        }
        let solved_misses = ordered_fits(
            ctx,
            Some(solves),
            &misses,
            |ctx,
             &(
                slot,
                index,
                edge_id,
                geometry,
                domain,
                stated_range,
                endpoint_positions,
                chart_tolerance,
                key,
            )| {
                let (range, gap) = match key {
                    Some(key) => solves.restate_chart_edge(ctx, Some(key), || {
                        compute_edge(ctx, geometry, domain, stated_range, endpoint_positions)
                    })?,
                    None => compute_edge(ctx, geometry, domain, stated_range, endpoint_positions)?,
                };
                let tolerance = chart_edges.get(edge_id).map(|stated| {
                    let mut tolerance = chart_tolerance.max(gap);
                    if let Some(stated) = stated {
                        tolerance = tolerance.max(stated.get());
                    }
                    tolerance
                });
                Ok::<_, CodecError>((slot, index, range, tolerance))
            },
        )?;
        for (slot, index, range, tolerance) in solved_misses {
            results[slot] = Some((index, range, tolerance));
        }
        restated.extend(results.into_iter().flatten());
    } else {
        restated = ordered_fits(
            ctx,
            None,
            &edge_tasks,
            |ctx,
             &(
                index,
                edge_id,
                geometry,
                domain,
                stated_range,
                endpoint_positions,
                chart_tolerance,
            )| {
                let (range, gap) =
                    compute_edge(ctx, geometry, domain, stated_range, endpoint_positions)?;
                let tolerance = chart_edges.get(edge_id).map(|stated| {
                    let mut tolerance = chart_tolerance.max(gap);
                    if let Some(stated) = stated {
                        tolerance = tolerance.max(stated.get());
                    }
                    tolerance
                });
                Ok::<_, CodecError>((index, range, tolerance))
            },
        )?;
    }
    for (index, range, tolerance) in restated {
        let edge = &mut brep.edges[index];
        if let Some(range) = range {
            if let Ok(carrier) =
                cadmpeg_ir::topology::EdgeCarrier::new(edge.curve().cloned(), Some(range))
            {
                edge.carrier = carrier;
            }
        }
        if let Some(tolerance) = tolerance.and_then(cadmpeg_ir::scalar::PositiveLength::new) {
            edge.tolerance = Some(tolerance);
        }
    }
    restate_refined_chart_pcurves(ctx, solves, brep, &refined_ids)
}

/// Samples of a coedge pcurve that its departure from a refined chart is
/// measured at.
const REFINED_PCURVE_SAMPLES: usize = 64;
/// Nodes of a degree-one coedge pcurve that is refined onto a refined chart.
const REFINED_PCURVE_NODES: usize = 64;
/// Maximum midpoint subdivisions per piece of a refined cubic pcurve.
// resource-cap: MAX_PCURVE_SPLIT_DEPTH = 4
const MAX_PCURVE_SPLIT_DEPTH: usize = 4;
/// Maximum pieces a refined cubic pcurve may hold.
// resource-cap: MAX_REFINED_PCURVE_PIECES = 4
const MAX_REFINED_PCURVE_PIECES: usize = 1 << 10;
/// Samples of a refined pcurve that its departure is measured at: several
/// between each two nodes.
const REFINED_PCURVE_CHECK_SAMPLES: usize = 4 * REFINED_PCURVE_NODES;
/// Gauss-Newton steps that move a refined pcurve node to the surface point
/// nearest its chart point.
const REFINED_PCURVE_FOOT_STEPS: usize = 16;
/// Squared residual threshold (mm^2) below which surface-foot iteration stops.
const REFINED_PCURVE_FOOT_RESIDUAL_SQ_MM2: f64 = 1.0e-18;
/// Distance threshold (mm) below which a nearest-chart-parameter search stops.
const REFINED_CHART_NEAR_MM: f64 = 1.0e-9;

/// Restates each pcurve with a stated fit tolerance that a coedge on a solved
/// surface uses along a refined chart.
///
/// A line or degree-one polynomial pcurve with a stated fit tolerance that one
/// coedge uses is refined onto the refined chart: its nodes are the surface
/// parameters of the chart points at evenly spaced parameters of its range,
/// from the stored pcurve's parameters. The refined pcurve replaces the stored
/// one when its departure from the chart is less than the stored pcurve's, and
/// states that departure plus the linear resolution, capped at the stored
/// tolerance when the stored departure already obeyed that tolerance.
///
/// Any other pcurve keeps its geometry, and its fit tolerance rises to the
/// largest distance of its image from the refined chart, plus the linear
/// resolution, where that distance exceeds it. The stored tolerance bounds
/// the pcurve's departure from the stored chart, which the refined chart
/// replaces.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
fn solved_surface_of(
    geometry: &cadmpeg_ir::geometry::SurfaceGeometry,
) -> Option<&cadmpeg_ir::geometry::SolvedSurfaceGeometry> {
    match geometry {
        cadmpeg_ir::geometry::SurfaceGeometry::Solved(solved)
        | cadmpeg_ir::geometry::SurfaceGeometry::Procedural {
            cache: Some(solved),
            ..
        } => Some(solved),
        cadmpeg_ir::geometry::SurfaceGeometry::Procedural { cache: None, .. } => None,
    }
}

fn restate_refined_chart_pcurves(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    brep: &mut ProjectedBrep,
    refined: &HashMap<&cadmpeg_ir::ids::CurveId, f64>,
) -> Result<(), CodecError> {
    use super::super::chart_refine::REFINED_CHORD_TOLERANCE_MM;
    use cadmpeg_ir::geometry::pcurve::PcurveMetadata;
    use cadmpeg_ir::geometry::SolvedCurveGeometry;
    type PcurveRestatement = (
        usize,
        f64,
        Option<(cadmpeg_ir::geometry::pcurve::PcurveGeometry, f64)>,
    );
    let edges: HashMap<_, _> = brep.edges.iter().map(|edge| (&edge.id, edge)).collect();
    let loop_faces: HashMap<_, _> = brep.loops.iter().map(|lp| (&lp.id, &lp.face)).collect();
    let face_surfaces: HashMap<_, _> = brep
        .faces
        .iter()
        .map(|face| (&face.id, &face.surface))
        .collect();
    let surfaces: HashMap<_, _> = brep
        .surfaces
        .iter()
        .filter_map(|surface| Some((&surface.id, solved_surface_of(&surface.geometry)?)))
        .collect();
    let curves: HashMap<_, _> = brep
        .curves
        .iter()
        .map(|curve| (&curve.id, &curve.geometry))
        .collect();
    let pcurves: HashMap<_, _> = brep
        .pcurves
        .iter()
        .enumerate()
        .map(|(index, pcurve)| (&pcurve.id, index))
        .collect();
    let mut uses: HashMap<usize, usize> = HashMap::default();
    for coedge in &brep.coedges {
        for pcurve_use in &coedge.pcurves {
            if let Some(&index) = pcurves.get(&pcurve_use.pcurve) {
                *uses.entry(index).or_default() += 1;
            }
        }
    }
    let mut candidates = Vec::new();
    for coedge in &brep.coedges {
        let Some(edge) = edges.get(&coedge.edge) else {
            continue;
        };
        let Some(curve) = edge.curve().filter(|curve| refined.contains_key(curve)) else {
            continue;
        };
        let Some(&geometry) = curves.get(curve) else {
            continue;
        };
        let Some(SolvedCurveGeometry::Nurbs(nurbs)) = geometry.solved() else {
            continue;
        };
        let Some(domain) = cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs)
            .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
        else {
            continue;
        };
        let Some(&surface) = loop_faces
            .get(&coedge.owner_loop)
            .and_then(|face| face_surfaces.get(*face))
            .and_then(|surface| surfaces.get(*surface))
        else {
            continue;
        };
        for pcurve_use in &coedge.pcurves {
            let Some(&index) = pcurves.get(&pcurve_use.pcurve) else {
                continue;
            };
            let pcurve = &brep.pcurves[index];
            if pcurve.metadata.fit_tolerance().is_none() {
                continue;
            }
            let Some(pcurve_range) = pcurve_use_parameter_range(pcurve, pcurve_use, edge) else {
                continue;
            };
            candidates.push((index, pcurve_range, surface, geometry, domain));
        }
    }
    let restatements: Vec<Option<PcurveRestatement>> = if let Some(solves) = solves {
        let mut results: Vec<Option<PcurveRestatement>> = vec![None; candidates.len()];
        let mut misses = Vec::new();
        let mut scratch_key = CompactInputKey::default();
        for (slot, &(index, pcurve_range, surface, geometry, domain)) in
            candidates.iter().enumerate()
        {
            let pcurve = &brep.pcurves[index];
            let single_use = uses.get(&index) == Some(&1);
            scratch_key.clear();
            let keyed = (|| {
                scratch_key.pcurve(&pcurve.geometry)?;
                scratch_key.numbers(&pcurve_range)?;
                scratch_key.surface(surface)?;
                scratch_key.solved_curve(geometry.solved()?)?;
                scratch_key.numbers(&domain)?;
                scratch_key.add([u64::from(single_use)].into_iter())?;
                Some(())
            })()
            .is_some();
            if keyed {
                if let Some((departure, replacement)) =
                    solves.lookup_restate_chart_pcurve(ctx, &scratch_key)
                {
                    results[slot] = Some((index, departure, replacement));
                    continue;
                }
            }
            misses.push((
                slot,
                index,
                pcurve_range,
                surface,
                geometry,
                domain,
                single_use,
                keyed.then_some(scratch_key),
            ));
        }
        let solved_misses = ordered_fits(
            ctx,
            Some(solves),
            &misses,
            |ctx, &(slot, index, pcurve_range, surface, geometry, domain, single_use, key)| {
                let (departure, replacement) = solves.restate_chart_pcurve(ctx, key, || {
                    let pcurve = &brep.pcurves[index];
                    let departure = chart_departure(
                        ctx,
                        &pcurve.geometry,
                        pcurve_range,
                        surface,
                        geometry,
                        domain,
                        REFINED_PCURVE_SAMPLES,
                    )?;
                    let mut replacement = None;
                    if single_use && departure > REFINED_CHORD_TOLERANCE_MM {
                        if let Some(candidate) = refined_chart_pcurve(
                            ctx,
                            &pcurve.geometry,
                            pcurve_range,
                            surface,
                            geometry,
                            domain,
                        )? {
                            let refined_departure = chart_departure(
                                ctx,
                                &candidate,
                                pcurve_range,
                                surface,
                                geometry,
                                domain,
                                REFINED_PCURVE_CHECK_SAMPLES,
                            )?;
                            if refined_departure < departure {
                                replacement = Some((candidate, refined_departure));
                            }
                        }
                    }
                    Ok((departure, replacement))
                })?;
                Ok::<_, CodecError>(Some((slot, index, departure, replacement)))
            },
        )?;
        for item in solved_misses.into_iter().flatten() {
            let (slot, index, departure, replacement) = item;
            results[slot] = Some((index, departure, replacement));
        }
        results
    } else {
        ordered_fits(
            ctx,
            None,
            &candidates,
            |ctx, &(index, pcurve_range, surface, geometry, domain)| {
                let pcurve = &brep.pcurves[index];
                let departure = chart_departure(
                    ctx,
                    &pcurve.geometry,
                    pcurve_range,
                    surface,
                    geometry,
                    domain,
                    REFINED_PCURVE_SAMPLES,
                )?;
                let mut replacement = None;
                if uses.get(&index) == Some(&1) && departure > REFINED_CHORD_TOLERANCE_MM {
                    if let Some(candidate) = refined_chart_pcurve(
                        ctx,
                        &pcurve.geometry,
                        pcurve_range,
                        surface,
                        geometry,
                        domain,
                    )? {
                        let refined_departure = chart_departure(
                            ctx,
                            &candidate,
                            pcurve_range,
                            surface,
                            geometry,
                            domain,
                            REFINED_PCURVE_CHECK_SAMPLES,
                        )?;
                        if refined_departure < departure {
                            replacement = Some((candidate, refined_departure));
                        }
                    }
                }
                Ok(Some((index, departure, replacement)))
            },
        )?
    };
    let mut departures: HashMap<usize, f64> = HashMap::default();
    let mut replacements: HashMap<usize, (cadmpeg_ir::geometry::pcurve::PcurveGeometry, f64)> =
        HashMap::default();
    for item in restatements.into_iter().flatten() {
        let (index, departure, replacement) = item;
        let entry = departures.entry(index).or_insert(0.0);
        *entry = entry.max(departure);
        if let Some(replacement) = replacement {
            replacements.insert(index, replacement);
        }
    }
    for (index, departure) in departures {
        let metadata = &brep.pcurves[index].metadata;
        let PcurveMetadata::General { .. } = metadata else {
            continue;
        };
        if let Some((geometry, refined_departure)) = replacements.remove(&index) {
            let bound = refined_departure + REFINED_CHORD_TOLERANCE_MM;
            let bound = metadata
                .fit_tolerance()
                .filter(|stated| stated.get() >= departure)
                .map_or(bound, |stated| stated.get().min(bound));
            let Some(fit) = cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(bound).ok()
            else {
                continue;
            };
            brep.pcurves[index].metadata = PcurveMetadata::general(
                metadata.wrapper_reversed(),
                metadata.parameter_range(),
                Some(fit),
            );
            brep.pcurves[index].geometry = geometry;
            continue;
        }
        let bound = departure + REFINED_CHORD_TOLERANCE_MM;
        if metadata
            .fit_tolerance()
            .is_some_and(|stated| stated.get() >= departure)
        {
            continue;
        }
        let Some(fit) = cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(bound).ok()
        else {
            continue;
        };
        brep.pcurves[index].metadata = PcurveMetadata::general(
            metadata.wrapper_reversed(),
            metadata.parameter_range(),
            Some(fit),
        );
    }
    Ok(())
}

/// The parameter range over which `pcurve_use` evaluates `pcurve`.
fn pcurve_use_parameter_range(
    pcurve: &cadmpeg_ir::geometry::pcurve::Pcurve,
    pcurve_use: &cadmpeg_ir::topology::PcurveUse,
    edge: &cadmpeg_ir::topology::Edge,
) -> Option<[f64; 2]> {
    pcurve
        .metadata
        .parameter_range()
        .map(cadmpeg_ir::units::FiniteVector::get)
        .and_then(crate::xt::carrier::pcurves::ordered_parameter_range)
        .or_else(|| crate::xt::carrier::pcurves::pcurve_parameter_range(&pcurve.geometry))
        .or_else(|| {
            pcurve_use
                .parameter_range
                .map(cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::endpoints)
                .and_then(crate::xt::carrier::pcurves::ordered_parameter_range)
        })
        .or_else(|| {
            edge.param_range()
                .map(cadmpeg_ir::units::FiniteVector::get)
                .and_then(crate::xt::carrier::pcurves::ordered_parameter_range)
        })
}

/// The largest distance of the image of `pcurve` on `surface` from `chart`
/// over `samples` even steps of `[low, high]`, each sample's foot on the
/// chart searched in `domain` from the sample's own parameter.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
fn chart_departure(
    ctx: &DecodeContext<'_>,
    pcurve: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
    [low, high]: [f64; 2],
    surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    chart: &cadmpeg_ir::geometry::CurveGeometry,
    domain: [f64; 2],
    samples: usize,
) -> Result<f64, CodecError> {
    let mut departure: f64 = 0.0;
    for sample in 0..=samples {
        let fraction = cadmpeg_core::convert::f64_from_index(sample).unwrap_or(0.0)
            / cadmpeg_core::convert::f64_from_index(samples).unwrap_or(1.0);
        let t = low + (high - low) * fraction;
        let Some(uv) = super::super::evaluate::pcurve_uv(ctx, pcurve, t)? else {
            continue;
        };
        let uv = uv.get();
        let Some(point) = super::super::evaluate::solved_surface_point(ctx, surface, uv.u, uv.v)?
        else {
            continue;
        };
        if let Some(expected) = super::super::evaluate::curve_point(ctx, chart, t)? {
            let direct = point.get().distance(expected.get());
            if direct <= super::super::chart_refine::REFINED_CHORD_TOLERANCE_MM {
                departure = departure.max(direct);
                continue;
            }
        }
        if let Some((_, distance)) = nearest_chart_parameter(ctx, chart, domain, t, point.get())? {
            departure = departure.max(distance);
        }
    }
    Ok(departure)
}

/// The degree-one pcurve on `surface` through the surface parameters of the
/// points of `chart` at evenly spaced parameters of `[low, high]` for a
/// line or degree-one polynomial `pcurve`, each searched from `pcurve`'s
/// parameters there. `None` for another pcurve, a range outside the chart's
/// `domain`, or a chart point whose search does not converge.
///
/// An end on a point where the surface collapses one parameter takes that
/// parameter from the curve that ends there.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
pub(super) fn refined_chart_pcurve(
    ctx: &DecodeContext<'_>,
    pcurve: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
    [low, high]: [f64; 2],
    surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    chart: &cadmpeg_ir::geometry::CurveGeometry,
    [lower, upper]: [f64; 2],
) -> Result<Option<cadmpeg_ir::geometry::pcurve::PcurveGeometry>, CodecError> {
    use cadmpeg_ir::geometry::nurbs::NurbsPoles3;
    use cadmpeg_ir::geometry::pcurve::{
        PcurveGeometry, PcurveNurbs, PcurveNurbsPoles, WeightedPole2,
    };
    use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
    let supported = match pcurve {
        PcurveGeometry::Line(_) => true,
        PcurveGeometry::Nurbs { nurbs } => {
            nurbs.degree() == 1
                && !nurbs.periodic()
                && matches!(nurbs.pole_rows(), PcurveNurbsPoles::Polynomial { .. })
        }
        _ => false,
    };
    if !supported {
        return Ok(None);
    }
    if !(lower <= low && low < high && high <= upper) {
        return Ok(None);
    }
    if let SolvedSurfaceGeometry::Plane(plane) = surface {
        if let Some(SolvedCurveGeometry::Nurbs(nurbs)) = chart.solved() {
            let origin = plane.origin().get();
            let u_axis = *plane.frame().reference().as_raw();
            let v_axis = plane.frame().axis().as_raw().cross(u_axis);
            let project = |point: cadmpeg_ir::math::Point3| {
                let offset = point.vector_from(origin);
                cadmpeg_ir::units::FinitePoint2::new(cadmpeg_ir::math::Point2::new(
                    offset.dot(u_axis),
                    offset.dot(v_axis),
                ))
            };
            let projected = match nurbs.pole_rows() {
                NurbsPoles3::Polynomial { points } => points
                    .iter()
                    .map(|p| project(p.get()))
                    .collect::<Option<Vec<_>>>()
                    .map(|points| PcurveNurbsPoles::Polynomial { points }),
                NurbsPoles3::Rational { points } => points
                    .iter()
                    .map(|pole| {
                        Some(WeightedPole2 {
                            point: project(pole.point.get())?,
                            weight: pole.weight,
                        })
                    })
                    .collect::<Option<Vec<_>>>()
                    .map(|points| PcurveNurbsPoles::Rational { points }),
            };
            if let Some(poles) = projected {
                if let Ok(planar) = PcurveNurbs::new(
                    nurbs.degree(),
                    nurbs.knots().clone(),
                    poles,
                    nurbs.periodic(),
                ) {
                    return Ok(Some(PcurveGeometry::Nurbs { nurbs: planar }));
                }
            }
        }
    }
    let periods = crate::xt::carrier::offset::solved_surface_periods(surface);
    let unwrap_uv = |mut uv: cadmpeg_ir::math::Point2, prev: Option<cadmpeg_ir::math::Point2>| {
        if let Some(prev) = prev {
            if let Some(period) = periods[0] {
                uv.u = crate::xt::carrier::offset::lift_periodic_parameter(uv.u, prev.u, period);
            }
            if let Some(period) = periods[1] {
                uv.v = crate::xt::carrier::offset::lift_periodic_parameter(uv.v, prev.v, period);
            }
        }
        uv
    };
    let mut nodes = Vec::with_capacity(REFINED_PCURVE_NODES + 1);
    let mut prev_uv = None;
    for node in 0..=REFINED_PCURVE_NODES {
        let fraction = cadmpeg_core::convert::f64_from_index(node).unwrap_or(0.0)
            / cadmpeg_core::convert::f64_from_index(REFINED_PCURVE_NODES).unwrap_or(1.0);
        let t = if node == REFINED_PCURVE_NODES {
            high
        } else {
            low + (high - low) * fraction
        };
        let (Some(seed), Some(target)) = (
            super::super::evaluate::pcurve_uv(ctx, pcurve, t)?,
            super::super::evaluate::curve_point(ctx, chart, t)?,
        ) else {
            return Ok(None);
        };
        let seed = unwrap_uv(seed.get(), prev_uv);
        let Some(uv) = surface_foot(ctx, surface, target.get(), seed)? else {
            return Ok(None);
        };
        let uv = unwrap_uv(uv, prev_uv);
        prev_uv = Some(uv);
        nodes.push((t, uv));
    }
    let ends = settle_collapsed_ends(ctx, pcurve, surface, chart, &mut nodes, &unwrap_uv)?;
    let uv_tangent =
        |t: f64, uv: cadmpeg_ir::math::Point2| -> Result<Option<[f64; 2]>, CodecError> {
            let (Some(partials), Some(tangent)) = (
                super::super::evaluate::solved_surface_partials(ctx, surface, uv.u, uv.v)?,
                super::super::evaluate::curve_tangent(ctx, chart, t)?,
            ) else {
                return Ok(None);
            };
            let (du, dv) = (partials.du.get(), partials.dv.get());
            let target = tangent.get();
            let (uu, uv_cross, vv) = (du.dot(du), du.dot(dv), dv.dot(dv));
            let (along_u, along_v) = (du.dot(target), dv.dot(target));
            if let Some(collapsed) = collapsed_parameter(du, dv) {
                let at_end = (t == low && ends[0] == Some(collapsed))
                    || (t == high && ends[1] == Some(collapsed));
                let rate = match collapsed {
                    SurfaceParameter::U => [0.0, along_v / vv],
                    SurfaceParameter::V => [along_u / uu, 0.0],
                };
                return Ok((at_end && rate.iter().all(|rate| rate.is_finite())).then_some(rate));
            }
            let det = uu * vv - uv_cross * uv_cross;
            if !(det > 0.0 && det.is_finite()) {
                return Ok(None);
            }
            let du_dt = (vv * along_u - uv_cross * along_v) / det;
            let dv_dt = (uu * along_v - uv_cross * along_u) / det;
            Ok((du_dt.is_finite() && dv_dt.is_finite()).then_some([du_dt, dv_dt]))
        };
    let widths = parameter_widths(surface);
    let hermite_attempt = || -> Result<Option<PcurveGeometry>, CodecError> {
        let mut hermite = Vec::with_capacity(nodes.len());
        for &(t, uv) in &nodes {
            let Some(duv) = uv_tangent(t, uv)? else {
                return Ok(None);
            };
            hermite.push((t, uv, duv));
        }
        let piece_controls =
            |(t0, p0, d0): (f64, cadmpeg_ir::math::Point2, [f64; 2]),
             (t1, p1, d1): (f64, cadmpeg_ir::math::Point2, [f64; 2])| {
                let third = (t1 - t0) / 3.0;
                [
                    p0,
                    cadmpeg_ir::math::Point2::new(p0.u + d0[0] * third, p0.v + d0[1] * third),
                    cadmpeg_ir::math::Point2::new(p1.u - d1[0] * third, p1.v - d1[1] * third),
                    p1,
                ]
            };
        let mut out = Vec::with_capacity(hermite.len());
        let mut stack: Vec<(_, _, usize)> = hermite
            .windows(2)
            .rev()
            .map(|pair| (pair[0], pair[1], 0))
            .collect();
        out.push(hermite[0]);
        while let Some((left, right, depth)) = stack.pop() {
            let mid_t = left.0.midpoint(right.0);
            let dt = right.0 - left.0;
            let mid_seed = cadmpeg_ir::math::Point2::new(
                0.5 * (left.1.u + right.1.u) + (dt / 8.0) * (left.2[0] - right.2[0]),
                0.5 * (left.1.v + right.1.v) + (dt / 8.0) * (left.2[1] - right.2[1]),
            );
            let split_needed = if depth < MAX_PCURVE_SPLIT_DEPTH
                && out.len() + stack.len() < MAX_REFINED_PCURVE_PIECES
                && dt > 0.0
            {
                match (
                    super::super::evaluate::solved_surface_point(
                        ctx, surface, mid_seed.u, mid_seed.v,
                    )?,
                    super::super::evaluate::curve_point(ctx, chart, mid_t)?,
                ) {
                    (Some(on_s), Some(on_c)) => {
                        on_s.get().distance(on_c.get())
                            > super::super::chart_refine::REFINED_CHORD_TOLERANCE_MM
                    }
                    _ => false,
                }
            } else {
                false
            };
            if split_needed {
                if let Some(target) = super::super::evaluate::curve_point(ctx, chart, mid_t)? {
                    if let Some(uv) = surface_foot(ctx, surface, target.get(), mid_seed)? {
                        let uv = unwrap_uv(uv, Some(left.1));
                        if collapsed_parameter_at(ctx, surface, uv)?.is_some() {
                            return Ok(None);
                        }
                        if let Some(duv) = uv_tangent(mid_t, uv)? {
                            let mid = (mid_t, uv, duv);
                            stack.push((mid, right, depth + 1));
                            stack.push((left, mid, depth + 1));
                            continue;
                        }
                    }
                }
            }
            out.push(right);
        }
        let (Some(first), Some(last)) = (out.first(), out.last()) else {
            return Ok(None);
        };
        let mut knots = vec![first.0; 4];
        let mut poles = Vec::with_capacity(out.len() * 3);
        let Some(first_pt) = cadmpeg_ir::units::FinitePoint2::new(out[0].1) else {
            return Ok(None);
        };
        poles.push(first_pt);
        let last_t = last.0;
        for pair in out.windows(2) {
            let ctrl = piece_controls(pair[0], pair[1]);
            if !controls_stay_near_ends(&ctrl, widths) {
                return Ok(None);
            }
            for pt in &ctrl[1..] {
                let Some(fp) = cadmpeg_ir::units::FinitePoint2::new(*pt) else {
                    return Ok(None);
                };
                poles.push(fp);
            }
            if pair[1].0 < last_t {
                knots.extend([pair[1].0; 3]);
            }
        }
        knots.extend([last_t; 4]);
        let Ok(knots) = cadmpeg_ir::geometry::nurbs::KnotVector::new(knots) else {
            return Ok(None);
        };
        Ok(PcurveNurbs::new(
            3,
            knots,
            PcurveNurbsPoles::Polynomial { points: poles },
            false,
        )
        .ok()
        .map(|nurbs| PcurveGeometry::Nurbs { nurbs }))
    };
    if let Some(cubic) = hermite_attempt()? {
        return Ok(Some(cubic));
    }
    let mut knots = Vec::with_capacity(nodes.len() + 2);
    let mut poles = Vec::with_capacity(nodes.len());
    knots.push(low);
    for &(t, uv) in &nodes {
        let Some(uv) = cadmpeg_ir::units::FinitePoint2::new(uv) else {
            return Ok(None);
        };
        knots.push(t);
        poles.push(uv);
    }
    knots.push(high);
    Ok(PcurveNurbs::new(
        1,
        knots,
        PcurveNurbsPoles::Polynomial { points: poles },
        false,
    )
    .ok()
    .map(|nurbs| PcurveGeometry::Nurbs { nurbs }))
}

/// Largest ratio of one surface partial to the other at a point where the
/// surface collapses the first one's parameter.
const COLLAPSED_PARTIAL_RATIO: f64 = 1.0e-9;

/// One of the two parameters of a surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SurfaceParameter {
    U,
    V,
}

impl SurfaceParameter {
    /// `uv` with this parameter taken from `source`.
    fn taken_from(
        self,
        uv: cadmpeg_ir::math::Point2,
        source: cadmpeg_ir::math::Point2,
    ) -> cadmpeg_ir::math::Point2 {
        match self {
            Self::U => cadmpeg_ir::math::Point2::new(source.u, uv.v),
            Self::V => cadmpeg_ir::math::Point2::new(uv.u, source.v),
        }
    }
}

/// The parameter that has no value of its own at a point with the partials
/// `du` and `dv`: longitude at a sphere pole or a cone apex, and the
/// parameter along a collapsed edge of a B-spline surface.
fn collapsed_parameter(
    du: cadmpeg_ir::math::Vector3,
    dv: cadmpeg_ir::math::Vector3,
) -> Option<SurfaceParameter> {
    let (along_u, along_v) = (du.norm(), dv.norm());
    if along_v > 0.0 && along_u <= COLLAPSED_PARTIAL_RATIO * along_v {
        Some(SurfaceParameter::U)
    } else if along_u > 0.0 && along_v <= COLLAPSED_PARTIAL_RATIO * along_u {
        Some(SurfaceParameter::V)
    } else {
        None
    }
}

/// [`collapsed_parameter`] of `surface` at `uv`.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
fn collapsed_parameter_at(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    uv: cadmpeg_ir::math::Point2,
) -> Result<Option<SurfaceParameter>, CodecError> {
    Ok(
        super::super::evaluate::solved_surface_partials(ctx, surface, uv.u, uv.v)?
            .and_then(|partials| collapsed_parameter(partials.du.get(), partials.dv.get())),
    )
}

/// Gives the first and the last of `nodes` the limit of the collapsed
/// parameter along `chart` where the surface collapses one there, and returns
/// the collapsed parameter of each end.
///
/// The stored `pcurve` runs from an arbitrary value of that parameter, so the
/// interior nodes are searched again in the direction of the collapsed end,
/// each from the nearer of the stored parameters and the stored parameters
/// with the collapsed one of the node before.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
fn settle_collapsed_ends(
    ctx: &DecodeContext<'_>,
    pcurve: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
    surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    chart: &cadmpeg_ir::geometry::CurveGeometry,
    nodes: &mut [(f64, cadmpeg_ir::math::Point2)],
    unwrap_uv: &impl Fn(
        cadmpeg_ir::math::Point2,
        Option<cadmpeg_ir::math::Point2>,
    ) -> cadmpeg_ir::math::Point2,
) -> Result<[Option<SurfaceParameter>; 2], CodecError> {
    let Some(last) = nodes.len().checked_sub(1).filter(|&last| last >= 2) else {
        return Ok([None; 2]);
    };
    let ends = [
        collapsed_parameter_at(ctx, surface, nodes[0].1)?,
        collapsed_parameter_at(ctx, surface, nodes[last].1)?,
    ];
    let anchor = match ends {
        [None, None] => return Ok(ends),
        [Some(_), None] => last,
        [None, Some(_)] => 0,
        [Some(_), Some(_)] => last / 2,
    };
    let toward_last = (anchor + 1..last).map(|node| (node, node - 1, ends[1]));
    let toward_first = (1..anchor).rev().map(|node| (node, node + 1, ends[0]));
    for (node, before, collapsed) in toward_last.chain(toward_first) {
        let Some(collapsed) = collapsed else {
            continue;
        };
        let (t, before) = (nodes[node].0, nodes[before].1);
        let (Some(stored), Some(target)) = (
            super::super::evaluate::pcurve_uv(ctx, pcurve, t)?,
            super::super::evaluate::curve_point(ctx, chart, t)?,
        ) else {
            continue;
        };
        let stored = unwrap_uv(stored.get(), Some(before));
        let carried = collapsed.taken_from(stored, before);
        let gap = |uv: cadmpeg_ir::math::Point2| -> Result<f64, CodecError> {
            Ok(
                super::super::evaluate::solved_surface_point(ctx, surface, uv.u, uv.v)?
                    .map_or(f64::INFINITY, |point| point.get().distance(target.get())),
            )
        };
        let seed = if gap(carried)? < gap(stored)? {
            carried
        } else {
            stored
        };
        if let Some(uv) = surface_foot(ctx, surface, target.get(), seed)? {
            nodes[node].1 = unwrap_uv(uv, Some(before));
        }
    }
    for (collapsed, end, neighbor) in [(ends[0], 0, 1), (ends[1], last, last - 1)] {
        let Some(collapsed) = collapsed else {
            continue;
        };
        let (t, uv) = nodes[end];
        let mut uv = collapsed.taken_from(uv, nodes[neighbor].1);
        if collapsed == SurfaceParameter::U && is_sphere(surface) {
            uv.u += meridian_turn(ctx, surface, chart, t, uv)?;
        }
        nodes[end].1 = uv;
    }
    Ok(ends)
}

fn is_sphere(mut surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry) -> bool {
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
    while let SolvedSurfaceGeometry::Transformed(placed) = surface {
        surface = placed.basis();
    }
    matches!(surface, SolvedSurfaceGeometry::Sphere(_))
}

/// The signed angle, at most a quarter turn, from the meridian of a sphere at
/// the pole `uv` to the tangent of `chart` at `t`.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
fn meridian_turn(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    chart: &cadmpeg_ir::geometry::CurveGeometry,
    t: f64,
    uv: cadmpeg_ir::math::Point2,
) -> Result<f64, CodecError> {
    use std::f64::consts::{FRAC_PI_2, PI};
    let (Some(meridian), Some(quarter), Some(tangent)) = (
        super::super::evaluate::solved_surface_partials(ctx, surface, uv.u, uv.v)?,
        super::super::evaluate::solved_surface_partials(ctx, surface, uv.u + FRAC_PI_2, uv.v)?,
        super::super::evaluate::curve_tangent(ctx, chart, t)?,
    ) else {
        return Ok(0.0);
    };
    let tangent = tangent.get();
    let turn = quarter
        .dv
        .get()
        .dot(tangent)
        .atan2(meridian.dv.get().dot(tangent));
    Ok(if turn > FRAC_PI_2 {
        turn - PI
    } else if turn < -FRAC_PI_2 {
        turn + PI
    } else {
        turn
    })
}

/// The period of each parameter of `surface`, or the width of its domain on a
/// B-spline surface that is not periodic in it. `None` for an unbounded one.
fn parameter_widths(surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry) -> [Option<f64>; 2] {
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
    let periods = crate::xt::carrier::offset::solved_surface_periods(surface);
    let mut basis = surface;
    while let SolvedSurfaceGeometry::Transformed(placed) = basis {
        basis = placed.basis();
    }
    let SolvedSurfaceGeometry::Nurbs(nurbs) = basis else {
        return periods;
    };
    let width = |knots: &[f64], degree: u32, count: usize| {
        let width = knots.get(count)? - knots.get(usize::try_from(degree).ok()?)?;
        (width.is_finite() && width > 0.0).then_some(width)
    };
    [
        periods[0].or_else(|| width(nurbs.u_knots(), nurbs.u_degree(), nurbs.u_count())),
        periods[1].or_else(|| width(nurbs.v_knots(), nurbs.v_degree(), nurbs.v_count())),
    ]
}

/// Whether the inner control points of a cubic piece leave the parameters of
/// its end nodes by at most one of `widths`.
fn controls_stay_near_ends(
    controls: &[cadmpeg_ir::math::Point2; 4],
    widths: [Option<f64>; 2],
) -> bool {
    let [start, first, second, end] = *controls;
    let near = |start: f64, inner: [f64; 2], end: f64, width: Option<f64>| {
        width.is_none_or(|width| {
            let (low, high) = (start.min(end) - width, start.max(end) + width);
            inner.iter().all(|value| (low..=high).contains(value))
        })
    };
    near(start.u, [first.u, second.u], end.u, widths[0])
        && near(start.v, [first.v, second.v], end.v, widths[1])
}

fn surface_foot(
    ctx: &DecodeContext<'_>,
    surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    target: cadmpeg_ir::math::Point3,
    seed: cadmpeg_ir::math::Point2,
) -> Result<Option<cadmpeg_ir::math::Point2>, CodecError> {
    let mut uv = seed;
    for _ in 0..REFINED_PCURVE_FOOT_STEPS {
        let Some(partials) =
            super::super::evaluate::solved_surface_partials(ctx, surface, uv.u, uv.v)?
        else {
            return Ok(None);
        };
        let (point, du, dv) = (partials.point.get(), partials.du.get(), partials.dv.get());
        let offset = target.vector_from(point);
        if offset.dot(offset) <= REFINED_PCURVE_FOOT_RESIDUAL_SQ_MM2 {
            break;
        }
        let (uu, uv_cross, vv) = (du.dot(du), du.dot(dv), dv.dot(dv));
        let (along_u, along_v) = (du.dot(offset), dv.dot(offset));
        let determinant = uu * vv - uv_cross * uv_cross;
        if !(determinant > 0.0 && determinant.is_finite()) {
            return Ok(None);
        }
        let step_u = (vv * along_u - uv_cross * along_v) / determinant;
        let step_v = (uu * along_v - uv_cross * along_u) / determinant;
        let next = cadmpeg_ir::math::Point2::new(uv.u + step_u, uv.v + step_v);
        if !next.is_finite() {
            return Ok(None);
        }
        let settled = step_u.abs() <= f64::EPSILON * (1.0 + uv.u.abs())
            && step_v.abs() <= f64::EPSILON * (1.0 + uv.v.abs());
        uv = next;
        if settled {
            break;
        }
    }
    Ok(Some(uv))
}

/// The parameter of `curve` in `domain` nearest `point`, by Newton steps from
/// `seed`, and the distance from `point` to the curve there.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
fn nearest_chart_parameter(
    ctx: &DecodeContext<'_>,
    curve: &cadmpeg_ir::geometry::CurveGeometry,
    [lower, upper]: [f64; 2],
    seed: f64,
    point: cadmpeg_ir::math::Point3,
) -> Result<Option<(f64, f64)>, CodecError> {
    let at = |parameter: f64| -> Result<Option<cadmpeg_ir::math::Point3>, CodecError> {
        Ok(super::super::evaluate::curve_point(ctx, curve, parameter)?
            .map(cadmpeg_ir::units::FinitePoint3::get))
    };
    let step = (upper - lower) * REFINED_END_DIFFERENCE;
    if !(step > 0.0 && step.is_finite()) {
        return Ok(None);
    }
    let mut parameter = seed.clamp(lower, upper);
    let Some(mut best) = at(parameter)?.map(|found| (parameter, found.distance(point))) else {
        return Ok(None);
    };
    if best.1 <= REFINED_CHART_NEAR_MM {
        return Ok(Some(best));
    }
    for _ in 0..REFINED_END_STEPS {
        let (behind, ahead) = ((parameter - step).max(lower), (parameter + step).min(upper));
        let (Some(here), Some(before), Some(after)) = (at(parameter)?, at(behind)?, at(ahead)?)
        else {
            break;
        };
        let derivative = after.vector_from(before);
        let width = ahead - behind;
        let derivative = cadmpeg_ir::math::Vector3::new(
            derivative.x / width,
            derivative.y / width,
            derivative.z / width,
        );
        let speed = derivative.dot(derivative);
        if !(speed > 0.0 && speed.is_finite()) {
            break;
        }
        let delta = derivative.dot(point.vector_from(here)) / speed;
        let next = (parameter + delta).clamp(lower, upper);
        let Some(found) = at(next)? else {
            break;
        };
        let distance = found.distance(point);
        if distance < best.1 {
            best = (next, distance);
        }
        if next == parameter || (next - parameter).abs() <= step {
            break;
        }
        parameter = next;
        if best.1 <= REFINED_CHART_NEAR_MM {
            break;
        }
    }
    Ok(Some(best))
}

/// Least distance, besides its fit tolerance, a blend cache may pass from its
/// face's vertices and edge samples and still bound the face: the departure a
/// rolling-ball fit keeps at its deepest split.
const BLEND_VERTEX_MISS_FLOOR_MM: f64 = 1.0e-3;

/// Why a constant-radius rolling-ball blend face has no solved cache.
#[derive(Debug, Clone, PartialEq)]
pub enum BlendUnsolved {
    /// The support of this side is not a solved surface or a linear sweep
    /// that a face carries.
    SupportUnresolved(usize),
    /// The blend states no spine curve.
    NoSpine,
    /// The section solve found no cache.
    NoCache,
    /// Neither the section solve, for the reason `sections`, nor the
    /// rolling-ball fit, for the reason `rolling`, gives a cache.
    RollingFit {
        /// Why the section solve gives no cache.
        sections: Box<BlendUnsolved>,
        /// Why the rolling-ball fit gives no cache.
        rolling: String,
    },
    /// The face's vertices do not project onto the spine.
    VerticesOffSpine,
    /// The cache misses a face vertex by `miss` millimetres, more than the
    /// `allowed` quarter of the radius: another branch of the blend.
    Missed {
        /// The largest vertex miss, millimetres.
        miss: f64,
        /// A quarter of the radius, millimetres.
        allowed: f64,
    },
}

/// What the cache completion states about one blend face.
#[derive(Debug, Clone, PartialEq)]
pub enum BlendCacheIssue {
    /// The face keeps a cache that misses its boundary by `miss`
    /// millimetres, more than `allowed`: its edges' tolerance plus the fit
    /// tolerance, at most a quarter of the radius.
    Approximate {
        /// The blend face.
        face: cadmpeg_ir::ids::FaceId,
        /// The blend radius, millimetres.
        radius: f64,
        /// The largest miss, millimetres.
        miss: f64,
        /// Whether the largest miss is at a face vertex rather than at a
        /// point sampled on the face's edges.
        at_vertex: bool,
        /// The miss the face allows, millimetres.
        allowed: f64,
    },
    /// The face keeps its construction with no cache.
    Unsolved {
        /// The blend face.
        face: cadmpeg_ir::ids::FaceId,
        /// The blend radius, millimetres.
        radius: f64,
        /// Why no cache is solved.
        why: BlendUnsolved,
    },
}

impl std::fmt::Display for BlendUnsolved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SupportUnresolved(side) => write!(
                f,
                "support {side} is not a solved surface or a linear sweep that a face carries"
            ),
            Self::NoSpine => f.write_str("the blend states no spine curve"),
            Self::NoCache => f.write_str("no section solve converges"),
            Self::RollingFit { sections, rolling } => {
                write!(f, "{sections}; rolling-ball fit: {rolling}")
            }
            Self::VerticesOffSpine => {
                f.write_str("the face's vertices do not invert onto the spine")
            }
            Self::Missed { miss, allowed } => write!(
                f,
                "its cache misses a face vertex by {miss} mm, more than the {allowed} mm a \
                 quarter of the radius allows"
            ),
        }
    }
}

impl std::fmt::Display for BlendCacheIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Approximate {
                face,
                radius,
                miss,
                at_vertex,
                allowed,
            } => write!(
                f,
                "{face}: the cache of the rolling-ball blend of radius {radius} mm misses {} by \
                 {miss} mm, more than the {allowed} mm boundary check tolerance; the face keeps \
                 the cache and its procedural construction.",
                if *at_vertex {
                    "a face vertex"
                } else {
                    "a point sampled on the face's edges"
                }
            ),
            Self::Unsolved { face, radius, why } => write!(
                f,
                "{face}: the rolling-ball blend of radius {radius} mm has no solved cache and \
                 keeps its construction alone; section solve: {why}"
            ),
        }
    }
}

/// The caches one completion sets and what it states about the faces.
#[derive(Debug, Default)]
pub struct BlendCaches {
    /// What the completion states about each blend face it read.
    pub issues: Vec<BlendCacheIssue>,
    /// The pcurves on a newly cached blend that do not move to the cache
    /// parameters.
    pub dropped: DroppedBlendPcurves,
}

/// The stored degree-one chart of each blend spine, by curve, before the
/// chart refinement replaces it.
pub type StoredSpineCharts =
    std::collections::HashMap<cadmpeg_ir::ids::CurveId, cadmpeg_ir::geometry::CurveGeometry>;

/// The stored degree-one chart of each blend spine of `brep` that a chart
/// refinement can replace.
pub fn stored_spine_charts(brep: &ProjectedBrep) -> StoredSpineCharts {
    use cadmpeg_ir::geometry::{
        procedural_surfaces::ProceduralSurfaceDefinition, CurveGeometry, SolvedCurveGeometry,
    };
    let spines: std::collections::HashSet<_> = brep
        .procedural_surfaces
        .iter()
        .filter_map(|procedural| match procedural.definition() {
            ProceduralSurfaceDefinition::Blend(blend) => blend.spine().as_ref(),
            _ => None,
        })
        .collect();
    brep.curves
        .iter()
        .filter(|curve| spines.contains(&curve.id))
        .filter_map(|curve| match &curve.geometry {
            CurveGeometry::Procedural {
                cache: Some(cache @ SolvedCurveGeometry::Nurbs(nurbs)),
                ..
            } if nurbs.degree() == 1 => {
                Some((curve.id.clone(), CurveGeometry::Solved(cache.clone())))
            }
            _ => None,
        })
        .collect()
}

/// Solve the cache of every constant-radius rolling-ball blend surface that
/// states a spine but no cache, over the boundary of the faces it carries:
/// by sections between two solved supports, else by a rolling-ball fit whose
/// supports are solved surfaces or other such blends. A cache is kept when
/// its largest vertex miss is at most a quarter of the radius, and its fit
/// tolerance covers that miss; each kept cache records a blend approximation
/// in `brep`. The pcurves on a blend that an intersection charts in its own
/// parameters move to the parameters of its cache
/// ([`transfer_charted_blend_pcurves`]). `solves` shares the solves with the
/// other decodes of the site.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
pub fn complete_blend_surface_caches(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    brep: &mut ProjectedBrep,
    stored_spines: &StoredSpineCharts,
) -> Result<BlendCaches, CodecError> {
    use cadmpeg_ir::geometry::SurfaceGeometry;
    let charted: std::collections::HashSet<_> = brep
        .procedural_curves
        .iter()
        .filter_map(|procedural| match procedural.definition() {
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Intersection {
                context,
                ..
            } => Some(context),
            _ => None,
        })
        .flat_map(|context| context.sides().iter())
        .filter(|side| side.pcurve.is_some())
        .filter_map(|side| side.surface.clone())
        .collect();
    let mut issues = Vec::new();
    let mut solved = Vec::new();
    let mut recharted = std::collections::HashSet::new();
    // A blend that rolls on another blend solves after it, so that its
    // section solve reads the support's cache.
    let levels = blend_support_levels(brep);
    if levels.is_empty() {
        return Ok(BlendCaches::default());
    }
    let positions: HashMap<_, _> = brep
        .procedural_surfaces
        .iter()
        .enumerate()
        .rev()
        .map(|(slot, surface)| (surface.id.clone(), slot))
        .collect();
    let static_ctx = BlendStaticContext::new(BlendStaticSources {
        curves: &brep.curves,
        points: &brep.points,
        vertices: &brep.vertices,
        edges: &brep.edges,
        coedges: &brep.coedges,
        loops: &brep.loops,
        surfaces: &brep.surfaces,
        procedural_positions: &positions,
    });
    for level in levels {
        let caches = solve_blend_faces(
            ctx,
            solves,
            BlendTargetBrep {
                faces: &brep.faces,
                surfaces: &brep.surfaces,
                procedural_surfaces: &brep.procedural_surfaces,
            },
            stored_spines,
            &static_ctx,
            &level,
            &mut issues,
        )?;
        for (members, surface, construction, cache, fit_tolerance) in caches {
            let id = &brep.surfaces[surface].id;
            if charted.contains(id) {
                recharted.insert(id.clone());
            }
            if let Some(procedural) = positions
                .get(&construction)
                .and_then(|&slot| brep.procedural_surfaces.get_mut(slot))
            {
                procedural
                    .set_cache_fit_tolerance(Some(fit_tolerance))
                    .map_err(CodecError::malformed)?;
            }
            if let SurfaceGeometry::Procedural { cache: slot, .. } =
                &mut brep.surfaces[surface].geometry
            {
                *slot = Some(cache);
            }
            solved.extend(
                members
                    .into_iter()
                    .map(|position| (position, fit_tolerance)),
            );
        }
    }
    issues.sort_by_key(|(position, _)| *position);
    solved.sort_by_key(|(position, _)| *position);
    brep.approximations.extend(
        solved
            .into_iter()
            .map(|(_, fit_tolerance)| super::ApproximationEvent::Blend(fit_tolerance)),
    );
    let dropped = transfer_charted_blend_pcurves_with_solves(ctx, solves, brep, &recharted)?;
    Ok(BlendCaches {
        issues: issues.into_iter().map(|(_, issue)| issue).collect(),
        dropped,
    })
}

/// A cache that [`solve_blend_faces`] solves: the positions of the faces on
/// its surface, the position of that surface, its construction, the cache and
/// its fit tolerance.
type SolvedBlendCache = (
    Vec<usize>,
    usize,
    cadmpeg_ir::ids::ProceduralSurfaceId,
    cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    f64,
);

/// The positions of the faces on an uncached constant-radius blend, in
/// solve levels: a blend whose support is another such blend is one level
/// after that support. A support cycle, or nesting deeper than
/// [`MAX_BLEND_NESTING`], stays in the last level.
pub(super) fn blend_support_levels(brep: &ProjectedBrep) -> Vec<Vec<usize>> {
    use cadmpeg_ir::geometry::{
        blends::BlendRadiusLaw, procedural_surfaces::ProceduralSurfaceDefinition, SurfaceGeometry,
    };
    let blends: HashMap<_, _> = brep
        .procedural_surfaces
        .iter()
        .filter_map(|procedural| match procedural.definition() {
            ProceduralSurfaceDefinition::Blend(blend) => match blend.radius() {
                BlendRadiusLaw::Constant { signed_radius }
                    if signed_radius.magnitude().get() != 0.0 =>
                {
                    Some((&procedural.id, blend))
                }
                _ => None,
            },
            _ => None,
        })
        .collect();
    let uncached: HashMap<_, _> = brep
        .surfaces
        .iter()
        .filter_map(|surface| match &surface.geometry {
            SurfaceGeometry::Procedural {
                construction,
                cache: None,
            } if blends.contains_key(construction) => Some((&surface.id, construction)),
            _ => None,
        })
        .collect();
    let last = MAX_BLEND_NESTING + 1;
    let mut levels: HashMap<&cadmpeg_ir::ids::ProceduralSurfaceId, usize> = HashMap::default();
    let mut level_of = |construction| {
        let mut pending = vec![(construction, false)];
        let mut visiting = std::collections::HashSet::new();
        while let Some((current, expanded)) = pending.pop() {
            if levels.contains_key(current) {
                continue;
            }
            let supports: Vec<_> = blends
                .get(current)
                .map(|blend| {
                    blend
                        .supports()
                        .iter()
                        .flatten()
                        .filter_map(|support| uncached.get(&support.surface).copied())
                        .collect()
                })
                .unwrap_or_default();
            if expanded {
                let level = supports
                    .iter()
                    .map(|support| levels.get(support).map_or(last, |level| level + 1))
                    .max()
                    .unwrap_or(0)
                    .min(last);
                levels.insert(current, level);
                continue;
            }
            visiting.insert(current);
            pending.push((current, true));
            for support in supports {
                if !visiting.contains(support) && !levels.contains_key(support) {
                    pending.push((support, false));
                }
            }
        }
        levels.get(construction).copied().unwrap_or(last)
    };
    let mut grouped: [Vec<usize>; MAX_BLEND_NESTING + 2] = std::array::from_fn(|_| Vec::new());
    for (position, face) in brep.faces.iter().enumerate() {
        if let Some(construction) = uncached.get(&face.surface) {
            if let Some(level) = grouped.get_mut(level_of(construction)) {
                level.push(position);
            }
        }
    }
    grouped
        .into_iter()
        .filter(|level| !level.is_empty())
        .collect()
}

/// Immutable lookup maps hoisted across all blend nesting levels, plus lazy
/// maps (`sweep_patches`, `surface_edges`) computed only when a face misses
/// the replay memo.
struct BlendStaticContext<'a> {
    curves: HashMap<&'a cadmpeg_ir::ids::CurveId, &'a cadmpeg_ir::geometry::CurveGeometry>,
    vertex_points: HashMap<&'a cadmpeg_ir::ids::VertexId, cadmpeg_ir::math::Point3>,
    edges: HashMap<&'a cadmpeg_ir::ids::EdgeId, &'a cadmpeg_ir::topology::Edge>,
    coedges: HashMap<&'a cadmpeg_ir::ids::CoedgeId, &'a cadmpeg_ir::topology::Coedge>,
    loops: HashMap<&'a cadmpeg_ir::ids::LoopId, &'a cadmpeg_ir::topology::Loop>,
    surface_positions: HashMap<cadmpeg_ir::ids::SurfaceId, usize>,
    procedural_positions: &'a HashMap<cadmpeg_ir::ids::ProceduralSurfaceId, usize>,
    sweep_patches: std::sync::OnceLock<
        HashMap<cadmpeg_ir::ids::SurfaceId, cadmpeg_ir::geometry::SolvedSurfaceGeometry>,
    >,
    surface_edges: std::sync::OnceLock<
        HashMap<&'a cadmpeg_ir::ids::SurfaceId, HashSet<&'a cadmpeg_ir::ids::EdgeId>>,
    >,
}

#[derive(Clone, Copy)]
struct BlendStaticSources<'a, 's> {
    curves: &'a [cadmpeg_ir::geometry::Curve],
    points: &'a [cadmpeg_ir::topology::Point],
    vertices: &'a [cadmpeg_ir::topology::Vertex],
    edges: &'a [cadmpeg_ir::topology::Edge],
    coedges: &'a [cadmpeg_ir::topology::Coedge],
    loops: &'a [cadmpeg_ir::topology::Loop],
    surfaces: &'s [cadmpeg_ir::geometry::Surface],
    procedural_positions: &'a HashMap<cadmpeg_ir::ids::ProceduralSurfaceId, usize>,
}

#[derive(Clone, Copy)]
struct BlendTargetBrep<'a, 'b> {
    faces: &'a [cadmpeg_ir::topology::Face],
    surfaces: &'b [cadmpeg_ir::geometry::Surface],
    procedural_surfaces: &'b [cadmpeg_ir::geometry::ProceduralSurface],
}

impl<'a> BlendStaticContext<'a> {
    fn new(sources: BlendStaticSources<'a, '_>) -> Self {
        let BlendStaticSources {
            curves: brep_curves,
            points: brep_points,
            vertices: brep_vertices,
            edges: brep_edges,
            coedges: brep_coedges,
            loops: brep_loops,
            surfaces: brep_surfaces,
            procedural_positions,
        } = sources;
        let curves: HashMap<_, _> = brep_curves
            .iter()
            .map(|curve| (&curve.id, &curve.geometry))
            .collect();
        let points: HashMap<_, _> = brep_points
            .iter()
            .map(|point| (&point.id, point.position().get()))
            .collect();
        let vertex_points: HashMap<_, _> = brep_vertices
            .iter()
            .filter_map(|vertex| Some((&vertex.id, *points.get(&vertex.point)?)))
            .collect();
        let edges: HashMap<_, _> = brep_edges.iter().map(|edge| (&edge.id, edge)).collect();
        let coedges: HashMap<_, _> = brep_coedges
            .iter()
            .map(|coedge| (&coedge.id, coedge))
            .collect();
        let loops: HashMap<_, _> = brep_loops.iter().map(|lp| (&lp.id, lp)).collect();
        let surface_positions: HashMap<_, _> = brep_surfaces
            .iter()
            .enumerate()
            .rev()
            .map(|(position, surface)| (surface.id.clone(), position))
            .collect();
        Self {
            curves,
            vertex_points,
            edges,
            coedges,
            loops,
            surface_positions,
            procedural_positions,
            sweep_patches: std::sync::OnceLock::new(),
            surface_edges: std::sync::OnceLock::new(),
        }
    }

    fn face_edges(
        &self,
        face: &cadmpeg_ir::topology::Face,
    ) -> HashSet<&'a cadmpeg_ir::ids::EdgeId> {
        face.loops
            .stated()
            .filter_map(|loop_id| match &self.loops.get(loop_id)?.boundary {
                cadmpeg_ir::topology::LoopBoundary::Ring(ring) => Some(ring.coedges()),
                cadmpeg_ir::topology::LoopBoundary::Vertex { .. } => None,
            })
            .flatten()
            .filter_map(|coedge| Some(&self.coedges.get(coedge)?.edge))
            .collect()
    }

    fn surface_edges(
        &self,
        faces: &'a [cadmpeg_ir::topology::Face],
    ) -> &HashMap<&'a cadmpeg_ir::ids::SurfaceId, HashSet<&'a cadmpeg_ir::ids::EdgeId>> {
        self.surface_edges.get_or_init(|| {
            let mut map: HashMap<_, HashSet<_>> = HashMap::default();
            for face in faces {
                map.entry(&face.surface)
                    .or_default()
                    .extend(self.face_edges(face));
            }
            map
        })
    }

    fn sweep_patches(
        &self,
        faces: &[cadmpeg_ir::topology::Face],
        surfaces: &[cadmpeg_ir::geometry::Surface],
        procedural_surfaces: &[cadmpeg_ir::geometry::ProceduralSurface],
    ) -> &HashMap<cadmpeg_ir::ids::SurfaceId, cadmpeg_ir::geometry::SolvedSurfaceGeometry> {
        self.sweep_patches.get_or_init(|| {
            use cadmpeg_ir::geometry::{
                procedural_surfaces::ProceduralSurfaceDefinition, SurfaceGeometry,
            };
            surfaces
                .iter()
                .filter_map(|surface| {
                    let SurfaceGeometry::Procedural {
                        construction,
                        cache: None,
                    } = &surface.geometry
                    else {
                        return None;
                    };
                    let &slot = self.procedural_positions.get(construction)?;
                    let ProceduralSurfaceDefinition::LinearSweep(sweep) =
                        procedural_surfaces.get(slot)?.definition()
                    else {
                        return None;
                    };
                    let face_vertices: Vec<_> = faces
                        .iter()
                        .filter(|face| face.surface == surface.id)
                        .flat_map(|face| face.loops.stated())
                        .filter_map(|loop_id| match &self.loops.get(loop_id)?.boundary {
                            cadmpeg_ir::topology::LoopBoundary::Ring(ring) => Some(ring.coedges()),
                            cadmpeg_ir::topology::LoopBoundary::Vertex { .. } => None,
                        })
                        .flatten()
                        .filter_map(|coedge| self.edges.get(&self.coedges.get(coedge)?.edge))
                        .flat_map(|edge| edge.vertices())
                        .filter_map(|vertex| self.vertex_points.get(vertex).copied())
                        .collect();
                    let directrix = self.curves.get(sweep.directrix())?.solved()?;
                    let patch = linear_sweep_patch(
                        directrix,
                        sweep.direction().get(),
                        &face_vertices,
                        0.0,
                    )?;
                    Some((surface.id.clone(), patch))
                })
                .collect()
        })
    }
}

/// Solve the cache of each blend surface that the faces at `positions` in
/// `faces` lie on, over the boundary of all those faces, and push what the
/// solve states about each face, with its position, to `issues`.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
fn solve_blend_faces<'a, 'b>(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    target: BlendTargetBrep<'a, 'b>,
    stored_spines: &StoredSpineCharts,
    static_ctx: &'b BlendStaticContext<'a>,
    positions: &[usize],
    issues: &mut Vec<(usize, BlendCacheIssue)>,
) -> Result<Vec<SolvedBlendCache>, CodecError>
where
    'a: 'b,
{
    use cadmpeg_ir::geometry::{
        blends::BlendRadiusLaw, procedural_surfaces::ProceduralSurfaceDefinition, CurveGeometry,
        SolvedSurfaceGeometry, SurfaceGeometry,
    };
    let BlendTargetBrep {
        faces,
        surfaces,
        procedural_surfaces,
    } = target;
    let curves = &static_ctx.curves;
    let vertex_points = &static_ctx.vertex_points;
    let edges = &static_ctx.edges;
    let coedges = &static_ctx.coedges;
    let loops = &static_ctx.loops;
    let surface_positions = &static_ctx.surface_positions;
    let procedural_positions = static_ctx.procedural_positions;
    let index = RollingIndex::from_parts(surfaces, procedural_surfaces, curves)
        .with_stored_spines(stored_spines);
    let local_spines = super::super::blend_fit::SolvedSpines::default();
    let solved_spines = solves.map_or(&local_spines, ReplaySolves::spines);
    let target_face = |position: usize| {
        let face = &faces[position];
        let &surface = surface_positions.get(&face.surface)?;
        let SurfaceGeometry::Procedural {
            construction,
            cache: None,
        } = &surfaces[surface].geometry
        else {
            return None;
        };
        let ProceduralSurfaceDefinition::Blend(blend) = procedural_positions
            .get(construction)
            .and_then(|&slot| procedural_surfaces.get(slot))
            .map(cadmpeg_ir::geometry::ProceduralSurface::definition)?
        else {
            return None;
        };
        let BlendRadiusLaw::Constant { signed_radius } = blend.radius() else {
            return None;
        };
        Some((surface, construction, face, blend, signed_radius))
    };
    let build_face_key = |key: &mut CompactInputKey,
                          construction: &cadmpeg_ir::ids::ProceduralSurfaceId,
                          face: &cadmpeg_ir::topology::Face|
     -> Option<()> {
        index.face_blend_inputs(
            key,
            construction,
            static_ctx,
            (faces, surfaces, procedural_surfaces),
            face,
        )?;
        for loop_id in face.loops.stated() {
            let cadmpeg_ir::topology::LoopBoundary::Ring(ring) = &loops.get(loop_id)?.boundary
            else {
                return None;
            };
            key.add([cadmpeg_core::decode::u64_from_index(ring.coedges().len())].into_iter())?;
            for coedge in ring.coedges() {
                let edge = edges.get(&coedges.get(coedge)?.edge)?;
                key.numbers(&[edge
                    .tolerance
                    .map_or(0.0, cadmpeg_ir::scalar::PositiveLength::get)])?;
                for endpoint in [edge.start(), edge.end()] {
                    match endpoint.and_then(|vertex| vertex_points.get(vertex)) {
                        Some(point) => {
                            key.add([1].into_iter())?;
                            key.points(&[*point])?;
                        }
                        None => key.add([0].into_iter())?,
                    }
                }
                // Only a stored line can infer its span from the two
                // vertices. A procedural line requires a stated range.
                let Some(carrier) = edge.curve() else {
                    key.add([0].into_iter())?;
                    continue;
                };
                let geometry = *curves.get(carrier)?;
                match geometry {
                    CurveGeometry::Solved(_) => key.add([1].into_iter())?,
                    CurveGeometry::Procedural { cache: Some(_), .. } => {
                        key.add([2].into_iter())?;
                    }
                    CurveGeometry::Procedural { cache: None, .. } => {
                        key.add([0].into_iter())?;
                        continue;
                    }
                }
                key.solved_curve(geometry.solved()?)?;
                if let Some(range) = edge.param_range() {
                    key.add([1].into_iter())?;
                    key.numbers(&range.get())?;
                } else {
                    key.add([0].into_iter())?;
                }
            }
        }
        Some(())
    };
    let group_key = |group: &[usize]| -> Option<CompactInputKey> {
        let mut key = CompactInputKey::default();
        key.add([cadmpeg_core::decode::u64_from_index(group.len())].into_iter())?;
        for &position in group {
            let (_, construction, face, ..) = target_face(position)?;
            build_face_key(&mut key, construction, face)?;
        }
        Some(key)
    };
    // Faces can share one blend surface. Its one cache has to cover all of
    // them, so the solve is per surface.
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut group_of_surface = HashMap::default();
    for &position in positions {
        let Some((surface, ..)) = target_face(position) else {
            continue;
        };
        let group = *group_of_surface.entry(surface).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[group].push(position);
    }
    let solve = |ctx: &DecodeContext<'_>,
                 group: &[usize],
                 pre_key: Option<Option<CompactInputKey>>| {
        let Some((surface, construction, _, blend, signed_radius)) =
            group.first().and_then(|&position| target_face(position))
        else {
            return Ok::<_, CodecError>((None, Vec::new()));
        };
        let rolling = RollingSides {
            ctx,
            index: &index,
            solved_spines,
        };
        let run = || {
            let sweep_patches = static_ctx.sweep_patches(faces, surfaces, procedural_surfaces);
            let surface_edges = static_ctx.surface_edges(faces);
            let radius = signed_radius.abs().magnitude().get();
            let unsolved = |why: BlendUnsolved| {
                group
                    .iter()
                    .enumerate()
                    .map(|(member, &position)| {
                        let issue = BlendCacheIssue::Unsolved {
                            face: faces[position].id.clone(),
                            radius,
                            why: why.clone(),
                        };
                        (member, issue)
                    })
                    .collect::<Vec<_>>()
            };
            let Some(spine) = index.spines.get(construction) else {
                return Ok((None, unsolved(BlendUnsolved::NoSpine)));
            };
            let spine: &CurveGeometry = spine;
            let mut vertices = Vec::new();
            let mut boundary = Vec::new();
            let mut edges_of_faces = HashSet::default();
            // For each face, the points the kept cache must cover, which are
            // its vertices and the samples of the edges that state their own
            // span, and the miss that its edges' tolerances allow.
            let mut face_points = Vec::with_capacity(group.len());
            for &position in group {
                let mut own_vertices = Vec::new();
                let mut own_covered = Vec::new();
                let mut edge_allowance = BLEND_VERTEX_MISS_FLOOR_MM;
                for loop_id in faces[position].loops.stated() {
                    let Some(lp) = loops.get(loop_id) else {
                        continue;
                    };
                    let cadmpeg_ir::topology::LoopBoundary::Ring(ring) = &lp.boundary else {
                        continue;
                    };
                    for coedge in ring.coedges() {
                        let Some(edge) = coedges.get(coedge).and_then(|c| edges.get(&c.edge))
                        else {
                            continue;
                        };
                        if let Some(tolerance) = edge.tolerance {
                            edge_allowance = edge_allowance.max(tolerance.get());
                        }
                        for vertex in edge.vertices() {
                            if let Some(point) = vertex_points.get(vertex) {
                                own_vertices.push(*point);
                            }
                        }
                        if let Some(curve) = edge.curve().and_then(|curve| curves.get(curve)) {
                            let ends = edge
                                .start()
                                .and_then(|vertex| vertex_points.get(vertex))
                                .zip(edge.end().and_then(|vertex| vertex_points.get(vertex)))
                                .map(|(start, end)| [*start, *end]);
                            let range =
                                edge.param_range().map(cadmpeg_ir::units::FiniteVector::get);
                            super::super::blend_surface::sample_edge(
                                ctx,
                                curve,
                                range,
                                ends,
                                &mut boundary,
                                &mut own_covered,
                            )?;
                        }
                    }
                }
                edges_of_faces.extend(static_ctx.face_edges(&faces[position]));
                vertices.extend_from_slice(&own_vertices);
                own_covered.extend_from_slice(&own_vertices);
                face_points.push((own_vertices, own_covered, edge_allowance));
            }
            let adjacent = |member: &cadmpeg_ir::ids::SurfaceId| {
                surface_edges
                    .get(member)
                    .is_some_and(|edges| !edges.is_disjoint(&edges_of_faces))
            };
            let solved_support = |surface: &cadmpeg_ir::ids::SurfaceId| {
                surface_positions
                    .get(surface)
                    .and_then(|&pos| surfaces[pos].geometry.solved())
                    .or_else(|| sweep_patches.get(surface))
            };
            // A linear sweep that no FACE carries states no ruling extent of its
            // own: the boundary of the blend FACE bounds it, one ball diameter
            // past each end of the ruling.
            let mut boundary_points = vertices.clone();
            boundary_points.extend_from_slice(&boundary);
            let hidden_patch = |surface: &cadmpeg_ir::ids::SurfaceId| {
                if surface_edges.contains_key(surface) {
                    return None;
                }
                let SurfaceGeometry::Procedural {
                    construction,
                    cache: None,
                } = &surfaces.get(*surface_positions.get(surface)?)?.geometry
                else {
                    return None;
                };
                let Some(ProceduralSurfaceDefinition::LinearSweep(sweep)) = procedural_positions
                    .get(construction)
                    .and_then(|&slot| procedural_surfaces.get(slot))
                    .map(cadmpeg_ir::geometry::ProceduralSurface::definition)
                else {
                    return None;
                };
                let directrix = curves.get(sweep.directrix())?.solved()?;
                linear_sweep_patch(
                    directrix,
                    sweep.direction().get(),
                    &boundary_points,
                    2.0 * radius,
                )
            };
            let mut hidden = [None, None];
            for (slot, support) in blend.supports().iter().enumerate() {
                let Some(support) = support else {
                    continue;
                };
                if solved_support(&support.surface).is_none() {
                    hidden[slot] = hidden_patch(&support.surface);
                }
            }
            let mut supports = [None, None];
            let mut members = [None, None];
            for (slot, support) in blend.supports().iter().enumerate() {
                let Some(support) = support else {
                    continue;
                };
                supports[slot] = match solved_support(&support.surface) {
                    Some(solved) => Some(solved),
                    None => {
                        members[slot] = rolling.pair_support(
                            &support.surface,
                            spine,
                            *signed_radius,
                            &vertices,
                            adjacent,
                        )?;
                        hidden[slot]
                            .as_ref()
                            .or_else(|| members[slot].and_then(solved_support))
                    }
                };
            }
            let mut sections = match supports {
                [None, _] => BlendUnsolved::SupportUnresolved(0),
                [_, None] => BlendUnsolved::SupportUnresolved(1),
                [Some(_), Some(_)] => BlendUnsolved::NoCache,
            };
            let solved = match supports {
                [Some(first), Some(second)] => ReplaySolves::fit_sections(
                    solves,
                    ctx,
                    &super::super::blend_surface::BlendInputs {
                        spine,
                        supports: [first, second],
                        radius,
                        boundary: &boundary,
                        vertices: &vertices,
                        tolerance: cadmpeg_ir::units::Tolerances::default().linear.get(),
                    },
                )?,
                _ => None,
            };
            let branch = radius * super::super::blend_surface::BLEND_VERTEX_MISS_RADIUS_FRACTION;
            let (held, off_vertex) = match solved.as_deref() {
                Some(solved) if solved.holds => (Some(solved.cache.clone()), None),
                Some(solved) => (None, Some(solved.cache.clone())),
                None => (None, None),
            };
            let (fitted, cache, spine) = if let Some(cache) = held {
                (cache.fit_tolerance, cache, spine)
            } else {
                // A blend the section solve leaves without a cache that holds
                // takes the rolling-ball fit, which also rolls against a support
                // blend; the section cache that misses a vertex is the fallback.
                // A refined spine chart can end where no ball centre solves, or
                // miss the face's vertices; the stored chart it replaced, in the
                // same parameters, is then the second spine the ball rolls along.
                let stored = blend
                    .spine()
                    .as_ref()
                    .and_then(|id| stored_spines.get(id))
                    .filter(|stored| *stored != spine);
                let mut rolled = None;
                for (attempt, fit_spine) in std::iter::once(spine).chain(stored).enumerate() {
                    let memo: RollingMemo<'_, '_> = std::cell::RefCell::default();
                    let mut sides = [None, None];
                    for (slot, support) in blend.supports().iter().enumerate() {
                        for blend in memo.borrow().values().flatten() {
                            blend.reset_seed();
                        }
                        // A support pair that is not two solved surfaces rolls the
                        // ball on the member the blend face meets.
                        sides[slot] = match support {
                            Some(support) => {
                                match rolling.side(
                                    &support.surface,
                                    fit_spine,
                                    &vertices,
                                    0,
                                    &memo,
                                )? {
                                    Some(side) => Some(side),
                                    None => match members[slot] {
                                        Some(member) => {
                                            rolling.side(member, fit_spine, &vertices, 0, &memo)?
                                        }
                                        None => None,
                                    },
                                }
                            }
                            None => None,
                        };
                    }
                    let [Some(first), Some(second)] = sides else {
                        continue;
                    };
                    let on_nurbs = [&first, &second].iter().any(|side| {
                        matches!(
                            side,
                            super::super::blend_fit::Side::Surface(SurfaceGeometry::Solved(
                                SolvedSurfaceGeometry::Nurbs(_)
                            ))
                        )
                    });
                    match ReplaySolves::fit_rolling(
                        solves,
                        ctx,
                        fit_spine,
                        [first, second],
                        signed_radius.magnitude().get(),
                        &vertices,
                        rolling.solved_spines,
                    )? {
                        Ok(fit) => {
                            let cache = super::super::blend_surface::BlendCache {
                                surface: fit.surface,
                                fit_tolerance: fit.fit_tolerance,
                            };
                            if on_nurbs {
                                let points: Vec<_> = face_points
                                    .iter()
                                    .flat_map(|(_, covered, _)| covered.iter().copied())
                                    .collect();
                                let miss = ReplaySolves::vertex_miss(
                                    solves, ctx, &cache, fit_spine, &points,
                                )?;
                                if miss.is_none_or(|miss| miss > branch) {
                                    sections = BlendUnsolved::RollingFit {
                                        sections: Box::new(sections),
                                        rolling: miss.map_or_else(
                                            || "a point of the face boundary does not project onto the spine".to_owned(),
                                            |miss| format!("the fit on a NURBS support misses the face boundary by {miss:.6} mm, more than {branch:.6} mm"),
                                        ),
                                    };
                                    continue;
                                }
                            }
                            rolled = Some((cache, fit_spine));
                            break;
                        }
                        Err(failure) if attempt == 0 => {
                            sections = BlendUnsolved::RollingFit {
                                sections: Box::new(sections),
                                rolling: failure.to_string(),
                            };
                            // Only a failure of the spine itself takes the
                            // stored chart.
                            if !matches!(
                                failure,
                                super::super::blend_fit::FitFailure::SpineInterval
                                    | super::super::blend_fit::FitFailure::Center { .. }
                            ) {
                                break;
                            }
                        }
                        Err(_) => {}
                    }
                }
                match rolled.or(off_vertex.map(|cache| (cache, spine))) {
                    Some((mut cache, cache_spine)) => {
                        match ReplaySolves::vertex_miss(
                            solves,
                            ctx,
                            &cache,
                            cache_spine,
                            &vertices,
                        )? {
                            Some(miss) if miss <= branch => {
                                let fitted = cache.fit_tolerance;
                                cache.fit_tolerance = fitted.max(miss);
                                (fitted, cache, cache_spine)
                            }
                            Some(miss) => {
                                return Ok((
                                    None,
                                    unsolved(BlendUnsolved::Missed {
                                        miss,
                                        allowed: branch,
                                    }),
                                ));
                            }
                            None => {
                                return Ok((None, unsolved(BlendUnsolved::VerticesOffSpine)));
                            }
                        }
                    }
                    None => return Ok((None, unsolved(sections))),
                }
            };
            let mut issues = Vec::new();
            for (member, (own_vertices, covered, edge_allowance)) in face_points.iter().enumerate()
            {
                let allowed = branch.min(edge_allowance + fitted).min(1.0e-4);
                if ReplaySolves::covers(solves, ctx, &cache, spine, covered, allowed)?
                    != Some(false)
                {
                    continue;
                }
                let vertex = ReplaySolves::vertex_miss(solves, ctx, &cache, spine, own_vertices)?
                    .unwrap_or(0.0);
                let edge =
                    ReplaySolves::vertex_miss(solves, ctx, &cache, spine, covered)?.unwrap_or(0.0);
                let issue = BlendCacheIssue::Approximate {
                    face: faces[group[member]].id.clone(),
                    radius,
                    miss: vertex.max(edge),
                    at_vertex: vertex >= edge,
                    allowed,
                };
                issues.push((member, issue));
            }
            Ok((Some(cache), issues))
        };
        let _worker_digest_scope = SurfaceDigestScope::for_surfaces(surfaces);
        let fit = if let Some(solves) = solves {
            let key = match pre_key {
                Some(key) => key,
                None => group_key(group),
            };
            solves.face_shared(ctx, key, run)?
        } else {
            std::sync::Arc::new(run()?)
        };
        let (cache, issues) = &*fit;
        // A solve reused from an earlier state names that state's faces.
        let issues = issues
            .iter()
            .filter_map(|(member, issue)| {
                let position = *group.get(*member)?;
                let mut issue = issue.clone();
                match &mut issue {
                    BlendCacheIssue::Approximate { face: id, .. }
                    | BlendCacheIssue::Unsolved { face: id, .. } => {
                        *id = faces[position].id.clone();
                    }
                }
                Some((position, issue))
            })
            .collect::<Vec<_>>();
        Ok((
            cache.as_ref().map(|cache| {
                (
                    group.to_vec(),
                    surface,
                    (*construction).clone(),
                    SolvedSurfaceGeometry::Nurbs(cache.surface.clone()),
                    cache.fit_tolerance,
                )
            }),
            issues,
        ))
    };
    let _digest_scope = SurfaceDigestScope::for_surfaces(surfaces);
    let mut caches = Vec::new();
    let outcomes = if solves.is_some() {
        let keyed: Vec<_> = groups
            .iter()
            .enumerate()
            .map(|(index, group)| (index, Some(group_key(group))))
            .collect();
        ordered_fits(ctx, solves, &keyed, |ctx, &(index, key)| {
            solve(ctx, &groups[index], key)
        })?
    } else {
        ordered_fits(ctx, solves, &groups, |ctx, group| solve(ctx, group, None))?
    };
    for (cache, face_issues) in outcomes {
        caches.extend(cache);
        issues.extend(face_issues);
    }
    Ok(caches)
}

/// The pcurves on newly cached blends that do not move to the cache
/// parameters.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DroppedBlendPcurves {
    /// The removed intersection support pcurves.
    pub support: usize,
    /// The coedges that give up a pcurve.
    pub coedges: usize,
}

/// Restate in the parameters of its new cache each pcurve on a blend surface
/// that an intersection charts in the blend's own parameters. A degree-one
/// pcurve moves each pole to the cache parameters of a chart's point at the
/// pole's parameter: an intersection support pcurve on the intersection
/// chart, and a coedge pcurve of a face on the blend on its edge curve, when
/// its ends then reach the edge vertices. A support pcurve that does not move
/// is removed. A coedge pcurve that does not move leaves its coedge, and is
/// removed when no coedge uses it.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
#[cfg(test)]
pub(super) fn transfer_charted_blend_pcurves(
    ctx: &DecodeContext<'_>,
    brep: &mut ProjectedBrep,
    recharted: &std::collections::HashSet<cadmpeg_ir::ids::SurfaceId>,
) -> Result<DroppedBlendPcurves, CodecError> {
    transfer_charted_blend_pcurves_with_solves(ctx, None, brep, recharted)
}

pub(super) fn transfer_charted_blend_pcurves_with_solves(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    brep: &mut ProjectedBrep,
    recharted: &std::collections::HashSet<cadmpeg_ir::ids::SurfaceId>,
) -> Result<DroppedBlendPcurves, CodecError> {
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    if recharted.is_empty() {
        return Ok(DroppedBlendPcurves::default());
    }
    let surface_tolerances: HashMap<_, _> = brep
        .procedural_surfaces
        .iter()
        .filter_map(|procedural| Some((&procedural.id, procedural.cache_fit_tolerance()?.get())))
        .collect();
    let caches: HashMap<_, _> = brep
        .surfaces
        .iter()
        .filter(|surface| recharted.contains(&surface.id))
        .filter_map(|surface| match &surface.geometry {
            SurfaceGeometry::Procedural {
                construction,
                cache: Some(SolvedSurfaceGeometry::Nurbs(cache)),
            } => Some((
                surface.id.clone(),
                (
                    cache,
                    surface_tolerances.get(construction).copied().unwrap_or(0.0),
                ),
            )),
            _ => None,
        })
        .collect();
    let chart_tolerances: HashMap<_, _> = brep
        .procedural_curves
        .iter()
        .filter_map(|procedural| Some((&procedural.id, procedural.cache_fit_tolerance()?.get())))
        .collect();
    let linear = cadmpeg_ir::units::Tolerances::default().linear.get();
    let charts: HashMap<_, _> = brep
        .curves
        .iter()
        .filter_map(|curve| Some((curve.geometry.procedural_construction()?, &curve.geometry)))
        .collect();
    let mut support_tasks = Vec::new();
    for (slot, procedural) in brep.procedural_curves.iter().enumerate() {
        let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
        else {
            continue;
        };
        let chart_tolerance = chart_tolerances.get(&procedural.id).copied().unwrap_or(0.0);
        for (side, support) in context.sides().iter().enumerate() {
            let (Some(surface), Some(pcurve)) = (&support.surface, &support.pcurve) else {
                continue;
            };
            let Some(&(cache, fit_tolerance)) = caches.get(surface) else {
                continue;
            };
            let allowed = chart_tolerance + fit_tolerance + linear;
            support_tasks.push((slot, side, &procedural.id, pcurve, cache, allowed));
        }
    }
    let eval_support_task = |ctx: &DecodeContext<'_>,
                             (_, _, procedural_id, pcurve, cache, allowed): &(
        usize,
        usize,
        &cadmpeg_ir::ids::ProceduralCurveId,
        &cadmpeg_ir::geometry::procedural_curves::SupportPcurve,
        &cadmpeg_ir::geometry::nurbs::NurbsSurface,
        f64,
    )| match (pcurve.parameter_range, charts.get(procedural_id)) {
        (None, Some(chart)) => match solves {
            Some(solves) => solves
                .pcurve_on_cache(
                    ctx,
                    (chart, &pcurve.geometry, cache, *allowed, None),
                    || pcurve_on_cache(ctx, chart, &pcurve.geometry, cache, *allowed, None),
                )
                .map(|opt| opt.map(|p| (*p).clone())),
            None => pcurve_on_cache(ctx, chart, &pcurve.geometry, cache, *allowed, None),
        },
        _ => Ok(None),
    };
    let _digest_scope = SurfaceDigestScope::for_surfaces(&brep.surfaces);
    let support_results = if support_tasks.len() >= 16 {
        ordered_fits(ctx, solves, &support_tasks, |ctx, task| {
            let _worker_digest_scope = SurfaceDigestScope::for_surfaces(&brep.surfaces);
            eval_support_task(ctx, task)
        })?
    } else {
        support_tasks
            .iter()
            .map(|task| eval_support_task(ctx, task))
            .collect::<Result<Vec<_>, _>>()?
    };
    let moved: Vec<_> = support_tasks
        .into_iter()
        .zip(support_results)
        .map(|((slot, side, _, _, _, _), restated)| (slot, side, restated))
        .collect();
    let coedges = coedge_pcurves_on_caches(ctx, solves, brep, &caches, &chart_tolerances, linear)?;
    let mut support = 0;
    for (slot, side, restated) in moved {
        support += usize::from(restated.is_none());
        brep.procedural_curves[slot].edit_definition(|definition| {
            if let ProceduralCurveDefinition::Intersection { context, .. } = definition {
                context.set_unmapped_pcurve(side, restated);
            }
        });
    }
    let coedges = coedges.apply(brep);
    Ok(DroppedBlendPcurves { support, coedges })
}

/// The coedge pcurves of the faces on newly cached blends, each restated in
/// the cache parameters or released.
struct CoedgePcurveMoves {
    /// The coedges of the faces on the blends.
    coedges: Vec<usize>,
    /// The restated geometry of each pcurve that every use restates alike.
    restated: HashMap<cadmpeg_ir::ids::PcurveId, cadmpeg_ir::geometry::pcurve::PcurveGeometry>,
}

impl CoedgePcurveMoves {
    /// Sets each restated pcurve, removes from the coedges each use of
    /// another pcurve and each pcurve no coedge then uses, and returns the
    /// number of coedges that give up a pcurve.
    fn apply(self, brep: &mut ProjectedBrep) -> usize {
        let mut released = std::collections::HashSet::new();
        let mut coedges = 0;
        for &index in &self.coedges {
            let coedge = &mut brep.coedges[index];
            let before = coedge.pcurves.len();
            coedge.pcurves.retain(|used| {
                self.restated.contains_key(&used.pcurve) || {
                    released.insert(used.pcurve.clone());
                    false
                }
            });
            coedges += usize::from(coedge.pcurves.len() < before);
        }
        for coedge in &brep.coedges {
            for used in &coedge.pcurves {
                released.remove(&used.pcurve);
            }
        }
        brep.pcurves.retain(|pcurve| !released.contains(&pcurve.id));
        for pcurve in &mut brep.pcurves {
            if let Some(geometry) = self.restated.get(&pcurve.id) {
                pcurve.geometry = geometry.clone();
                pcurve.metadata = cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                    pcurve.wrapper_reversed(),
                    pcurve.parameter_range(),
                    pcurve.fit_tolerance(),
                );
            }
        }
        coedges
    }
}

/// Restates on its blend's cache the pcurve of each use by a coedge of a face
/// on a newly cached blend. A pcurve restates when it is a degree-one pcurve
/// in the parameter of its edge curve, every coedge that uses it lies on such
/// a face and restates it alike, and the restated ends reach the edge
/// vertices.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
fn coedge_pcurves_on_caches(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    brep: &ProjectedBrep,
    caches: &HashMap<cadmpeg_ir::ids::SurfaceId, (&cadmpeg_ir::geometry::nurbs::NurbsSurface, f64)>,
    chart_tolerances: &HashMap<&cadmpeg_ir::ids::ProceduralCurveId, f64>,
    linear: f64,
) -> Result<CoedgePcurveMoves, CodecError> {
    let faces: HashMap<_, _> = brep
        .faces
        .iter()
        .map(|face| (&face.id, &face.surface))
        .collect();
    let loop_surfaces: HashMap<_, _> = brep
        .loops
        .iter()
        .filter_map(|lp| Some((&lp.id, *faces.get(&lp.face)?)))
        .collect();
    let blend_loops: std::collections::HashSet<_> = brep
        .faces
        .iter()
        .filter(|face| caches.contains_key(&face.surface))
        .flat_map(|face| face.loops.stated())
        .collect();
    let pcurves: HashMap<_, _> = brep
        .pcurves
        .iter()
        .map(|pcurve| (&pcurve.id, pcurve))
        .collect();
    let edges: HashMap<_, _> = brep.edges.iter().map(|edge| (&edge.id, edge)).collect();
    let curves: HashMap<_, _> = brep
        .curves
        .iter()
        .map(|curve| (&curve.id, &curve.geometry))
        .collect();
    let vertices: HashMap<_, _> = brep
        .vertices
        .iter()
        .map(|vertex| (&vertex.id, &vertex.point))
        .collect();
    let points: HashMap<_, _> = brep
        .points
        .iter()
        .map(|point| (&point.id, point.position().get()))
        .collect();
    let mut coedges = Vec::new();
    let mut eval_tasks = Vec::new();
    let mut use_slots = Vec::new();
    for (index, coedge) in brep.coedges.iter().enumerate() {
        let on_blend = blend_loops.contains(&coedge.owner_loop);
        if on_blend {
            coedges.push(index);
        }
        for used in &coedge.pcurves {
            match (on_blend, loop_surfaces.get(&coedge.owner_loop)) {
                (true, Some(surface)) => {
                    let Some(&(cache, fit_tolerance)) = caches.get(*surface) else {
                        continue;
                    };
                    let Some(edge) = edges.get(&coedge.edge) else {
                        use_slots.push((&used.pcurve, None));
                        continue;
                    };
                    let curve = edge.curve().and_then(|id| curves.get(id).copied());
                    let ends = edge.ends.as_ref().and_then(|ends| {
                        Some([
                            *points.get(vertices.get(&ends.start)?)?,
                            *points.get(vertices.get(&ends.end)?)?,
                        ])
                    });
                    let chart_tolerance = curve
                        .and_then(cadmpeg_ir::geometry::CurveGeometry::procedural_construction)
                        .and_then(|construction| chart_tolerances.get(construction))
                        .copied()
                        .unwrap_or(0.0);
                    let allowed = chart_tolerance
                        + fit_tolerance
                        + edge
                            .tolerance
                            .map_or(linear, cadmpeg_ir::scalar::PositiveLength::get);
                    match (curve, pcurves.get(&used.pcurve), ends) {
                        (Some(curve), Some(pcurve), Some(ends)) => {
                            let task_index = eval_tasks.len();
                            eval_tasks.push((curve, &pcurve.geometry, cache, allowed, ends));
                            use_slots.push((&used.pcurve, Some(task_index)));
                        }
                        _ => {
                            use_slots.push((&used.pcurve, None));
                        }
                    }
                }
                _ => {
                    use_slots.push((&used.pcurve, None));
                }
            }
        }
    }
    let eval_coedge_task = |ctx: &DecodeContext<'_>,
                            &(curve, pcurve_geom, cache, allowed, ends): &(
        &cadmpeg_ir::geometry::CurveGeometry,
        &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
        &cadmpeg_ir::geometry::nurbs::NurbsSurface,
        f64,
        [cadmpeg_ir::math::Point3; 2],
    )| match solves {
        Some(solves) => solves
            .pcurve_on_cache(
                ctx,
                (curve, pcurve_geom, cache, allowed, Some(ends)),
                || pcurve_on_cache(ctx, curve, pcurve_geom, cache, allowed, Some(ends)),
            )
            .map(|opt| opt.map(|p| (*p).clone())),
        None => pcurve_on_cache(ctx, curve, pcurve_geom, cache, allowed, Some(ends)),
    };
    let eval_results = if eval_tasks.len() >= 16 {
        ordered_fits(ctx, solves, &eval_tasks, |ctx, task| {
            let _worker_digest_scope = SurfaceDigestScope::for_surfaces(&brep.surfaces);
            eval_coedge_task(ctx, task)
        })?
    } else {
        eval_tasks
            .iter()
            .map(|task| eval_coedge_task(ctx, task))
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut outcomes: HashMap<
        &cadmpeg_ir::ids::PcurveId,
        Option<cadmpeg_ir::geometry::pcurve::PcurveGeometry>,
    > = HashMap::default();
    for (pcurve_id, task_index) in use_slots {
        let restated = task_index
            .and_then(|index| eval_results.get(index))
            .cloned()
            .flatten();
        let outcome = outcomes
            .entry(pcurve_id)
            .or_insert_with(|| restated.clone());
        if *outcome != restated {
            *outcome = None;
        }
    }
    Ok(CoedgePcurveMoves {
        coedges,
        restated: outcomes
            .into_iter()
            .filter_map(|(id, geometry)| Some((id.clone(), geometry?)))
            .collect(),
    })
}

/// The degree-one polynomial pcurve `geometry`, in the parameter of `chart`,
/// restated on `cache`: each pole moves to the cache parameters of the
/// chart's point at the pole's parameter, within `allowed` of that point.
/// With `ends`, the restated pcurve's end images are within `allowed` of the
/// two points, in either order.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
fn pcurve_on_cache(
    ctx: &DecodeContext<'_>,
    chart: &cadmpeg_ir::geometry::CurveGeometry,
    geometry: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
    cache: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    allowed: f64,
    ends: Option<[cadmpeg_ir::math::Point3; 2]>,
) -> Result<Option<cadmpeg_ir::geometry::pcurve::PcurveGeometry>, CodecError> {
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        return Ok(None);
    };
    if nurbs.degree() != 1 {
        return Ok(None);
    }
    let PcurveNurbsPoles::Polynomial { points } = nurbs.pole_rows() else {
        return Ok(None);
    };
    let knots = nurbs.knots().as_slice();
    let periods = crate::xt::carrier::offset::nurbs_surface_periods(cache);
    let mut poles: Vec<cadmpeg_ir::units::FinitePoint2> = Vec::with_capacity(points.len());
    let mut images = Vec::with_capacity(points.len());
    let mut seed = None;
    for index in 0..points.len() {
        let Some(&parameter) = knots.get(index + 1) else {
            return Ok(None);
        };
        let Some(point) = super::super::evaluate::curve_point(ctx, chart, parameter)? else {
            return Ok(None);
        };
        let Some(uv) = super::super::evaluate::nurbs_surface_parameter_near_point(
            ctx,
            cache,
            point.get(),
            seed,
        )?
        else {
            return Ok(None);
        };
        let Some(image) =
            super::super::evaluate::nurbs_surface_point(ctx, cache, uv.get().u, uv.get().v)?
        else {
            return Ok(None);
        };
        if image.get().distance(point.get()) > allowed {
            return Ok(None);
        }
        seed = Some(uv.get());
        let lifted = if let Some(previous) = poles.last() {
            let mut point = uv.get();
            if let Some(period) = periods[0] {
                point.u = crate::xt::carrier::offset::lift_periodic_parameter(
                    point.u,
                    previous.get().u,
                    period,
                );
            }
            if let Some(period) = periods[1] {
                point.v = crate::xt::carrier::offset::lift_periodic_parameter(
                    point.v,
                    previous.get().v,
                    period,
                );
            }
            let Some(lifted) = cadmpeg_ir::units::FinitePoint2::new(point) else {
                return Ok(None);
            };
            lifted
        } else {
            uv
        };
        poles.push(lifted);
        images.push(image.get());
    }
    if let (Some(ends), Some(first), Some(last)) = (ends, images.first(), images.last()) {
        let reaches = |a: cadmpeg_ir::math::Point3, b: cadmpeg_ir::math::Point3| {
            first.distance(a) <= allowed && last.distance(b) <= allowed
        };
        if !reaches(ends[0], ends[1]) && !reaches(ends[1], ends[0]) {
            return Ok(None);
        }
    }
    Ok(PcurveNurbs::new(
        1,
        nurbs.knots().clone(),
        PcurveNurbsPoles::Polynomial { points: poles },
        false,
    )
    .ok()
    .map(|nurbs| PcurveGeometry::Nurbs { nurbs }))
}

/// Blends a rolling-ball support may nest within one another.
// resource-cap: MAX_BLEND_NESTING = 4
const MAX_BLEND_NESTING: usize = 3;

/// The rolling balls of one face's blend supports, shared between its two
/// sides by `(construction, depth)`.
pub(super) type RollingMemo<'a, 'ctx> = std::cell::RefCell<
    std::collections::HashMap<
        (&'a cadmpeg_ir::ids::ProceduralSurfaceId, usize),
        Option<std::rc::Rc<super::super::blend_fit::BlendGeometry<'a, 'ctx>>>,
    >,
>;

/// The solved spine of the curve `spine`: its solved geometry, or the solved
/// cache of a procedural spine such as a stored chart of an intersection.
fn solved_spine(
    spine: &cadmpeg_ir::geometry::CurveGeometry,
) -> std::borrow::Cow<'_, cadmpeg_ir::geometry::CurveGeometry> {
    use cadmpeg_ir::geometry::CurveGeometry;
    match spine {
        CurveGeometry::Procedural {
            cache: Some(cache), ..
        } => std::borrow::Cow::Owned(CurveGeometry::Solved(cache.clone())),
        _ => std::borrow::Cow::Borrowed(spine),
    }
}

/// The surfaces and blend constructions of a B-rep that rolling-ball fit
/// sides read.
pub(super) struct RollingIndex<'a> {
    surfaces: HashMap<&'a cadmpeg_ir::ids::SurfaceId, &'a cadmpeg_ir::geometry::SurfaceGeometry>,
    blends: HashMap<
        &'a cadmpeg_ir::ids::ProceduralSurfaceId,
        &'a cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload,
    >,
    /// The solved spine of each blend construction.
    spines: HashMap<
        &'a cadmpeg_ir::ids::ProceduralSurfaceId,
        std::borrow::Cow<'a, cadmpeg_ir::geometry::CurveGeometry>,
    >,
    /// The solved cache of each procedural surface, as a solved surface.
    cached: HashMap<&'a cadmpeg_ir::ids::SurfaceId, cadmpeg_ir::geometry::SurfaceGeometry>,
    /// The spine of each blend construction as a support blend rolls its
    /// ball on it: its stored chart where a refinement replaced it.
    nested_spines: HashMap<
        &'a cadmpeg_ir::ids::ProceduralSurfaceId,
        std::borrow::Cow<'a, cadmpeg_ir::geometry::CurveGeometry>,
    >,
}

impl<'a> RollingIndex<'a> {
    pub(super) fn new(brep: &'a ProjectedBrep) -> Self {
        let curves: HashMap<_, _> = brep
            .curves
            .iter()
            .map(|curve| (&curve.id, &curve.geometry))
            .collect();
        Self::from_parts(&brep.surfaces, &brep.procedural_surfaces, &curves)
    }

    pub(super) fn from_parts(
        brep_surfaces: &'a [cadmpeg_ir::geometry::Surface],
        brep_procedural_surfaces: &'a [cadmpeg_ir::geometry::ProceduralSurface],
        curves: &HashMap<&'a cadmpeg_ir::ids::CurveId, &'a cadmpeg_ir::geometry::CurveGeometry>,
    ) -> Self {
        use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
        let blends: HashMap<_, _> = brep_procedural_surfaces
            .iter()
            .filter_map(|procedural| match procedural.definition() {
                ProceduralSurfaceDefinition::Blend(blend) => Some((&procedural.id, blend)),
                _ => None,
            })
            .collect();
        let spines: HashMap<_, _> = blends
            .iter()
            .filter_map(|(&id, blend)| {
                Some((id, solved_spine(curves.get(blend.spine().as_ref()?)?)))
            })
            .collect();
        let cached = brep_surfaces
            .iter()
            .filter_map(|surface| match &surface.geometry {
                cadmpeg_ir::geometry::SurfaceGeometry::Procedural {
                    cache: Some(cache), ..
                } => Some((
                    &surface.id,
                    cadmpeg_ir::geometry::SurfaceGeometry::Solved(cache.clone()),
                )),
                _ => None,
            })
            .collect();
        Self {
            surfaces: brep_surfaces
                .iter()
                .map(|surface| (&surface.id, &surface.geometry))
                .collect(),
            blends,
            nested_spines: spines.clone(),
            spines,
            cached,
        }
    }

    /// The two solved members of the support pair that the blend
    /// `construction` states with a zero radius.
    fn solved_support_pair(
        &self,
        construction: &cadmpeg_ir::ids::ProceduralSurfaceId,
    ) -> Option<[&'a cadmpeg_ir::geometry::SurfaceGeometry; 2]> {
        use cadmpeg_ir::geometry::SurfaceGeometry;
        let [Some(first), Some(second)] = self.pair_members(construction)?.map(|member| {
            let geometry = *self.surfaces.get(member)?;
            matches!(geometry, SurfaceGeometry::Solved(_)).then_some(geometry)
        }) else {
            return None;
        };
        Some([first, second])
    }

    /// The two members of the support pair that the blend `construction`
    /// states with a zero radius.
    fn pair_members(
        &self,
        construction: &cadmpeg_ir::ids::ProceduralSurfaceId,
    ) -> Option<[&'a cadmpeg_ir::ids::SurfaceId; 2]> {
        use cadmpeg_ir::geometry::blends::BlendRadiusLaw;
        let blend = self.blends.get(construction)?;
        let BlendRadiusLaw::Constant { signed_radius } = blend.radius() else {
            return None;
        };
        if signed_radius.magnitude().get() != 0.0 {
            return None;
        }
        let [Some(first), Some(second)] = blend
            .supports()
            .each_ref()
            .map(|support| support.as_ref().map(|support| &support.surface))
        else {
            return None;
        };
        Some([first, second])
    }

    /// Include all exact geometric values of a blend and its nested supports.
    fn face_blend_inputs<'s>(
        &self,
        key: &mut CompactInputKey,
        id: &cadmpeg_ir::ids::ProceduralSurfaceId,
        static_ctx: &BlendStaticContext<'s>,
        (faces, surfaces, procedural_surfaces): (
            &'s [cadmpeg_ir::topology::Face],
            &[cadmpeg_ir::geometry::Surface],
            &[cadmpeg_ir::geometry::ProceduralSurface],
        ),
        face: &cadmpeg_ir::topology::Face,
    ) -> Option<()> {
        use cadmpeg_ir::geometry::{
            blends::BlendRadiusLaw, procedural_surfaces::ProceduralSurfaceDefinition,
            SurfaceGeometry,
        };
        let blend = self.blends.get(id)?;
        let BlendRadiusLaw::Constant { signed_radius } = blend.radius() else {
            return None;
        };
        key.numbers(&[signed_radius.get()])?;
        match self.spines.get(id) {
            Some(spine) => {
                key.add([1].into_iter())?;
                key.curve(spine)?;
                let nested = self.nested_spines.get(id)?;
                if std::ptr::eq(spine.as_ref(), nested.as_ref()) {
                    key.add([0].into_iter())?;
                } else {
                    key.add([1].into_iter())?;
                    key.curve(nested)?;
                }
            }
            None => {
                key.add([0].into_iter())?;
                return Some(());
            }
        }
        let mut face_edges_cache = None;
        for support in blend.supports() {
            let Some(support) = support.as_ref() else {
                key.add([0].into_iter())?;
                continue;
            };
            key.add([1].into_iter())?;
            let surface_id = &support.surface;
            match self.surfaces.get(surface_id) {
                None => {
                    key.add([0].into_iter())?;
                }
                Some(SurfaceGeometry::Solved(solved)) => {
                    key.add([1].into_iter())?;
                    key.surface(solved)?;
                }
                Some(SurfaceGeometry::Procedural {
                    construction,
                    cache,
                }) => {
                    key.add([2, u64::from(cache.is_some())].into_iter())?;
                    if let Some(cache) = cache {
                        key.surface(cache)?;
                    }
                    if self.blends.contains_key(construction) {
                        key.add([1].into_iter())?;
                        // `pair_support` picks a single adjacent member when
                        // a zero-radius support blend is solved via adjacency.
                        let surface_edges = static_ctx.surface_edges(faces);
                        let face_edges =
                            face_edges_cache.get_or_insert_with(|| static_ctx.face_edges(face));
                        self.face_rolling_side_inputs(
                            key,
                            surface_id,
                            1,
                            true,
                            surface_edges,
                            face_edges,
                        )?;
                    } else if cache.is_none() {
                        key.add([0].into_iter())?;
                        let sweep_patches =
                            static_ctx.sweep_patches(faces, surfaces, procedural_surfaces);
                        if let Some(patch) = sweep_patches.get(surface_id) {
                            key.add([1].into_iter())?;
                            key.surface(patch)?;
                        } else {
                            key.add([0].into_iter())?;
                            let surface_edges = static_ctx.surface_edges(faces);
                            let in_edges = surface_edges.contains_key(surface_id);
                            key.add([u64::from(in_edges)].into_iter())?;
                            if !in_edges {
                                let slot = *static_ctx.procedural_positions.get(construction)?;
                                if let ProceduralSurfaceDefinition::LinearSweep(sweep) =
                                    procedural_surfaces.get(slot)?.definition()
                                {
                                    let directrix =
                                        static_ctx.curves.get(sweep.directrix())?.solved()?;
                                    key.add([1].into_iter())?;
                                    let d = sweep.direction().get();
                                    key.numbers(&[d.x, d.y, d.z])?;
                                    key.solved_curve(directrix)?;
                                } else {
                                    key.add([0].into_iter())?;
                                }
                            }
                        }
                    }
                }
            }
        }
        Some(())
    }

    fn face_rolling_side_inputs<'s>(
        &self,
        key: &mut CompactInputKey,
        surface_id: &cadmpeg_ir::ids::SurfaceId,
        depth: usize,
        allow_adjacent: bool,
        surface_edges: &HashMap<
            &'s cadmpeg_ir::ids::SurfaceId,
            HashSet<&'s cadmpeg_ir::ids::EdgeId>,
        >,
        face_edges: &HashSet<&'s cadmpeg_ir::ids::EdgeId>,
    ) -> Option<()> {
        use cadmpeg_ir::geometry::{blends::BlendRadiusLaw, SurfaceGeometry};
        match self.surfaces.get(surface_id) {
            None => key.add([0].into_iter()),
            Some(SurfaceGeometry::Solved(solved)) => {
                key.add([1].into_iter())?;
                key.surface(solved)
            }
            Some(SurfaceGeometry::Procedural {
                construction,
                cache,
            }) => {
                key.add([2, u64::from(cache.is_some())].into_iter())?;
                if let Some(cache) = cache {
                    key.surface(cache)?;
                }
                if depth > MAX_BLEND_NESTING {
                    return key.add([3].into_iter());
                }
                let Some(blend) = self.blends.get(construction) else {
                    return key.add([4].into_iter());
                };
                let BlendRadiusLaw::Constant { signed_radius } = blend.radius() else {
                    return key.add([5].into_iter());
                };
                if signed_radius.magnitude().get() == 0.0 {
                    key.add([6].into_iter())?;
                    for support in blend.supports() {
                        let Some(support) = support.as_ref() else {
                            key.add([0].into_iter())?;
                            continue;
                        };
                        key.add([1].into_iter())?;
                        if allow_adjacent {
                            let is_adj = surface_edges
                                .get(&support.surface)
                                .is_some_and(|edges| !edges.is_disjoint(face_edges));
                            key.add([u64::from(is_adj)].into_iter())?;
                        }
                        self.face_rolling_side_inputs(
                            key,
                            &support.surface,
                            depth,
                            false,
                            surface_edges,
                            face_edges,
                        )?;
                    }
                    return Some(());
                }
                key.add([7].into_iter())?;
                key.numbers(&[signed_radius.get()])?;
                let Some(spine) = self
                    .nested_spines
                    .get(construction)
                    .filter(|spine| spine.solved().is_some())
                else {
                    return key.add([0].into_iter());
                };
                key.add([1].into_iter())?;
                key.curve(spine)?;
                for support in blend.supports() {
                    let Some(support) = support.as_ref() else {
                        key.add([0].into_iter())?;
                        continue;
                    };
                    key.add([1].into_iter())?;
                    self.face_rolling_side_inputs(
                        key,
                        &support.surface,
                        depth + 1,
                        false,
                        surface_edges,
                        face_edges,
                    )?;
                }
                Some(())
            }
        }
    }

    fn blend_inputs(
        &self,
        key: &mut CompactInputKey,
        id: &cadmpeg_ir::ids::ProceduralSurfaceId,
        depth: usize,
        allow_zero_radius_pair: bool,
        allow_uncached_non_blend: bool,
    ) -> Option<()> {
        use cadmpeg_ir::geometry::{blends::BlendRadiusLaw, SurfaceGeometry};
        if depth > MAX_BLEND_NESTING {
            return None;
        }
        let blend = self.blends.get(id)?;
        let BlendRadiusLaw::Constant { signed_radius } = blend.radius() else {
            return None;
        };
        // A zero-radius pair selects a wedge or member by adjacency to other faces.
        if signed_radius.get() == 0.0 {
            if !allow_zero_radius_pair {
                return None;
            }
            if let Some([first, second]) = self.solved_support_pair(id) {
                key.add([3].into_iter())?;
                key.surface_geometry(first)?;
                key.surface_geometry(second)?;
                return Some(());
            }
            // Match `RollingSides::candidates`: when a zero-radius support blend's
            // supports are not both solved, both members supply sides directly.
            key.add([4].into_iter())?;
            for support in blend.supports() {
                let Some(support) = support.as_ref() else {
                    key.add([0].into_iter())?;
                    return Some(());
                };
                match self.surfaces.get(&support.surface) {
                    Some(SurfaceGeometry::Solved(solved)) => {
                        key.add([1].into_iter())?;
                        key.surface(solved)?;
                    }
                    Some(SurfaceGeometry::Procedural {
                        construction,
                        cache,
                    }) => {
                        key.add([2, u64::from(cache.is_some())].into_iter())?;
                        if let Some(cache) = cache {
                            key.surface(cache)?;
                        }
                        if self.blends.contains_key(construction) {
                            key.add([1].into_iter())?;
                            self.blend_inputs(
                                key,
                                construction,
                                depth,
                                false,
                                allow_uncached_non_blend,
                            )?;
                        } else {
                            key.add([0].into_iter())?;
                        }
                    }
                    None => key.add([0].into_iter())?,
                }
            }
            return Some(());
        }
        key.numbers(&[signed_radius.get()])?;
        let Some(spine) = self.spines.get(id) else {
            key.add([8].into_iter())?;
            return Some(());
        };
        key.curve(spine)?;
        let Some(nested) = self.nested_spines.get(id) else {
            key.add([9].into_iter())?;
            return Some(());
        };
        if std::ptr::eq(spine.as_ref(), nested.as_ref()) {
            key.add([0].into_iter())?;
        } else {
            key.add([1].into_iter())?;
            key.curve(nested)?;
        }
        for support in blend.supports() {
            let Some(support) = support.as_ref() else {
                key.add([10].into_iter())?;
                return Some(());
            };
            let surface = &support.surface;
            match self.surfaces.get(surface)? {
                SurfaceGeometry::Solved(solved) => {
                    key.add([0].into_iter())?;
                    key.surface(solved)?;
                }
                SurfaceGeometry::Procedural {
                    construction,
                    cache,
                } => {
                    // A non-blend support supplies just its cache. A sweep
                    // without one may depend on vertices of another face.
                    if !self.blends.contains_key(construction) {
                        match cache {
                            Some(cache) => {
                                key.add([2, 1].into_iter())?;
                                key.surface(cache)?;
                            }
                            None if allow_uncached_non_blend => {
                                key.add([2, 0].into_iter())?;
                            }
                            None => return None,
                        }
                        continue;
                    }
                    key.add([1, u64::from(cache.is_some())].into_iter())?;
                    if let Some(cache) = cache {
                        key.surface(cache)?;
                    }
                    self.blend_inputs(
                        key,
                        construction,
                        depth + 1,
                        allow_zero_radius_pair,
                        allow_uncached_non_blend,
                    )?;
                }
            }
        }
        Some(())
    }

    /// The index whose support blends roll on the stored chart of each spine
    /// in `stored`. The centre solve of a support blend reproduces its spine
    /// chart.
    fn with_stored_spines(mut self, stored: &'a StoredSpineCharts) -> Self {
        for (&id, blend) in &self.blends {
            if let Some(chart) = blend.spine().as_ref().and_then(|spine| stored.get(spine)) {
                self.nested_spines
                    .insert(id, std::borrow::Cow::Borrowed(chart));
            }
        }
        self
    }
}

/// The supports of a B-rep's blends as rolling-ball fit sides: a solved
/// surface, a support pair's wedge, or the rolling ball of the blend that a
/// support surface states.
pub(super) struct RollingSides<'a, 'ctx> {
    pub(super) ctx: &'a DecodeContext<'ctx>,
    pub(super) index: &'a RollingIndex<'a>,
    pub(super) solved_spines: &'a super::super::blend_fit::SolvedSpines,
}

impl<'a, 'ctx> RollingSides<'a, 'ctx> {
    /// The support `surface` as a side of a rolling ball along `spine`
    /// `depth` supports below the blend asked for: its solved surface, the
    /// wedge of the support pair that a zero-radius blend states, or the
    /// rolling ball of the constant-radius blend it states.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource refusal.
    fn side(
        &'a self,
        surface: &cadmpeg_ir::ids::SurfaceId,
        spine: &cadmpeg_ir::geometry::CurveGeometry,
        vertices: &[cadmpeg_ir::math::Point3],
        depth: usize,
        memo: &RollingMemo<'a, 'ctx>,
    ) -> Result<Option<super::super::blend_fit::Side<'a, 'ctx>>, CodecError> {
        use super::super::blend_fit::{Side, Wedge};
        use cadmpeg_ir::geometry::SurfaceGeometry;
        match self.index.surfaces.get(surface) {
            Some(geometry @ SurfaceGeometry::Solved(_)) => Ok(Some(Side::Surface(geometry))),
            Some(SurfaceGeometry::Procedural { construction, .. }) => {
                if let Some(members) = self.index.solved_support_pair(construction) {
                    return Ok(Wedge::new(self.ctx, spine, members, vertices)?
                        .map(Box::new)
                        .map(Side::Wedge));
                }
                // A support that is no such blend rolls the ball on its cache.
                Ok(match self.blend(construction, vertices, depth + 1, memo)? {
                    Some(blend) => Some(Side::Blend(blend)),
                    None => self.index.cached.get(surface).map(Side::Surface),
                })
            }
            _ => Ok(None),
        }
    }

    /// The member of the support pair at `surface` that a blend of
    /// `signed_radius` along `spine` rolls on over the face with `vertices`:
    /// the one member the ball's distances qualify when both members are
    /// solved surfaces, else the one member a face of which shares an edge
    /// with the blend face, by `adjacent`.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource refusal.
    pub(super) fn pair_support(
        &self,
        surface: &cadmpeg_ir::ids::SurfaceId,
        spine: &cadmpeg_ir::geometry::CurveGeometry,
        signed_radius: cadmpeg_ir::scalar::Length,
        vertices: &[cadmpeg_ir::math::Point3],
        adjacent: impl Fn(&cadmpeg_ir::ids::SurfaceId) -> bool,
    ) -> Result<Option<&'a cadmpeg_ir::ids::SurfaceId>, CodecError> {
        use cadmpeg_ir::geometry::SurfaceGeometry;
        let Some(SurfaceGeometry::Procedural { construction, .. }) =
            self.index.surfaces.get(surface)
        else {
            return Ok(None);
        };
        let Some(members) = self.index.pair_members(construction) else {
            return Ok(None);
        };
        if let Some(solved) = self.index.solved_support_pair(construction) {
            if let Some(member) = super::super::blend_fit::pair_member(
                self.ctx,
                spine,
                solved,
                signed_radius.magnitude().get(),
                vertices,
            )? {
                return Ok(Some(members[member]));
            }
        }
        let mut touching = members.into_iter().filter(|member| adjacent(member));
        Ok(match (touching.next(), touching.next()) {
            (Some(member), None) => Some(member),
            _ => None,
        })
    }

    /// The support `surface` as the candidates of one side of a rolling
    /// ball along `spine`, `depth` supports below the blend asked for: each
    /// member of a support pair that is not two solved surfaces, else the
    /// one side [`Self::side`] gives.
    ///
    /// # Errors
    ///
    /// Propagates an evaluator's resource refusal.
    pub(super) fn candidates(
        &'a self,
        surface: &cadmpeg_ir::ids::SurfaceId,
        spine: &cadmpeg_ir::geometry::CurveGeometry,
        vertices: &[cadmpeg_ir::math::Point3],
        depth: usize,
        memo: &RollingMemo<'a, 'ctx>,
    ) -> Result<Option<Vec<super::super::blend_fit::Side<'a, 'ctx>>>, CodecError> {
        use cadmpeg_ir::geometry::SurfaceGeometry;
        if let Some(SurfaceGeometry::Procedural { construction, .. }) =
            self.index.surfaces.get(surface)
        {
            if self.index.solved_support_pair(construction).is_none() {
                if let Some(members) = self.index.pair_members(construction) {
                    let mut sides = Vec::with_capacity(2);
                    for member in members {
                        let Some(side) = self.side(member, spine, vertices, depth, memo)? else {
                            return Ok(None);
                        };
                        sides.push(side);
                    }
                    return Ok(Some(sides));
                }
            }
        }
        Ok(self
            .side(surface, spine, vertices, depth, memo)?
            .map(|side| vec![side]))
    }

    /// The rolling ball of the blend `construction`, when its spine solves
    /// and each support is a solved surface or such a blend.
    fn blend(
        &'a self,
        construction: &cadmpeg_ir::ids::ProceduralSurfaceId,
        vertices: &[cadmpeg_ir::math::Point3],
        depth: usize,
        memo: &RollingMemo<'a, 'ctx>,
    ) -> Result<Option<std::rc::Rc<super::super::blend_fit::BlendGeometry<'a, 'ctx>>>, CodecError>
    {
        use cadmpeg_ir::geometry::blends::BlendRadiusLaw;
        if depth > MAX_BLEND_NESTING {
            return Ok(None);
        }
        let Some((&id, blend)) = self.index.blends.get_key_value(construction) else {
            return Ok(None);
        };
        if let Some(known) = memo.borrow().get(&(id, depth)) {
            return Ok(known.clone());
        }
        let geometry = (|| -> Result<Option<std::rc::Rc<_>>, CodecError> {
            let (Some(spine), BlendRadiusLaw::Constant { signed_radius }) = (
                self.index
                    .nested_spines
                    .get(id)
                    .filter(|spine| spine.solved().is_some()),
                blend.radius(),
            ) else {
                return Ok(None);
            };
            let mut sides = [Vec::new(), Vec::new()];
            for (slot, support) in blend.supports().iter().enumerate() {
                let Some(support) = support else {
                    return Ok(None);
                };
                let Some(candidates) =
                    self.candidates(&support.surface, spine, vertices, depth, memo)?
                else {
                    return Ok(None);
                };
                sides[slot] = candidates;
            }
            Ok(super::super::blend_fit::BlendGeometry::new(
                self.ctx,
                spine,
                sides,
                signed_radius.magnitude().get(),
                self.solved_spines,
            )
            .map(std::rc::Rc::new))
        })()?;
        memo.borrow_mut().insert((id, depth), geometry.clone());
        Ok(geometry)
    }
}

/// The degree, knots, periodicity, poles and weights of the exact rational
/// quadratic NURBS of the full turn of a circle or an ellipse with `center`,
/// `frame`, and `[major, minor]` radii: four quarter arcs over `[0, 2π]`.
type ConicNurbs = (
    u32,
    Vec<f64>,
    bool,
    Vec<cadmpeg_ir::math::Point3>,
    Option<Vec<f64>>,
);

fn conic_full_turn_nurbs(
    center: cadmpeg_ir::math::Point3,
    frame: &cadmpeg_ir::units::OrthonormalFrame3,
    [major_radius, minor_radius]: [f64; 2],
) -> ConicNurbs {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, SQRT_2, TAU};
    let major = *frame.reference().as_raw();
    let minor = *frame.binormal().as_raw();
    let mut poles = Vec::with_capacity(9);
    let mut weights = Vec::with_capacity(9);
    for index in 0_u32..9 {
        let (sin, cos) = (f64::from(index) * FRAC_PI_4).sin_cos();
        let (scale, weight) = if index % 2 == 0 {
            (1.0, 1.0)
        } else {
            (SQRT_2, SQRT_2 / 2.0)
        };
        poles.push(
            center
                .translated(major, scale * major_radius * cos)
                .translated(minor, scale * minor_radius * sin),
        );
        weights.push(weight);
    }
    let mut knots = vec![0.0; 3];
    for quarter in 1..4_u32 {
        knots.extend([f64::from(quarter) * FRAC_PI_2; 2]);
    }
    knots.extend([TAU; 3]);
    (2, knots, true, poles, Some(weights))
}

/// The NURBS patch of the linear sweep of `directrix` along `direction` that
/// spans `vertices` in the sweep direction, one `margin` past each end of
/// them. The patch is exact: each directrix pole sweeps to one degree-1 row,
/// and a circle or ellipse directrix sweeps through its full-turn rational
/// form. Another directrix, or vertices that span no sweep interval, give no
/// patch.
pub(crate) fn linear_sweep_patch(
    directrix: &cadmpeg_ir::geometry::SolvedCurveGeometry,
    direction: cadmpeg_ir::math::Vector3,
    vertices: &[cadmpeg_ir::math::Point3],
    margin: f64,
) -> Option<cadmpeg_ir::geometry::SolvedSurfaceGeometry> {
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::geometry::SolvedCurveGeometry;
    use cadmpeg_ir::math::Point3;
    let length = direction.norm();
    (length > 0.0).then_some(())?;
    let unit = cadmpeg_ir::math::Vector3::new(
        direction.x / length,
        direction.y / length,
        direction.z / length,
    );
    let along = |point: Point3| point.x * unit.x + point.y * unit.y + point.z * unit.z;
    let (degree, knots, periodic, poles, weights): (
        u32,
        Vec<f64>,
        bool,
        Vec<Point3>,
        Option<Vec<f64>>,
    ) = match directrix {
        SolvedCurveGeometry::Nurbs(curve) => (
            curve.degree(),
            curve.knots().as_slice().to_vec(),
            curve.periodic(),
            curve
                .control_points()
                .iter()
                .map(|pole| pole.get())
                .collect(),
            curve
                .weights()
                .map(|weights| weights.iter().map(|weight| weight.get()).collect()),
        ),
        SolvedCurveGeometry::Circle(circle) => {
            let radius = circle.radius().get();
            conic_full_turn_nurbs(circle.center().get(), circle.frame(), [radius; 2])
        }
        SolvedCurveGeometry::Ellipse(ellipse) => conic_full_turn_nurbs(
            ellipse.center().get(),
            ellipse.frame(),
            [ellipse.major_radius().get(), ellipse.minor_radius().get()],
        ),
        _ => return None,
    };
    let (first, last) = vertices
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), point| {
            (lo.min(along(*point)), hi.max(along(*point)))
        });
    let (pole_low, pole_high) = poles
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), point| {
            (lo.min(along(*point)), hi.max(along(*point)))
        });
    let (start, end) = (first - pole_high - margin, last - pole_low + margin);
    (start.is_finite() && end.is_finite() && start < end).then_some(())?;
    let shifted = |point: Point3, distance: f64| {
        Point3::new(
            point.x + unit.x * distance,
            point.y + unit.y * distance,
            point.z + unit.z * distance,
        )
    };
    let rows = poles
        .iter()
        .map(|pole| vec![shifted(*pole, start), shifted(*pole, end)])
        .collect();
    let weight_rows =
        weights.map(|weights| weights.iter().map(|weight| vec![*weight; 2]).collect());
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(degree, knots, periodic),
        NurbsSurfaceAxis::new(1, vec![start, start, end, end], false),
        NurbsSurfaceLanes::new(rows, weight_rows),
        false,
    )
    .ok()
    .map(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs)
}

/// The counts and refusals one boundary derivation pass reports.
#[derive(Debug, Default)]
pub struct DerivedBoundary {
    /// Coedges whose parameter inverse was ambiguous.
    pub ambiguous_pcurve_parameters: usize,
    /// Coedges whose NURBS curve is off its surface.
    pub off_surface_nurbs_pcurves: usize,
    /// The lane-refusal records the passes met, in refusal order.
    pub refusals: Vec<String>,
}

/// Phase full-turn edge ranges and derive the parameter-space curve of every
/// coedge whose face and edge carriers determine one.
///
/// The planar, cylindrical, revolved-circle, spherical, and NURBS passes run in
/// that order. The sink's memo shares the NURBS pass's derivations with the
/// other decodes of the site.
///
/// # Errors
///
/// Propagates the admission refusal and returns [`CodecError::Malformed`] when
/// a minted pcurve identity or derived annotation does not admit.
pub fn derive_boundary_geometry(
    ctx: &DecodeContext<'_>,
    sink: &mut ProjectedSink<'_>,
    admission: &mut dyn super::EdgeAdmission,
    policy: &dyn EmittedProjectionHost,
    scope_role: XtScopeRole,
) -> Result<DerivedBoundary, CodecError> {
    let solves = sink.solves;
    let brep = &mut *sink.brep;
    let annotations = &mut *sink.annotations;
    let mut out = DerivedBoundary::default();
    // Full-turn phasing: carrier replacements and derived field annotations.
    let phased =
        super::phase_full_turn_edge_ranges(&brep.vertices, &brep.points, &brep.curves, &brep.edges);
    if !phased.moved.is_empty() {
        let mut edges = HashMap::default();
        for edge in &mut brep.edges {
            edges.entry(&edge.id).or_insert(&mut edge.carrier);
        }
        for (edge_id, carrier) in phased.moved {
            if let Some(slot) = edges.get_mut(&edge_id) {
                **slot = carrier;
            }
        }
    }
    for edge_id in phased.derived {
        annotations
            .derived(&edge_id, "carrier.param_range")
            .map_err(CodecError::malformed)?;
    }

    // Derived pcurve passes, in the host order.
    let lookup = super::BrepLookup::from_parts(
        &brep.faces,
        &brep.surfaces,
        &brep.loops,
        &brep.edges,
        &brep.curves,
        &brep.points,
        &brep.vertices,
    );
    let planar =
        super::derive_planar_pcurves_with_lookup(&lookup, &brep.coedges, policy, scope_role)?;
    stage_derived_uses(
        &mut brep.pcurves,
        &mut brep.coedges,
        annotations,
        admission,
        planar
            .derived
            .into_iter()
            .map(|(index, pcurve)| (index, pcurve, None))
            .collect(),
    )?;
    let cylindrical = super::derive_cylindrical_pcurves_with_lookup(
        ctx,
        &lookup,
        &brep.coedges,
        policy,
        scope_role,
        "cylinder:",
    )?;
    out.ambiguous_pcurve_parameters += cylindrical.ambiguous_pcurve_parameters;
    out.refusals.extend(cylindrical.refusals);
    brep.approximations.extend(cylindrical.approximations);
    stage_derived_uses(
        &mut brep.pcurves,
        &mut brep.coedges,
        annotations,
        admission,
        cylindrical
            .derived
            .into_iter()
            .map(|(index, pcurve)| (index, pcurve, None))
            .collect(),
    )?;
    let revolved = super::derive_revolved_circle_pcurves_with_lookup(
        &lookup,
        &brep.coedges,
        policy,
        scope_role,
        "revolved-circle:",
    )?;
    stage_derived_uses(
        &mut brep.pcurves,
        &mut brep.coedges,
        annotations,
        admission,
        revolved
            .derived
            .into_iter()
            .map(|(index, pcurve)| (index, pcurve, None))
            .collect(),
    )?;
    let spherical = super::derive_spherical_pcurves_with_lookup(
        ctx,
        &lookup,
        &brep.coedges,
        policy,
        scope_role,
        "sphere:",
    )?;
    stage_derived_uses(
        &mut brep.pcurves,
        &mut brep.coedges,
        annotations,
        admission,
        spherical.derived,
    )?;
    let nurbs = super::derive_nurbs_isoparametric_pcurves_with_lookup(
        ctx,
        solves,
        &lookup,
        &brep.coedges,
        policy,
        scope_role,
        ("nurbs-surface-cache:", "nurbs-isoparametric:"),
    )?;
    drop(lookup);
    out.off_surface_nurbs_pcurves += nurbs.off_surface_nurbs_pcurves;
    out.ambiguous_pcurve_parameters += nurbs.ambiguous_pcurve_parameters;
    brep.approximations.extend(nurbs.approximations);
    out.refusals.extend(nurbs.refusals);
    stage_nurbs_derived(
        &mut brep.pcurves,
        &mut brep.coedges,
        annotations,
        admission,
        nurbs.derived,
    )?;

    Ok(out)
}

/// Stage one derived pass's pcurves and apply their coedge use replacements.
fn stage_derived_uses(
    pcurves: &mut Vec<super::Pcurve>,
    coedges: &mut [cadmpeg_ir::topology::Coedge],
    annotations: &mut AnnotationBuilder,
    hooks: &mut dyn super::EdgeAdmission,
    derived: Vec<(usize, super::Pcurve, Option<[f64; 2]>)>,
) -> Result<(), CodecError> {
    if derived.is_empty() {
        return Ok(());
    }
    let mut uses = Vec::with_capacity(derived.len());
    for (index, pcurve, range) in derived {
        let parameter_range = range.and_then(|range| {
            cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::new(range).ok()
        });
        uses.push(super::stage_derived_pcurve_arenas(
            pcurves,
            annotations,
            hooks,
            index,
            pcurve,
            parameter_range,
        )?);
    }
    for use_ in uses {
        if let Some(coedge) = coedges.get_mut(use_.coedge) {
            coedge.pcurves.extend(use_.uses);
        }
    }
    Ok(())
}

/// Stage the NURBS-isoparametric pass's pcurves and apply their use replacements.
fn stage_nurbs_derived(
    pcurves: &mut Vec<super::Pcurve>,
    coedges: &mut [cadmpeg_ir::topology::Coedge],
    annotations: &mut AnnotationBuilder,
    hooks: &mut dyn super::EdgeAdmission,
    derived: Vec<super::DerivedNurbsPcurve>,
) -> Result<(), CodecError> {
    if derived.is_empty() {
        return Ok(());
    }
    let mut uses = Vec::with_capacity(derived.len());
    for record in derived {
        let pcurve = record.pcurve;
        let parameter_range = (pcurve.parameter_range())
            .map(|range| {
                cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::new(range.get())
            })
            .transpose()
            .map_err(CodecError::malformed)?;
        uses.push(super::stage_derived_pcurve_arenas(
            pcurves,
            annotations,
            hooks,
            record.coedge,
            pcurve,
            parameter_range,
        )?);
    }
    for use_ in uses {
        if let Some(coedge) = coedges.get_mut(use_.coedge) {
            coedge.pcurves = use_.uses;
        }
    }
    Ok(())
}

/// Clear each intersection support-side pcurve whose endpoint images miss
/// the solved cache of its curve, by the procedural support contract of
/// the IR, and return the number of cleared sides.
///
/// # Errors
///
/// Propagates the evaluation session's resource refusals.
pub fn clear_off_contract_support_pcurves(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
) -> Result<usize, CodecError> {
    clear_off_contract_support_pcurves_with_solves(ctx, ir, None)
}

/// [`clear_off_contract_support_pcurves`], sharing cross-state memos and worker
/// concurrency budget through `solves`.
///
/// # Errors
///
/// Propagates the evaluation session's resource refusals.
pub fn clear_off_contract_support_pcurves_with_solves(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    solves: Option<&ReplaySolves>,
) -> Result<usize, CodecError> {
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;

    let failing = {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        let mut owners = HashMap::default();
        for curve in &ir.geometry.curves {
            if let Some(construction) = curve.geometry.procedural_construction() {
                owners
                    .entry(construction)
                    .and_modify(|owner| *owner = None)
                    .or_insert(Some(curve));
            }
        }
        let mut failing = Vec::new();
        let mut misses = Vec::new();
        for (slot, procedural) in ir.geometry.procedural_curves.iter().enumerate() {
            let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
            else {
                continue;
            };
            let Some(owner) = owners.get(&procedural.id).copied().flatten() else {
                continue;
            };
            let tolerance = procedural
                .cache_fit_tolerance()
                .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get);
            let key = solves.and_then(|solves| {
                SupportEndpointKey::from_inputs(solves, &index, owner, context, tolerance)
            });
            if let (Some(solves), Some(key)) = (solves, key) {
                if let Some(mask) = solves.cached_support_endpoint_check(ctx, &key) {
                    let mut sides = Vec::new();
                    if mask & 1 != 0 {
                        sides.push(0);
                    }
                    if mask & 2 != 0 {
                        sides.push(1);
                    }
                    if !sides.is_empty() {
                        failing.push((slot, sides));
                    }
                    continue;
                }
            }
            misses.push((slot, owner, context, tolerance, key));
        }
        if !misses.is_empty() {
            let miss_results = ordered_fits(
                ctx,
                solves,
                &misses,
                |ctx, &(slot, owner, context, tolerance, key)| {
                    let run = || {
                        cadmpeg_ir::validate::geometry_consistency::cache_support_endpoint_failures(
                            ctx, &index, owner, context, tolerance,
                        )
                    };
                    let sides = if let Some(solves) = solves {
                        let sides = run()?;
                        if sides.iter().all(|&side| side < 2) {
                            let mask = sides.iter().fold(0_u8, |mask, &side| mask | (1_u8 << side));
                            solves.record_support_endpoint_check(ctx, key, mask);
                        }
                        sides
                    } else {
                        run()?
                    };
                    Ok((!sides.is_empty()).then_some((slot, sides)))
                },
            )?;
            failing.extend(miss_results.into_iter().flatten());
        }
        failing
    };
    let mut cleared = 0;
    for (slot, sides) in failing {
        cleared += sides.len();
        ir.geometry.procedural_curves[slot].edit_definition(|definition| {
            if let ProceduralCurveDefinition::Intersection { context, .. } = definition {
                for side in &sides {
                    context.set_unmapped_pcurve(*side, None);
                }
            }
        });
    }
    Ok(cleared)
}

/// Sort one staged B-rep's arenas by entity identity.
pub fn sort_brep(brep: &mut ProjectedBrep) {
    brep.bodies.sort_by(|a, b| a.id.cmp(&b.id));
    brep.regions.sort_by(|a, b| a.id.cmp(&b.id));
    brep.shells.sort_by(|a, b| a.id.cmp(&b.id));
    brep.faces.sort_by(|a, b| a.id.cmp(&b.id));
    brep.loops.sort_by(|a, b| a.id.cmp(&b.id));
    brep.coedges.sort_by(|a, b| a.id.cmp(&b.id));
    brep.edges.sort_by(|a, b| a.id.cmp(&b.id));
    brep.vertices.sort_by(|a, b| a.id.cmp(&b.id));
    brep.points.sort_by(|a, b| a.id.cmp(&b.id));
    brep.surfaces.sort_by(|a, b| a.id.cmp(&b.id));
    brep.procedural_surfaces.sort_by(|a, b| a.id.cmp(&b.id));
    brep.curves.sort_by(|a, b| a.id.cmp(&b.id));
    brep.procedural_curves.sort_by(|a, b| a.id.cmp(&b.id));
    brep.pcurves.sort_by(|a, b| a.id.cmp(&b.id));
}

/// What [`complete_boundaries`] completed and derived.
#[derive(Debug)]
pub struct BoundaryCompletion {
    /// The surface-intersection charts refined onto their supports.
    pub refined: usize,
    /// The blend surface caches and what their completion states.
    pub blends: BlendCaches,
    /// The surface-parameter curves that carry a fitted cubic cache.
    pub fitted: usize,
    /// The derived boundary pcurves and their refusals.
    pub derived: DerivedBoundary,
    /// The approximations of the derived carriers.
    pub approximations: Vec<super::ApproximationEvent>,
}

/// Completes the solved caches of a decoded transmit and derives its
/// neutral boundary (`sldprt.md` §6, §7): the refined intersection charts,
/// the blend and surface-parameter curve caches, the seams of complete
/// cylindrical and spherical faces, and the boundary pcurves. A coedge that
/// holds a FIN pcurve keeps only that pcurve: a FIN states one curve.
///
/// # Errors
///
/// Propagates the budget refusal and the derived-identity refusals, after
/// the model holds every arena again.
pub fn complete_boundaries(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    decode: &mut crate::xt::XtDecode,
    policy: &dyn EmittedProjectionHost,
    stream: &cadmpeg_ir::StreamName,
    admission: &mut dyn super::EdgeAdmission,
) -> Result<BoundaryCompletion, CodecError> {
    use std::mem::take;

    let model = &mut decode.ir.geometry;
    let mut brep = ProjectedBrep {
        bodies: take(&mut model.bodies),
        regions: take(&mut model.regions),
        shells: take(&mut model.shells),
        faces: take(&mut model.faces),
        surfaces: take(&mut model.surfaces),
        loops: take(&mut model.loops),
        coedges: take(&mut model.coedges),
        edges: take(&mut model.edges),
        curves: take(&mut model.curves),
        points: take(&mut model.points),
        vertices: take(&mut model.vertices),
        pcurves: take(&mut model.pcurves),
        procedural_curves: take(&mut model.procedural_curves),
        procedural_surfaces: take(&mut model.procedural_surfaces),
        bounded_charts: take(&mut decode.bounded_charts),
        ..ProjectedBrep::default()
    };
    let stored_spines = stored_spine_charts(&brep);
    let refined = refine_intersection_charts(ctx, solves, &mut brep).and_then(|refined| {
        restate_refined_chart_edges(ctx, solves, &mut brep, &refined, &decode.chart_edges)?;
        Ok(refined.len())
    });
    let blends = complete_blend_surface_caches(ctx, solves, &mut brep, &stored_spines);
    let fitted = complete_parametric_curve_caches(ctx, solves, &mut brep);
    let mut annotations = AnnotationBuilder::resume(take(&mut decode.annotations));
    let held: std::collections::BTreeMap<_, _> = brep
        .coedges
        .iter()
        .filter(|coedge| !coedge.pcurves.is_empty())
        .map(|coedge| (coedge.id.clone(), coedge.pcurves.len()))
        .collect();
    let seams = synthesize_seams(ctx, &mut brep, &mut annotations, policy, stream, admission);
    let derived = derive_boundary_geometry(
        ctx,
        &mut ProjectedSink {
            brep: &mut brep,
            annotations: &mut annotations,
            solves,
        },
        admission,
        policy,
        XtScopeRole::Stream(0),
    );
    keep_stream_pcurve_uses(&mut brep, &held);
    let aligned = align_periodic_loop_pcurves(ctx, &mut brep, &held, solves);
    sort_brep(&mut brep);
    let model = &mut decode.ir.geometry;
    model.bodies = brep.bodies;
    model.regions = brep.regions;
    model.shells = brep.shells;
    model.faces = brep.faces;
    model.surfaces = brep.surfaces;
    model.loops = brep.loops;
    model.coedges = brep.coedges;
    model.edges = brep.edges;
    model.curves = brep.curves;
    model.points = brep.points;
    model.vertices = brep.vertices;
    model.pcurves = brep.pcurves;
    model.procedural_curves = brep.procedural_curves;
    model.procedural_surfaces = brep.procedural_surfaces;
    decode.annotations = annotations.build();
    seams?;
    aligned?;
    let fitted = fitted?;
    let refined = refined?;
    let blends = blends?;
    let derived = derived?;
    crate::xt::driver::complete_blend_boundaries(ctx, decode)?;
    Ok(BoundaryCompletion {
        refined,
        blends,
        fitted,
        derived,
        approximations: brep.approximations,
    })
}

/// Moves each pcurve of a loop on a periodic surface by whole periods so
/// that it starts where the pcurve of the coedge before it ends. A pcurve
/// that one coedge alone uses moves; the chain starts at a line pcurve, which
/// states the parameters of its edge, where the loop holds one. The use
/// interval of a FIN pcurve, which a coedge in `fin_uses` holds, runs in the
/// coedge's direction; any other interval runs in the edge's direction.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
pub(super) fn align_periodic_loop_pcurves(
    ctx: &DecodeContext<'_>,
    brep: &mut ProjectedBrep,
    fin_uses: &std::collections::BTreeMap<cadmpeg_ir::ids::CoedgeId, usize>,
    solves: Option<&ReplaySolves>,
) -> Result<(), CodecError> {
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
    use cadmpeg_ir::topology::{LoopBoundary, Sense};
    const TURN: f64 = std::f64::consts::TAU;
    let periods: HashMap<_, _> = brep
        .surfaces
        .iter()
        .filter_map(|surface| {
            let periods = match surface.geometry.solved()? {
                SolvedSurfaceGeometry::Torus(_) => [Some(TURN), Some(TURN)],
                SolvedSurfaceGeometry::Cylinder(_)
                | SolvedSurfaceGeometry::Cone(_)
                | SolvedSurfaceGeometry::Sphere(_) => [Some(TURN), None],
                _ => return None,
            };
            Some((surface.id.clone(), periods))
        })
        .collect();
    let mut uses: HashMap<_, usize> = HashMap::default();
    for coedge in &brep.coedges {
        for used in &coedge.pcurves {
            *uses.entry(used.pcurve.clone()).or_default() += 1;
        }
    }
    let faces: HashMap<_, _> = brep.faces.iter().map(|face| (&face.id, face)).collect();
    let coedges: HashMap<_, _> = brep
        .coedges
        .iter()
        .map(|coedge| (&coedge.id, coedge))
        .collect();
    let edges: HashMap<_, _> = brep.edges.iter().map(|edge| (&edge.id, edge)).collect();
    let pcurves: HashMap<_, _> = brep
        .pcurves
        .iter()
        .enumerate()
        .map(|(slot, pcurve)| (&pcurve.id, slot))
        .collect();
    let mut periodic_loops = Vec::new();
    for lp in &brep.loops {
        let LoopBoundary::Ring(ring) = &lp.boundary else {
            continue;
        };
        let Some(&period) = faces
            .get(&lp.face)
            .and_then(|face| periods.get(&face.surface))
        else {
            continue;
        };
        periodic_loops.push((ring, period));
    }
    let align_loop = |ctx: &DecodeContext<'_>,
                      &(ring, period): &(&cadmpeg_ir::topology::LoopRing, [Option<f64>; 2])|
     -> Result<Vec<(usize, [f64; 2])>, CodecError> {
        // Each coedge's pcurve slot, whether it is a line, and its ends in
        // the coedge's direction.
        let mut chain = Vec::new();
        for coedge in ring.coedges() {
            let Some(coedge) = coedges.get(coedge) else {
                chain.push(None);
                continue;
            };
            let [used] = coedge.pcurves.as_slice() else {
                chain.push(None);
                continue;
            };
            let Some(&slot) = pcurves.get(&used.pcurve) else {
                chain.push(None);
                continue;
            };
            let pcurve = &brep.pcurves[slot];
            let coedge_directed =
                used.parameter_range.is_some() && fin_uses.contains_key(&coedge.id);
            let range = used
                .parameter_range
                .map(cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::endpoints)
                .or_else(|| {
                    pcurve
                        .parameter_range()
                        .map(cadmpeg_ir::units::FiniteVector::get)
                })
                .or_else(|| crate::xt::carrier::pcurves::pcurve_parameter_range(&pcurve.geometry))
                .or_else(|| {
                    edges
                        .get(&coedge.edge)?
                        .param_range()
                        .map(cadmpeg_ir::units::FiniteVector::get)
                });
            let Some(range) = range else {
                chain.push(None);
                continue;
            };
            let mut ends = [None, None];
            for (end, parameter) in range.into_iter().enumerate() {
                ends[end] = super::super::evaluate::pcurve_uv(ctx, &pcurve.geometry, parameter)?
                    .map(cadmpeg_ir::units::FinitePoint2::get);
            }
            let [Some(mut start), Some(mut end)] = ends else {
                chain.push(None);
                continue;
            };
            if coedge.sense == Sense::Reversed && !coedge_directed {
                std::mem::swap(&mut start, &mut end);
            }
            let movable = uses.get(&used.pcurve) == Some(&1);
            let line = matches!(pcurve.geometry, PcurveGeometry::Line(_));
            chain.push(Some((slot, movable, line, start, end)));
        }
        let count = chain.len();
        let anchor = chain
            .iter()
            .position(|link| matches!(link, Some((_, _, true, ..))))
            .or_else(|| chain.iter().position(Option::is_some));
        let Some(anchor) = anchor else {
            return Ok(Vec::new());
        };
        let whole_periods = |from: cadmpeg_ir::math::Point2, to: cadmpeg_ir::math::Point2| {
            let mut shift = [0.0, 0.0];
            for (axis, (gap, period)) in [to.u - from.u, to.v - from.v]
                .into_iter()
                .zip(period)
                .enumerate()
            {
                let Some(period) = period else {
                    continue;
                };
                let turns = (gap / period).round();
                if turns != 0.0 && (gap - turns * period).abs() < period / 4.0 {
                    shift[axis] = turns * period;
                }
            }
            shift
        };
        let moved = |point: cadmpeg_ir::math::Point2, shift: [f64; 2]| {
            cadmpeg_ir::math::Point2::new(point.u + shift[0], point.v + shift[1])
        };
        // Forward from the anchor, each pcurve starts where the one before it
        // ends; backward from the anchor, each ends where the next starts.
        let mut loop_shifts = Vec::new();
        let mut placed = vec![false; chain.len()];
        placed[anchor] = true;
        let mut previous = chain[anchor].map(|(_, _, _, _, end)| end);
        for step in 1..count {
            let at = (anchor + step) % count;
            let (Some((slot, movable, _, start, end)), Some(before)) = (chain[at], previous) else {
                previous = chain[at].map(|(_, _, _, _, end)| end);
                continue;
            };
            placed[at] = true;
            let shift = if movable {
                whole_periods(start, before)
            } else {
                [0.0, 0.0]
            };
            if shift != [0.0, 0.0] {
                loop_shifts.push((slot, shift));
            }
            previous = Some(moved(end, shift));
        }
        let mut next = chain[anchor].map(|(_, _, _, start, _)| start);
        for step in 1..count {
            let at = (anchor + count - step) % count;
            if placed[at] {
                break;
            }
            let (Some((slot, movable, _, start, end)), Some(after)) = (chain[at], next) else {
                break;
            };
            let shift = if movable {
                whole_periods(end, after)
            } else {
                [0.0, 0.0]
            };
            if shift != [0.0, 0.0] {
                loop_shifts.push((slot, shift));
            }
            next = Some(moved(start, shift));
        }
        Ok(loop_shifts)
    };
    let loop_shifts = if periodic_loops.len() >= 16 {
        ordered_fits(ctx, solves, &periodic_loops, align_loop)?
    } else {
        periodic_loops
            .iter()
            .map(|item| align_loop(ctx, item))
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut shifts: HashMap<usize, [f64; 2]> = HashMap::default();
    for entries in loop_shifts {
        for (slot, shift) in entries {
            shifts.insert(slot, shift);
        }
    }
    for (slot, [du, dv]) in shifts {
        let geometry = &mut brep.pcurves[slot].geometry;
        let moved = match geometry {
            PcurveGeometry::Nurbs { nurbs } => {
                let mut nurbs = nurbs.clone();
                nurbs
                    .try_map_control_points_in_place(|point| {
                        cadmpeg_ir::units::FinitePoint2::new(cadmpeg_ir::math::Point2::new(
                            point.get().u + du,
                            point.get().v + dv,
                        ))
                        .ok_or(())
                    })
                    .ok()
                    .map(|()| PcurveGeometry::Nurbs { nurbs })
            }
            PcurveGeometry::Line(line) => {
                cadmpeg_ir::units::FinitePoint2::new(cadmpeg_ir::math::Point2::new(
                    line.origin().get().u + du,
                    line.origin().get().v + dv,
                ))
                .map(|origin| PcurveGeometry::Line(LinePcurve::new(origin, *line.direction())))
            }
            _ => None,
        };
        if let Some(moved) = moved {
            *geometry = moved;
        }
    }
    Ok(())
}

/// Removes the pcurve uses the boundary derivation adds to a coedge that
/// already holds the stream's FIN pcurve, and the derived pcurves no use
/// names after that.
fn keep_stream_pcurve_uses(
    brep: &mut ProjectedBrep,
    held: &std::collections::BTreeMap<cadmpeg_ir::ids::CoedgeId, usize>,
) {
    let mut dropped = std::collections::BTreeSet::new();
    for coedge in &mut brep.coedges {
        if let Some(&count) = held.get(&coedge.id) {
            if coedge.pcurves.len() > count {
                dropped.extend(coedge.pcurves.drain(count..).map(|used| used.pcurve));
            }
        }
    }
    if dropped.is_empty() {
        return;
    }
    let used: std::collections::BTreeSet<_> = brep
        .coedges
        .iter()
        .flat_map(|coedge| coedge.pcurves.iter().map(|used| used.pcurve.clone()))
        .collect();
    brep.pcurves
        .retain(|pcurve| !dropped.contains(&pcurve.id) || used.contains(&pcurve.id));
}

/// Closes each complete cylindrical face with its derived seam, then derives
/// the seams of sphere faces over that result.
fn synthesize_seams(
    ctx: &DecodeContext<'_>,
    brep: &mut ProjectedBrep,
    annotations: &mut AnnotationBuilder,
    policy: &dyn EmittedProjectionHost,
    stream: &cadmpeg_ir::StreamName,
    admission: &mut dyn super::EdgeAdmission,
) -> Result<(), CodecError> {
    use super::seams::{
        apply_seam_rewrites, apply_seam_steps, synthesize_cylinder_seams, synthesize_sphere_seams,
        CylinderSeamInputs, SphereSeamInputs,
    };
    use super::BrepArenas;

    let stream = cadmpeg_ir::annotations::StreamHandle::new(stream.clone());
    let cylinders = synthesize_cylinder_seams(
        ctx,
        BrepArenas::of(brep),
        CylinderSeamInputs {
            policy,
            scope_role: XtScopeRole::Stream(0),
            key_prefix: "seam:",
            label: "derived_periodic_seam",
            loop_operation: "bind Parasolid cylinder seam loop",
        },
    )?
    .steps;
    let rewrites = apply_seam_steps(
        &mut ProjectedSink {
            brep,
            annotations,
            solves: None,
        },
        &stream,
        admission,
        cylinders,
    )?;
    apply_seam_rewrites(brep, rewrites)?;
    let spheres = synthesize_sphere_seams(
        BrepArenas::of(brep),
        SphereSeamInputs {
            policy,
            scope_role: XtScopeRole::Stream(0),
            edge_key_prefix: "sphere-seam:",
            face_key_prefix: "sphere-seam-face:",
            label: "derived_sphere_seam",
        },
    )?
    .steps;
    let rewrites = apply_seam_steps(
        &mut ProjectedSink {
            brep,
            annotations,
            solves: None,
        },
        &stream,
        admission,
        spheres,
    )?;
    apply_seam_rewrites(brep, rewrites)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xt::emitted::replay_solves::StateBaseline;
    use cadmpeg_core::decode::{DecodeArena, DecodeDepth, DecodePolicy, ResourceLimits};
    use std::sync::{Arc, Mutex};

    #[test]
    fn an_unsolved_blend_states_why_neither_solve_gives_a_cache() {
        let issue = BlendCacheIssue::Unsolved {
            face: cadmpeg_ir::ids::FaceId::mint("test:model:face#1").unwrap(),
            radius: 2.0,
            why: BlendUnsolved::RollingFit {
                sections: Box::new(BlendUnsolved::NoCache),
                rolling: "the spine is a point".to_owned(),
            },
        };
        assert_eq!(
            issue.to_string(),
            "test:model:face#1: the rolling-ball blend of radius 2 mm has no solved cache and \
             keeps its construction alone; section solve: no section solve converges; \
             rolling-ball fit: the spine is a point"
        );
    }

    #[test]
    fn ordered_fits_at_positive_step_preserves_serial_charge_and_refusal_order_with_interleaved_hits(
    ) {
        let baseline = Arc::new(StateBaseline::for_test(&[(10, 0), (20, 1)]));
        let solves = ReplaySolves::default();
        let arena = DecodeArena::new();
        let key_of = |slot: u64| {
            let mut key = CompactInputKey::default();
            key.add([slot].into_iter()).unwrap();
            key
        };

        // Warm slot 1 (middle item) at step 0 so step 1 sees [miss, hit, miss].
        let warm_ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        let warm = solves.at_mark(&baseline, 10);
        let warm_state = warm.version().unwrap();
        warm_state
            .chart(&warm_ctx, Some(key_of(1)), || {
                warm_ctx.charge_entities(1, "chart-1")?;
                Ok(None)
            })
            .unwrap();
        warm_state
            .face(&warm_ctx, Some(key_of(1)), || {
                warm_ctx.charge_entities(1, "face-1")?;
                Ok((None, Vec::new()))
            })
            .unwrap();

        let tight = DecodePolicy {
            limits: ResourceLimits {
                max_entities: 2,
                ..ResourceLimits::default()
            },
        };
        let replay = solves.at_mark(&baseline, 20);
        let state = replay.version().unwrap();

        // Chart lane: slot 0 (miss, charges 1) -> slot 1 (hit, charges 1) -> slot 2 (miss, refuses).
        let chart_ctx = DecodeContext::new(&arena, &tight, DecodeDepth::Design);
        let chart_calls = Mutex::new(Vec::new());
        let Err(chart_err) =
            ordered_fits(&chart_ctx, Some(&replay), &[0u64, 1, 2], |ctx, &slot| {
                state.chart(ctx, Some(key_of(slot)), || {
                    chart_calls.lock().unwrap().push(slot);
                    let op = match slot {
                        0 => "chart-0",
                        1 => "chart-1",
                        _ => "chart-2",
                    };
                    ctx.charge_entities(1, op)?;
                    Ok(None)
                })
            })
        else {
            panic!("expected resource limit refusal");
        };
        let CodecError::ResourceLimit(chart_limit) = chart_err else {
            panic!("expected resource limit refusal");
        };
        assert_eq!(chart_limit.operation, "chart-2");
        assert!(chart_calls.lock().unwrap().contains(&0));

        // Slot 0 was committed to the memo and slot 1 remains a memo hit.
        // Under parallel `fork_each`, slot 2 may speculatively draw a shared
        // pool token before slot 1 (populating the memo or forcing slot 1's
        // speculative fork to fall through `accept_trace`), while `commit_fork`
        // still enforces exact serial charge and refusal order (`chart-2`).
        let check_ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        let slot0_calls = std::cell::Cell::new(0);
        state
            .chart(&check_ctx, Some(key_of(0)), || {
                slot0_calls.set(slot0_calls.get() + 1);
                Ok(None)
            })
            .unwrap();
        assert_eq!(slot0_calls.get(), 0);
        let slot1_calls = std::cell::Cell::new(0);
        state
            .chart(&check_ctx, Some(key_of(1)), || {
                slot1_calls.set(slot1_calls.get() + 1);
                Ok(None)
            })
            .unwrap();
        assert_eq!(slot1_calls.get(), 0);

        // Face lane: slot 0 (miss, charges 1) -> slot 1 (hit, charges 1) -> slot 2 (miss, refuses).
        let face_ctx = DecodeContext::new(&arena, &tight, DecodeDepth::Design);
        let face_calls = Mutex::new(Vec::new());
        let Err(face_err) = ordered_fits(&face_ctx, Some(&replay), &[0u64, 1, 2], |ctx, &slot| {
            state.face(ctx, Some(key_of(slot)), || {
                face_calls.lock().unwrap().push(slot);
                let op = match slot {
                    0 => "face-0",
                    1 => "face-1",
                    _ => "face-2",
                };
                ctx.charge_entities(1, op)?;
                Ok((None, Vec::new()))
            })
        }) else {
            panic!("expected resource limit refusal");
        };
        let CodecError::ResourceLimit(face_limit) = face_err else {
            panic!("expected resource limit refusal");
        };
        assert_eq!(face_limit.operation, "face-2");
        assert!(face_calls.lock().unwrap().contains(&0));
    }
}

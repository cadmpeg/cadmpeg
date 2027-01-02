// SPDX-License-Identifier: Apache-2.0
//! The neutral per-site material and preparation the projected site starts
//! from.

type HashMap<K, V> = std::collections::HashMap<K, V, cadmpeg_ir::identity_hash::FastBuildHasher>;
type HashSet<T> = std::collections::HashSet<T, cadmpeg_ir::identity_hash::FastBuildHasher>;

use super::super::evaluate::finite;
use crate::xt::carrier::blend::rail_inputs::{face_coedges, walk_corner_points, walk_corners};
use cadmpeg_core::collections::insert_consistent_option;
use cadmpeg_core::decode::{DecodeArena, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::decode;
use cadmpeg_ir::geometry::legacy_cache::cache_fit_tolerances;

use super::section_order::{DirectedUses, UseSources};
use super::{EmittedProjectionHost, ProjectedBrep, ProjectedSink};
use crate::xt::carrier::blend::swap_blend_supports;
use crate::xt::emitted::blend_fit::FacePoints;
use crate::xt::emitted::blend_surface::ProjectedSpine;
use crate::xt::emitted::replay_solves::{
    CompactInputKey, EdgeSpan, KeySink, ReplaySolves, SurfaceDigestScope,
};
use crate::xt::identity::XtScopeRole;
use cadmpeg_ir::annotations::{AnnotationBuilder, AnnotationKey};
use cadmpeg_ir::eval::foot::{self, FootAxis, FootJet, FootSearch};
use cadmpeg_ir::geometry::periods::{lifted, LoopWalk};
use cadmpeg_ir::topology::owners::surfaces_of_loops;

fn solve_restate_batch<C: Sync, V: Send, R: Send>(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    candidates: &[C],
    (build_key, lookup): (
        impl Fn(&C, &mut CompactInputKey) -> Option<()>,
        impl Fn(&ReplaySolves, &DecodeContext<'_>, &CompactInputKey) -> Option<V>,
    ),
    solve_cached: impl Fn(
            &ReplaySolves,
            &DecodeContext<'_>,
            Option<CompactInputKey>,
            &dyn Fn() -> Result<V, CodecError>,
        ) -> Result<V, CodecError>
        + Sync,
    solve_direct: impl Fn(&DecodeContext<'_>, &C) -> Result<V, CodecError> + Sync,
    finish: impl Fn(&C, V) -> R + Sync,
) -> Result<Vec<Option<R>>, CodecError> {
    let Some(solves) = solves else {
        return super::ordered_on_workers(ctx, None, MAX_FIT_WORKERS, candidates, |ctx, item| {
            Ok(Some(finish(item, solve_direct(ctx, item)?)))
        });
    };
    let mut results: Vec<Option<R>> = (0..candidates.len()).map(|_| None).collect();
    let mut misses = Vec::new();
    let mut scratch_key = CompactInputKey::default();
    for (slot, item) in candidates.iter().enumerate() {
        scratch_key.clear();
        let keyed = build_key(item, &mut scratch_key).is_some();
        if keyed {
            if let Some(value) = lookup(solves, ctx, &scratch_key) {
                results[slot] = Some(finish(item, value));
                continue;
            }
        }
        misses.push((slot, item, keyed.then_some(scratch_key)));
    }
    let solved_misses = super::ordered_on_workers(
        ctx,
        Some(solves),
        MAX_FIT_WORKERS,
        &misses,
        |ctx, &(slot, item, key)| {
            let run = || solve_direct(ctx, item);
            let value = match key {
                Some(key) => solve_cached(solves, ctx, Some(key), &run)?,
                None => run()?,
            };
            Ok::<_, CodecError>((slot, finish(item, value)))
        },
    )?;
    for (slot, value) in solved_misses {
        results[slot] = Some(value);
    }
    Ok(results)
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
    let supports = parametric_curve_supports(brep);
    let constructions: HashMap<_, _> = brep
        .procedural_curves
        .iter()
        .map(|procedural| (&procedural.id, procedural.definition()))
        .collect();
    let mut fitted = 0;
    let mut ends = Vec::new();
    let mut inputs = Vec::new();
    let mut slots = Vec::new();
    for (position, curve) in brep.curves.iter().enumerate() {
        let CurveGeometry::Procedural {
            construction,
            cache: None,
        } = &curve.geometry
        else {
            continue;
        };
        let Some(ProceduralCurveDefinition::SurfaceCurve {
            family: SurfaceCurveFamily::Parametric { context, .. },
            ..
        }) = constructions.get(construction)
        else {
            continue;
        };
        let side = &context.sides()[0];
        let (Some(support), Some(pcurve)) = (
            side.surface
                .as_ref()
                .and_then(|surface| supports.get(surface).copied()),
            side.pcurve.as_ref(),
        ) else {
            continue;
        };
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
        slots.push(position);
    }
    let fits = super::ordered_on_workers(
        ctx,
        solves,
        MAX_FIT_WORKERS,
        &inputs,
        |ctx, &(support, pcurve, range, breaks)| {
            ReplaySolves::fit_surface_curve(solves, ctx, support, pcurve, range, breaks)
        },
    )?;
    for (position, fit) in slots.into_iter().zip(fits) {
        let curve = &mut brep.curves[position];
        if let (CurveGeometry::Procedural { cache, .. }, Some(nurbs)) = (&mut curve.geometry, fit) {
            let poles = nurbs.control_points();
            if let (Some(first), Some(last)) = (poles.first(), poles.last()) {
                ends.push((curve.id.clone(), first.get(), last.get()));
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

/// The support that each surface is for the parameter-space curves on it. A
/// linear sweep states no bounds along its direction, so it has no solved form
/// but still has a point at each parameter pair.
fn parametric_curve_supports(
    brep: &ProjectedBrep,
) -> HashMap<&cadmpeg_ir::ids::SurfaceId, super::super::carrier::Support<'_>> {
    use super::super::carrier::Support;
    use cadmpeg_ir::geometry::{
        procedural_surfaces::ProceduralSurfaceDefinition, CurveGeometry, SurfaceGeometry,
    };
    let sweeps: HashMap<_, _> = brep
        .procedural_surfaces
        .iter()
        .filter_map(|procedural| match procedural.definition() {
            ProceduralSurfaceDefinition::LinearSweep(sweep) => Some((&procedural.id, sweep)),
            _ => None,
        })
        .collect();
    let curves: HashMap<_, _> = if sweeps.is_empty() {
        HashMap::default()
    } else {
        brep.curves
            .iter()
            .map(|curve| (&curve.id, &curve.geometry))
            .collect()
    };
    brep.surfaces
        .iter()
        .map(|surface| {
            let sweep = match &surface.geometry {
                SurfaceGeometry::Procedural {
                    construction,
                    cache: None,
                } => sweeps.get(construction).and_then(|sweep| {
                    Some(Support::LinearSweep {
                        directrix: match curves.get(sweep.directrix())? {
                            CurveGeometry::Solved(section) => section,
                            // The cache of a construction only approximates it.
                            CurveGeometry::Procedural { .. } => return None,
                        },
                        direction: sweep.direction().get(),
                    })
                }),
                _ => None,
            };
            (
                &surface.id,
                sweep.unwrap_or(Support::Surface(&surface.geometry)),
            )
        })
        .collect()
}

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

// resource-cap: MAX_FIT_WORKERS = N
const MAX_FIT_WORKERS: usize = 16;

/// Refine every degree-one surface-intersection chart, and every copy of one
/// in [`ProjectedBrep::bounded_charts`], onto the exact intersection of its two
/// supports. A refinement replaces the chart when its ends and chord error lie
/// within the chart's stored fit tolerance and no stored point that an edge
/// runs over is farther than [`REFINED_CHORD_LIMIT_MM`] from it. Where the whole
/// chart doesn't refine, or misses a stored point, the stretch that edges run
/// over refines alone and the rest stays as stored: a chart can run on past the
/// end of a support, where no intersection is. The chart's
/// parameterization is unchanged. Its construction states the larger of the
/// refined chord error and the distance of such a point, at least the linear
/// resolution, as the cache's fit tolerance. Returns each refined curve and
/// that tolerance. `solves` shares the refinements with the other decodes of the site.
///
/// # Errors
///
/// Propagates the evaluator's refusal.
pub fn refine_intersection_charts(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    brep: &mut ProjectedBrep,
) -> Result<Vec<(cadmpeg_ir::ids::CurveId, f64)>, CodecError> {
    use super::super::chart_refine::{Support, REFINED_CHORD_LIMIT_MM, REFINED_CHORD_TOLERANCE_MM};
    use cadmpeg_ir::geometry::{
        blends::BlendRadiusLaw, procedural_curves::ProceduralCurveDefinition, CurveGeometry,
        SolvedCurveGeometry, SurfaceGeometry,
    };

    #[derive(Clone, Copy)]
    enum Side<'a> {
        Surface(&'a SurfaceGeometry),
        Offset {
            base: &'a SurfaceGeometry,
            distance: f64,
        },
        Ball(&'a cadmpeg_ir::ids::ProceduralSurfaceId),
    }

    let swept = swept_support_patches(brep);
    let rolling_index = RollingIndex::new(brep).with_swept_patches(&swept);
    let side_of = |surface: &cadmpeg_ir::ids::SurfaceId| -> Option<Side<'_>> {
        let geometry = *rolling_index.surfaces.get(surface)?;
        let SurfaceGeometry::Procedural { construction, .. } = geometry else {
            return Some(Side::Surface(geometry));
        };
        let Some((&id, blend)) = rolling_index.blends.get_key_value(construction) else {
            let (base, distance) = rolling_index.offset_lineage(surface)?;
            return Some(Side::Offset { base, distance });
        };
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
    // The support of the ball `construction` that the chart side `other` is.
    // The chart then runs along the ball's contact on that support. Where the
    // support is itself a blend, the two pipes are tangent along that contact,
    // so their intersection does not place it.
    let touched_support =
        |construction: &cadmpeg_ir::ids::ProceduralSurfaceId, other: Side<'_>| -> Option<usize> {
            rolling_index
                .blends
                .get(construction)?
                .supports()
                .iter()
                .position(|support| {
                    let Some(support) = support.as_ref().map(|support| &support.surface) else {
                        return false;
                    };
                    let geometry = rolling_index.surfaces.get(support).copied();
                    match other {
                        Side::Surface(other) => geometry == Some(other),
                        Side::Offset { base, distance } => {
                            rolling_index.offset_lineage(support) == Some((base, distance))
                        }
                        Side::Ball(other) => matches!(
                            geometry,
                            Some(SurfaceGeometry::Procedural { construction, .. })
                                if construction == other
                        ),
                    }
                })
        };
    let mut uses: HashMap<_, Option<[f64; 2]>> = HashMap::default();
    for edge in &brep.edges {
        let Some(curve) = edge.curve() else {
            continue;
        };
        let range = edge
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get)
            .map(|[start, end]| [start.min(end), start.max(end)]);
        uses.entry(curve)
            .and_modify(|used| {
                *used = used
                    .zip(range)
                    .map(|(used, range)| [used[0].min(range[0]), used[1].max(range[1])]);
            })
            .or_insert(range);
    }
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
        let stretch = uses
            .get(&curve.id)
            .copied()
            .flatten()
            .and_then(|used| super::super::chart_refine::used_stretch(stored, used));
        charts.push((index, stored, sides, tolerance, stretch));
    }
    let local_spines = super::super::blend_fit::SolvedSpines::default();
    let solved_spines = solves.map_or(&local_spines, ReplaySolves::spines);
    let chart_key = |key: &mut CompactInputKey,
                     stored: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
                     sides: [Side<'_>; 2],
                     tolerance: f64,
                     stretch: Option<[usize; 2]>|
     -> Option<()> {
        key.clear();
        key.nurbs_curve(stored)?;
        key.numbers(&[tolerance])?;
        match stretch {
            Some(ends) => {
                key.add([1].into_iter())?;
                key.add(ends.map(cadmpeg_core::decode::u64_from_index).into_iter())?;
            }
            None => key.add([0].into_iter())?,
        }
        for (slot, side) in sides.into_iter().enumerate() {
            match side {
                Side::Surface(surface) => {
                    key.add([0].into_iter())?;
                    key.surface_geometry(surface)?;
                }
                Side::Offset { base, distance } => {
                    key.add([2].into_iter())?;
                    key.surface_geometry(base)?;
                    key.numbers(&[distance])?;
                }
                Side::Ball(id) => {
                    key.add([1].into_iter())?;
                    match touched_support(id, sides[1 - slot]) {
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
                    chart_key(&mut key, chart.1, chart.2, chart.3, chart.4).map(|()| key)
                });
                (chart, key)
            })
            .collect();
        let eval_chart = |ctx: &DecodeContext<'_>,
                          chart: &(
            usize,
            &cadmpeg_ir::geometry::nurbs::NurbsCurve,
            [Side<'_>; 2],
            f64,
            Option<[usize; 2]>,
        )|
         -> Result<
            Option<std::sync::Arc<super::super::chart_refine::RefinedChart>>,
            CodecError,
        > {
            let rolling = RollingSides {
                ctx,
                index: &rolling_index,
                solved_spines,
            };
            let vertices = ends(chart.1).map_or_else(Vec::new, Vec::from);
            let boundary = chart.1.pole_rows().raw_points();
            let points = FacePoints {
                vertices: &vertices,
                boundary: &boundary,
            };
            let memo: RollingMemo<'_, '_> = std::cell::RefCell::default();
            let mut balls = [None, None];
            for (slot, side) in chart.2.iter().enumerate() {
                if let Side::Ball(construction) = side {
                    let Some(ball) = rolling.blend(construction, points, 0, &memo)? else {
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
                    Side::Offset { base, distance } => Support::Offset { base, distance },
                    Side::Ball(construction) => {
                        let ball = balls[slot].as_deref()?;
                        match touched_support(construction, chart.2[1 - slot]) {
                            Some(touched) => Support::Track(ball, touched),
                            None => Support::Pipe(ball),
                        }
                    }
                })
            };
            let (Some(first), Some(second)) = (support(0), support(1)) else {
                return Ok(None);
            };
            let (on_sup, first_feet) = super::super::chart_refine::stored_on_supports_with_feet(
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
            let whole = super::super::chart_refine::refine_with_feet(
                ctx,
                &ch,
                [first, second],
                first_feet,
            )?
            .filter(|solved| {
                let reaches = match (ends(chart.1), ends(&solved.curve)) {
                    (Some(stored), Some(solved)) => {
                        stored[0].distance(solved[0]) <= chart.3
                            && stored[1].distance(solved[1]) <= chart.3
                    }
                    _ => false,
                };
                reaches && solved.chord_error_mm <= chart.3
            });
            let stretch = chart.4.filter(|_| {
                whole
                    .as_ref()
                    .is_none_or(|solved| !solved.left_points.is_empty())
            });
            let alone = match stretch {
                Some(stretch) => {
                    for blend in memo.borrow().values().flatten() {
                        blend.reset_seed();
                    }
                    super::super::chart_refine::refine_stretch(
                        ctx,
                        chart.1,
                        stretch,
                        [first, second],
                        chart.3,
                    )?
                }
                None => None,
            };
            Ok(alone.or(whole).map(std::sync::Arc::new))
        };
        super::ordered_on_workers_with_serial_warm(
            ctx,
            solves,
            MAX_FIT_WORKERS,
            &keyed,
            |ctx, inputs| {
                let Some(solves) = solves else {
                    return;
                };
                let checkpoint = ctx.checkpoint();
                for &(chart, ref key) in inputs {
                    let Some(key) = key else {
                        continue;
                    };
                    let arena = DecodeArena::new();
                    let local_ctx = checkpoint.resume(&arena);
                    if solves
                        .try_warm_chart_arc_shared(&local_ctx, key, || {
                            eval_chart(&local_ctx, chart)
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            },
            |ctx, &(chart, key)| {
                let _worker_digest_scope = SurfaceDigestScope::for_surfaces(&brep.surfaces);
                let eval = || eval_chart(ctx, chart);
                let solved = match solves {
                    Some(solves) => solves.chart_arc_shared(ctx, key, eval)?,
                    None => eval()?,
                };
                Ok::<_, CodecError>(solved.map(|solved| (chart.0, solved)))
            },
        )?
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
        let mut check_ir = cadmpeg_ir::CadIr::empty();
        check_ir.geometry.surfaces = std::mem::take(&mut brep.surfaces);
        check_ir.geometry.procedural_surfaces = std::mem::take(&mut brep.procedural_surfaces);
        check_ir.geometry.edges = std::mem::take(&mut brep.edges);
        check_ir.geometry.coedges = std::mem::take(&mut brep.coedges);
        let kept = (|| -> Result<Vec<_>, CodecError> {
            let mut kept = Vec::with_capacity(refined.len());
            let mut edges: HashMap<_, Vec<_>> = HashMap::default();
            for edge in &check_ir.geometry.edges {
                if let Some(curve) = edge.curve() {
                    edges.entry(curve).or_default().push(edge);
                }
            }
            let index = has_support_pcurves
                .then(|| cadmpeg_ir::index::ModelIndex::new_model_only(&check_ir));
            for (curve_slot, solved) in refined {
                let curve = &brep.curves[curve_slot];
                let carried = edges.get(&curve.id).map_or(&[][..], Vec::as_slice);
                let departure = departure_under_edges(&solved, carried);
                if departure > REFINED_CHORD_LIMIT_MM
                    || !keeps_vertices(ctx, &curve.geometry, &solved.curve, carried, &vertices)?
                {
                    continue;
                }
                let kept_pcurves = match &index {
                    Some(index) => keeps_support_pcurves(
                        ctx,
                        index,
                        curve,
                        &brep.procedural_curves,
                        &proc_by_id,
                        &solved,
                    )?,
                    None => true,
                };
                if kept_pcurves {
                    kept.push((curve_slot, solved, departure));
                }
            }
            Ok(kept)
        })();
        brep.surfaces = check_ir.geometry.surfaces;
        brep.procedural_surfaces = check_ir.geometry.procedural_surfaces;
        brep.edges = check_ir.geometry.edges;
        brep.coedges = check_ir.geometry.coedges;
        kept?
    };
    drop(vertices);
    drop(points);
    let mut tolerances = HashMap::default();
    let mut out = Vec::with_capacity(kept.len());
    for (index, solved, departure) in kept {
        let curve = &mut brep.curves[index];
        let tolerance = solved
            .chord_error_mm
            .max(departure)
            .max(REFINED_CHORD_TOLERANCE_MM);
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
    let stored_failures = cadmpeg_ir::eval::carrier_ends::cache_support_endpoint_failures(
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
        source_object: curve.source_object.clone(),
        parameter_range: curve.parameter_range,
        ..cadmpeg_ir::geometry::Curve::new(
            curve.id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(refined.curve.clone())),
        )
    };
    let refined_failures = cadmpeg_ir::eval::carrier_ends::cache_support_endpoint_failures(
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

/// The largest distance from the `refined` chart of a stored chart point that
/// one of `edges` runs over, or of any stored point when there is no edge.
fn departure_under_edges(
    refined: &super::super::chart_refine::RefinedChart,
    edges: &[&cadmpeg_ir::topology::Edge],
) -> f64 {
    const WHOLE: [f64; 2] = [f64::NEG_INFINITY, f64::INFINITY];
    if edges.is_empty() {
        return refined.departure_from_stored(WHOLE);
    }
    edges
        .iter()
        .map(|edge| {
            let range = edge
                .param_range()
                .map_or(WHOLE, cadmpeg_ir::scalar::FiniteVector::get);
            refined.departure_from_stored(range)
        })
        .fold(0.0, f64::max)
}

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
        cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(stored_nurbs),
        cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(refined),
    ) else {
        return Ok(true);
    };
    let stored = CurveGeometry::Solved(cache.clone());
    let refined_geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(refined.clone()));
    for edge in edges {
        let seeds = edge.param_range().map_or(
            stored_domain.endpoints(),
            cadmpeg_ir::scalar::FiniteVector::get,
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

const REFINED_END_STEPS: usize = 16;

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
            for (parameter, position) in range.into_iter().zip(endpoint_positions) {
                let (Some(position), Some(point)) = (
                    position,
                    finite(decode::curve_point(ctx, geometry, parameter))?,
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
        let Some(domain) = cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)
            .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
        else {
            continue;
        };
        let stated_range = edge
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get);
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
    let edge_tolerance = |edge_id: &cadmpeg_ir::ids::EdgeId, chart_tolerance: f64, gap: f64| {
        chart_edges.get(edge_id).map(|stated| {
            let mut tolerance = chart_tolerance.max(gap);
            if let Some(stated) = stated {
                tolerance = tolerance.max(stated.get());
            }
            tolerance
        })
    };
    let restated: Vec<EdgeRestatement> = solve_restate_batch(
        ctx,
        solves,
        &edge_tasks,
        (
            |&(_, _, geometry, domain, stated_range, endpoint_positions, _), key| {
                if endpoint_positions.iter().all(Option::is_none) {
                    return None;
                }
                key.solved_curve(geometry.solved()?)?;
                key.numbers(&domain)?;
                match stated_range {
                    Some(r) => {
                        key.add([1].into_iter())?;
                        key.numbers(&r)?;
                    }
                    None => key.add([0].into_iter())?,
                }
                for pos in endpoint_positions {
                    match pos {
                        Some(p) => {
                            key.add([1].into_iter())?;
                            key.points(&[p])?;
                        }
                        None => key.add([0].into_iter())?,
                    }
                }
                Some(())
            },
            ReplaySolves::lookup_restate_chart_edge,
        ),
        |solves, ctx, key, run| solves.restate_chart_edge(ctx, key, run),
        |ctx, &(_, _, geometry, domain, stated_range, endpoint_positions, _)| {
            compute_edge(ctx, geometry, domain, stated_range, endpoint_positions)
        },
        |&(index, edge_id, _, _, _, _, chart_tolerance), (range, gap)| {
            (index, range, edge_tolerance(edge_id, chart_tolerance, gap))
        },
    )?
    .into_iter()
    .flatten()
    .collect();
    for (index, range, tolerance) in restated {
        let edge = &mut brep.edges[index];
        if let Some(range) = range {
            if let Ok(carrier) =
                cadmpeg_ir::topology::EdgeCarrier::new(edge.curve().cloned(), Some(range))
            {
                if edge.carrier != carrier {
                    brep.computed_fields
                        .insert(((&edge.id).into(), "carrier.param_range"));
                }
                edge.carrier = carrier;
            }
        }
        if let Some(tolerance) = tolerance.and_then(cadmpeg_ir::scalar::PositiveLength::new) {
            edge.tolerance = Some(tolerance);
        }
    }
    restate_refined_chart_pcurves(ctx, solves, brep, &refined_ids)
}

const REFINED_PCURVE_SAMPLES: usize = 64;
const REFINED_PCURVE_NODES: usize = 64;
// resource-cap: MAX_PCURVE_SPLIT_DEPTH = 4
const MAX_PCURVE_SPLIT_DEPTH: u32 = 4;
// resource-cap: MAX_REFINED_PCURVE_PIECES = 4
const MAX_REFINED_PCURVE_PIECES: usize = 1 << 10;
const REFINED_PCURVE_CHECK_SAMPLES: usize = 4 * REFINED_PCURVE_NODES - 5;
const REFINED_PCURVE_FOOT_STEPS: usize = 16;
const REFINED_FOOT_TRIALS: usize = 8;
const REFINED_CHART_NEAR_MM: f64 = 1.0e-9;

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
    let loop_surfaces = surfaces_of_loops(&brep.faces, &brep.loops);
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
    let once_used = cadmpeg_core::decode::unique_keys(
        brep.coedges
            .iter()
            .flat_map(|coedge| &coedge.pcurves)
            .filter_map(|pcurve_use| pcurves.get(&pcurve_use.pcurve).copied()),
    );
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
        let Some(domain) = cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)
            .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
        else {
            continue;
        };
        let Some(&surface) = loop_surfaces
            .get(&coedge.owner_loop)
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
    let restatements: Vec<Option<PcurveRestatement>> = solve_restate_batch(
        ctx,
        solves,
        &candidates,
        (
            |&(index, pcurve_range, surface, geometry, domain), key| {
                let pcurve = &brep.pcurves[index];
                key.pcurve(&pcurve.geometry)?;
                key.numbers(&pcurve_range)?;
                key.surface(surface)?;
                key.solved_curve(geometry.solved()?)?;
                key.numbers(&domain)?;
                key.add([u64::from(once_used.contains(&index))].into_iter())
            },
            ReplaySolves::lookup_restate_chart_pcurve,
        ),
        |solves, ctx, key, run| solves.restate_chart_pcurve(ctx, key, run),
        |ctx, &(index, pcurve_range, surface, geometry, domain)| {
            restated_chart_pcurve(
                ctx,
                (&brep.pcurves[index].geometry, pcurve_range),
                surface,
                (geometry, domain),
                once_used.contains(&index),
                f64::INFINITY,
            )
        },
        |&(index, _, _, _, _), (departure, replacement)| (index, departure, replacement),
    )?;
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
            let fit_moved = metadata.fit_tolerance() != Some(fit);
            brep.pcurves[index].metadata = PcurveMetadata::general(
                metadata.wrapper_reversed(),
                metadata.parameter_range(),
                Some(fit),
            );
            brep.pcurves[index].geometry = geometry;
            let key = AnnotationKey::from(&brep.pcurves[index].id);
            if fit_moved {
                brep.computed_fields
                    .insert((key.clone(), "metadata.form.fit_tolerance"));
            }
            brep.computed_fields.insert((key, "geometry"));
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
        brep.computed_fields.insert((
            (&brep.pcurves[index].id).into(),
            "metadata.form.fit_tolerance",
        ));
    }
    Ok(())
}

fn restated_chart_pcurve(
    ctx: &DecodeContext<'_>,
    (pcurve, range): (&cadmpeg_ir::geometry::pcurve::PcurveGeometry, [f64; 2]),
    surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    (chart, domain): (&cadmpeg_ir::geometry::CurveGeometry, [f64; 2]),
    movable: bool,
    enough: f64,
) -> Result<ChartPcurve, CodecError> {
    use super::super::chart_refine::REFINED_CHORD_TOLERANCE_MM;
    let departure = |pcurve, samples, enough| {
        chart_departure(
            ctx,
            pcurve,
            range,
            surface,
            chart,
            domain,
            (samples, enough),
        )
    };
    let mut stored = departure(pcurve, REFINED_PCURVE_SAMPLES, enough)?;
    if !movable || stored <= REFINED_CHORD_TOLERANCE_MM {
        return Ok((stored, None));
    }
    let candidate = refined_chart_pcurve(ctx, pcurve, range, surface, chart, domain)?;
    let refined = match &candidate {
        Some(candidate) => departure(candidate, REFINED_PCURVE_CHECK_SAMPLES, f64::INFINITY)?,
        None => f64::INFINITY,
    };
    if stored > enough && refined > enough {
        stored = departure(pcurve, REFINED_PCURVE_SAMPLES, f64::INFINITY)?;
    }
    let Some(candidate) = candidate else {
        return Ok((stored, None));
    };
    Ok((stored, (refined < stored).then_some((candidate, refined))))
}

type ChartPcurve = (
    f64,
    Option<(cadmpeg_ir::geometry::pcurve::PcurveGeometry, f64)>,
);

pub(super) fn derive_refined_chart_pcurve(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    chart: &cadmpeg_ir::geometry::CurveGeometry,
    range: [f64; 2],
    ends: [cadmpeg_ir::math::Point3; 2],
) -> Result<Option<(cadmpeg_ir::geometry::pcurve::PcurveGeometry, f64)>, CodecError> {
    use super::nurbs::inverse::NurbsPcurveResolution;
    use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
    let (SolvedSurfaceGeometry::Nurbs(support), Some(SolvedCurveGeometry::Nurbs(curve))) =
        (surface, chart.solved())
    else {
        return Ok(None);
    };
    let Some(domain) = cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(curve)
        .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
    else {
        return Ok(None);
    };
    let mut inner: Vec<f64> = curve.knots().iter().copied().collect();
    inner.retain(|knot| range[0] < *knot && *knot < range[1]);
    inner.dedup();
    // A refined chart is on its supports within the linear resolution, and the
    // inverse of an edge end asks for less.
    let mut nodes = vec![(range[0], ends[0])];
    for parameter in inner {
        let Some(point) = finite(decode::curve_point(ctx, chart, parameter))? else {
            return Ok(None);
        };
        nodes.push((parameter, point.get()));
    }
    nodes.push((range[1], ends[1]));
    let Some(chords) = crate::xt::emitted::carrier::polyline_chart(&nodes) else {
        return Ok(None);
    };
    let Ok(
        NurbsPcurveResolution::Exact(seed) | NurbsPcurveResolution::Cache { geometry: seed, .. },
    ) = ReplaySolves::edge_pcurve(solves, ctx, support, &chords, range, true)?
    else {
        return Ok(None);
    };
    // How far the chords leave the chart matters only where the pcurve that
    // follows it leaves it too.
    let enough = super::super::chart_refine::REFINED_CHORD_TOLERANCE_MM;
    let run = || restated_chart_pcurve(ctx, (&seed, range), surface, (chart, domain), true, enough);
    let (departure, followed) = match solves {
        Some(solves) => {
            let mut key = CompactInputKey::default();
            let key = (|| {
                key.pcurve(&seed)?;
                key.numbers(&range)?;
                key.surface(surface)?;
                key.solved_curve(chart.solved()?)?;
                key.numbers(&domain)?;
                key.add([2].into_iter())?;
                Some(key)
            })();
            solves.restate_chart_pcurve(ctx, key, run)?
        }
        None => run()?,
    };
    Ok(Some(followed.unwrap_or((seed, departure))))
}

fn pcurve_use_parameter_range(
    pcurve: &cadmpeg_ir::geometry::pcurve::Pcurve,
    pcurve_use: &cadmpeg_ir::topology::PcurveUse,
    edge: &cadmpeg_ir::topology::Edge,
) -> Option<[f64; 2]> {
    pcurve
        .metadata
        .parameter_range()
        .map(cadmpeg_ir::scalar::FiniteVector::get)
        .and_then(crate::xt::carrier::pcurves::ordered_parameter_range)
        .or_else(|| crate::xt::carrier::pcurves::pcurve_parameter_range(&pcurve.geometry))
        .or_else(|| {
            pcurve_use
                .parameter_range
                .map(cadmpeg_ir::scalar::DirectedParameterRange::endpoints)
                .and_then(crate::xt::carrier::pcurves::ordered_parameter_range)
        })
        .or_else(|| {
            edge.param_range()
                .map(cadmpeg_ir::scalar::FiniteVector::get)
                .and_then(crate::xt::carrier::pcurves::ordered_parameter_range)
        })
}

fn chart_departure(
    ctx: &DecodeContext<'_>,
    pcurve: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
    [low, high]: [f64; 2],
    surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    chart: &cadmpeg_ir::geometry::CurveGeometry,
    domain: [f64; 2],
    (samples, enough): (usize, f64),
) -> Result<f64, CodecError> {
    let mut departure: f64 = 0.0;
    let uniform = (0..=samples).map(|sample| {
        let fraction = cadmpeg_core::convert::f64_from_index(sample).unwrap_or(0.0)
            / cadmpeg_core::convert::f64_from_index(samples).unwrap_or(1.0);
        low + (high - low) * fraction
    });
    // A spline turns at its knots, so a span between two uniform samples can
    // hold the largest departure.
    for t in uniform.chain(pcurve.breaks_between(low.min(high), low.max(high))) {
        if departure > enough {
            break;
        }
        let Some(uv) = finite(decode::pcurve_uv(ctx, pcurve, t))? else {
            continue;
        };
        let uv = uv.get();
        let Some(point) = super::super::evaluate::solved_surface_point(ctx, surface, uv.u, uv.v)?
        else {
            continue;
        };
        if let Some(expected) = finite(decode::curve_point(ctx, chart, t))? {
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

pub(super) fn refined_chart_pcurve(
    ctx: &DecodeContext<'_>,
    pcurve: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
    [low, high]: [f64; 2],
    surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    chart: &cadmpeg_ir::geometry::CurveGeometry,
    [lower, upper]: [f64; 2],
) -> Result<Option<cadmpeg_ir::geometry::pcurve::PcurveGeometry>, CodecError> {
    use super::super::chart_refine::REFINED_CHORD_TOLERANCE_MM;
    use cadmpeg_ir::geometry::pcurve::trace::{
        parameter_rate, spline, trace, TraceLimits, TraceNode, TraceSpan,
    };
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
    use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
    use cadmpeg_ir::math::Point2;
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
            if let Ok(nurbs) = PcurveNurbs::project(nurbs, |point| plane.project(point).0) {
                return Ok(Some(PcurveGeometry::Nurbs { nurbs }));
            }
        }
    }
    let periods = surface.parameter_periods();
    let unwrap_uv = |uv: cadmpeg_ir::math::Point2, prev: Option<cadmpeg_ir::math::Point2>| {
        prev.map_or(uv, |prev| lifted(uv, prev, periods))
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
            finite(decode::pcurve_uv(ctx, pcurve, t))?,
            finite(decode::curve_point(ctx, chart, t))?,
        ) else {
            return Ok(None);
        };
        let seed = unwrap_uv(seed.get(), prev_uv);
        let Some((uv, _)) = surface_foot(ctx, surface, target.get(), seed)? else {
            return Ok(None);
        };
        let uv = unwrap_uv(uv, prev_uv);
        prev_uv = Some(uv);
        nodes.push((t, uv));
    }
    let ends = settle_collapsed_ends(ctx, pcurve, surface, chart, &mut nodes, &unwrap_uv)?;
    let uv_tangent = |t: f64, uv: Point2| -> Result<Option<Point2>, CodecError> {
        let (Some(partials), Some(tangent)) = (
            super::super::evaluate::solved_surface_partials(ctx, surface, uv.u, uv.v)?,
            finite(decode::curve_tangent(ctx, chart, t))?,
        ) else {
            return Ok(None);
        };
        let (du, dv) = (partials.du.get(), partials.dv.get());
        let target = tangent.get();
        if let Some(collapsed) = collapsed_parameter(du, dv) {
            let at_end = (t == low && ends[0] == Some(collapsed))
                || (t == high && ends[1] == Some(collapsed));
            let rate = match collapsed {
                SurfaceParameter::U => Point2::new(0.0, dv.dot(target) / dv.dot(dv)),
                SurfaceParameter::V => Point2::new(du.dot(target) / du.dot(du), 0.0),
            };
            return Ok((at_end && rate.is_finite()).then_some(rate));
        }
        Ok(parameter_rate([du, dv], target))
    };
    let widths = parameter_widths(surface);
    let hermite_attempt = || -> Result<Option<PcurveGeometry>, CodecError> {
        let mut hermite = Vec::with_capacity(nodes.len());
        for &(t, uv) in &nodes {
            let tangent = uv_tangent(t, uv)?;
            if tangent.is_none() {
                return Ok(None);
            }
            hermite.push(TraceNode {
                tangent,
                ..TraceNode::new(t, uv)
            });
        }
        let mut meets_collapse = false;
        let traced = trace(
            &hermite,
            TraceLimits {
                gap: REFINED_CHORD_TOLERANCE_MM,
                depth: MAX_PCURVE_SPLIT_DEPTH,
                nodes: MAX_REFINED_PCURVE_PIECES,
            },
            |span, fraction| {
                let uv = span.point(fraction);
                let on_surface =
                    super::super::evaluate::solved_surface_point(ctx, surface, uv.u, uv.v)?;
                let on_chart = finite(decode::curve_point(ctx, chart, span.parameter(fraction)))?;
                Ok::<_, CodecError>(match (on_surface, on_chart) {
                    (Some(on_surface), Some(on_chart)) => on_surface.get().distance(on_chart.get()),
                    _ => 0.0,
                })
            },
            |span| {
                if meets_collapse {
                    return Ok(None);
                }
                let t = span.parameter(0.5);
                let Some(target) = finite(decode::curve_point(ctx, chart, t))? else {
                    return Ok(None);
                };
                let Some((uv, off)) = surface_foot(ctx, surface, target.get(), span.point(0.5))?
                else {
                    return Ok(None);
                };
                let uv = unwrap_uv(uv, Some(span.poles[0]));
                meets_collapse = collapsed_parameter_at(ctx, surface, uv)?.is_some();
                if meets_collapse {
                    return Ok(None);
                }
                let tangent = uv_tangent(t, uv)?;
                Ok(tangent.is_some().then_some((
                    TraceNode {
                        tangent,
                        ..TraceNode::new(t, uv)
                    },
                    off,
                )))
            },
        )?;
        let stays_near = |pair: &[TraceNode]| {
            controls_stay_near_ends(&TraceSpan::between(&pair[0], &pair[1]).poles, widths)
        };
        if meets_collapse || !traced.nodes.windows(2).all(stays_near) {
            return Ok(None);
        }
        Ok(spline(&traced.nodes).map(|nurbs| PcurveGeometry::Nurbs { nurbs }))
    };
    if let Some(cubic) = hermite_attempt()? {
        return Ok(Some(cubic));
    }
    let mut knots = Vec::with_capacity(nodes.len() + 2);
    let mut poles = Vec::with_capacity(nodes.len());
    knots.push(low);
    for &(t, uv) in &nodes {
        let Some(uv) = cadmpeg_ir::scalar::FinitePoint2::new(uv) else {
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

const COLLAPSED_PARTIAL_RATIO: f64 = 1.0e-9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SurfaceParameter {
    U,
    V,
}

impl SurfaceParameter {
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
            finite(decode::pcurve_uv(ctx, pcurve, t))?,
            finite(decode::curve_point(ctx, chart, t))?,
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
        if let Some((uv, _)) = surface_foot(ctx, surface, target.get(), seed)? {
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

fn is_sphere(surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry) -> bool {
    matches!(
        surface.unplaced(),
        cadmpeg_ir::geometry::SolvedSurfaceGeometry::Sphere(_)
    )
}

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
        finite(decode::curve_tangent(ctx, chart, t))?,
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

fn parameter_widths(surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry) -> [Option<f64>; 2] {
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
    let periods = surface.parameter_periods();
    let SolvedSurfaceGeometry::Nurbs(nurbs) = surface.unplaced() else {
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
) -> Result<Option<(cadmpeg_ir::math::Point2, f64)>, CodecError> {
    let Some(seed) = cadmpeg_ir::scalar::FinitePoint2::new(seed) else {
        return Ok(None);
    };
    let search = FootSearch {
        axes: [FootAxis::Free; 2],
        steps: REFINED_PCURVE_FOOT_STEPS,
        trials: REFINED_FOOT_TRIALS,
        reach: REFINED_CHART_NEAR_MM,
    };
    let foot = foot::surface_foot(&search, target, seed.coordinates(), |[u, v], _| {
        super::super::evaluate::solved_surface_partials(ctx, surface, u.get(), v.get())
            .map(|partials| partials.map(FootJet::from))
    })?;
    Ok(foot.filter(|foot| foot.settled).map(|foot| {
        let [u, v] = foot.parameters;
        (
            cadmpeg_ir::math::Point2::new(u.get(), v.get()),
            foot.distance,
        )
    }))
}

fn nearest_chart_parameter(
    ctx: &DecodeContext<'_>,
    curve: &cadmpeg_ir::geometry::CurveGeometry,
    domain: [f64; 2],
    seed: f64,
    point: cadmpeg_ir::math::Point3,
) -> Result<Option<(f64, f64)>, CodecError> {
    let (Some(domain), Some(seed)) = (
        cadmpeg_ir::scalar::IncreasingParameterInterval::new(domain),
        cadmpeg_ir::scalar::FiniteReal::new(seed),
    ) else {
        return Ok(None);
    };
    let search = FootSearch {
        axes: [FootAxis::Within(domain.into())],
        steps: REFINED_END_STEPS,
        trials: REFINED_FOOT_TRIALS,
        reach: REFINED_CHART_NEAR_MM,
    };
    let foot = foot::stored_curve_foot(ctx, curve, &search, point, seed)?;
    Ok(foot.map(|foot| (foot.parameters[0].get(), foot.distance)))
}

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
/// tolerance covers that miss. A cache is put in rail order; where the pcurves
/// on the blend state that the section runs the other way, the cache and the
/// supports are turned round. Each kept cache records a blend approximation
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
    let mut cached = std::collections::HashSet::new();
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
    let directed = DirectedUses::new(UseSources {
        faces: &brep.faces,
        loops: &brep.loops,
        coedges: &brep.coedges,
        edges: &brep.edges,
        vertices: &brep.vertices,
        points: &brep.points,
        pcurves: &brep.pcurves,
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
        for (members, surface, construction, mut cache, fit_tolerance) in caches {
            let slot = positions.get(&construction).copied();
            if let Some(procedural) = slot.and_then(|slot| brep.procedural_surfaces.get_mut(slot)) {
                state_cache_in_rail_order(procedural, &mut cache);
            }
            // What the pcurves state of the direction goes before the rail order.
            let id = &brep.surfaces[surface].id;
            let turned = directed.turned(ctx, id, &cache, fit_tolerance)?;
            if charted.contains(id) || turned.is_some() {
                recharted.insert(id.clone());
            }
            cached.insert(id.clone());
            if let Some(procedural) = slot.and_then(|slot| brep.procedural_surfaces.get_mut(slot)) {
                if turned.is_some() {
                    swap_blend_supports(procedural);
                }
                procedural
                    .set_cache_fit_tolerance(Some(fit_tolerance))
                    .map_err(CodecError::malformed)?;
            }
            if let SurfaceGeometry::Procedural { cache: slot, .. } =
                &mut brep.surfaces[surface].geometry
            {
                *slot = Some(turned.unwrap_or(cache));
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
    turn_parametric_edges_onto_caches(ctx, brep, &cached)?;
    Ok(BlendCaches {
        issues: issues.into_iter().map(|(_, issue)| issue).collect(),
        dropped,
    })
}

/// Puts a blend and its cache in rail order: the section of the stored
/// `(t, s)` parameters turns against the spine tangent (`parasolid.md` §6.5).
///
/// The cache runs from the first listed support. Where its natural normal
/// points to the ball center, its sections turn with the tangent. Then the cache
/// is reversed across the blend and the supports change places, so that the
/// pcurves which the file states on the blend keep their parameters.
fn state_cache_in_rail_order(
    procedural: &mut cadmpeg_ir::geometry::ProceduralSurface,
    cache: &mut cadmpeg_ir::geometry::SolvedSurfaceGeometry,
) {
    let cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(nurbs) = cache else {
        return;
    };
    if !nurbs.normal_reversed() {
        return;
    }
    let mut reversed = nurbs.clone();
    if reversed.reverse_v_parameterization().is_some() && swap_blend_supports(procedural) {
        *nurbs = reversed;
    }
}

type SolvedBlendCache = (
    Vec<usize>,
    usize,
    cadmpeg_ir::ids::ProceduralSurfaceId,
    cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    f64,
);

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

struct BlendStaticContext<'a> {
    curves: HashMap<&'a cadmpeg_ir::ids::CurveId, &'a cadmpeg_ir::geometry::CurveGeometry>,
    vertex_points: HashMap<&'a cadmpeg_ir::ids::VertexId, cadmpeg_ir::math::Point3>,
    edges: HashMap<&'a cadmpeg_ir::ids::EdgeId, &'a cadmpeg_ir::topology::Edge>,
    coedges: HashMap<&'a cadmpeg_ir::ids::CoedgeId, &'a cadmpeg_ir::topology::Coedge>,
    loops: HashMap<&'a cadmpeg_ir::ids::LoopId, &'a cadmpeg_ir::topology::Loop>,
    loop_records: &'a [cadmpeg_ir::topology::Loop],
    coedge_records: &'a [cadmpeg_ir::topology::Coedge],
    surface_positions: HashMap<cadmpeg_ir::ids::SurfaceId, usize>,
    procedural_positions: &'a HashMap<cadmpeg_ir::ids::ProceduralSurfaceId, usize>,
    sweep_patches: std::sync::OnceLock<
        HashMap<cadmpeg_ir::ids::SurfaceId, cadmpeg_ir::geometry::SolvedSurfaceGeometry>,
    >,
    offset_bases: std::sync::OnceLock<
        HashMap<cadmpeg_ir::ids::SurfaceId, cadmpeg_ir::geometry::SurfaceGeometry>,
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
            loop_records: brep_loops,
            coedge_records: brep_coedges,
            surface_positions,
            procedural_positions,
            sweep_patches: std::sync::OnceLock::new(),
            offset_bases: std::sync::OnceLock::new(),
            surface_edges: std::sync::OnceLock::new(),
        }
    }

    fn face_edges(
        &self,
        face: &cadmpeg_ir::topology::Face,
    ) -> HashSet<&'a cadmpeg_ir::ids::EdgeId> {
        face_coedges(face, |id| self.loops.get(id).copied())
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

    /// The patches that stand for the linear sweeps under the offset surfaces.
    /// Such a sweep need not carry a face.
    fn offset_bases(
        &self,
        surfaces: &[cadmpeg_ir::geometry::Surface],
        procedural_surfaces: &[cadmpeg_ir::geometry::ProceduralSurface],
    ) -> &HashMap<cadmpeg_ir::ids::SurfaceId, cadmpeg_ir::geometry::SurfaceGeometry> {
        use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
        self.offset_bases.get_or_init(|| {
            let offsets = procedural_surfaces.iter().any(|procedural| {
                matches!(
                    procedural.definition(),
                    ProceduralSurfaceDefinition::Offset(_)
                )
            });
            if !offsets {
                return HashMap::default();
            }
            swept_patches(
                surfaces,
                procedural_surfaces,
                &self.curves,
                self.vertex_points.values().copied(),
            )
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
            let largest_radius = largest_ball(procedural_surfaces);
            // An edge can bulge past the vertices of its face along the sweep.
            let margin = bounds(self.vertex_points.values().copied())
                .map_or(0.0, |[low, high]| low.distance(high))
                + 2.0 * largest_radius;
            let sweeps: Vec<_> = surfaces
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
                    Some((&surface.id, sweep))
                })
                .collect();
            let swept: HashSet<_> = sweeps.iter().map(|&(id, _)| id).collect();
            let corners = walk_corner_points(
                (faces, self.loop_records, self.coedge_records),
                |id| self.edges.get(id).copied(),
                |id| self.vertex_points.get(id).copied(),
                |id| swept.contains(id),
                |_, _| {},
            );
            sweeps
                .into_iter()
                .filter_map(|(id, sweep)| {
                    let directrix = self.curves.get(sweep.directrix())?.solved()?;
                    let patch = linear_sweep_patch(
                        &rolled_directrix(directrix, largest_radius),
                        sweep.direction().get(),
                        corners.get(id).map_or(&[][..], Vec::as_slice),
                        margin,
                    )?;
                    Some((id.clone(), patch))
                })
                .collect()
        })
    }
}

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
        .with_stored_spines(stored_spines)
        .with_offset_bases(static_ctx.offset_bases(surfaces, procedural_surfaces));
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
            let mut face_points = Vec::with_capacity(group.len());
            for &position in group {
                let mut own_vertices = Vec::new();
                let mut own_covered = Vec::new();
                let mut edge_allowance = BLEND_VERTEX_MISS_FLOOR_MM;
                walk_corners(
                    face_coedges(&faces[position], |id| loops.get(id).copied())
                        .filter_map(|id| Some(((), *coedges.get(id)?))),
                    |id| edges.get(id).copied(),
                    |id| vertex_points.get(id).copied(),
                    |(), edge, ends| {
                        if let Some(tolerance) = edge.tolerance {
                            edge_allowance = edge_allowance.max(tolerance.get());
                        }
                        own_vertices.extend(ends.into_iter().flatten());
                        if let Some(curve) = edge.curve().and_then(|curve| curves.get(curve)) {
                            super::super::blend_surface::sample_edge(
                                ctx,
                                curve,
                                edge.param_range()
                                    .map(cadmpeg_ir::scalar::FiniteVector::get),
                                ends[0].zip(ends[1]).map(|(start, end)| [start, end]),
                                &mut boundary,
                                &mut own_covered,
                            )?;
                        }
                        Ok::<_, CodecError>(())
                    },
                )?;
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
            let mut boundary_points = vertices.clone();
            boundary_points.extend_from_slice(&boundary);
            let points = FacePoints {
                vertices: &vertices,
                boundary: &boundary_points,
            };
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
                    &rolled_directrix(directrix, radius),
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
                            points,
                            adjacent,
                        )?;
                        hidden[slot]
                            .as_ref()
                            .or_else(|| members[slot].and_then(solved_support))
                    }
                };
            }
            // Only a surface that the file states solved goes on: the cache of a
            // construction stands beside the exact form that the ball rolls on.
            let mut continued = [None, None];
            for (slot, support) in blend.supports().iter().enumerate() {
                let stored = support
                    .as_ref()
                    .and_then(|support| surface_positions.get(&support.surface))
                    .and_then(|&position| surfaces.get(position));
                if let Some(SurfaceGeometry::Solved(stored)) = stored.map(|row| &row.geometry) {
                    continued[slot] =
                        continued_wall(stored, 2.0 * radius).map(SurfaceGeometry::Solved);
                }
            }
            for (support, continued) in supports.iter_mut().zip(&continued) {
                if let Some(continued) = continued {
                    *support = continued.solved();
                }
            }
            // A refined spine chart can end where no ball centre solves, or
            // miss the face's vertices; the stored chart it replaced, in the
            // same parameters, is then the second spine the ball rolls along.
            let projected = ProjectedSpine::new(spine);
            let stored = blend
                .spine()
                .as_ref()
                .and_then(|id| stored_spines.get(id))
                .filter(|stored| *stored != spine)
                .map(ProjectedSpine::new);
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
                        spine: &projected,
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
                (cache.fit_tolerance, cache, &projected)
            } else {
                let mut rolled = None;
                for (attempt, fit_projected) in
                    std::iter::once(&projected).chain(&stored).enumerate()
                {
                    let fit_spine = fit_projected.curve;
                    let memo: RollingMemo<'_, '_> = std::cell::RefCell::default();
                    let mut sides = [None, None];
                    for ((slot, support), continued) in
                        blend.supports().iter().enumerate().zip(&continued)
                    {
                        for blend in memo.borrow().values().flatten() {
                            blend.reset_seed();
                        }
                        sides[slot] = match (continued.as_ref(), support) {
                            (Some(surface), _) => {
                                Some(super::super::blend_fit::Side::Surface(surface))
                            }
                            (None, Some(support)) => {
                                let surface = &support.surface;
                                match rolling.edge(surface, fit_spine, radius, points)? {
                                    Some(edge) => Some(edge),
                                    None => match (
                                        rolling.side(surface, fit_spine, points, 0, &memo)?,
                                        members[slot],
                                    ) {
                                        (Some(side), _) => Some(side),
                                        (None, Some(member)) => {
                                            rolling.side(member, fit_spine, points, 0, &memo)?
                                        }
                                        (None, None) => None,
                                    },
                                }
                            }
                            (None, None) => None,
                        };
                    }
                    let [Some(first), Some(second)] = sides else {
                        continue;
                    };
                    let checks_cover = [&first, &second].iter().any(|side| {
                        matches!(
                            side,
                            super::super::blend_fit::Side::Edge(_)
                                | super::super::blend_fit::Side::Offset {
                                    base: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_)),
                                    ..
                                }
                                | super::super::blend_fit::Side::Surface(SurfaceGeometry::Solved(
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
                        points,
                        rolling.solved_spines,
                    )? {
                        Ok(fit) => {
                            let cache = super::super::blend_surface::BlendCache {
                                surface: fit.surface,
                                fit_tolerance: fit.fit_tolerance,
                            };
                            if checks_cover {
                                let covered: Vec<_> = face_points
                                    .iter()
                                    .flat_map(|(_, covered, _)| covered.iter().copied())
                                    .collect();
                                if ReplaySolves::covers(
                                    solves,
                                    ctx,
                                    &cache,
                                    fit_projected,
                                    &covered,
                                    branch,
                                )? != Some(true)
                                {
                                    let miss = ReplaySolves::vertex_miss(
                                        solves,
                                        ctx,
                                        &cache,
                                        fit_projected,
                                        &covered,
                                    )?;
                                    sections = BlendUnsolved::RollingFit {
                                        sections: Box::new(sections),
                                        rolling: miss.map_or_else(
                                            || "a point of the face boundary does not project onto the spine".to_owned(),
                                            |miss| format!("the fit misses the face boundary by {miss:.6} mm, more than {branch:.6} mm"),
                                        ),
                                    };
                                    continue;
                                }
                            }
                            rolled = Some((cache, fit_projected));
                            break;
                        }
                        Err(failure) if attempt == 0 => {
                            sections = BlendUnsolved::RollingFit {
                                sections: Box::new(sections),
                                rolling: failure.to_string(),
                            };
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
                match rolled.or(off_vertex.map(|cache| (cache, &projected))) {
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
    let keyed: Vec<_> = groups
        .iter()
        .enumerate()
        .map(|(index, group)| (index, solves.is_some().then(|| group_key(group))))
        .collect();
    let outcomes = super::ordered_on_workers(
        ctx,
        solves,
        MAX_FIT_WORKERS,
        &keyed,
        |ctx, &(index, key)| solve(ctx, &groups[index], key),
    )?;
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
    if recharted.is_empty() {
        return Ok(DroppedBlendPcurves::default());
    }
    let caches = nurbs_caches(brep, recharted);
    let chart_tolerances: HashMap<_, _> = cache_fit_tolerances(
        brep.procedural_curves
            .iter()
            .map(|procedural| (&procedural.id, procedural.cache_fit_tolerance())),
    );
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
        super::ordered_on_workers(ctx, solves, MAX_FIT_WORKERS, &support_tasks, |ctx, task| {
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

/// The NURBS cache and its fit tolerance of each of `surfaces` that has one.
fn nurbs_caches<'a>(
    brep: &'a ProjectedBrep,
    surfaces: &std::collections::HashSet<cadmpeg_ir::ids::SurfaceId>,
) -> HashMap<cadmpeg_ir::ids::SurfaceId, (&'a cadmpeg_ir::geometry::nurbs::NurbsSurface, f64)> {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    let tolerances: HashMap<_, _> = cache_fit_tolerances(
        brep.procedural_surfaces
            .iter()
            .map(|procedural| (&procedural.id, procedural.cache_fit_tolerance())),
    );
    brep.surfaces
        .iter()
        .filter(|surface| surfaces.contains(&surface.id))
        .filter_map(|surface| match &surface.geometry {
            SurfaceGeometry::Procedural {
                construction,
                cache: Some(SolvedSurfaceGeometry::Nurbs(cache)),
            } => Some((
                surface.id.clone(),
                (cache, tolerances.get(construction).copied().unwrap_or(0.0)),
            )),
            _ => None,
        })
        .collect()
}

/// Move the parametric edge curves on the blends in `cached` into the turn of
/// the spine that the cache of their blend covers.
///
/// This holds for every blend that receives a cache, also for one that no
/// intersection chart runs on.
pub(super) fn turn_parametric_edges_onto_caches(
    ctx: &DecodeContext<'_>,
    brep: &mut ProjectedBrep,
    cached: &std::collections::HashSet<cadmpeg_ir::ids::SurfaceId>,
) -> Result<(), CodecError> {
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
    for (slot, side, pcurve) in parametric_edges_on_caches(ctx, brep, cached)? {
        brep.procedural_curves[slot].edit_definition(|definition| {
            if let ProceduralCurveDefinition::SurfaceCurve {
                family: SurfaceCurveFamily::Parametric { context, .. },
                ..
            } = definition
            {
                context.set_unmapped_pcurve(side, Some(pcurve));
            }
        });
    }
    Ok(())
}

/// The pcurves of the parametric edge curves on blends whose spine closes, in
/// the turn of the spine that the cache covers.
///
/// A blend repeats after a whole turn of its spine, so its file may state such
/// a curve in any turn. The cache covers one interval of the spine, and outside
/// it its polynomials leave the blend. A pcurve moves by whole turns where its
/// ends then lie on the vertices of its edge.
fn parametric_edges_on_caches(
    ctx: &DecodeContext<'_>,
    brep: &ProjectedBrep,
    cached: &std::collections::HashSet<cadmpeg_ir::ids::SurfaceId>,
) -> Result<Vec<(usize, usize, cadmpeg_ir::geometry::pcurve::PcurveGeometry)>, CodecError> {
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
    let linear = cadmpeg_ir::units::Tolerances::default().linear.get();
    let caches = nurbs_caches(brep, cached);
    let mut found = Vec::new();
    for (slot, procedural) in brep.procedural_curves.iter().enumerate() {
        let ProceduralCurveDefinition::SurfaceCurve {
            family: SurfaceCurveFamily::Parametric { context, .. },
            ..
        } = procedural.definition()
        else {
            continue;
        };
        for (side, support) in context.sides().iter().enumerate() {
            let (Some(surface), Some(pcurve)) = (&support.surface, &support.pcurve) else {
                continue;
            };
            let (Some(&(cache, fit_tolerance)), None, PcurveGeometry::Nurbs { nurbs }) = (
                caches.get(surface),
                pcurve.parameter_range,
                &pcurve.geometry,
            ) else {
                continue;
            };
            found.push((
                slot,
                side,
                &procedural.id,
                surface,
                cache,
                fit_tolerance,
                nurbs,
            ));
        }
    }
    if found.is_empty() {
        return Ok(Vec::new());
    }
    let curves: HashMap<_, _> = brep.curves.iter().map(|curve| (&curve.id, curve)).collect();
    let mut turns: HashMap<&cadmpeg_ir::ids::ProceduralSurfaceId, f64> = HashMap::default();
    for procedural in &brep.procedural_surfaces {
        if let ProceduralSurfaceDefinition::Blend(blend) = procedural.definition() {
            let spine = blend.spine().as_ref().and_then(|spine| curves.get(spine));
            if let Some(turn) = spine.and_then(|spine| spine_turn(&spine.geometry)) {
                turns.insert(&procedural.id, turn);
            }
        }
    }
    let constructions: HashMap<_, _> = brep
        .surfaces
        .iter()
        .filter_map(|surface| Some((&surface.id, surface.geometry.procedural_construction()?)))
        .collect();
    let owners: HashMap<_, _> = brep
        .curves
        .iter()
        .filter_map(|curve| Some((curve.geometry.procedural_construction()?, &curve.id)))
        .collect();
    let edges: HashMap<_, _> = brep
        .edges
        .iter()
        .filter_map(|edge| Some((edge.curve()?, edge)))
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
    let mut turned = Vec::new();
    for (slot, side, construction, surface, cache, fit_tolerance, nurbs) in found {
        let turn = constructions
            .get(surface)
            .and_then(|construction| turns.get(construction));
        let edge = owners.get(construction).and_then(|curve| edges.get(curve));
        let (Some(&turn), Some(edge)) = (turn, edge) else {
            continue;
        };
        let ends = edge.ends.as_ref().and_then(|ends| {
            Some([
                *points.get(vertices.get(&ends.start)?)?,
                *points.get(vertices.get(&ends.end)?)?,
            ])
        });
        let (Some(ends), Some(moved)) = (ends, in_cache_turn(cache, nurbs, turn)) else {
            continue;
        };
        let own = edge
            .tolerance
            .map_or(linear, cadmpeg_ir::scalar::PositiveLength::get);
        let moved = PcurveGeometry::Nurbs { nurbs: moved };
        if ends_reach_on_cache(ctx, &moved, cache, own + fit_tolerance, (ends, None))? {
            turned.push((slot, side, moved));
        }
    }
    Ok(turned)
}

/// The parameter length of one turn of a closed spine.
fn spine_turn(spine: &cadmpeg_ir::geometry::CurveGeometry) -> Option<f64> {
    let solved = spine.solved()?;
    let [low, high] = solved.period()?.endpoints();
    Some(high - low)
}

/// The part of one spine turn by which a parameter may round past the interval of
/// a cache.
const TURN_ROUNDING_RATIO: f64 = 1.0e-12;

/// `pcurve` moved by the whole turns that bring it into the spine interval of
/// `cache`. `None` where it lies there as it is, or in no turn.
fn in_cache_turn(
    cache: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    pcurve: &cadmpeg_ir::geometry::pcurve::PcurveNurbs,
    turn: f64,
) -> Option<cadmpeg_ir::geometry::pcurve::PcurveNurbs> {
    let knots = cache.u_knots().as_slice();
    let (first, last) = (*knots.first()?, *knots.last()?);
    let points = pcurve.pole_rows().raw_points();
    let (low, high) = points
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), point| {
            (low.min(point.u), high.max(point.u))
        });
    let rounding = turn * TURN_ROUNDING_RATIO;
    let inside = |shift: f64| low + shift >= first - rounding && high + shift <= last + rounding;
    if inside(0.0) {
        return None;
    }
    let shift = ((first - low - rounding) / turn).ceil() * turn;
    if !inside(shift) {
        return None;
    }
    let mut moved = pcurve.clone();
    moved
        .try_map_control_points(|_, point| {
            let point = point.get();
            let u = (point.u + shift).clamp(first, last);
            cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(u, point.v))
                .ok_or(())
        })
        .ok()?;
    Some(moved)
}

struct CoedgePcurveMoves {
    coedges: Vec<usize>,
    restated: HashMap<cadmpeg_ir::ids::PcurveId, cadmpeg_ir::geometry::pcurve::PcurveGeometry>,
}

impl CoedgePcurveMoves {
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
        let released: std::collections::BTreeSet<AnnotationKey> =
            released.iter().map(AnnotationKey::from).collect();
        brep.computed_fields
            .retain(|(key, _)| !released.contains(key));
        for pcurve in &mut brep.pcurves {
            if let Some(geometry) = self.restated.get(&pcurve.id) {
                if pcurve.geometry != *geometry {
                    brep.computed_fields
                        .insert(((&pcurve.id).into(), "geometry"));
                    pcurve.geometry = geometry.clone();
                }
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

fn coedge_pcurves_on_caches(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    brep: &ProjectedBrep,
    caches: &HashMap<cadmpeg_ir::ids::SurfaceId, (&cadmpeg_ir::geometry::nurbs::NurbsSurface, f64)>,
    chart_tolerances: &HashMap<&cadmpeg_ir::ids::ProceduralCurveId, f64>,
    linear: f64,
) -> Result<CoedgePcurveMoves, CodecError> {
    let loop_surfaces = surfaces_of_loops(&brep.faces, &brep.loops);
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
                    let own = edge
                        .tolerance
                        .map_or(linear, cadmpeg_ir::scalar::PositiveLength::get);
                    let allowed = [chart_tolerance + fit_tolerance + own, own];
                    match (curve, pcurves.get(&used.pcurve), ends) {
                        (Some(curve), Some(pcurve), Some(ends)) => {
                            let task_index = eval_tasks.len();
                            let interval = used.parameter_range.map_or_else(
                                || {
                                    edge.param_range()
                                        .map(cadmpeg_ir::scalar::FiniteVector::get)
                                },
                                |range| Some(range.endpoints()),
                            );
                            let span = (ends, interval);
                            eval_tasks.push((curve, &pcurve.geometry, cache, allowed, span));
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
                            &(curve, pcurve_geom, cache, [allowed, own], (ends, interval)): &(
        &cadmpeg_ir::geometry::CurveGeometry,
        &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
        &cadmpeg_ir::geometry::nurbs::NurbsSurface,
        [f64; 2],
        EdgeSpan,
    )| {
        let inside = (ends, interval);
        if curve.solved().is_none() {
            return Ok(ends_reach_on_cache(ctx, pcurve_geom, cache, own, inside)?
                .then(|| pcurve_geom.clone()));
        }
        // A pcurve that goes on past its edge has no end of its own at a
        // vertex, so its edge is held to its own tolerance alone.
        let mut attempts = vec![(allowed, (ends, None))];
        attempts.extend(interval.map(|_| (own, inside)));
        for (allowed, span) in attempts {
            let run = || pcurve_on_cache(ctx, curve, pcurve_geom, cache, allowed, Some(span));
            let restated = match solves {
                Some(solves) => solves
                    .pcurve_on_cache(ctx, (curve, pcurve_geom, cache, allowed, Some(span)), run)?
                    .map(|restated| (*restated).clone()),
                None => run()?,
            };
            if restated.is_some() {
                return Ok::<_, CodecError>(restated);
            }
        }
        Ok(None)
    };
    let eval_results = if eval_tasks.len() >= 16 {
        super::ordered_on_workers(ctx, solves, MAX_FIT_WORKERS, &eval_tasks, |ctx, task| {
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
        insert_consistent_option(&mut outcomes, pcurve_id, restated);
    }
    Ok(CoedgePcurveMoves {
        coedges,
        restated: outcomes
            .into_iter()
            .filter_map(|(id, geometry)| Some((id.clone(), geometry?)))
            .collect(),
    })
}

fn ends_reach_on_cache(
    ctx: &DecodeContext<'_>,
    geometry: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
    cache: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    allowed: f64,
    (ends, interval): EdgeSpan,
) -> Result<bool, CodecError> {
    if !matches!(
        geometry,
        cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { .. }
    ) {
        return Ok(false);
    }
    let Some(domain) = geometry.parameter_domain(ctx)? else {
        return Ok(false);
    };
    let [low, high] = domain.endpoints();
    let mut images = [None; 2];
    let interval = interval.unwrap_or([low, high]);
    for (image, parameter) in images.iter_mut().zip(interval) {
        let parameter = parameter.clamp(low, high);
        if let Some(uv) = finite(decode::pcurve_uv(ctx, geometry, parameter))? {
            *image = finite(decode::nurbs_surface_point(
                ctx,
                cache,
                uv.get().u,
                uv.get().v,
            ))?;
        }
    }
    let [Some(first), Some(last)] = images else {
        return Ok(false);
    };
    let reaches = |a: cadmpeg_ir::math::Point3, b: cadmpeg_ir::math::Point3| {
        first.get().distance(a) <= allowed && last.get().distance(b) <= allowed
    };
    Ok(reaches(ends[0], ends[1]) || reaches(ends[1], ends[0]))
}

fn pcurve_on_cache(
    ctx: &DecodeContext<'_>,
    chart: &cadmpeg_ir::geometry::CurveGeometry,
    geometry: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
    cache: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    allowed: f64,
    span: Option<EdgeSpan>,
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
    let periods = cache.parameter_periods();
    let mut poles: Vec<cadmpeg_ir::scalar::FinitePoint2> = Vec::with_capacity(points.len());
    let mut seed = None;
    for index in 0..points.len() {
        let Some(&parameter) = knots.get(index + 1) else {
            return Ok(None);
        };
        let Some(point) = finite(decode::curve_point(ctx, chart, parameter))? else {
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
        let Some(image) = finite(decode::nurbs_surface_point(
            ctx,
            cache,
            uv.get().u,
            uv.get().v,
        ))?
        else {
            return Ok(None);
        };
        if image.get().distance(point.get()) > allowed {
            return Ok(None);
        }
        seed = Some(uv.get());
        let lifted = if let Some(previous) = poles.last() {
            let point = lifted(uv.get(), previous.get(), periods);
            let Some(lifted) = cadmpeg_ir::scalar::FinitePoint2::new(point) else {
                return Ok(None);
            };
            lifted
        } else {
            uv
        };
        poles.push(lifted);
    }
    let restated = PcurveNurbs::new(
        1,
        nurbs.knots().clone(),
        PcurveNurbsPoles::Polynomial { points: poles },
        false,
    )
    .ok()
    .map(|nurbs| PcurveGeometry::Nurbs { nurbs });
    if let (Some(span), Some(pcurve)) = (span, &restated) {
        if !ends_reach_on_cache(ctx, pcurve, cache, allowed, span)? {
            return Ok(None);
        }
    }
    Ok(restated)
}

// resource-cap: MAX_BLEND_NESTING = 4
const MAX_BLEND_NESTING: usize = 3;

pub(super) type RollingMemo<'a, 'ctx> = std::cell::RefCell<
    std::collections::HashMap<
        (&'a cadmpeg_ir::ids::ProceduralSurfaceId, usize),
        Option<std::rc::Rc<super::super::blend_fit::BlendGeometry<'a, 'ctx>>>,
    >,
>;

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

pub(super) struct RollingIndex<'a> {
    surfaces: HashMap<&'a cadmpeg_ir::ids::SurfaceId, &'a cadmpeg_ir::geometry::SurfaceGeometry>,
    blends: HashMap<
        &'a cadmpeg_ir::ids::ProceduralSurfaceId,
        &'a cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload,
    >,
    offsets:
        HashMap<&'a cadmpeg_ir::ids::ProceduralSurfaceId, (&'a cadmpeg_ir::ids::SurfaceId, f64)>,
    spines: HashMap<
        &'a cadmpeg_ir::ids::ProceduralSurfaceId,
        std::borrow::Cow<'a, cadmpeg_ir::geometry::CurveGeometry>,
    >,
    cached: HashMap<&'a cadmpeg_ir::ids::SurfaceId, cadmpeg_ir::geometry::SurfaceGeometry>,
    offset_bases:
        Option<&'a HashMap<cadmpeg_ir::ids::SurfaceId, cadmpeg_ir::geometry::SurfaceGeometry>>,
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
        let offsets: HashMap<_, _> = brep_procedural_surfaces
            .iter()
            .filter_map(|procedural| match procedural.definition() {
                ProceduralSurfaceDefinition::Offset(offset) => {
                    Some((&procedural.id, (offset.support(), offset.distance().get())))
                }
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
            offsets,
            offset_bases: None,
            nested_spines: spines.clone(),
            spines,
            cached,
        }
    }

    fn offset_lineage(
        &self,
        surface: &cadmpeg_ir::ids::SurfaceId,
    ) -> Option<(&'a cadmpeg_ir::geometry::SurfaceGeometry, f64)> {
        use cadmpeg_ir::eval::swept::{walk_offset_lineage, OffsetStep};
        use cadmpeg_ir::geometry::SurfaceGeometry;
        let Ok(result) = walk_offset_lineage(
            surface,
            cadmpeg_ir::eval::swept::MAX_OFFSET_DEPTH + 1,
            |current| -> Result<_, std::convert::Infallible> {
                Ok(match self.surfaces.get(current) {
                    Some(geometry @ SurfaceGeometry::Solved(_)) => OffsetStep::Base(*geometry),
                    Some(SurfaceGeometry::Procedural {
                        construction,
                        cache: None,
                    }) => match self.offsets.get(construction) {
                        Some(&(support, distance)) => OffsetStep::Offset { support, distance },
                        None => self
                            .offset_bases
                            .and_then(|bases| bases.get(current))
                            .map_or(OffsetStep::Stop, OffsetStep::Base),
                    },
                    _ => OffsetStep::Stop,
                })
            },
        );
        result
    }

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
                        } else if self.hash_offset_lineage(key, surface_id)? {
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

    fn hash_offset_lineage(
        &self,
        key: &mut CompactInputKey,
        surface_id: &cadmpeg_ir::ids::SurfaceId,
    ) -> Option<bool> {
        let Some((base, distance)) = self.offset_lineage(surface_id) else {
            return Some(false);
        };
        key.add([2].into_iter())?;
        key.surface_geometry(base)?;
        key.numbers(&[distance])?;
        Some(true)
    }

    fn walk_surface_side(
        &self,
        key: &mut CompactInputKey,
        surface_id: &cadmpeg_ir::ids::SurfaceId,
        depth: usize,
        policy: SideWalkPolicy<'_, '_>,
    ) -> Option<()> {
        use cadmpeg_ir::geometry::SurfaceGeometry;
        let allow_uncached = match policy {
            SideWalkPolicy::Face { .. } => true,
            SideWalkPolicy::Fit {
                allow_uncached_non_blend,
                ..
            } => allow_uncached_non_blend,
        };
        match self.surfaces.get(surface_id) {
            None => match policy {
                SideWalkPolicy::Face { .. } => key.add([0].into_iter()),
                SideWalkPolicy::Fit { .. } => None,
            },
            Some(SurfaceGeometry::Solved(solved)) => {
                key.add([1].into_iter())?;
                key.surface(solved)
            }
            Some(SurfaceGeometry::Procedural {
                construction,
                cache,
            }) => {
                if !self.blends.contains_key(construction) {
                    return match cache {
                        Some(cache) => {
                            key.add([2, 1].into_iter())?;
                            key.surface(cache)
                        }
                        None if allow_uncached => {
                            key.add([2].into_iter())?;
                            if !self.hash_offset_lineage(key, surface_id)? {
                                key.add([0].into_iter())?;
                            }
                            Some(())
                        }
                        None => None,
                    };
                }
                key.add([2, u64::from(cache.is_some()), 1].into_iter())?;
                if let Some(cache) = cache {
                    key.surface(cache)?;
                }
                self.walk_blend_inputs(key, construction, depth, policy)
            }
        }
    }

    fn walk_blend_inputs(
        &self,
        key: &mut CompactInputKey,
        id: &cadmpeg_ir::ids::ProceduralSurfaceId,
        depth: usize,
        policy: SideWalkPolicy<'_, '_>,
    ) -> Option<()> {
        use cadmpeg_ir::geometry::blends::BlendRadiusLaw;
        if depth > MAX_BLEND_NESTING {
            return None;
        }
        let blend = self.blends.get(id)?;
        let BlendRadiusLaw::Constant { signed_radius } = blend.radius() else {
            return None;
        };
        if signed_radius.magnitude().get() == 0.0 {
            let allow_zero = match policy {
                SideWalkPolicy::Face {
                    allow_zero_radius_pair,
                    ..
                }
                | SideWalkPolicy::Fit {
                    allow_zero_radius_pair,
                    ..
                } => allow_zero_radius_pair,
            };
            if !allow_zero {
                return None;
            }
            match self.spines.get(id) {
                Some(edge) => {
                    key.add([1].into_iter())?;
                    key.curve(edge)?;
                }
                None => key.add([0].into_iter())?,
            }
            if let Some([first, second]) = self.solved_support_pair(id) {
                key.add([3].into_iter())?;
                key.surface_geometry(first)?;
                return key.surface_geometry(second);
            }
            key.add([4].into_iter())?;
            let child_policy = match policy {
                SideWalkPolicy::Face {
                    surface_edges,
                    face_edges,
                    ..
                } => SideWalkPolicy::Face {
                    surface_edges,
                    face_edges,
                    allow_adjacent: false,
                    allow_zero_radius_pair: false,
                },
                SideWalkPolicy::Fit {
                    allow_uncached_non_blend,
                    ..
                } => SideWalkPolicy::Fit {
                    allow_zero_radius_pair: false,
                    allow_uncached_non_blend,
                },
            };
            for support in blend.supports() {
                let Some(support) = support.as_ref() else {
                    key.add([0].into_iter())?;
                    continue;
                };
                key.add([1].into_iter())?;
                if let SideWalkPolicy::Face {
                    surface_edges,
                    face_edges,
                    allow_adjacent: true,
                    ..
                } = policy
                {
                    let is_adj = surface_edges
                        .get(&support.surface)
                        .is_some_and(|edges| !edges.is_disjoint(face_edges));
                    key.add([u64::from(is_adj)].into_iter())?;
                }
                self.walk_surface_side(key, &support.surface, depth, child_policy)?;
            }
            return Some(());
        }
        key.add([7].into_iter())?;
        key.numbers(&[signed_radius.get()])?;
        match policy {
            SideWalkPolicy::Face { .. } => {
                let Some(spine) = self
                    .nested_spines
                    .get(id)
                    .filter(|spine| spine.solved().is_some())
                else {
                    return key.add([0].into_iter());
                };
                key.add([1].into_iter())?;
                key.curve(spine)?;
            }
            SideWalkPolicy::Fit { .. } => {
                let Some(spine) = self.spines.get(id) else {
                    return key.add([8].into_iter());
                };
                key.curve(spine)?;
                let Some(nested) = self.nested_spines.get(id) else {
                    return key.add([9].into_iter());
                };
                if std::ptr::eq(spine.as_ref(), nested.as_ref()) {
                    key.add([0].into_iter())?;
                } else {
                    key.add([1].into_iter())?;
                    key.curve(nested)?;
                }
            }
        }
        let child_policy = match policy {
            SideWalkPolicy::Face {
                surface_edges,
                face_edges,
                allow_zero_radius_pair,
                ..
            } => SideWalkPolicy::Face {
                surface_edges,
                face_edges,
                allow_adjacent: false,
                allow_zero_radius_pair,
            },
            SideWalkPolicy::Fit { .. } => policy,
        };
        for support in blend.supports() {
            let Some(support) = support.as_ref() else {
                key.add([0].into_iter())?;
                continue;
            };
            key.add([1].into_iter())?;
            self.walk_surface_side(key, &support.surface, depth + 1, child_policy)?;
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
        let policy = SideWalkPolicy::Face {
            surface_edges,
            face_edges,
            allow_adjacent,
            allow_zero_radius_pair: true,
        };
        self.walk_surface_side(key, surface_id, depth, policy)
    }

    fn blend_inputs(
        &self,
        key: &mut CompactInputKey,
        id: &cadmpeg_ir::ids::ProceduralSurfaceId,
        depth: usize,
        allow_zero_radius_pair: bool,
        allow_uncached_non_blend: bool,
    ) -> Option<()> {
        let policy = SideWalkPolicy::Fit {
            allow_zero_radius_pair,
            allow_uncached_non_blend,
        };
        self.walk_blend_inputs(key, id, depth, policy)
    }

    /// Reads each surface in `patches` as its patch.
    fn with_swept_patches(
        mut self,
        patches: &'a HashMap<cadmpeg_ir::ids::SurfaceId, cadmpeg_ir::geometry::SurfaceGeometry>,
    ) -> Self {
        for (surface, patch) in patches {
            if let Some(geometry) = self.surfaces.get_mut(surface) {
                *geometry = patch;
            }
        }
        self
    }

    /// Reads the surface under an offset as its patch in `bases`.
    fn with_offset_bases(
        mut self,
        bases: &'a HashMap<cadmpeg_ir::ids::SurfaceId, cadmpeg_ir::geometry::SurfaceGeometry>,
    ) -> Self {
        self.offset_bases = Some(bases);
        self
    }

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

/// Selects the key-shape options for [`RollingIndex::walk_blend_inputs`].
#[derive(Clone, Copy)]
enum SideWalkPolicy<'a, 's> {
    Face {
        surface_edges:
            &'a HashMap<&'s cadmpeg_ir::ids::SurfaceId, HashSet<&'s cadmpeg_ir::ids::EdgeId>>,
        face_edges: &'a HashSet<&'s cadmpeg_ir::ids::EdgeId>,
        allow_adjacent: bool,
        allow_zero_radius_pair: bool,
    },
    Fit {
        allow_zero_radius_pair: bool,
        allow_uncached_non_blend: bool,
    },
}

pub(super) struct RollingSides<'a, 'ctx> {
    pub(super) ctx: &'a DecodeContext<'ctx>,
    pub(super) index: &'a RollingIndex<'a>,
    pub(super) solved_spines: &'a super::super::blend_fit::SolvedSpines,
}

impl<'a, 'ctx> RollingSides<'a, 'ctx> {
    fn side(
        &'a self,
        surface: &cadmpeg_ir::ids::SurfaceId,
        spine: &cadmpeg_ir::geometry::CurveGeometry,
        points: FacePoints<'_>,
        depth: usize,
        memo: &RollingMemo<'a, 'ctx>,
    ) -> Result<Option<super::super::blend_fit::Side<'a, 'ctx>>, CodecError> {
        use super::super::blend_fit::{Side, Wedge};
        use cadmpeg_ir::geometry::SurfaceGeometry;
        match self.index.surfaces.get(surface) {
            Some(geometry @ SurfaceGeometry::Solved(_)) => Ok(Some(Side::Surface(geometry))),
            Some(SurfaceGeometry::Procedural { construction, .. }) => {
                if let Some(members) = self.index.solved_support_pair(construction) {
                    return Ok(Wedge::new(self.ctx, spine, members, points)?
                        .map(Box::new)
                        .map(Side::Wedge));
                }
                Ok(match self.blend(construction, points, depth + 1, memo)? {
                    Some(blend) => Some(Side::Blend(blend)),
                    None => self
                        .index
                        .cached
                        .get(surface)
                        .map(Side::Surface)
                        .or_else(|| {
                            self.index
                                .offset_lineage(surface)
                                .map(|(base, distance)| Side::Offset { base, distance })
                        }),
                })
            }
            _ => Ok(None),
        }
    }

    /// The curve that a support of radius zero stands for, where the ball rolls
    /// on it. Two analytic surfaces that meet there are a [`Wedge`] instead.
    ///
    /// [`Wedge`]: super::super::blend_fit::Wedge
    fn edge(
        &self,
        surface: &cadmpeg_ir::ids::SurfaceId,
        spine: &cadmpeg_ir::geometry::CurveGeometry,
        radius: f64,
        points: FacePoints<'_>,
    ) -> Result<Option<super::super::blend_fit::Side<'a, 'ctx>>, CodecError> {
        use super::super::blend_fit::{analytic, rolled_edge};
        use cadmpeg_ir::geometry::SurfaceGeometry;
        let index = self.index;
        let Some(SurfaceGeometry::Procedural { construction, .. }) = index.surfaces.get(surface)
        else {
            return Ok(None);
        };
        if index.pair_members(construction).is_none()
            || index
                .solved_support_pair(construction)
                .is_some_and(|pair| pair.into_iter().all(analytic))
        {
            return Ok(None);
        }
        let Some(edge) = index
            .spines
            .get(construction)
            .filter(|edge| edge.solved().is_some())
        else {
            return Ok(None);
        };
        rolled_edge(self.ctx, spine, edge, radius, points, self.solved_spines)
    }

    pub(super) fn pair_support(
        &self,
        surface: &cadmpeg_ir::ids::SurfaceId,
        spine: &cadmpeg_ir::geometry::CurveGeometry,
        signed_radius: cadmpeg_ir::scalar::Length,
        points: FacePoints<'_>,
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
                points,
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

    pub(super) fn candidates(
        &'a self,
        surface: &cadmpeg_ir::ids::SurfaceId,
        spine: &cadmpeg_ir::geometry::CurveGeometry,
        points: FacePoints<'_>,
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
                        let Some(side) = self.side(member, spine, points, depth, memo)? else {
                            return Ok(None);
                        };
                        sides.push(side);
                    }
                    return Ok(Some(sides));
                }
            }
        }
        Ok(self
            .side(surface, spine, points, depth, memo)?
            .map(|side| vec![side]))
    }

    fn blend(
        &'a self,
        construction: &cadmpeg_ir::ids::ProceduralSurfaceId,
        points: FacePoints<'_>,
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
                let radius = signed_radius.magnitude().get();
                if let Some(edge) = self.edge(&support.surface, spine, radius, points)? {
                    sides[slot].push(edge);
                    continue;
                }
                let Some(candidates) =
                    self.candidates(&support.surface, spine, points, depth, memo)?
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

fn conic_full_turn_nurbs(
    center: cadmpeg_ir::math::Point3,
    frame: &cadmpeg_ir::scalar::OrthonormalFrame3,
    [major_radius, minor_radius]: [f64; 2],
) -> Option<cadmpeg_ir::geometry::nurbs::NurbsCurve> {
    use cadmpeg_ir::geometry::nurbs::{arc::RationalArc, NurbsCurve};
    let turn = [0.0, std::f64::consts::TAU];
    let major = frame.reference().as_raw().scale(major_radius);
    let minor = frame.binormal().as_raw().scale(minor_radius);
    let (degree, knots, poles, _) = RationalArc::circular(turn, turn)?
        .curve(center, major, minor)
        .ok()?
        .into_parts();
    NurbsCurve::new(degree, knots, poles, true).ok()
}

/// A patch of each linear sweep of `brep` that has no solved cache. The sweep
/// has no bounds along its direction; its patch passes the box round every
/// vertex and every solved B-spline curve of `brep` by the diagonal of that box
/// and the diameter of the largest ball. See [`rolled_directrix`] for the ends of
/// its directrix.
fn swept_support_patches(
    brep: &ProjectedBrep,
) -> HashMap<cadmpeg_ir::ids::SurfaceId, cadmpeg_ir::geometry::SurfaceGeometry> {
    let curves: HashMap<_, _> = brep
        .curves
        .iter()
        .map(|curve| (&curve.id, &curve.geometry))
        .collect();
    swept_patches(
        &brep.surfaces,
        &brep.procedural_surfaces,
        &curves,
        brep.points.iter().map(|point| point.position().get()),
    )
}

fn swept_patches(
    surfaces: &[cadmpeg_ir::geometry::Surface],
    procedural_surfaces: &[cadmpeg_ir::geometry::ProceduralSurface],
    curves: &HashMap<&cadmpeg_ir::ids::CurveId, &cadmpeg_ir::geometry::CurveGeometry>,
    points: impl Iterator<Item = cadmpeg_ir::math::Point3>,
) -> HashMap<cadmpeg_ir::ids::SurfaceId, cadmpeg_ir::geometry::SurfaceGeometry> {
    use cadmpeg_ir::geometry::{
        procedural_surfaces::ProceduralSurfaceDefinition, SolvedCurveGeometry, SurfaceGeometry,
    };
    use cadmpeg_ir::math::Point3;

    let sweeps: HashMap<_, _> = procedural_surfaces
        .iter()
        .filter_map(|procedural| match procedural.definition() {
            ProceduralSurfaceDefinition::LinearSweep(sweep) => Some((&procedural.id, sweep)),
            _ => None,
        })
        .collect();
    let largest_radius = largest_ball(procedural_surfaces);
    if sweeps.is_empty() {
        return HashMap::default();
    }
    let poles = curves.values().flat_map(|curve| match curve.solved() {
        Some(SolvedCurveGeometry::Nurbs(nurbs)) => nurbs.pole_rows().raw_points(),
        _ => Vec::new(),
    });
    let Some([low, high]) = bounds(points.chain(poles)) else {
        return HashMap::default();
    };
    let margin = low.distance(high) + 2.0 * largest_radius;
    let corners: Vec<_> = [low.x, high.x]
        .into_iter()
        .flat_map(|x| [low.y, high.y].map(|y| (x, y)))
        .flat_map(|(x, y)| [low.z, high.z].map(|z| Point3::new(x, y, z)))
        .collect();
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
            let sweep = sweeps.get(construction)?;
            let patch = linear_sweep_patch(
                &rolled_directrix(curves.get(sweep.directrix())?.solved()?, largest_radius),
                sweep.direction().get(),
                &corners,
                margin,
            )?;
            Some((surface.id.clone(), SurfaceGeometry::Solved(patch)))
        })
        .collect()
}

/// The corners of the box around `points`.
fn bounds(
    points: impl Iterator<Item = cadmpeg_ir::math::Point3>,
) -> Option<[cadmpeg_ir::math::Point3; 2]> {
    use cadmpeg_ir::math::Point3;
    points
        .map(|point| [point; 2])
        .reduce(|[low, high], [p, q]| {
            [
                Point3::new(low.x.min(p.x), low.y.min(p.y), low.z.min(p.z)),
                Point3::new(high.x.max(q.x), high.y.max(q.y), high.z.max(q.z)),
            ]
        })
}

/// The radius of the largest constant-radius ball of `surfaces`, or zero.
fn largest_ball(surfaces: &[cadmpeg_ir::geometry::ProceduralSurface]) -> f64 {
    use cadmpeg_ir::geometry::{
        blends::BlendRadiusLaw, procedural_surfaces::ProceduralSurfaceDefinition,
    };
    surfaces
        .iter()
        .filter_map(|procedural| match procedural.definition() {
            ProceduralSurfaceDefinition::Blend(blend) => match blend.radius() {
                BlendRadiusLaw::Constant { signed_radius } => Some(signed_radius.magnitude().get()),
                _ => None,
            },
            _ => None,
        })
        .fold(0.0, f64::max)
}

/// The least speed of a border against its fastest point, below which the wall
/// has no common way to go on there.
const LEAST_BORDER_SPEED: f64 = 0.1;
/// The relative spread of the weight ratios across a border that still counts as
/// one ratio.
const WEIGHT_RATIO_SPREAD: f64 = 1.0e-12;

/// The B-spline wall `surface` with a straight piece of at least `length` past
/// each open border, along the tangents that cross the border. The stored part
/// keeps its shape and its parameters. `None` where no border goes on.
fn continued_wall(
    surface: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    length: f64,
) -> Option<cadmpeg_ir::geometry::SolvedSurfaceGeometry> {
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

    let SolvedSurfaceGeometry::Nurbs(stored) = surface else {
        return None;
    };
    let mut wall = stored.clone();
    let mut goes_on = false;
    for _ in 0..2 {
        if let Some(longer) = continued_columns(&wall, length) {
            wall = longer;
            goes_on = true;
        }
        wall.transpose_parameter_axes();
    }
    goes_on.then_some(SolvedSurfaceGeometry::Nurbs(wall))
}

/// [`continued_wall`] past the two ends of v. The weights across a border must
/// have one ratio: only then is the tangent plane there a B-spline again.
fn continued_columns(
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    length: f64,
) -> Option<cadmpeg_ir::geometry::nurbs::NurbsSurface> {
    use cadmpeg_ir::geometry::nurbs::{
        NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes,
    };
    use cadmpeg_ir::math::Point3;

    let degree = usize::try_from(surface.v_degree()).ok()?;
    let knots = surface.v_knots().as_slice();
    let count = surface.v_count();
    if surface.v_periodic() || !(length > 0.0 && length.is_finite()) || count <= degree {
        return None;
    }
    let (first, last) = (*knots.first()?, *knots.last()?);
    let clamped = knots.len() == count + degree + 1
        && knots[..=degree].iter().all(|&knot| knot == first)
        && knots[count..].iter().all(|&knot| knot == last);
    let points: Vec<Vec<Point3>> = surface
        .control_grid()
        .iter()
        .map(|row| row.iter().map(|point| point.get()).collect())
        .collect();
    if !clamped || points.iter().all(|row| row[0] == row[count - 1]) {
        return None;
    }
    let weights: Option<Vec<Vec<f64>>> = match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { .. } => None,
        NurbsPoleGrid::Rational { rows } => Some(
            rows.iter()
                .map(|row| row.iter().map(|pole| pole.weight.get()).collect())
                .collect(),
        ),
    };
    let steps = surface.v_degree();
    // The poles of each row after `end` on the straight piece, nearest first,
    // and the span of the piece.
    let piece = |end: usize, inner: usize, span: f64| -> Option<(Vec<Vec<Point3>>, f64)> {
        let ratios: Vec<f64> = match &weights {
            None => vec![1.0],
            Some(weights) => weights.iter().map(|row| row[inner] / row[end]).collect(),
        };
        let ratio = *ratios.first()?;
        if ratios
            .iter()
            .any(|other| (other - ratio).abs() > WEIGHT_RATIO_SPREAD * ratio.abs())
        {
            return None;
        }
        let speeds = points
            .iter()
            .map(|row| f64::from(steps) * row[end].distance(row[inner]) * ratio / span);
        let (slowest, fastest) = speeds.fold((f64::INFINITY, 0.0_f64), |(low, high), speed| {
            (low.min(speed), high.max(speed))
        });
        if !(fastest > 0.0 && fastest.is_finite() && slowest >= LEAST_BORDER_SPEED * fastest) {
            return None;
        }
        let long = length / slowest;
        let rows = points
            .iter()
            .map(|row| {
                let out = row[end].vector_from(row[inner]);
                (1..=steps)
                    .map(|step| row[end].translated(out, ratio * long * f64::from(step) / span))
                    .collect()
            })
            .collect();
        Some((rows, long))
    };
    let before = piece(0, 1, knots[degree + 1] - first);
    let after = piece(count - 1, count - 2, last - knots[count - 1]);
    if before.is_none() && after.is_none() {
        return None;
    }
    let mut long_knots = knots.to_vec();
    let mut long_points = points;
    let mut long_weights = weights;
    if let Some((rows, long)) = before {
        for (row, mut piece) in long_points.iter_mut().zip(rows) {
            piece.reverse();
            piece.append(row);
            *row = piece;
        }
        for row in long_weights.iter_mut().flatten() {
            let ends = std::iter::repeat_n(row[0], degree);
            *row = ends.chain(row.iter().copied()).collect();
        }
        long_knots = std::iter::repeat_n(first - long, degree + 1)
            .chain(knots[1..].iter().copied())
            .collect();
    }
    if let Some((rows, long)) = after {
        for (row, piece) in long_points.iter_mut().zip(rows) {
            row.extend(piece);
        }
        for row in long_weights.iter_mut().flatten() {
            let end = *row.last()?;
            row.extend(std::iter::repeat_n(end, degree));
        }
        long_knots.pop();
        long_knots.extend(std::iter::repeat_n(last + long, degree + 1));
    }
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(
            surface.u_degree(),
            surface.u_knots().as_slice().to_vec(),
            surface.u_periodic(),
        ),
        NurbsSurfaceAxis::new(steps, long_knots, false),
        NurbsSurfaceLanes::new(long_points, long_weights),
        surface.normal_reversed(),
    )
    .ok()
}

/// The directrix of a linear sweep that a ball of `radius` rolls on. An open
/// B-spline goes on straight past its ends, here by the ball's diameter: a ball
/// that rolls to the end of a face touches the sweep there.
fn rolled_directrix(
    directrix: &cadmpeg_ir::geometry::SolvedCurveGeometry,
    radius: f64,
) -> std::borrow::Cow<'_, cadmpeg_ir::geometry::SolvedCurveGeometry> {
    use cadmpeg_ir::geometry::SolvedCurveGeometry;
    use std::borrow::Cow;
    let continued = match directrix {
        SolvedCurveGeometry::Nurbs(curve) => continued_straight(curve, 2.0 * radius),
        _ => None,
    };
    continued.map_or(Cow::Borrowed(directrix), |curve| {
        Cow::Owned(SolvedCurveGeometry::Nurbs(curve))
    })
}

/// The clamped, open `curve` with a straight piece of `length` at each end along
/// the tangent there. Its parameters on the stored part stay, and it runs on at
/// the speed it has at the end. `None` where an end has no tangent.
pub(crate) fn continued_straight(
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    length: f64,
) -> Option<cadmpeg_ir::geometry::nurbs::NurbsCurve> {
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3, WeightedPole};
    use cadmpeg_ir::math::Point3;

    let degree = usize::try_from(curve.degree()).ok()?;
    let knots = curve.knots().as_slice();
    let points = curve.pole_rows().raw_points();
    let count = points.len();
    if curve.periodic() || !(length > 0.0 && length.is_finite()) || count <= degree {
        return None;
    }
    let (first, last) = (knots[0], knots[knots.len() - 1]);
    let clamped = knots.len() == count + degree + 1
        && knots[..=degree].iter().all(|&knot| knot == first)
        && knots[count..].iter().all(|&knot| knot == last);
    if !clamped || points[0] == points[count - 1] {
        return None;
    }
    let weights: Option<Vec<_>> = match curve.pole_rows() {
        NurbsPoles3::Rational { points } => Some(points.iter().map(|pole| pole.weight).collect()),
        NurbsPoles3::Polynomial { .. } => None,
    };
    let steps = curve.degree();
    // The poles after `end` on the straight piece, nearest first, and its span.
    let piece = |end: usize, inner: usize, span: f64| -> Option<(Vec<Point3>, f64)> {
        let out = points[end].vector_from(points[inner]);
        let reach = out.norm();
        let ratio = weights
            .as_ref()
            .map_or(1.0, |weights| weights[inner].get() / weights[end].get());
        let speed = f64::from(steps) * reach * ratio / span;
        if !(reach > 0.0 && speed > 0.0 && speed.is_finite()) {
            return None;
        }
        let poles = (1..=steps)
            .map(|step| {
                let along = length * f64::from(step) / (f64::from(steps) * reach);
                let end = points[end];
                Point3::new(
                    end.x + out.x * along,
                    end.y + out.y * along,
                    end.z + out.z * along,
                )
            })
            .collect();
        Some((poles, length / speed))
    };
    let (mut before, low) = piece(0, 1, knots[degree + 1] - first)?;
    let (after, high) = piece(count - 1, count - 2, last - knots[count - 1])?;
    before.reverse();
    let long_knots: Vec<_> = knots[..=degree]
        .iter()
        .map(|knot| knot - low)
        .chain(knots[1..count + degree].iter().copied())
        .chain(knots[count..].iter().map(|knot| knot + high))
        .collect();
    let long_points = [before, points, after].concat();
    let poles = match weights {
        None => NurbsPoles3::Polynomial {
            points: long_points,
        },
        Some(weights) => {
            let ends = [weights[0], weights[count - 1]];
            let long_weights = std::iter::repeat_n(ends[0], degree)
                .chain(weights)
                .chain(std::iter::repeat_n(ends[1], degree));
            NurbsPoles3::Rational {
                points: long_points
                    .into_iter()
                    .zip(long_weights)
                    .map(|(point, weight)| WeightedPole { point, weight })
                    .collect(),
            }
        }
    };
    NurbsCurve::new(curve.degree(), long_knots, poles, false).ok()
}

pub(crate) fn linear_sweep_patch(
    directrix: &cadmpeg_ir::geometry::SolvedCurveGeometry,
    direction: cadmpeg_ir::math::Vector3,
    vertices: &[cadmpeg_ir::math::Point3],
    margin: f64,
) -> Option<cadmpeg_ir::geometry::SolvedSurfaceGeometry> {
    use cadmpeg_ir::geometry::nurbs::NurbsSurface;
    use cadmpeg_ir::geometry::SolvedCurveGeometry;
    use cadmpeg_ir::scalar::UnitVector3;
    let (unit, _) = UnitVector3::normalized_with_length(direction)?;
    let profile = match directrix {
        SolvedCurveGeometry::Nurbs(curve) => curve.clone(),
        SolvedCurveGeometry::Circle(circle) => {
            let radius = circle.radius().get();
            conic_full_turn_nurbs(circle.center().get(), circle.frame(), [radius; 2])?
        }
        SolvedCurveGeometry::Ellipse(ellipse) => conic_full_turn_nurbs(
            ellipse.center().get(),
            ellipse.frame(),
            [ellipse.major_radius().get(), ellipse.minor_radius().get()],
        )?,
        _ => return None,
    };
    let [low, high] = profile.sweep_window(unit, vertices)?;
    let (start, end) = (low - margin, high + margin);
    (start.is_finite() && end.is_finite() && start < end).then_some(())?;
    NurbsSurface::extruded(&profile, *unit.as_raw(), [start, end])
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
/// The planar, cylindrical, cone and torus, spherical, and NURBS passes run in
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
        solves,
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
    let revolved = super::derive_revolved_pcurves_with_lookup(
        &lookup,
        &brep.coedges,
        policy,
        scope_role,
        ["revolved-circle:", "cone-generator:"],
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
        solves,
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

#[derive(Copy, Clone)]
enum StageMode {
    /// Leave ranges untouched, drop malformed ranges, and extend `coedge.pcurves`.
    Append,
    /// Reverse ranges on reversed coedges, return `Malformed` on invalid ranges,
    /// and replace `coedge.pcurves`.
    ReplaceReversed,
}

fn stage_derived_pcurves(
    pcurves: &mut Vec<super::Pcurve>,
    coedges: &mut [cadmpeg_ir::topology::Coedge],
    annotations: &mut AnnotationBuilder,
    hooks: &mut dyn super::EdgeAdmission,
    items: Vec<(usize, super::Pcurve, Option<[f64; 2]>)>,
    mode: StageMode,
) -> Result<(), CodecError> {
    if items.is_empty() {
        return Ok(());
    }
    let mut uses = Vec::with_capacity(items.len());
    for (index, pcurve, range) in items {
        let against = matches!(mode, StageMode::ReplaceReversed)
            && coedges
                .get(index)
                .is_some_and(|coedge| coedge.sense == cadmpeg_ir::topology::Sense::Reversed);
        let parameter_range = range
            .map(|[low, high]| {
                let ordered = if against { [high, low] } else { [low, high] };
                cadmpeg_ir::scalar::DirectedParameterRange::new(ordered)
            })
            .transpose();
        let parameter_range = match mode {
            StageMode::ReplaceReversed => parameter_range.map_err(CodecError::malformed)?,
            StageMode::Append => parameter_range.ok().flatten(),
        };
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
            match mode {
                StageMode::ReplaceReversed => coedge.pcurves = use_.uses,
                StageMode::Append => coedge.pcurves.extend(use_.uses),
            }
        }
    }
    Ok(())
}

fn stage_derived_uses(
    pcurves: &mut Vec<super::Pcurve>,
    coedges: &mut [cadmpeg_ir::topology::Coedge],
    annotations: &mut AnnotationBuilder,
    hooks: &mut dyn super::EdgeAdmission,
    derived: Vec<(usize, super::Pcurve, Option<[f64; 2]>)>,
) -> Result<(), CodecError> {
    stage_derived_pcurves(
        pcurves,
        coedges,
        annotations,
        hooks,
        derived,
        StageMode::Append,
    )
}

fn stage_nurbs_derived(
    pcurves: &mut Vec<super::Pcurve>,
    coedges: &mut [cadmpeg_ir::topology::Coedge],
    annotations: &mut AnnotationBuilder,
    hooks: &mut dyn super::EdgeAdmission,
    derived: Vec<super::DerivedNurbsPcurve>,
) -> Result<(), CodecError> {
    let items = derived
        .into_iter()
        .map(|record| {
            let range = record
                .pcurve
                .parameter_range()
                .map(cadmpeg_ir::scalar::FiniteVector::get);
            (record.coedge, record.pcurve, range)
        })
        .collect();
    stage_derived_pcurves(
        pcurves,
        coedges,
        annotations,
        hooks,
        items,
        StageMode::ReplaceReversed,
    )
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
                cadmpeg_core::decode::insert_unique(&mut owners, construction, curve);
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
            let key = solves.and_then(|_| {
                CompactInputKey::from_support_endpoints(&index, owner, context, tolerance)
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
            let miss_results = super::ordered_on_workers(
                ctx,
                solves,
                MAX_FIT_WORKERS,
                &misses,
                |ctx, &(slot, owner, context, tolerance, key)| {
                    let run = || {
                        cadmpeg_ir::eval::carrier_ends::cache_support_endpoint_failures(
                            ctx, &index, owner, context, tolerance,
                        )
                    };
                    let (sides, mask) = if let (Some(_), Some(key)) = (solves, key) {
                        let (sides, trace) = ctx.record_trace(run);
                        let sides = sides?;
                        let mask = sides.iter().all(|&side| side < 2).then(|| {
                            let mask = sides.iter().fold(0_u8, |mask, &side| mask | (1_u8 << side));
                            (key, mask, trace)
                        });
                        (sides, mask)
                    } else {
                        (run()?, None)
                    };
                    Ok(((!sides.is_empty()).then_some((slot, sides)), mask))
                },
            )?;
            // Publish each mask only once every miss has committed, so a
            // refused check leaves no entry that a later state would read.
            for (failed, mask) in miss_results {
                if let (Some(solves), Some((key, mask, trace))) = (solves, mask) {
                    solves.record_support_endpoint_check(ctx, key, mask, trace);
                }
                failing.extend(failed);
            }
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

impl BoundaryCompletion {
    /// Formats the diagnostic messages for refined charts, blend cache issues
    /// and drops, fitted surface-parameter curves, and derived refusals.
    #[must_use]
    pub fn messages(self) -> Vec<String> {
        let mut messages = Vec::new();
        if self.refined > 0 {
            messages.push(format!(
                "{} surface-intersection chart(s) carry a cubic cache refined onto the intersection of their supports",
                self.refined
            ));
        }
        messages.extend(self.blends.issues.iter().map(ToString::to_string));
        if self.blends.dropped.support > 0 {
            messages.push(format!(
                "{} intersection support pcurve(s) on a newly cached blend do not move to the cache parameters and are removed",
                self.blends.dropped.support
            ));
        }
        if self.blends.dropped.coedges > 0 {
            messages.push(format!(
                "{} coedge(s) of a face on a newly cached blend give up a pcurve that does not move to the cache parameters by inversion of the edge curve",
                self.blends.dropped.coedges
            ));
        }
        if self.fitted > 0 {
            messages.push(format!(
                "{} surface-parameter curve(s) carry a fitted cubic cache within {} mm",
                self.fitted,
                crate::xt::emitted::fit::FIT_TOLERANCE_MM
            ));
        }
        messages.extend(self.derived.refusals);
        messages
    }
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
    let mut annotations = AnnotationBuilder::resume(take(&mut decode.annotations));
    let completed = (|| -> Result<_, CodecError> {
        let refined = refine_intersection_charts(ctx, solves, &mut brep).and_then(|refined| {
            restate_refined_chart_edges(ctx, solves, &mut brep, &refined, &decode.chart_edges)?;
            Ok(refined.len())
        })?;
        let blends = complete_blend_surface_caches(ctx, solves, &mut brep, &stored_spines)?;
        let fitted = complete_parametric_curve_caches(ctx, solves, &mut brep)?;
        let seams = synthesize_seams(ctx, &mut brep, &mut annotations, policy, stream, admission)?;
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
        )?;
        align_periodic_loop_pcurves(ctx, &mut brep, solves)?;
        note_computed_geometry(&brep, &mut annotations)?;
        sort_brep(&mut brep);
        Ok((refined, blends, fitted, seams, derived))
    })();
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
    let (refined, blends, fitted, seams, derived) = completed?;
    move_loop_attributes(&mut decode.ir.model.attributes, &seams);
    crate::xt::driver::complete_blend_boundaries(ctx, decode)?;
    // Every pass that reads the stored charts is done.
    crate::xt::emitted::carrier::run_charts_through_vertices(&mut decode.ir.geometry);
    Ok(BoundaryCompletion {
        refined,
        blends,
        fitted,
        derived,
        approximations: brep.approximations,
    })
}

/// Mark the surface caches and the fields that the completion computed. An XT
/// blend record states no cache.
fn note_computed_geometry(
    brep: &ProjectedBrep,
    annotations: &mut AnnotationBuilder,
) -> Result<(), CodecError> {
    for surface in &brep.surfaces {
        if matches!(
            surface.geometry,
            cadmpeg_ir::geometry::SurfaceGeometry::Procedural { cache: Some(_), .. }
        ) {
            annotations
                .derived(&surface.id, "geometry.value.cache")
                .map_err(CodecError::malformed)?;
        }
    }
    for (key, field) in &brep.computed_fields {
        annotations
            .derived(key.clone(), field)
            .map_err(CodecError::malformed)?;
    }
    Ok(())
}

struct LoopUse {
    slot: usize,
    movable: bool,
    line: bool,
    ends: [[f64; 2]; 2],
}

fn loop_use_shifts(start: &LoopWalk, chain: &[Option<LoopUse>]) -> Vec<(usize, [f64; 2])> {
    let count = chain.len();
    let Some(anchor) = chain
        .iter()
        .position(|link| link.as_ref().is_some_and(|used| used.line))
        .or_else(|| chain.iter().position(Option::is_some))
    else {
        return Vec::new();
    };
    let periods = start.periods();
    let mut shifts = Vec::new();
    let mut join = |walk: &mut LoopWalk, used: &LoopUse, ends: [[f64; 2]; 2]| {
        let joint = walk.joint(ends);
        let shift = std::array::from_fn(|axis| {
            let near = periods[axis].is_some_and(|period| joint.gap[axis].abs() < period / 4.0);
            if used.movable && near {
                joint.shift[axis]
            } else {
                0.0
            }
        });
        if shift != [0.0; 2] {
            shifts.push((used.slot, shift));
        }
        walk.advance(ends, shift);
    };
    let mut placed = vec![false; chain.len()];
    for backward in [false, true] {
        let mut walk = start.clone();
        for step in 0..count {
            let at = if backward {
                (anchor + count - step) % count
            } else {
                (anchor + step) % count
            };
            let Some(used) = &chain[at] else {
                break;
            };
            let mut ends = used.ends;
            if backward {
                ends.reverse();
            }
            if step > 0 && (placed[at] || walk.through_pole(ends)) {
                break;
            }
            if step == 0 {
                walk.advance(ends, [0.0; 2]);
            } else {
                join(&mut walk, used, ends);
            }
            placed[at] = true;
        }
    }
    let mut walk = start.clone();
    for at in (anchor + 1..count).chain(0..anchor) {
        match &chain[at] {
            Some(used) if !placed[at] => join(&mut walk, used, used.ends),
            _ => walk.break_off(),
        }
    }
    shifts
}

pub(super) fn align_periodic_loop_pcurves(
    ctx: &DecodeContext<'_>,
    brep: &mut ProjectedBrep,
    solves: Option<&ReplaySolves>,
) -> Result<(), CodecError> {
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use cadmpeg_ir::topology::{LoopBoundary, Sense};
    let surfaces: HashMap<_, _> = brep
        .surfaces
        .iter()
        .filter_map(|surface| {
            let solved = surface.geometry.solved()?;
            solved
                .parameter_periods()
                .iter()
                .any(Option::is_some)
                .then_some((&surface.id, solved))
        })
        .collect();
    let once_used = cadmpeg_core::decode::unique_keys(
        brep.coedges
            .iter()
            .flat_map(|coedge| &coedge.pcurves)
            .map(|used| used.pcurve.clone()),
    );
    let loop_surfaces = surfaces_of_loops(&brep.faces, &brep.loops);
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
        let Some(&surface) = loop_surfaces
            .get(&lp.id)
            .and_then(|&surface| surfaces.get(surface))
        else {
            continue;
        };
        periodic_loops.push((ring, surface));
    }
    let align_loop = |ctx: &DecodeContext<'_>,
                      &(ring, surface): &(
        &cadmpeg_ir::topology::LoopRing,
        &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    )|
     -> Result<Vec<(usize, [f64; 2])>, CodecError> {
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
            let coedge_directed = used.parameter_range.is_some();
            let range = pcurve.range_of(used).or_else(|| {
                edges
                    .get(&coedge.edge)?
                    .param_range()
                    .map(cadmpeg_ir::scalar::FiniteVector::get)
            });
            let Some(range) = range else {
                chain.push(None);
                continue;
            };
            let mut ends = [None, None];
            for (end, parameter) in range.into_iter().enumerate() {
                ends[end] = finite(decode::pcurve_uv(ctx, &pcurve.geometry, parameter))?
                    .map(cadmpeg_ir::scalar::FinitePoint2::get);
            }
            let [Some(mut start), Some(mut end)] = ends else {
                chain.push(None);
                continue;
            };
            if coedge.sense == Sense::Reversed && !coedge_directed {
                std::mem::swap(&mut start, &mut end);
            }
            chain.push(Some(LoopUse {
                slot,
                movable: once_used.contains(&used.pcurve)
                    && matches!(
                        pcurve.geometry,
                        PcurveGeometry::Nurbs { .. } | PcurveGeometry::Line(_)
                    ),
                line: matches!(pcurve.geometry, PcurveGeometry::Line(_)),
                ends: [start.into(), end.into()],
            }));
        }
        Ok(loop_use_shifts(&LoopWalk::on(surface), &chain))
    };
    let loop_shifts = if periodic_loops.len() >= 16 {
        super::ordered_on_workers(ctx, solves, MAX_FIT_WORKERS, &periodic_loops, align_loop)?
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
                        cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(
                            point.get().u + du,
                            point.get().v + dv,
                        ))
                        .ok_or(())
                    })
                    .ok()
                    .map(|()| PcurveGeometry::Nurbs { nurbs })
            }
            PcurveGeometry::Line(line) => {
                cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(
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

fn move_loop_attributes(
    attributes: &mut [cadmpeg_ir::attributes::SourceAttribute],
    joined: &super::seams::JoinedLoops,
) {
    for attribute in attributes {
        if let cadmpeg_ir::attributes::AttributeTarget::Loop(id) = &mut attribute.target.entity {
            if let Some(into) = joined.get(id) {
                id.clone_from(into);
            }
        }
    }
}

fn synthesize_seams(
    ctx: &DecodeContext<'_>,
    brep: &mut ProjectedBrep,
    annotations: &mut AnnotationBuilder,
    policy: &dyn EmittedProjectionHost,
    stream: &cadmpeg_ir::StreamName,
    admission: &mut dyn super::EdgeAdmission,
) -> Result<super::seams::JoinedLoops, CodecError> {
    use super::seams::{
        apply_seam_rewrites, apply_seam_steps, synthesize_band_seams, synthesize_sphere_seams,
        BandSeamInputs, SphereSeamInputs,
    };
    use super::BrepArenas;

    let stream = cadmpeg_ir::annotations::StreamHandle::new(stream.clone());
    let bands = synthesize_band_seams(
        ctx,
        BrepArenas::of(brep),
        BandSeamInputs {
            policy,
            scope_role: XtScopeRole::Stream(0),
            key_prefix: "seam:",
            label: "derived_periodic_seam",
            loop_operation: "bind Parasolid band seam loop",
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
        bands,
    )?;
    let mut joined = apply_seam_rewrites(brep, rewrites)?;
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
    joined.extend(apply_seam_rewrites(brep, rewrites)?);
    Ok(joined)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xt::emitted::replay_solves::StateBaseline;
    use cadmpeg_core::decode::{DecodeArena, DecodeDepth, DecodePolicy, ResourceLimits};
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_chart_departure_reads_the_pcurve_knots_between_the_samples(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use cadmpeg_ir::geometry::analytic::PlaneSurface;
        use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
        use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
        use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
        use cadmpeg_ir::math::{Point2, Point3, Vector3};

        let arena = DecodeArena::new();
        let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        let pcurve = PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0 / 64.0, 1.0 / 32.0, 1.0, 1.0],
                vec![
                    Point2::new(0.0, 0.0),
                    Point2::new(1.0 / 64.0, 0.5),
                    Point2::new(1.0 / 32.0, 0.0),
                    Point2::new(1.0, 0.0),
                ],
                None,
                false,
            )?,
        };
        let surface = SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )?);
        let chart = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(NurbsCurve::new(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            NurbsPoles3::Polynomial {
                points: vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            },
            false,
        )?));
        let departure = chart_departure(
            &ctx,
            &pcurve,
            [0.0, 1.0],
            &surface,
            &chart,
            [0.0, 1.0],
            (32, f64::INFINITY),
        )?;
        assert!((departure - 0.5).abs() < 1.0e-9, "{departure}");
        Ok(())
    }

    #[test]
    fn a_ruled_wall_goes_on_with_its_shape_and_its_parameters() {
        use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
        use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
        use cadmpeg_ir::math::Point3;

        let mut surface = NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![2.0, 2.0, 5.0, 5.0], false),
            NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(
                vec![
                    vec![
                        Point3::new(0.0, 0.0, 0.0),
                        Point3::new(0.0, 1.0, 0.0),
                        Point3::new(0.0, 2.0, 0.0),
                    ],
                    vec![
                        Point3::new(4.0, 0.0, 1.0),
                        Point3::new(4.0, 1.0, 1.5),
                        Point3::new(4.0, 2.0, 2.0),
                    ],
                ],
                None,
            ),
            true,
        )
        .unwrap();
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
        for transposed in [false, true] {
            if transposed {
                surface.transpose_parameter_axes();
            }
            let extended =
                continued_wall(&SolvedSurfaceGeometry::Nurbs(surface.clone()), 2.0).unwrap();
            let SolvedSurfaceGeometry::Nurbs(extended) = extended else {
                panic!("a ruled NURBS support");
            };
            assert_eq!(extended.normal_reversed(), surface.normal_reversed());
            for along in [-0.25, 0.0, 0.5, 1.0, 1.25] {
                for across in [0.0, 0.25, 0.75, 1.0] {
                    let parameters = [2.0 + 3.0 * along, across];
                    let [u, v] = if transposed {
                        [parameters[1], parameters[0]]
                    } else {
                        parameters
                    };
                    let point = finite(decode::nurbs_surface_point(&ctx, &extended, u, v))
                        .unwrap()
                        .unwrap()
                        .get();
                    let expected = Point3::new(4.0 * along, 2.0 * across, along * (1.0 + across));
                    assert!(point.distance(expected) < 1.0e-12);
                }
            }
        }
    }

    #[test]
    fn a_round_wall_goes_on_straight_along_its_end_tangents() {
        use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
        use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
        use cadmpeg_ir::math::Point3;

        // A quarter of a tube of radius 2 about x, from (y, z) = (2, 0) to (0, 2).
        let wall = |weights: [[f64; 3]; 2]| {
            let row = |x: f64| {
                vec![
                    Point3::new(x, 2.0, 0.0),
                    Point3::new(x, 2.0, 2.0),
                    Point3::new(x, 0.0, 2.0),
                ]
            };
            SolvedSurfaceGeometry::Nurbs(
                NurbsSurface::from_lanes(
                    NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                    NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
                    NurbsSurfaceLanes::new(
                        vec![row(0.0), row(5.0)],
                        Some(weights.map(Vec::from).to_vec()),
                    ),
                    false,
                )
                .unwrap(),
            )
        };
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let arc = [1.0, half, 1.0];
        let stored = wall([arc; 2]);
        let SolvedSurfaceGeometry::Nurbs(long) = continued_wall(&stored, 0.5).unwrap() else {
            panic!("a NURBS wall");
        };
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
        let at = |u: f64, v: f64| {
            finite(decode::nurbs_surface_point(&ctx, &long, u, v))
                .unwrap()
                .unwrap()
                .get()
        };
        // The end speed of the arc is 2 * sqrt(1/2) * 2 per unit of v.
        let speed = 4.0 * half;
        let reach = 0.5 / speed;
        for u in [0.0, 0.4, 1.0] {
            let x = 5.0 * u;
            for share in [0.25, 0.5, 1.0] {
                let past = share * reach;
                assert!(at(u, -past).distance(Point3::new(x, 2.0, -0.5 * share)) < 1.0e-12);
                assert!(at(u, 1.0 + past).distance(Point3::new(x, -0.5 * share, 2.0)) < 1.0e-12);
            }
            for v in [0.0, 0.3, 1.0] {
                let point = at(u, v);
                assert!((point.y.hypot(point.z) - 2.0).abs() < 1.0e-12);
            }
        }
        for v in [0.0, 0.5, 1.0] {
            let (inside, outside) = (at(0.0, v), at(-0.1, v));
            assert!(outside.distance(Point3::new(-0.5, inside.y, inside.z)) < 1.0e-12);
        }

        // Weights without one ratio across a border leave no B-spline tangent.
        assert!(continued_wall(&wall([[1.0, 1.0, 1.0], [2.0, 3.0, 4.0]]), 0.5).is_none());
    }

    #[test]
    fn the_rolling_fit_touches_a_wall_past_its_end() {
        use crate::xt::emitted::blend_fit::{fit, FitFailure, Side, SolvedSpines};
        use crate::xt::emitted::blend_surface::{vertex_miss, BlendCache};
        use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
        use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
        use cadmpeg_ir::geometry::{
            CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
        };
        use cadmpeg_ir::math::{Point3, Vector3};

        let floor = SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceLanes::new(
                    vec![
                        vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 4.0, 0.0)],
                        vec![Point3::new(9.0, 0.0, 0.0), Point3::new(9.0, 4.0, 0.0)],
                    ],
                    None,
                ),
                false,
            )
            .unwrap(),
        );
        let extended = SurfaceGeometry::Solved(continued_wall(&floor, 2.0).unwrap());
        let floor = SurfaceGeometry::Solved(floor);
        let wall = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ));
        let spine = CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, 1.0, 1.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        ));
        let vertices = [
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(10.0, 1.0, 0.0),
            Point3::new(0.0, 0.0, 1.0),
            Point3::new(10.0, 0.0, 1.0),
        ];
        let points = FacePoints {
            vertices: &vertices,
            boundary: &vertices,
        };
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
        let solved_spines = SolvedSpines::default();
        let prior = fit(
            &ctx,
            &spine,
            [Side::Surface(&floor), Side::Surface(&wall)],
            1.0,
            points,
            &solved_spines,
        )
        .unwrap();
        assert!(matches!(prior, Err(FitFailure::Contact { side: 0, .. })));
        let fitted = fit(
            &ctx,
            &spine,
            [Side::Surface(&extended), Side::Surface(&wall)],
            1.0,
            points,
            &solved_spines,
        )
        .unwrap()
        .unwrap();
        let cache = BlendCache {
            surface: fitted.surface,
            fit_tolerance: fitted.fit_tolerance,
        };
        let projected = ProjectedSpine::new(&spine);
        let miss = vertex_miss(&ctx, &cache, &projected, &vertices)
            .unwrap()
            .unwrap();
        assert!(miss < 1.0e-5, "{miss}");
    }

    #[test]
    fn the_interval_of_a_derived_use_runs_with_its_coedge() {
        use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry, PcurveMetadata};
        use cadmpeg_ir::ids::{CoedgeId, EdgeId, LoopId, PcurveId};
        use cadmpeg_ir::math::Point2;
        use cadmpeg_ir::scalar::DirectedParameterRange;
        use cadmpeg_ir::topology::Sense;

        struct Admitted;
        impl super::super::EdgeAdmission for Admitted {
            fn admit_entity(&mut self) -> Result<(), CodecError> {
                Ok(())
            }
        }
        let senses = [Sense::Forward, Sense::Reversed];
        let mut coedges = senses.map(|sense| {
            let id = CoedgeId::mint(format!("test:model:coedge#{sense:?}")).unwrap();
            cadmpeg_ir::topology::Coedge::new(
                id.clone(),
                LoopId::mint("test:model:loop#1").unwrap(),
                EdgeId::mint("test:model:edge#1").unwrap(),
                id,
                sense,
            )
        });
        let line = LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(0.0, 1.0)).unwrap();
        let range = cadmpeg_ir::scalar::FiniteVector::new([0.0, 1.0]);
        let derived = [0, 1].map(|coedge| super::super::DerivedNurbsPcurve {
            coedge,
            pcurve: super::super::Pcurve {
                id: PcurveId::mint(format!("test:model:pcurve#{coedge}")).unwrap(),
                geometry: PcurveGeometry::Line(line),
                metadata: PcurveMetadata::general(None, range, None),
            },
        });
        super::stage_nurbs_derived(
            &mut Vec::new(),
            &mut coedges,
            &mut AnnotationBuilder::resume(cadmpeg_ir::annotations::Annotations::default()),
            &mut Admitted,
            derived.into(),
        )
        .unwrap();
        let ranges = coedges.map(|coedge| {
            let used = coedge.pcurves[0].parameter_range;
            used.map(DirectedParameterRange::endpoints)
        });
        assert_eq!(ranges, [Some([0.0, 1.0]), Some([1.0, 0.0])]);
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

        let chart_ctx = DecodeContext::new(&arena, &tight, DecodeDepth::Design);
        let chart_calls = Mutex::new(Vec::new());
        let Err(chart_err) = super::super::ordered_on_workers(
            &chart_ctx,
            Some(&replay),
            MAX_FIT_WORKERS,
            &[0u64, 1, 2],
            |ctx, &slot| {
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
            },
        ) else {
            panic!("expected resource limit refusal");
        };
        let CodecError::ResourceLimit(chart_limit) = chart_err else {
            panic!("expected resource limit refusal");
        };
        assert_eq!(chart_limit.operation, "chart-2");
        assert!(chart_calls.lock().unwrap().contains(&0));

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

        let face_ctx = DecodeContext::new(&arena, &tight, DecodeDepth::Design);
        let face_calls = Mutex::new(Vec::new());
        let Err(face_err) = super::super::ordered_on_workers(
            &face_ctx,
            Some(&replay),
            MAX_FIT_WORKERS,
            &[0u64, 1, 2],
            |ctx, &slot| {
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
            },
        ) else {
            panic!("expected resource limit refusal");
        };
        let CodecError::ResourceLimit(face_limit) = face_err else {
            panic!("expected resource limit refusal");
        };
        assert_eq!(face_limit.operation, "face-2");
        assert!(face_calls.lock().unwrap().contains(&0));
    }

    #[test]
    fn blend_cache_issue_keeps_1e4_mm_miss_report_cap() {
        use cadmpeg_ir::geometry::analytic::{CylinderSurface, LineCurve, PlaneSurface};
        use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw, BlendSupport};
        use cadmpeg_ir::geometry::legacy_cache::CacheContract;
        use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
        use cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload;
        use cadmpeg_ir::geometry::{
            Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
            Surface, SurfaceGeometry,
        };
        use cadmpeg_ir::ids::{
            CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ProceduralSurfaceId, ShellId,
            SurfaceId, VertexId,
        };
        use cadmpeg_ir::math::{Point3, Vector3};
        use cadmpeg_ir::scalar::FinitePoint3;
        use cadmpeg_ir::topology::{
            Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing,
            Point, Sense, Vertex,
        };

        let floor_id = SurfaceId::mint("test:tol:surface#floor").unwrap();
        let wall_id = SurfaceId::mint("test:tol:surface#wall").unwrap();
        let blend_id = SurfaceId::mint("test:tol:surface#blend").unwrap();
        let spine_id = CurveId::mint("test:tol:curve#spine").unwrap();
        let construction_id = ProceduralSurfaceId::mint("test:tol:psurf#blend-c").unwrap();
        let face_id = FaceId::mint("test:tol:face#0").unwrap();
        let shell_id = ShellId::mint("test:tol:shell#0").unwrap();
        let loop_id = LoopId::mint("test:tol:loop#0").unwrap();
        let mut brep = ProjectedBrep::default();
        brep.surfaces.push(Surface::new(
            floor_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
        ));
        brep.surfaces.push(Surface::new(
            wall_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, 10.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    5.0,
                )
                .unwrap(),
            )),
        ));
        brep.surfaces.push(Surface::new(
            blend_id.clone(),
            SurfaceGeometry::Procedural {
                construction: construction_id.clone(),
                cache: None,
            },
        ));
        let blend = BlendSurfacePayload::try_new(
            [&floor_id, &wall_id].map(|surface| {
                Some(BlendSupport {
                    surface: surface.clone(),
                    reversed: false,
                })
            }),
            Some(spine_id.clone()),
            BlendRadiusLaw::Constant {
                signed_radius: cadmpeg_ir::scalar::Length::new(5.0).unwrap(),
            },
            BlendCrossSection::Circular,
            CacheContract::from_form(None),
        )
        .unwrap();
        brep.procedural_surfaces.push(ProceduralSurface::new(
            construction_id,
            ProceduralSurfaceDefinition::Blend(blend),
            None,
        ));
        // Ball of radius 5 resting on z=0 plane and cylinder radius 5 centered at (x,0,10):
        // centre y = sqrt((5+5)^2 - (10-5)^2) = sqrt(75), z = 5.
        let cy = 75.0_f64.sqrt();
        brep.curves.push(Curve::new(
            spine_id,
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(Point3::new(0.0, cy, 5.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
            )),
        ));
        let corners = [
            Point3::new(-2.0, cy, 2.0e-4),
            Point3::new(2.0, cy, 2.0e-4),
            Point3::new(2.0, cy / 2.0, 2.5),
            Point3::new(-2.0, cy / 2.0, 2.5),
        ];
        let mut coedge_ids = Vec::new();
        for (i, pos) in corners.iter().enumerate() {
            let pid = PointId::mint(format!("test:tol:p#{i}")).unwrap();
            let vid = VertexId::mint(format!("test:tol:v#{i}")).unwrap();
            brep.points.push(Point::new(
                pid.clone(),
                FinitePoint3::new(*pos).unwrap(),
                None,
            ));
            brep.vertices.push(Vertex::new(vid, pid));
        }
        for i in 0..4 {
            let cid = CurveId::mint(format!("test:tol:c#{i}")).unwrap();
            let eid = EdgeId::mint(format!("test:tol:e#{i}")).unwrap();
            let coid = CoedgeId::mint(format!("test:tol:co#{i}")).unwrap();
            let v0 = brep.vertices[i].id.clone();
            let v1 = brep.vertices[(i + 1) % 4].id.clone();
            let dir = corners[(i + 1) % 4].vector_from(corners[i]).unit().unwrap();
            brep.curves.push(Curve::new(
                cid.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Line(
                    LineCurve::try_new(corners[i], dir).unwrap(),
                )),
            ));
            brep.edges.push(Edge {
                ends: Some(EdgeEnds::new(v0, v1)),
                tolerance: Some(cadmpeg_ir::scalar::PositiveLength::new(5.0e-4).unwrap()),
                ..Edge::new(eid.clone(), EdgeCarrier::unbounded(Some(cid)))
            });
            brep.coedges.push(Coedge::new(
                coid.clone(),
                loop_id.clone(),
                eid,
                CoedgeId::mint(format!("test:tol:co#{}", (i + 1) % 4)).unwrap(),
                Sense::Forward,
            ));
            coedge_ids.push(coid);
        }
        brep.loops.push(Loop {
            id: loop_id.clone(),
            face: face_id.clone(),
            boundary: LoopBoundary::Ring(LoopRing::new(coedge_ids, Vec::new()).unwrap()),
        });
        brep.faces.push(Face::new(
            face_id,
            shell_id,
            blend_id,
            Sense::Forward,
            FaceLoops::unspecified(vec![loop_id]),
        ));
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
        let caches =
            complete_blend_surface_caches(&ctx, None, &mut brep, &StoredSpineCharts::new())
                .unwrap();
        assert!(
            caches.issues.iter().any(|issue| matches!(
                issue,
                BlendCacheIssue::Approximate { allowed, .. } if (*allowed - 1.0e-4).abs() <= 1.0e-12
            )),
            "expected Approximate issue capped at 1e-4 mm for 2e-4 mm miss, got {:?}",
            caches.issues
        );
    }

    #[test]
    fn rolling_side_cache_key_distinguishes_uncached_offset_distances() {
        use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
        use cadmpeg_ir::geometry::blends::{BlendCrossSection, BlendRadiusLaw, BlendSupport};
        use cadmpeg_ir::geometry::legacy_cache::CacheContract;
        use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
        use cadmpeg_ir::geometry::surface_payloads::{
            BlendSurfacePayload, OffsetSurfaceConstruction,
        };
        use cadmpeg_ir::geometry::{
            CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
            SurfaceGeometry,
        };
        use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
        use cadmpeg_ir::math::{Point3, Vector3};

        let make_key = |offset_distance: f64| {
            let base_id = SurfaceId::mint("test:off:surface#base").unwrap();
            let offset_id = SurfaceId::mint("test:off:surface#offset").unwrap();
            let offset_proc = ProceduralSurfaceId::mint("test:off:psurf#offset-c").unwrap();
            let floor_id = SurfaceId::mint("test:off:surface#floor").unwrap();
            let outer_id = SurfaceId::mint("test:off:surface#outer").unwrap();
            let outer_proc = ProceduralSurfaceId::mint("test:off:psurf#outer-c").unwrap();
            let spine_id = CurveId::mint("test:off:curve#spine").unwrap();
            let spine_geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(Point3::new(0.0, 2.0, 2.0), Vector3::new(1.0, 0.0, 0.0))
                    .unwrap(),
            ));
            let surfaces = vec![
                Surface::new(
                    base_id.clone(),
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                        PlaneSurface::try_new(
                            Point3::new(0.0, 0.0, 0.0),
                            Vector3::new(0.0, 1.0, 0.0),
                            Vector3::new(1.0, 0.0, 0.0),
                        )
                        .unwrap(),
                    )),
                ),
                Surface::new(
                    offset_id.clone(),
                    SurfaceGeometry::Procedural {
                        construction: offset_proc.clone(),
                        cache: None,
                    },
                ),
                Surface::new(
                    floor_id.clone(),
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                        PlaneSurface::try_new(
                            Point3::new(0.0, 0.0, 0.0),
                            Vector3::new(0.0, 0.0, 1.0),
                            Vector3::new(1.0, 0.0, 0.0),
                        )
                        .unwrap(),
                    )),
                ),
                Surface::new(
                    outer_id.clone(),
                    SurfaceGeometry::Procedural {
                        construction: outer_proc.clone(),
                        cache: None,
                    },
                ),
            ];
            let procedural_surfaces = vec![
                ProceduralSurface::new(
                    offset_proc,
                    ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
                        base_id,
                        cadmpeg_ir::scalar::FiniteReal::new(offset_distance).unwrap(),
                    )),
                    None,
                ),
                ProceduralSurface::new(
                    outer_proc.clone(),
                    ProceduralSurfaceDefinition::Blend(
                        BlendSurfacePayload::try_new(
                            [&offset_id, &floor_id].map(|surface| {
                                Some(BlendSupport {
                                    surface: surface.clone(),
                                    reversed: false,
                                })
                            }),
                            Some(spine_id.clone()),
                            BlendRadiusLaw::Constant {
                                signed_radius: cadmpeg_ir::scalar::Length::new(2.0).unwrap(),
                            },
                            BlendCrossSection::Circular,
                            CacheContract::from_form(None),
                        )
                        .unwrap(),
                    ),
                    None,
                ),
            ];
            let mut curves = HashMap::default();
            curves.insert(&spine_id, &spine_geometry);
            let index = super::RollingIndex::from_parts(&surfaces, &procedural_surfaces, &curves);
            let mut key = CompactInputKey::default();
            let surface_edges = HashMap::default();
            let face_edges = HashSet::default();
            index
                .face_rolling_side_inputs(&mut key, &outer_id, 1, true, &surface_edges, &face_edges)
                .expect("rolling side key");
            key
        };
        assert_ne!(
            make_key(1.0),
            make_key(2.0),
            "uncached offset distance must affect face_rolling_side_inputs cache key"
        );
    }

    /// One intersection curve per entry of `chains`, at `z = 1` over a plane
    /// at `z = 1`: entry `(depth, distance)` supports its curve on a chain of
    /// `depth` procedural offsets whose last offset is `distance` and whose
    /// every offset caches the plane itself.
    fn offset_chain_ir(chains: &[(usize, f64)]) -> cadmpeg_ir::CadIr {
        use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
        use cadmpeg_ir::geometry::intersection_curves::{
            IntcurveSupportContext, IntcurveSupportSide,
        };
        use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
        use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
        use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
        use cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction;
        use cadmpeg_ir::geometry::{
            Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
            SolvedSurfaceGeometry, Surface, SurfaceGeometry,
        };
        use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
        use cadmpeg_ir::math::{Point2, Point3, Vector3};
        use cadmpeg_ir::scalar::FiniteReal;
        use cadmpeg_ir::scalar::IncreasingParameterInterval;

        let mut ir = cadmpeg_ir::CadIr::empty();
        let plane = PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        let base = SurfaceId::mint("test:sec:base#0").unwrap();
        ir.geometry.surfaces.push(Surface::new(
            base.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
        ));
        for (chain, &(depth, distance)) in chains.iter().enumerate() {
            let mut support = base.clone();
            for step in 0..depth {
                let construction =
                    ProceduralSurfaceId::mint(format!("test:sec:psurf#{chain}_{step}")).unwrap();
                let surface = SurfaceId::mint(format!("test:sec:surf#{chain}_{step}")).unwrap();
                let distance = if step + 1 == depth { distance } else { 0.0 };
                ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
                    construction.clone(),
                    ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
                        support,
                        FiniteReal::new(distance).unwrap(),
                    )),
                    None,
                ));
                ir.geometry.surfaces.push(Surface::new(
                    surface.clone(),
                    SurfaceGeometry::Procedural {
                        construction,
                        cache: Some(SolvedSurfaceGeometry::Plane(plane)),
                    },
                ));
                support = surface;
            }
            let curve = CurveId::mint(format!("test:sec:curve#{chain}")).unwrap();
            let construction = ProceduralCurveId::mint(format!("test:sec:proc#{chain}")).unwrap();
            let y = f64::from(u32::try_from(chain).unwrap());
            let line =
                LineCurve::try_new(Point3::new(0.0, y, 1.0), Vector3::new(1.0, 0.0, 0.0)).unwrap();
            ir.geometry.curves.push(Curve {
                parameter_range: Some(IncreasingParameterInterval::new([0.0, 1.0]).unwrap()),
                ..Curve::new(
                    curve,
                    CurveGeometry::Procedural {
                        construction: construction.clone(),
                        cache: Some(SolvedCurveGeometry::Line(line)),
                    },
                )
            });
            let pcurve = SupportPcurve {
                geometry: PcurveGeometry::Line(
                    LinePcurve::try_new(Point2::new(0.0, y), Point2::new(1.0, 0.0)).unwrap(),
                ),
                parameter_range: None,
            };
            let context = IntcurveSupportContext::try_new(
                [
                    IntcurveSupportSide {
                        surface: Some(support),
                        pcurve: Some(pcurve),
                        ..IntcurveSupportSide::new()
                    },
                    IntcurveSupportSide::new(),
                ],
                [0.0, 1.0],
                [Vec::new(), Vec::new(), Vec::new()],
            )
            .unwrap();
            ir.geometry.procedural_curves.push(ProceduralCurve::new(
                construction,
                ProceduralCurveDefinition::Intersection {
                    context,
                    asm: None,
                    cache: None,
                },
            ));
        }
        ir
    }

    fn support_endpoint_key(ir: &cadmpeg_ir::CadIr, slot: usize) -> CompactInputKey {
        use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
        let index = cadmpeg_ir::index::ModelIndex::build(ir);
        let owner = index
            .curves(
                ir.geometry.curves[slot].id.as_str(),
                cadmpeg_ir::index::StandardIndex,
            )
            .unwrap();
        let ProceduralCurveDefinition::Intersection { context, .. } =
            ir.geometry.procedural_curves[slot].definition()
        else {
            panic!("expected an intersection curve");
        };
        CompactInputKey::from_support_endpoints(&index, owner, context, None).unwrap()
    }

    #[test]
    fn support_endpoint_checks_key_the_procedural_support_chain() {
        let arena = DecodeArena::new();
        let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        let baseline = Arc::new(StateBaseline::for_test(&[(10, 0), (20, 1)]));
        let clear = |ir: &cadmpeg_ir::CadIr, solves: Option<&ReplaySolves>| {
            super::clear_off_contract_support_pcurves_with_solves(&ctx, &mut ir.clone(), solves)
                .unwrap()
        };

        // The same solved curve over the same cached plane: a zero offset
        // meets the curve and an offset of 5 does not.
        let on_contract = offset_chain_ir(&[(1, 0.0)]);
        let off_contract = offset_chain_ir(&[(1, 5.0)]);
        let deep = offset_chain_ir(&[(6, 5.0)]);
        let deep_zero = offset_chain_ir(&[(6, 0.0)]);
        assert_eq!(clear(&on_contract, None), 0);
        assert_eq!(clear(&off_contract, None), 1);
        assert_eq!(clear(&deep, None), 1);
        assert_eq!(clear(&deep_zero, None), 0);
        let keys =
            [&on_contract, &off_contract, &deep, &deep_zero].map(|ir| support_endpoint_key(ir, 0));
        for (at, key) in keys.iter().enumerate() {
            for other in &keys[at + 1..] {
                assert_ne!(key, other, "distinct support chains share a key");
            }
        }

        // No warming order flips an answer.
        for (first, second) in [
            (&on_contract, &off_contract),
            (&off_contract, &on_contract),
            (&deep_zero, &deep),
            (&deep, &deep_zero),
            (&on_contract, &deep),
            (&deep, &on_contract),
        ] {
            let solves = ReplaySolves::default();
            assert_eq!(
                clear(first, Some(&solves.at_mark(&baseline, 10))),
                clear(first, None)
            );
            assert_eq!(
                clear(second, Some(&solves.at_mark(&baseline, 20))),
                clear(second, None)
            );
        }
    }

    #[test]
    fn support_endpoint_checks_publish_no_mask_from_a_refused_check() {
        let arena = DecodeArena::new();
        let generous = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        let baseline = Arc::new(StateBaseline::for_test(&[(10, 0), (20, 1)]));
        let shallow = offset_chain_ir(&[(1, 0.0)]);
        let pair = offset_chain_ir(&[(1, 0.0), (8, 0.0)]);
        let limited = |depth: u64| DecodePolicy {
            limits: ResourceLimits {
                max_recursion_depth: depth,
                ..ResourceLimits::default()
            },
        };
        let clear =
            |policy: &DecodePolicy, ir: &cadmpeg_ir::CadIr, solves: Option<&ReplaySolves>| {
                let ctx = DecodeContext::new(&arena, policy, DecodeDepth::Design);
                super::clear_off_contract_support_pcurves_with_solves(&ctx, &mut ir.clone(), solves)
            };
        // A recursion limit that admits the shallow support and refuses the
        // deep one.
        let policy = (1..=32)
            .map(limited)
            .find(|policy| {
                clear(policy, &shallow, None).is_ok() && clear(policy, &pair, None).is_err()
            })
            .expect("a recursion limit between the two support depths");

        let solves = ReplaySolves::default();
        assert!(clear(&policy, &pair, Some(&solves.at_mark(&baseline, 10))).is_err());
        let shallow_key = support_endpoint_key(&pair, 0);
        assert_eq!(
            solves
                .at_mark(&baseline, 20)
                .cached_support_endpoint_check(&generous, &shallow_key),
            None,
            "a refused check publishes no mask"
        );

        assert_eq!(
            clear(
                &DecodePolicy::default(),
                &pair,
                Some(&solves.at_mark(&baseline, 10))
            )
            .unwrap(),
            0
        );
        assert_eq!(
            solves
                .at_mark(&baseline, 20)
                .cached_support_endpoint_check(&generous, &shallow_key),
            Some(0),
            "a committed check publishes its mask"
        );
    }
}

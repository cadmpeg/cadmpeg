// SPDX-License-Identifier: Apache-2.0
//! NURBS caches of the constructions that faces use.
//!
//! An extrusion has an exact NURBS form. A rolling-ball jet and an offset have
//! a fit, which states its measured distance from the construction. A cache
//! keeps the parameters of its construction.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, ResourceLimit, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::jet_section::rolling_ball_jet_section;
use cadmpeg_ir::eval::{finite_or_refusal, ModelSurfaceEvaluator};
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{FaceId, SurfaceId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::AnnotationBuilder;

use super::owned_patch::surface_fit;
use super::standard_carriers::{extrude_nurbs_curve, rolling_ball_form};
use crate::edge_sections::first_by_id;
use crate::edge_sections::support::Support;
use crate::families::a5a8::records::EPS_OWNED_ROLLING_BALL_RADIUS;
use crate::loss::{identity_statement, CatiaLossCode};

/// Intervals between the points of an edge that bound the used domain.
const EDGE_STEPS: u32 = 8;
/// Part of the used domain by which a cache passes it on each side.
const DOMAIN_MARGIN: f64 = 0.125;
/// Largest distance, in millimetres, between an exact form and its construction.
const EXACT_MM: f64 = 1.0e-6;
/// Largest distance, in millimetres, between a fit and its construction.
const LARGEST_FIT_MM: f64 = 2.0e-3;
/// Fractions of each knot span at which a cache is measured: the largest error
/// of a cubic that interpolates the span at its thirds. A fit does not test
/// these points.
const MEASURES: [f64; 2] = [0.127, 0.873];

/// Give each construction that a face uses and that states no solved surface
/// its cache, and charge the faces that keep none.
pub(crate) fn complete(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut Annotations,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let open = open_surfaces(ir);
    if open.is_empty() {
        return Ok(());
    }
    let points = boundary_points(ctx, ir, &open)?;
    let mut cached = HashSet::new();
    let mut builder = AnnotationBuilder::resume(std::mem::take(annotations));
    let mut store =
        |ir: &mut CadIr, next: Vec<(usize, NurbsSurface)>| -> Result<bool, CodecError> {
            let progress = !next.is_empty();
            for (index, cache) in next {
                let surface = &mut ir.geometry.surfaces[index];
                if let SurfaceGeometry::Procedural { cache: stored, .. } = &mut surface.geometry {
                    *stored = Some(SolvedSurfaceGeometry::Nurbs(cache));
                    builder.derived(&surface.id, "geometry")?;
                    cached.insert(surface.id.clone());
                }
            }
            Ok(progress)
        };
    let initial = caches(ctx, ir, &points, None)?;
    store(ir, initial)?;
    // Propagate in dependency waves so each offset is tried at most once after
    // its support receives a solved NURBS surface.
    let constructions = first_by_id(
        ir.geometry
            .procedural_surfaces
            .iter()
            .map(|item| (&item.id, item)),
    );
    let mut dependents = HashMap::<SurfaceId, Vec<usize>>::new();
    let mut solved_supports = HashSet::<SurfaceId>::new();
    for (position, surface) in ir.geometry.surfaces.iter().enumerate() {
        if matches!(
            surface.geometry.solved(),
            Some(SolvedSurfaceGeometry::Nurbs(_))
        ) {
            solved_supports.insert(surface.id.clone());
        }
        if !points.contains_key(&surface.id) || !is_open(surface) {
            continue;
        }
        if let Some(ProceduralSurfaceDefinition::Offset(offset)) =
            construction(&constructions, surface).map(ProceduralSurface::definition)
        {
            dependents
                .entry(offset.support().clone())
                .or_default()
                .push(position);
        }
    }
    let mut queued = HashSet::<usize>::new();
    let mut ready = Vec::new();
    for support in &solved_supports {
        if let Some(indices) = dependents.get(support) {
            for &index in indices {
                if queued.insert(index) {
                    ready.push(index);
                }
            }
        }
    }
    while !ready.is_empty() {
        let next = caches(ctx, ir, &points, Some(&ready))?;
        let newly_cached = next
            .iter()
            .map(|&(index, _)| ir.geometry.surfaces[index].id.clone())
            .collect::<Vec<_>>();
        store(ir, next)?;
        let mut next_ready = Vec::new();
        for id in newly_cached {
            if let Some(indices) = dependents.get(&id) {
                for &index in indices {
                    if queued.insert(index) {
                        next_ready.push(index);
                    }
                }
            }
        }
        ready = next_ready;
    }
    *annotations = builder.build();
    let left = open
        .iter()
        .filter(|(surface, _)| !cached.contains(*surface))
        .flat_map(|(_, faces)| faces)
        .collect::<Vec<_>>();
    if !left.is_empty() {
        losses.push(
            CatiaLossCode::GeometrySurfaceCacheNotTransferred
                .note(format!(
                    "{} face(s) use a construction that has no NURBS cache within \
                     {LARGEST_FIT_MM} mm; the construction states the surface: {}.",
                    left.len(),
                    identity_statement(&left)
                ))
                .with_count(u64_from_index(left.len())),
        );
    }
    Ok(())
}

fn is_open(surface: &Surface) -> bool {
    matches!(
        &surface.geometry,
        SurfaceGeometry::Procedural {
            cache: None | Some(SolvedSurfaceGeometry::Unknown { .. }),
            ..
        }
    )
}

const fn has_cache_form(definition: &ProceduralSurfaceDefinition) -> bool {
    matches!(
        definition,
        ProceduralSurfaceDefinition::Extrusion(_)
            | ProceduralSurfaceDefinition::RollingBallJet(_)
            | ProceduralSurfaceDefinition::Offset(_)
    )
}

/// The construction of `surface`, when a cache can represent it.
fn construction<'ir>(
    constructions: &std::collections::HashMap<
        &cadmpeg_ir::ids::ProceduralSurfaceId,
        &'ir ProceduralSurface,
    >,
    surface: &Surface,
) -> Option<&'ir ProceduralSurface> {
    constructions
        .get(surface.geometry.procedural_construction()?)
        .copied()
        .filter(|construction| has_cache_form(construction.definition()))
}

/// The constructions without a solved surface that faces use, each with its
/// faces.
fn open_surfaces(ir: &CadIr) -> BTreeMap<SurfaceId, BTreeSet<FaceId>> {
    let geometry = &ir.geometry;
    if !geometry.surfaces.iter().any(is_open) {
        return BTreeMap::new();
    }
    let constructions = first_by_id(
        geometry
            .procedural_surfaces
            .iter()
            .map(|item| (&item.id, item)),
    );
    let open = geometry
        .surfaces
        .iter()
        .filter(|surface| is_open(surface) && construction(&constructions, surface).is_some())
        .map(|surface| &surface.id)
        .collect::<HashSet<_>>();
    let mut used = BTreeMap::<SurfaceId, BTreeSet<FaceId>>::new();
    for face in &geometry.faces {
        if open.contains(&face.surface) {
            used.entry(face.surface.clone())
                .or_default()
                .insert(face.id.clone());
        }
    }
    used
}

/// The boundary points of the faces on each surface of `open`. The support of
/// an offset takes the points of the faces on the offset.
fn boundary_points(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    open: &BTreeMap<SurfaceId, BTreeSet<FaceId>>,
) -> Result<BTreeMap<SurfaceId, Vec<Point3>>, CodecError> {
    // resource-cap: MAX_BOUNDARY_POINT_STEPS_PER_POINT = 4
    const MAX_BOUNDARY_POINT_STEPS_PER_POINT: usize = 64;
    let geometry = &ir.geometry;
    let faces = open
        .iter()
        .flat_map(|(surface, faces)| faces.iter().map(move |face| (face, surface)))
        .collect::<BTreeMap<_, _>>();
    let loops = geometry
        .loops
        .iter()
        .filter_map(|item| Some((&item.id, *faces.get(&item.face)?)))
        .collect::<BTreeMap<_, _>>();
    let mut users = BTreeMap::<_, BTreeSet<&SurfaceId>>::new();
    for coedge in &geometry.coedges {
        if let Some(surface) = loops.get(&coedge.owner_loop) {
            users.entry(&coedge.edge).or_default().insert(*surface);
        }
    }
    let curves = first_by_id(geometry.curves.iter().map(|item| (&item.id, item)));
    let vertices = first_by_id(geometry.vertices.iter().map(|item| (&item.id, &item.point)));
    let positions = first_by_id(geometry.points.iter().map(|item| (&item.id, item)));
    let mut points = open
        .keys()
        .map(|surface| (surface.clone(), Vec::<Point3>::new()))
        .collect::<BTreeMap<_, _>>();
    for edge in &geometry.edges {
        let Some(surfaces) = users.get(&edge.id) else {
            continue;
        };
        let mut along = Vec::new();
        for vertex in edge.ends.iter().flat_map(|ends| [&ends.start, &ends.end]) {
            along.extend(
                vertices
                    .get(vertex)
                    .and_then(|point| positions.get(*point))
                    .map(|point| point.position().get()),
            );
        }
        let curve = edge
            .curve()
            .and_then(|id| curves.get(id)?.geometry.solved())
            .zip(edge.param_range());
        if let Some((curve, range)) = curve {
            let [low, high] = range.get();
            for step in 1..EDGE_STEPS {
                let fraction = f64::from(step) / f64::from(EDGE_STEPS);
                let point = cadmpeg_ir::eval::decode::curve_point_solved(
                    ctx,
                    curve,
                    low + (high - low) * fraction,
                );
                along.extend(finite_or_refusal(point)?.map(cadmpeg_ir::units::FinitePoint3::get));
            }
        }
        for surface in surfaces {
            if let Some(points) = points.get_mut(*surface) {
                points.extend(&along);
            }
        }
    }
    let constructions = first_by_id(
        geometry
            .procedural_surfaces
            .iter()
            .map(|item| (&item.id, item)),
    );
    let offset_supports = geometry
        .surfaces
        .iter()
        .filter(|surface| is_open(surface))
        .filter_map(|surface| {
            let ProceduralSurfaceDefinition::Offset(offset) =
                construction(&constructions, surface)?.definition()
            else {
                return None;
            };
            Some((&surface.id, offset.support()))
        })
        .collect::<BTreeMap<_, _>>();
    let mut seen = BTreeMap::<SurfaceId, HashSet<[u64; 3]>>::new();
    let mut pending = BTreeMap::<SurfaceId, Vec<Point3>>::new();
    let mut queue = VecDeque::<SurfaceId>::new();
    let mut total_initial = 0usize;
    for (surface, list) in &mut points {
        let set = seen.entry(surface.clone()).or_default();
        let mut kept = Vec::with_capacity(list.len());
        for &pt in list.iter() {
            if set.insert([pt.x.to_bits(), pt.y.to_bits(), pt.z.to_bits()]) {
                kept.push(pt);
            }
        }
        let Some(next_total) = total_initial.checked_add(kept.len()) else {
            return Ok(points);
        };
        total_initial = next_total;
        if !kept.is_empty() && offset_supports.contains_key(surface) {
            pending.insert(surface.clone(), kept.clone());
            queue.push_back(surface.clone());
        }
        *list = kept;
    }
    let Some(budget_limit) = total_initial.checked_mul(MAX_BOUNDARY_POINT_STEPS_PER_POINT) else {
        return Ok(points);
    };
    let budget = WorkBudget::new(budget_limit.max(1 << 16));
    while let Some(current) = queue.pop_front() {
        let Some(&support) = offset_supports.get(&current) else {
            continue;
        };
        let Some(batch) = pending.remove(&current) else {
            continue;
        };
        let set = seen.entry(support.clone()).or_default();
        let target = points.entry(support.clone()).or_default();
        let mut forwarded = Vec::new();
        for pt in batch {
            if !budget.charge() {
                break;
            }
            if set.insert([pt.x.to_bits(), pt.y.to_bits(), pt.z.to_bits()]) {
                target.push(pt);
                forwarded.push(pt);
            }
        }
        if !forwarded.is_empty() && offset_supports.contains_key(support) {
            pending
                .entry(support.clone())
                .or_default()
                .extend(forwarded);
            queue.push_back(support.clone());
        }
    }
    Ok(points)
}

/// The caches of non-offset constructions (`offsets == None`), or of the ready
/// offset indices in `offsets`, whose faces have boundary `points`.
fn caches(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    points: &BTreeMap<SurfaceId, Vec<Point3>>,
    offsets: Option<&[usize]>,
) -> Result<Vec<(usize, NurbsSurface)>, CodecError> {
    let geometry = &ir.geometry;
    let index = ModelIndex::new_model_only(ir);
    let surfaces = first_by_id(geometry.surfaces.iter().map(|item| (&item.id, item)));
    let curves = first_by_id(geometry.curves.iter().map(|item| (&item.id, item)));
    let constructions = first_by_id(
        geometry
            .procedural_surfaces
            .iter()
            .map(|item| (&item.id, item)),
    );
    let curve = |id: &cadmpeg_ir::ids::CurveId| curves.get(id)?.geometry.solved();
    let mut found = Vec::new();
    let positions: Vec<usize> = match offsets {
        Some(ready) => ready.to_vec(),
        None => (0..geometry.surfaces.len()).collect(),
    };
    for position in positions {
        let surface = &geometry.surfaces[position];
        let Some(points) = points.get(&surface.id).filter(|_| is_open(surface)) else {
            continue;
        };
        let Some(stated) = construction(&constructions, surface) else {
            continue;
        };
        let (cache, exact) = match stated.definition() {
            ProceduralSurfaceDefinition::Extrusion(extrusion) if offsets.is_none() => {
                let Some(SolvedCurveGeometry::Nurbs(directrix)) = curve(extrusion.directrix())
                else {
                    continue;
                };
                let cache = UnitVector3::new(extrusion.direction().get()).and_then(|direction| {
                    let window = sweep_window(directrix, direction, points)?;
                    extrude_nurbs_curve(directrix, direction, window)
                });
                (cache, true)
            }
            definition @ ProceduralSurfaceDefinition::RollingBallJet(_) if offsets.is_none() => (
                rolling_ball_form(definition, is_variable_radius(definition)),
                false,
            ),
            ProceduralSurfaceDefinition::Offset(offset) if offsets.is_some() => {
                let Some(SolvedSurfaceGeometry::Nurbs(support)) = surfaces
                    .get(offset.support())
                    .and_then(|support| support.geometry.solved())
                else {
                    continue;
                };
                let evaluated = Support::new(
                    &index,
                    surface,
                    |surface| {
                        constructions
                            .get(surface.geometry.procedural_construction()?)
                            .copied()
                    },
                    |id| surfaces.get(id).copied(),
                    curve,
                );
                let Some(window) = evaluated
                    .map(|evaluated| foot_window(ctx, &evaluated, support, points))
                    .transpose()?
                    .flatten()
                else {
                    continue;
                };
                (
                    surface_fit::offset(support, offset.distance().get(), window),
                    false,
                )
            }
            _ => continue,
        };
        let (Some(mut cache), Some(evaluator)) =
            (cache, ModelSurfaceEvaluator::new(&index, &surface.id))
        else {
            continue;
        };
        let Some(distance) = largest_distance(ctx, stated.definition(), &evaluator, &cache)? else {
            continue;
        };
        if distance > if exact { EXACT_MM } else { LARGEST_FIT_MM } {
            continue;
        }
        if !exact {
            cache.set_cache_fit_tolerance(Some(
                FitTolerance::try_new(distance).map_err(CodecError::malformed)?,
            ));
        }
        found.push((position, cache));
    }
    Ok(found)
}

/// Sweep distances that hold `points` over every point of the directrix. The
/// poles of a curve of positive weights hold the curve.
fn sweep_window(
    directrix: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    direction: UnitVector3,
    points: &[Point3],
) -> Option<[f64; 2]> {
    if directrix
        .weights()
        .is_some_and(|weights| weights.iter().any(|weight| weight.get() <= 0.0))
    {
        return None;
    }
    let origin = Point3::new(0.0, 0.0, 0.0);
    let height = |point: Point3| point.vector_from(origin).dot(*direction.as_raw());
    let [low, high] = hull(points.iter().map(|&point| height(point)))?;
    let [start, end] = hull(
        directrix
            .control_points()
            .iter()
            .map(|pole| height(pole.get())),
    )?;
    widened([low - end, high - start])
}

/// The parameters of the feet of `points`, inside the domain of `support`.
fn foot_window(
    ctx: &DecodeContext<'_>,
    evaluated: &Support<'_, '_>,
    support: &NurbsSurface,
    points: &[Point3],
) -> Result<Option<[[f64; 2]; 2]>, ResourceLimit> {
    let mut feet = Vec::new();
    let mut near = None;
    for &point in points {
        if let Some(foot) = evaluated.foot(ctx, point, near)? {
            near = Some(foot);
            feet.push(foot.uv);
        }
    }
    let lane = |used: Option<[f64; 2]>, knots: &[f64]| {
        let [low, high] = widened(used?)?;
        let (first, last) = (*knots.first()?, *knots.last()?);
        let window = [low.clamp(first, last), high.clamp(first, last)];
        (window[0] < window[1]).then_some(window)
    };
    let u = lane(hull(feet.iter().map(|uv| uv.u)), support.u_knots());
    let v = lane(hull(feet.iter().map(|uv| uv.v)), support.v_knots());
    Ok(u.zip(v).map(|(u, v)| [u, v]))
}

fn hull(values: impl Iterator<Item = f64>) -> Option<[f64; 2]> {
    values
        .map(|value| [value, value])
        .reduce(|[low, high], [value, _]| [low.min(value), high.max(value)])
}

fn widened([low, high]: [f64; 2]) -> Option<[f64; 2]> {
    let margin = DOMAIN_MARGIN * (high - low);
    (margin.is_finite() && margin > 0.0).then_some([low - margin, high + margin])
}

/// Whether the station radii of a rolling-ball jet differ beyond the section
/// radius tolerance.
fn is_variable_radius(definition: &ProceduralSurfaceDefinition) -> bool {
    let ProceduralSurfaceDefinition::RollingBallJet(jet) = definition else {
        return false;
    };
    let Some(first) = jet.stations().first() else {
        return false;
    };
    let base = first.site.first_limit.distance(first.site.center.get());
    jet.stations().iter().any(|station| {
        let radius = station.site.first_limit.distance(station.site.center.get());
        (radius - base).abs() > EPS_OWNED_ROLLING_BALL_RADIUS * radius.abs().max(base.abs())
    })
}

/// The largest distance between equal parameters of a cache and its
/// construction. A station outside an extrusion or offset construction measures
/// nothing. Returns `None` if a rolling-ball jet station or a cache station
/// fails to evaluate, or if no station measures.
fn largest_distance(
    ctx: &DecodeContext<'_>,
    definition: &ProceduralSurfaceDefinition,
    evaluator: &ModelSurfaceEvaluator<'_, '_>,
    cache: &NurbsSurface,
) -> Result<Option<f64>, ResourceLimit> {
    let stations = |knots: &[f64]| {
        knots
            .windows(2)
            .filter(|span| span[0] < span[1])
            .flat_map(|span| MEASURES.map(|part| (span[1] - span[0]).mul_add(part, span[0])))
            .collect::<Vec<_>>()
    };
    let across = stations(cache.v_knots());
    let mut largest = None;
    let rolling = matches!(definition, ProceduralSurfaceDefinition::RollingBallJet(_));
    let variable_radius = is_variable_radius(definition);
    for u in stations(cache.u_knots()) {
        // The section of a jet reads every station, and one section gives all
        // points of its U value.
        let section = rolling
            .then(|| finite_or_refusal(rolling_ball_jet_section(definition, u, variable_radius)))
            .transpose()?;
        for &v in &across {
            let stated = match &section {
                Some(None) => None,
                Some(Some(section)) => finite_or_refusal(section.point(v))?,
                // The partials form the normal that an offset takes from its
                // support.
                None => finite_or_refusal(evaluator.partials(ctx.into(), u, v))?
                    .map(|partials| partials.point),
            };
            let Some(stated) = stated else {
                if rolling {
                    return Ok(None);
                }
                continue;
            };
            let cached = finite_or_refusal(cadmpeg_ir::eval::decode::nurbs_surface_point(
                EvaluationAdmission::Standard,
                cache,
                u,
                v,
            ))?;
            let Some(cached) = cached else {
                return Ok(None);
            };
            let distance = stated.get().distance(cached.get());
            largest = Some(largest.map_or(distance, |found: f64| found.max(distance)));
        }
    }
    Ok(largest)
}

#[cfg(test)]
mod tests;

// SPDX-License-Identifier: Apache-2.0
//! The neutral per-site material and preparation the projected site starts
//! from.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::{EmittedProjectionHost, ProjectedBrep, ProjectedSink};
use crate::xt::emitted::replay_solves::ReplaySolves;
use crate::xt::identity::XtScopeRole;
use cadmpeg_ir::annotations::AnnotationBuilder;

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
    let surfaces: std::collections::HashMap<_, _> = brep
        .surfaces
        .iter()
        .map(|surface| (&surface.id, &surface.geometry))
        .collect();
    let constructions: std::collections::HashMap<_, _> = brep
        .procedural_curves
        .iter()
        .map(|procedural| (&procedural.id, procedural.definition()))
        .collect();
    let mut fitted = 0;
    let mut ends = Vec::new();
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
        if let Some(nurbs) = ReplaySolves::fit_surface_curve(
            solves,
            ctx,
            support,
            &pcurve.geometry,
            context.parameter_range().endpoints(),
            breaks,
        )? {
            let poles = nurbs.control_points();
            if let (Some(first), Some(last)) = (poles.first(), poles.last()) {
                ends.push((curve.id.clone(), first.get(), last.get()));
            }
            *cache = Some(SolvedCurveGeometry::Nurbs(nurbs));
            fitted += 1;
        }
    }
    orient_edges_along_fitted_curves(brep, &ends);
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
    use cadmpeg_ir::topology::Sense;
    let points: std::collections::HashMap<_, _> = brep
        .points
        .iter()
        .map(|point| (&point.id, point.position().get()))
        .collect();
    let positions: std::collections::HashMap<_, _> = brep
        .vertices
        .iter()
        .filter_map(|vertex| Some((vertex.id.clone(), *points.get(&vertex.point)?)))
        .collect();
    let ends: std::collections::HashMap<_, _> = ends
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
            coedge.sense = match coedge.sense {
                Sense::Forward => Sense::Reversed,
                Sense::Reversed => Sense::Forward,
            };
        }
    }
}

/// Worker threads that refine the intersection charts of one B-rep.
// resource-cap: MAX_CHART_WORKERS = N
const MAX_CHART_WORKERS: usize = 8;

/// Refine every degree-one surface-intersection chart onto the exact
/// intersection of its two supports. A refinement replaces the chart when
/// its ends and chord error lie within the chart's stored fit tolerance; the
/// chart's parameterization is unchanged. Returns the number of charts
/// refined. `solves` shares the refinements with the other decodes of the
/// site.
///
/// # Errors
///
/// Propagates the evaluator's refusal.
pub fn refine_intersection_charts(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    brep: &mut ProjectedBrep,
) -> Result<usize, CodecError> {
    use super::super::chart_refine::Support;
    use cadmpeg_ir::geometry::{
        procedural_curves::ProceduralCurveDefinition, CurveGeometry, SolvedCurveGeometry,
    };
    use std::collections::HashMap;
    let surfaces: HashMap<_, _> = brep
        .surfaces
        .iter()
        .map(|surface| (&surface.id, &surface.geometry))
        .collect();
    let mut targets = HashMap::new();
    for procedural in &brep.procedural_curves {
        let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
        else {
            continue;
        };
        let Some(tolerance) = procedural.cache_fit_tolerance() else {
            continue;
        };
        let [Some(first), Some(second)] = context.sides().each_ref().map(|side| {
            side.surface
                .as_ref()
                .and_then(|surface| surfaces.get(surface).copied())
        }) else {
            continue;
        };
        targets.insert(procedural.id.clone(), ([first, second], tolerance.get()));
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
        let CurveGeometry::Procedural {
            construction,
            cache: Some(SolvedCurveGeometry::Nurbs(stored)),
        } = &curve.geometry
        else {
            continue;
        };
        let Some(&(supports, tolerance)) = targets.get(construction) else {
            continue;
        };
        if stored.degree() != 1 {
            continue;
        }
        charts.push((index, stored, supports, tolerance));
    }
    let refine =
        |ctx: &DecodeContext<'_>,
         &(index, stored, [first, second], tolerance): &(
            usize,
            &cadmpeg_ir::geometry::nurbs::NurbsCurve,
            [&cadmpeg_ir::geometry::SurfaceGeometry; 2],
            f64,
        )|
         -> Result<Option<(usize, cadmpeg_ir::geometry::nurbs::NurbsCurve)>, CodecError> {
            let chart = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(stored.clone()));
            let Some(solved) = ReplaySolves::refine_chart(
                solves,
                ctx,
                &chart,
                [Support::Analytic(first), Support::Analytic(second)],
            )?
            else {
                return Ok(None);
            };
            let reaches = match (ends(stored), ends(&solved.curve)) {
                (Some(stored), Some(solved)) => {
                    stored[0].distance(solved[0]) <= tolerance
                        && stored[1].distance(solved[1]) <= tolerance
                }
                _ => false,
            };
            Ok((reaches && solved.chord_error_mm <= tolerance).then_some((index, solved.curve)))
        };
    let workers = cadmpeg_core::parallelism().min(MAX_CHART_WORKERS);
    let forked = ctx.fork_prefix(workers, &charts, |ctx, chart| refine(ctx, chart).ok());
    let committed = forked.len();
    let mut refined = forked.into_iter().flatten().collect::<Vec<_>>();
    for chart in charts.iter().skip(committed) {
        refined.extend(refine(ctx, chart)?);
    }
    let count = refined.len();
    for (index, curve) in refined {
        if let CurveGeometry::Procedural { cache, .. } = &mut brep.curves[index].geometry {
            *cache = Some(SolvedCurveGeometry::Nurbs(curve));
        }
    }
    Ok(count)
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

/// The caches one completion sets and what it states about the faces.
#[derive(Debug, Default)]
pub struct BlendCaches {
    /// What the completion states about each blend face it read.
    pub issues: Vec<BlendCacheIssue>,
}

/// Solve the cache of every constant-radius rolling-ball blend surface that
/// states a spine and two solved supports but no cache, over the boundary of
/// the faces it carries. A cache is kept when its largest vertex miss is at
/// most a quarter of the radius, and its fit tolerance covers that miss; each
/// kept cache records a blend approximation in `brep`. A blend that an
/// intersection charts in its own parameters keeps no cache, because the
/// solved cache has its own parameterization. `solves` shares the solves
/// with the other decodes of the site.
///
/// # Errors
///
/// Propagates the evaluator's resource refusal.
pub fn complete_blend_surface_caches(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    brep: &mut ProjectedBrep,
) -> Result<BlendCaches, CodecError> {
    use cadmpeg_ir::geometry::{
        blends::BlendRadiusLaw, procedural_surfaces::ProceduralSurfaceDefinition,
        SolvedSurfaceGeometry, SurfaceGeometry,
    };
    use std::collections::HashMap;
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
    let edges: HashMap<_, _> = brep.edges.iter().map(|edge| (&edge.id, edge)).collect();
    let coedges: HashMap<_, _> = brep
        .coedges
        .iter()
        .map(|coedge| (&coedge.id, coedge))
        .collect();
    let loops: HashMap<_, _> = brep.loops.iter().map(|lp| (&lp.id, lp)).collect();
    let constructions: HashMap<_, _> = brep
        .procedural_surfaces
        .iter()
        .map(|procedural| (&procedural.id, procedural.definition()))
        .collect();
    let solved_surfaces: HashMap<_, _> = brep
        .surfaces
        .iter()
        .filter_map(|surface| Some((&surface.id, surface.geometry.solved()?)))
        .collect();
    let sweep_patches: HashMap<_, _> = brep
        .surfaces
        .iter()
        .filter_map(|surface| {
            let SurfaceGeometry::Procedural {
                construction,
                cache: None,
            } = &surface.geometry
            else {
                return None;
            };
            let Some(ProceduralSurfaceDefinition::LinearSweep(sweep)) =
                constructions.get(construction)
            else {
                return None;
            };
            let face_vertices: Vec<_> = brep
                .faces
                .iter()
                .filter(|face| face.surface == surface.id)
                .flat_map(|face| face.loops.stated())
                .filter_map(|loop_id| match &loops.get(loop_id)?.boundary {
                    cadmpeg_ir::topology::LoopBoundary::Ring(ring) => Some(ring.coedges()),
                    cadmpeg_ir::topology::LoopBoundary::Vertex { .. } => None,
                })
                .flatten()
                .filter_map(|coedge| edges.get(&coedges.get(coedge)?.edge))
                .flat_map(|edge| edge.vertices())
                .filter_map(|vertex| vertex_points.get(vertex).copied())
                .collect();
            let directrix = curves.get(sweep.directrix())?.solved()?;
            let patch = linear_sweep_patch(directrix, sweep.direction().get(), &face_vertices)?;
            Some((&surface.id, patch))
        })
        .collect();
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
        .filter_map(|side| side.surface.as_ref())
        .collect();
    let surface_positions: HashMap<_, _> = brep
        .surfaces
        .iter()
        .enumerate()
        .rev()
        .map(|(position, surface)| (&surface.id, position))
        .collect();
    let mut caches = Vec::new();
    let mut issues = Vec::new();
    for face in &brep.faces {
        if charted.contains(&face.surface) {
            continue;
        }
        let Some(&surface) = surface_positions.get(&face.surface) else {
            continue;
        };
        let SurfaceGeometry::Procedural {
            construction,
            cache: None,
        } = &brep.surfaces[surface].geometry
        else {
            continue;
        };
        let Some(ProceduralSurfaceDefinition::Blend(blend)) = constructions.get(construction)
        else {
            continue;
        };
        let BlendRadiusLaw::Constant { signed_radius } = blend.radius() else {
            continue;
        };
        let radius = signed_radius.magnitude().get();
        let unsolved = |why| BlendCacheIssue::Unsolved {
            face: face.id.clone(),
            radius,
            why,
        };
        let spine = blend
            .spine()
            .as_ref()
            .and_then(|spine| curves.get(spine).copied());
        let supports = blend.supports().each_ref().map(|support| {
            support.as_ref().and_then(|support| {
                solved_surfaces
                    .get(&support.surface)
                    .copied()
                    .or_else(|| sweep_patches.get(&support.surface))
            })
        });
        let (spine, first, second) = match (spine, supports) {
            (Some(spine), [Some(first), Some(second)]) => (spine, first, second),
            (None, _) => {
                issues.push(unsolved(BlendUnsolved::NoSpine));
                continue;
            }
            (_, [None, _]) => {
                issues.push(unsolved(BlendUnsolved::SupportUnresolved(0)));
                continue;
            }
            (_, [_, None]) => {
                issues.push(unsolved(BlendUnsolved::SupportUnresolved(1)));
                continue;
            }
        };
        let mut vertices = Vec::new();
        let mut boundary = Vec::new();
        let mut edge_allowance = BLEND_VERTEX_MISS_FLOOR_MM;
        // The points the kept cache must cover: the face vertices and the
        // samples of the edges that state their own span.
        let mut covered = Vec::new();
        for loop_id in face.loops.stated() {
            let Some(lp) = loops.get(loop_id) else {
                continue;
            };
            let cadmpeg_ir::topology::LoopBoundary::Ring(ring) = &lp.boundary else {
                continue;
            };
            for coedge in ring.coedges() {
                let Some(edge) = coedges.get(coedge).and_then(|c| edges.get(&c.edge)) else {
                    continue;
                };
                if let Some(tolerance) = edge.tolerance {
                    edge_allowance = edge_allowance.max(tolerance.get());
                }
                for vertex in edge.vertices() {
                    if let Some(point) = vertex_points.get(vertex) {
                        vertices.push(*point);
                    }
                }
                if let Some(curve) = edge.curve().and_then(|curve| curves.get(curve)) {
                    let ends = edge
                        .start()
                        .and_then(|vertex| vertex_points.get(vertex))
                        .zip(edge.end().and_then(|vertex| vertex_points.get(vertex)))
                        .map(|(start, end)| [*start, *end]);
                    let range = edge.param_range().map(cadmpeg_ir::units::FiniteVector::get);
                    boundary.extend(super::super::blend_surface::edge_samples(
                        ctx, curve, range, ends,
                    )?);
                    covered.extend(super::super::blend_surface::edge_samples(
                        ctx, curve, range, None,
                    )?);
                }
            }
        }
        let solved = ReplaySolves::fit_sections(
            solves,
            ctx,
            &super::super::blend_surface::BlendInputs {
                spine,
                supports: [first, second],
                radius: signed_radius.magnitude().get(),
                boundary: &boundary,
                vertices: &vertices,
                tolerance: cadmpeg_ir::units::Tolerances::default().linear.get(),
            },
        )?;
        let branch = radius * super::super::blend_surface::BLEND_VERTEX_MISS_RADIUS_FRACTION;
        let accepted = match solved {
            Some(solved) if solved.holds => Some((solved.cache.fit_tolerance, solved.cache)),
            Some(solved) => {
                match ReplaySolves::vertex_miss(solves, ctx, &solved.cache, spine, &vertices)? {
                    Some(miss) if miss <= branch => {
                        let fitted = solved.cache.fit_tolerance;
                        let mut cache = solved.cache;
                        cache.fit_tolerance = fitted.max(miss);
                        Some((fitted, cache))
                    }
                    Some(miss) => {
                        issues.push(unsolved(BlendUnsolved::Missed {
                            miss,
                            allowed: branch,
                        }));
                        None
                    }
                    None => {
                        issues.push(unsolved(BlendUnsolved::VerticesOffSpine));
                        None
                    }
                }
            }
            None => {
                issues.push(unsolved(BlendUnsolved::NoCache));
                None
            }
        };
        let Some((fitted, cache)) = accepted else {
            continue;
        };
        let allowed = branch.min(edge_allowance + fitted);
        covered.extend_from_slice(&vertices);
        if ReplaySolves::covers(solves, ctx, &cache, spine, &covered, allowed)? == Some(false) {
            let vertex =
                ReplaySolves::vertex_miss(solves, ctx, &cache, spine, &vertices)?.unwrap_or(0.0);
            let edge =
                ReplaySolves::vertex_miss(solves, ctx, &cache, spine, &covered)?.unwrap_or(0.0);
            issues.push(BlendCacheIssue::Approximate {
                face: face.id.clone(),
                radius,
                miss: vertex.max(edge),
                at_vertex: vertex >= edge,
                allowed,
            });
        }
        caches.push((
            surface,
            (*construction).clone(),
            SolvedSurfaceGeometry::Nurbs(cache.surface),
            cache.fit_tolerance,
        ));
    }
    for (surface, construction, cache, fit_tolerance) in caches {
        brep.approximations
            .push(super::ApproximationEvent::Blend(fit_tolerance));
        if let Some(procedural) = brep
            .procedural_surfaces
            .iter_mut()
            .find(|procedural| procedural.id == construction)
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
    }
    Ok(BlendCaches { issues })
}

/// The NURBS patch of the linear sweep of `directrix` along `direction` that
/// spans `vertices` in the sweep direction. The patch is exact: each
/// directrix pole sweeps to one degree-1 row. A directrix that is neither a
/// line nor a NURBS curve, or vertices that span no sweep interval, give no
/// patch.
fn linear_sweep_patch(
    directrix: &cadmpeg_ir::geometry::SolvedCurveGeometry,
    direction: cadmpeg_ir::math::Vector3,
    vertices: &[cadmpeg_ir::math::Point3],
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
    let (start, end) = (first - pole_high, last - pole_low);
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
    for (edge_id, carrier) in phased.moved {
        if let Some(edge) = brep.edges.iter_mut().find(|edge| edge.id == edge_id) {
            edge.carrier = carrier;
        }
    }
    for edge_id in phased.derived {
        annotations
            .derived(&edge_id, "carrier.param_range")
            .map_err(CodecError::malformed)?;
    }

    // Derived pcurve passes, in the host order.
    let planar = super::derive_planar_pcurves(super::BrepArenas::of(brep), policy, scope_role)?;
    stage_derived_uses(
        brep,
        annotations,
        admission,
        planar
            .derived
            .into_iter()
            .map(|(index, pcurve)| (index, pcurve, None))
            .collect(),
    )?;
    let cylindrical = super::derive_cylindrical_pcurves(
        ctx,
        super::BrepArenas::of(brep),
        policy,
        scope_role,
        "cylinder:",
    )?;
    out.ambiguous_pcurve_parameters += cylindrical.ambiguous_pcurve_parameters;
    out.refusals.extend(cylindrical.refusals);
    brep.approximations.extend(cylindrical.approximations);
    stage_derived_uses(
        brep,
        annotations,
        admission,
        cylindrical
            .derived
            .into_iter()
            .map(|(index, pcurve)| (index, pcurve, None))
            .collect(),
    )?;
    let revolved = super::derive_revolved_circle_pcurves(
        super::BrepArenas::of(brep),
        policy,
        scope_role,
        "revolved-circle:",
    )?;
    stage_derived_uses(
        brep,
        annotations,
        admission,
        revolved
            .derived
            .into_iter()
            .map(|(index, pcurve)| (index, pcurve, None))
            .collect(),
    )?;
    let spherical = super::derive_spherical_pcurves(
        ctx,
        super::BrepArenas::of(brep),
        policy,
        scope_role,
        "sphere:",
    )?;
    stage_derived_uses(brep, annotations, admission, spherical.derived)?;
    let nurbs = super::derive_nurbs_isoparametric_pcurves(
        ctx,
        solves,
        super::BrepArenas::of(brep),
        policy,
        scope_role,
        "nurbs-surface-cache:",
        "nurbs-isoparametric:",
    )?;
    out.off_surface_nurbs_pcurves += nurbs.off_surface_nurbs_pcurves;
    out.ambiguous_pcurve_parameters += nurbs.ambiguous_pcurve_parameters;
    brep.approximations.extend(nurbs.approximations);
    out.refusals.extend(nurbs.refusals);
    stage_nurbs_derived(brep, annotations, admission, nurbs.derived)?;

    Ok(out)
}

/// Stage one derived pass's pcurves and apply their coedge use replacements.
fn stage_derived_uses(
    brep: &mut ProjectedBrep,
    annotations: &mut AnnotationBuilder,
    hooks: &mut dyn super::EdgeAdmission,
    derived: Vec<(usize, super::Pcurve, Option<[f64; 2]>)>,
) -> Result<(), CodecError> {
    if derived.is_empty() {
        return Ok(());
    }
    let mut uses = Vec::new();
    {
        let mut sink = ProjectedSink {
            brep,
            annotations,
            solves: None,
        };
        for (index, pcurve, range) in derived {
            let parameter_range = range.and_then(|range| {
                cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::new(range).ok()
            });
            uses.push(super::stage_derived_pcurve(
                &mut sink,
                hooks,
                index,
                pcurve,
                parameter_range,
            )?);
        }
    }
    for use_ in uses {
        if let Some(coedge) = brep.coedges.get_mut(use_.coedge) {
            coedge.pcurves.extend(use_.uses);
        }
    }
    Ok(())
}

/// Stage the NURBS-isoparametric pass's pcurves and apply their use replacements.
fn stage_nurbs_derived(
    brep: &mut ProjectedBrep,
    annotations: &mut AnnotationBuilder,
    hooks: &mut dyn super::EdgeAdmission,
    derived: Vec<super::DerivedNurbsPcurve>,
) -> Result<(), CodecError> {
    if derived.is_empty() {
        return Ok(());
    }
    let mut uses = Vec::new();
    {
        let mut sink = ProjectedSink {
            brep,
            annotations,
            solves: None,
        };
        for record in derived {
            let pcurve = record.pcurve;
            let parameter_range = (pcurve.parameter_range())
                .map(|range| {
                    cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::new(
                        range.get(),
                    )
                })
                .transpose()
                .map_err(CodecError::malformed)?;
            uses.push(super::stage_derived_pcurve(
                &mut sink,
                hooks,
                record.coedge,
                pcurve,
                parameter_range,
            )?);
        }
    }
    for use_ in uses {
        if let Some(coedge) = brep.coedges.get_mut(use_.coedge) {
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
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;

    let failing = {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        let mut owners = HashMap::new();
        for curve in &ir.geometry.curves {
            if let Some(construction) = curve.geometry.procedural_construction() {
                owners
                    .entry(construction)
                    .and_modify(|owner| *owner = None)
                    .or_insert(Some(curve));
            }
        }
        let mut failing = Vec::new();
        for (slot, procedural) in ir.geometry.procedural_curves.iter().enumerate() {
            let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
            else {
                continue;
            };
            let Some(owner) = owners.get(&procedural.id).copied().flatten() else {
                continue;
            };
            let sides =
                cadmpeg_ir::validate::geometry_consistency::cache_support_endpoint_failures(
                    ctx,
                    &index,
                    owner,
                    context,
                    procedural
                        .cache_fit_tolerance()
                        .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
                )?;
            if !sides.is_empty() {
                failing.push((slot, sides));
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
        ..ProjectedBrep::default()
    };
    let refined = refine_intersection_charts(ctx, solves, &mut brep);
    let blends = complete_blend_surface_caches(ctx, solves, &mut brep);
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
    let fitted = fitted?;
    let refined = refined?;
    let blends = blends?;
    let derived = derived?;
    Ok(BoundaryCompletion {
        refined,
        blends,
        fitted,
        derived,
        approximations: brep.approximations,
    })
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

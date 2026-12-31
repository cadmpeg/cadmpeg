// SPDX-License-Identifier: Apache-2.0
//! The interval of a parameter-space curve use that states no range.
//!
//! A target writes a parameter-space curve over a finite interval. The
//! interval of a use that states none ends where the curve evaluates through
//! the face surface to the edge vertices, within the edge, vertex and pcurve
//! fit tolerances and at least within the resolution of the target.
//!
//! The use takes the first of [`candidate_intervals`] that reaches, among them
//! the edge interval for a pcurve that shares the edge curve's parameter, and
//! otherwise the pcurve parameters of the vertices' surface parameters on the
//! untrimmed curve. Of the arcs of a harmonic pcurve between those parameters,
//! the use takes the arc whose middle lies nearest the middle of the edge
//! curve. Where the vertices' surface parameters reach no interval, a pcurve
//! with a domain, or a line on a B-spline surface inside the knot rectangle,
//! takes the parameters whose surface points lie nearest the vertices: a
//! sampled search reads no surface inverse, which can take another preimage of
//! a point or stop at a singular Jacobian.
//!
//! A part of a closed spline between the vertices has the same ends as the part
//! through the closing point. An interval that the pcurve does not state is
//! taken only when its middle lies nearer the middle of the edge curve than the
//! middle of the other part.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use cadmpeg_core::decode::ResourceLimit;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::end_order::{EndMisses, EndOrder};
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::eval::pcurve_interval::{
    candidate_intervals, middle_across_closing_point, untrimmed, untrimmed_domain, with_nesting,
};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{LoopId, SurfaceId, VertexId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::numeric::minimum;
use cadmpeg_ir::queries::body_reach::stated_support;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::topology::{Coedge, Edge, EdgeCarrier, Sense};

/// The pcurve uses of a model and the intervals over which they reach the
/// ends of their edges.
pub struct UseIntervals<'a, 'ctx, 'arena> {
    index: ModelIndex<'a>,
    loop_surfaces: BTreeMap<&'a LoopId, &'a SurfaceId>,
    admission: EvaluationAdmission<'ctx, 'arena>,
    resolution: f64,
}

impl<'a, 'ctx, 'arena> UseIntervals<'a, 'ctx, 'arena> {
    /// The uses of `ir`. `resolution` is the least distance within which an
    /// interval end reaches a vertex.
    pub fn new(
        ir: &'a CadIr,
        admission: EvaluationAdmission<'ctx, 'arena>,
        resolution: f64,
    ) -> Self {
        let loop_surfaces = ir
            .geometry
            .faces
            .iter()
            .flat_map(|face| face.loops.stated().map(move |id| (id, &face.surface)))
            .collect();
        Self {
            index: ModelIndex::new_model_only(ir),
            loop_surfaces,
            admission,
            resolution,
        }
    }

    /// The pcurves that `coedge` states on its face, with their places in its
    /// uses. More than one run one after the other along the edge.
    pub fn face_pcurves(&self, coedge: &Coedge) -> Vec<(usize, &'a Pcurve)> {
        let face = self.loop_surfaces.get(&coedge.owner_loop).copied();
        let mut on_face = Vec::with_capacity(coedge.pcurves.len());
        for (place, use_) in coedge.pcurves.iter().enumerate() {
            if let Some(pcurve) = self.index.pcurves(use_.pcurve.as_str(), StandardIndex) {
                if stated_support(pcurve).is_none_or(|on| face == Some(on)) {
                    on_face.push((place, pcurve));
                }
            }
        }
        on_face
    }

    /// The range of `pcurve`, the one pcurve that `coedge` uses, with no range
    /// of the use, in the direction of the coedge: over the range of the
    /// pcurve, else over [`Self::use_interval`]. `None` when no interval
    /// reaches the ends of the edge or [`Self::directed`] has no direction.
    /// `None` too for one of several pcurves: it reaches a part of the edge,
    /// and [`Self::chain_sense`] gives the direction of all.
    ///
    /// # Errors
    ///
    /// Returns [`ResourceLimit`] when an evaluation refuses to continue.
    pub fn directed_range(
        &self,
        coedge: &Coedge,
        pcurve: &Pcurve,
    ) -> Result<Option<DirectedParameterRange>, ResourceLimit> {
        if self.face_pcurves(coedge).len() > 1 {
            return Ok(None);
        }
        let interval = match pcurve.parameter_range() {
            Some(range) => Some(range.get()),
            None => self.use_interval(coedge, pcurve)?,
        };
        match interval {
            Some(interval) => self.directed(coedge, pcurve, interval),
            None => Ok(None),
        }
    }

    /// `interval` of `pcurve` in the direction of `coedge`. `None` when the
    /// pcurve lies on another surface than the face, the interval is empty, or
    /// no direction is nearer.
    ///
    /// # Errors
    ///
    /// Returns [`ResourceLimit`] when an evaluation refuses to continue.
    pub fn directed(
        &self,
        coedge: &Coedge,
        pcurve: &Pcurve,
        interval: [f64; 2],
    ) -> Result<Option<DirectedParameterRange>, ResourceLimit> {
        let face = self.loop_surfaces.get(&coedge.owner_loop).copied();
        let Some([low, high]) = ascending(interval)
            .filter(|_| stated_support(pcurve).is_none_or(|on| face == Some(on)))
        else {
            return Ok(None);
        };
        let sense = self.use_sense(coedge, pcurve, [low, high])?;
        Ok(sense.and_then(|sense| DirectedParameterRange::new(sense.along([low, high])).ok()))
    }

    fn face_surface(&self, coedge: &Coedge) -> Option<&'a Surface> {
        let surface = self.loop_surfaces.get(&coedge.owner_loop)?;
        self.index.surfaces(surface.as_str(), StandardIndex)
    }

    fn allowance(&self, edge: &Edge, vertices: [Option<f64>; 2]) -> f64 {
        edge.tolerance
            .map(cadmpeg_ir::scalar::PositiveLength::get)
            .into_iter()
            .chain(vertices.into_iter().flatten())
            .fold(self.resolution, f64::max)
    }

    /// The ascending interval over which `pcurve`, used by `coedge` with no
    /// range, reaches the ends of the coedge's edge through the face surface.
    /// `None` when no interval reaches the ends.
    ///
    /// # Errors
    ///
    /// Returns [`ResourceLimit`] when an evaluation refuses to continue.
    pub fn use_interval(
        &self,
        coedge: &Coedge,
        pcurve: &Pcurve,
    ) -> Result<Option<[f64; 2]>, ResourceLimit> {
        let (Some(edge), Some(surface)) = (
            self.index.edges(coedge.edge.as_str(), StandardIndex),
            self.face_surface(coedge),
        ) else {
            return Ok(None);
        };
        let Some(ends) = &edge.ends else {
            return Ok(None);
        };
        let (Some((start, start_tolerance)), Some((end, end_tolerance))) =
            (self.vertex(&ends.start), self.vertex(&ends.end))
        else {
            return Ok(None);
        };
        let of_edge = match &edge.carrier {
            EdgeCarrier::Bounded(_, interval) => Some(interval.endpoints()),
            _ => None,
        };
        interval_reaching(
            self.admission,
            surface,
            pcurve,
            [start, end],
            self.allowance(edge, [start_tolerance, end_tolerance]),
            of_edge,
            self.edge_middle(edge)?,
        )
    }

    /// The sense in which `coedge` runs along `pcurve` over the ascending
    /// `interval`: [`Self::chain_sense`] of one pcurve.
    ///
    /// # Errors
    ///
    /// Returns [`ResourceLimit`] when an evaluation refuses to continue.
    pub fn use_sense(
        &self,
        coedge: &Coedge,
        pcurve: &Pcurve,
        interval: [f64; 2],
    ) -> Result<Option<Sense>, ResourceLimit> {
        self.chain_sense(coedge, &[(pcurve, interval)])
    }

    /// The sense in which `coedge` runs along `chain`: pcurves that run one
    /// after the other along the edge, each over its interval. The ends of the
    /// whole chain lie nearer the vertices of an open edge in one order than in
    /// the other, and the chain turns around a closed edge in one sense. An edge
    /// whose two vertices lie within the tolerance of each other is closed too
    /// where it leaves them, because rounding decides which one is nearer.
    /// `None` when a point has no value or neither sense is nearer.
    ///
    /// # Errors
    ///
    /// Returns [`ResourceLimit`] when an evaluation refuses to continue.
    pub fn chain_sense(
        &self,
        coedge: &Coedge,
        chain: &[(&Pcurve, [f64; 2])],
    ) -> Result<Option<Sense>, ResourceLimit> {
        let (Some(edge), Some(surface), Some((head, [first, _])), Some((tail, [_, last]))) = (
            self.index.edges(coedge.edge.as_str(), StandardIndex),
            self.face_surface(coedge),
            chain.first(),
            chain.last(),
        ) else {
            return Ok(None);
        };
        let image =
            |pcurve: &Pcurve, at: f64| surface_point(self.admission, surface, &pcurve.geometry, at);
        let mut by_ends = None;
        if let Some(ends) = edge.ends.as_ref().filter(|ends| ends.start != ends.end) {
            let (Some((start, at_start)), Some((end, at_end)), Some(first), Some(last)) = (
                self.vertex(&ends.start),
                self.vertex(&ends.end),
                image(head, *first)?,
                image(tail, *last)?,
            ) else {
                return Ok(None);
            };
            let misses = EndMisses::new([first, last], [start, end]);
            let allowance = chain
                .iter()
                .map(|(pcurve, _)| fit_tolerance(pcurve))
                .fold(self.allowance(edge, [at_start, at_end]), f64::max);
            by_ends = misses.nearer();
            let returns = misses.within(allowance) == Some(EndOrder::Either)
                && self
                    .edge_point(edge, 0.5)?
                    .is_some_and(|middle| middle.distance(start) > allowance);
            if !returns {
                return Ok(by_ends.map(|sense| along_coedge(sense, coedge)));
            }
        }
        let (Some(around_edge), Some(around_chain)) = (
            doubled_area(closed_curve_fractions().map(|at| self.edge_point(edge, at)))?,
            doubled_area(chain.iter().flat_map(|(pcurve, [from, to])| {
                closed_curve_fractions().map(move |at| image(pcurve, from + at * (to - from)))
            }))?,
        ) else {
            return Ok(by_ends.map(|sense| along_coedge(sense, coedge)));
        };
        let alignment = around_edge.dot(around_chain);
        let by_turn = if alignment > 0.0 {
            Some(Sense::Forward)
        } else if alignment < 0.0 {
            Some(Sense::Reversed)
        } else {
            by_ends
        };
        Ok(by_turn.map(|sense| along_coedge(sense, coedge)))
    }

    /// How far the ends of `interval` of `pcurve` lie from the ends of the curve
    /// of the edge of `coedge`. `None` when one of the points has no value.
    ///
    /// # Errors
    ///
    /// Returns [`ResourceLimit`] when an evaluation refuses to continue.
    pub fn curve_end_misses(
        &self,
        coedge: &Coedge,
        pcurve: &Pcurve,
        interval: [f64; 2],
    ) -> Result<Option<EndMisses>, ResourceLimit> {
        let (Some(edge), Some(surface)) = (
            self.index.edges(coedge.edge.as_str(), StandardIndex),
            self.face_surface(coedge),
        ) else {
            return Ok(None);
        };
        let (Some(first), Some(second), Some(start), Some(end)) = (
            surface_point(self.admission, surface, &pcurve.geometry, interval[0])?,
            surface_point(self.admission, surface, &pcurve.geometry, interval[1])?,
            self.edge_point(edge, 0.0)?,
            self.edge_point(edge, 1.0)?,
        ) else {
            return Ok(None);
        };
        Ok(Some(EndMisses::new([first, second], [start, end])))
    }

    fn edge_middle(&self, edge: &Edge) -> Result<Option<Point3>, ResourceLimit> {
        if !matches!(edge.carrier, EdgeCarrier::Bounded(..)) {
            return Ok(None);
        }
        self.edge_point(edge, 0.5)
    }

    fn edge_point(&self, edge: &Edge, fraction: f64) -> Result<Option<Point3>, ResourceLimit> {
        let Some(curve) = edge
            .curve()
            .and_then(|curve| self.index.curves(curve.as_str(), StandardIndex))
        else {
            return Ok(None);
        };
        let interval = match &edge.carrier {
            EdgeCarrier::Bounded(_, interval) => Some(interval.endpoints()),
            _ => curve
                .parameter_range
                .or_else(|| curve.geometry.solved()?.closed_traversal_range())
                .map(IncreasingParameterInterval::endpoints),
        };
        let Some([first, second]) = interval else {
            return Ok(None);
        };
        Ok(finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
            self.admission,
            &curve.geometry,
            first + fraction * (second - first),
        ))?
        .map(cadmpeg_ir::scalar::FinitePoint3::get))
    }

    fn vertex(&self, id: &VertexId) -> Option<(Point3, Option<f64>)> {
        self.index.vertex_position(id.as_str()).copied()
    }
}

/// The ascending interval over which `pcurve` reaches `ends` through `surface`
/// within `allowance` or its own fit tolerance, as the module states. The
/// interval `of_edge` is the one of an edge curve whose parameter the pcurve
/// may share, and `middle` the middle of that curve. `None` when no interval
/// reaches the ends.
///
/// # Errors
///
/// Returns [`ResourceLimit`] when an evaluation refuses to continue.
pub(crate) fn interval_reaching(
    admission: EvaluationAdmission<'_, '_>,
    surface: &Surface,
    pcurve: &Pcurve,
    [start, end]: [Point3; 2],
    allowance: f64,
    of_edge: Option<[f64; 2]>,
    middle: Option<Point3>,
) -> Result<Option<[f64; 2]>, ResourceLimit> {
    let geometry = &pcurve.geometry;
    let basis = untrimmed(geometry);
    let allowance = allowance.max(fit_tolerance(pcurve));
    let reaches = |interval: [f64; 2]| -> Result<bool, ResourceLimit> {
        let (Some(first), Some(second)) = (
            surface_point(admission, surface, geometry, interval[0])?,
            surface_point(admission, surface, geometry, interval[1])?,
        ) else {
            return Ok(false);
        };
        Ok(EndMisses::new([first, second], [start, end])
            .within(allowance)
            .is_some())
    };
    let domain = with_nesting(admission, |ctx| untrimmed_domain(ctx, geometry))?;
    let closed = match domain {
        Some([low, high]) => match (
            surface_point(admission, surface, geometry, low)?,
            surface_point(admission, surface, geometry, high)?,
        ) {
            (Some(first), Some(last)) => first.distance(last) <= allowance,
            _ => false,
        },
        None => false,
    };
    // Whether the edge runs over `interval` and not over the rest of a closed
    // curve.
    let follows = |[from, to]: [f64; 2]| -> Result<bool, ResourceLimit> {
        let Some([low, high]) = domain.filter(|&[low, high]| closed && [from, to] != [low, high])
        else {
            return Ok(true);
        };
        let across = middle_across_closing_point([low, high], [from, to]);
        let (Some(middle), Some(direct), Some(other)) = (
            middle,
            surface_point(admission, surface, geometry, 0.5 * (from + to))?,
            surface_point(admission, surface, geometry, across)?,
        ) else {
            return Ok(false);
        };
        Ok(middle.distance(direct) < middle.distance(other))
    };
    let stated = [
        pcurve
            .parameter_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get),
        match geometry {
            PcurveGeometry::Trimmed(trimmed) => Some(trimmed.parameter_range().endpoints()),
            _ => None,
        },
    ];
    for interval in candidate_intervals(admission, pcurve, None, of_edge)? {
        let Some([first, last]) = ascending(interval) else {
            continue;
        };
        let clipped = match domain {
            Some([low, high]) => [first.max(low), last.min(high)],
            None => [first, last],
        };
        if clipped[0] < clipped[1]
            && reaches(clipped)?
            && (stated.contains(&Some(interval)) || follows(clipped)?)
        {
            return Ok(Some(clipped));
        }
    }
    let mut candidates = Vec::new();
    if let (Some(first), Some(second)) = (
        vertex_parameter(admission, &surface.geometry, basis, start)?,
        vertex_parameter(admission, &surface.geometry, basis, end)?,
    ) {
        if matches!(basis, PcurveGeometry::Line(_)) {
            candidates.extend(ascending([first, second]));
        } else {
            let low = first.min(second);
            let high = first.max(second);
            if low == high {
                candidates.push([low, low + TAU]);
            } else {
                candidates.extend([[low, high], [high, low + TAU]]);
            }
        }
    }
    let mut reached = Vec::with_capacity(candidates.len());
    for interval in candidates {
        if reaches(interval)? && follows(interval)? {
            reached.push(interval);
        }
    }
    if reached.is_empty() {
        if let Some(span) = domain.or_else(|| line_span_on_nurbs(surface, basis)) {
            let nearest = |point: Point3| -> Result<Option<f64>, ResourceLimit> {
                let distance = |parameter: f64| -> Result<f64, ResourceLimit> {
                    Ok(surface_point(admission, surface, geometry, parameter)?
                        .map_or(f64::INFINITY, |at| Point3::distance(at, point)))
                };
                Ok(minimum::sampled(
                    span,
                    VERTEX_SAMPLES,
                    VERTEX_REFINEMENTS,
                    f64::NEG_INFINITY,
                    distance,
                )?
                .map(|nearest| nearest.parameter))
            };
            if let (Some(first), Some(second)) = (nearest(start)?, nearest(end)?) {
                if let Some(interval) = ascending([first, second]) {
                    if reaches(interval)? && follows(interval)? {
                        reached.push(interval);
                    }
                }
            }
        }
    }
    let mut best: Option<([f64; 2], f64)> = None;
    for interval in reached {
        let distance = match (
            middle,
            surface_point(
                admission,
                surface,
                geometry,
                0.5 * (interval[0] + interval[1]),
            )?,
        ) {
            (Some(middle), Some(point)) => Point3::distance(middle, point),
            _ => 0.0,
        };
        if best.is_none_or(|(_, nearest)| distance < nearest) {
            best = Some((interval, distance));
        }
    }
    Ok(best.map(|(interval, _)| interval))
}

fn surface_point(
    admission: EvaluationAdmission<'_, '_>,
    surface: &Surface,
    geometry: &PcurveGeometry,
    parameter: f64,
) -> Result<Option<Point3>, ResourceLimit> {
    let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
        admission, geometry, parameter,
    ))?
    else {
        return Ok(None);
    };
    let uv = uv.get();
    Ok(finite_or_refusal(cadmpeg_ir::eval::decode::surface_point(
        admission,
        &surface.geometry,
        uv.u,
        uv.v,
    ))?
    .map(cadmpeg_ir::scalar::FinitePoint3::get))
}

fn vertex_parameter(
    admission: EvaluationAdmission<'_, '_>,
    surface: &SurfaceGeometry,
    geometry: &PcurveGeometry,
    point: Point3,
) -> Result<Option<f64>, ResourceLimit> {
    let uv = match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
            cadmpeg_ir::eval::nurbs_surface_parameter_and_point_near_point(
                admission, nurbs, point, None,
            )
            .map(|found| found.map(|(uv, _)| uv))?
        }
        _ => cadmpeg_ir::eval::analytic_surface_parameters(surface, point),
    };
    let Some(uv) = uv else {
        return Ok(None);
    };
    let uv = uv.get();
    let parameter = match geometry {
        PcurveGeometry::Line(line) => {
            let origin = line.origin().as_raw();
            let direction = line.direction().as_raw();
            let length = direction.u * direction.u + direction.v * direction.v;
            let [lifts_u, lifts_v] = angular_parameters(surface).map(|angular| {
                if angular {
                    &PERIOD_LIFTS[..]
                } else {
                    &PERIOD_LIFTS[..1]
                }
            });
            let mut nearest: Option<(f64, f64)> = None;
            for lift_u in lifts_u {
                for lift_v in lifts_v {
                    let offset = [uv.u + lift_u - origin.u, uv.v + lift_v - origin.v];
                    let parameter = (offset[0] * direction.u + offset[1] * direction.v) / length;
                    let across =
                        (offset[0] * direction.v - offset[1] * direction.u).abs() / length.sqrt();
                    if nearest.is_none_or(|(_, distance)| {
                        distance > EPS_LINE_PARAMETER_ACROSS && across < distance
                    }) {
                        nearest = Some((parameter, across));
                    }
                }
            }
            nearest.map(|(parameter, _)| parameter)
        }
        harmonic => harmonic.harmonic_axes().map(|[center, cosine, sine]| {
            let offset = [uv.u - center.u, uv.v - center.v];
            let determinant = cosine.u * sine.v - sine.u * cosine.v;
            let cos = (offset[0] * sine.v - sine.u * offset[1]) / determinant;
            let sin = (cosine.u * offset[1] - offset[0] * cosine.v) / determinant;
            sin.portable_atan2(cos)
        }),
    };
    Ok(parameter.filter(|parameter| parameter.is_finite()))
}

/// The parameters of the line pcurve `geometry` inside the knot rectangle of
/// the B-spline `surface`. `None` for another pair of geometries or a line that
/// misses the rectangle.
fn line_span_on_nurbs(surface: &Surface, geometry: &PcurveGeometry) -> Option<[f64; 2]> {
    let (SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)), PcurveGeometry::Line(line)) =
        (&surface.geometry, geometry)
    else {
        return None;
    };
    let knot_domain = |knots: &[f64], degree: u32, count: usize| {
        let degree = usize::try_from(degree).ok()?;
        Some([*knots.get(degree)?, *knots.get(count)?])
    };
    let (Some(u_domain), Some(v_domain)) = (
        knot_domain(
            nurbs.u_knots().as_slice(),
            nurbs.u_degree(),
            nurbs.u_count(),
        ),
        knot_domain(
            nurbs.v_knots().as_slice(),
            nurbs.v_degree(),
            nurbs.v_count(),
        ),
    ) else {
        return None;
    };
    let origin = line.origin().as_raw();
    let direction = line.direction().as_raw();
    let mut span = [f64::NEG_INFINITY, f64::INFINITY];
    for (start, step, [low, high]) in [
        (origin.u, direction.u, u_domain),
        (origin.v, direction.v, v_domain),
    ] {
        if step == 0.0 {
            if !(low..=high).contains(&start) {
                return None;
            }
            continue;
        }
        let ends = [(low - start) / step, (high - start) / step];
        span = [
            span[0].max(ends[0].min(ends[1])),
            span[1].min(ends[0].max(ends[1])),
        ];
    }
    if !(span[0].is_finite() && span[1].is_finite() && span[0] < span[1]) {
        return None;
    }
    Some(span)
}

fn along_coedge(along_edge: Sense, coedge: &Coedge) -> Sense {
    match along_edge {
        Sense::Forward => coedge.sense,
        Sense::Reversed => coedge.sense.reversed(),
    }
}

fn fit_tolerance(pcurve: &Pcurve) -> f64 {
    pcurve
        .fit_tolerance()
        .map_or(0.0, cadmpeg_ir::geometry::legacy_cache::FitTolerance::get)
}

const CLOSED_CURVE_STEPS: u8 = 8;

fn closed_curve_fractions() -> impl Iterator<Item = f64> {
    (0..CLOSED_CURVE_STEPS).map(|step| f64::from(step) / f64::from(CLOSED_CURVE_STEPS))
}

fn doubled_area(
    points: impl Iterator<Item = Result<Option<Point3>, ResourceLimit>>,
) -> Result<Option<Vector3>, ResourceLimit> {
    let mut origin = None;
    let mut area = Vector3::new(0.0, 0.0, 0.0);
    let mut previous = area;
    for point in points {
        let Some(at) = point? else {
            return Ok(None);
        };
        let next = at.vector_from(*origin.get_or_insert(at));
        let cross = previous.cross(next);
        area = Vector3::new(area.x + cross.x, area.y + cross.y, area.z + cross.z);
        previous = next;
    }
    Ok(Some(area))
}

const VERTEX_SAMPLES: u32 = 64;

const VERTEX_REFINEMENTS: u32 = 96;

fn angular_parameters(surface: &SurfaceGeometry) -> [bool; 2] {
    match surface.solved() {
        Some(SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_)) => [true, false],
        Some(SolvedSurfaceGeometry::Sphere(_) | SolvedSurfaceGeometry::Torus(_)) => [true, true],
        _ => [false, false],
    }
}

const EPS_LINE_PARAMETER_ACROSS: f64 = 1.0e-9;

const PERIOD_LIFTS: [f64; 3] = [0.0, -TAU, TAU];

pub(crate) fn ascending([first, second]: [f64; 2]) -> Option<[f64; 2]> {
    (first.is_finite() && second.is_finite() && first != second)
        .then(|| [first.min(second), first.max(second)])
}

#[cfg(test)]
mod tests;

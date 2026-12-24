// SPDX-License-Identifier: Apache-2.0
//! The interval of a parameter-space curve use that states no range.
//!
//! A target writes a parameter-space curve over a finite interval. The
//! interval of a use that states none ends where the curve evaluates through
//! the face surface to the edge vertices, within the edge, vertex and pcurve
//! fit tolerances and at least within the resolution of the target.
//!
//! The use takes the edge interval when the pcurve shares the edge curve's
//! parameter, then the domain of a spline, and otherwise the pcurve parameters
//! of the vertices' surface parameters. Of the arcs of a harmonic pcurve
//! between those parameters, the use takes the arc whose middle lies nearest
//! the middle of the edge curve. A line on a B-spline surface whose vertex
//! surface parameters reach no interval takes the line parameters whose surface
//! points lie nearest the vertices inside the knot rectangle.

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use cadmpeg_core::decode::ResourceLimit;

use crate::document::CadIr;
use crate::eval::admission::EvaluationAdmission;
use crate::eval::end_order::{EndMisses, EndOrder};
use crate::eval::finite_or_refusal;
use crate::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata};
use crate::geometry::procedural_curves::DirectedParameterRange;
use crate::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use crate::ids::{LoopId, SurfaceId, VertexId};
use crate::index::{ModelIndex, StandardIndex};
use crate::math::portable::Portable;
use crate::math::{Point3, Vector3};
use crate::topology::{Coedge, Edge, EdgeCarrier, IncreasingParameterInterval, Sense};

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
                if support(pcurve).is_none_or(|on| face == Some(on)) {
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
        let Some([low, high]) =
            ascending(interval).filter(|_| support(pcurve).is_none_or(|on| face == Some(on)))
        else {
            return Ok(None);
        };
        let sense = self.use_sense(coedge, pcurve, [low, high])?;
        Ok(sense.and_then(|sense| {
            DirectedParameterRange::new(match sense {
                Sense::Forward => [low, high],
                Sense::Reversed => [high, low],
            })
            .ok()
        }))
    }

    fn face_surface(&self, coedge: &Coedge) -> Option<&'a Surface> {
        let surface = self.loop_surfaces.get(&coedge.owner_loop)?;
        self.index.surfaces(surface.as_str(), StandardIndex)
    }

    /// The distance within which a point lies at a vertex of `edge`, whose
    /// vertices have the tolerances `vertices`.
    fn allowance(&self, edge: &Edge, vertices: [Option<f64>; 2]) -> f64 {
        edge.tolerance
            .map(crate::scalar::PositiveLength::get)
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
        let allowance = self
            .allowance(edge, [start_tolerance, end_tolerance])
            .max(fit_tolerance(pcurve));
        let reaches = |interval: [f64; 2]| -> Result<bool, ResourceLimit> {
            let (Some(first), Some(second)) = (
                self.surface_point(surface, &pcurve.geometry, interval[0])?,
                self.surface_point(surface, &pcurve.geometry, interval[1])?,
            ) else {
                return Ok(false);
            };
            Ok(EndMisses::new([first, second], [start, end])
                .within(allowance)
                .is_some())
        };
        let domain = finite_domain(&pcurve.geometry);
        let of_edge = match &edge.carrier {
            EdgeCarrier::Bounded(_, interval) => Some(interval.endpoints()),
            _ => None,
        };
        let of_edge = match (of_edge, domain) {
            (Some([first, last]), Some([low, high])) => Some([first.max(low), last.min(high)]),
            (of_edge, _) => of_edge,
        };
        for interval in [of_edge, domain].into_iter().flatten() {
            if interval[0] < interval[1] && reaches(interval)? {
                return Ok(Some(interval));
            }
        }
        if domain.is_some() {
            return Ok(None);
        }
        let mut candidates = Vec::new();
        if let (Some(first), Some(second)) = (
            self.vertex_parameter(&surface.geometry, &pcurve.geometry, start)?,
            self.vertex_parameter(&surface.geometry, &pcurve.geometry, end)?,
        ) {
            if matches!(pcurve.geometry, PcurveGeometry::Line(_)) {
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
            if reaches(interval)? {
                reached.push(interval);
            }
        }
        if reached.is_empty() {
            if let (Some(first), Some(second)) = (
                self.line_parameter_on_nurbs(surface, &pcurve.geometry, start)?,
                self.line_parameter_on_nurbs(surface, &pcurve.geometry, end)?,
            ) {
                if let Some(interval) = ascending([first, second]) {
                    if reaches(interval)? {
                        reached.push(interval);
                    }
                }
            }
        }
        let middle = self.edge_middle(edge)?;
        let mut best: Option<([f64; 2], f64)> = None;
        for interval in reached {
            let distance = match (
                middle,
                self.surface_point(surface, &pcurve.geometry, 0.5 * (interval[0] + interval[1]))?,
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
        let image = |pcurve: &Pcurve, at: f64| self.surface_point(surface, &pcurve.geometry, at);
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
            self.surface_point(surface, &pcurve.geometry, interval[0])?,
            self.surface_point(surface, &pcurve.geometry, interval[1])?,
            self.edge_point(edge, 0.0)?,
            self.edge_point(edge, 1.0)?,
        ) else {
            return Ok(None);
        };
        Ok(Some(EndMisses::new([first, second], [start, end])))
    }

    /// The edge curve point at the middle of the stated edge interval.
    fn edge_middle(&self, edge: &Edge) -> Result<Option<Point3>, ResourceLimit> {
        if !matches!(edge.carrier, EdgeCarrier::Bounded(..)) {
            return Ok(None);
        }
        self.edge_point(edge, 0.5)
    }

    /// The edge curve point at `fraction` of the edge interval, which is one
    /// traversal of the curve for a closed edge that states none.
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
        Ok(finite_or_refusal(crate::eval::decode::curve_point(
            self.admission,
            &curve.geometry,
            first + fraction * (second - first),
        ))?
        .map(crate::units::FinitePoint3::get))
    }

    fn vertex(&self, id: &VertexId) -> Option<(Point3, Option<f64>)> {
        self.index.vertex_position(id.as_str()).copied()
    }

    /// The surface point of the pcurve at `parameter`.
    fn surface_point(
        &self,
        surface: &Surface,
        geometry: &PcurveGeometry,
        parameter: f64,
    ) -> Result<Option<Point3>, ResourceLimit> {
        let Some(uv) = finite_or_refusal(crate::eval::decode::pcurve_uv(
            self.admission,
            geometry,
            parameter,
        ))?
        else {
            return Ok(None);
        };
        let uv = uv.get();
        Ok(finite_or_refusal(crate::eval::decode::surface_point(
            self.admission,
            &surface.geometry,
            uv.u,
            uv.v,
        ))?
        .map(crate::units::FinitePoint3::get))
    }

    /// The pcurve parameter of the surface parameters of `point`. A line takes
    /// the period lift of those parameters nearest the line, over the angular
    /// surface parameters.
    fn vertex_parameter(
        &self,
        surface: &SurfaceGeometry,
        geometry: &PcurveGeometry,
        point: Point3,
    ) -> Result<Option<f64>, ResourceLimit> {
        let uv = match surface {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                crate::eval::nurbs_surface_parameter_near_point(self.admission, nurbs, point, None)?
            }
            _ => crate::eval::analytic_surface_parameters(surface, point),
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
                        let parameter =
                            (offset[0] * direction.u + offset[1] * direction.v) / length;
                        let across = (offset[0] * direction.v - offset[1] * direction.u).abs()
                            / length.sqrt();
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

    /// The parameter of the line pcurve `geometry` inside the knot rectangle of
    /// the B-spline `surface` whose surface point lies nearest `point`. The search
    /// samples the line and refines the nearest sample by golden-section search,
    /// so it reads no surface inverse, which can take another preimage of the
    /// point or stop at a singular Jacobian. `None` for another pair of
    /// geometries or a line that misses the rectangle.
    ///
    /// # Errors
    ///
    /// Returns [`ResourceLimit`] when an evaluation refuses to continue.
    fn line_parameter_on_nurbs(
        &self,
        surface: &Surface,
        geometry: &PcurveGeometry,
        point: Point3,
    ) -> Result<Option<f64>, ResourceLimit> {
        let (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
            PcurveGeometry::Line(line),
        ) = (&surface.geometry, geometry)
        else {
            return Ok(None);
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
            return Ok(None);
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
                    return Ok(None);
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
            return Ok(None);
        }
        let distance = |parameter: f64| -> Result<f64, ResourceLimit> {
            Ok(self
                .surface_point(surface, geometry, parameter)?
                .map_or(f64::INFINITY, |at| Point3::distance(at, point)))
        };
        let samples = f64::from(LINE_VERTEX_SAMPLES);
        let sample = |index: u16| span[0] + (span[1] - span[0]) * f64::from(index) / samples;
        let mut nearest: Option<(u16, f64)> = None;
        for index in 0..=LINE_VERTEX_SAMPLES {
            let at = distance(sample(index))?;
            if at.is_finite() && nearest.is_none_or(|(_, best)| at < best) {
                nearest = Some((index, at));
            }
        }
        let Some((index, _)) = nearest else {
            return Ok(None);
        };
        let mut low = sample(index.checked_sub(1).unwrap_or(index));
        let mut high = sample(
            index
                .checked_add(1)
                .filter(|next| *next <= LINE_VERTEX_SAMPLES)
                .unwrap_or(index),
        );
        let mut inner = [
            high - GOLDEN_SECTION_RATIO * (high - low),
            low + GOLDEN_SECTION_RATIO * (high - low),
        ];
        let mut at = [distance(inner[0])?, distance(inner[1])?];
        for _ in 0..LINE_VERTEX_REFINEMENTS {
            if at[0] <= at[1] {
                high = inner[1];
                inner[1] = inner[0];
                at[1] = at[0];
                inner[0] = high - GOLDEN_SECTION_RATIO * (high - low);
                at[0] = distance(inner[0])?;
            } else {
                low = inner[0];
                inner[0] = inner[1];
                at[0] = at[1];
                inner[1] = low + GOLDEN_SECTION_RATIO * (high - low);
                at[1] = distance(inner[1])?;
            }
        }
        Ok(Some(0.5 * (low + high)))
    }
}

/// `along_edge`, a sense along the edge of `coedge`, as a sense along the coedge.
fn along_coedge(along_edge: Sense, coedge: &Coedge) -> Sense {
    match along_edge {
        Sense::Forward => coedge.sense,
        Sense::Reversed => coedge.sense.reversed(),
    }
}

/// The surface that `pcurve` states for itself.
fn support(pcurve: &Pcurve) -> Option<&SurfaceId> {
    match &pcurve.metadata {
        PcurveMetadata::General { form } => form.support_surface.as_ref(),
        PcurveMetadata::AsmInline { .. } => None,
    }
}

/// The fit tolerance of `pcurve`, zero where it states none.
fn fit_tolerance(pcurve: &Pcurve) -> f64 {
    pcurve
        .fit_tolerance()
        .map_or(0.0, crate::geometry::legacy_cache::FitTolerance::get)
}

/// The equal steps at which a closed curve, or each curve of a closed chain, is
/// sampled for the sense in which it turns.
const CLOSED_CURVE_STEPS: u8 = 8;

/// The fractions of a curve before each of its [`CLOSED_CURVE_STEPS`].
fn closed_curve_fractions() -> impl Iterator<Item = f64> {
    (0..CLOSED_CURVE_STEPS).map(|step| f64::from(step) / f64::from(CLOSED_CURVE_STEPS))
}

/// Twice the vector area of the polygon through `points` of a closed curve. It
/// keeps its direction where the traversal starts at another point of the curve.
/// `None` where a point has no value.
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
        area = area + previous.cross(next);
        previous = next;
    }
    Ok(Some(area))
}

/// The equal steps over which a line pcurve inside the knot rectangle of a
/// B-spline surface is sampled for the parameter nearest a vertex.
const LINE_VERTEX_SAMPLES: u16 = 64;

/// The golden-section steps that refine the line parameter nearest a vertex
/// between the neighbours of the nearest sample.
const LINE_VERTEX_REFINEMENTS: u16 = 96;

/// The ratio by which one golden-section step shrinks its bracket.
const GOLDEN_SECTION_RATIO: f64 = 0.618_033_988_749_894_8;

/// Whether each surface parameter of `surface` is an angle, which repeats
/// with period 2π. A plane and a B-spline surface take lengths and knot
/// parameters; a cylinder and a cone take an angle and a length; a sphere and
/// a torus take two angles.
fn angular_parameters(surface: &SurfaceGeometry) -> [bool; 2] {
    match surface.solved() {
        Some(SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_)) => [true, false],
        Some(SolvedSurfaceGeometry::Sphere(_) | SolvedSurfaceGeometry::Torus(_)) => [true, true],
        _ => [false, false],
    }
}

/// The parameter-space distance from a line pcurve within which the unlifted
/// vertex parameters lie on the line.
const EPS_LINE_PARAMETER_ACROSS: f64 = 1.0e-9;

/// The angular period lifts a line pcurve's vertex parameters may take; the
/// unlifted parameters come first.
const PERIOD_LIFTS: [f64; 3] = [0.0, -TAU, TAU];

/// The interval over which a spline or a trimmed pcurve has points.
pub(super) fn finite_domain(geometry: &PcurveGeometry) -> Option<[f64; 2]> {
    let domain = match geometry {
        PcurveGeometry::Nurbs { nurbs } => crate::eval::nurbs_pcurve_parameter_domain(
            nurbs.degree(),
            nurbs.knots(),
            nurbs.pole_rows().count(),
        )?,
        PcurveGeometry::PolarNurbs { nurbs } => crate::eval::nurbs_pcurve_parameter_domain(
            nurbs.degree(),
            nurbs.knots(),
            nurbs.pole_rows().count(),
        )?,
        PcurveGeometry::Trimmed(trimmed) => {
            return ascending(trimmed.parameter_range().endpoints())
        }
        _ => return None,
    };
    Some(domain.endpoints())
}

/// The interval in ascending order, when it is finite and nonempty.
fn ascending([first, second]: [f64; 2]) -> Option<[f64; 2]> {
    (first.is_finite() && second.is_finite() && first != second)
        .then(|| [first.min(second), first.max(second)])
}

#[cfg(test)]
mod tests;

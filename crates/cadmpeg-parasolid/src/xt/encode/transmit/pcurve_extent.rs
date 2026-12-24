// SPDX-License-Identifier: Apache-2.0
//! The interval of a parameter-space curve use that states no range.
//!
//! A FIN states a line, conic, or harmonic pcurve as a B-curve over a finite
//! interval, and the reader attaches it only when the interval ends evaluate
//! through the face surface to the edge vertices within the edge, vertex, and
//! pcurve fit tolerances, and at least within the modeller linear resolution.
//! The interval takes the same allowance. A use with no range takes
//! the edge interval when the pcurve shares the edge curve's parameter, and
//! otherwise the pcurve parameters of the vertices' surface parameters. Of
//! the arcs of a harmonic pcurve between those parameters, the use takes the
//! arc whose middle lies nearest the middle of the edge curve. A line on a
//! B-spline surface whose vertex surface parameters reach no interval takes
//! the line parameters whose surface points lie nearest the vertices inside
//! the knot rectangle.

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry};
use cadmpeg_ir::geometry::{Curve, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{CurveId, EdgeId, LoopId, PointId, SurfaceId, VertexId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Coedge, Edge, EdgeCarrier, IncreasingParameterInterval, Sense, Vertex};

use super::harmonic_pcurve_axes;
use crate::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

/// The model records a use interval reads.
pub(super) struct ExtentModel<'a> {
    edges: BTreeMap<&'a EdgeId, &'a Edge>,
    vertices: BTreeMap<&'a VertexId, &'a Vertex>,
    points: BTreeMap<&'a PointId, Point3>,
    surfaces: BTreeMap<&'a SurfaceId, &'a Surface>,
    curves: BTreeMap<&'a CurveId, &'a Curve>,
    loop_surfaces: BTreeMap<&'a LoopId, &'a SurfaceId>,
}

impl<'a> ExtentModel<'a> {
    pub(super) fn new(ir: &'a CadIr) -> Self {
        let model = &ir.geometry;
        let mut loop_surfaces = BTreeMap::new();
        for face in &model.faces {
            for loop_id in face.loops.stated() {
                loop_surfaces.insert(loop_id, &face.surface);
            }
        }
        Self {
            edges: model.edges.iter().map(|edge| (&edge.id, edge)).collect(),
            vertices: model
                .vertices
                .iter()
                .map(|vertex| (&vertex.id, vertex))
                .collect(),
            points: model
                .points
                .iter()
                .map(|point| (&point.id, point.position().get()))
                .collect(),
            surfaces: model
                .surfaces
                .iter()
                .map(|surface| (&surface.id, surface))
                .collect(),
            curves: model
                .curves
                .iter()
                .map(|curve| (&curve.id, curve))
                .collect(),
            loop_surfaces,
        }
    }

    /// The ascending interval over which `pcurve`, used by `coedge` with no
    /// range, reaches the ends of the coedge's edge through the face surface.
    /// `None` when the pcurve has a finite domain or no interval reaches the
    /// ends.
    ///
    /// # Errors
    ///
    /// Returns [`ResourceLimit`] when an evaluation refuses to continue.
    pub(super) fn use_interval(
        &self,
        coedge: &Coedge,
        pcurve: &Pcurve,
    ) -> Result<Option<[f64; 2]>, ResourceLimit> {
        if matches!(pcurve.geometry, PcurveGeometry::Nurbs { .. }) {
            return Ok(None);
        }
        let Some(edge) = self.edges.get(&coedge.edge) else {
            return Ok(None);
        };
        let Some(surface) = self
            .loop_surfaces
            .get(&coedge.owner_loop)
            .and_then(|surface| self.surfaces.get(surface))
        else {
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
        let allowance = [
            edge.tolerance.map(cadmpeg_ir::scalar::PositiveLength::get),
            start_tolerance,
            end_tolerance,
            pcurve
                .fit_tolerance()
                .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
        ]
        .into_iter()
        .flatten()
        .fold(LINEAR_RESOLUTION_MM, f64::max);
        let reaches = |interval: [f64; 2]| -> Result<bool, ResourceLimit> {
            let (Some(first), Some(second)) = (
                surface_point(surface, &pcurve.geometry, interval[0])?,
                surface_point(surface, &pcurve.geometry, interval[1])?,
            ) else {
                return Ok(false);
            };
            Ok((Point3::distance(first, start) <= allowance
                && Point3::distance(second, end) <= allowance)
                || (Point3::distance(first, end) <= allowance
                    && Point3::distance(second, start) <= allowance))
        };
        if let EdgeCarrier::Bounded(_, interval) = &edge.carrier {
            if let Some(interval) = ascending(interval.endpoints()) {
                if reaches(interval)? {
                    return Ok(Some(interval));
                }
            }
        }
        let mut candidates = Vec::new();
        if let (Some(first), Some(second)) = (
            vertex_parameter(&surface.geometry, &pcurve.geometry, start)?,
            vertex_parameter(&surface.geometry, &pcurve.geometry, end)?,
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
                line_parameter_on_nurbs(surface, &pcurve.geometry, start)?,
                line_parameter_on_nurbs(surface, &pcurve.geometry, end)?,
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
                surface_point(surface, &pcurve.geometry, 0.5 * (interval[0] + interval[1]))?,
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
    /// `interval`. The interval ends lie nearer the vertices of an open edge in
    /// one order than in the other, and the pcurve turns around a closed edge
    /// in one sense. `None` when a point has no value or neither sense is
    /// nearer.
    ///
    /// # Errors
    ///
    /// Returns [`ResourceLimit`] when an evaluation refuses to continue.
    pub(super) fn use_sense(
        &self,
        coedge: &Coedge,
        pcurve: &Pcurve,
        [low, high]: [f64; 2],
    ) -> Result<Option<Sense>, ResourceLimit> {
        let (Some(edge), Some(surface)) = (
            self.edges.get(&coedge.edge),
            self.loop_surfaces
                .get(&coedge.owner_loop)
                .and_then(|surface| self.surfaces.get(surface)),
        ) else {
            return Ok(None);
        };
        let image =
            |fraction: f64| surface_point(surface, &pcurve.geometry, low + fraction * (high - low));
        let open = edge.ends.as_ref().filter(|ends| ends.start != ends.end);
        // Positive where the interval runs along the edge.
        let alignment = if let Some(ends) = open {
            let (Some((start, _)), Some((end, _)), Some(first), Some(second)) = (
                self.vertex(&ends.start),
                self.vertex(&ends.end),
                image(0.0)?,
                image(1.0)?,
            ) else {
                return Ok(None);
            };
            first.distance(end) + second.distance(start)
                - first.distance(start)
                - second.distance(end)
        } else {
            let (Some(around_edge), Some(around_pcurve)) = (
                doubled_area(|fraction| self.edge_point(edge, fraction))?,
                doubled_area(image)?,
            ) else {
                return Ok(None);
            };
            around_edge.dot(around_pcurve)
        };
        Ok(if alignment > 0.0 {
            Some(coedge.sense)
        } else if alignment < 0.0 {
            Some(coedge.sense.reversed())
        } else {
            None
        })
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
        let Some(curve) = edge.curve().and_then(|curve| self.curves.get(curve)) else {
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
            EvaluationAdmission::Standard,
            &curve.geometry,
            first + fraction * (second - first),
        ))?
        .map(cadmpeg_ir::units::FinitePoint3::get))
    }

    fn vertex(&self, id: &VertexId) -> Option<(Point3, Option<f64>)> {
        let vertex = self.vertices.get(id)?;
        let position = self.points.get(&vertex.point)?;
        Some((
            *position,
            vertex
                .tolerance
                .map(cadmpeg_ir::scalar::PositiveLength::get),
        ))
    }
}

/// The equal steps at which a closed curve is sampled for the sense in which it
/// turns.
const CLOSED_CURVE_STEPS: u8 = 8;

/// Twice the vector area of the polygon through the points of a closed curve at
/// [`CLOSED_CURVE_STEPS`] equal fractions of one traversal. It keeps its
/// direction where the traversal starts at another point of the curve.
fn doubled_area(
    point: impl Fn(f64) -> Result<Option<Point3>, ResourceLimit>,
) -> Result<Option<Vector3>, ResourceLimit> {
    let Some(origin) = point(0.0)? else {
        return Ok(None);
    };
    let mut area = Vector3::new(0.0, 0.0, 0.0);
    let mut previous = area;
    for step in 1..CLOSED_CURVE_STEPS {
        let Some(at) = point(f64::from(step) / f64::from(CLOSED_CURVE_STEPS))? else {
            return Ok(None);
        };
        let next = at.vector_from(origin);
        area = area + previous.cross(next);
        previous = next;
    }
    Ok(Some(area))
}

/// The surface point of the pcurve at `parameter`.
fn surface_point(
    surface: &Surface,
    geometry: &PcurveGeometry,
    parameter: f64,
) -> Result<Option<Point3>, ResourceLimit> {
    let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
        EvaluationAdmission::Standard,
        geometry,
        parameter,
    ))?
    else {
        return Ok(None);
    };
    let uv = uv.get();
    Ok(finite_or_refusal(cadmpeg_ir::eval::decode::surface_point(
        EvaluationAdmission::Standard,
        &surface.geometry,
        uv.u,
        uv.v,
    ))?
    .map(cadmpeg_ir::units::FinitePoint3::get))
}

/// The pcurve parameter of the surface parameters of `point`. A line takes
/// the period lift of those parameters nearest the line, over the angular
/// surface parameters.
fn vertex_parameter(
    surface: &SurfaceGeometry,
    geometry: &PcurveGeometry,
    point: Point3,
) -> Result<Option<f64>, ResourceLimit> {
    let uv = match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
            cadmpeg_ir::eval::nurbs_surface_parameter_near_point(
                EvaluationAdmission::Standard,
                nurbs,
                point,
                None,
            )?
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
        harmonic => harmonic_pcurve_axes(harmonic).map(|(center, [cosine, sine])| {
            let offset = [uv.u - center[0], uv.v - center[1]];
            let determinant = cosine[0] * sine[1] - sine[0] * cosine[1];
            let cos = (offset[0] * sine[1] - sine[0] * offset[1]) / determinant;
            let sin = (cosine[0] * offset[1] - offset[0] * cosine[1]) / determinant;
            sin.atan2(cos)
        }),
    };
    Ok(parameter.filter(|parameter| parameter.is_finite()))
}

/// The equal steps over which a line pcurve inside the knot rectangle of a
/// B-spline surface is sampled for the parameter nearest a vertex.
const LINE_VERTEX_SAMPLES: u16 = 64;

/// The golden-section steps that refine the line parameter nearest a vertex
/// between the neighbours of the nearest sample.
const LINE_VERTEX_REFINEMENTS: u16 = 96;

/// The ratio by which one golden-section step shrinks its bracket.
const GOLDEN_SECTION_RATIO: f64 = 0.618_033_988_749_894_8;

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
    surface: &Surface,
    geometry: &PcurveGeometry,
    point: Point3,
) -> Result<Option<f64>, ResourceLimit> {
    let (SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)), PcurveGeometry::Line(line)) =
        (&surface.geometry, geometry)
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
        Ok(surface_point(surface, geometry, parameter)?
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

/// The interval in ascending order, when it is finite and nonempty.
fn ascending([first, second]: [f64; 2]) -> Option<[f64; 2]> {
    (first.is_finite() && second.is_finite() && first != second)
        .then(|| [first.min(second), first.max(second)])
}

#[cfg(test)]
mod tests;

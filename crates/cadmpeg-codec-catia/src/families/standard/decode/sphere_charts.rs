// SPDX-License-Identifier: Apache-2.0
//! Sphere charts and the parameter images of circular edges in them.

use std::collections::HashMap;
use std::f64::consts::TAU;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::arc_chart::ArcChart;
use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry, SphericalGreatCirclePcurve};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::math::planar::segment::angle_in_sweep;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::units::{OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::CadIr;

use super::{
    lifted_standard_support_parameters, ANALYTIC_CURVE_ENDPOINT_TOLERANCE,
    SPHERE_CENTER_COINCIDENCE_TOLERANCE,
};
use crate::assemble::unwrap_angle;
use crate::families::standard::topology::{Boundary, FaceTopology, StandardTopology};

/// Least distance at which binary32 carriers of one edge can be told apart.
const CARRIER_AGREEMENT_FLOOR_MM: f64 = 1.0e-5;
const BINARY32_AGREEMENT_FACTOR: f64 = 3.0;
/// Distance from a pole below which an edge that passes the pole has no chart image.
const POLE_CLEARANCE_MM: f64 = 1.0e-3;
/// Largest distance between an interpolated image and the exact image.
const INTERPOLATION_FIT_MM: f64 = 1.0e-7;
const INTERPOLATION_SPANS: [u32; 5] = [4, 8, 16, 32, 64];
const SHAPE_STATIONS: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];
const IMAGE_STATIONS: [f64; 17] = [
    0.0, 0.0625, 0.125, 0.1875, 0.25, 0.3125, 0.375, 0.4375, 0.5, 0.5625, 0.625, 0.6875, 0.75,
    0.8125, 0.875, 0.9375, 1.0,
];
const PARALLEL_AXIS_COSINE_DEFICIT: f64 = 1.0e-9;
// resource-cap: MAX_CHART_CIRCLE_AXES = 4
const MAX_CHART_CIRCLE_AXES: usize = 8;

/// The parameter image of a directed circular arc over `[0, 1]`.
pub(super) struct CircleImage {
    pub(super) geometry: PcurveGeometry,
    pub(super) fit_tolerance: Option<FitTolerance>,
}

impl CircleImage {
    pub(super) const RANGE: [f64; 2] = [0.0, 1.0];
}

/// Chart image of the directed arc `arc` of `circle` on the sphere `surface`.
///
/// A parallel or a meridian maps to a line and any other great circle to its
/// great-circle locus. Every other section maps to an interpolated spline. The
/// image is absent when the arc passes a pole of the chart or when the circle
/// leaves the sphere by more than the precision of the stored carriers.
pub(super) fn circle_image(
    ctx: &DecodeContext<'_>,
    surface: &SurfaceGeometry,
    circle: &CircleCurve,
    arc: [f64; 2],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<CircleImage>, CodecError> {
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere)) = surface else {
        return Ok(None);
    };
    let locus = ArcLocus::new(sphere, sphere.frame(), circle, arc);
    if locus.sweep == 0.0 || locus.radius <= 0.0 || locus.passes_pole() {
        return Ok(None);
    }
    for geometry in [locus.line(), locus.great_circle()].into_iter().flatten() {
        if locus.carries(ctx, surface, &geometry)? {
            return Ok(Some(CircleImage {
                geometry,
                fit_tolerance: None,
            }));
        }
    }
    let Some(geometry) = locus.interpolated(ctx, surface, refusal)? else {
        return Ok(None);
    };
    Ok(locus
        .carries(ctx, surface, &geometry)?
        .then_some(CircleImage {
            geometry,
            fit_tolerance: FitTolerance::try_new(INTERPOLATION_FIT_MM).ok(),
        }))
}

/// Chart image of an edge row's arc, when the arc joins the row endpoints.
pub(super) fn edge_circle_image(
    ctx: &DecodeContext<'_>,
    surface: &SurfaceGeometry,
    circle: &CircleCurve,
    arc: [f64; 2],
    endpoints: [Point3; 2],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<CircleImage>, CodecError> {
    let joins = arc.into_iter().zip(endpoints).all(|(angle, endpoint)| {
        circle_point(circle, angle).distance(endpoint) <= ANALYTIC_CURVE_ENDPOINT_TOLERANCE
    });
    if !joins {
        return Ok(None);
    }
    circle_image(ctx, surface, circle, arc, refusal)
}

fn circle_point(circle: &CircleCurve, angle: f64) -> Point3 {
    let radius = circle.radius().get();
    circle
        .center()
        .get()
        .translated(*circle.frame().reference().as_raw(), radius * angle.cos())
        .translated(*circle.frame().binormal().as_raw(), radius * angle.sin())
}

fn in_frame(frame: &OrthonormalFrame3, vector: Vector3) -> Vector3 {
    Vector3::new(
        vector.dot(*frame.reference().as_raw()),
        vector.dot(*frame.binormal().as_raw()),
        vector.dot(*frame.axis().as_raw()),
    )
}

fn sum(left: Vector3, right: Vector3) -> Vector3 {
    Vector3::new(left.x + right.x, left.y + right.y, left.z + right.z)
}

/// A directed circular arc in the coordinates of a sphere chart, with the
/// sphere center at the origin and the polar axis along `z`.
struct ArcLocus {
    frame: OrthonormalFrame3,
    origin: Point3,
    radius: f64,
    center: Vector3,
    cosine: Vector3,
    sine: Vector3,
    normal: Vector3,
    start: f64,
    sweep: f64,
    tolerance: f64,
}

impl ArcLocus {
    fn new(
        sphere: &SphereSurface,
        frame: &OrthonormalFrame3,
        circle: &CircleCurve,
        [start, end]: [f64; 2],
    ) -> Self {
        let origin = sphere.center().get();
        let center = circle.center().get();
        let radius = circle.radius().get();
        let scale = center.x.abs().max(center.y.abs()).max(center.z.abs()) + radius;
        Self {
            frame: *frame,
            origin,
            radius: sphere.radius().get(),
            center: in_frame(frame, center.vector_from(origin)),
            cosine: in_frame(frame, circle.frame().reference().as_raw().scale(radius)),
            sine: in_frame(frame, circle.frame().binormal().as_raw().scale(radius)),
            normal: in_frame(frame, *circle.frame().axis().as_raw()),
            start,
            sweep: end - start,
            tolerance: CARRIER_AGREEMENT_FLOOR_MM
                .max(BINARY32_AGREEMENT_FACTOR * f64::from(f32::EPSILON) * scale),
        }
    }

    fn at(&self, fraction: f64) -> Vector3 {
        let angle = self.start + self.sweep * fraction;
        sum(self.center, self.radial(angle.cos(), angle.sin()))
    }

    fn radial(&self, cosine: f64, sine: f64) -> Vector3 {
        sum(self.cosine.scale(cosine), self.sine.scale(sine))
    }

    /// Unit direction in the equator plane of the station farthest from the
    /// polar axis.
    fn equator_direction(&self) -> Option<[f64; 2]> {
        let station = SHAPE_STATIONS
            .map(|fraction| self.at(fraction))
            .into_iter()
            .max_by(|left, right| left.x.hypot(left.y).total_cmp(&right.x.hypot(right.y)))?;
        let distance = station.x.hypot(station.y);
        (distance > 0.0).then(|| [station.x / distance, station.y / distance])
    }

    /// Whether every station lies in the plane of one meridian circle.
    fn contains_polar_axis(&self) -> bool {
        self.equator_direction().is_some_and(|[x, y]| {
            SHAPE_STATIONS.into_iter().all(|fraction| {
                let point = self.at(fraction);
                (point.y * x - point.x * y).abs() <= 0.5 * self.tolerance
            })
        })
    }

    /// Whether the arc runs over a pole closely enough that the azimuth turns
    /// at one point of the edge.
    fn passes_pole(&self) -> bool {
        let great = self.center.norm() <= SPHERE_CENTER_COINCIDENCE_TOLERANCE;
        if !great || self.radius * self.normal.z.abs() > POLE_CLEARANCE_MM {
            return false;
        }
        self.equator_direction().is_none_or(|[x, y]| {
            SHAPE_STATIONS.into_iter().any(|fraction| {
                let point = self.at(fraction);
                point.x * x + point.y * y < -POLE_CLEARANCE_MM
            })
        })
    }

    /// Whether the azimuth is undefined at some point of the arc.
    fn reaches_pole(&self) -> bool {
        [self.radius, -self.radius].into_iter().any(|height| {
            let pole = sum(Vector3::new(0.0, 0.0, height), self.center.scale(-1.0));
            let nearest = pole.dot(self.sine).atan2(pole.dot(self.cosine));
            let progress = ((nearest - self.start) * self.sweep.signum()).rem_euclid(TAU);
            let on_arc = (progress <= self.sweep.abs()).then(|| progress / self.sweep.abs());
            on_arc.into_iter().chain([0.0, 1.0]).any(|fraction| {
                let point = self.at(fraction);
                point.x.hypot(point.y) <= POLE_CLEARANCE_MM
            })
        })
    }

    fn line(&self) -> Option<PcurveGeometry> {
        let [start, end] = self.parallel().or_else(|| self.meridian())?;
        LinePcurve::try_new(start, Point2::new(end.u - start.u, end.v - start.v))
            .ok()
            .map(PcurveGeometry::Line)
    }

    fn parallel(&self) -> Option<[Point2; 2]> {
        const LEAST_POLAR_COSINE: f64 = 0.5;

        if self.normal.z.abs() <= LEAST_POLAR_COSINE {
            return None;
        }
        let stations = SHAPE_STATIONS.map(|fraction| self.at(fraction));
        let middle = |values: [f64; 5]| {
            let least = values.into_iter().fold(f64::INFINITY, f64::min);
            let greatest = values.into_iter().fold(f64::NEG_INFINITY, f64::max);
            (greatest - least <= self.tolerance).then(|| least.midpoint(greatest))
        };
        let height = middle(stations.map(|point| point.z))?;
        let distance = middle(stations.map(|point| point.x.hypot(point.y)))?;
        let latitude = height.atan2(distance);
        let azimuth = stations[0].y.atan2(stations[0].x);
        Some([
            Point2::new(azimuth, latitude),
            Point2::new(azimuth + self.sweep * self.normal.z.signum(), latitude),
        ])
    }

    fn meridian(&self) -> Option<[Point2; 2]> {
        if !self.contains_polar_axis() {
            return None;
        }
        let [x, y] = self.equator_direction()?;
        let azimuth = y.atan2(x);
        Some([0.0, 1.0].map(|fraction| {
            let point = self.at(fraction);
            let along = (point.x * x + point.y * y).max(0.0);
            Point2::new(azimuth, point.z.atan2(along))
        }))
    }

    fn great_circle(&self) -> Option<PcurveGeometry> {
        if self.center.norm() > self.tolerance || self.normal.z == 0.0 {
            return None;
        }
        let azimuth = |fraction: f64| {
            let point = self.at(fraction);
            point.y.atan2(point.x)
        };
        let start = azimuth(0.0);
        let turn = self.sweep.signum() * self.normal.z.signum();
        let azimuth_sweep = if self.sweep.abs() >= TAU {
            TAU
        } else {
            ((azimuth(1.0) - start) * turn).rem_euclid(TAU)
        };
        SphericalGreatCirclePcurve::try_new(
            start,
            turn * azimuth_sweep,
            (-self.normal.y / self.normal.z).atan2(-self.normal.x / self.normal.z),
            self.normal.x.hypot(self.normal.y) / self.normal.z.abs(),
        )
        .ok()
        .map(PcurveGeometry::SphericalGreatCircle)
    }

    /// Azimuth and latitude at `fraction` with their first and second
    /// derivatives in `fraction`.
    fn image_jet(&self, fraction: f64) -> Option<[[f64; 2]; 3]> {
        let angle = self.start + self.sweep * fraction;
        let (sine, cosine) = angle.sin_cos();
        let point = self.at(fraction);
        let first = self.radial(-sine, cosine).scale(self.sweep);
        let second = self.radial(cosine, sine).scale(-self.sweep * self.sweep);
        let squared = point.x * point.x + point.y * point.y;
        let distance = squared.sqrt();
        if distance <= POLE_CLEARANCE_MM {
            return None;
        }
        let moment = point.x * first.y - point.y * first.x;
        let radial = point.x * first.x + point.y * first.y;
        let distance_first = radial / distance;
        let distance_second =
            (first.x * first.x + first.y * first.y + point.x * second.x + point.y * second.y
                - distance_first * distance_first)
                / distance;
        let whole = squared + point.z * point.z;
        let rise = distance * first.z - point.z * distance_first;
        Some([
            [point.y.atan2(point.x), point.z.atan2(distance)],
            [moment / squared, rise / whole],
            [
                (point.x * second.y - point.y * second.x) / squared
                    - 2.0 * moment * radial / (squared * squared),
                (distance * second.z - point.z * distance_second) / whole
                    - 2.0 * rise * (radial + point.z * first.z) / (whole * whole),
            ],
        ])
    }

    fn interpolated(
        &self,
        ctx: &DecodeContext<'_>,
        surface: &SurfaceGeometry,
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> Result<Option<PcurveGeometry>, CodecError> {
        for spans in INTERPOLATION_SPANS {
            let step = f64::from(spans).recip();
            let mut knots = Vec::new();
            let mut lanes: [Vec<[f64; 2]>; 3] = Default::default();
            for index in 0..=spans {
                let fraction = f64::from(index) * step;
                let Some([mut position, first, second]) = self.image_jet(fraction) else {
                    return Ok(None);
                };
                if let Some(previous) = lanes[0].last() {
                    position[0] = unwrap_angle(position[0], previous[0]);
                }
                knots.push(fraction);
                for (lane, value) in lanes.iter_mut().zip([position, first, second]) {
                    lane.push(value);
                }
            }
            let [points, first, second] = &lanes;
            let Some(geometry) = crate::assemble::quintic_jet_pcurve(
                5,
                &knots,
                points,
                (first, second),
                refusal,
                "interpolated sphere section pcurve",
            ) else {
                return Ok(None);
            };
            let mut fits = true;
            for index in 0..spans {
                let stations =
                    [0.2, 0.4, 0.6, 0.8].map(|offset| (f64::from(index) + offset) * step);
                let lifted = lifted_standard_support_parameters(
                    ctx,
                    surface,
                    &ArcChart::default(),
                    &geometry,
                    stations,
                )?;
                fits = stations.into_iter().zip(lifted).all(|(fraction, point)| {
                    let exact = self.at(fraction);
                    let scale = self.radius / exact.norm();
                    point.is_some_and(|point| {
                        self.difference(point, exact.scale(scale)) <= INTERPOLATION_FIT_MM
                    })
                });
                if !fits {
                    break;
                }
            }
            if fits {
                return Ok(Some(geometry));
            }
        }
        Ok(None)
    }

    fn difference(&self, point: Point3, expected: Vector3) -> f64 {
        let actual = in_frame(&self.frame, point.vector_from(self.origin));
        sum(actual, expected.scale(-1.0)).norm()
    }

    /// Whether the lifted image stays on the arc from its start to its end.
    ///
    /// A line and a spline follow the arc at the same fraction of its angle. A
    /// great-circle locus is parameterized by azimuth, so its stations are
    /// compared with the arc as a point set.
    fn carries(
        &self,
        ctx: &DecodeContext<'_>,
        surface: &SurfaceGeometry,
        geometry: &PcurveGeometry,
    ) -> Result<bool, CodecError> {
        let by_azimuth = matches!(geometry, PcurveGeometry::SphericalGreatCircle(_));
        let lifted = lifted_standard_support_parameters(
            ctx,
            surface,
            &ArcChart::default(),
            geometry,
            IMAGE_STATIONS,
        )?;
        Ok(IMAGE_STATIONS
            .into_iter()
            .zip(lifted)
            .all(|(fraction, point)| {
                point.is_some_and(|point| {
                    let at_end = fraction == 0.0 || fraction == 1.0;
                    if by_azimuth && !at_end {
                        self.touches(point)
                    } else {
                        self.difference(point, self.at(fraction)) <= self.tolerance
                    }
                })
            }))
    }

    fn touches(&self, point: Point3) -> bool {
        let offset = sum(
            in_frame(&self.frame, point.vector_from(self.origin)),
            self.center.scale(-1.0),
        );
        let circle_radius = self.cosine.norm();
        let angle = offset.dot(self.sine).atan2(offset.dot(self.cosine));
        let slack = self.tolerance / circle_radius;
        if !angle_in_sweep(angle, self.start, self.start + self.sweep, slack) {
            return false;
        }
        let progress = ((angle - self.start) * self.sweep.signum()).rem_euclid(TAU);
        self.difference(point, self.at(progress / self.sweep.abs())) <= self.tolerance
    }
}

/// Images a chart gives the circular edges of a sphere, worst first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct ChartCost {
    absent: usize,
    interpolated: usize,
    great_circles: usize,
}

impl ChartCost {
    const STRAIGHT: Self = Self {
        absent: 0,
        interpolated: 0,
        great_circles: 0,
    };

    fn of(
        sphere: &SphereSurface,
        frame: &OrthonormalFrame3,
        circles: &[(CircleCurve, Option<[f64; 2]>)],
    ) -> Self {
        let mut cost = Self::STRAIGHT;
        for (circle, range) in circles {
            let locus = ArcLocus::new(sphere, frame, circle, range.unwrap_or([0.0, TAU]));
            if locus.line().is_some() && (range.is_none() || !locus.passes_pole()) {
                continue;
            }
            if range.is_some() && locus.passes_pole() {
                cost.absent += 1;
            } else if locus.great_circle().is_some() {
                cost.great_circles += 1;
            } else if range.is_some() && locus.reaches_pole() {
                cost.absent += 1;
            } else {
                cost.interpolated += 1;
            }
        }
        cost
    }
}

/// Give each axis-free standard sphere the polar axis that maps the most
/// circular edges to lines.
///
/// The rotation keeps the locus and the outward normal. A sphere whose chart
/// already maps every circular edge to a line keeps its frame, as does a sphere
/// that `fixed` names.
pub(super) fn align_axis_free_spheres(
    ir: &mut CadIr,
    bindings: &[(SurfaceId, bool, usize)],
    surface_indices: &HashMap<SurfaceId, usize>,
    curve_indices: &HashMap<CurveId, usize>,
    topology: &StandardTopology,
    fixed: impl Fn(&SurfaceId) -> bool,
) -> Vec<SurfaceId> {
    let mut sphere_faces: HashMap<usize, Vec<usize>> = HashMap::new();
    for (face_index, (surface_id, _, _)) in bindings.iter().enumerate() {
        let Some(&surface_index) = surface_indices.get(surface_id) else {
            continue;
        };
        if !fixed(surface_id)
            && matches!(
                ir.geometry.surfaces.get(surface_index).map(|s| &s.geometry),
                Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_)))
            )
        {
            sphere_faces
                .entry(surface_index)
                .or_default()
                .push(face_index);
        }
    }
    let mut recharted = Vec::new();
    for (surface_index, faces) in sphere_faces {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere)) =
            &ir.geometry.surfaces[surface_index].geometry
        else {
            continue;
        };
        let sphere = *sphere;
        let Some(circles) = incident_circles(ir, &faces, curve_indices, topology) else {
            continue;
        };
        let Some(frame) = better_frame(&sphere, &circles) else {
            continue;
        };
        let surface = &mut ir.geometry.surfaces[surface_index];
        surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            SphereSurface::new(sphere.center(), frame, sphere.radius()),
        ));
        recharted.push(surface.id.clone());
    }
    recharted
}

/// The candidate frame of least cost, when it costs less than the present one.
fn better_frame(
    sphere: &SphereSurface,
    circles: &[(CircleCurve, Option<[f64; 2]>)],
) -> Option<OrthonormalFrame3> {
    let current = ChartCost::of(sphere, sphere.frame(), circles);
    if current == ChartCost::STRAIGHT {
        return None;
    }
    candidate_axes(sphere, circles)
        .into_iter()
        .filter_map(|axis| {
            let frame = OrthonormalFrame3::from_units(axis, axis.derived_reference())?;
            Some((ChartCost::of(sphere, &frame, circles), frame))
        })
        .min_by_key(|(cost, _)| *cost)
        .filter(|(cost, _)| *cost < current)
        .map(|(_, frame)| frame)
}

/// Circular edges of `faces` with their intervals, or nothing when an edge
/// carries a construction that refers to the present chart.
fn incident_circles(
    ir: &CadIr,
    faces: &[usize],
    curve_indices: &HashMap<CurveId, usize>,
    topology: &StandardTopology,
) -> Option<Vec<(CircleCurve, Option<[f64; 2]>)>> {
    let mut circles = Vec::new();
    let coedges = faces
        .iter()
        .filter_map(|&face| topology.faces().get(face))
        .flat_map(FaceTopology::boundaries)
        .flat_map(Boundary::coedges);
    for edge_use in coedges {
        let Some(edge) = ir.geometry.edges.get(edge_use.edge_row) else {
            continue;
        };
        let geometry = edge
            .curve()
            .and_then(|id| curve_indices.get(id))
            .and_then(|&index| ir.geometry.curves.get(index))
            .map(|curve| &curve.geometry);
        match geometry {
            Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle))) => {
                circles.push((
                    *circle,
                    edge.param_range().map(cadmpeg_ir::units::FiniteVector::get),
                ));
            }
            Some(CurveGeometry::Procedural { .. }) => return None,
            _ => {}
        }
    }
    Some(circles)
}

/// Axes of the incident circles, with the sections off the sphere center
/// first, then the lines in which pairs of their planes meet.
fn candidate_axes(
    sphere: &SphereSurface,
    circles: &[(CircleCurve, Option<[f64; 2]>)],
) -> Vec<UnitVector3> {
    let center = sphere.center().get();
    let off_center = |circle: &CircleCurve| {
        circle.center().get().distance(center) > SPHERE_CENTER_COINCIDENCE_TOLERANCE
    };
    let mut axes: Vec<UnitVector3> = Vec::new();
    for small in [true, false] {
        for (circle, _) in circles {
            let axis = *circle.frame().axis();
            if axes.len() < MAX_CHART_CIRCLE_AXES
                && off_center(circle) == small
                && axes.iter().all(|known| {
                    known.as_raw().dot(*axis.as_raw()).abs() < 1.0 - PARALLEL_AXIS_COSINE_DEFICIT
                })
            {
                axes.push(axis);
            }
        }
    }
    let mut candidates = axes.clone();
    for (index, left) in axes.iter().enumerate() {
        for right in &axes[..index] {
            candidates.extend(UnitVector3::normalized(
                left.as_raw().cross(*right.as_raw()),
            ));
        }
    }
    candidates
}

#[cfg(test)]
mod tests;

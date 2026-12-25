// SPDX-License-Identifier: Apache-2.0
//! Lines and conics that hold the section of two surfaces.

use std::f64::consts::{PI, TAU};

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::{
    finite_or_refusal, nurbs_curve_parameter_domain, nurbs_curve_parameter_near_point,
    nurbs_pcurve_parameter_domain, nurbs_surface_isocurve,
};
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, SurfaceParameterAxis};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::IncreasingParameterInterval;

use super::fit::{SectionPoint, Sides};

/// Largest distance, in millimetres, between an exact curve and its sides.
const EXACT_MM: f64 = 1.0e-5;
/// Largest distance, in millimetres, between a surface isoline that is the
/// contact curve of a blend and the other side.
const CONTACT_MM: f64 = 1.0e-2;
/// Largest distance, in millimetres, between a curve and the points it passes.
const PASSED_MM: f64 = 2.0e-3;
/// Sine of the angle between two parallel directions.
const PARALLEL_SINE: f64 = 1.0e-6;
/// Largest distance, in millimetres, between coincident axes.
const COAXIAL_MM: f64 = 1.0e-4;
/// Largest distance, in millimetres, of a planar section from its plane.
const PLANAR_MM: f64 = 1.0e-6;
/// Points that measure a curve.
const MEASURES: usize = 9;
/// Cosine of the largest turn of one rational quadratic span.
const LARGEST_TURN_COSINE: f64 = -0.5;

/// A curve with an interval of its parameter.
type Arc = (SolvedCurveGeometry, [f64; 2]);
/// The fixed parameter and the running parameter of an isoline.
type Lanes = fn(Point2) -> [f64; 2];

/// A curve with the interval between the ends of the edge.
pub(super) struct Section {
    pub(super) curve: SolvedCurveGeometry,
    pub(super) range: [f64; 2],
    /// The largest measured distance to each side and to the vertices.
    pub(super) distance: f64,
}

/// The exact curve of the section through `track`, whose first and last points
/// are the section points at `ends`.
pub(super) fn section(
    sides: &Sides<'_, '_, '_, '_>,
    track: &[SectionPoint],
    ends: [Point3; 2],
) -> Result<Option<Section>, ResourceLimit> {
    let points = track.iter().map(|at| at.point).collect::<Vec<_>>();
    let solved = sides
        .supports
        .iter()
        .filter_map(|support| support.solved())
        .collect::<Vec<_>>();
    let candidates: [&dyn Fn() -> Option<Arc>; 4] = [
        &|| line(&points),
        &|| common_axis_circle(&solved, &points),
        &|| cylinder_ellipse(&solved, track, &points),
        &|| cone_conic(&solved, track, &points),
    ];
    for candidate in candidates {
        if let Some((curve, range)) = candidate() {
            let found = measured(sides, curve, range, ends, EXACT_MM)?;
            if found.is_some() {
                return Ok(found);
            }
        }
    }
    for side in 0..sides.supports.len() {
        if let Some((curve, range)) = isoline(sides, side, track, &points)? {
            let limit = if track.iter().all(|at| at.contact) {
                CONTACT_MM
            } else {
                EXACT_MM
            };
            let found = measured(sides, curve, range, ends, limit)?;
            if found.is_some() {
                return Ok(found);
            }
        }
    }
    Ok(None)
}

/// The line through `track`, whose points are the section points at `ends`.
pub(super) fn straight(
    sides: &Sides<'_, '_, '_, '_>,
    track: &[SectionPoint],
    ends: [Point3; 2],
) -> Result<Option<Section>, ResourceLimit> {
    let points = track.iter().map(|at| at.point).collect::<Vec<_>>();
    match line(&points) {
        Some((curve, range)) => measured(sides, curve, range, ends, EXACT_MM),
        None => Ok(None),
    }
}

/// The border of a NURBS side that passes both `ends` and is nearest to the
/// other sides. A foot search has no answer where a border collapses to a
/// point, so the ends are found on the border itself.
pub(super) fn border(
    sides: &Sides<'_, '_, '_, '_>,
    ends: [Point3; 2],
) -> Result<Option<Section>, CodecError> {
    let mut nearest = None::<Section>;
    for support in &sides.supports {
        let Some(SolvedSurfaceGeometry::Nurbs(surface)) = support.solved() else {
            continue;
        };
        let lanes = [
            (
                SurfaceParameterAxis::U,
                nurbs_pcurve_parameter_domain(
                    surface.u_degree(),
                    surface.u_knots(),
                    surface.u_count(),
                ),
            ),
            (
                SurfaceParameterAxis::V,
                nurbs_pcurve_parameter_domain(
                    surface.v_degree(),
                    surface.v_knots(),
                    surface.v_count(),
                ),
            ),
        ];
        for (axis, domain) in lanes {
            for fixed in domain
                .into_iter()
                .flat_map(IncreasingParameterInterval::endpoints)
            {
                let Some(mut curve) = nurbs_surface_isocurve(sides.ctx, surface, axis, fixed)?
                else {
                    continue;
                };
                let Some([from, to]) = passes(sides.ctx, &curve, ends)? else {
                    continue;
                };
                let range = if from < to {
                    [from, to]
                } else {
                    curve.reverse_parameterization();
                    [-from, -to]
                };
                let curve = SolvedCurveGeometry::Nurbs(curve);
                let limit = nearest.as_ref().map_or(CONTACT_MM, |found| found.distance);
                if let Some(found) = measured(sides, curve, range, ends, limit)? {
                    if nearest
                        .as_ref()
                        .is_none_or(|nearest| found.distance < nearest.distance)
                    {
                        nearest = Some(found);
                    }
                }
            }
        }
    }
    Ok(nearest)
}

/// The distinct parameters at which `curve` passes `ends`.
fn passes(
    ctx: &DecodeContext<'_>,
    curve: &NurbsCurve,
    ends: [Point3; 2],
) -> Result<Option<[f64; 2]>, CodecError> {
    let Some(domain) = nurbs_curve_parameter_domain(curve) else {
        return Ok(None);
    };
    let mut parameters = [0.0; 2];
    for (parameter, end) in parameters.iter_mut().zip(ends) {
        let mut found = None;
        for tolerance in [EXACT_MM, PASSED_MM] {
            for seed in domain.endpoints() {
                if found.is_none() {
                    found = nurbs_curve_parameter_near_point(ctx, curve, end, tolerance, seed)?;
                }
            }
        }
        let Some(found) = found else {
            return Ok(None);
        };
        *parameter = found.get();
    }
    Ok((parameters[0] != parameters[1]).then_some(parameters))
}

/// The candidate with its distance to the sides, when that is within `limit`.
fn measured(
    sides: &Sides<'_, '_, '_, '_>,
    curve: SolvedCurveGeometry,
    range: [f64; 2],
    ends: [Point3; 2],
    limit: f64,
) -> Result<Option<Section>, ResourceLimit> {
    let at = |fraction: f64| -> Result<Option<Point3>, ResourceLimit> {
        let parameter = range[0] + (range[1] - range[0]) * fraction;
        Ok(
            finite_or_refusal(cadmpeg_ir::eval::decode::curve_point_solved(
                sides.ctx, &curve, parameter,
            ))?
            .map(cadmpeg_ir::units::FinitePoint3::get),
        )
    };
    let mut distance = 0.0_f64;
    let mut near = Vec::new();
    for step in 0..MEASURES {
        let fraction = f64_from_index(2 * step + 1)
            .zip(f64_from_index(2 * MEASURES))
            .map_or(0.5, |(step, steps)| step / steps);
        let Some(point) = at(fraction)? else {
            return Ok(None);
        };
        let Some(miss) = sides.distance(point, &mut near)? else {
            return Ok(None);
        };
        distance = distance.max(miss);
        if distance > limit {
            return Ok(None);
        }
    }
    for (fraction, end) in [0.0, 1.0].into_iter().zip(ends) {
        let Some(point) = at(fraction)? else {
            return Ok(None);
        };
        distance = distance.max(point.distance(end));
    }
    Ok(Some(Section {
        curve,
        range,
        distance,
    }))
}

fn line(points: &[Point3]) -> Option<Arc> {
    let (first, last) = (*points.first()?, *points.last()?);
    let direction = last.vector_from(first).unit()?;
    let mut reached = 0.0;
    for point in points {
        let arm = point.vector_from(first);
        let along = arm.dot(direction);
        if (arm - direction.scale(along)).norm() > PASSED_MM || along < reached - PASSED_MM {
            return None;
        }
        reached = along;
    }
    let line = LineCurve::try_new(first, direction).ok()?;
    Some((
        SolvedCurveGeometry::Line(line),
        [0.0, last.vector_from(first).dot(direction)],
    ))
}

/// What fixes the axis of a surface of revolution.
#[derive(Clone, Copy)]
enum Axis {
    Line(Point3, Vector3),
    Point(Point3),
    Direction(Vector3),
}

impl Axis {
    fn of(surface: &SolvedSurfaceGeometry) -> Option<Self> {
        Some(match surface {
            SolvedSurfaceGeometry::Plane(plane) => Self::Direction(*plane.frame().axis().as_raw()),
            SolvedSurfaceGeometry::Sphere(sphere) => Self::Point(sphere.center().get()),
            SolvedSurfaceGeometry::Cylinder(cylinder) => {
                Self::Line(cylinder.origin().get(), *cylinder.frame().axis().as_raw())
            }
            SolvedSurfaceGeometry::Cone(cone) => {
                Self::Line(cone.origin().get(), *cone.frame().axis().as_raw())
            }
            SolvedSurfaceGeometry::Torus(torus) => {
                Self::Line(torus.center().get(), *torus.frame().axis().as_raw())
            }
            _ => return None,
        })
    }

    fn common(self, other: Self) -> Option<(Point3, Vector3)> {
        let parallel = |a: Vector3, b: Vector3| a.cross(b).norm() <= PARALLEL_SINE;
        let holds = |origin: Point3, direction: Vector3, point: Point3| {
            let arm = point.vector_from(origin);
            (arm - direction.scale(arm.dot(direction))).norm() <= COAXIAL_MM
        };
        match (self, other) {
            (Self::Line(origin, a), Self::Line(point, b)) => {
                (parallel(a, b) && holds(origin, a, point)).then_some((origin, a))
            }
            (Self::Line(origin, a), Self::Point(point))
            | (Self::Point(point), Self::Line(origin, a)) => {
                holds(origin, a, point).then_some((origin, a))
            }
            (Self::Line(origin, a), Self::Direction(b))
            | (Self::Direction(b), Self::Line(origin, a)) => parallel(a, b).then_some((origin, a)),
            (Self::Point(point), Self::Direction(direction))
            | (Self::Direction(direction), Self::Point(point)) => Some((point, direction)),
            (Self::Point(a), Self::Point(b)) => Some((a, b.vector_from(a).unit()?)),
            (Self::Direction(_), Self::Direction(_)) => None,
        }
    }
}

/// The circle of two surfaces of revolution about one axis.
fn common_axis_circle(solved: &[&SolvedSurfaceGeometry], points: &[Point3]) -> Option<Arc> {
    let [first, second] = solved else {
        return None;
    };
    let (origin, axis) = Axis::of(first)?.common(Axis::of(second)?)?;
    let count = f64_from_index(points.len())?;
    let mut height = 0.0;
    let mut radius = 0.0;
    for point in points {
        let arm = point.vector_from(origin);
        let along = arm.dot(axis);
        height += along / count;
        radius += (arm - axis.scale(along)).norm() / count;
    }
    for surface in [first, second] {
        if let SolvedSurfaceGeometry::Cylinder(cylinder) = surface {
            radius = cylinder.radius().get();
        }
    }
    if radius <= PASSED_MM {
        return None;
    }
    let center = origin.translated(axis, height);
    let arm = points.first()?.vector_from(center);
    let reference = (arm - axis.scale(arm.dot(axis))).unit()?;
    let across = axis.cross(reference);
    let sweep = sweep(points, |point| {
        let arm = point.vector_from(center);
        arm.dot(across).atan2(arm.dot(reference))
    })?;
    let axis = if sweep < 0.0 { axis.scale(-1.0) } else { axis };
    let circle = CircleCurve::try_new(center, axis, reference, radius).ok()?;
    Some((SolvedCurveGeometry::Circle(circle), [0.0, sweep.abs()]))
}

/// The turn of an angle along `points`, whose steps are at most a half turn. The
/// points do not say the direction of a step of exactly a half turn. It counts as
/// positive, so two such steps make a full circle.
fn sweep(points: &[Point3], angle: impl Fn(Point3) -> f64) -> Option<f64> {
    let mut total = 0.0;
    for pair in points.windows(2) {
        let step = (angle(pair[1]) - angle(pair[0])).rem_euclid(TAU);
        total += if step > PI { step - TAU } else { step };
    }
    (total != 0.0 && total.abs() <= TAU + EXACT_MM).then_some(total)
}

/// The plane that holds the section: a planar side, or the plane through the
/// section points where they are coplanar.
fn section_plane(
    solved: &[&SolvedSurfaceGeometry],
    track: &[SectionPoint],
    points: &[Point3],
) -> Option<(Point3, Vector3)> {
    for surface in solved {
        if let SolvedSurfaceGeometry::Plane(plane) = surface {
            return Some((plane.origin().get(), *plane.frame().axis().as_raw()));
        }
    }
    if track.iter().any(|at| at.contact) {
        return None;
    }
    let first = *points.first()?;
    let far = points
        .iter()
        .map(|point| point.vector_from(first))
        .max_by(|a, b| a.norm().total_cmp(&b.norm()))?;
    let normal = points
        .iter()
        .map(|point| far.cross(point.vector_from(first)))
        .max_by(|a, b| a.norm().total_cmp(&b.norm()))?
        .unit()?;
    points
        .iter()
        .all(|point| point.vector_from(first).dot(normal).abs() <= PLANAR_MM)
        .then_some((first, normal))
}

fn cylinder_ellipse(
    solved: &[&SolvedSurfaceGeometry],
    track: &[SectionPoint],
    points: &[Point3],
) -> Option<Arc> {
    let cylinder = solved.iter().find_map(|surface| match surface {
        SolvedSurfaceGeometry::Cylinder(cylinder) => Some(cylinder),
        _ => None,
    })?;
    let (origin, normal) = section_plane(solved, track, points)?;
    let axis = *cylinder.frame().axis().as_raw();
    let cosine = normal.dot(axis);
    if cosine.abs() <= PARALLEL_SINE {
        return None;
    }
    let on_axis = cylinder.origin().get();
    let center = on_axis.translated(axis, origin.vector_from(on_axis).dot(normal) / cosine);
    let major = (axis - normal.scale(cosine)).unit()?;
    let radius = cylinder.radius().get();
    let long = radius / cosine.abs();
    let across = normal.cross(major);
    let angle = |point: Point3| {
        let arm = point.vector_from(center);
        (arm.dot(across) / radius).atan2(arm.dot(major) / long)
    };
    let sweep = sweep(points, angle)?;
    let start = angle(*points.first()?);
    let (normal, start) = if sweep < 0.0 {
        (normal.scale(-1.0), -start)
    } else {
        (normal, start)
    };
    let ellipse = EllipseCurve::try_new(center, normal, major, long, radius).ok()?;
    let range = crate::nurbs::canonical_periodic_range([start, start + sweep.abs()])?;
    Some((SolvedCurveGeometry::Ellipse(ellipse), range))
}

/// The planar section of a cone as one rational quadratic span.
fn cone_conic(
    solved: &[&SolvedSurfaceGeometry],
    track: &[SectionPoint],
    points: &[Point3],
) -> Option<Arc> {
    if !solved
        .iter()
        .any(|surface| matches!(surface, SolvedSurfaceGeometry::Cone(_)))
        || track.iter().any(|at| at.contact)
    {
        return None;
    }
    let (_, normal) = section_plane(solved, track, points)?;
    let tangent = |at: &SectionPoint, heading: Vector3| {
        let [first, second] = at.feet.as_slice() else {
            return None;
        };
        let along = first.normal.cross(second.normal).unit()?;
        Some(if along.dot(heading) < 0.0 {
            along.scale(-1.0)
        } else {
            along
        })
    };
    let [.., before, last] = points else {
        return None;
    };
    let [first, after, ..] = points else {
        return None;
    };
    let leaving = tangent(track.first()?, after.vector_from(*first))?;
    let arriving = tangent(track.last()?, last.vector_from(*before))?;
    if leaving.dot(arriving) <= LARGEST_TURN_COSINE {
        return None;
    }
    // The end tangents meet at the middle pole.
    let turn = leaving.cross(arriving).dot(normal);
    if turn.abs() <= PARALLEL_SINE {
        return None;
    }
    let chord = last.vector_from(*first);
    let reach = chord.cross(arriving).dot(normal) / turn;
    if reach <= 0.0 {
        return None;
    }
    let middle = first.translated(leaving, reach);
    // A conic point states its barycentric coordinates in the pole triangle,
    // and these fix the middle weight.
    let to_middle = middle.vector_from(*first);
    let area = to_middle.cross(chord).dot(normal);
    let weight = points[1..points.len() - 1]
        .iter()
        .filter_map(|point| {
            let arm = point.vector_from(*first);
            let inner = arm.cross(chord).dot(normal) / area;
            let end = to_middle.cross(arm).dot(normal) / area;
            let start = 1.0 - inner - end;
            (inner > 0.0 && end > 0.0 && start > 0.0)
                .then(|| (inner, (inner * inner / (4.0 * start * end)).sqrt()))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))?
        .1;
    let curve = NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![*first, middle, *last],
        Some(vec![1.0, weight, 1.0]),
        false,
    )
    .ok()?;
    Some((SolvedCurveGeometry::Nurbs(curve), [0.0, 1.0]))
}

/// The isoline of a NURBS side that passes the section points.
fn isoline(
    sides: &Sides<'_, '_, '_, '_>,
    side: usize,
    track: &[SectionPoint],
    points: &[Point3],
) -> Result<Option<Arc>, ResourceLimit> {
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) = sides.supports[side].solved() else {
        return Ok(None);
    };
    let axes: [(SurfaceParameterAxis, Lanes); 2] = [
        (SurfaceParameterAxis::U, |uv| [uv.u, uv.v]),
        (SurfaceParameterAxis::V, |uv| [uv.v, uv.u]),
    ];
    for (axis, (fixed_axis, lanes)) in axes.into_iter().enumerate() {
        let rows = track
            .iter()
            .map(|at| lanes(at.feet[side].uv))
            .collect::<Vec<_>>();
        let speed = track
            .iter()
            .map(|at| at.feet[side].partials[axis].norm())
            .fold(0.0, f64::max);
        let (low, high) = rows
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), row| {
                (low.min(row[0]), high.max(row[0]))
            });
        if (high - low) * speed > 2.0 * PASSED_MM {
            continue;
        }
        let (degree, knots, count) = if axis == 0 {
            (surface.u_degree(), surface.u_knots(), surface.u_count())
        } else {
            (surface.v_degree(), surface.v_knots(), surface.v_count())
        };
        let mut fixed = 0.5 * (low + high);
        if let Some(domain) = nurbs_pcurve_parameter_domain(degree, knots.as_ref(), count) {
            for border in domain.endpoints() {
                if (border - fixed).abs() * speed <= PASSED_MM {
                    fixed = border;
                }
            }
        }
        let rising = rows.windows(2).all(|pair| pair[0][1] < pair[1][1]);
        if !rising && !rows.windows(2).all(|pair| pair[0][1] > pair[1][1]) {
            continue;
        }
        let Some(mut curve) = nurbs_surface_isocurve(sides.ctx, surface, fixed_axis, fixed)? else {
            continue;
        };
        let passes = rows
            .iter()
            .zip(points)
            .try_fold(true, |passes, (row, point)| {
                let found = finite_or_refusal(cadmpeg_ir::eval::decode::nurbs_curve_point_at(
                    sides.ctx, &curve, row[1],
                ))?;
                Ok::<_, ResourceLimit>(
                    passes && found.is_some_and(|found| found.get().distance(*point) <= PASSED_MM),
                )
            })?;
        if !passes {
            continue;
        }
        let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
            continue;
        };
        let range = if rising {
            [first[1], last[1]]
        } else {
            curve.reverse_parameterization();
            [-first[1], -last[1]]
        };
        return Ok(Some((SolvedCurveGeometry::Nurbs(curve), range)));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
    use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};

    use super::common_axis_circle;

    #[test]
    fn two_steps_of_a_half_turn_make_a_full_circle() {
        let origin = Point3::new(0.0, 0.0, 0.0);
        let (x, z) = (Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0));
        let cylinder =
            SolvedSurfaceGeometry::Cylinder(CylinderSurface::try_new(origin, z, x, 2.0).unwrap());
        let plane = SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(origin, z, x).unwrap());
        let points = [2.0, -2.0, 2.0].map(|x| Point3::new(x, 0.0, 0.0));
        let (curve, range) = common_axis_circle(&[&cylinder, &plane], &points).unwrap();
        assert!(matches!(curve, SolvedCurveGeometry::Circle(_)));
        assert_eq!(range, [0.0, TAU]);
    }
}

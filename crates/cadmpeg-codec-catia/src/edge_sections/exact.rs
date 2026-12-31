// SPDX-License-Identifier: Apache-2.0
//! Lines and conics that hold the section of two surfaces.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::{PI, TAU};

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::{
    finite_or_refusal, nurbs_curve_parameter_near_point, nurbs_surface_isocurve,
};
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve};
use cadmpeg_ir::geometry::nurbs::{nurbs_curve_parameter_domain, nurbs_pcurve_parameter_domain};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface, SurfaceParameterAxis};
use cadmpeg_ir::geometry::section::{plane_cylinder, CylinderSection, CylinderSectionLimits};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::point_plane::PointPlane;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::UnitVector3;

use super::fit::{SectionPoint, Sides, CONTACT_SINE};
use cadmpeg_ir::eval::normal_pair::NormalPair;

use crate::support::Foot;

const EXACT_MM: f64 = 1.0e-5;
/// A step this far past a half turn is still that half turn. `atan2` of a
/// displayed point can sit a few ulps over `PI`, and folding those steps
/// the other way cancels two half turns to nothing.
const HALF_TURN_SLACK: f64 = 1.0e-6;
const CONTACT_MM: f64 = 1.0e-2;
const PASSED_MM: f64 = 2.0e-3;
const PARALLEL_SINE: f64 = 1.0e-6;
const COAXIAL_MM: f64 = 1.0e-4;
const PLANAR_MM: f64 = 1.0e-6;
const MEASURES: usize = 9;
const LARGEST_TURN_COSINE: f64 = -0.5;

type Arc = (SolvedCurveGeometry, [f64; 2]);
type Lanes = fn(Point2) -> [f64; 2];

pub(super) struct Section {
    pub(super) curve: SolvedCurveGeometry,
    pub(super) range: [f64; 2],
    pub(super) distance: f64,
}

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
    let candidates: [&dyn Fn() -> Option<Arc>; 5] = [
        &|| line(&points),
        &|| one_sphere_circle(&solved, track, &points),
        &|| common_axis_circle(&solved, &points),
        &|| cylinder_ellipse(&solved, track, &points),
        &|| cone_conic(&solved, track, &points),
    ];
    for candidate in candidates {
        if let Some((curve, range)) = candidate() {
            let found = measured(sides, curve, range, ends, EXACT_MM, None)?;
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
            let found = measured(sides, curve, range, ends, limit, None)?;
            if found.is_some() {
                return Ok(found);
            }
        }
    }
    Ok(None)
}

pub(super) fn straight(
    sides: &Sides<'_, '_, '_, '_>,
    track: &[SectionPoint],
    ends: [Point3; 2],
) -> Result<Option<Section>, ResourceLimit> {
    let points = track.iter().map(|at| at.point).collect::<Vec<_>>();
    match line(&points) {
        Some((curve, range)) => measured(sides, curve, range, ends, EXACT_MM, None),
        None => Ok(None),
    }
}

pub(super) fn border(
    sides: &Sides<'_, '_, '_, '_>,
    ends: [Point3; 2],
) -> Result<Option<Section>, CodecError> {
    matching_border(sides, ends, None)
}

pub(super) fn displayed_border(
    sides: &Sides<'_, '_, '_, '_>,
    ends: [Point3; 2],
    points: &[Point3],
) -> Result<Option<Section>, CodecError> {
    matching_border(sides, ends, Some(points))
}

#[derive(Clone, Copy)]
struct BorderSide {
    side: usize,
    axis: SurfaceParameterAxis,
    fixed: f64,
    reversed: bool,
}

impl BorderSide {
    fn uv(self, parameter: f64) -> Point2 {
        let along = if self.reversed { -parameter } else { parameter };
        match self.axis {
            SurfaceParameterAxis::U => Point2::new(self.fixed, along),
            SurfaceParameterAxis::V => Point2::new(along, self.fixed),
        }
    }
}

fn side_foot(
    sides: &Sides<'_, '_, '_, '_>,
    side: usize,
    point: Point3,
    parameter: f64,
    near: Option<Foot>,
    owner: Option<BorderSide>,
) -> Result<Option<Foot>, ResourceLimit> {
    if let Some(owner) = owner.filter(|owner| owner.side == side) {
        return sides.supports[side].foot_at(sides.ctx, owner.uv(parameter));
    }
    sides.supports[side].foot(sides.ctx, point, near)
}

fn matching_border(
    sides: &Sides<'_, '_, '_, '_>,
    ends: [Point3; 2],
    trace: Option<&[Point3]>,
) -> Result<Option<Section>, CodecError> {
    let mut nearest = None::<Section>;
    for (owner_side, support) in sides.supports.iter().enumerate() {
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
                let reversed = from >= to;
                let range = if reversed {
                    curve.reverse_parameterization();
                    [-from, -to]
                } else {
                    [from, to]
                };
                if let Some(points) = trace {
                    if !follows_trace(sides.ctx, &curve, range, points)? {
                        continue;
                    }
                }
                let owner = BorderSide {
                    side: owner_side,
                    axis,
                    fixed,
                    reversed,
                };
                let curve = SolvedCurveGeometry::Nurbs(curve);
                let ic = match trace {
                    None => true,
                    Some(_) => interior_contact(sides, &curve, range, owner)?,
                };
                let bound = if ic { CONTACT_MM } else { EXACT_MM };
                let limit = nearest
                    .as_ref()
                    .map_or(bound, |found| found.distance.min(bound));
                if let Some(found) = measured(sides, curve, range, ends, limit, Some(owner))? {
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

fn follows_trace(
    ctx: &DecodeContext<'_>,
    curve: &NurbsCurve,
    range: [f64; 2],
    points: &[Point3],
) -> Result<bool, CodecError> {
    let [_, interior @ .., _] = points else {
        return Ok(true);
    };
    let [low, high] = range;
    let mut previous = low;
    for &point in interior {
        let Some(found) = nurbs_curve_parameter_near_point(ctx, curve, point, PASSED_MM, previous)?
        else {
            return Ok(false);
        };
        let param = found.get();
        if param < previous - EXACT_MM || param > high + EXACT_MM {
            return Ok(false);
        }
        previous = param.max(previous);
    }
    Ok(true)
}

fn sub_vec(a: Vector3, b: Vector3) -> Vector3 {
    Vector3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

fn interior_contact(
    sides: &Sides<'_, '_, '_, '_>,
    curve: &SolvedCurveGeometry,
    range: [f64; 2],
    owner: BorderSide,
) -> Result<bool, ResourceLimit> {
    if sides.supports.len() != 2 {
        return Ok(false);
    }
    let mut near = [None, None];
    for step in 0..MEASURES {
        let fraction = step
            .checked_mul(2)
            .and_then(|n| n.checked_add(1))
            .and_then(f64_from_index)
            .zip(MEASURES.checked_mul(2).and_then(f64_from_index))
            .map_or(0.5, |(step, steps)| step / steps);
        let parameter = range[0] + (range[1] - range[0]) * fraction;
        let Some(point) = finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
            sides.ctx, curve, parameter,
        ))?
        .map(cadmpeg_ir::scalar::FinitePoint3::get) else {
            return Ok(false);
        };
        let Some(first) = side_foot(sides, 0, point, parameter, near[0], Some(owner))? else {
            return Ok(false);
        };
        let Some(second) = side_foot(sides, 1, point, parameter, near[1], Some(owner))? else {
            return Ok(false);
        };
        near = [Some(first), Some(second)];
        let tangent = NormalPair::new([first.normal, second.normal])
            .least_step([0.0, 0.0], CONTACT_SINE * CONTACT_SINE)
            .is_none();
        if !tangent {
            return Ok(false);
        }
    }
    Ok(true)
}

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
        if let Some(found) = found {
            *parameter = found.get();
        } else {
            return Ok(None);
        }
    }
    Ok((parameters[0] != parameters[1]).then_some(parameters))
}

fn measured(
    sides: &Sides<'_, '_, '_, '_>,
    curve: SolvedCurveGeometry,
    range: [f64; 2],
    ends: [Point3; 2],
    limit: f64,
    owner: Option<BorderSide>,
) -> Result<Option<Section>, ResourceLimit> {
    let point_at = |parameter: f64| -> Result<Option<(f64, Point3)>, ResourceLimit> {
        Ok(finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
            sides.ctx, &curve, parameter,
        ))?
        .map(|point| (parameter, point.get())))
    };
    let mut distance = 0.0_f64;
    let mut near = vec![None; sides.supports.len()];
    for step in 0..MEASURES {
        let fraction = step
            .checked_mul(2)
            .and_then(|n| n.checked_add(1))
            .and_then(f64_from_index)
            .zip(MEASURES.checked_mul(2).and_then(f64_from_index))
            .map_or(0.5, |(step, steps)| step / steps);
        let parameter = range[0] + (range[1] - range[0]) * fraction;
        let Some((parameter, point)) = point_at(parameter)? else {
            return Ok(None);
        };
        let mut miss = 0.0_f64;
        for (side, near_slot) in near.iter_mut().enumerate() {
            let Some(foot) = side_foot(sides, side, point, parameter, *near_slot, owner)? else {
                return Ok(None);
            };
            let d = foot.point.distance(point);
            miss = miss.max(d);
            *near_slot = Some(foot);
        }
        distance = distance.max(miss);
        if distance > limit {
            return Ok(None);
        }
    }
    for (parameter, end) in range.into_iter().zip(ends) {
        let Some((_, point)) = point_at(parameter)? else {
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
        if sub_vec(arm, direction.scale(along)).norm() > PASSED_MM || along < reached - PASSED_MM {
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
            sub_vec(arm, direction.scale(arm.dot(direction))).norm() <= COAXIAL_MM
        };
        match (self, other) {
            (Self::Line(origin, a), Self::Line(point, b)) => {
                let (_, apart) = cadmpeg_ir::topology::parallel::lines(
                    (origin, UnitVector3::normalized(a)?),
                    (point, UnitVector3::normalized(b)?),
                    PARALLEL_SINE,
                )?;
                (apart <= COAXIAL_MM).then_some((origin, a))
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
        radius += sub_vec(arm, axis.scale(along)).norm() / count;
    }
    for surface in [first, second] {
        if let SolvedSurfaceGeometry::Cylinder(cylinder) = surface {
            radius = cylinder.radius().get();
        }
    }
    if radius <= PASSED_MM {
        return None;
    }
    circle(origin.translated(axis, height), axis, radius, points)
}

fn circle(center: Point3, axis: Vector3, radius: f64, points: &[Point3]) -> Option<Arc> {
    let arm = points.first()?.vector_from(center);
    let reference = sub_vec(arm, axis.scale(arm.dot(axis))).unit()?;
    let across = axis.cross(reference);
    let sweep = sweep(points, |point| {
        let arm = point.vector_from(center);
        arm.dot(across).atan2(arm.dot(reference))
    })?;
    let axis = if sweep < 0.0 { axis.scale(-1.0) } else { axis };
    let circle = CircleCurve::try_new(center, axis, reference, radius).ok()?;
    Some((SolvedCurveGeometry::Circle(circle), [0.0, sweep.abs()]))
}

/// The great circle between two sides of one sphere.
///
/// The common sphere does not fix the curve. A stored point between the ends
/// does, when its plane with the ends holds the center.
fn one_sphere_circle(
    solved: &[&SolvedSurfaceGeometry],
    track: &[SectionPoint],
    points: &[Point3],
) -> Option<Arc> {
    let (SolvedSurfaceGeometry::Sphere(sphere), others) = solved.split_first()? else {
        return None;
    };
    let (center, radius) = (sphere.center().get(), sphere.radius().abs().get());
    let one_sphere = track.iter().all(|at| at.contact)
        && others.iter().all(|other| {
            matches!(other, SolvedSurfaceGeometry::Sphere(other)
                if center.distance(other.center().get()) <= EXACT_MM
                    && (radius - other.radius().abs().get()).abs() <= EXACT_MM)
        });
    let plane = PointPlane::through(points)?;
    let height = center.vector_from(plane.origin).dot(plane.normal).abs();
    (one_sphere && plane.gap.max(height) <= EXACT_MM).then_some(())?;
    circle(center, plane.normal, radius, points)
}

fn sweep(points: &[Point3], angle: impl Fn(Point3) -> f64) -> Option<f64> {
    let mut total = 0.0;
    for pair in points.windows(2) {
        let step = f64::rem_euclid(angle(pair[1]) - angle(pair[0]), TAU);
        total += if step > PI + HALF_TURN_SLACK {
            step - TAU
        } else {
            step
        };
    }
    (total != 0.0 && total.abs() <= TAU + EXACT_MM).then_some(total)
}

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
    PointPlane::through(points)
        .filter(|plane| plane.gap <= PLANAR_MM)
        .map(|plane| (plane.origin, plane.normal))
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
    let radius = cylinder.radius().get();
    let CylinderSection::Ellipse {
        center,
        major_direction,
        major_radius: long,
    } = plane_cylinder(
        (origin, UnitVector3::normalized(normal)?),
        (cylinder.origin().get(), *cylinder.frame().axis()),
        radius,
        CylinderSectionLimits {
            parallel: PARALLEL_SINE,
            perpendicular: 0.0,
            contact: 0.0,
        },
    )?
    else {
        return None;
    };
    let major = *major_direction.as_raw();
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
    let inner_points = points.split_first()?.1.split_last()?.1;
    let weight = inner_points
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

fn isoline(
    sides: &Sides<'_, '_, '_, '_>,
    side: usize,
    track: &[SectionPoint],
    points: &[Point3],
) -> Result<Option<Arc>, ResourceLimit> {
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) = sides.supports[side].solved() else {
        return Ok(None);
    };
    let feet = track.iter().map(|at| at.feet[side]).collect::<Vec<_>>();
    let found = isoline_of_feet(sides.ctx, surface, &feet, points)?;
    if found.is_some() {
        return Ok(found);
    }
    match feet_on_one_side(sides, side, feet, points)? {
        Some(feet) => isoline_of_feet(sides.ctx, surface, &feet, points),
        None => Ok(None),
    }
}

/// The feet of an edge without a step across a seam. The nearest foot of a
/// point on a seam can lie at either end of the parameter. Each foot is then
/// searched from its neighbor, from the middle of the edge to its ends.
fn feet_on_one_side(
    sides: &Sides<'_, '_, '_, '_>,
    side: usize,
    mut feet: Vec<Foot>,
    points: &[Point3],
) -> Result<Option<Vec<Foot>>, ResourceLimit> {
    let middle = feet.len() / 2;
    let Some(down_end) = middle.checked_add(1) else {
        return Ok(Some(feet));
    };
    let up = (middle..feet.len())
        .zip(down_end..feet.len())
        .map(|(beside, at)| (at, beside));
    let down = (0..middle).zip(1..down_end).rev();
    for (at, beside) in up.chain(down) {
        let near = Some(feet[beside]);
        let Some(foot) = sides.supports[side].foot_beside(sides.ctx, points[at], near)? else {
            return Ok(None);
        };
        feet[at] = foot;
    }
    Ok(Some(feet))
}

fn isoline_of_feet(
    ctx: &DecodeContext<'_>,
    surface: &NurbsSurface,
    feet: &[Foot],
    points: &[Point3],
) -> Result<Option<Arc>, ResourceLimit> {
    let axes: [(SurfaceParameterAxis, Lanes); 2] = [
        (SurfaceParameterAxis::U, |uv| [uv.u, uv.v]),
        (SurfaceParameterAxis::V, |uv| [uv.v, uv.u]),
    ];
    for (axis, (fixed_axis, lanes)) in axes.into_iter().enumerate() {
        let rows = feet.iter().map(|foot| lanes(foot.uv)).collect::<Vec<_>>();
        let speed = feet
            .iter()
            .map(|foot| foot.partials[axis].norm())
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
        let Some(mut curve) = nurbs_surface_isocurve(ctx, surface, fixed_axis, fixed)? else {
            continue;
        };
        let passes = rows
            .iter()
            .zip(points)
            .try_fold(true, |passes, (row, point)| {
                let found = finite_or_refusal(cadmpeg_ir::eval::decode::nurbs_curve_point_at(
                    ctx, &curve, row[1],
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
    use std::f64::consts::{PI, TAU};

    use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
    use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};

    use super::common_axis_circle;

    #[test]
    fn two_steps_of_a_half_turn_make_a_full_circle() {
        let origin = Point3::new(0.0, 0.0, 0.0);
        let frames = [
            (
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                0.0,
            ),
            (
                Vector3::new(1.0, 1.0, 1.0),
                Vector3::new(0.0, 1.0, 0.0),
                0.0,
            ),
            (
                Vector3::new(0.2, -0.5, 0.8),
                Vector3::new(1.0, 0.3, -0.4),
                1.0e-8,
            ),
        ];
        for (axis, x_axis, past) in frames {
            let axis = axis.unit().unwrap();
            let x_axis = (x_axis - axis.scale(x_axis.dot(axis))).unit().unwrap();
            let y_axis = axis.cross(x_axis);
            let at = |angle: f64| {
                origin.translated(x_axis.scale(angle.cos()) + y_axis.scale(angle.sin()), 2.0)
            };
            let points = [at(0.0), at(PI + past), at(0.0)];
            let cylinder = SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(origin, axis, x_axis, 2.0).unwrap(),
            );
            let plane =
                SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(origin, axis, x_axis).unwrap());
            let (curve, range) = common_axis_circle(&[&cylinder, &plane], &points)
                .expect("two half turns are one circle");
            assert!(matches!(curve, SolvedCurveGeometry::Circle(_)));
            assert_eq!(range, [0.0, TAU]);
        }
    }
}

// SPDX-License-Identifier: Apache-2.0
//! Exact generator joins and complete result-face construction checks.

use crate::feature::history_views::{
    ResultStates, StateLimit, StateModel, LEGACY_CAP_CLASS, LEGACY_SIDE_CLASS,
};
use crate::feature::naming_attribute::NamingAttribute;
use crate::feature::operation::BodyBoolean;
use crate::feature::profile::selection::{PathSpan, SweepCurve};
use crate::loss::InventorLossCode;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::geometry::analytic::{ConeSurface, PlaneSurface, TorusSurface};
use cadmpeg_ir::geometry::lofts::LoftMemberForm;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3, UnitVector3};
use cadmpeg_ir::topology::{BodyKind, Face};
use cadmpeg_ir::transform::{Transform, Turn};
use cadmpeg_ir::CadIr;
use std::collections::{HashMap, HashSet};

const EPS_RESULT_POINT_MM: f64 = 1.0e-5;
const EPS_SWEEP_RADIUS_MM: f64 = 1.0e-5;
const EPS_SWEEP_PATH_MM: f64 = 1.0e-5;
const EPS_SWEEP_AXIS: f64 = 1.0e-6;

const EPS_SWEEP_APEX_MM: f64 = 1.0e-5;

const EPS_SWEEP_RATIO: f64 = 1.0e-6;

#[derive(Clone, Copy)]
pub(in crate::feature::loft_sweep) struct ResultGeometry<'a> {
    geometry: &'a Topology,
    attributes: &'a [SourceAttribute],
}

impl<'a> From<&'a CadIr> for ResultGeometry<'a> {
    fn from(model: &'a CadIr) -> Self {
        Self {
            geometry: &model.geometry,
            attributes: &model.model.attributes,
        }
    }
}

impl<'a> From<&'a cadmpeg_asm::brep::transfer::InspectionGeometry> for ResultGeometry<'a> {
    fn from(state: &'a cadmpeg_asm::brep::transfer::InspectionGeometry) -> Self {
        Self {
            geometry: &state.geometry,
            attributes: &state.attributes,
        }
    }
}

type Naming<'a> = NamingAttribute<'a, Vec<Option<AttributeValue>>>;

struct NamedFace<'a> {
    face: &'a Face,
    family: &'a str,
    values: Vec<i64>,
}

fn current_naming(attribute: &SourceAttribute) -> Option<(Naming<'_>, i64)> {
    let naming = NamingAttribute::of_attribute(attribute)?;
    if !matches!(
        naming.family,
        "INV_NMX_GEN_TAG" | "INV_NMX_SWEEPGENERATED_TAG" | "INV_NMX_ORDERED_GEN_TAG"
    ) {
        return None;
    }
    let [(source, -1)] = naming.pairs()?[..] else {
        return None;
    };
    Some((naming, source))
}

fn faces_of_one_solid<'a, T>(
    geometry: &'a Topology,
    mut names: HashMap<&str, T>,
) -> Option<(Vec<(&'a Face, T)>, &'a BodyId)> {
    let owners = geometry.body_owners();
    let mut selected = Vec::with_capacity(names.len());
    let mut body = None;
    for face in &geometry.faces {
        let Some(named) = names.remove(face.id.as_str()) else {
            continue;
        };
        let owner = owners.of_face(face)?;
        if body.is_some_and(|body| body != owner) {
            return None;
        }
        body = Some(owner);
        selected.push((face, named));
    }
    let body = body?;
    let solid = geometry
        .bodies
        .iter()
        .find(|candidate| &candidate.id == body)?
        .kind
        == BodyKind::Solid;
    (names.is_empty() && solid).then_some((selected, body))
}

fn owned_faces_with_body(
    ir: ResultGeometry<'_>,
    generator: u32,
    joined: bool,
) -> Option<(Vec<NamedFace<'_>>, &BodyId)> {
    let mut names = HashMap::new();
    for attribute in ir.attributes {
        let AttributeTarget::Face(face) = &attribute.target.entity else {
            continue;
        };
        if attribute.name == LEGACY_SWEEP_CLASS {
            match legacy_name_tail(attribute, generator) {
                LegacyOwner::Generator(tail) => {
                    if names
                        .insert(face.as_str(), ("INV_NMX_SWEEPGENERATED_TAG", tail))
                        .is_some()
                    {
                        return None;
                    }
                }
                LegacyOwner::Other => {}
                LegacyOwner::Refused => return None,
            }
            continue;
        }
        let Some((naming, source)) = current_naming(attribute) else {
            continue;
        };
        if source != i64::from(generator) {
            continue;
        }
        if names
            .insert(face.as_str(), (naming.family, naming.tail()?))
            .is_some()
        {
            return None;
        }
    }
    let (faces, body) = faces_of_one_solid(ir.geometry, names)?;
    let selected = faces
        .into_iter()
        .map(|(face, (family, values))| NamedFace {
            face,
            family,
            values,
        })
        .collect::<Vec<_>>();
    if !joined && ir.geometry.faces_of_bodies(|id| id == body).count() != selected.len() {
        return None;
    }
    Some((selected, body))
}

fn owned_faces_in(
    ir: ResultGeometry<'_>,
    generator: u32,
    joined: bool,
) -> Option<Vec<NamedFace<'_>>> {
    owned_faces_with_body(ir, generator, joined).map(|(faces, _)| faces)
}

enum Swept<'a> {
    Cap {
        face: &'a Face,
        role: i64,
        plane: &'a PlaneSurface,
    },
    Side {
        section: i64,
        span: i64,
        surface: &'a SolvedSurfaceGeometry,
    },
}

fn sweep_faces(ir: ResultGeometry<'_>, generator: u32, joined: bool) -> Option<Vec<Swept<'_>>> {
    owned_faces_in(ir, generator, joined)?
        .into_iter()
        .map(|named| {
            if named.family != "INV_NMX_SWEEPGENERATED_TAG" {
                return None;
            }
            let [section, span, role, tail @ ..] = named.values.as_slice() else {
                return None;
            };
            if tail != [0; 7] {
                return None;
            }
            let surface = ir
                .geometry
                .surfaces
                .iter()
                .find(|surface| surface.id == named.face.surface)?;
            let SurfaceGeometry::Solved(surface) = &surface.geometry else {
                return None;
            };
            match (*section, *span, *role, surface) {
                (0, 0, 4 | 12, SolvedSurfaceGeometry::Plane(plane)) => Some(Swept::Cap {
                    face: named.face,
                    role: *role,
                    plane,
                }),
                (section, span, 20, surface) => Some(Swept::Side {
                    section,
                    span,
                    surface,
                }),
                _ => None,
            }
        })
        .collect()
}

#[cfg(test)]
pub(in crate::feature::loft_sweep) fn sweep(
    ir: &CadIr,
    generator: u32,
    joined_body: bool,
    radius: f64,
    profile: i64,
    path: &[(i64, Option<SweepCurve>)],
    endpoints: [Point3; 2],
) -> Option<()> {
    sweep_in(
        ir.into(),
        generator,
        joined_body,
        radius,
        profile,
        path,
        endpoints,
    )
}

pub(in crate::feature::loft_sweep) fn sweep_in(
    ir: ResultGeometry<'_>,
    generator: u32,
    joined_body: bool,
    radius: f64,
    profile: i64,
    path: &[(i64, Option<SweepCurve>)],
    endpoints: [Point3; 2],
) -> Option<()> {
    let faces = sweep_faces(ir, generator, joined_body)?;
    let joined = |span: i64| path.iter().find(|(name, _)| *name == span)?.1;
    let mut caps = HashMap::new();
    let mut spans = HashSet::new();
    for swept in faces {
        match swept {
            Swept::Cap { face, role, .. } => {
                if caps
                    .insert(role, cap_center(ir.geometry, face, radius)?)
                    .is_some()
                {
                    return None;
                }
            }
            Swept::Side {
                section,
                span,
                surface: SolvedSurfaceGeometry::Cylinder(cylinder),
            } if section == profile
                && (cylinder.radius().get() - radius).abs() <= EPS_SWEEP_RADIUS_MM
                && joined(span).is_none_or(|curve| along_line(cylinder, curve)) =>
            {
                if !spans.insert(span) {
                    return None;
                }
            }
            Swept::Side {
                section,
                span,
                surface: SolvedSurfaceGeometry::Torus(torus),
            } if section == profile
                && (torus.minor_radius().get().abs() - radius).abs() <= EPS_SWEEP_RADIUS_MM
                && joined(span).is_none_or(|curve| about_arc(torus, curve)) =>
            {
                if !spans.insert(span) {
                    return None;
                }
            }
            Swept::Side { .. } => return None,
        }
    }
    if caps.len() != 2
        || spans.len() != path.len()
        || !path.iter().all(|(name, _)| spans.contains(name))
    {
        return None;
    }
    if !((same_point(endpoints[0], caps[&4]) && same_point(endpoints[1], caps[&12]))
        || (same_point(endpoints[1], caps[&4]) && same_point(endpoints[0], caps[&12])))
    {
        return None;
    }
    Some(())
}

fn moved(pose: Transform, curve: SweepCurve) -> Option<SweepCurve> {
    let point = |point| pose.apply_point(point).map(FinitePoint3::get);
    Some(match curve {
        SweepCurve::Line { start, end } => SweepCurve::Line {
            start: point(start)?,
            end: point(end)?,
        },
        SweepCurve::Arc {
            center,
            radius,
            normal,
        } => SweepCurve::Arc {
            center: point(center)?,
            radius,
            normal: pose.apply_vector(normal)?.get(),
        },
    })
}

fn signed_angle(axis: Vector3, from: Vector3, to: Vector3) -> f64 {
    axis.dot(from.cross(to)).atan2(from.dot(to))
}

fn section_motion(
    path: &[PathSpan],
    from_last: bool,
) -> Option<(Vec<(PathSpan, Transform)>, Transform)> {
    let ordered: Vec<PathSpan> = if from_last {
        path.iter()
            .rev()
            .map(|span| PathSpan {
                from: span.to,
                to: span.from,
                ..*span
            })
            .collect()
    } else {
        path.to_vec()
    };
    let mut pose = Transform::identity();
    let mut motions = Vec::new();
    for span in ordered {
        motions.push((span, pose));
        let motion = match span.curve {
            SweepCurve::Line { .. } => Transform::identity()
                .with_translation(FiniteVector3::new(span.to.vector_from(span.from))?),
            SweepCurve::Arc { center, normal, .. } => {
                let axis = UnitVector3::normalized(normal)?;
                let half = signed_angle(
                    *axis.as_raw(),
                    span.from.vector_from(center),
                    span.middle?.vector_from(center),
                );
                Turn::new(axis, 2.0 * half).transform(center)?.into()
            }
        };
        pose = motion.compose(pose).ok()?;
    }
    Some((motions, pose))
}

#[cfg(test)]
pub(in crate::feature::loft_sweep) fn sweep_partition(
    ir: &CadIr,
    generator: u32,
    op: BodyBoolean,
    section: &[(i64, SweepCurve)],
    plane: (Point3, Vector3),
    path: &[PathSpan],
) -> Option<()> {
    sweep_partition_in(ir.into(), generator, op, section, plane, path)
}

pub(in crate::feature::loft_sweep) fn sweep_partition_in(
    ir: ResultGeometry<'_>,
    generator: u32,
    op: BodyBoolean,
    section: &[(i64, SweepCurve)],
    plane: (Point3, Vector3),
    path: &[PathSpan],
) -> Option<()> {
    if !matches!(
        op,
        BodyBoolean::NewBody | BodyBoolean::Cut | BodyBoolean::Join
    ) {
        return None;
    }
    let normal = plane.1.unit()?;
    let in_plane =
        |point: Point3| point.vector_from(plane.0).dot(normal).abs() <= EPS_SWEEP_PATH_MM;
    [
        (in_plane(path.first()?.from), false),
        (in_plane(path.last()?.to), true),
    ]
    .into_iter()
    .filter(|(held, _)| *held)
    .find_map(|(_, from_last)| {
        let (motions, end) = section_motion(path, from_last)?;
        partition_from(
            ir,
            generator,
            op,
            Section {
                curves: section,
                normal,
            },
            path.len(),
            &motions,
            end,
        )
    })
}

#[derive(Clone, Copy)]
struct Section<'a> {
    curves: &'a [(i64, SweepCurve)],
    normal: Vector3,
}

fn partition_from(
    ir: ResultGeometry<'_>,
    generator: u32,
    op: BodyBoolean,
    Section {
        curves: section,
        normal: section_normal,
    }: Section<'_>,
    spans: usize,
    motions: &[(PathSpan, Transform)],
    end: Transform,
) -> Option<()> {
    let new_body = op == BodyBoolean::NewBody;
    let names = section
        .iter()
        .map(|(name, _)| name)
        .collect::<HashSet<_>>()
        .len();
    let faces = sweep_faces(ir, generator, !new_body)?;
    let mut caps: Vec<(i64, &PlaneSurface)> = Vec::new();
    let mut pairs = HashSet::new();
    let mut repeated = false;
    for swept in faces {
        match swept {
            Swept::Cap { role, plane, .. } => {
                repeated |= caps.iter().any(|(seen, _)| *seen == role);
                caps.push((role, plane));
            }
            Swept::Side {
                section: name,
                span,
                surface,
            } => {
                let curve = section.iter().find(|(key, _)| *key == name)?.1;
                let (joined, pose) = motions.iter().find(|(joined, _)| joined.name == span)?;
                if !surface_of_pair(moved(*pose, curve)?, joined.curve, surface) {
                    return None;
                }
                repeated |= !pairs.insert((name, span));
            }
        }
    }
    if pairs.is_empty() {
        return None;
    }
    let holds = |pose: Transform, plane: &PlaneSurface| {
        let edges = section
            .iter()
            .map(|(name, curve)| Some((*name, moved(pose, *curve)?)))
            .collect::<Option<Vec<_>>>();
        let normal = pose.apply_vector(section_normal);
        edges.zip(normal).is_some_and(|(edges, normal)| {
            is_parallel(*plane.frame().axis().as_raw(), normal.get())
                && section_on_plane(&edges, plane)
        })
    };
    let at_start = |plane: &PlaneSurface| holds(Transform::identity(), plane);
    let at_end = |plane: &PlaneSurface| holds(end, plane);
    if !caps
        .iter()
        .all(|(_, plane)| at_start(plane) || at_end(plane))
    {
        return None;
    }
    if new_body
        && (repeated
            || caps.len() != 2
            || pairs.len() != names * spans
            || !(at_start(caps[0].1) && at_end(caps[1].1)
                || at_end(caps[0].1) && at_start(caps[1].1)))
    {
        return None;
    }
    Some(())
}

fn distance_to_line(point: Point3, origin: Point3, direction: Vector3) -> f64 {
    point.vector_from(origin).cross(direction).norm() / direction.norm()
}

fn is_parallel(left: Vector3, right: Vector3) -> bool {
    left.cross(right).norm() <= EPS_SWEEP_AXIS * left.norm() * right.norm()
}

fn is_perpendicular(left: Vector3, right: Vector3) -> bool {
    left.dot(right).abs() <= EPS_SWEEP_AXIS * left.norm() * right.norm()
}

fn on_plane(plane: &PlaneSurface, point: Point3) -> bool {
    let normal = *plane.frame().axis().as_raw();
    point.vector_from(plane.origin().get()).dot(normal).abs() <= EPS_SWEEP_PATH_MM
}

fn section_on_plane(section: &[(i64, SweepCurve)], plane: &PlaneSurface) -> bool {
    section.iter().all(|(_, curve)| match *curve {
        SweepCurve::Line { start, end } => on_plane(plane, start) && on_plane(plane, end),
        SweepCurve::Arc { center, normal, .. } => {
            on_plane(plane, center) && is_parallel(*plane.frame().axis().as_raw(), normal)
        }
    })
}

fn surface_of_pair(section: SweepCurve, path: SweepCurve, surface: &SolvedSurfaceGeometry) -> bool {
    match (section, path, surface) {
        (
            SweepCurve::Line { start, end },
            SweepCurve::Line {
                start: from,
                end: to,
            },
            SolvedSurfaceGeometry::Plane(plane),
        ) => {
            let along = end.vector_from(start);
            let onward = to.vector_from(from);
            let normal = *plane.frame().axis().as_raw();
            !is_parallel(along, onward)
                && is_perpendicular(normal, along)
                && is_perpendicular(normal, onward)
                && on_plane(plane, start)
                && on_plane(plane, end)
        }
        (SweepCurve::Line { start, end }, SweepCurve::Arc { center, normal, .. }, surface) => {
            let along = end.vector_from(start);
            match surface {
                SolvedSurfaceGeometry::Plane(plane) => {
                    is_parallel(*plane.frame().axis().as_raw(), normal)
                        && is_perpendicular(normal, along)
                        && on_plane(plane, start)
                        && on_plane(plane, end)
                }
                SolvedSurfaceGeometry::Cylinder(cylinder) => {
                    let radius = distance_to_line(start, center, normal);
                    is_parallel(*cylinder.frame().axis().as_raw(), normal)
                        && is_parallel(along, normal)
                        && distance_to_line(cylinder.origin().get(), center, normal)
                            <= EPS_SWEEP_PATH_MM
                        && (cylinder.radius().get() - radius).abs() <= EPS_SWEEP_RADIUS_MM
                }
                SolvedSurfaceGeometry::Cone(cone) => {
                    // A line that skews the axis turns into a hyperboloid.
                    coplanar_with_axis(start, end, center, normal)
                        && on_cone_about(cone, center, normal, [start, end])
                }
                _ => false,
            }
        }
        (
            SweepCurve::Arc {
                center,
                radius,
                normal: plane_normal,
            },
            SweepCurve::Line { start, end },
            SolvedSurfaceGeometry::Cylinder(cylinder),
        ) => {
            let onward = end.vector_from(start);
            is_parallel(*cylinder.frame().axis().as_raw(), onward)
                && is_parallel(plane_normal, onward)
                && distance_to_line(center, cylinder.origin().get(), onward) <= EPS_SWEEP_PATH_MM
                && (cylinder.radius().get() - radius).abs() <= EPS_SWEEP_RADIUS_MM
        }
        (
            SweepCurve::Arc {
                center,
                radius,
                normal: plane_normal,
            },
            SweepCurve::Arc {
                center: pivot,
                normal: axis,
                ..
            },
            SolvedSurfaceGeometry::Torus(torus),
        ) => torus_about(torus, center, radius, plane_normal, pivot, axis),
        _ => false,
    }
}

fn coplanar_with_axis(start: Point3, end: Point3, pivot: Point3, axis: Vector3) -> bool {
    let along = end.vector_from(start);
    axis.dot(start.vector_from(pivot).cross(along)).abs()
        <= EPS_SWEEP_PATH_MM * axis.norm() * along.norm()
}

pub(in crate::feature::loft_sweep) fn prove_sweep_with_fallback(
    ctx: &DecodeContext<'_>,
    final_model: Option<&CadIr>,
    states: Option<&dyn ResultStates>,
    generator: u32,
    check: impl Fn(ResultGeometry<'_>) -> bool,
) -> Result<bool, CodecError> {
    if final_model.is_some_and(|model| check(model.into())) {
        return Ok(true);
    }
    let Some(states) = states else {
        return Ok(false);
    };
    match &*states.after(ctx, generator)? {
        StateModel::Model(model) => Ok(check(model.as_ref().into())),
        StateModel::Unavailable | StateModel::Failed | StateModel::Bounded(_) => Ok(false),
    }
}

fn circular_cone_slope(cone: &ConeSurface) -> Option<(Vector3, f64)> {
    let axis = *cone.frame().axis().as_raw();
    let norm = axis.norm();
    let slope = cone.half_angle().get().tan();
    if norm <= EPS_SWEEP_RATIO
        || (cone.ratio().get() - 1.0).abs() > EPS_SWEEP_RATIO
        || !slope.is_finite()
        || slope.abs() < EPS_SWEEP_RATIO
    {
        return None;
    }
    Some((axis.scale(1.0 / norm), slope))
}

fn point_on_cone(
    cone: &ConeSurface,
    origin: Point3,
    unit_axis: Vector3,
    slope: f64,
    point: Point3,
) -> Option<f64> {
    let height = point.vector_from(origin).dot(unit_axis);
    let radial = distance_to_line(point, origin, unit_axis);
    ((radial - (cone.radius().get() + height * slope)).abs() <= EPS_SWEEP_PATH_MM).then_some(height)
}

fn on_cone_about(cone: &ConeSurface, pivot: Point3, axis: Vector3, ends: [Point3; 2]) -> bool {
    let origin = cone.origin().get();
    if !is_parallel(*cone.frame().axis().as_raw(), axis)
        || distance_to_line(origin, pivot, axis) > EPS_SWEEP_PATH_MM
    {
        return false;
    }
    let Some((unit_axis, slope)) = circular_cone_slope(cone) else {
        return false;
    };
    let on_cone = ends
        .iter()
        .all(|end| point_on_cone(cone, origin, unit_axis, slope, *end).is_some());
    let apex = origin.translated(unit_axis, -cone.radius().get() / slope);
    let along = ends[1].vector_from(ends[0]);
    on_cone && along.norm() > 0.0 && distance_to_line(apex, ends[0], along) <= EPS_SWEEP_APEX_MM
}

fn torus_about(
    torus: &TorusSurface,
    center: Point3,
    radius: f64,
    plane_normal: Vector3,
    pivot: Point3,
    axis: Vector3,
) -> bool {
    let unit = axis.scale(1.0 / axis.norm());
    let height = center.vector_from(pivot).dot(unit);
    let foot = pivot.translated(unit, height);
    is_parallel(*torus.frame().axis().as_raw(), axis)
        && is_perpendicular(plane_normal, axis)
        && same_point_within(torus.center().get(), foot, EPS_SWEEP_PATH_MM)
        && (torus.minor_radius().get().abs() - radius).abs() <= EPS_SWEEP_RADIUS_MM
        && (torus.major_radius().get() - distance_to_line(center, pivot, axis)).abs()
            <= EPS_SWEEP_RADIUS_MM
}

fn along_line(
    cylinder: &cadmpeg_ir::geometry::analytic::CylinderSurface,
    curve: SweepCurve,
) -> bool {
    let SweepCurve::Line { start, end } = curve else {
        return false;
    };
    let axis = *cylinder.frame().axis().as_raw();
    let line = end.vector_from(start);
    let length = line.norm();
    let off_axis = |point: Point3| {
        let offset = point.vector_from(cylinder.origin().get());
        offset.cross(axis).norm()
    };
    length > 0.0
        && line.cross(axis).norm() <= EPS_SWEEP_AXIS * length
        && off_axis(start) <= EPS_SWEEP_PATH_MM
        && off_axis(end) <= EPS_SWEEP_PATH_MM
}

fn about_arc(torus: &cadmpeg_ir::geometry::analytic::TorusSurface, curve: SweepCurve) -> bool {
    let SweepCurve::Arc {
        center,
        radius,
        normal,
    } = curve
    else {
        return false;
    };
    is_parallel(*torus.frame().axis().as_raw(), normal)
        && same_point_within(torus.center().get(), center, EPS_SWEEP_PATH_MM)
        && (torus.major_radius().get() - radius).abs() <= EPS_SWEEP_RADIUS_MM
}

fn same_point(left: Point3, right: Point3) -> bool {
    same_point_within(left, right, EPS_RESULT_POINT_MM)
}

fn same_point_within(left: Point3, right: Point3, tolerance: f64) -> bool {
    (left.x - right.x)
        .hypot(left.y - right.y)
        .hypot(left.z - right.z)
        <= tolerance
}

fn cap_center(geometry: &Topology, face: &Face, radius: f64) -> Option<Point3> {
    let face_loops = face.loops.boundary()?;
    if face_loops.len() != 1 {
        return None;
    }
    let id = face_loops.iter().next()?;
    let ring = geometry
        .loops
        .iter()
        .find(|ring| &ring.id == id && ring.face == face.id)?;
    if ring.coedges().is_empty() {
        return None;
    }
    let mut center = None;
    for id in ring.coedges() {
        let coedge = geometry
            .coedges
            .iter()
            .find(|coedge| &coedge.id == id && coedge.owner_loop == ring.id)?;
        if coedge.use_curve.is_some() {
            return None;
        }
        let edge = geometry.edges.iter().find(|edge| edge.id == coedge.edge)?;
        let curve = geometry
            .curves
            .iter()
            .find(|curve| Some(&curve.id) == edge.carrier.curve())?;
        let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = &curve.geometry else {
            return None;
        };
        if (circle.radius().get() - radius).abs() > EPS_SWEEP_RADIUS_MM {
            return None;
        }
        let point = circle.center().get();
        if center.is_some_and(|center| !same_point(center, point)) {
            return None;
        }
        center = Some(point);
    }
    center
}

#[cfg(test)]
fn loft(
    ir: &CadIr,
    generator: u32,
    sections: [u32; 2],
    curve_member: impl Fn(usize, i64) -> bool,
) -> Option<()> {
    loft_in(
        ir.into(),
        generator,
        sections,
        curve_member,
        |_, _| Vec::new(),
        |_, _| false,
        false,
    )
}

enum LoftFace<'a> {
    Cap {
        face: &'a Face,
        section: i64,
    },
    LoftSide {
        face: &'a Face,
        member: usize,
        first_curve: i64,
        last_curve: i64,
    },
    AnalyticSide {
        face: &'a Face,
        first_curves: Vec<i64>,
        last_curves: Vec<i64>,
    },
}

struct LoftProof<'a> {
    faces: Vec<LoftFace<'a>>,
    body: &'a BodyId,
    sections: [u32; 2],
    joined: bool,
    require_full_solid: bool,
    allow_plane_sides: bool,
    max_unnamed_non_cone: usize,
}

fn prove_loft(
    ir: ResultGeometry<'_>,
    proof: LoftProof<'_>,
    curve_member: impl Fn(usize, i64) -> bool,
    curve_points: impl Fn(usize, i64) -> Vec<Point3>,
    analytic_complete: impl Fn(&HashSet<i64>, &HashSet<i64>, usize) -> bool,
) -> Option<usize> {
    let LoftProof {
        faces,
        body,
        sections,
        joined,
        require_full_solid,
        allow_plane_sides,
        max_unnamed_non_cone,
    } = proof;
    if sections[0] == sections[1] {
        return None;
    }
    let geometry = ir.geometry;
    if require_full_solid
        && !joined
        && geometry.faces_of_bodies(|id| id == body).count() != faces.len()
    {
        return None;
    }
    let owned = faces.len();
    let mut caps = HashSet::new();
    let mut sides = HashSet::new();
    let mut analytic_first = HashSet::new();
    let mut analytic_last = HashSet::new();
    let mut analytic_kind = None;
    for entry in faces {
        let face = match &entry {
            LoftFace::Cap { face, .. }
            | LoftFace::LoftSide { face, .. }
            | LoftFace::AnalyticSide { face, .. } => *face,
        };
        let surface = geometry
            .surfaces
            .iter()
            .find(|surface| surface.id == face.surface)?;
        match entry {
            LoftFace::Cap { section, .. } => {
                if !matches!(
                    &surface.geometry,
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
                ) || !sections.iter().any(|source| i64::from(*source) == section)
                    || (!caps.insert(section) && !joined)
                {
                    return None;
                }
            }
            LoftFace::LoftSide {
                member,
                first_curve,
                last_curve,
                ..
            } => {
                if analytic_kind.is_some()
                    || !curve_member(0, first_curve)
                    || !curve_member(1, last_curve)
                {
                    return None;
                }
                side_surface_is_loft(geometry, &surface.geometry)?;
                if !sides.insert(member) {
                    return None;
                }
            }
            LoftFace::AnalyticSide {
                first_curves,
                last_curves,
                ..
            } => {
                if !sides.is_empty()
                    || first_curves.iter().any(|curve| !curve_member(0, *curve))
                    || last_curves.iter().any(|curve| !curve_member(1, *curve))
                {
                    return None;
                }
                let is_plane = matches!(
                    &surface.geometry,
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
                );
                let kind = if allow_plane_sides && is_plane {
                    LegacySideSurface::Plane
                } else {
                    let ([first_curve], [last_curve]) =
                        (first_curves.as_slice(), last_curves.as_slice())
                    else {
                        return None;
                    };
                    side_surface_is_cone(
                        &surface.geometry,
                        &curve_points(0, *first_curve),
                        &curve_points(1, *last_curve),
                    )?;
                    LegacySideSurface::Cone
                };
                if analytic_kind.is_some_and(|existing| existing != kind) {
                    return None;
                }
                analytic_kind = Some(kind);
                if !first_curves
                    .into_iter()
                    .all(|curve| analytic_first.insert(curve))
                    || !last_curves
                        .into_iter()
                        .all(|curve| analytic_last.insert(curve))
                {
                    return None;
                }
            }
        }
    }
    let caps_named = if joined {
        !caps.is_empty()
    } else {
        caps.len() == 2
    };
    let sides_ok = if sides.is_empty() {
        let max_unnamed = match analytic_kind {
            Some(LegacySideSurface::Cone) => 0,
            _ if joined => max_unnamed_non_cone,
            _ => 0,
        };
        analytic_complete(&analytic_first, &analytic_last, max_unnamed)
    } else {
        (1..=sides.len()).all(|member| sides.contains(&member))
    };
    (caps_named && sides_ok).then_some(owned)
}

fn loft_in(
    ir: ResultGeometry<'_>,
    generator: u32,
    sections: [u32; 2],
    curve_member: impl Fn(usize, i64) -> bool,
    curve_points: impl Fn(usize, i64) -> Vec<Point3>,
    analytic_complete: impl Fn(&HashSet<i64>, &HashSet<i64>) -> bool,
    joined: bool,
) -> Option<()> {
    let (selected, body) = owned_faces_with_body(ir, generator, joined)?;
    let faces = selected
        .into_iter()
        .map(|named| match (named.family, named.values.as_slice()) {
            ("INV_NMX_GEN_TAG", [0, section, 260]) => Some(LoftFace::Cap {
                face: named.face,
                section: *section,
            }),
            ("INV_NMX_ORDERED_GEN_TAG", values) => {
                let tag = side_tag(values)?;
                if tag.first_section != i64::from(sections[0])
                    || tag.last_section != i64::from(sections[1])
                {
                    return None;
                }
                match tag.member {
                    Some(member) => Some(LoftFace::LoftSide {
                        face: named.face,
                        member: usize::try_from(member).ok()?,
                        first_curve: tag.first_curve,
                        last_curve: tag.last_curve,
                    }),
                    None => Some(LoftFace::AnalyticSide {
                        face: named.face,
                        first_curves: vec![tag.first_curve],
                        last_curves: vec![tag.last_curve],
                    }),
                }
            }
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    prove_loft(
        ir,
        LoftProof {
            faces,
            body,
            sections,
            joined,
            require_full_solid: true,
            allow_plane_sides: false,
            max_unnamed_non_cone: 0,
        },
        curve_member,
        curve_points,
        |first, last, _| analytic_complete(first, last),
    )
    .map(|_| ())
}

fn side_surface_is_cone(
    surface: &SurfaceGeometry,
    first_points: &[Point3],
    last_points: &[Point3],
) -> Option<()> {
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) = surface else {
        return None;
    };
    if first_points.is_empty() || last_points.is_empty() {
        return None;
    }
    let (unit_axis, slope) = circular_cone_slope(cone)?;
    let origin = cone.origin().get();
    let section_height = |points: &[Point3]| -> Option<f64> {
        let mut first_height = None;
        for point in points {
            let height = point_on_cone(cone, origin, unit_axis, slope, *point)?;
            match first_height {
                None => first_height = Some(height),
                Some(h) if (height - h).abs() > EPS_SWEEP_PATH_MM => return None,
                Some(_) => {}
            }
        }
        first_height
    };
    let h0 = section_height(first_points)?;
    let h1 = section_height(last_points)?;
    ((h0 - h1).abs() > EPS_SWEEP_PATH_MM).then_some(())
}

fn side_surface_is_loft(geometry: &Topology, surface: &SurfaceGeometry) -> Option<()> {
    let construction = surface.procedural_construction()?;
    let procedural = geometry
        .procedural_surfaces
        .iter()
        .find(|procedural| &procedural.id == construction)?;
    let ProceduralSurfaceDefinition::Loft(payload) = procedural.definition() else {
        return None;
    };
    (matches!(surface.solved()?, SolvedSurfaceGeometry::Nurbs(_)) && unconstrained_loft(payload))
        .then_some(())
}

pub(in crate::feature::loft_sweep) fn final_model_loss(
    ir: &CadIr,
    loft: &str,
    generator: u32,
    sections: [u32; 2],
    section_curves: impl Fn(usize) -> Vec<i64>,
    curve_points: impl Fn(usize, i64) -> Vec<Point3>,
) -> Option<LossNote> {
    let contradicted = loft_result(ir, generator, sections, &section_curves, &curve_points)
        .is_none()
        && !loft_owned_consistent(ir, generator, sections, &section_curves);
    contradicted.then(|| {
        InventorLossCode::FeatureLoftFinalModelContradicts.note(format!(
            "Loft {loft} reads the history state that proves it; the final model names a face of the loft that its sections and curves do not give."
        ))
    })
}

fn loft_owned_consistent(
    ir: &CadIr,
    generator: u32,
    sections: [u32; 2],
    section_curves: impl Fn(usize) -> Vec<i64>,
) -> bool {
    if sections[0] == sections[1] {
        return false;
    }
    let first_curves = section_curves(0);
    let last_curves = section_curves(1);
    let uses = |section: i64| sections.iter().any(|source| i64::from(*source) == section);
    let faces = ir
        .geometry
        .faces
        .iter()
        .map(|face| face.id.as_str())
        .collect::<HashSet<_>>();
    for attribute in &ir.model.attributes {
        let AttributeTarget::Face(id) = &attribute.target.entity else {
            continue;
        };
        let name = attribute.name.as_str();
        let consistent = if name == "ATTRIB_CUSTOM-attrib" {
            let Some((naming, source)) = current_naming(attribute) else {
                continue;
            };
            if source != i64::from(generator) {
                continue;
            }
            if !faces.contains(id.as_str()) {
                return false;
            }
            match (naming.family, naming.tail()) {
                ("INV_NMX_GEN_TAG", Some(values)) => {
                    matches!(values[..], [0, section, 260] if uses(section))
                }
                ("INV_NMX_ORDERED_GEN_TAG", Some(values)) => side_tag(&values).is_some_and(|tag| {
                    tag.first_section == i64::from(sections[0])
                        && tag.last_section == i64::from(sections[1])
                        && first_curves.contains(&tag.first_curve)
                        && last_curves.contains(&tag.last_curve)
                        && tag.member.is_none_or(|member| member >= 1)
                }),
                _ => false,
            }
        } else if name == LEGACY_CAP_CLASS || name == LEGACY_SIDE_CLASS {
            if matches!(
                source_summary(&attribute.values),
                Some((1, first)) if first != i64::from(generator)
            ) {
                continue;
            }
            let Some(record) = LegacyRecord::read(attribute) else {
                return false;
            };
            let [(source, -1)] = record.names[..] else {
                continue;
            };
            if source != i64::from(generator) {
                continue;
            }
            if !faces.contains(id.as_str()) {
                return false;
            }
            if name == LEGACY_CAP_CLASS {
                matches!(record.tail[..], [0, section, 260] if uses(section))
            } else {
                legacy_side_groups(&record.tail, sections).is_some_and(|(first, last)| {
                    first.iter().all(|curve| first_curves.contains(curve))
                        && last.iter().all(|curve| last_curves.contains(curve))
                })
            }
        } else {
            continue;
        };
        if !consistent {
            return false;
        }
    }
    true
}

fn loft_result(
    ir: &CadIr,
    generator: u32,
    sections: [u32; 2],
    section_curves: impl Fn(usize) -> Vec<i64>,
    curve_points: impl Fn(usize, i64) -> Vec<Point3>,
) -> Option<()> {
    loft_result_in(ir.into(), generator, sections, section_curves, curve_points)
}

fn loft_result_in(
    ir: ResultGeometry<'_>,
    generator: u32,
    sections: [u32; 2],
    section_curves: impl Fn(usize) -> Vec<i64>,
    curve_points: impl Fn(usize, i64) -> Vec<Point3>,
) -> Option<()> {
    loft_in(
        ir,
        generator,
        sections,
        |section, name| section_curves(section).contains(&name),
        &curve_points,
        |first, last| {
            curves_complete(first, &section_curves(0), 0)
                && curves_complete(last, &section_curves(1), 0)
        },
        false,
    )
    .or_else(|| {
        legacy_loft_in(
            ir,
            generator,
            sections,
            &section_curves,
            &curve_points,
            false,
        )
    })
}

#[derive(Debug)]
pub(in crate::feature::loft_sweep) enum Unproved {
    Result,
    StateFailed,
    Bounded(StateLimit),
    NotJoined,
    Codec(CodecError),
}

pub(in crate::feature::loft_sweep) fn loft_proof(
    ctx: &DecodeContext<'_>,
    final_model: Option<&CadIr>,
    states: Option<&dyn ResultStates>,
    generator: u32,
    sections: [u32; 2],
    section_curves: impl Fn(usize) -> Vec<i64>,
    curve_points: impl Fn(usize, i64) -> Vec<Point3>,
) -> Result<(), Unproved> {
    if final_model.is_some_and(|model| {
        loft_result(model, generator, sections, &section_curves, &curve_points).is_some()
    }) {
        return Ok(());
    }
    let Some(states) = states else {
        return Err(Unproved::Result);
    };
    match &*states.after(ctx, generator).map_err(Unproved::Codec)? {
        StateModel::Model(model) => {
            let ir = model.as_ref().into();
            loft_result_in(ir, generator, sections, &section_curves, &curve_points)
                .and_then(|()| foreign_faces(ir, generator))
                .filter(|foreign| *foreign == 0)
                .map(|_| ())
                .ok_or(Unproved::Result)
        }
        StateModel::Unavailable => Err(Unproved::Result),
        StateModel::Failed => Err(Unproved::StateFailed),
        StateModel::Bounded(limit) => Err(Unproved::Bounded(*limit)),
    }
}

const LEGACY_SWEEP_CLASS: &str =
    "NMx_Sweep_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag-NamingMatching-attrib";

pub(in crate::feature::loft_sweep) fn loft_join_proof(
    ctx: &DecodeContext<'_>,
    states: Option<&dyn ResultStates>,
    generator: u32,
    sections: [u32; 2],
    section_curves: impl Fn(usize) -> Vec<i64>,
    curve_points: impl Fn(usize, i64) -> Vec<Point3>,
) -> Result<(), Unproved> {
    let states = states.ok_or(Unproved::Result)?;
    let after = states.after(ctx, generator).map_err(Unproved::Codec)?;
    let foreign = match &*after {
        StateModel::Model(model) => joined_result(
            model.as_ref().into(),
            generator,
            sections,
            &section_curves,
            &curve_points,
        )
        .ok_or(Unproved::Result)?,
        StateModel::Unavailable => return Err(Unproved::Result),
        StateModel::Failed => return Err(Unproved::StateFailed),
        StateModel::Bounded(limit) => return Err(Unproved::Bounded(*limit)),
    };
    if foreign == 0 {
        return Err(Unproved::NotJoined);
    }
    let before = states.before(ctx, generator).map_err(Unproved::Codec)?;
    match &*before {
        StateModel::Model(model) if largest_solid_faces(&model.geometry) >= foreign => Ok(()),
        StateModel::Model(_) | StateModel::Unavailable => Err(Unproved::NotJoined),
        StateModel::Failed => Err(Unproved::StateFailed),
        StateModel::Bounded(limit) => Err(Unproved::Bounded(*limit)),
    }
}

fn largest_solid_faces(geometry: &Topology) -> usize {
    let owners = geometry.body_owners();
    let solids = geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Solid)
        .map(|body| &body.id)
        .collect::<HashSet<_>>();
    let mut per_body: HashMap<&BodyId, usize> = HashMap::new();
    for body in geometry
        .faces
        .iter()
        .filter_map(|face| owners.of_face(face))
    {
        if solids.contains(body) {
            *per_body.entry(body).or_default() += 1;
        }
    }
    per_body.into_values().max().unwrap_or(0)
}

fn joined_result(
    ir: ResultGeometry<'_>,
    generator: u32,
    sections: [u32; 2],
    section_curves: &impl Fn(usize) -> Vec<i64>,
    curve_points: &impl Fn(usize, i64) -> Vec<Point3>,
) -> Option<usize> {
    loft_in(
        ir,
        generator,
        sections,
        |section, name| section_curves(section).contains(&name),
        curve_points,
        |first, last| {
            curves_complete(first, &section_curves(0), 0)
                && curves_complete(last, &section_curves(1), 0)
        },
        true,
    )
    .or_else(|| legacy_loft_in(ir, generator, sections, section_curves, curve_points, true))?;
    foreign_faces(ir, generator)
}

/// The faces of the loft's body that the loft does not own.
fn foreign_faces(ir: ResultGeometry<'_>, generator: u32) -> Option<usize> {
    let owned = owned_faces_in(ir, generator, true)
        .map(|faces| {
            faces
                .into_iter()
                .map(|named| named.face)
                .collect::<Vec<_>>()
        })
        .or_else(|| {
            Some(
                legacy_owned_faces_with_body(ir, generator)?
                    .0
                    .into_iter()
                    .map(|named| named.face)
                    .collect(),
            )
        })?;
    let owners = ir.geometry.body_owners();
    let body = owners.of_face(owned.first()?)?;
    let in_body = (ir.geometry.faces.iter())
        .filter(|face| owners.of_face(face) == Some(body))
        .count();
    in_body.checked_sub(owned.len())
}

enum LegacyOwner {
    Generator(Vec<i64>),
    Other,
    Refused,
}

fn source_summary(values: &[Option<AttributeValue>]) -> Option<(i64, i64)> {
    match values.get(5..8)? {
        [Some(AttributeValue::Integer(_)), Some(AttributeValue::Integer(count @ 1..)), Some(AttributeValue::Integer(first))] => {
            Some((*count, *first))
        }
        _ => None,
    }
}

struct LegacyRecord {
    names: Vec<(i64, i64)>,
    tail: Vec<i64>,
}

impl LegacyRecord {
    fn read(attribute: &SourceAttribute) -> Option<Self> {
        let naming = NamingAttribute::of_attribute(attribute)?;
        Some(Self {
            names: naming.pairs()?,
            tail: naming.tail()?,
        })
    }

    fn names_source(&self, generator: u32) -> bool {
        self.names
            .iter()
            .any(|(source, _)| *source == i64::from(generator))
    }
}

fn legacy_name_tail(attribute: &SourceAttribute, generator: u32) -> LegacyOwner {
    if !matches!(
        source_summary(&attribute.values),
        Some((_, first)) if first == i64::from(generator)
    ) {
        return LegacyOwner::Other;
    }
    let owned = || {
        let LegacyRecord { names, tail } = LegacyRecord::read(attribute)?;
        (names[0].1 == -1 && tail.len() == LEGACY_SWEEP_TAIL && tail[3..] == [0; 7]).then_some(tail)
    };
    owned().map_or(LegacyOwner::Refused, LegacyOwner::Generator)
}

const LEGACY_SWEEP_TAIL: usize = 10;

struct LegacyFace<'a> {
    face: &'a Face,
    cap: bool,
    tail: Vec<i64>,
}

fn legacy_owned_faces_with_body(
    ir: ResultGeometry<'_>,
    generator: u32,
) -> Option<(Vec<LegacyFace<'_>>, &BodyId)> {
    let mut names = HashMap::new();
    for attribute in ir.attributes {
        let AttributeTarget::Face(face) = &attribute.target.entity else {
            continue;
        };
        let cap = match attribute.name.as_str() {
            LEGACY_CAP_CLASS => true,
            LEGACY_SIDE_CLASS => false,
            _ => continue,
        };
        if matches!(
            source_summary(&attribute.values),
            Some((1, first)) if first != i64::from(generator)
        ) {
            continue;
        }
        let record = LegacyRecord::read(attribute)?;
        if !record.names_source(generator) {
            continue;
        }
        if !matches!(record.names[..], [(_, -1)]) {
            return None;
        }
        if names.insert(face.as_str(), (cap, record.tail)).is_some() {
            return None;
        }
    }
    let (faces, body) = faces_of_one_solid(ir.geometry, names)?;
    Some((
        faces
            .into_iter()
            .map(|(face, (cap, tail))| LegacyFace { face, cap, tail })
            .collect(),
        body,
    ))
}

#[cfg(test)]
fn legacy_loft(
    ir: &CadIr,
    generator: u32,
    sections: [u32; 2],
    section_curves: impl Fn(usize) -> Vec<i64>,
) -> Option<()> {
    legacy_loft_in(
        ir.into(),
        generator,
        sections,
        section_curves,
        |_, _| Vec::new(),
        false,
    )
}

const JOINED_UNNAMED_CURVES_PER_SECTION: usize = 1;

fn curves_complete(found: &HashSet<i64>, expected: &[i64], max_unnamed: usize) -> bool {
    let unnamed = expected.iter().filter(|name| !found.contains(name)).count();
    !expected.is_empty()
        && found.iter().all(|name| expected.contains(name))
        && unnamed <= max_unnamed
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LegacySideSurface {
    Plane,
    Cone,
}

fn legacy_loft_in(
    ir: ResultGeometry<'_>,
    generator: u32,
    sections: [u32; 2],
    section_curves: impl Fn(usize) -> Vec<i64>,
    curve_points: impl Fn(usize, i64) -> Vec<Point3>,
    joined: bool,
) -> Option<()> {
    let (owned, body) = legacy_owned_faces_with_body(ir, generator)?;
    let faces = owned
        .into_iter()
        .map(|named| {
            if named.cap {
                let [0, section, 260] = named.tail[..] else {
                    return None;
                };
                Some(LoftFace::Cap {
                    face: named.face,
                    section,
                })
            } else {
                let (first_curves, last_curves) = legacy_side_groups(&named.tail, sections)?;
                Some(LoftFace::AnalyticSide {
                    face: named.face,
                    first_curves,
                    last_curves,
                })
            }
        })
        .collect::<Option<Vec<_>>>()?;
    prove_loft(
        ir,
        LoftProof {
            faces,
            body,
            sections,
            joined,
            require_full_solid: false,
            allow_plane_sides: true,
            max_unnamed_non_cone: JOINED_UNNAMED_CURVES_PER_SECTION,
        },
        |section, name| section_curves(section).contains(&name),
        curve_points,
        |first, last, max_unnamed| {
            curves_complete(first, &section_curves(0), max_unnamed)
                && curves_complete(last, &section_curves(1), max_unnamed)
        },
    )
    .map(|_| ())
}

const LEGACY_GROUP_LEN: usize = 5;

fn legacy_side_groups(tail: &[i64], sections: [u32; 2]) -> Option<(Vec<i64>, Vec<i64>)> {
    let (&count, groups) = tail.split_first()?;
    let count = usize::try_from(count)
        .ok()
        .filter(|count| (2..=3).contains(count))?;
    if groups.len() != count.checked_mul(LEGACY_GROUP_LEN)? {
        return None;
    }
    let (first_section, last_section) = (i64::from(sections[0]), i64::from(sections[1]));
    let mut curves = Vec::new();
    let mut section_of = Vec::new();
    for group in groups.chunks_exact(LEGACY_GROUP_LEN) {
        let [curve, section, 258, 0, 0] = *group else {
            return None;
        };
        curves.push(curve);
        section_of.push(section);
    }
    let (last, first) = (curves.pop()?, curves);
    let first_ok = section_of[..count - 1].iter().all(|s| *s == first_section);
    (first_ok && section_of[count - 1] == last_section).then_some((first, vec![last]))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SideTag {
    first_curve: i64,
    first_section: i64,
    last_curve: i64,
    last_section: i64,
    member: Option<i64>,
}

fn side_tag(values: &[i64]) -> Option<SideTag> {
    let [2, first_curve, first_section, 258, a_0, a_1, last_curve, last_section, 258, b_0, b_1] =
        *values
    else {
        return None;
    };
    let member = match ([a_0, a_1], [b_0, b_1]) {
        ([0, 0], [4, member]) | ([4, member], [0, 0]) => Some(member),
        ([0, 0], [0, 0]) => None,
        _ => return None,
    };
    Some(SideTag {
        first_curve,
        first_section,
        last_curve,
        last_section,
        member,
    })
}

fn unconstrained_loft(
    payload: &cadmpeg_ir::geometry::surface_payloads::LoftSurfacePayload,
) -> bool {
    use cadmpeg_ir::geometry::surface_payloads::{LoftClosure, LoftLayout};

    if let LoftLayout::Legacy {
        closures,
        mode,
        bridge,
        ..
    } = payload.layout()
    {
        if closures != &[LoftClosure::Open {}; 2] || *mode != 0 || !bridge.is_empty() {
            return false;
        }
    }
    let [primary, secondary] = payload.sections();
    if primary.entries.len() != 2 || !secondary.entries.is_empty() {
        return false;
    }
    for entry in &primary.entries {
        if entry.path.path.is_some()
            || !entry.path.auxiliaries.is_empty()
            || entry.profile.len() != 1
        {
            return false;
        }
        if !matches!(
            &entry.profile[0].form,
            LoftMemberForm::Support {
                type_code: 1,
                surface: None,
                support_bounds: [None, None, None, None],
                pcurve: None,
                first_flag: false,
                direction: None,
                ..
            }
        ) {
            return false;
        }
    }
    true
}

#[cfg(test)]
pub(in crate::feature::loft_sweep) mod tests;

#[cfg(test)]
mod cone_tests;

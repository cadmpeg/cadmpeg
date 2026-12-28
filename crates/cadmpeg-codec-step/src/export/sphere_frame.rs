// SPDX-License-Identifier: Apache-2.0
//! The placement of a sphere record whose face is bounded by circles.
//!
//! A sphere's frame states its parameters, not its points. A loop on a circle
//! closes in parameter space without going round the sphere when the frame's
//! axis passes outside the circle's cap, and a consumer that takes such a loop
//! as the rim of the face's domain can read the cap where the face is the rest
//! of the sphere. A frame on a circle's axis puts that loop round the sphere,
//! where its direction states the side. One such loop is enough.
//!
//! A stored sphere under a loop that is not one circle keeps its frame, as does
//! a torus. A circle revolved about its diameter has no sphere frame to keep:
//! where no circle supplies the axis, it passes through an opening of the face.

use cadmpeg_core::decode::{extend_unique, ResourceLimit};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::curve_point_solved;
use cadmpeg_ir::eval::edge_sample::edge_interval;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
use cadmpeg_ir::geometry::pcurve::image::meridian_poles;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{LoopId, SurfaceId};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::parallel;
use cadmpeg_ir::topology::{Face, Loop, LoopBoundary, Sense};
use cadmpeg_ir::units::OrthonormalFrame3;

use super::face_emit::ModelTables;
use super::{FastMap, FastSet};

pub(super) fn turned_spheres<'a>(tables: &ModelTables<'a>) -> FastMap<&'a str, SphereSurface> {
    let mut faces: FastMap<&'a str, Option<&'a Face>> = FastMap::default();
    let stored = tables.ir.geometry.faces.iter();
    extend_unique(&mut faces, stored.map(|face| (face.surface.as_str(), face)));
    let supports: FastSet<&str> = tables
        .procedural_surfaces
        .values()
        .filter_map(|procedural| match procedural.definition() {
            ProceduralSurfaceDefinition::ParallelOffset(payload) => Some(payload.support()),
            ProceduralSurfaceDefinition::Offset(payload) => Some(payload.support()),
            ProceduralSurfaceDefinition::Subset(payload) => Some(payload.support()),
            ProceduralSurfaceDefinition::Replica { source, .. } => Some(source),
            ProceduralSurfaceDefinition::CurveBounded { support, .. } => Some(support),
            _ => None,
        })
        .map(SurfaceId::as_str)
        .collect();
    faces
        .into_iter()
        .filter_map(|(surface, face)| {
            if supports.contains(surface) || tables.procedural_surfaces.contains_key(surface) {
                return None;
            }
            Some((surface, turned(tables, face?)?))
        })
        .collect()
}

fn turned(tables: &ModelTables<'_>, face: &Face) -> Option<SphereSurface> {
    let SolvedSurfaceGeometry::Sphere(sphere) = tables
        .surfaces
        .get(face.surface.as_str())?
        .geometry
        .solved()?
    else {
        return None;
    };
    if sphere.radius().get() < 0.0 {
        return None;
    }
    let mut first: Option<&CircleCurve> = None;
    for bound in face.loops.boundary()?.iter() {
        if pcurve_count(tables, bound) > 0 {
            return None;
        }
        let rim = latitude_rim(tables, sphere.center().get(), bound)?;
        let axes = [*rim.frame().axis(), *sphere.frame().axis()];
        if parallel::directions(axes[0], axes[1], PARALLEL_SINE).is_some() {
            return None;
        }
        first.get_or_insert(rim);
    }
    Some(SphereSurface::new(
        sphere.center(),
        *first?.frame(),
        sphere.radius(),
    ))
}

/// The parameter-space curves that the uses of one loop state.
fn pcurve_count(tables: &ModelTables<'_>, bound: &LoopId) -> usize {
    let Some(lp) = tables.loops.get(bound.as_str()) else {
        return 0;
    };
    let at_vertex = match &lp.boundary {
        LoopBoundary::Vertex { pcurves, .. } => pcurves.len(),
        LoopBoundary::Ring(_) => 0,
    };
    lp.coedges()
        .iter()
        .filter_map(|id| tables.coedges.get(id.as_str()))
        .fold(at_vertex, |count, coedge| count + coedge.pcurves.len())
}

fn latitude_rim<'t>(
    tables: &'t ModelTables<'_>,
    center: Point3,
    bound: &LoopId,
) -> Option<&'t CircleCurve> {
    let linear = tables.ir.tolerances.linear.get();
    let mut rim: Option<&CircleCurve> = None;
    for coedge in tables.loops.get(bound.as_str())?.coedges() {
        let coedge = tables.coedges.get(coedge.as_str())?;
        let curve = tables.edges.get(coedge.edge.as_str())?.curve()?;
        let SolvedCurveGeometry::Circle(circle) =
            tables.curves.get(curve.as_str())?.geometry.solved()?
        else {
            return None;
        };
        let first = *rim.get_or_insert(circle);
        if first.center().get().distance(circle.center().get()) > linear
            || (first.radius().get() - circle.radius().get()).abs() > linear
            || parallel::directions(*first.frame().axis(), *circle.frame().axis(), PARALLEL_SINE)
                .is_none()
        {
            return None;
        }
    }
    let rim = rim?;
    let offset = rim.center().get().vector_from(center);
    (offset.cross(*rim.frame().axis().as_raw()).norm() <= linear).then_some(rim)
}

#[derive(Clone, Copy)]
pub(super) struct RevolvedSphere<'a> {
    pub(super) sphere: SphereSurface,
    pub(super) reversed: bool,
    pub(super) profile: &'a str,
    pub(super) construction: &'a str,
    /// The pcurves of the face, stated in the chart of the revolution.
    pub(super) pcurves: usize,
}

/// Why a revolved ball face has no sphere record.
enum Unsettled {
    /// The file does not settle the sphere.
    Reason(&'static str),
    /// The evaluation of a rim ran into a resource limit.
    Refused(ResourceLimit),
}

impl From<&'static str> for Unsettled {
    fn from(reason: &'static str) -> Self {
        Self::Reason(reason)
    }
}

impl From<ResourceLimit> for Unsettled {
    fn from(limit: ResourceLimit) -> Self {
        Self::Refused(limit)
    }
}

/// The spheres of the faces on a circle revolved about its diameter, by face.
pub(super) fn revolved_spheres<'a>(
    tables: &ModelTables<'a>,
    admission: EvaluationAdmission<'_, '_>,
) -> Result<FastMap<&'a str, Result<RevolvedSphere<'a>, &'static str>>, ResourceLimit> {
    let mut spheres = FastMap::default();
    for face in &tables.ir.geometry.faces {
        let settled = match revolved_sphere(tables, admission, face) {
            Some(Ok(sphere)) => Ok(sphere),
            Some(Err(Unsettled::Reason(reason))) => Err(reason),
            Some(Err(Unsettled::Refused(limit))) => return Err(limit),
            None => continue,
        };
        spheres.insert(face.id.as_str(), settled);
    }
    Ok(spheres)
}

fn revolved_sphere<'a>(
    tables: &ModelTables<'a>,
    admission: EvaluationAdmission<'_, '_>,
    face: &Face,
) -> Option<Result<RevolvedSphere<'a>, Unsettled>> {
    let source = tables
        .procedural_surfaces
        .get(face.surface.as_str())
        .copied()?;
    let ProceduralSurfaceDefinition::AxisRevolution(spin) = source.definition() else {
        return None;
    };
    let curve = tables.curves.get(spin.directrix().as_str()).copied()?;
    let SolvedCurveGeometry::Circle(profile) = curve.geometry.solved()? else {
        return None;
    };
    let axis = *spin.axis_direction().as_raw();
    let center = profile.center().get();
    let linear = tables.ir.tolerances.linear.get();
    if center
        .vector_from(spin.axis_origin().get())
        .cross(axis)
        .norm()
        > linear
        || profile.frame().axis().as_raw().dot(axis).abs() > PARALLEL_SINE
    {
        return None;
    }
    Some((|| {
        let range = curve
            .parameter_range
            .ok_or("the profile states no single normal branch")?
            .endpoints();
        let a = profile.frame().reference().as_raw().dot(axis);
        let b = profile
            .frame()
            .axis()
            .as_raw()
            .cross(*profile.frame().reference().as_raw())
            .dot(axis);
        let phase = b.portable_atan2(a);
        let latitude = std::f64::consts::FRAC_PI_2 - phase;
        if range[1] - range[0] > std::f64::consts::PI + PARAMETER_ROUNDING
            || meridian_poles(range, latitude, PARAMETER_ROUNDING)
                .next()
                .is_some()
        {
            return Err("the profile crosses a pole and states opposite normals".into());
        }
        let middle = range[0] + (range[1] - range[0]) * 0.5;
        // The neutral revolution uses angle then profile: (axis × radial) × tangent.
        let outward = -a * middle.portable_sin() + b * middle.portable_cos();
        if outward.abs() <= PARALLEL_SINE {
            return Err("the profile has no regular normal in its bounds".into());
        }
        let sphere = SphereSurface::try_new(
            center,
            *profile.frame().axis().as_raw(),
            *profile.frame().reference().as_raw(),
            profile.radius().get(),
        )
        .map_err(|_| "the sphere has no finite frame")?;
        let bounds = face
            .loops
            .boundary()
            .ok_or("the face boundary is incomplete")?;
        if bounds.is_empty()
            && (range[1] - range[0] - std::f64::consts::PI).abs() > PARAMETER_ROUNDING
        {
            return Err("the profile states only part of the whole sphere".into());
        }
        let mut rim = None;
        for bound in bounds.iter() {
            let Some(lp) = tables.loops.get(bound.as_str()) else {
                return Err("a face loop is absent".into());
            };
            if matches!(lp.boundary, LoopBoundary::Vertex { .. }) {
                continue;
            }
            if let Some(circle) = winding_rim(tables, &sphere, bound) {
                rim.get_or_insert(circle);
            }
        }
        let sphere = if let Some(rim) = rim {
            SphereSurface::new(sphere.center(), *rim.frame(), sphere.radius())
        } else if bounds.is_empty()
            || bounds.iter().all(|id| {
                tables
                    .loops
                    .get(id.as_str())
                    .is_some_and(|lp| matches!(lp.boundary, LoopBoundary::Vertex { .. }))
            })
        {
            SphereSurface::try_new(
                center,
                axis,
                *spin.axis_direction().derived_reference().as_raw(),
                sphere.radius().get(),
            )
            .map_err(|_| "the sphere has no finite frame")?
        } else {
            let frame = opening_frame(tables, admission, center, bounds.iter())?;
            SphereSurface::new(sphere.center(), frame, sphere.radius())
        };
        Ok(RevolvedSphere {
            sphere,
            reversed: outward < 0.0,
            profile: curve.id.as_str(),
            construction: source.id.as_str(),
            pcurves: bounds.iter().map(|id| pcurve_count(tables, id)).sum(),
        })
    })())
}

fn winding_rim<'t>(
    tables: &'t ModelTables<'_>,
    sphere: &SphereSurface,
    id: &LoopId,
) -> Option<&'t CircleCurve> {
    let rim = latitude_rim(tables, sphere.center().get(), id)?;
    let height = rim.center().get().distance(sphere.center().get());
    let radial = rim.radius().get();
    if (height.hypot(radial) - sphere.radius().get()).abs() > tables.ir.tolerances.linear.get() {
        return None;
    }
    let mut angle = 0.0;
    for id in tables.loops.get(id.as_str())?.coedges() {
        let coedge = tables.coedges.get(id.as_str())?;
        let edge = tables.edges.get(coedge.edge.as_str())?;
        let SolvedCurveGeometry::Circle(circle) = tables
            .curves
            .get(edge.curve()?.as_str())?
            .geometry
            .solved()?
        else {
            return None;
        };
        let [start, end] = edge.param_range()?.get();
        let aligned = circle
            .frame()
            .axis()
            .as_raw()
            .dot(*rim.frame().axis().as_raw())
            > 0.0;
        angle += (end - start)
            * if aligned == (coedge.sense == Sense::Forward) {
                1.0
            } else {
                -1.0
            };
    }
    ((angle.abs() - std::f64::consts::TAU).abs() <= PARAMETER_ROUNDING).then_some(rim)
}

/// A frame whose axis passes through an opening that a loop of `bounds` goes
/// round once, and that no loop meets. The axis of the widest opening comes
/// first, and an axis between two opposite edges of a loop serves an opening
/// whose middle lies outside it.
fn opening_frame<'l>(
    tables: &ModelTables<'_>,
    admission: EvaluationAdmission<'_, '_>,
    center: Point3,
    bounds: impl Iterator<Item = &'l LoopId>,
) -> Result<OrthonormalFrame3, Unsettled> {
    let mut rims = Vec::new();
    for bound in bounds {
        let lp = tables
            .loops
            .get(bound.as_str())
            .ok_or("a face loop is absent")?;
        // A loop at one vertex bounds no opening.
        if !matches!(lp.boundary, LoopBoundary::Vertex { .. }) {
            rims.push(Rim::of(tables, admission, center, lp)?);
        }
    }
    let mut openings: Vec<(f64, Vector3)> = rims
        .iter()
        .map(|rim| {
            let area = rim
                .chords()
                .fold(Vector3::new(0.0, 0.0, 0.0), |sum, (from, to)| {
                    sum + from.cross(to)
                });
            (area.norm(), area)
        })
        .collect();
    openings.sort_by(|first, second| second.0.total_cmp(&first.0));
    let across = rims.iter().flat_map(|rim| {
        let opposite = rim.middles.iter().cycle().skip(rim.middles.len() / 2);
        rim.middles
            .iter()
            .zip(opposite)
            .map(|(one, other)| *one + *other)
    });
    openings
        .iter()
        .map(|(_, area)| *area)
        .chain(across)
        .filter_map(unit)
        .find(|axis| {
            rims.iter().any(|rim| rim.goes_round(*axis))
                && !rims.iter().any(|rim| rim.meets_pole(*axis))
        })
        .and_then(|axis| {
            let first = *rims.first()?.points.first()?;
            OrthonormalFrame3::new(axis, unit(first - axis.scale(first.dot(axis)))?)
        })
        .ok_or(Unsettled::Reason(
            "no loop supplies a sphere axis with one winding",
        ))
}

/// The unit directions from the centre of a sphere to points of one loop.
struct Rim {
    /// Points along the loop, in loop order.
    points: Vec<Vector3>,
    /// The middle of each edge, in loop order.
    middles: Vec<Vector3>,
}

impl Rim {
    fn of(
        tables: &ModelTables<'_>,
        admission: EvaluationAdmission<'_, '_>,
        center: Point3,
        lp: &Loop,
    ) -> Result<Self, Unsettled> {
        const NO_POINTS: &str = "a face edge has no points to place the sphere by";
        let mut points = Vec::new();
        let mut middles = Vec::new();
        let mut seen = FastSet::default();
        for id in lp.coedges() {
            let coedge = tables.coedges.get(id.as_str()).ok_or(NO_POINTS)?;
            if !seen.insert(coedge.edge.as_str()) {
                return Err("a seam of the revolution bounds the face".into());
            }
            let edge = tables.edges.get(coedge.edge.as_str()).ok_or(NO_POINTS)?;
            let curve = edge
                .curve()
                .and_then(|curve| tables.curves.get(curve.as_str()))
                .ok_or(NO_POINTS)?;
            let solved = curve.geometry.solved().ok_or(NO_POINTS)?;
            let [start, end] = edge_interval(edge, curve).ok_or(NO_POINTS)?;
            let direction = |parameter: f64| {
                finite_or_refusal(curve_point_solved(admission, solved, parameter))?
                    .and_then(|point| unit(point.get().vector_from(center)))
                    .ok_or(Unsettled::Reason(NO_POINTS))
            };
            let mut stops = vec![start];
            if let SolvedCurveGeometry::Nurbs(nurbs) = solved {
                let inside = nurbs.knots().iter().copied();
                stops.extend(inside.filter(|knot| *knot > start && *knot < end));
                stops.dedup();
            }
            stops.push(end);
            let mut along = Vec::new();
            for (from, to) in stops.iter().zip(stops.iter().skip(1)) {
                for step in 0..SPAN_STEPS {
                    let part = f64::from(step) / f64::from(SPAN_STEPS);
                    along.push(direction(from + (to - from) * part)?);
                }
            }
            along.push(direction(end)?);
            if coedge.sense == Sense::Reversed {
                along.reverse();
            }
            // The next edge starts at the end of this one.
            along.pop();
            middles.push(direction(start.midpoint(end))?);
            points.extend(along);
        }
        Ok(Self { points, middles })
    }

    fn chords(&self) -> impl Iterator<Item = (Vector3, Vector3)> + '_ {
        self.points
            .iter()
            .zip(self.points.iter().cycle().skip(1))
            .map(|(from, to)| (*from, *to))
    }

    fn goes_round(&self, axis: Vector3) -> bool {
        let turn: f64 = self
            .chords()
            .map(|(from, to)| {
                let from = from - axis.scale(from.dot(axis));
                let to = to - axis.scale(to.dot(axis));
                axis.dot(from.cross(to)).portable_atan2(from.dot(to))
            })
            .sum();
        turn.abs() > std::f64::consts::PI
    }

    /// Whether the loop can meet a pole of `axis`: a chord passes the pole at
    /// less than a quarter of its own length, which is more than a quarter
    /// turn of a circle departs from its chord.
    fn meets_pole(&self, axis: Vector3) -> bool {
        self.chords().any(|(from, to)| {
            let chord = to - from;
            let square = chord.dot(chord);
            [axis, axis.scale(-1.0)].into_iter().any(|pole| {
                let along = if square > 0.0 {
                    ((pole - from).dot(chord) / square).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let gap = (from + chord.scale(along) - pole).norm();
                gap <= PARALLEL_SINE.max(0.25 * square.sqrt())
            })
        })
    }
}

fn unit(vector: Vector3) -> Option<Vector3> {
    let length = vector.norm();
    (length > PARALLEL_SINE).then(|| vector.scale(length.recip()))
}

/// The points taken on each knot span, or on an edge without knots.
const SPAN_STEPS: u32 = 8;
const PARALLEL_SINE: f64 = 1.0e-9;
const PARAMETER_ROUNDING: f64 = 1.0e-9;

#[cfg(test)]
mod tests;

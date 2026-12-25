// SPDX-License-Identifier: Apache-2.0
//! Finite B-rep witnesses for implicit extrusion travel.

use std::cell::OnceCell;
use std::collections::HashMap;

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::planar::ray_crosses;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::tessellation::Tessellation;
use cadmpeg_ir::topology::{Face, Sense};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint2;

use crate::resolved_features::transforms::Frame;

const EPS_CARRIER_DISTANCE: f64 = 1.0e-6;
const EPS_BOUNDARY_DISTANCE: f64 = 1.0e-4;
const EPS_CAP_MESH_DISTANCE: f64 = 1.0e-4;
const EPS_CAP_ALIGNMENT: f64 = 1.0e-8;
const EPS_SOLID_SIDE: f64 = 1.0e-6;
const MIN_TRIANGLE_DETERMINANT: f64 = 1.0e-24;
const EPS_CAP_BOX_SCALE_MARGIN: f64 = 1.0e-6;
const CURVE_SAMPLE_INTERVALS: u32 = 16;
// resource-cap: MAX_WITNESS_WORK = 4
const MAX_WITNESS_WORK: usize = 2_000_000;

/// The source property that states an extrusion's reversal flag: the
/// reversal word of its end spec, or a `Reverse` attribute of its history
/// record.
pub(crate) const REVERSE: &str = "Reverse";

/// The finite B-rep evidence of extrusion travel.
struct Witness {
    /// Planar faces that can cap an extrusion.
    caps: Vec<Cap>,
    /// The extent of the whole solid.
    solid: Solid,
}

/// An extrusion of a planar profile from the plane of that profile, as the
/// solid tests its travel.
pub(crate) struct Swept {
    /// A point on the profile's plane.
    pub(crate) origin: Point3,
    /// The profile's normal.
    pub(crate) normal: Vector3,
    /// Points of the profile, where its curves give them.
    pub(crate) points: Option<Vec<Point3>>,
    /// Whether the extrusion adds material, or cuts it.
    pub(crate) adds: bool,
    pub(crate) reach: Reach,
}

/// How far an extrusion reaches from its profile's plane.
pub(crate) enum Reach {
    /// To one side: against the profile normal where it is `reversed`, with
    /// the depth of a blind extrusion.
    OneSided { reversed: bool, depth: Option<f64> },
    /// To both sides, with the depth `first` of the first direction and
    /// `second` of the second: the first against the profile normal where it
    /// is `reversed`, along it otherwise.
    TwoSided {
        reversed: bool,
        first: f64,
        second: f64,
    },
}

impl Swept {
    /// Whether the whole solid can contradict the travel: the extrusion adds
    /// material against the profile normal.
    fn reversed_join(&self) -> bool {
        self.adds && matches!(self.reach, Reach::OneSided { reversed: true, .. })
    }

    /// Whether the solid can decide the travel.
    fn decidable(&self) -> bool {
        match self.reach {
            Reach::OneSided { depth, .. } => depth.is_some() || self.reversed_join(),
            Reach::TwoSided { .. } => true,
        }
    }
}

/// What the solid says of the travel of extrusions, read where one of them
/// needs it.
pub(crate) struct Evidence<'a> {
    geometry: &'a Topology,
    tessellations: &'a [Tessellation],
    work: WorkBudget,
    /// The work of the face tests of cuts, apart from `work`, so that the
    /// cuts of a part cannot spend the verdicts of the extrusions after them.
    entry_work: WorkBudget,
    witness: OnceCell<Option<Witness>>,
}

impl<'a> Evidence<'a> {
    pub(crate) fn new(geometry: &'a Topology, tessellations: &'a [Tessellation]) -> Self {
        Self {
            geometry,
            tessellations,
            work: WorkBudget::new(MAX_WITNESS_WORK),
            entry_work: WorkBudget::new(MAX_WITNESS_WORK),
            witness: OnceCell::new(),
        }
    }

    /// The ends of the edges around `face`, and the centre of each edge
    /// without ends that lies on a circle or an ellipse.
    pub(crate) fn face_points(&self, face: &Face) -> Option<Vec<Point3>> {
        let geometry = self.geometry;
        let mut found = Vec::new();
        for of in face.loops.boundary()? {
            let own = geometry.loops.iter().find(|row| row.id == *of)?;
            for coedge in own.coedges() {
                let coedge = geometry.coedges.iter().find(|row| row.id == *coedge)?;
                let edge = geometry.edges.iter().find(|row| row.id == coedge.edge)?;
                if let Some(ends) = &edge.ends {
                    for vertex in [&ends.start, &ends.end] {
                        let vertex = geometry.vertices.iter().find(|row| row.id == *vertex)?;
                        let point = geometry.points.iter().find(|row| row.id == vertex.point)?;
                        found.push(point.position().get());
                    }
                    continue;
                }
                let curve = edge.curve()?;
                let curve = geometry.curves.iter().find(|row| row.id == *curve)?;
                match curve.geometry.solved()? {
                    SolvedCurveGeometry::Circle(circle) => found.push(circle.center().get()),
                    SolvedCurveGeometry::Ellipse(ellipse) => found.push(ellipse.center().get()),
                    _ => return None,
                }
            }
        }
        Some(found)
    }

    fn witness(&self, swept: &Swept) -> Option<&Witness> {
        if !swept.decidable() {
            return None;
        }
        self.read()
    }

    /// The witness of the B-rep, read on first use.
    fn read(&self) -> Option<&Witness> {
        self.witness
            .get_or_init(|| evidence(self.geometry, self.tessellations, &self.work, true))
            .as_ref()
    }

    /// Whether the solid holds the travel of `swept`, or contradicts it.
    pub(crate) fn verdict(&self, swept: &Swept) -> Option<bool> {
        verdict(swept, self.witness(swept)?, &self.work)
    }

    /// Whether the cut `swept` enters the material against its profile
    /// normal, as the stored face around its opening shows.
    pub(crate) fn entry(&self, swept: &Swept) -> Option<bool> {
        if swept.adds {
            return None;
        }
        entry(swept, &self.read()?.caps, &self.entry_work)
    }
}

/// The name and the id of a record, or its id where it has no name.
pub(crate) fn label(name: Option<&str>, id: &str) -> String {
    name.map_or_else(|| id.to_owned(), |name| format!("\"{name}\" ({id})"))
}

/// A curve of a profile, in sketch coordinates.
pub(crate) enum Curve {
    Point(Point2),
    Line(Point2, Point2),
    Round {
        center: Point2,
        radii: [f64; 2],
        /// The angle of the major axis.
        major: f64,
        start: f64,
        sweep: f64,
    },
}

impl Curve {
    pub(crate) fn circle(center: FinitePoint2, radius: PositiveLength) -> Self {
        Self::Round {
            center: center.get(),
            radii: [radius.get(); 2],
            major: 0.0,
            start: 0.0,
            sweep: std::f64::consts::TAU,
        }
    }

    pub(crate) fn arc(center: FinitePoint2, radius: PositiveLength, ends: [Angle; 2]) -> Self {
        let [start, end] = ends.map(Angle::get);
        Self::Round {
            center: center.get(),
            radii: [radius.get(); 2],
            major: 0.0,
            start,
            sweep: (end - start).rem_euclid(std::f64::consts::TAU),
        }
    }

    pub(crate) fn ellipse(
        center: FinitePoint2,
        radii: [PositiveLength; 2],
        major: f64,
        ends: Option<[Angle; 2]>,
    ) -> Self {
        let [start, end] = ends.map_or([0.0, std::f64::consts::TAU], |ends| ends.map(Angle::get));
        let sweep = (end - start).rem_euclid(std::f64::consts::TAU);
        Self::Round {
            center: center.get(),
            radii: radii.map(PositiveLength::get),
            major,
            start,
            sweep: if sweep == 0.0 && end != start {
                std::f64::consts::TAU
            } else {
                sweep
            },
        }
    }
}

/// Points of `curves`, a profile on the plane `frame`, in model space.
pub(crate) fn points((origin, normal, u_axis): Frame, curves: &[Curve]) -> Option<Vec<Point3>> {
    let normal = normal.get();
    let u_axis = u_axis.get();
    let v_axis = normal.cross(u_axis);
    let mut points = Vec::new();
    for curve in curves {
        for point in samples(curve) {
            let point = origin
                .get()
                .translated(u_axis, point.u)
                .translated(v_axis, point.v);
            if !point.is_finite() {
                return None;
            }
            points.push(point);
        }
    }
    (!points.is_empty()).then_some(points)
}

fn samples(curve: &Curve) -> Vec<Point2> {
    let (center, [major_radius, minor_radius], angle, start, sweep) = match *curve {
        Curve::Point(point) => return vec![point],
        Curve::Line(start, end) => {
            return vec![
                start,
                end,
                Point2::new(start.u.midpoint(end.u), start.v.midpoint(end.v)),
            ]
        }
        Curve::Round {
            center,
            radii,
            major,
            start,
            sweep,
        } => (center, radii, major, start, sweep),
    };
    let (axis_sine, axis_cosine) = angle.sin_cos();
    (0..=CURVE_SAMPLE_INTERVALS)
        .map(|i| {
            let (sine, cosine) =
                (start + sweep * f64::from(i) / f64::from(CURVE_SAMPLE_INTERVALS)).sin_cos();
            Point2::new(
                center.u + major_radius * cosine * axis_cosine - minor_radius * sine * axis_sine,
                center.v + major_radius * cosine * axis_sine + minor_radius * sine * axis_cosine,
            )
        })
        .collect()
}

/// What the B-rep says of the travel of `swept`. It contradicts it
/// (`Some(false)`) for a reversal that adds material whose whole solid lies
/// on the profile normal's side of the profile plane, or for a start cap
/// holding the profile with an end cap only on the opposite side. It holds
/// it (`Some(true)`) for a reversal whose whole solid lies on the other
/// side, or for a start cap with an end cap only on the stated side. Of a
/// two-direction extrusion with two depths that differ, it holds the stated
/// side where the end caps complete only the pair of that side, and
/// contradicts it where they complete only the other pair.
fn verdict(swept: &Swept, witness: &Witness, work: &WorkBudget) -> Option<bool> {
    let normal = swept.normal;
    let side = swept
        .reversed_join()
        .then(|| witness.solid.span(swept.origin, normal))
        .flatten()
        .and_then(|(lowest, highest)| {
            if lowest >= -EPS_SOLID_SIDE && highest > EPS_SOLID_SIDE {
                Some(false)
            } else if highest <= EPS_SOLID_SIDE && lowest < -EPS_SOLID_SIDE {
                Some(true)
            } else {
                None
            }
        });
    if let Some(holds) = side {
        return work.charge().then_some(holds);
    }
    if let Reach::TwoSided {
        reversed: stated, ..
    } = swept.reach
    {
        let (reversed, unreversed) = two_sided_pairs(swept, &witness.caps, work)?;
        return (reversed != unreversed && work.charge()).then_some(reversed == stated);
    }
    let Reach::OneSided {
        reversed,
        depth: Some(length),
    } = swept.reach
    else {
        return None;
    };
    let points = swept.points.as_ref()?;
    let start = witness
        .caps
        .iter()
        .filter(|cap| cap.normal.dot(normal).abs() > 1.0 - EPS_CAP_ALIGNMENT)
        .any(|cap| points.iter().all(|point| cap.supports(*point, work)));
    if !start {
        return None;
    }
    let travel = if reversed { -1.0 } else { 1.0 };
    let operation_sign = if swept.adds { 1.0 } else { -1.0 };
    let end = |travel: f64| {
        end_cap(
            &witness.caps,
            points,
            normal,
            length * travel,
            travel * operation_sign,
            work,
        )
    };
    let stated = end(travel);
    let opposite = end(-travel);
    (stated != opposite && work.charge()).then_some(stated)
}

/// Whether the end caps of the two-direction extrusion `swept` complete the
/// pair of its reversed reading (the first depth against the profile normal,
/// the second along it) and the pair of its unreversed reading. An end cap of
/// an extrusion that adds material faces away from the profile, and that of a
/// cut faces back to it. `None` where the depths are equal, so that both
/// readings give one shape.
fn two_sided_pairs(swept: &Swept, caps: &[Cap], work: &WorkBudget) -> Option<(bool, bool)> {
    let (Reach::TwoSided { first, second, .. }, Some(points)) = (&swept.reach, &swept.points)
    else {
        return None;
    };
    let operation_sign = if swept.adds { 1.0 } else { -1.0 };
    let (first, second) = (*first, *second);
    if (first - second).abs() <= EPS_CARRIER_DISTANCE {
        return None;
    }
    let normal = swept.normal;
    let end = |offset: f64| {
        end_cap(
            caps,
            points,
            normal,
            offset,
            offset.signum() * operation_sign,
            work,
        )
    };
    Some((end(-first) && end(second), end(first) && end(-second)))
}

/// Whether the cut `swept` enters the material against its profile normal.
/// A planar cap parallel to the profile that holds every point of the
/// profile but not their mean surrounds the cut's opening, and the cut
/// enters the material against the cap's outward normal. The answer is the
/// travel in model space, so a profile normal of either sense gives the same
/// travel. Caps that disagree, or a cap that also holds the mean, which
/// covers the profile instead of surrounding it, leave the side unknown.
fn entry(swept: &Swept, caps: &[Cap], work: &WorkBudget) -> Option<bool> {
    let points = swept.points.as_ref().filter(|points| !points.is_empty())?;
    let count = f64::from(u32::try_from(points.len()).ok()?);
    let sum = points.iter().fold(Vector3::new(0.0, 0.0, 0.0), |sum, p| {
        Vector3::new(sum.x + p.x, sum.y + p.y, sum.z + p.z)
    });
    let mean = Point3::new(sum.x / count, sum.y / count, sum.z / count);
    let mut side = None;
    for cap in caps {
        let outward = cap.normal.dot(swept.normal) * cap.sense;
        if outward.abs() <= 1.0 - EPS_CAP_ALIGNMENT
            || !points.iter().all(|point| cap.supports(*point, work))
        {
            continue;
        }
        let against = outward > 0.0;
        if cap.supports(mean, work) || side.is_some_and(|side| side != against) {
            return None;
        }
        side = Some(against);
    }
    side.filter(|_| work.charge())
}

/// Whether a cap facing `outward` (`1` along `normal`, `-1` against it)
/// holds one of the profile `points` moved `offset` along `normal`.
fn end_cap(
    caps: &[Cap],
    points: &[Point3],
    normal: Vector3,
    offset: f64,
    outward: f64,
    work: &WorkBudget,
) -> bool {
    caps.iter().any(|cap| {
        cap.normal.dot(normal) * cap.sense * outward > 1.0 - EPS_CAP_ALIGNMENT
            && points
                .iter()
                .any(|point| cap.supports(point.translated(normal, offset), work))
    })
}

/// The points and circular edges that bound the solid, in model space: the
/// vertices, and each closed edge without vertices by its circle, its
/// ellipse (by its largest radius) or its NURBS control points; a closed
/// edge of another form leaves the extent unknown. An open edge counts by
/// its vertices only: the edge has no parameter range or sense against its
/// curve, and an arc's full circle reaches past the solid. A reversal the
/// solid holds still shows, since its end cap has vertices or closed edges
/// at its depth.
#[derive(Default)]
struct Solid {
    points: Vec<Point3>,
    /// Each circle's center, unit axis and radius.
    circles: Vec<(Point3, Vector3, f64)>,
    unknown: bool,
}

impl Solid {
    /// The lowest and highest offset of the solid along `normal` from
    /// `origin`, where its extent is known.
    fn span(&self, origin: Point3, normal: Vector3) -> Option<(f64, f64)> {
        if self.unknown {
            return None;
        }
        let points = self
            .points
            .iter()
            .map(|point| point.vector_from(origin).dot(normal));
        let circles = self.circles.iter().flat_map(|(center, axis, radius)| {
            let offset = center.vector_from(origin).dot(normal);
            let reach = radius * (1.0 - axis.dot(normal).powi(2)).max(0.0).sqrt();
            [offset - reach, offset + reach]
        });
        points.chain(circles).fold(None, |span, offset| {
            Some(
                span.map_or((offset, offset), |(lowest, highest): (f64, f64)| {
                    (lowest.min(offset), highest.max(offset))
                }),
            )
        })
    }
}

struct Cap {
    origin: Point3,
    normal: Vector3,
    sense: f64,
    vertices: Vec<Point3>,
    triangles: Vec<CapTriangle>,
    triangle_bounds: Option<(Point3, Point3)>,
    polygons: Option<Vec<Vec<Point3>>>,
    transform: Transform,
}

/// The planar caps of the B-rep `geometry` in model space, and its solid
/// where `with_solid`. The solid has its own work budget, so that collecting
/// it never costs a cap witness.
fn evidence(
    geometry: &Topology,
    tessellations: &[Tessellation],
    work: &WorkBudget,
    with_solid: bool,
) -> Option<Witness> {
    let indexing_work = [
        geometry.surfaces.len(),
        geometry.shells.len(),
        geometry.regions.len(),
        geometry.bodies.len(),
        geometry.faces.len(),
        geometry.loops.len(),
        geometry.coedges.len(),
        geometry.edges.len(),
        geometry.vertices.len(),
        geometry.points.len(),
        geometry.curves.len(),
    ]
    .into_iter()
    .try_fold(0_usize, usize::checked_add)?;
    if !work.charge_by(indexing_work) {
        return None;
    }
    let surfaces: HashMap<_, _> = geometry
        .surfaces
        .iter()
        .map(|s| (&s.id, &s.geometry))
        .collect();
    let shells: HashMap<_, _> = geometry.shells.iter().map(|s| (&s.id, &s.region)).collect();
    let body_transforms: HashMap<_, _> = geometry
        .bodies
        .iter()
        .map(|b| (&b.id, b.transform.unwrap_or_else(Transform::identity)))
        .collect();
    let regions: HashMap<_, _> = geometry
        .regions
        .iter()
        .filter_map(|r| Some((&r.id, *body_transforms.get(&r.body)?)))
        .collect();
    let loops: HashMap<_, _> = geometry.loops.iter().map(|l| (&l.id, l)).collect();
    let coedges: HashMap<_, _> = geometry.coedges.iter().map(|c| (&c.id, c)).collect();
    let edges: HashMap<_, _> = geometry.edges.iter().map(|e| (&e.id, e)).collect();
    let vertices: HashMap<_, _> = geometry
        .vertices
        .iter()
        .map(|v| (&v.id, &v.point))
        .collect();
    let points: HashMap<_, _> = geometry
        .points
        .iter()
        .map(|p| (&p.id, p.position().get()))
        .collect();
    let curves: HashMap<_, _> = geometry
        .curves
        .iter()
        .map(|c| (&c.id, &c.geometry))
        .collect();
    let mut result = Vec::new();
    let solid_work = WorkBudget::new(MAX_WITNESS_WORK);
    let mut solid = Solid {
        unknown: !with_solid,
        ..Solid::default()
    };
    let mut indices = HashMap::new();
    for face in &geometry.faces {
        let Some(transform) = shells
            .get(&face.shell)
            .and_then(|r| regions.get(r))
            .copied()
        else {
            solid.unknown = true;
            continue;
        };
        let Some(face_loops) = face.loops.boundary() else {
            solid.unknown = true;
            continue;
        };
        for coedge in face_loops
            .iter()
            .filter_map(|lid| loops.get(lid))
            .flat_map(|loop_| loop_.coedges())
        {
            if solid.unknown {
                break;
            }
            if !solid_work.charge() {
                solid.unknown = true;
                break;
            }
            let Some(edge) = coedges.get(coedge).and_then(|c| edges.get(&c.edge)) else {
                solid.unknown = true;
                continue;
            };
            if let Some(ends) = edge.ends.as_ref() {
                for vertex in [&ends.start, &ends.end] {
                    match vertices
                        .get(vertex)
                        .and_then(|point| points.get(point))
                        .and_then(|point| transform.apply_point(*point))
                    {
                        Some(point) => solid.points.push(point.get()),
                        None => solid.unknown = true,
                    }
                }
                continue;
            }
            match edge
                .curve()
                .and_then(|c| curves.get(c))
                .and_then(|c| c.solved())
            {
                Some(SolvedCurveGeometry::Circle(circle)) => solid.circle(
                    &transform,
                    circle.center().get(),
                    *circle.frame().axis().as_raw(),
                    circle.radius().get(),
                ),
                Some(SolvedCurveGeometry::Ellipse(ellipse)) => solid.circle(
                    &transform,
                    ellipse.center().get(),
                    *ellipse.frame().axis().as_raw(),
                    ellipse.major_radius().get(),
                ),
                Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
                    if !solid_work.charge_by(nurbs.pole_count()) {
                        solid.unknown = true;
                        break;
                    }
                    for control in nurbs.control_points() {
                        match transform.apply_point(control.get()) {
                            Some(point) => solid.points.push(point.get()),
                            None => solid.unknown = true,
                        }
                    }
                }
                _ => solid.unknown = true,
            }
        }
        let Some(SolvedSurfaceGeometry::Plane(plane)) =
            surfaces.get(&face.surface).and_then(|s| s.solved())
        else {
            continue;
        };
        let Some(origin) = transform.apply_point(plane.origin().get()) else {
            continue;
        };
        let Some(normal) = transform.apply_normal(*plane.frame().axis().as_raw()) else {
            continue;
        };
        let mut cap = Cap {
            origin: origin.get(),
            normal: *normal.as_raw(),
            sense: if face.sense == Sense::Reversed {
                -1.0
            } else {
                1.0
            },
            vertices: Vec::new(),
            triangles: Vec::new(),
            triangle_bounds: None,
            polygons: Some(Vec::new()),
            transform,
        };
        for lid in face_loops {
            let polygon = (|| {
                let loop_ = loops.get(lid)?;
                let mut polygon = Vec::new();
                let mut first = None;
                let mut previous = None;
                for cid in loop_.coedges() {
                    if !work.charge() {
                        return None;
                    }
                    let coedge = coedges.get(cid)?;
                    let edge = edges.get(&coedge.edge)?;
                    let (a, b) = edge.ends.as_ref()?.along(coedge.sense);
                    let ap = transform.apply_point(*points.get(vertices.get(a)?)?)?.get();
                    let bp = transform.apply_point(*points.get(vertices.get(b)?)?)?.get();
                    cap.vertices.extend([ap, bp]);
                    if previous.is_some_and(|p| p != a) {
                        return None;
                    }
                    first.get_or_insert(a);
                    previous = Some(b);
                    if !matches!(
                        curves.get(edge.curve()?)?.solved(),
                        Some(SolvedCurveGeometry::Line(_))
                    ) {
                        return None;
                    }
                    polygon.push(ap);
                }
                (first.is_some() && first == previous).then_some(polygon)
            })();
            match (cap.polygons.as_mut(), polygon) {
                (Some(polygons), Some(polygon)) => polygons.push(polygon),
                _ => cap.polygons = None,
            }
        }
        indices.insert(&face.id, result.len());
        result.push(cap);
    }
    for mesh in tessellations {
        let face_count = mesh
            .of
            .faces()
            .iter()
            .filter(|face| indices.contains_key(*face))
            .count();
        if face_count == 0 {
            continue;
        }
        let work_count = mesh
            .triangle_count()
            .checked_mul(face_count)?
            .checked_mul(3)?
            .checked_add(mesh.vertex_count())?;
        if !work.charge_by(work_count) {
            return None;
        }
        let vertices = mesh.vertices();
        let triangles = mesh.triangles();
        for face in mesh.of.faces() {
            let Some(index) = indices.get(face) else {
                continue;
            };
            let cap = &mut result[*index];
            for triangle in &triangles {
                let points = triangle.map(|i| {
                    vertices
                        .get(cadmpeg_core::decode::index_from_u32(i))
                        .and_then(|p| cap.transform.apply_point(p.get()))
                        .map(cadmpeg_ir::units::FinitePoint3::get)
                });
                if let [Some(a), Some(b), Some(c)] = points {
                    if [a, b, c].iter().all(|p| {
                        p.vector_from(cap.origin).dot(cap.normal).abs() <= EPS_CAP_MESH_DISTANCE
                    }) {
                        let triangle = CapTriangle::new([a, b, c].map(|p| {
                            p.translated(cap.normal, -p.vector_from(cap.origin).dot(cap.normal))
                        }));
                        cap.triangle_bounds = Some(match cap.triangle_bounds {
                            None => (triangle.bounds_min, triangle.bounds_max),
                            Some((min, max)) => (
                                Point3::new(
                                    min.x.min(triangle.bounds_min.x),
                                    min.y.min(triangle.bounds_min.y),
                                    min.z.min(triangle.bounds_min.z),
                                ),
                                Point3::new(
                                    max.x.max(triangle.bounds_max.x),
                                    max.y.max(triangle.bounds_max.y),
                                    max.z.max(triangle.bounds_max.z),
                                ),
                            ),
                        });
                        cap.triangles.push(triangle);
                    }
                }
            }
        }
    }
    Some(Witness {
        caps: result,
        solid,
    })
}

impl Solid {
    /// Adds the circle about `center` with `axis` and `radius`, placed by
    /// `transform`.
    fn circle(&mut self, transform: &Transform, center: Point3, axis: Vector3, radius: f64) {
        match (transform.apply_point(center), transform.apply_normal(axis)) {
            (Some(center), Some(axis)) if radius.is_finite() => {
                self.circles.push((center.get(), *axis.as_raw(), radius));
            }
            _ => self.unknown = true,
        }
    }
}

impl Cap {
    fn supports(&self, p: Point3, work: &WorkBudget) -> bool {
        if !work.charge()
            || p.vector_from(self.origin).dot(self.normal).abs() > EPS_CARRIER_DISTANCE
        {
            return false;
        }
        if !work.charge_by(self.vertices.len()) {
            return false;
        }
        if self
            .vertices
            .iter()
            .any(|v| p.distance(*v) <= EPS_CARRIER_DISTANCE)
        {
            return true;
        }
        if !self.triangles.is_empty() {
            if self.triangle_bounds.is_some_and(|(min, max)| {
                p.x < min.x
                    || p.x > max.x
                    || p.y < min.y
                    || p.y > max.y
                    || p.z < min.z
                    || p.z > max.z
            }) {
                if !work.charge_by(self.triangles.len()) {
                    return false;
                }
                return false;
            }
            return self
                .triangles
                .iter()
                .any(|triangle| work.charge() && triangle.contains(p));
        }
        let Some(polygons) = &self.polygons else {
            return false;
        };
        let n = self.normal;
        let project = |p: Point3| {
            if n.x.abs() >= n.y.abs().max(n.z.abs()) {
                Point2::new(p.y, p.z)
            } else if n.y.abs() >= n.z.abs() {
                Point2::new(p.x, p.z)
            } else {
                Point2::new(p.x, p.y)
            }
        };
        let p = project(p);
        let mut inside = false;
        for polygon in polygons {
            for (a, b) in polygon
                .iter()
                .zip(polygon.iter().cycle().skip(1))
                .take(polygon.len())
            {
                if !work.charge() {
                    return false;
                }
                let a = project(*a);
                let b = project(*b);
                let dx = b.u - a.u;
                let dy = b.v - a.v;
                let length = dx.hypot(dy);
                let along = (p.u - a.u) * dx + (p.v - a.v) * dy;
                if length > EPS_BOUNDARY_DISTANCE
                    && ((p.u - a.u) * dy - (p.v - a.v) * dx).abs() <= EPS_BOUNDARY_DISTANCE * length
                    && along >= -EPS_BOUNDARY_DISTANCE
                    && along <= length * length + EPS_BOUNDARY_DISTANCE * length
                {
                    return true;
                }
                inside ^= ray_crosses(p, a, b);
            }
        }
        inside
    }
}

/// A cap triangle, with what its containment test reads of the triangle
/// alone: a cap tests each triangle against many points.
struct CapTriangle {
    origin: Point3,
    first_edge: Vector3,
    second_edge: Vector3,
    first_squared: f64,
    second_squared: f64,
    mixed: f64,
    determinant: f64,
    slack: f64,
    bounds_min: Point3,
    bounds_max: Point3,
}

impl CapTriangle {
    fn new([origin, first, second]: [Point3; 3]) -> Self {
        let first_edge = first.vector_from(origin);
        let second_edge = second.vector_from(origin);
        let first_squared = first_edge.dot(first_edge);
        let second_squared = second_edge.dot(second_edge);
        let mixed = first_edge.dot(second_edge);
        let min_x = origin.x.min(first.x).min(second.x);
        let min_y = origin.y.min(first.y).min(second.y);
        let min_z = origin.z.min(first.z).min(second.z);
        let max_x = origin.x.max(first.x).max(second.x);
        let max_y = origin.y.max(first.y).max(second.y);
        let max_z = origin.z.max(first.z).max(second.z);
        let coord_scale = min_x
            .abs()
            .max(max_x.abs())
            .max(min_y.abs())
            .max(max_y.abs())
            .max(min_z.abs())
            .max(max_z.abs())
            .max(1.0);
        let margin = 4.0 * EPS_BOUNDARY_DISTANCE
            + EPS_CARRIER_DISTANCE
            + EPS_CAP_BOX_SCALE_MARGIN * coord_scale;
        Self {
            origin,
            first_edge,
            second_edge,
            first_squared,
            second_squared,
            mixed,
            determinant: first_squared * second_squared - mixed * mixed,
            slack: EPS_BOUNDARY_DISTANCE / first_edge.norm().max(second_edge.norm()).max(1.0),
            bounds_min: Point3::new(min_x - margin, min_y - margin, min_z - margin),
            bounds_max: Point3::new(max_x + margin, max_y + margin, max_z + margin),
        }
    }

    /// Whether `point`, in the triangle's plane, lies in the triangle or
    /// within its slack of an edge. A degenerate triangle holds no point.
    fn contains(&self, point: Point3) -> bool {
        if self.determinant.abs() < MIN_TRIANGLE_DETERMINANT {
            return false;
        }
        if point.x < self.bounds_min.x
            || point.x > self.bounds_max.x
            || point.y < self.bounds_min.y
            || point.y > self.bounds_max.y
            || point.z < self.bounds_min.z
            || point.z > self.bounds_max.z
        {
            return false;
        }
        let offset = point.vector_from(self.origin);
        let along_first = offset.dot(self.first_edge);
        let along_second = offset.dot(self.second_edge);
        let first_weight =
            (along_first * self.second_squared - along_second * self.mixed) / self.determinant;
        let second_weight =
            (along_second * self.first_squared - along_first * self.mixed) / self.determinant;
        first_weight >= -self.slack
            && second_weight >= -self.slack
            && first_weight + second_weight <= 1.0 + self.slack
    }
}

#[cfg(test)]
mod tests;

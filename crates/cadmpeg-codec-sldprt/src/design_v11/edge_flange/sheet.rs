// SPDX-License-Identifier: Apache-2.0
//! The sheet that a base flange makes, as a prism of its profile, and the
//! test of an edge flange's pick points against its edges. All lengths are in
//! millimetres.

use cadmpeg_ir::math::array::cross;
use std::collections::{HashMap, HashSet};

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::topology::{Coedge, Edge, Face, Loop, Point, Vertex};

pub(super) type Vec3 = [f64; 3];

/// The greatest distance between a point and the edge or plane it lies on.
pub(super) const PICK_TOLERANCE: f64 = 1.0e-3;
/// The greatest difference of two radii or two positions along an edge that
/// are one.
const BEND_TOLERANCE: f64 = 1.0e-3;
/// The greatest difference from `1` of the cosine of the angle between two
/// directions that are parallel.
const PARALLEL_SLACK: f64 = 1.0e-9;
/// The least length of a profile segment or a normal.
const LEAST_LENGTH: f64 = 1.0e-9;

pub(super) fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(super) fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(super) fn scale(a: Vec3, factor: f64) -> Vec3 {
    [a[0] * factor, a[1] * factor, a[2] * factor]
}

pub(super) fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn unit(a: Vec3) -> Option<Vec3> {
    let length = dot(a, a).sqrt();
    (length.is_finite() && length > LEAST_LENGTH).then(|| scale(a, 1.0 / length))
}

pub(super) fn midpoint(a: Vec3, b: Vec3) -> Vec3 {
    scale(add(a, b), 0.5)
}

/// A plane of the sheet: a point on it and its unit normal.
#[derive(Debug, Clone, Copy)]
struct Plane {
    point: Vec3,
    normal: Vec3,
}

impl Plane {
    fn holds(&self, point: Vec3) -> bool {
        dot(sub(point, self.point), self.normal).abs() <= PICK_TOLERANCE
    }
}

/// One edge of the sheet's prism and the two planes that meet in it.
#[derive(Debug, Clone, Copy)]
pub(super) struct SheetEdge {
    pub(super) start: Vec3,
    pub(super) end: Vec3,
    planes: [usize; 2],
    /// The edge joins the two faces of the sheet's thickness.
    vertical: bool,
}

/// The prism of a closed polygon profile and a thickness vector.
#[derive(Debug, Clone)]
pub(super) struct Sheet {
    planes: Vec<Plane>,
    edges: Vec<SheetEdge>,
}

impl Sheet {
    /// The sheet of the polygon `ring` (its corners in order) whose
    /// thickness runs along `thickness`, which is not in the ring's plane.
    pub(super) fn new(ring: &[Vec3], thickness: Vec3) -> Option<Self> {
        let count = ring.len();
        if count < 3 {
            return None;
        }
        let normal = unit(thickness)?;
        let mut planes = vec![
            Plane {
                point: ring[0],
                normal,
            },
            Plane {
                point: add(ring[0], thickness),
                normal,
            },
        ];
        let mut edges = Vec::new();
        for (at, &start) in ring.iter().enumerate() {
            let end = ring[(at + 1) % count];
            let side = unit(cross(sub(end, start), normal))?;
            planes.push(Plane {
                point: start,
                normal: side,
            });
            let side_at = planes.len() - 1;
            edges.push(SheetEdge {
                start,
                end,
                planes: [0, side_at],
                vertical: false,
            });
            edges.push(SheetEdge {
                start: add(start, thickness),
                end: add(end, thickness),
                planes: [1, side_at],
                vertical: false,
            });
            edges.push(SheetEdge {
                start,
                end: add(start, thickness),
                planes: [side_at, 2 + (at + count - 1) % count],
                vertical: true,
            });
        }
        Some(Self { planes, edges })
    }

    /// The edges that hold `on_edge` and lie between two planes, one of which
    /// holds `faces[0]` and the other `faces[1]`.
    pub(super) fn picked(&self, faces: [Vec3; 2], on_edge: Vec3) -> Vec<SheetEdge> {
        self.edges
            .iter()
            .filter(|edge| {
                on_segment(on_edge, edge.start, edge.end) && {
                    let [first, second] = edge.planes.map(|at| self.planes[at]);
                    (first.holds(faces[0]) && second.holds(faces[1]))
                        || (first.holds(faces[1]) && second.holds(faces[0]))
                }
            })
            .copied()
            .collect()
    }
}

impl SheetEdge {
    pub(super) fn is_vertical(&self) -> bool {
        self.vertical
    }
}

/// Whether `point` lies on the segment from `start` to `end`.
fn on_segment(point: Vec3, start: Vec3, end: Vec3) -> bool {
    let along = sub(end, start);
    let length = dot(along, along);
    if length <= LEAST_LENGTH {
        return false;
    }
    let fraction = dot(sub(point, start), along) / length;
    if !(0.0..=1.0).contains(&fraction) {
        return false;
    }
    let foot = add(start, scale(along, fraction));
    let off = sub(point, foot);
    dot(off, off).sqrt() <= PICK_TOLERANCE
}

/// The B-rep arenas that the bend test reads.
pub(crate) struct Brep<'a> {
    pub(crate) surfaces: &'a [Surface],
    pub(crate) faces: &'a [Face],
    pub(crate) loops: &'a [Loop],
    pub(crate) coedges: &'a [Coedge],
    pub(crate) edges: &'a [Edge],
    pub(crate) vertices: &'a [Vertex],
    pub(crate) points: &'a [Point],
}

/// The B-rep records by identity.
struct Index<'a> {
    surfaces: HashMap<&'a str, &'a Surface>,
    loops: HashMap<&'a str, &'a Loop>,
    coedges: HashMap<&'a str, &'a Coedge>,
    edges: HashMap<&'a str, &'a Edge>,
    vertices: HashMap<&'a str, &'a Vertex>,
    points: HashMap<&'a str, &'a Point>,
}

impl<'a> Index<'a> {
    fn new(brep: &Brep<'a>) -> Self {
        Self {
            surfaces: brep
                .surfaces
                .iter()
                .map(|item| (item.id.as_str(), item))
                .collect(),
            loops: brep
                .loops
                .iter()
                .map(|item| (item.id.as_str(), item))
                .collect(),
            coedges: brep
                .coedges
                .iter()
                .map(|item| (item.id.as_str(), item))
                .collect(),
            edges: brep
                .edges
                .iter()
                .map(|item| (item.id.as_str(), item))
                .collect(),
            vertices: brep
                .vertices
                .iter()
                .map(|item| (item.id.as_str(), item))
                .collect(),
            points: brep
                .points
                .iter()
                .map(|item| (item.id.as_str(), item))
                .collect(),
        }
    }

    /// The least and the greatest position along `direction` from `start` of
    /// the vertices of the edges around `face`.
    fn span(&self, face: &Face, start: Vec3, direction: Vec3) -> Option<(f64, f64)> {
        let mut span: Option<(f64, f64)> = None;
        for loop_id in face.loops.boundary()?.iter() {
            let item = self.loops.get(loop_id.as_str())?;
            for coedge in item.coedges() {
                let edge = self
                    .edges
                    .get(self.coedges.get(coedge.as_str())?.edge.as_str())?;
                for vertex in edge.vertices() {
                    let point = self
                        .points
                        .get(self.vertices.get(vertex.as_str())?.point.as_str())?;
                    let position = point.position().get();
                    let along = dot(sub([position.x, position.y, position.z], start), direction);
                    span = Some(match span {
                        Some((low, high)) => (low.min(along), high.max(along)),
                        None => (along, along),
                    });
                }
            }
        }
        span
    }
}

impl Brep<'_> {
    /// The radius of the cylinder that carries `face`.
    pub(in crate::design_v11) fn cylinder_radius(&self, face: &FaceId) -> Option<f64> {
        let face = self.faces.iter().find(|item| &item.id == face)?;
        let surface = self.surfaces.iter().find(|item| item.id == face.surface)?;
        match &surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => {
                Some(cylinder.radius().get())
            }
            _ => None,
        }
    }

    /// Whether `face` shares an edge with one of `others`.
    pub(in crate::design_v11) fn adjacent(&self, face: &FaceId, others: &[&FaceId]) -> bool {
        let index = Index::new(self);
        let edges = |id: &FaceId| {
            self.faces
                .iter()
                .filter(|item| &item.id == id)
                .filter_map(|item| item.loops.boundary())
                .flat_map(cadmpeg_ir::topology::FaceBoundary::iter)
                .filter_map(|item| index.loops.get(item.as_str()))
                .flat_map(|item| item.coedges())
                .filter_map(|item| index.coedges.get(item.as_str()))
                .map(|item| item.edge.as_str())
                .collect::<HashSet<_>>()
        };
        let own = edges(face);
        others.iter().any(|other| !own.is_disjoint(&edges(other)))
    }
}

/// The length of an edge, and the part of it that a bend covers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct BendSpan {
    /// The length of the edge.
    pub(super) length: f64,
    /// The start of the bend, from the start of the edge.
    pub(super) low: f64,
    /// The end of the bend, from the start of the edge.
    pub(super) high: f64,
}

impl BendSpan {
    /// Whether the bend runs the whole edge from one end to the other.
    pub(super) fn is_full(&self) -> bool {
        self.low.abs() <= BEND_TOLERANCE && (self.high - self.length).abs() <= BEND_TOLERANCE
    }

    fn same(&self, other: &Self) -> bool {
        (self.low - other.low).abs() <= BEND_TOLERANCE
            && (self.high - other.high).abs() <= BEND_TOLERANCE
    }
}

/// The part of the edge from `start` to `end` that the bend of a flange on it
/// covers in `brep`: a cylindrical face of radius `inner` and one of radius
/// `inner` plus `thickness`, each with its axis parallel to the edge and no
/// further from the edge than twice the outer radius, cover it alike. A bend
/// over the whole edge comes before a shorter one, and two different shorter
/// ones state none.
pub(super) fn bend_span(
    brep: &Brep<'_>,
    start: Vec3,
    end: Vec3,
    inner: f64,
    thickness: f64,
) -> Option<BendSpan> {
    let direction = unit(sub(end, start))?;
    let length = dot(sub(end, start), direction);
    let reach = 2.0 * (inner + thickness);
    let index = &Index::new(brep);
    let spans = |radius: f64| {
        brep.faces.iter().filter_map(move |face| {
            let surface = index.surfaces.get(face.surface.as_str())?;
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) =
                &surface.geometry
            else {
                return None;
            };
            let axis = cylinder.frame().axis().as_raw();
            let axis = [axis.x, axis.y, axis.z];
            let origin = cylinder.origin().get();
            let origin = [origin.x, origin.y, origin.z];
            let across = sub(origin, start);
            let off = sub(across, scale(direction, dot(across, direction)));
            let bends = (cylinder.radius().get() - radius).abs() <= BEND_TOLERANCE
                && dot(axis, direction).abs() >= 1.0 - PARALLEL_SLACK
                && dot(off, off).sqrt() <= reach;
            let (low, high) = bends.then(|| index.span(face, start, direction))??;
            Some(BendSpan { length, low, high })
        })
    };
    let outer = spans(inner + thickness).collect::<Vec<_>>();
    let covered = spans(inner)
        .filter(|span| outer.iter().any(|other| other.same(span)))
        .collect::<Vec<_>>();
    if let Some(full) = covered.iter().find(|span| span.is_full()) {
        return Some(*full);
    }
    let (first, rest) = covered.split_first()?;
    rest.iter().all(|other| other.same(first)).then_some(*first)
}

#[cfg(test)]
mod tests;

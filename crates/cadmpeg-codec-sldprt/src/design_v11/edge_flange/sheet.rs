// SPDX-License-Identifier: Apache-2.0
//! The sheet that a base flange makes, as a prism of its profile, and the
//! test of an edge flange's pick points against its edges. All lengths are in
//! millimetres.

use crate::sole::{same_ends, unanimous_by};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::math::array::cross;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::{parallel, Face};

pub(super) type Vec3 = [f64; 3];

pub(super) const PICK_TOLERANCE: f64 = 1.0e-3;
const BEND_TOLERANCE: f64 = 1.0e-3;
/// The sine of the angle whose cosine is `1 - 1e-9`.
const PARALLEL_SINE: f64 = 4.472_135_953_881_545_5e-5;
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

#[derive(Debug, Clone, Copy)]
pub(super) struct SheetEdge {
    pub(super) start: Vec3,
    pub(super) end: Vec3,
    planes: [usize; 2],
    vertical: bool,
}

#[derive(Debug, Clone)]
pub(super) struct Sheet {
    planes: Vec<Plane>,
    edges: Vec<SheetEdge>,
}

impl Sheet {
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
            let next_at = at.checked_add(1)?.checked_rem(count)?;
            let end = *ring.get(next_at)?;
            let side = unit(cross(sub(end, start), normal))?;
            planes.push(Plane {
                point: start,
                normal: side,
            });
            let side_at = planes.len().checked_sub(1)?;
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
            let prev_at = if let Some(prev) = at.checked_sub(1) {
                prev
            } else {
                count.checked_sub(1)?
            };
            let prev_plane = 2_usize.checked_add(prev_at)?;
            edges.push(SheetEdge {
                start,
                end: add(start, thickness),
                planes: [side_at, prev_plane],
                vertical: true,
            });
        }
        Some(Self { planes, edges })
    }

    pub(super) fn picked(&self, faces: [Vec3; 2], on_edge: Vec3) -> Vec<SheetEdge> {
        self.edges
            .iter()
            .filter(|edge| {
                let planes = edge.planes.map(|at| &self.planes[at]);
                on_segment(on_edge, edge.start, edge.end) && same_ends(planes, faces, Plane::holds)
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

/// The least and the greatest position along `direction` from `start` of the
/// vertices of the edges around `face`.
fn span(
    records: &TopologyRecords<'_>,
    face: &Face,
    start: Vec3,
    direction: Vec3,
) -> Option<(f64, f64)> {
    face.loops.boundary()?;
    let points = records.edge_points(face)?;
    let along = points.into_iter().map(|point| {
        let position = point.position().get();
        dot(sub([position.x, position.y, position.z], start), direction)
    });
    along.fold(None, |span, along| {
        let (low, high) = span.unwrap_or((along, along));
        Some((low.min(along), high.max(along)))
    })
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
    brep: &TopologyRecords<'_>,
    start: Vec3,
    end: Vec3,
    inner: f64,
    thickness: f64,
) -> Option<BendSpan> {
    let direction = unit(sub(end, start))?;
    let length = dot(sub(end, start), direction);
    let line = (
        Point3::from(start),
        UnitVector3::normalized(Vector3::from(direction))?,
    );
    let reach = 2.0 * (inner + thickness);
    let spans = |radius: f64| {
        brep.geometry().faces.iter().filter_map(move |face| {
            let surface = brep.surfaces(face.surface.as_str())?;
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) =
                &surface.geometry
            else {
                return None;
            };
            let bends = (cylinder.radius().get() - radius).abs() <= BEND_TOLERANCE
                && parallel::lines(
                    line,
                    (cylinder.origin().get(), *cylinder.frame().axis()),
                    PARALLEL_SINE,
                )
                .is_some_and(|(_, distance)| distance <= reach);
            let (low, high) = bends.then(|| span(brep, face, start, direction))??;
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
    unanimous_by(covered, BendSpan::same)
}

#[cfg(test)]
mod tests;

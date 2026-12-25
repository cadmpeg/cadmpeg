// SPDX-License-Identifier: Apache-2.0
//! The sheet that a base flange makes, as a prism of its profile, and the
//! test of an edge flange's pick points against its edges. All lengths are in
//! millimetres.

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::math::array::cross;
use cadmpeg_ir::topology::Face;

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

/// Whether `brep` holds the bend of a flange on the edge from `start` to
/// `end`: a cylindrical face of radius `inner` and one of radius `inner` plus
/// `thickness`, each with its axis parallel to the edge and no further from
/// the edge than twice the outer radius, and each running the whole edge from
/// one end to the other.
pub(super) fn bend_spans_edge(
    brep: &TopologyRecords<'_>,
    start: Vec3,
    end: Vec3,
    inner: f64,
    thickness: f64,
) -> bool {
    let Some(direction) = unit(sub(end, start)) else {
        return false;
    };
    let length = dot(sub(end, start), direction);
    let reach = 2.0 * (inner + thickness);
    let spans = |radius: f64| {
        brep.geometry().faces.iter().any(|face| {
            let Some(surface) = brep.surfaces(face.surface.as_str()) else {
                return false;
            };
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) =
                &surface.geometry
            else {
                return false;
            };
            let axis = cylinder.frame().axis().as_raw();
            let axis = [axis.x, axis.y, axis.z];
            let origin = cylinder.origin().get();
            let origin = [origin.x, origin.y, origin.z];
            let across = sub(origin, start);
            let off = sub(across, scale(direction, dot(across, direction)));
            (cylinder.radius().get() - radius).abs() <= BEND_TOLERANCE
                && dot(axis, direction).abs() >= 1.0 - PARALLEL_SLACK
                && dot(off, off).sqrt() <= reach
                && span(brep, face, start, direction).is_some_and(|(low, high)| {
                    low.abs() <= BEND_TOLERANCE && (high - length).abs() <= BEND_TOLERANCE
                })
        })
    };
    spans(inner) && spans(inner + thickness)
}

#[cfg(test)]
mod tests;

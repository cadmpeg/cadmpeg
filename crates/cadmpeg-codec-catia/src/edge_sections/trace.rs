// SPDX-License-Identifier: Apache-2.0
//! Display points of an edge from the mesh boundary that its faces share.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{index_from_u32, WorkBudget};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::NonNegativeReal;
use cadmpeg_ir::topology::Sense;

use crate::surface_distance::vertex_rounding;
use crate::surfacic_mesh::{MeshIndex, INCIDENCE_MM, INDEX_CELL_MM};

/// Steps of the walks along the displayed edges for each display point,
/// displayed edge, and triangle.
// resource-cap: MAX_TRACE_STEPS_PER_ITEM = 4
pub(super) const MAX_TRACE_STEPS_PER_ITEM: usize = 512;

/// The interior display points of an edge from its start to its end.
#[derive(Clone)]
pub(super) struct Trace {
    pub(super) interior: Vec<Point3>,
    /// The stated chordal deflection of the mesh.
    pub(super) sag: Option<f64>,
}

/// The outline of the triangles of one face, along the winding of the triangles.
struct Outline {
    next: HashMap<u32, Option<u32>>,
    previous: HashMap<u32, Option<u32>>,
    sag: Option<f64>,
}

/// The outlines of the displayed faces over one set of welded points.
pub(super) struct Outlines {
    points: MeshIndex<'static>,
    faces: HashMap<FaceId, Outline>,
    /// Points that hold a topological vertex.
    corners: HashSet<u32>,
    /// The neighbors of each point along the displayed edges.
    neighbors: HashMap<u32, Vec<u32>>,
    budget: WorkBudget,
}

type Key = [u64; 3];

fn key(point: Point3) -> Key {
    [point.x, point.y, point.z].map(|value| (value + 0.0).to_bits())
}

impl Outlines {
    pub(super) fn new(ir: &CadIr) -> Self {
        let mut points = Vec::new();
        let mut welded = HashMap::<Key, u32>::new();
        let mut faces = HashMap::new();
        let mut neighbors = HashMap::<u32, Vec<u32>>::new();
        let mut items = 0_usize;
        for mesh in &ir.model.tessellations {
            let sag = mesh.chordal_deflection().map(NonNegativeReal::get);
            let index_of = mesh
                .vertices()
                .into_iter()
                .map(|point| {
                    let point = point.get();
                    let next = u32::try_from(points.len()).ok()?;
                    Some(*welded.entry(key(point)).or_insert_with(|| {
                        points.push(point);
                        next
                    }))
                })
                .collect::<Vec<_>>();
            items += index_of.len() + mesh.feature_edges().len() + mesh.triangle_count();
            for segment in mesh.feature_edges() {
                let [Some(a), Some(b)] =
                    segment.map(|end| index_of.get(index_from_u32(end)).copied().flatten())
                else {
                    continue;
                };
                if a != b {
                    neighbors.entry(a).or_default().push(b);
                    neighbors.entry(b).or_default().push(a);
                }
            }
            let triangles = mesh.triangles();
            for group in mesh.triangle_groups() {
                let Some(face) = &group.face else {
                    continue;
                };
                let mut directed = HashSet::new();
                for &ordinal in &group.triangles {
                    let Some(corners) = triangles.get(index_from_u32(ordinal)) else {
                        continue;
                    };
                    let [Some(a), Some(b), Some(c)] = corners
                        .map(|corner| index_of.get(index_from_u32(corner)).copied().flatten())
                    else {
                        continue;
                    };
                    directed.extend([(a, b), (b, c), (c, a)]);
                }
                let mut outline = Outline {
                    next: HashMap::new(),
                    previous: HashMap::new(),
                    sag,
                };
                for &(from, to) in &directed {
                    if from == to || directed.contains(&(to, from)) {
                        continue;
                    }
                    link(&mut outline.next, from, to);
                    link(&mut outline.previous, to, from);
                }
                faces.insert(face.clone(), outline);
            }
        }
        for row in neighbors.values_mut() {
            row.sort_unstable();
            row.dedup();
        }
        let corners = ir
            .geometry
            .points
            .iter()
            .filter_map(|point| welded.get(&key(point.position().get())).copied())
            .collect();
        Self {
            points: MeshIndex::new(points),
            faces,
            corners,
            neighbors,
            budget: WorkBudget::new(items.checked_mul(MAX_TRACE_STEPS_PER_ITEM).unwrap_or(items)),
        }
    }

    /// Whether the walks reached their bound. An edge after it has no trace.
    pub(super) fn exhausted(&self) -> bool {
        self.budget.exhausted()
    }

    fn point(&self, at: u32) -> Point3 {
        self.points.point(index_from_u32(at))
    }

    /// The display points of an edge between `ends` that `face` uses with
    /// `sense`, on the outline that `other` shares.
    ///
    /// The outline runs along the loops of the face. A run against the loop
    /// serves an edge that has none along it.
    pub(super) fn trace(
        &self,
        face: &FaceId,
        sense: Sense,
        other: Option<&FaceId>,
        ends: [Point3; 2],
    ) -> Option<Trace> {
        let outline = self.faces.get(face)?;
        let other = match other {
            Some(other) => Some(self.faces.get(other)?),
            None => None,
        };
        let starts = self.sites(outline, ends[0]);
        let stops = self.sites(outline, ends[1]);
        let (along, against) = match sense {
            Sense::Forward => (&outline.next, &outline.previous),
            Sense::Reversed => (&outline.previous, &outline.next),
        };
        let interior = [along, against]
            .into_iter()
            .find_map(|links| {
                starts
                    .iter()
                    .find_map(|&start| self.run(links, other, start, &stops))
            })
            .or_else(|| self.displayed_edge(&starts, &stops))?;
        (!self.exhausted()).then_some(Trace {
            interior,
            sag: outline.sag,
        })
    }

    /// The outline points within the vertex rounding of `point`, nearest first.
    fn sites(&self, outline: &Outline, point: Point3) -> Vec<u32> {
        let allowance = (INCIDENCE_MM + vertex_rounding(point)).min(INDEX_CELL_MM);
        let mut sites = self
            .points
            .around(point, allowance)
            .take_while(|_| self.budget.charge())
            .filter_map(|site| u32::try_from(site).ok())
            .filter(|site| outline.next.contains_key(site))
            .map(|site| (self.point(site).distance(point), site))
            .filter(|(distance, _)| *distance <= allowance)
            .collect::<Vec<_>>();
        sites.sort_by(|left, right| left.0.total_cmp(&right.0).then(left.1.cmp(&right.1)));
        sites.into_iter().map(|(_, site)| site).collect()
    }

    /// The interior points of the only displayed edge between two vertices.
    fn displayed_edge(&self, starts: &[u32], stops: &[u32]) -> Option<Vec<Point3>> {
        let mut found = None;
        for &start in starts {
            for &first in self.neighbors.get(&start).into_iter().flatten() {
                let Some(interior) = self.displayed_run(start, first, stops) else {
                    continue;
                };
                if found.replace(interior).is_some() {
                    return None;
                }
            }
        }
        found
    }

    fn displayed_run(&self, start: u32, first: u32, stops: &[u32]) -> Option<Vec<Point3>> {
        let mut interior = Vec::new();
        let (mut before, mut at) = (start, first);
        for _ in 0..=self.neighbors.len() {
            if !self.budget.charge_by(1 + stops.len()) {
                return None;
            }
            if stops.contains(&at) {
                return Some(interior);
            }
            let &[a, b] = self.neighbors.get(&at)?.as_slice() else {
                return None;
            };
            if at == start || self.corners.contains(&at) {
                return None;
            }
            interior.push(self.point(at));
            (before, at) = (at, if a == before { b } else { a });
        }
        None
    }

    fn run(
        &self,
        links: &HashMap<u32, Option<u32>>,
        other: Option<&Outline>,
        start: u32,
        stops: &[u32],
    ) -> Option<Vec<Point3>> {
        let mut interior = Vec::new();
        let mut at = start;
        for _ in 0..links.len() {
            if !self.budget.charge_by(1 + stops.len()) {
                return None;
            }
            let next = (*links.get(&at)?)?;
            if other.is_some_and(|other| !other.joins(at, next)) {
                return None;
            }
            if stops.contains(&next) {
                return Some(interior);
            }
            if next == start || self.corners.contains(&next) {
                return None;
            }
            interior.push(self.point(next));
            at = next;
        }
        None
    }
}

impl Outline {
    fn joins(&self, a: u32, b: u32) -> bool {
        [(a, b), (b, a)]
            .iter()
            .any(|(from, to)| self.next.get(from) == Some(&Some(*to)))
    }
}

/// Link `from` to `to`, or to nothing when it already has another target.
fn link(links: &mut HashMap<u32, Option<u32>>, from: u32, to: u32) {
    links
        .entry(from)
        .and_modify(|target| *target = None)
        .or_insert(Some(to));
}

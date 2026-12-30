// SPDX-License-Identifier: Apache-2.0
//! Display points of an edge from the mesh boundary that its faces share.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{index_from_u32, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::NonNegativeReal;
use cadmpeg_ir::topology::Sense;

use crate::mesh_boundary::{Outline, Welded};
use crate::mesh_index::MeshIndex;

// resource-cap: MAX_TRACE_STEPS_PER_ITEM = 4
pub(super) const MAX_TRACE_STEPS_PER_ITEM: usize = 512;

#[derive(Clone)]
pub(super) struct Trace {
    pub(super) interior: Vec<Point3>,
    pub(super) sag: Option<f64>,
}

pub(super) struct Outlines {
    points: MeshIndex<'static>,
    /// The outline of each displayed face, and the sag of its mesh.
    faces: HashMap<FaceId, (Outline, Option<f64>)>,
    corners: HashSet<u32>,
    neighbors: HashMap<u32, Vec<u32>>,
    budget: WorkBudget,
}

fn trace_budget(items: usize) -> Result<usize, CodecError> {
    items
        .checked_mul(MAX_TRACE_STEPS_PER_ITEM)
        .ok_or_else(|| CodecError::malformed("CATIA edge trace work budget overflow"))
}

impl Outlines {
    pub(super) fn new(ir: &CadIr) -> Result<Self, CodecError> {
        let mut welded = Welded::default();
        let mut faces = HashMap::new();
        let mut neighbors = HashMap::<u32, Vec<u32>>::new();
        let mut items = 0_usize;
        for mesh in &ir.model.tessellations {
            let sag = mesh.chordal_deflection().map(NonNegativeReal::get);
            let index_of = mesh
                .vertices()
                .into_iter()
                .map(|point| welded.vertex(point.get()))
                .collect::<Vec<_>>();
            items = items
                .checked_add(index_of.len())
                .and_then(|n| n.checked_add(mesh.feature_edges().len()))
                .and_then(|n| n.checked_add(mesh.triangle_count()))
                .ok_or_else(|| CodecError::malformed("CATIA edge trace item count overflow"))?;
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
                let vertex = |corner| index_of.get(index_from_u32(corner)).copied().flatten();
                let shown = group.triangles.iter().filter_map(|&ordinal| {
                    let [a, b, c] = *triangles.get(index_from_u32(ordinal))?;
                    Some([vertex(a)?, vertex(b)?, vertex(c)?])
                });
                let outline = Outline::new(&shown.collect::<Vec<_>>());
                faces.insert(face.clone(), (outline, sag));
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
            .filter_map(|point| welded.find(point.position().get()))
            .collect();
        Ok(Self {
            points: welded.into_index(),
            faces,
            corners,
            neighbors,
            budget: WorkBudget::new(trace_budget(items)?),
        })
    }

    pub(super) fn exhausted(&self) -> bool {
        self.budget.exhausted()
    }

    fn point(&self, at: u32) -> Point3 {
        self.points.point(index_from_u32(at))
    }

    pub(super) fn trace(
        &self,
        face: &FaceId,
        sense: Sense,
        other: Option<&FaceId>,
        ends: [Point3; 2],
    ) -> Option<Trace> {
        let (outline, sag) = self.faces.get(face)?;
        let other = match other {
            Some(other) => Some(&self.faces.get(other)?.0),
            None => None,
        };
        let [starts, stops] =
            ends.map(|end| outline.sites(&self.points, end, || self.budget.charge()));
        let forward = sense == Sense::Forward;
        let interior = [forward, !forward]
            .into_iter()
            .find_map(|along| {
                starts.iter().find_map(|&start| {
                    let mut runs = outline
                        .walks(start, along)
                        .filter_map(|walk| self.run(walk, other, start, &stops));
                    runs.next().filter(|_| runs.next().is_none())
                })
            })
            .or_else(|| self.displayed_edge(&starts, &stops))?;
        (!self.exhausted()).then_some(Trace {
            interior,
            sag: *sag,
        })
    }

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
            let Some(cost) = stops.len().checked_add(1) else {
                self.budget.exhaust();
                return None;
            };
            if !self.budget.charge_by(cost) {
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
        walk: impl Iterator<Item = u32>,
        other: Option<&Outline>,
        start: u32,
        stops: &[u32],
    ) -> Option<Vec<Point3>> {
        let mut interior = Vec::new();
        let mut at = start;
        for next in walk {
            let Some(cost) = stops.len().checked_add(1) else {
                self.budget.exhaust();
                return None;
            };
            if !self.budget.charge_by(cost) {
                return None;
            }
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

#[cfg(test)]
mod tests {
    use super::{trace_budget, MAX_TRACE_STEPS_PER_ITEM};

    #[test]
    fn trace_budget_rejects_overflow_instead_of_clamping() {
        assert_eq!(trace_budget(3).expect("fits"), 3 * MAX_TRACE_STEPS_PER_ITEM);
        assert!(trace_budget(usize::MAX / MAX_TRACE_STEPS_PER_ITEM + 1).is_err());
    }
}

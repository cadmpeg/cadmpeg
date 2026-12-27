// SPDX-License-Identifier: Apache-2.0
//! Tolerances that reach from each vertex and edge to the curves and surfaces
//! that meet there.
//!
//! Open CASCADE takes a wire for open, or for one that crosses itself, where a
//! vertex or an edge lies farther from its face than its tolerance. A source
//! can hold such a gap without a tolerance for it.

use std::borrow::Cow;
use std::collections::BTreeMap;

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::curve_point_solved;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::CadIr;

/// The widest gap in millimeters that is a tolerance and no other place.
// resource-cap: MAX_GAP_MM = N
pub(super) const MAX_GAP_MM: f64 = 1e-2;
/// The tolerance as a multiple of the gap that it covers.
const COVER: f64 = 1.1;
/// The parts of an edge between the points that are measured.
const PARTS: u32 = 32;

/// The widest gap at each record of an arena, by the place of the record.
#[derive(Default)]
struct Gaps<'a>(BTreeMap<&'a str, f64>);

impl<'a> Gaps<'a> {
    fn add(&mut self, id: &'a str, gap: f64) {
        if gap <= MAX_GAP_MM {
            self.cover(id, gap);
        }
    }

    fn cover(&mut self, id: &'a str, gap: f64) {
        let widest = self.0.entry(id).or_insert(0.0);
        *widest = widest.max(gap);
    }

    /// The tolerance wider than `stated`, with `linear` as the room for the
    /// image of an edge on its surface.
    fn wider(
        &self,
        id: &str,
        stated: PositiveLength,
        linear: PositiveLength,
    ) -> Option<PositiveLength> {
        let gap = self.0.get(id).filter(|gap| **gap > linear.get() / 2.0)?;
        let wider = COVER.mul_add(*gap, linear.get());
        PositiveLength::new(wider).filter(|wider| wider.get() > stated.get())
    }
}

/// The new tolerances of the vertices and of the edges of `ir`, by their place
/// in the arena.
pub(super) struct Reached {
    vertices: Vec<(usize, PositiveLength)>,
    edges: Vec<(usize, PositiveLength)>,
}

impl Reached {
    pub(super) fn of(
        admission: EvaluationAdmission<'_, '_>,
        ir: &CadIr,
    ) -> Result<Self, ResourceLimit> {
        let index = ModelIndex::new_model_only(ir);
        let mut points = BTreeMap::new();
        let (mut vertices, mut edges) = (Gaps::default(), Gaps::default());
        for edge in &ir.geometry.edges {
            let curve = edge
                .curve()
                .and_then(|id| index.curves(id.as_str(), StandardIndex));
            let (Some(geometry), Some(range)) = (
                curve.and_then(|curve| curve.geometry.solved()),
                edge.param_range(),
            ) else {
                continue;
            };
            let [start, end] = range.get();
            let mut along = Vec::new();
            for part in 0..=PARTS {
                let at = (end - start).mul_add(f64::from(part) / f64::from(PARTS), start);
                let point = curve_point_solved(admission, geometry, at);
                along.extend(finite_or_refusal(point)?.map(|point| point.get()));
            }
            if let (Some(ends), Some(&first), Some(&last)) =
                (&edge.ends, along.first(), along.last())
            {
                for (vertex, reached) in [(&ends.start, first), (&ends.end, last)] {
                    if let Some((position, _)) = index.vertex_position(vertex.as_str()) {
                        vertices.add(vertex.as_str(), position.distance(reached));
                    }
                }
            }
            points.insert(edge.id.as_str(), along);
        }
        for coedge in &ir.geometry.coedges {
            let surface = index
                .loops(coedge.owner_loop.as_str(), StandardIndex)
                .and_then(|ring| index.faces(ring.face.as_str(), StandardIndex))
                .and_then(|face| index.surfaces(face.surface.as_str(), StandardIndex))
                .and_then(|surface| surface.geometry.solved());
            let (Some(surface), Some(edge)) =
                (surface, index.edges(coedge.edge.as_str(), StandardIndex))
            else {
                continue;
            };
            let gap = |point: &Point3| surface.signed_distance(*point).map(f64::abs);
            let along = points.get(edge.id.as_str()).into_iter().flatten();
            for gap in along.filter_map(gap) {
                edges.add(edge.id.as_str(), gap);
            }
            for vertex in edge.ends.iter().flat_map(|ends| [&ends.start, &ends.end]) {
                let position = index.vertex_position(vertex.as_str());
                if let Some(gap) = position.and_then(|(position, _)| gap(position)) {
                    vertices.add(vertex.as_str(), gap);
                }
            }
        }
        let linear = ir.tolerances.linear;
        let mut wider_edges = Vec::new();
        for (at, edge) in ir.geometry.edges.iter().enumerate() {
            let stated = edge.tolerance.unwrap_or(linear);
            let wider = edges.wider(edge.id.as_str(), stated, linear);
            wider_edges.extend(wider.map(|wider| (at, wider)));
            // The tolerance of a vertex is no less than that of its edges.
            for vertex in edge.ends.iter().flat_map(|ends| [&ends.start, &ends.end]) {
                if let Some(wider) = wider {
                    vertices.cover(vertex.as_str(), wider.get());
                }
            }
        }
        let wider_vertices = (ir.geometry.vertices.iter().enumerate())
            .filter_map(|(at, vertex)| {
                let stated = vertex.tolerance.unwrap_or(linear);
                Some((at, vertices.wider(vertex.id.as_str(), stated, linear)?))
            })
            .collect();
        Ok(Self {
            vertices: wider_vertices,
            edges: wider_edges,
        })
    }

    pub(super) fn state(self, ir: &mut Cow<'_, CadIr>) {
        if self.vertices.is_empty() && self.edges.is_empty() {
            return;
        }
        let ir = ir.to_mut();
        for (at, tolerance) in self.vertices {
            ir.geometry.vertices[at].tolerance = Some(tolerance);
        }
        for (at, tolerance) in self.edges {
            ir.geometry.edges[at].tolerance = Some(tolerance);
        }
    }
}

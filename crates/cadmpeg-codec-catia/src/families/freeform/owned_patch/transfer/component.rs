// SPDX-License-Identifier: Apache-2.0
//! Patches that share edges, with the agreement of their common boundaries.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Point3;

use super::super::{curve_point, Patch, Use, GAP_MM};
use super::matches_edge;
use super::shell_nesting::closed_shell_volume;

pub(super) struct Component<'p> {
    pub(super) patches: Vec<&'p Patch>,
    pub(super) vertices: BTreeMap<usize, Point3>,
    /// The largest distance of a curve end from each vertex.
    pub(super) vertex_gaps: BTreeMap<usize, f64>,
    /// The faces and sides on each edge.
    pub(super) edges: BTreeMap<usize, Vec<(usize, &'p Use)>>,
    /// By face and edge, whether the curve of the side runs as that of the edge.
    pub(super) orders: BTreeMap<(usize, usize), bool>,
    /// The signed volume of a closed shell that encloses space.
    pub(super) volume: Option<f64>,
}

impl<'p> Component<'p> {
    /// `None` where the patches disagree on a vertex or an edge.
    pub(super) fn read(patches: Vec<&'p Patch>) -> Result<Option<Self>, CodecError> {
        let mut vertices = BTreeMap::new();
        let mut vertex_gaps = BTreeMap::<usize, f64>::new();
        let mut edges = BTreeMap::<usize, Vec<(usize, &Use)>>::new();
        let mut orders = BTreeMap::new();
        for &patch in &patches {
            for side in &patch.sides {
                let parameters = side.curve.full_knot_endpoints();
                for (&(vertex, point), parameter) in side.vertices.iter().zip(parameters) {
                    let representative = vertices.entry(vertex).or_insert(point);
                    if point.distance(*representative) > GAP_MM {
                        return Ok(None);
                    }
                    let Some(on_curve) = curve_point(&side.curve, parameter) else {
                        return Ok(None);
                    };
                    let mut gap = representative.distance(on_curve);
                    // A native parameter map may separate the surface endpoint from
                    // the space curve. Record both distances to the same vertex.
                    if side.lift_error_mm > GAP_MM && side.inferred_accuracy.is_some() {
                        let Some(lifted) = super::super::edge_alignment::lifted_endpoint(
                            side,
                            &patch.surface,
                            parameter,
                        ) else {
                            return Ok(None);
                        };
                        gap = gap.max(representative.distance(lifted));
                    }
                    vertex_gaps
                        .entry(vertex)
                        .and_modify(|old| *old = old.max(gap))
                        .or_insert(gap);
                }
                let uses = edges.entry(side.edge).or_default();
                let same = match uses.as_slice() {
                    [] => true,
                    [(_, first)] => {
                        let Some(same) = matches_edge(first, side) else {
                            return Ok(None);
                        };
                        same
                    }
                    _ => return Ok(None),
                };
                orders.insert((patch.face, side.edge), same);
                uses.push((patch.face, side));
            }
        }
        let manifold_closed = !edges.is_empty()
            && edges.values().all(|uses| {
                if let [(face_a, side_a), (face_b, side_b)] = uses.as_slice() {
                    (side_a.forward == orders[&(*face_a, side_a.edge)])
                        != (side_b.forward == orders[&(*face_b, side_b.edge)])
                } else {
                    false
                }
            });
        let volume = if manifold_closed {
            closed_shell_volume(&patches)?
        } else {
            None
        };
        Ok(Some(Self {
            patches,
            vertices,
            vertex_gaps,
            edges,
            orders,
            volume,
        }))
    }
}

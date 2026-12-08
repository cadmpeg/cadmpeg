// SPDX-License-Identifier: Apache-2.0
//! The groups of the faces of a written shell that shared edges or vertices
//! join.

use std::collections::BTreeMap;

use cadmpeg_ir::topology::{Face, FaceBoundary, LoopBoundary};
use cadmpeg_ir::CadIr;

/// An edge or a vertex that a face uses.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Incidence<'ir> {
    Edge(&'ir str),
    Vertex(&'ir str),
}

/// Union-find over the positions of the faces of one shell.
struct Groups<'ir> {
    parents: Vec<usize>,
    first: BTreeMap<Incidence<'ir>, usize>,
}

impl<'ir> Groups<'ir> {
    fn root(&mut self, mut node: usize) -> usize {
        while self.parents[node] != node {
            self.parents[node] = self.parents[self.parents[node]];
            node = self.parents[node];
        }
        node
    }

    fn join(&mut self, incidence: Incidence<'ir>, face: usize) {
        let first = *self.first.entry(incidence).or_insert(face);
        let (first, current) = (self.root(first), self.root(face));
        if first != current {
            self.parents[current] = first;
        }
    }
}

/// `faces` in the groups that the edges and vertices they share join, each
/// group in the order of `faces`, and the groups in the order of their first
/// face. Fewer than two faces, or a face that states no boundary, are one
/// group.
pub(super) fn joined_groups<'a>(ir: &CadIr, faces: &[&'a Face]) -> Vec<Vec<&'a Face>> {
    if faces.len() < 2
        || faces
            .iter()
            .any(|face| face.loops.boundary().is_none_or(FaceBoundary::is_empty))
    {
        return vec![faces.to_vec()];
    }
    let positions: BTreeMap<&str, usize> = faces
        .iter()
        .enumerate()
        .map(|(position, face)| (face.id.as_str(), position))
        .collect();
    let loop_faces: BTreeMap<&str, usize> = ir
        .geometry
        .loops
        .iter()
        .filter_map(|loop_| {
            positions
                .get(loop_.face.as_str())
                .map(|position| (loop_.id.as_str(), *position))
        })
        .collect();
    let edges: BTreeMap<&str, _> = ir
        .geometry
        .edges
        .iter()
        .map(|edge| (edge.id.as_str(), edge))
        .collect();
    let mut groups = Groups {
        parents: (0..faces.len()).collect(),
        first: BTreeMap::new(),
    };
    for coedge in &ir.geometry.coedges {
        let Some(&face) = loop_faces.get(coedge.owner_loop.as_str()) else {
            continue;
        };
        groups.join(Incidence::Edge(coedge.edge.as_str()), face);
        if let Some(edge) = edges.get(coedge.edge.as_str()) {
            for vertex in edge.vertices() {
                groups.join(Incidence::Vertex(vertex.as_str()), face);
            }
        }
    }
    for loop_ in &ir.geometry.loops {
        let Some(&face) = loop_faces.get(loop_.id.as_str()) else {
            continue;
        };
        match &loop_.boundary {
            LoopBoundary::Vertex { vertex, .. } => {
                groups.join(Incidence::Vertex(vertex.as_str()), face);
            }
            LoopBoundary::Ring(ring) => {
                for use_ in ring.vertex_uses() {
                    groups.join(Incidence::Vertex(use_.vertex.as_str()), face);
                }
            }
        }
    }
    let mut ordered: Vec<(usize, Vec<&'a Face>)> = Vec::new();
    for (position, face) in faces.iter().enumerate() {
        let root = groups.root(position);
        match ordered.iter_mut().find(|(group, _)| *group == root) {
            Some((_, members)) => members.push(face),
            None => ordered.push((root, vec![face])),
        }
    }
    ordered.into_iter().map(|(_, members)| members).collect()
}

#[cfg(test)]
mod tests;

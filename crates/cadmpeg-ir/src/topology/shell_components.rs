// SPDX-License-Identifier: Apache-2.0
//! The connected groups of the faces of a shell.

use std::collections::HashMap;

use super::{Coedge, Edge, Face, Loop, Region, RegionUnstated, Shell};
use crate::disjoint_set;
use crate::ids::ShellId;
use crate::index::FastBuildHasher;

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;

/// What two faces of one shell share where they connect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    /// An edge.
    Edge,
    /// An edge or a vertex, the connection that every shell of a document has.
    EdgeOrVertex,
}

#[derive(PartialEq, Eq, Hash)]
enum Shared<'a> {
    Edge(&'a str),
    Vertex(&'a str),
}

/// The connected group of each face of `faces`. A group holds faces of one
/// shell, and the groups are numbered in the order of their first faces.
pub fn connected_faces(
    faces: &[Face],
    loops: &[Loop],
    coedges: &[Coedge],
    edges: &[Edge],
    join: Join,
) -> Vec<usize> {
    let shells = disjoint_set::labels(
        faces.len(),
        faces
            .iter()
            .enumerate()
            .map(|(position, face)| (position, face.shell.as_str())),
    );
    let faces: FastMap<&str, usize> = faces
        .iter()
        .enumerate()
        .map(|(position, face)| (face.id.as_str(), position))
        .collect();
    let loop_faces: FastMap<&str, usize> = loops
        .iter()
        .filter_map(|loop_| Some((loop_.id.as_str(), *faces.get(loop_.face.as_str())?)))
        .collect();
    let (edges, vertex_loops) = match join {
        Join::Edge => (FastMap::default(), &[][..]),
        Join::EdgeOrVertex => (
            edges
                .iter()
                .map(|edge| (edge.id.as_str(), edge))
                .collect::<FastMap<&str, &Edge>>(),
            loops,
        ),
    };
    let at_edges = coedges
        .iter()
        .filter_map(|coedge| Some((*loop_faces.get(coedge.owner_loop.as_str())?, &coedge.edge)))
        .flat_map(|(face, edge)| {
            let ends = edges
                .get(edge.as_str())
                .into_iter()
                .flat_map(|edge| edge.vertices());
            std::iter::once(Shared::Edge(edge.as_str()))
                .chain(ends.map(|vertex| Shared::Vertex(vertex.as_str())))
                .map(move |shared| (face, shared))
        });
    let at_vertices = vertex_loops
        .iter()
        .filter_map(|loop_| Some((*faces.get(loop_.face.as_str())?, loop_)))
        .flat_map(|(face, loop_)| {
            loop_
                .vertices()
                .map(move |vertex| (face, Shared::Vertex(vertex.as_str())))
        });
    disjoint_set::labels(
        shells.len(),
        at_edges
            .chain(at_vertices)
            .map(|(face, shared)| (face, (shells[face], shared))),
    )
}

/// The records of a model that a split of its shells reads and writes.
pub struct ShellArenas<'a> {
    /// The faces. A face of a later group moves to its new shell.
    pub faces: &'a mut [Face],
    /// The loops of the faces.
    pub loops: &'a [Loop],
    /// The coedges of the loops.
    pub coedges: &'a [Coedge],
    /// The edges of the coedges.
    pub edges: &'a [Edge],
    /// The shells. Each new shell comes after the shells of the model.
    pub shells: &'a mut Vec<Shell>,
    /// The regions. A region lists each new shell after the shell it comes from.
    pub regions: &'a mut [Region],
}

impl ShellArenas<'_> {
    /// Splits each shell for which `splits` holds into its connected groups of
    /// faces, `join` being what connects two of them. The group of the first
    /// face keeps the shell with its wire edges and free vertices. Each later
    /// group gets a new shell in the same region, with the identity that `id`
    /// gives for the shell it comes from, the ordinal of the group from 1, and
    /// the position of its first face.
    pub fn split_shells(
        self,
        join: Join,
        splits: impl Fn(&Shell) -> bool,
        mut id: impl FnMut(&ShellId, usize, usize) -> ShellId,
    ) {
        let split: FastMap<&str, usize> = self
            .shells
            .iter()
            .enumerate()
            .filter(|(_, shell)| splits(shell))
            .map(|(position, shell)| (shell.id.as_str(), position))
            .collect();
        if split.is_empty() {
            return;
        }
        let groups = connected_faces(self.faces, self.loops, self.coedges, self.edges, join);
        let mut first_group = vec![None; self.shells.len()];
        let mut shell_of: Vec<Option<ShellId>> = vec![None; self.faces.len()];
        let mut added: Vec<Vec<ShellId>> = vec![Vec::new(); self.shells.len()];
        for (position, face) in self.faces.iter_mut().enumerate() {
            let Some(&shell) = split.get(face.shell.as_str()) else {
                continue;
            };
            let group = groups[position];
            if *first_group[shell].get_or_insert(group) == group {
                continue;
            }
            let new = shell_of[group].get_or_insert_with(|| {
                let new = id(&face.shell, added[shell].len() + 1, position);
                added[shell].push(new.clone());
                new
            });
            face.shell = new.clone();
        }
        let mut later: FastMap<ShellId, Vec<ShellId>> = FastMap::default();
        for (position, added) in added.into_iter().enumerate() {
            if added.is_empty() {
                continue;
            }
            let Shell { id, region, .. } = &self.shells[position];
            let (id, region) = (id.clone(), region.clone());
            self.shells.extend(
                added
                    .iter()
                    .map(|added| Shell::new(added.clone(), region.clone())),
            );
            later.insert(id, added);
        }
        for region in self.regions {
            list_after(&mut region.shells, &mut later);
            match &mut region.unstated {
                Some(
                    RegionUnstated::Exterior { voids: listed }
                    | RegionUnstated::Unclassified { shells: listed },
                ) => list_after(listed, &mut later),
                Some(RegionUnstated::Voids) | None => {}
            }
        }
    }
}

/// Lists after each shell of `listed` the shells that `later` holds for it.
fn list_after(listed: &mut Vec<ShellId>, later: &mut FastMap<ShellId, Vec<ShellId>>) {
    if !listed.iter().any(|shell| later.contains_key(shell)) {
        return;
    }
    *listed = std::mem::take(listed)
        .into_iter()
        .flat_map(|shell| {
            let added = later.remove(&shell).unwrap_or_default();
            std::iter::once(shell).chain(added)
        })
        .collect();
}

#[cfg(test)]
mod tests;

// SPDX-License-Identifier: Apache-2.0
//! The body of loose edges and vertices, which no face uses.

use std::collections::{HashMap, HashSet};

use super::{Body, BodyKind, Region, Shell, ShellMember};
use crate::document::Topology;
use crate::ids::{BodyId, EdgeId, RegionId, ShellId, VertexId};
use crate::index::FastBuildHasher;

/// The identities of the records that own the members of one wire body.
#[derive(Debug, Clone)]
pub struct WireBodyIds {
    /// The body.
    pub body: BodyId,
    /// Its only region.
    pub region: RegionId,
    /// The only shell of that region.
    pub shell: ShellId,
}

impl Topology {
    /// Adds the [`BodyKind::Wire`] body that holds the loose `edges` and
    /// `vertices`, with one region and one shell, and returns the body for
    /// its display fields. Without a member it adds nothing.
    pub fn push_wire_body(
        &mut self,
        ids: WireBodyIds,
        edges: Vec<EdgeId>,
        vertices: Vec<VertexId>,
    ) -> Option<&mut Body> {
        if edges.is_empty() && vertices.is_empty() {
            return None;
        }
        self.shells.push(Shell::with_members(
            ids.shell.clone(),
            ids.region.clone(),
            edges,
            vertices,
        ));
        self.regions
            .push(Region::new(ids.region, ids.body.clone(), vec![ids.shell]));
        self.bodies.push(Body {
            id: ids.body,
            kind: BodyKind::Wire,
            transform: None,
            name: None,
            color: None,
            visible: None,
            unstated: None,
        });
        self.bodies.last_mut()
    }

    /// The wire bodies that hold free vertices and no edge.
    #[must_use]
    pub fn point_bodies(&self) -> HashSet<&BodyId, FastBuildHasher> {
        let wires: HashSet<&BodyId, FastBuildHasher> = self
            .bodies
            .iter()
            .filter(|body| body.kind == BodyKind::Wire)
            .map(|body| &body.id)
            .collect();
        let bodies: HashMap<&RegionId, &BodyId, FastBuildHasher> = self
            .regions
            .iter()
            .filter(|region| wires.contains(&region.body))
            .map(|region| (&region.id, &region.body))
            .collect();
        let mut points = HashSet::default();
        let mut others = HashSet::<_, FastBuildHasher>::default();
        for shell in &self.shells {
            let Some(&body) = bodies.get(&shell.region) else {
                continue;
            };
            for member in &shell.members {
                match member {
                    ShellMember::FreeVertex { .. } => points.insert(body),
                    ShellMember::WireEdge { .. } | ShellMember::Subd { .. } => others.insert(body),
                };
            }
        }
        points.retain(|body| !others.contains(body));
        points
    }
}

#[cfg(test)]
mod tests {
    use super::{BodyKind, WireBodyIds};
    use crate::document::Topology;
    use crate::ids::{BodyId, EdgeId, RegionId, ShellId, VertexId};

    fn ids(name: &str) -> WireBodyIds {
        WireBodyIds {
            body: BodyId::mint(format!("test:wire:body#{name}")).expect("an id"),
            region: RegionId::mint(format!("test:wire:region#{name}")).expect("an id"),
            shell: ShellId::mint(format!("test:wire:shell#{name}")).expect("an id"),
        }
    }

    #[test]
    fn a_body_of_points_alone_is_a_wire_body() {
        let mut topology = Topology::default();
        let vertex = VertexId::mint("test:wire:vertex#a").expect("an id");
        let edge = EdgeId::mint("test:wire:edge#a").expect("an id");
        let body = topology
            .push_wire_body(ids("points"), Vec::new(), vec![vertex.clone()])
            .expect("a member");
        assert_eq!(body.kind, BodyKind::Wire);
        topology.push_wire_body(ids("both"), vec![edge.clone()], vec![vertex]);
        topology.push_wire_body(ids("edges"), vec![edge], Vec::new());
        assert!(topology
            .push_wire_body(ids("none"), Vec::new(), Vec::new())
            .is_none());
        assert_eq!(topology.bodies.len(), 3);
        assert_eq!(topology.regions.len(), 3);
        assert_eq!(topology.shells.len(), 3);
        assert!(topology
            .point_bodies()
            .into_iter()
            .eq([&ids("points").body]));
    }
}

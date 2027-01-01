// SPDX-License-Identifier: Apache-2.0
//! The bodies that hold shells, faces, edges, and vertices.

use std::collections::{HashMap, HashSet};

use super::{Coedge, Edge, Face, Loop, Region, Shell};
use crate::identity_hash::FastBuildHasher;
use crate::ids::{BodyId, CurveId, EdgeId, FaceId, LoopId, RegionId, ShellId, SurfaceId};

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
type FastSet<T> = HashSet<T, FastBuildHasher>;

/// The body that holds each shell: the parent of its region. Where two regions
/// or two shells have one identity, the last counts, as in
/// [`TopologyRecords`](crate::index::records::TopologyRecords). The body can
/// lack a record of its own.
#[derive(Debug, Clone, Default)]
pub struct BodyOwners<'a> {
    pub(crate) regions: FastMap<&'a str, &'a BodyId>,
    pub(crate) shells: FastMap<&'a str, &'a RegionId>,
}

impl<'a> BodyOwners<'a> {
    /// Indexes `shells` by the bodies of `regions`.
    #[must_use]
    pub fn new(regions: &'a [Region], shells: &'a [Shell]) -> Self {
        Self::from_refs(regions, shells)
    }

    /// Indexes borrowed `shells` by the bodies of borrowed `regions`
    /// (last-record-wins).
    #[must_use]
    pub fn from_refs(
        regions: impl IntoIterator<Item = &'a Region>,
        shells: impl IntoIterator<Item = &'a Shell>,
    ) -> Self {
        let regions = regions.into_iter();
        let shells = shells.into_iter();
        Self {
            regions: regions.map(|at| (at.id.as_str(), &at.body)).collect(),
            shells: shells.map(|at| (at.id.as_str(), &at.region)).collect(),
        }
    }

    /// The body that holds `region`.
    #[must_use]
    pub fn body_of_region(&self, region: &RegionId) -> Option<&'a BodyId> {
        self.regions.get(region.as_str()).copied()
    }

    /// The body that holds `shell`.
    #[must_use]
    pub fn of_shell(&self, shell: &ShellId) -> Option<&'a BodyId> {
        let region = self.shells.get(shell.as_str())?;
        self.body_of_region(region)
    }

    /// The body that holds `face`.
    #[must_use]
    pub fn of_face(&self, face: &Face) -> Option<&'a BodyId> {
        self.of_shell(&face.shell)
    }

    /// The body that holds each of `faces`, by the identity of the face. A
    /// face that no body holds is left out.
    #[must_use]
    pub fn of_faces<'f>(
        &self,
        faces: &'f [Face],
    ) -> HashMap<&'f FaceId, &'a BodyId, FastBuildHasher> {
        faces
            .iter()
            .filter_map(|face| Some((&face.id, self.of_face(face)?)))
            .collect()
    }
}

/// What `faces` gives for the face of each of `loops`, such as its body or its
/// surface. A loop of any other face is left out.
#[must_use]
pub fn loops_from_faces<'l, T: Copy>(
    faces: &HashMap<&FaceId, T, FastBuildHasher>,
    loops: &'l [Loop],
) -> HashMap<&'l LoopId, T, FastBuildHasher> {
    loops
        .iter()
        .filter_map(|ring| Some((&ring.id, *faces.get(&ring.face)?)))
        .collect()
}

/// The surface of the face of each of `loops`. A loop of no face in `faces` is
/// left out.
#[must_use]
pub fn surfaces_of_loops<'a>(
    faces: &'a [Face],
    loops: &'a [Loop],
) -> HashMap<&'a LoopId, &'a SurfaceId, FastBuildHasher> {
    let surfaces = faces
        .iter()
        .map(|face| (&face.id, &face.surface))
        .collect::<FastMap<_, _>>();
    loops_from_faces(&surfaces, loops)
}

/// The curve of each edge that has one.
#[must_use]
pub fn curves_of_edges(edges: &[Edge]) -> HashMap<&EdgeId, &CurveId, FastBuildHasher> {
    edges
        .iter()
        .filter_map(|edge| Some((&edge.id, edge.curve()?)))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Level {
    Body,
    Region,
    Shell,
    Face,
    Loop,
    Edge,
    Vertex,
    Subd,
}

type OwnerKey<'a> = (Level, &'a str);

/// The bodies that hold each face, edge, vertex, and subdivision surface of
/// one or more topologies, the first owner that names the record first: a shell
/// before a loop, and a loop before an edge. A record that names a missing
/// owner leads to no body, and hides no body that another owner leads to. Where
/// two regions, shells, faces, or loops of one topology have one identity, the
/// last counts.
#[derive(Debug, Default)]
pub struct EntityOwners<'a> {
    pub(crate) parents: FastMap<OwnerKey<'a>, Vec<OwnerKey<'a>>>,
}

impl<'a> EntityOwners<'a> {
    /// The owners that these records state.
    #[must_use]
    pub fn from_refs(
        regions: impl IntoIterator<Item = &'a Region>,
        shells: impl IntoIterator<Item = &'a Shell>,
        faces: impl IntoIterator<Item = &'a Face>,
        loops: impl IntoIterator<Item = &'a Loop>,
        coedges: impl IntoIterator<Item = &'a Coedge>,
        edges: impl IntoIterator<Item = &'a Edge>,
    ) -> Self {
        let mut owners = Self::default();
        owners.record_refs(regions, shells, faces, loops, coedges, edges);
        owners
    }

    fn state_only(&mut self, child: OwnerKey<'a>, parent: OwnerKey<'a>) {
        self.parents.insert(child, vec![parent]);
    }

    pub(crate) fn state(&mut self, child: OwnerKey<'a>, parent: OwnerKey<'a>) {
        let parents = self.parents.entry(child).or_default();
        if !parents.contains(&parent) {
            parents.push(parent);
        }
    }

    fn record_refs(
        &mut self,
        regions: impl IntoIterator<Item = &'a Region>,
        shells: impl IntoIterator<Item = &'a Shell>,
        faces: impl IntoIterator<Item = &'a Face>,
        loops: impl IntoIterator<Item = &'a Loop>,
        coedges: impl IntoIterator<Item = &'a Coedge>,
        edges: impl IntoIterator<Item = &'a Edge>,
    ) {
        for region in regions {
            self.state_only(
                (Level::Region, region.id.as_str()),
                (Level::Body, region.body.as_str()),
            );
        }
        for shell in shells {
            let owner = (Level::Shell, shell.id.as_str());
            self.state_only(owner, (Level::Region, shell.region.as_str()));
            for edge in shell.wire_edges() {
                self.state((Level::Edge, edge.as_str()), owner);
            }
            for vertex in shell.free_vertices() {
                self.state((Level::Vertex, vertex.as_str()), owner);
            }
            for subd in shell.subds() {
                self.state((Level::Subd, subd.as_str()), owner);
            }
        }
        for face in faces {
            self.state_only(
                (Level::Face, face.id.as_str()),
                (Level::Shell, face.shell.as_str()),
            );
        }
        for ring in loops {
            let owner = (Level::Loop, ring.id.as_str());
            self.state_only(owner, (Level::Face, ring.face.as_str()));
            for vertex in ring.vertices() {
                self.state((Level::Vertex, vertex.as_str()), owner);
            }
        }
        for coedge in coedges {
            self.state(
                (Level::Edge, coedge.edge.as_str()),
                (Level::Loop, coedge.owner_loop.as_str()),
            );
        }
        for edge in edges {
            for vertex in edge.vertices() {
                self.state(
                    (Level::Vertex, vertex.as_str()),
                    (Level::Edge, edge.id.as_str()),
                );
            }
        }
    }

    /// The bodies that hold the face `id`.
    #[must_use]
    pub fn of_face(&self, id: &str) -> Vec<&'a str> {
        self.bodies((Level::Face, id))
    }

    /// The bodies that hold the edge `id`.
    #[must_use]
    pub fn of_edge(&self, id: &str) -> Vec<&'a str> {
        self.bodies((Level::Edge, id))
    }

    /// The bodies that hold the vertex `id`.
    #[must_use]
    pub fn of_vertex(&self, id: &str) -> Vec<&'a str> {
        self.bodies((Level::Vertex, id))
    }

    /// The bodies that hold the subdivision surface `id`.
    #[must_use]
    pub fn of_subd(&self, id: &str) -> Vec<&'a str> {
        self.bodies((Level::Subd, id))
    }

    fn bodies(&self, record: OwnerKey<'_>) -> Vec<&'a str> {
        let mut seen = FastSet::default();
        let owners = |record| self.parents.get(&record).into_iter().flatten().rev();
        let mut open: Vec<OwnerKey<'a>> = owners(record).copied().collect();
        let mut bodies = Vec::new();
        while let Some(record) = open.pop() {
            if !seen.insert(record) {
                continue;
            }
            if record.0 == Level::Body {
                bodies.push(record.1);
            } else {
                open.extend(owners(record));
            }
        }
        bodies
    }
}

// SPDX-License-Identifier: Apache-2.0
//! The bodies that hold shells, faces, edges, and vertices.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::unique_keys;

use super::{Coedge, Edge, Face, Loop, Region, Shell};
use crate::document::Topology;
use crate::identity_hash::FastBuildHasher;
use crate::ids::{BodyId, EdgeId, FaceId, LoopId, RegionId, ShellId};

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
type FastSet<T> = HashSet<T, FastBuildHasher>;

/// The records whose identity no other record of `items` has.
fn once<'a, T>(items: &'a [T], id: impl Fn(&'a T) -> &'a str) -> Vec<&'a T> {
    let once = unique_keys(items.iter().map(&id));
    items
        .iter()
        .filter(|item| once.contains(id(item)))
        .collect()
}

/// The regions that [`once`] keeps and that name a body that it keeps.
fn regions_of_bodies(geometry: &Topology) -> Vec<&Region> {
    let bodies = once(&geometry.bodies, |body| body.id.as_str());
    let bodies: FastSet<_> = bodies.into_iter().map(|body| &body.id).collect();
    let mut regions = once(&geometry.regions, |region| region.id.as_str());
    regions.retain(|region| bodies.contains(&region.body));
    regions
}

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

    /// The bodies of the shells of a topology that is not validated: a body, a
    /// region, or a shell counts only where no other has its identity, the body
    /// has a record, and the region lists the shell once.
    #[must_use]
    pub fn strict(geometry: &'a Topology) -> Self {
        let regions = regions_of_bodies(geometry);
        let by_id: FastMap<_, _> = regions.iter().map(|region| (&region.id, *region)).collect();
        let mut shells = once(&geometry.shells, |shell| shell.id.as_str());
        shells.retain(|shell| {
            by_id.get(&shell.region).is_some_and(|region| {
                region.stated_shells().filter(|id| **id == shell.id).count() == 1
            })
        });
        Self::from_refs(regions, shells)
    }

    /// The body that holds `shell`.
    #[must_use]
    pub fn of_shell(&self, shell: &ShellId) -> Option<&'a BodyId> {
        let region = self.shells.get(shell.as_str())?;
        self.regions.get(region.as_str()).copied()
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

/// What `faces` gives for the face of each of `loops`: the body that holds the
/// loop where it is [`BodyOwners::of_faces`]. A loop of any other face is left
/// out.
#[must_use]
pub fn loop_bodies<'l, B: Copy>(
    faces: &HashMap<&FaceId, B, FastBuildHasher>,
    loops: &'l [Loop],
) -> HashMap<&'l LoopId, B, FastBuildHasher> {
    loops
        .iter()
        .filter_map(|ring| Some((&ring.id, *faces.get(&ring.face)?)))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Level {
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
    parents: FastMap<OwnerKey<'a>, Vec<OwnerKey<'a>>>,
}

impl<'a> EntityOwners<'a> {
    /// The owners that the records of all `topologies` state together.
    #[must_use]
    pub fn from_topologies(topologies: &[&'a Topology]) -> Self {
        let mut topologies = topologies.iter().map(|topology| {
            Self::from_refs(
                &topology.regions,
                &topology.shells,
                &topology.faces,
                &topology.loops,
                &topology.coedges,
                &topology.edges,
            )
        });
        let mut owners = topologies.next().unwrap_or_default();
        for (child, parents) in topologies.flat_map(|other| other.parents) {
            for parent in parents {
                owners.state(child, parent);
            }
        }
        owners
    }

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

    /// The owners in a topology that is not validated: a body, a region, a
    /// shell, a face, or a loop counts only where no other has its identity,
    /// and a body only where it has a record.
    #[must_use]
    pub fn strict(geometry: &'a Topology) -> Self {
        Self::from_refs(
            regions_of_bodies(geometry),
            once(&geometry.shells, |shell| shell.id.as_str()),
            once(&geometry.faces, |face| face.id.as_str()),
            once(&geometry.loops, |ring| ring.id.as_str()),
            &geometry.coedges,
            &geometry.edges,
        )
    }

    fn state_only(&mut self, child: OwnerKey<'a>, parent: OwnerKey<'a>) {
        self.parents.insert(child, vec![parent]);
    }

    fn state(&mut self, child: OwnerKey<'a>, parent: OwnerKey<'a>) {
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

impl Topology {
    /// The body that holds each shell and each face.
    #[must_use]
    pub fn body_owners(&self) -> BodyOwners<'_> {
        BodyOwners::new(&self.regions, &self.shells)
    }

    /// Each use of an edge by a face or a shell that a body holds: the body and
    /// the edge, the uses of the faces first.
    pub fn body_edges(&self) -> impl Iterator<Item = (&BodyId, &EdgeId)> {
        let owners = self.body_owners();
        let loops = loop_bodies(&owners.of_faces(&self.faces), &self.loops);
        let of_faces = (self.coedges.iter())
            .filter_map(move |coedge| Some((*loops.get(&coedge.owner_loop)?, &coedge.edge)));
        let of_shells = self.shells.iter().flat_map(move |shell| {
            let body = owners.of_shell(&shell.id);
            shell
                .wire_edges()
                .filter_map(move |edge| Some((body?, edge)))
        });
        of_faces.chain(of_shells)
    }

    /// The faces of the bodies that `selects` accepts, in arena order.
    pub fn faces_of_bodies(
        &self,
        selects: impl Fn(&BodyId) -> bool,
    ) -> impl Iterator<Item = &Face> {
        let owners = self.body_owners();
        let shells: FastSet<&ShellId> = (self.shells.iter().map(|shell| &shell.id))
            .filter(|shell| owners.of_shell(shell).is_some_and(&selects))
            .collect();
        self.faces
            .iter()
            .filter(move |face| shells.contains(&face.shell))
    }
}

#[cfg(test)]
mod tests {
    use super::{loop_bodies, BodyOwners, EntityOwners};
    use crate::document::Topology;
    use crate::examples::unit_cube;
    use crate::ids::ShellId;
    use crate::topology::body_reach::tests::{id, twin};
    use crate::topology::ShellMember;

    fn two_cubes() -> Topology {
        let mut both = unit_cube().expect("the example builds").geometry;
        both.append(twin());
        both
    }

    #[test]
    fn a_face_belongs_to_the_body_of_the_region_of_its_shell() {
        let both = two_cubes();
        let owners = both.body_owners();
        let faces = owners.of_faces(&both.faces);
        let loops = loop_bodies(&faces, &both.loops);
        assert_eq!(loops.len(), both.loops.len());
        for ring in &both.loops {
            assert_eq!(loops.get(&ring.id), faces.get(&ring.face));
        }
        assert_eq!(both.bodies.len(), 2);
        for body in &both.bodies {
            let held: Vec<_> = both.faces_of_bodies(|id| id == &body.id).collect();
            assert_eq!(held.len(), both.faces.len() / 2);
            for face in held {
                assert_eq!(owners.of_face(face), Some(&body.id));
                assert_eq!(faces.get(&face.id), Some(&&body.id));
            }
        }
        assert_eq!(both.faces_of_bodies(|_| false).count(), 0);
        assert_eq!(owners.of_shell(&id::<ShellId>("shell", "missing")), None);
    }

    #[test]
    fn a_body_uses_the_edges_of_its_faces_and_its_wires() {
        let mut both = two_cubes();
        let wire = both.edges[0].id.clone();
        let last = both.shells.len() - 1;
        both.shells[last]
            .members
            .push(ShellMember::WireEdge { id: wire.clone() });
        let uses: Vec<_> = both.body_edges().collect();
        assert_eq!(uses.len(), both.coedges.len() + 1);
        assert_eq!(uses.last(), Some(&(&both.bodies[1].id, &wire)));
        both.loops[0].face = id("face", "missing");
        let lost = both.loops[0].coedges().len();
        assert_eq!(both.body_edges().count(), both.coedges.len() + 1 - lost);
    }

    #[test]
    fn the_last_record_of_an_identity_names_the_body() {
        let mut both = two_cubes();
        both.regions[1].id = both.regions[0].id.clone();
        both.shells[1].region = both.regions[0].id.clone();
        let last = &both.bodies[1].id;
        for face in &both.faces {
            assert_eq!(both.body_owners().of_face(face), Some(last));
        }
        let mut both = two_cubes();
        both.shells[1].id = both.shells[0].id.clone();
        both.shells[1].region = id("region", "missing");
        assert_eq!(both.body_owners().of_shell(&both.shells[1].id), None);
    }

    #[test]
    fn a_strict_owner_needs_one_record_of_each_identity_and_a_listed_shell() {
        let cube = unit_cube().expect("the example builds").geometry;
        let (body, edge) = (cube.bodies[0].id.as_str(), cube.edges[0].id.as_str());
        let owner = |cube: &Topology| BodyOwners::strict(cube).of_face(&cube.faces[0]).cloned();
        assert_eq!(owner(&cube).as_ref(), Some(&cube.bodies[0].id));
        assert_eq!(EntityOwners::strict(&cube).of_edge(edge), [body]);

        let mut unlisted = cube.clone();
        unlisted.regions[0].shells.clear();
        assert_eq!(owner(&unlisted), None);
        assert_eq!(EntityOwners::strict(&unlisted).of_edge(edge), [body]);

        let twice: [fn(&mut Topology); 3] = [
            |cube| cube.bodies.push(cube.bodies[0].clone()),
            |cube| cube.regions.push(cube.regions[0].clone()),
            |cube| cube.shells.push(cube.shells[0].clone()),
        ];
        for repeat in twice {
            let mut repeated = cube.clone();
            repeat(&mut repeated);
            assert_eq!(owner(&repeated), None);
            assert!(EntityOwners::strict(&repeated).of_edge(edge).is_empty());
            assert_eq!(
                EntityOwners::from_topologies(&[&repeated]).of_edge(edge),
                [body]
            );
        }
        let mut bodiless = cube.clone();
        bodiless.bodies.clear();
        assert_eq!(owner(&bodiless), None);
    }

    #[test]
    fn a_missing_owner_hides_no_body_of_another_owner() {
        let mut cube = unit_cube().expect("the example builds").geometry;
        let mut dangling = cube.coedges[0].clone();
        dangling.id = id("coedge", "dangling");
        dangling.owner_loop = id("loop", "missing");
        let (body, edge) = (cube.bodies[0].id.clone(), dangling.edge.clone());
        cube.coedges.push(dangling);
        let owners = EntityOwners::from_topologies(&[&cube]);
        assert_eq!(owners.of_edge(edge.as_str()), [body.as_str()]);
    }
}

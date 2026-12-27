// SPDX-License-Identifier: Apache-2.0
//! The bodies that hold the shells, faces, edges, and vertices of a topology.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::unique_keys;

use crate::brep::Topology;
use crate::identity_hash::FastBuildHasher;
use crate::ids::{BodyId, EdgeId, ShellId};
use crate::topology::owners::{loops_from_faces, BodyOwners, EntityOwners};
use crate::topology::{Face, Region};

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
type FastSet<T> = HashSet<T, FastBuildHasher>;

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
        let loops = loops_from_faces(&owners.of_faces(&self.faces), &self.loops);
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

impl<'a> BodyOwners<'a> {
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
}

#[cfg(test)]
mod tests {
    use super::{loops_from_faces, BodyOwners, EntityOwners};
    use crate::brep::Topology;
    use crate::examples::unit_cube;
    use crate::ids::ShellId;
    use crate::test_support::topology::{id, twin};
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
        let loops = loops_from_faces(&faces, &both.loops);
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

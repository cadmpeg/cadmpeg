// SPDX-License-Identifier: Apache-2.0
//! The bodies that hold shells and faces, through the parent pointers.

use std::collections::{HashMap, HashSet};

use super::{Face, Region, Shell};
use crate::document::Topology;
use crate::ids::{BodyId, FaceId, RegionId, ShellId};
use crate::index::FastBuildHasher;

/// The body that holds each shell: the parent of its region. Where two regions
/// or two shells have one identity, the first counts. The body can lack a
/// record of its own.
#[derive(Debug, Clone)]
pub struct BodyOwners<'a> {
    shells: HashMap<&'a ShellId, Option<&'a BodyId>, FastBuildHasher>,
}

impl<'a> BodyOwners<'a> {
    /// Indexes `shells` by the bodies of `regions`.
    #[must_use]
    pub fn new(regions: &'a [Region], shells: &'a [Shell]) -> Self {
        let mut bodies: HashMap<&RegionId, &'a BodyId, FastBuildHasher> =
            HashMap::with_capacity_and_hasher(regions.len(), FastBuildHasher::default());
        for region in regions {
            bodies.entry(&region.id).or_insert(&region.body);
        }
        let mut owners =
            HashMap::with_capacity_and_hasher(shells.len(), FastBuildHasher::default());
        for shell in shells {
            owners
                .entry(&shell.id)
                .or_insert_with(|| bodies.get(&shell.region).copied());
        }
        Self { shells: owners }
    }

    /// The body that holds `shell`.
    #[must_use]
    pub fn of_shell(&self, shell: &ShellId) -> Option<&'a BodyId> {
        self.shells.get(shell).copied().flatten()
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
        let mut owners = HashMap::with_capacity_and_hasher(faces.len(), FastBuildHasher::default());
        for face in faces {
            if let Some(body) = self.of_face(face) {
                owners.entry(&face.id).or_insert(body);
            }
        }
        owners
    }

    /// The shells that a body for which `selects` holds.
    fn shells_of(
        &self,
        selects: impl Fn(&BodyId) -> bool,
    ) -> HashSet<&'a ShellId, FastBuildHasher> {
        self.shells
            .iter()
            .filter(|(_, body)| body.is_some_and(&selects))
            .map(|(shell, _)| *shell)
            .collect()
    }
}

impl Topology {
    /// The body that holds each shell and each face.
    #[must_use]
    pub fn body_owners(&self) -> BodyOwners<'_> {
        BodyOwners::new(&self.regions, &self.shells)
    }

    /// The faces of the bodies that `selects` accepts, in arena order.
    pub fn faces_of_bodies<'a>(
        &'a self,
        selects: impl Fn(&BodyId) -> bool,
    ) -> impl Iterator<Item = &'a Face> {
        let shells = self.body_owners().shells_of(selects);
        self.faces
            .iter()
            .filter(move |face| shells.contains(&face.shell))
    }
}

#[cfg(test)]
mod tests {
    use crate::document::Topology;
    use crate::examples::unit_cube;
    use crate::ids::ShellId;
    use crate::topology::body_reach::tests::{id, twin};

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
    fn the_first_record_of_an_identity_names_the_body() {
        let mut both = two_cubes();
        both.regions[1].id = both.regions[0].id.clone();
        both.shells[1].region = both.regions[0].id.clone();
        let first = &both.bodies[0].id;
        for face in &both.faces {
            assert_eq!(both.body_owners().of_face(face), Some(first));
        }
        let mut both = two_cubes();
        both.shells[1].id = both.shells[0].id.clone();
        both.shells[0].region = id("region", "missing");
        assert_eq!(both.body_owners().of_shell(&both.shells[1].id), None);
    }
}

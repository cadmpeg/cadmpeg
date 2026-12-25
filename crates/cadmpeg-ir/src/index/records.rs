// SPDX-License-Identifier: Apache-2.0
//! Lookups by identity in one topology.

use std::sync::OnceLock;

use super::{lookup_identity, public_result, IdentityIndex, StandardIndex};
use crate::document::Topology;
use crate::geometry::{pcurve::Pcurve, Curve, ProceduralCurve, ProceduralSurface, Surface};
use crate::ids::BodyId;
use crate::subd::SubdSurface as Subd;
use crate::topology::{Body, ChildLists, Coedge, Edge, Face, Loop, Point, Region, Shell, Vertex};

macro_rules! define_topology_records {
    ($($field:ident $element:ident),*) => {
        /// The records of one topology by their identities, as
        /// [`ModelIndex`](super::ModelIndex) gives those of a document. Each
        /// arena is indexed at its first lookup.
        pub struct TopologyRecords<'a> {
            geometry: &'a Topology,
            children: OnceLock<ChildLists<'a>>,
            $($field: OnceLock<IdentityIndex<'a>>,)*
        }

        impl<'a> TopologyRecords<'a> {
            /// Lookups in `geometry`.
            #[must_use]
            pub const fn new(geometry: &'a Topology) -> Self {
                Self {
                    geometry,
                    children: OnceLock::new(),
                    $($field: OnceLock::new(),)*
                }
            }

            $(
                #[doc = concat!("The record of `", stringify!($field), "` with `identity`.")]
                pub fn $field(&self, identity: &str) -> Option<&'a $element> {
                    public_result(lookup_identity(
                        &self.geometry.$field,
                        &self.$field,
                        identity,
                        &StandardIndex,
                    ))
                }
            )*
        }
    };
}
crate::topology_arenas!(define_topology_records);

impl<'a> TopologyRecords<'a> {
    /// The topology of the records.
    #[must_use]
    pub const fn geometry(&self) -> &'a Topology {
        self.geometry
    }

    /// The regions of each body and the faces of each shell.
    pub fn children(&self) -> &ChildLists<'a> {
        (self.children).get_or_init(|| self.geometry.child_lists())
    }

    /// The faces of `body`, through the regions that name it, their shells,
    /// and the faces that name these.
    pub fn body_faces(&self, body: &BodyId) -> impl Iterator<Item = &'a Face> + use<'_, 'a> {
        let children = self.children();
        let regions = children.stated_body_regions(body).iter().copied();
        regions
            .flat_map(|region| region.stated_shells())
            .flat_map(|shell| children.stated_shell_faces(shell).iter().copied())
    }

    /// The points of the vertices of the edges around `face`, each as often as
    /// an edge use names it. `None` where a record is missing.
    #[must_use]
    pub fn edge_points(&self, face: &Face) -> Option<Vec<&'a Point>> {
        let mut points = Vec::new();
        for loop_ in face.loops.stated() {
            for coedge in self.loops(loop_.as_str())?.coedges() {
                let coedge = self.coedges(coedge.as_str())?;
                for vertex in self.edges(coedge.edge.as_str())?.vertices() {
                    let vertex = self.vertices(vertex.as_str())?;
                    points.push(self.points(vertex.point.as_str())?);
                }
            }
        }
        Some(points)
    }
}

#[cfg(test)]
mod tests {
    use super::TopologyRecords;

    #[test]
    fn a_body_gives_its_faces_and_a_face_the_points_of_its_edges() {
        let mut ir = crate::examples::unit_cube().unwrap();
        let geometry = &ir.geometry;
        let records = TopologyRecords::new(geometry);
        let faces = records
            .body_faces(&geometry.bodies[0].id)
            .collect::<Vec<_>>();
        assert_eq!(faces.len(), geometry.faces.len());
        for face in faces {
            let surface = records.surfaces(face.surface.as_str()).unwrap();
            assert_eq!(surface.id, face.surface);
            let mut points = records.edge_points(face).unwrap();
            assert_eq!(points.len(), 8);
            points.sort_by_key(|point| &point.id);
            points.dedup_by_key(|point| &point.id);
            assert_eq!(points.len(), 4);
        }
        ir.geometry.points.remove(0);
        let records = TopologyRecords::new(&ir.geometry);
        let faces = ir.geometry.faces.iter();
        assert_eq!(
            faces
                .filter(|face| records.edge_points(face).is_none())
                .count(),
            3
        );
    }
}

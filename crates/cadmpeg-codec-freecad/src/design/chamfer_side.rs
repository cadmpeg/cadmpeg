// SPDX-License-Identifier: Apache-2.0
//! The face of an edge that the first size of a chamfer is on.
//!
//! `FreeCAD` measures the first size on the first face of the edge in the order
//! of the shape. A design chamfer measures it on the face whose loop goes along
//! the edge in the edge's own direction (CADIR §6.4).

use std::collections::HashMap;

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::topology::Sense;

use crate::topology_transfer::TopologyOccurrence;

/// The faces at each edge of a model, and the place of each face in its shape.
pub(super) struct EdgeUses<'a> {
    uses: HashMap<&'a str, Vec<(&'a str, Sense)>>,
    /// The index of each face, by the `Shape` property that holds it.
    places: HashMap<(&'a str, &'a str), usize>,
}

impl<'a> EdgeUses<'a> {
    pub(super) fn new(geometry: &'a Topology, occurrences: &'a [TopologyOccurrence]) -> Self {
        let faces = geometry
            .loops
            .iter()
            .map(|ring| (ring.id.as_str(), ring.face.as_str()))
            .collect::<HashMap<_, _>>();
        let mut uses = HashMap::<_, Vec<_>>::new();
        for coedge in &geometry.coedges {
            if let Some(face) = faces.get(coedge.owner_loop.as_str()) {
                uses.entry(coedge.edge.as_str())
                    .or_default()
                    .push((*face, coedge.sense));
            }
        }
        let mut places = HashMap::new();
        for occurrence in occurrences {
            if occurrence.indexed_name == "Face" {
                places
                    .entry((
                        occurrence.property.as_str(),
                        occurrence.topology_id.as_str(),
                    ))
                    .and_modify(|place: &mut usize| *place = (*place).min(occurrence.source_index))
                    .or_insert(occurrence.source_index);
            }
        }
        Self { uses, places }
    }

    /// Whether the first face of `edge` in the shape that property `shape`
    /// stores goes along the edge against the edge's own direction. `None`
    /// where the edge is not between two faces that go along it in opposite
    /// directions.
    pub(super) fn first_face_is_against(&self, shape: &str, edge: &str) -> Option<bool> {
        let [one, other] = self.uses.get(edge)?.as_slice() else {
            return None;
        };
        if one.0 == other.0 || one.1 == other.1 {
            return None;
        }
        let place = |face| self.places.get(&(shape, face)).copied();
        let first = if place(one.0)? < place(other.0)? {
            one
        } else {
            other
        };
        Some(first.1 == Sense::Reversed)
    }
}

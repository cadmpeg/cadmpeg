// SPDX-License-Identifier: Apache-2.0
//! The face of an edge that the first size of a chamfer is on.
//!
//! `FreeCAD` measures the first size on the first face of the edge in the order
//! of the shape. A design chamfer measures it on the face whose loop goes along
//! the edge in the edge's own direction (CADIR §6.4).

use cadmpeg_ir::index::records::TopologyRecords;
use std::collections::HashMap;

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::topology::Sense;

use cadmpeg_brep::topology_transfer::TopologyOccurrence;

pub(super) struct EdgeUses<'a> {
    uses: HashMap<&'a str, Vec<(&'a str, Sense)>>,
    places: HashMap<(&'a str, &'a str), usize>,
}

impl<'a> EdgeUses<'a> {
    pub(super) fn new(geometry: &'a Topology, occurrences: &'a [TopologyOccurrence]) -> Self {
        let records = TopologyRecords::new(geometry);
        let mut uses = HashMap::<_, Vec<_>>::new();
        for coedge in &geometry.coedges {
            if let Some(face) = records
                .loops(coedge.owner_loop.as_str())
                .map(|ring| ring.face.as_str())
            {
                uses.entry(coedge.edge.as_str())
                    .or_default()
                    .push((face, coedge.sense));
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

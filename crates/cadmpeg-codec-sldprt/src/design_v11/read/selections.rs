// SPDX-License-Identifier: Apache-2.0
//! The edges a fillet or a chamfer stores.

use std::collections::HashMap;

use super::Read;
use crate::container::{configuration_index, ContainerScan};
use crate::records::{self, FeatureInputEdgeSelection, FeatureInputLane};
use crate::resolved_features::component_paths::{
    compact_edge_path_value, compact_edge_selection_set_value,
};
use crate::resolved_features::hops::edge_hops;
use crate::resolved_features::names::payload_classes;
use crate::resolved_features::projections::operand_selections;

use super::super::names::Persistent;
use super::super::units::is_configuration;

/// The hops of the edge-selection vectors of the lanes, each as the
/// `FACE_ID_2001` list of the face it names, by the id of the vector.
#[derive(Default)]
pub(in crate::design_v11) struct EdgeHops {
    /// The slot of the active configuration.
    active: Option<usize>,
    by_vector: HashMap<String, Vec<Vec<u32>>>,
}

impl EdgeHops {
    /// The hops of `lanes`, whose `Config-N` streams `scan` holds, in a part
    /// whose faces carry the ids `persistent`.
    pub(in crate::design_v11) fn read(
        lanes: &[FeatureInputLane],
        scan: Option<&ContainerScan<'_>>,
        persistent: Persistent<'_>,
        active: Option<usize>,
    ) -> Self {
        let mut by_vector = HashMap::new();
        for lane in lanes {
            if lane.edge_selections.is_empty() {
                continue;
            }
            let slot = slot(lane);
            let declared = scan
                .filter(|_| slot.is_some())
                .into_iter()
                .flat_map(ContainerScan::sections)
                .filter(|section| {
                    section.name().is_some_and(|name| {
                        is_configuration(name) && configuration_index(name) == slot
                    })
                })
                .flat_map(|section| payload_classes(section.payload()))
                .map(|(_, name)| name);
            let faces = persistent
                .faces
                .iter()
                .map(|identity| identity.values.as_slice());
            let mut hops = edge_hops(lane, declared, faces);
            for vector in &lane.edge_selections {
                if let Some(hops) = hops.remove(&vector.offset) {
                    by_vector.insert(vector.id.clone(), hops);
                }
            }
        }
        Self { active, by_vector }
    }
}

fn slot(lane: &FeatureInputLane) -> Option<usize> {
    lane.configuration.as_deref()?.parse().ok()
}

/// The edges a record stores.
pub(in crate::design_v11) struct StoredEdges<'a> {
    pub(in crate::design_v11) vectors: Vec<StoredEdge<'a>>,
    /// The record's own text of them.
    pub(in crate::design_v11) native: String,
}

/// One edge-selection vector (`sldprt.md` §2).
pub(in crate::design_v11) struct StoredEdge<'a> {
    /// The `FACE_ID_2001` lists of the faces its hops name, where each is
    /// read.
    pub(in crate::design_v11) hops: &'a [Vec<u32>],
    /// The path of its feature-local identifiers.
    pub(in crate::design_v11) path: String,
    /// The history record whose result holds the edge.
    pub(in crate::design_v11) owner: Option<&'a str>,
}

impl Read<'_> {
    /// The edges that `record` stores in the lane of the active
    /// configuration, else in the first lane that stores them.
    pub(in crate::design_v11) fn edges(
        &self,
        record: &records::Feature,
    ) -> Option<StoredEdges<'_>> {
        let stored = |lane: &&FeatureInputLane| {
            lane.edge_selections
                .iter()
                .any(|vector| vector.feature_ref == record.id)
        };
        let lane = self
            .lanes
            .iter()
            .find(|lane| {
                self.hops.active.is_some() && slot(lane) == self.hops.active && stored(lane)
            })
            .or_else(|| self.lanes.iter().find(stored))?;
        let owned = lane
            .edge_selections
            .iter()
            .filter(|vector| vector.feature_ref == record.id)
            .collect::<Vec<&FeatureInputEdgeSelection>>();
        let operands = operand_selections(&owned);
        Some(StoredEdges {
            native: compact_edge_selection_set_value(&operands),
            vectors: operands
                .into_iter()
                .map(|vector| StoredEdge {
                    hops: self
                        .hops
                        .by_vector
                        .get(&vector.id)
                        .map_or(&[], Vec::as_slice),
                    path: compact_edge_path_value(vector),
                    owner: vector.terminal_feature_ref.as_deref(),
                })
                .collect(),
        })
    }
}

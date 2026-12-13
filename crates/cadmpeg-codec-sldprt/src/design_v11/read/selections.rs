// SPDX-License-Identifier: Apache-2.0
//! The edges and faces a record stores.

use std::collections::HashMap;

use super::Read;
use crate::carchive::PatternSeeds;
use crate::container::{configuration_index, ContainerScan};
use crate::loss::SldprtLossCode;
use crate::records::{
    self, FeatureInputComponentPathEntry, FeatureInputEdgeSelection, FeatureInputLane,
    FeatureInputSurfaceSelection,
};
use crate::resolved_features::component_paths::{
    compact_edge_path_value, compact_edge_selection_set_value, component_path_terminal_feature,
};
use crate::resolved_features::hops::selection_hops;
use crate::resolved_features::names::payload_classes;
use crate::resolved_features::projections::{
    operand_selections, variable_fillet_radius_groups, RadiusStation,
};
use crate::resolved_features::side_generators::LaneTagClasses;
use crate::resolved_features::terminations::compact_surface_selection_value;
use cadmpeg_ir::report::loss::LossNote;

use super::super::names::Persistent;
use super::super::units::is_configuration;

/// The hops of the edge and surface selections of the lanes, each as the
/// `FACE_ID_2001` list of the face it names, by the id of the selection.
#[derive(Default)]
pub(in crate::design_v11) struct Hops {
    /// The slot of the active configuration.
    active: Option<usize>,
    by_vector: HashMap<String, Vec<Vec<u32>>>,
    tag_classes: LaneTagClasses,
}

impl Hops {
    /// The hops of `lanes`, whose `Config-N` streams `scan` holds, in a part
    /// whose faces carry the ids `persistent`.
    pub(in crate::design_v11) fn read(
        lanes: &[FeatureInputLane],
        scan: Option<&ContainerScan<'_>>,
        persistent: Persistent<'_>,
        active: Option<usize>,
        losses: &mut Vec<LossNote>,
    ) -> Self {
        let mut by_vector = HashMap::new();
        let mut tag_classes = LaneTagClasses::new();
        for lane in lanes {
            if lane.edge_selections.is_empty() && lane.surface_selections.is_empty() {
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
            let read = selection_hops(lane, declared, faces);
            let (mut hops, contradicted) = (read.hops, read.contradicted);
            tag_classes.insert(
                lane.id.clone(),
                read.classes
                    .into_iter()
                    .map(|(tag, class)| (tag, class.to_owned()))
                    .collect(),
            );
            if !contradicted.is_empty() {
                losses.push(SldprtLossCode::DesignHopClassJoinContradicted.note(format!(
                    "Lane {} uses declaration-order classes for tags {contradicted:?} that contradict the face-list join.", lane.id
                )));
            }
            for vector in &lane.edge_selections {
                if let Some(hops) = hops.remove(&vector.offset) {
                    by_vector.insert(vector.id.clone(), hops);
                }
            }
            for vector in &lane.surface_selections {
                if let Some(hops) = hops.remove(&vector.offset) {
                    by_vector.insert(vector.id.clone(), hops);
                }
            }
        }
        Self {
            active,
            by_vector,
            tag_classes,
        }
    }

    /// The class each identity-hop tag of a lane names, by lane id.
    pub(in crate::design_v11) fn tag_classes(&self) -> &LaneTagClasses {
        &self.tag_classes
    }
}

fn slot(lane: &FeatureInputLane) -> Option<usize> {
    lane.configuration.as_deref()?.parse().ok()
}

/// The edges a record stores.
pub(in crate::design_v11) struct StoredEdges<'a> {
    pub(in crate::design_v11) edges: Vec<Stored<'a>>,
    /// The record's own text of them.
    pub(in crate::design_v11) native: String,
    /// The groups of a variable fillet whose edges share their radii: the
    /// positions of their edges in `edges`, and the radii. Empty for any
    /// other record.
    pub(in crate::design_v11) radii: Vec<(Vec<usize>, Vec<RadiusStation>)>,
}

/// One edge or face that a record stores (`sldprt.md` §2).
pub(in crate::design_v11) struct Stored<'a> {
    /// The `FACE_ID_2001` lists of the faces its hops name, where each is
    /// read.
    pub(in crate::design_v11) hops: &'a [Vec<u32>],
    /// The path of its feature-local identifiers.
    pub(in crate::design_v11) path: String,
    /// The history record whose result holds it.
    pub(in crate::design_v11) owner: Option<&'a str>,
    /// The records named along the native component path.
    pub(in crate::design_v11) producers: &'a [String],
}

impl Read<'_> {
    /// The lane of the active configuration where it holds `stored`, else
    /// the first lane that does.
    fn lane(&self, stored: impl Fn(&FeatureInputLane) -> bool) -> Option<&FeatureInputLane> {
        let active = self
            .lanes
            .iter()
            .find(|lane| self.hops.active.is_some() && slot(lane) == self.hops.active);
        active
            .filter(|lane| stored(lane))
            .or_else(|| self.lanes.iter().find(|lane| stored(lane)))
    }

    /// The seed list of the pattern `record` and its lane, which holds one of
    /// that name.
    pub(in crate::design_v11) fn seeds(
        &self,
        record: &records::Feature,
    ) -> Option<(&FeatureInputLane, &PatternSeeds)> {
        let lists = |lane: &FeatureInputLane| {
            let lists = self
                .objects
                .witnessed
                .patterns
                .get(&lane.id)
                .into_iter()
                .flatten();
            lists.filter(|list| list.pattern.as_deref() == Some(record.name.as_str()))
        };
        let lane = self.lane(|lane| lists(lane).next().is_some())?;
        let mut lists = lists(lane);
        let list = lists.next()?;
        lists.next().is_none().then_some((lane, list))
    }

    fn hops(&self, vector: &str) -> &[Vec<u32>] {
        self.hops.by_vector.get(vector).map_or(&[], Vec::as_slice)
    }

    /// The edges that `record` stores.
    pub(in crate::design_v11) fn edges(
        &self,
        record: &records::Feature,
    ) -> Option<StoredEdges<'_>> {
        let owns = |vector: &&FeatureInputEdgeSelection| vector.feature_ref == record.id;
        let lane = self.lane(|lane| lane.edge_selections.iter().any(|vector| owns(&vector)))?;
        let owned = lane.edge_selections.iter().filter(owns).collect::<Vec<_>>();
        let operands = operand_selections(&owned);
        let radii = variable_fillet_radius_groups(&record.id, &self.fillets, &operands, Some(lane))
            .into_iter()
            .flatten()
            .map(|group| {
                let edges = (0..operands.len())
                    .filter(|&edge| {
                        let id = &operands[edge].id;
                        group.selections.iter().any(|selection| &selection.id == id)
                    })
                    .collect();
                (edges, group.stations)
            })
            .collect();
        Some(StoredEdges {
            native: compact_edge_selection_set_value(&operands),
            radii,
            edges: operands
                .into_iter()
                .map(|vector| Stored {
                    hops: self.hops(&vector.id),
                    path: compact_edge_path_value(vector),
                    owner: vector.terminal_feature_ref.as_deref(),
                    producers: &vector.producer_feature_refs,
                })
                .collect(),
        })
    }

    /// The faces that `paths` name.
    pub(in crate::design_v11) fn paths(
        &self,
        paths: &[Vec<FeatureInputComponentPathEntry>],
    ) -> Vec<Stored<'_>> {
        paths
            .iter()
            .map(|path| {
                let features = self.histories.iter().flat_map(|history| &history.features);
                let owner = component_path_terminal_feature(path, features);
                let lane = self.lane(|lane| {
                    lane.surface_selections
                        .iter()
                        .any(|face| face.components == *path)
                });
                let hops = lane.map_or(&[][..], |lane| {
                    matching_path_hops(
                        path,
                        lane.surface_selections
                            .iter()
                            .map(|face| (face.components.as_slice(), self.hops(&face.id))),
                    )
                });
                Stored {
                    hops,
                    path: compact_surface_selection_value(path),
                    owner: owner.and_then(|owner| Some(self.records.get(&owner)?.id.as_str())),
                    producers: &[],
                }
            })
            .collect()
    }

    /// The face that the surface selection `id` holds.
    pub(in crate::design_v11) fn face(&self, id: &str) -> Option<Stored<'_>> {
        let mut vectors = self.lanes.iter().flat_map(|lane| &lane.surface_selections);
        let vector = vectors.find(|vector| vector.id == id)?;
        Some(self.stored(vector))
    }

    fn stored<'s>(&'s self, vector: &'s FeatureInputSurfaceSelection) -> Stored<'s> {
        Stored {
            hops: self.hops(&vector.id),
            path: compact_surface_selection_value(&vector.components),
            owner: vector.terminal_feature_ref.as_deref(),
            producers: &vector.producer_feature_refs,
        }
    }

    /// The faces that `record` stores, in stream order.
    pub(in crate::design_v11) fn faces(&self, record: &records::Feature) -> Vec<Stored<'_>> {
        let owns = |vector: &&FeatureInputSurfaceSelection| vector.feature_ref == record.id;
        let Some(lane) =
            self.lane(|lane| lane.surface_selections.iter().any(|vector| owns(&vector)))
        else {
            return Vec::new();
        };
        let mut owned = lane
            .surface_selections
            .iter()
            .filter(owns)
            .collect::<Vec<_>>();
        owned.sort_by_key(|vector| vector.offset);
        owned
            .into_iter()
            .map(|vector| self.stored(vector))
            .collect()
    }
}

fn matching_path_hops<'a>(
    path: &[FeatureInputComponentPathEntry],
    candidates: impl Iterator<Item = (&'a [FeatureInputComponentPathEntry], &'a [Vec<u32>])>,
) -> &'a [Vec<u32>] {
    let mut matches = candidates
        .filter(|(candidate, hops)| *candidate == path && !hops.is_empty())
        .map(|(_, hops)| hops);
    let Some(first) = matches.next() else {
        return &[];
    };
    if matches.all(|hops| hops == first) {
        first
    } else {
        &[]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_hops_require_matching_components_and_consistent_faces() {
        let path = |local| {
            vec![FeatureInputComponentPathEntry {
                instance: Some(1),
                type_signature: [0; 12].into(),
                local_id: Some(local),
            }]
        };
        let neutral = path(3);
        let drafted = path(8);
        let bottom = vec![vec![74, 9, 100, 0, 3]];
        let side = vec![vec![74, 9, 100, 0, 8]];
        let candidates = [
            (neutral.as_slice(), bottom.as_slice()),
            (drafted.as_slice(), side.as_slice()),
        ];
        assert_eq!(matching_path_hops(&neutral, candidates.into_iter()), bottom);
        assert_eq!(matching_path_hops(&drafted, candidates.into_iter()), side);
        assert!(matching_path_hops(&path(9), candidates.into_iter()).is_empty());
        let mut other_instance = neutral.clone();
        other_instance[0].instance = Some(2);
        assert!(matching_path_hops(&other_instance, candidates.into_iter()).is_empty());
        let mut other_type = neutral.clone();
        other_type[0].type_signature = [1; 12].into();
        assert!(matching_path_hops(&other_type, candidates.into_iter()).is_empty());
        assert!(matching_path_hops(
            &neutral,
            [
                (neutral.as_slice(), bottom.as_slice()),
                (neutral.as_slice(), side.as_slice())
            ]
            .into_iter()
        )
        .is_empty());
        assert_eq!(
            matching_path_hops(&neutral, [candidates[0], candidates[0]].into_iter()),
            bottom
        );
    }
}

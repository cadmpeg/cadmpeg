use std::collections::HashSet;

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::dressup::FilletSet;
use cadmpeg_ir::design::selection::{MemberOrder, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::ids::Identity;

use super::super::component_paths::{component_feature_precedes, path_terminal};
use super::super::feature_sources::{FeatureIndex, Lookup};
use super::{CompactEdgePath, ComponentPathReference};
use crate::records::{
    FeatureHistory, FeatureInputComponentPathEntry, FeatureInputEdgeSelection, FeatureInputLane,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OwnerRefusal {
    ConsumerMissing,
    ConsumerAmbiguous,
    ExplicitOwnerMissing,
    OwnerAmbiguous,
    DifferentHistory,
    NonPreceding,
    PathAmbiguous,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum OwnerResolution {
    Absent,
    Resolved(String),
    Refused(OwnerRefusal),
}

impl OwnerResolution {
    pub(crate) fn into_feature(self) -> Option<String> {
        match self {
            Self::Resolved(feature) => Some(feature),
            Self::Absent | Self::Refused(_) => None,
        }
    }
}

pub(crate) fn resolve_path(
    path: &CompactEdgePath,
    components: &[FeatureInputComponentPathEntry],
    features: &FeatureIndex<'_>,
    consumer_ref: &str,
) -> OwnerResolution {
    let owner_source = match path {
        CompactEdgePath::References(_) => None,
        CompactEdgePath::Path(ComponentPathReference(_, owner)) => *owner,
        CompactEdgePath::Unresolved => return OwnerResolution::Absent,
        CompactEdgePath::Ambiguous => {
            return OwnerResolution::Refused(OwnerRefusal::PathAmbiguous);
        }
    };
    let consumer = match features.by_id(consumer_ref) {
        Some(Lookup::Unique(feature)) => feature,
        Some(Lookup::Ambiguous(_)) => {
            return OwnerResolution::Refused(OwnerRefusal::ConsumerAmbiguous);
        }
        None => return OwnerResolution::Refused(OwnerRefusal::ConsumerMissing),
    };
    let (producer, missing) = match owner_source {
        Some(source) => (
            features.by_source(source),
            OwnerResolution::Refused(OwnerRefusal::ExplicitOwnerMissing),
        ),
        None => (path_terminal(components, features), OwnerResolution::Absent),
    };
    let producer = match producer {
        Some(Lookup::Unique(feature)) => feature,
        Some(Lookup::Ambiguous(_)) => {
            return OwnerResolution::Refused(OwnerRefusal::OwnerAmbiguous);
        }
        None => return missing,
    };
    if producer.feature.parent != consumer.feature.parent {
        return OwnerResolution::Refused(OwnerRefusal::DifferentHistory);
    }
    if !component_feature_precedes(producer, consumer) {
        return OwnerResolution::Refused(OwnerRefusal::NonPreceding);
    }
    OwnerResolution::Resolved(producer.feature.id.clone())
}

fn names_every_member<O: MemberOrder>(selection: &Selection<O>) -> bool {
    let Picks::Named(picks) = &selection.picks else {
        return false;
    };
    let picks = picks.as_slice();
    let named = |pick: &Picked| !matches!(pick.target, PickTarget::Native { .. });
    !picks.is_empty() && picks.iter().all(named)
}

/// The native records of the fillets and the chamfers whose edges `features` state by name. The
/// walk of such a record gives the feature that makes each edge.
pub(crate) fn records_with_named_edges(features: &[Feature]) -> HashSet<&str> {
    let named =
        features.iter().filter(|feature| {
            match &feature.definition.operation {
            FeatureOperation::Fillet(fillet) => {
                !fillet.sets.is_empty()
                    && fillet.sets.iter().all(|set| {
                        matches!(set, FilletSet::Edges { edges, .. } if names_every_member(edges))
                    })
            }
            FeatureOperation::Chamfer(chamfer) => {
                !chamfer.sets.is_empty()
                    && chamfer.sets.iter().all(|set| names_every_member(&set.edges))
            }
            _ => false,
        }
        });
    let records = named.filter_map(|feature| feature.native_ref.as_ref());
    records.map(Identity::as_str).collect()
}

/// The lane whose edges the design states for `record`: that of the active configuration `active`
/// if it holds an edge selection of the record, else the first that does.
fn stated_lane<'l>(
    lanes: &'l [FeatureInputLane],
    active: Option<usize>,
    record: &str,
) -> Option<&'l FeatureInputLane> {
    let holds = |lane: &&FeatureInputLane| {
        let mut selections = lane.edge_selections.iter();
        selections.any(|selection| selection.feature_ref == record)
    };
    let of_active = lanes.iter().filter(|lane| lane.is_of(active)).find(holds);
    of_active.or_else(|| lanes.iter().find(holds))
}

/// The paths that the bytes of a selection of `lane` can hold, each with the identities of its nodes
/// and the owner that it names. The first bytes of a type signature hold the class tag of the node,
/// which each lane numbers for itself.
fn paths(
    lane: &FeatureInputLane,
    selection: &FeatureInputEdgeSelection,
) -> Vec<(Vec<NodeIdentity>, Option<u32>)> {
    let marker = usize::try_from(selection.offset);
    let readings = marker.map(|marker| CompactEdgePath::readings(&lane.native_payload, marker));
    let readings = readings.unwrap_or_default().into_iter();
    readings
        .map(|ComponentPathReference(nodes, owner)| {
            let nodes = nodes.into_iter().map(|node| {
                let [_, _, _, _, identity @ ..] = node.type_signature.into_inner();
                (identity, node.local_id)
            });
            (nodes.collect(), owner)
        })
        .collect()
}

type NodeIdentity = ([u8; 8], Option<u32>);

/// How many edge selections of `lanes` have a refused owner, without those of the records `named`
/// that the lane whose edges the design states holds too.
pub(crate) fn refused_selection_count(
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
    active: Option<usize>,
    named: &HashSet<&str>,
) -> usize {
    let refused = |lane: &FeatureInputLane| {
        let features =
            FeatureIndex::for_lane(histories.iter().flat_map(|history| &history.features), lane);
        let stated = |selection: &FeatureInputEdgeSelection| {
            let record = selection.feature_ref.as_str();
            let own = paths(lane, selection);
            named.contains(record)
                && stated_lane(lanes, active, record).is_some_and(|stated| {
                    let mut others = stated.edge_selections.iter();
                    stated.id == lane.id
                        || !own.is_empty()
                            && others.any(|other| {
                                other.feature_ref == record && paths(stated, other) == own
                            })
                })
        };
        let unnamed = lane.edge_selections.iter();
        let unnamed = unnamed.filter(|selection| !stated(selection));
        let refused = unnamed.filter(|selection| {
            usize::try_from(selection.offset).is_ok_and(|marker| {
                let path = CompactEdgePath::at(&lane.native_payload, marker);
                let consumer = &selection.feature_ref;
                let owner = resolve_path(&path, &selection.components, &features, consumer);
                matches!(owner, OwnerResolution::Refused(_))
            })
        });
        refused.count()
    };
    let holding = lanes.iter().filter(|lane| !lane.edge_selections.is_empty());
    holding.map(refused).sum()
}

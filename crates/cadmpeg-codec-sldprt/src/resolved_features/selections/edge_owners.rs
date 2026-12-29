use super::super::component_paths::{component_feature_precedes, path_terminal};
use super::super::feature_sources::{FeatureIndex, Lookup};
use super::{CompactEdgePath, ComponentPathReference};
use crate::records::{FeatureHistory, FeatureInputComponentPathEntry, FeatureInputLane};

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

pub(crate) fn refused_selection_count(
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
) -> usize {
    let refused = |lane: &FeatureInputLane| {
        let features =
            FeatureIndex::for_lane(histories.iter().flat_map(|history| &history.features), lane);
        let refused = lane.edge_selections.iter().filter(|selection| {
            usize::try_from(selection.offset).is_ok_and(|marker| {
                let path = CompactEdgePath::at(&lane.native_payload, marker);
                let consumer = &selection.feature_ref;
                let owner = resolve_path(&path, &selection.components, &features, consumer);
                matches!(owner, OwnerResolution::Refused(_))
            })
        });
        refused.count()
    };
    let lanes = lanes.iter().filter(|lane| !lane.edge_selections.is_empty());
    lanes.map(refused).sum()
}

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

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

pub(crate) fn resolve(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    marker: usize,
    components: &[FeatureInputComponentPathEntry],
    features: &FeatureIndex<'_>,
    consumer_ref: &str,
) -> Result<OwnerResolution, CodecError> {
    let path = CompactEdgePath::at(ctx, payload, marker)?;
    Ok(resolve_path(&path, components, features, consumer_ref))
}

/// [`resolve`] of the path that a selection vector states.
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
    ctx: &DecodeContext<'_>,
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Result<usize, CodecError> {
    let mut count = 0usize;
    for lane in lanes.iter().filter(|lane| !lane.edge_selections.is_empty()) {
        let features =
            FeatureIndex::for_lane(histories.iter().flat_map(|history| &history.features), lane);
        for selection in &lane.edge_selections {
            let Some(offset) = usize::try_from(selection.offset).ok() else {
                continue;
            };
            if matches!(
                resolve(
                    ctx,
                    &lane.native_payload,
                    offset,
                    &selection.components,
                    &features,
                    &selection.feature_ref,
                )?,
                OwnerResolution::Refused(_)
            ) {
                count = count.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("SLDPRT refused edge selection count overflows usize")
                })?;
            }
        }
    }
    Ok(count)
}

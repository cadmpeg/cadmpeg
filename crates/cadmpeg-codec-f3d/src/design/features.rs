// SPDX-License-Identifier: Apache-2.0
//! The features of the timelines of a design, read from its parameter scopes.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchId, SpatialSketchId};
use cadmpeg_ir::report::loss::LossNote;

use crate::design::feature_project::paste_copy;
use crate::design::feature_project::scope_order::authored_scope_ordinals_for_stream;
use crate::design::feature_project::scope_order::ScopeOrder;
use crate::design::sketch_names::exact_scope_placement;
use crate::design::{design_feature_family, DesignFeatureFamily};
use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::record_ids::{neutral_feature_id, neutral_sketch_id, neutral_spatial_sketch_id};
use crate::records::entity_header::DesignFeatureTimeline;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopeTailFlags,
};
use crate::records::sketch_placement::DesignSketchPlacement;

#[cfg(test)]
mod tests;

/// One feature of a timeline.
#[derive(Debug, Clone)]
pub(crate) struct Feature<'a> {
    pub(crate) scope: &'a DesignParameterScope,
    pub(crate) id: FeatureId,
    /// The position of the feature in its stream.
    pub(crate) ordinal: u64,
    pub(crate) name: String,
    pub(crate) suppressed: bool,
    /// The ids of the planar and of the spatial sketch that a Sketch scope
    /// places, one of which the design states.
    pub(crate) sketch: Option<(SketchId, SpatialSketchId)>,
}

/// The authored position of the scopes of every stream that states an order.
pub(crate) fn ordinals<'a>(
    scopes: &'a [DesignParameterScope],
    timelines: &[DesignFeatureTimeline],
) -> ScopeOrder<'a> {
    let mut streams = HashMap::<&str, Vec<&DesignParameterScope>>::new();
    for scope in scopes {
        if let Some(stream) = native_stream(&scope.id) {
            streams.entry(stream).or_default().push(scope);
        }
    }
    let mut order = ScopeOrder::default();
    for stream in streams.into_values() {
        if let Ok(found) = authored_scope_ordinals_for_stream(&stream, timelines) {
            order.positions.extend(found.positions);
            order.datum_envelopes.extend(found.datum_envelopes);
        }
    }
    order
}

/// The feature of each scope that `ordinals` positions, in the order of
/// `scopes`.
pub(crate) fn read<'a>(
    scopes: &'a [DesignParameterScope],
    ordinals: &ScopeOrder<'_>,
    placements: &[DesignSketchPlacement],
    losses: &mut Vec<LossNote>,
) -> Vec<Feature<'a>> {
    scopes
        .iter()
        .filter_map(|scope| {
            let stream = native_stream(&scope.id)?;
            let ordinal = *ordinals.positions.get(&(stream, scope.record_index))?;
            let placement = (scope.kind() == DesignFeatureKind::Sketch)
                .then(|| exact_scope_placement(scope, placements))
                .flatten();
            Some(Feature {
                scope,
                id: neutral_feature_id(scope),
                ordinal,
                name: placement
                    .and_then(|placement| placement.display_name.clone())
                    .unwrap_or_else(|| name(scope, losses)),
                suppressed: suppressed(scope, losses),
                sketch: placement.map(|placement| {
                    (
                        neutral_sketch_id(placement),
                        neutral_spatial_sketch_id(placement),
                    )
                }),
            })
        })
        .collect()
}

/// The ids of the scopes that are features of a timeline.
pub(crate) fn scope_ids(
    scopes: &[DesignParameterScope],
    timelines: &[DesignFeatureTimeline],
) -> HashSet<String> {
    let ordinals = ordinals(scopes, timelines);
    scopes
        .iter()
        .filter(|scope| {
            native_stream(&scope.id).is_some_and(|stream| {
                ordinals
                    .positions
                    .contains_key(&(stream, scope.record_index))
            })
        })
        .map(|scope| scope.id.clone())
        .collect()
}

fn name(scope: &DesignParameterScope, losses: &mut Vec<LossNote>) -> String {
    let stored = scope
        .display_name
        .clone()
        .or_else(|| scope.label.as_ref().map(|label| label.value.clone()))
        .or_else(|| paste_copy::timeline_name(scope));
    if let Some(name) = stored {
        return name;
    }
    let name = format!("{}{}", scope.source_kind_name(), scope.feature_ordinal);
    if matches!(
        scope.kind(),
        DesignFeatureKind::WorkPlane | DesignFeatureKind::WorkAxis | DesignFeatureKind::WorkPoint
    ) {
        losses.push(F3dLossCode::FeatureConstructionNameComposed.note(format!(
            "{} scope {} takes the name {name:?} composed from its stored kind spelling and feature ordinal; Fusion shows a construction family name in the language of the reading session.",
            scope.kind_name(),
            scope.id
        )));
    }
    name
}

/// Whether the feature of `scope` is suppressed.
pub(crate) fn suppressed(scope: &DesignParameterScope, losses: &mut Vec<LossNote>) -> bool {
    if let Some(flags) = scope.tail_flags {
        losses.extend(flags.assumption_notes(&format!("scope {}", scope.id)));
    }
    scope
        .stated_suppression()
        .or(scope.configured_suppression)
        .unwrap_or_else(|| {
            design_feature_family(&scope.kind()).is_some_and(stateless_scope_is_suppressed)
                && scope.history_state_id().is_none()
                && scope.previous_history_state_id().is_none()
        })
}

/// The suppression that the item tail `tail` gives the feature of an item
/// whose own scope is `item` and whose feature has the scope `feature`. A
/// suppression that the item's scope stores, or that the active configuration
/// gives either scope, stands. Clear state bytes state none beside a feature
/// scope that stores its own, or for an `Assemble` feature, whose joint can
/// store another suppression.
pub(crate) fn tail_suppression(
    tail: &DesignScopeTailFlags,
    item: Option<&DesignParameterScope>,
    feature: Option<&DesignParameterScope>,
) -> Option<bool> {
    let stored = |scope: &DesignParameterScope| scope.stored_suppression().is_some();
    let configured = |scope: &DesignParameterScope| scope.configured_suppression.is_some();
    if item.is_some_and(stored) || item.into_iter().chain(feature).any(configured) {
        return None;
    }
    let suppressed = tail.suppressed();
    let joint = |scope: &DesignParameterScope| scope.kind() == DesignFeatureKind::Assemble;
    let kept = feature.is_some_and(|scope| stored(scope) || joint(scope));
    (suppressed || !kept).then_some(suppressed)
}

/// Whether the timeline item whose tail is `tail` and whose scope is `scope`
/// is suppressed, by the rule that its feature takes. An item that neither
/// states a suppression for is active.
pub(crate) fn item_suppressed(
    tail: Option<&DesignScopeTailFlags>,
    scope: Option<&DesignParameterScope>,
) -> bool {
    tail.and_then(|tail| tail_suppression(tail, scope, scope))
        .unwrap_or_else(|| scope.is_some_and(|scope| suppressed(scope, &mut Vec::new())))
}

/// Whether a scope of this family whose tail stores no timeline state and whose
/// current and preceding history-state identities are null is suppressed. An
/// active scope of these families changes ASM topology and carries both
/// identities.
fn stateless_scope_is_suppressed(family: DesignFeatureFamily) -> bool {
    matches!(
        family,
        DesignFeatureFamily::Extrude
            | DesignFeatureFamily::Fillet
            | DesignFeatureFamily::Chamfer
            | DesignFeatureFamily::Hole
            | DesignFeatureFamily::Thread
            | DesignFeatureFamily::Combine
    )
}

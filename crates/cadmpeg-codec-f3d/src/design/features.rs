// SPDX-License-Identifier: Apache-2.0
//! The features of the timelines of a design, read from its parameter scopes.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchId, SpatialSketchId};
use cadmpeg_ir::report::loss::LossNote;

use crate::design::feature_project::paste_copy;
use crate::design::feature_project::scope_order::authored_scope_ordinals_for_stream;
use crate::design::feature_project::scope_order::ScopeOrder;
use crate::design::sketch_names::exact_scope_placement;
use crate::design::{design_feature_family, DesignFeatureFamily};
use crate::loss::F3dLossCode;
use crate::record_ids::{neutral_feature_id, neutral_sketch_id, neutral_spatial_sketch_id};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline;
use cadmpeg_f3d_native::records::feature::item_name::DesignItemName;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopeTailFlags,
};
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone)]
pub(crate) struct Feature<'a> {
    pub(crate) scope: &'a DesignParameterScope,
    pub(crate) id: FeatureId,
    pub(crate) ordinal: u64,
    pub(crate) name: String,
    pub(crate) suppressed: bool,
    pub(crate) sketch: Option<(SketchId, SpatialSketchId)>,
}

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
    for (stream_name, stream) in streams {
        match authored_scope_ordinals_for_stream(&stream, timelines) {
            Ok(found) => {
                order.positions.extend(found.positions);
                order.datum_envelopes.extend(found.datum_envelopes);
                order.leaders.extend(found.leaders);
                order.operations.extend(found.operations);
                order.items.extend(found.items);
            }
            Err(error) => order.unread_streams.push((stream_name, error.to_string())),
        }
    }
    order.unread_streams.sort_unstable();
    order
}

/// The linked scopes that state the operation of a timeline item, by the
/// stream and the record of the item (f3d.md, Linked-scope table).
pub(crate) type Operations<'a> = HashMap<(&'a str, u32), &'a DesignParameterScope>;

pub(crate) fn operations<'a>(
    scopes: &'a [DesignParameterScope],
    timelines: &[DesignFeatureTimeline],
) -> Operations<'a> {
    if scopes.iter().all(|scope| scope.linked_scopes.is_empty()) {
        return Operations::new();
    }
    let items = ordinals(scopes, timelines).operations;
    scopes
        .iter()
        .filter_map(|scope| {
            let stream = native_stream(&scope.id)?;
            let item = items.get(&(stream, scope.record_index))?;
            Some(((stream, *item), scope))
        })
        .collect()
}

pub(crate) fn read<'a>(
    scopes: &'a [DesignParameterScope],
    ordinals: &ScopeOrder<'_>,
    placements: &[DesignSketchPlacement],
    losses: &mut Vec<LossNote>,
) -> Vec<Feature<'a>> {
    for (stream, reason) in &ordinals.unread_streams {
        let note = F3dLossCode::FeatureOrderUnread.note(format!(
            "Feature order in {stream} could not be read; its features are omitted: {reason}"
        ));
        if !losses.contains(&note) {
            losses.push(note);
        }
    }
    let leaders = item_scopes(scopes, &ordinals.leaders);
    let operations = item_scopes(scopes, &ordinals.operations);
    scopes
        .iter()
        .filter_map(|scope| {
            let stream = native_stream(&scope.id)?;
            let ordinal = *ordinals.positions.get(&(stream, scope.record_index))?;
            let placement = (scope.kind() == DesignFeatureKind::Sketch)
                .then(|| exact_scope_placement(scope, placements))
                .flatten();
            if let Some(item) = operations.get(scope.id.as_str()) {
                if let Some(flags) = item.tail_flags {
                    losses.extend(tail_flag_assumption_notes(
                        &DesignScopeTailFlags {
                            no_result: false,
                            ..flags
                        },
                        &format!("scope {}", item.id),
                        false,
                    ));
                }
                return Some(Feature {
                    scope,
                    id: neutral_feature_id(scope),
                    ordinal,
                    name: name(item, losses),
                    suppressed: suppressed(item, &mut Vec::new()),
                    sketch: None,
                });
            }
            if let Some(item) = leaders.get(scope.id.as_str()) {
                return Some(Feature {
                    scope,
                    id: neutral_feature_id(scope),
                    ordinal,
                    name: name(item, &mut Vec::new()),
                    suppressed: suppressed(item, &mut Vec::new()),
                    sketch: None,
                });
            }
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

/// The scope of the item that `items` names for each scope.
fn item_scopes<'a>(
    scopes: &'a [DesignParameterScope],
    items: &HashMap<(&str, u32), u32>,
) -> HashMap<&'a str, &'a DesignParameterScope> {
    if items.is_empty() {
        return HashMap::new();
    }
    let by_record = scopes
        .iter()
        .filter_map(|scope| Some(((native_stream(&scope.id)?, scope.record_index), scope)))
        .collect::<HashMap<_, _>>();
    scopes
        .iter()
        .filter_map(|scope| {
            let stream = native_stream(&scope.id)?;
            let item = items.get(&(stream, scope.record_index))?;
            Some((scope.id.as_str(), *by_record.get(&(stream, *item))?))
        })
        .collect()
}

pub(crate) fn linked_features(
    scopes: &[DesignParameterScope],
    ordinals: &ScopeOrder<'_>,
) -> BTreeMap<FeatureId, BTreeSet<FeatureId>> {
    let leaders = item_scopes(scopes, &ordinals.leaders);
    let mut linked = BTreeMap::<_, BTreeSet<_>>::new();
    for scope in scopes {
        if let Some(item) = leaders.get(scope.id.as_str()) {
            linked
                .entry(neutral_feature_id(item))
                .or_default()
                .insert(neutral_feature_id(scope));
        }
    }
    linked
}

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
    if let Some(name) = stored_name(scope) {
        return name;
    }
    if let Some(DesignItemName::Numbered { relation, ordinal }) = &scope.item_name {
        let name = format!("{} {}", relation.word(), ordinal.value);
        losses.push(composed_name_loss(scope, &name));
        return name;
    }
    let kind = scope.kind();
    let word = match kind {
        DesignFeatureKind::WorkPlane => "Plane",
        DesignFeatureKind::WorkAxis => "Axis",
        DesignFeatureKind::WorkPoint => "Point",
        DesignFeatureKind::JointOrigin => "Joint Origin",
        DesignFeatureKind::CoordinateSystem => "User Coordinate System",
        _ => scope.source_kind_name(),
    };
    let name = format!("{word}{}", scope.feature_ordinal);
    let relation = matches!(
        kind,
        DesignFeatureKind::Assemble
            | DesignFeatureKind::AsBuilt
            | DesignFeatureKind::MotionLink
            | DesignFeatureKind::GeometricRelationship
    );
    if relation || word != scope.source_kind_name() || paste_copy::owned(scope) {
        losses.push(composed_name_loss(scope, &name));
    }
    name
}

pub(crate) fn stored_name(scope: &DesignParameterScope) -> Option<String> {
    scope
        .display_name
        .clone()
        .or_else(|| scope.label.as_ref().map(|label| label.value.clone()))
        .or_else(|| match &scope.item_name {
            Some(DesignItemName::Stored(name)) => Some(name.value.clone()),
            Some(DesignItemName::Numbered { .. }) | None => None,
        })
        .or_else(|| paste_copy::timeline_name(scope))
}

pub(crate) fn composed_name_loss(scope: &DesignParameterScope, name: &str) -> LossNote {
    F3dLossCode::FeatureConstructionNameComposed.note(format!(
        "{} scope {} stores no name and takes the composed name {name:?}; Fusion composes a default name in the language of the reading session.",
        scope.kind_name(),
        scope.id
    ))
}

/// The loss notes of the assumptions under which the feature that `subject`
/// names is read from `flags`. `stateless` tells whether the feature commits
/// no history state (f3d.md §3.1, "In every form, the state bytes").
pub(crate) fn tail_flag_assumption_notes(
    flags: &DesignScopeTailFlags,
    subject: &str,
    stateless: bool,
) -> Vec<LossNote> {
    let wide = flags.wide_state.map(|state| {
        let state = state.into_inner();
        let bytes = (0..3)
            .filter(|byte| state[*byte] > 1)
            .map(|byte| format!("{} at state byte {byte}", state[byte]))
            .collect::<Vec<_>>()
            .join(" and ");
        F3dLossCode::FeatureStateByteAboveOne.note(format!(
            "{subject} stores {bytes}; a state byte that is not zero is read as set (open item DR-1032)"
        ))
    });
    let assumed = flags.unevaluated || !(flags.rolled_back || stateless);
    let active = (flags.no_result && assumed && !flags.suppressed()).then(|| {
        let code = if flags.unevaluated {
            F3dLossCode::FeatureUnevaluatedStateAssumed
        } else {
            F3dLossCode::FeatureNoResultActiveAssumed
        };
        code.note(format!(
            "{subject} stores the no-result flag and no suppression state byte; it is read as an active feature with no current result"
        ))
    });
    wide.into_iter().chain(active).collect()
}

pub(crate) fn suppressed(scope: &DesignParameterScope, losses: &mut Vec<LossNote>) -> bool {
    if let Some(flags) = scope.tail_flags {
        losses.extend(tail_flag_assumption_notes(
            &flags,
            &format!("scope {}", scope.id),
            scope.commits_no_history_state(),
        ));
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

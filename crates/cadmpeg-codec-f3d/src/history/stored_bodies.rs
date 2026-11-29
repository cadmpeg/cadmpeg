// SPDX-License-Identifier: Apache-2.0
//! Bind stored-body scopes and report unresolved construction semantics.

use cadmpeg_ir::features::selections::BodySelection;
use cadmpeg_ir::features::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::Body;
use std::collections::HashMap;

use crate::loss::F3dLossCode;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

pub(super) struct ActiveBodies<'a> {
    by_slot: HashMap<i64, Vec<&'a BodyId>>,
    unqualified_source: Option<&'a str>,
}

impl<'a> ActiveBodies<'a> {
    pub(super) fn new(bodies: &'a [Body], primary_brep: Option<&'a str>) -> Self {
        let mut by_slot = HashMap::<i64, Vec<&BodyId>>::new();
        for body in bodies {
            if let Some(slot) = super::body_closures::stable_ref(body.id.as_str()) {
                by_slot.entry(slot).or_default().push(&body.id);
            }
        }
        Self {
            by_slot,
            unqualified_source: primary_brep
                .and_then(|name| name.rsplit('/').next())
                .and_then(|name| name.strip_prefix("BREP.")),
        }
    }

    /// Whether `body` belongs to `source`. An unqualified solid identity joins
    /// every source. An unqualified saved edge joins the primary BREP only.
    fn in_source(&self, body: &BodyId, source: Option<&str>) -> bool {
        let Some(source) = source else {
            return true;
        };
        let id = body.as_str();
        if id.starts_with("f3d:brep:entity#") {
            true
        } else if id.starts_with("f3d:brep:") {
            self.unqualified_source == Some(source)
        } else {
            super::face_resolution::entity_in_brep_source(id, source)
        }
    }

    /// The one identity at `slot` in `source`. Several identities leave the
    /// slot unresolved, whatever their kinds.
    fn unique_member(&self, slot: i64, source: Option<&str>) -> Option<&'a BodyId> {
        let mut matches = self
            .by_slot
            .get(&slot)?
            .iter()
            .copied()
            .filter(|body| self.in_source(body, source));
        let body = matches.next()?;
        (!matches.any(|candidate| candidate != body)).then_some(body)
    }

    /// Whether the only body at `slot` in `source` is a saved free edge.
    pub(super) fn is_saved_edge(&self, slot: i64, source: Option<&str>) -> bool {
        source.is_some()
            && self
                .unique_member(slot, source)
                .is_some_and(cadmpeg_asm::brep::emit::is_saved_free_edge_body)
    }

    /// The one active result body at `slot` in `source`.
    pub(super) fn owner_body(&self, slot: i64, source: Option<&str>) -> Option<&'a BodyId> {
        self.unique_member(slot, source)
            .filter(|body| !cadmpeg_asm::brep::emit::is_saved_free_edge_body(body))
    }

    /// Whether `slot` has an active result body or an ambiguous identity in `source`.
    pub(super) fn contains_in_source(&self, slot: i64, source: Option<&str>) -> bool {
        !self.is_saved_edge(slot, source)
            && self
                .by_slot
                .get(&slot)
                .is_some_and(|bodies| bodies.iter().any(|body| self.in_source(body, source)))
    }

    /// The result bodies at `slots`. A saved free edge is not a result body.
    pub(super) fn resolve(
        &self,
        slots: &[i64],
        source: Option<&str>,
    ) -> Option<cadmpeg_ir::features::selections::DistinctMembers<BodyId>> {
        let mut bodies = Vec::new();
        for slot in slots {
            let body = self.unique_member(*slot, source)?;
            if cadmpeg_asm::brep::emit::is_saved_free_edge_body(body) {
                return None;
            }
            bodies.push(body.clone());
        }
        bodies.try_into().ok()
    }
}

pub(super) fn bound_result_bodies(
    feature: &Feature,
) -> Option<&cadmpeg_ir::features::selections::DistinctMembers<BodyId>> {
    match feature.evaluation.definition() {
        FeatureDefinition::Operation(FeatureOperation::BaseFeature {
            bodies: BodySelection::Resolved { bodies, .. },
        }) => Some(bodies),
        _ => None,
    }
}

pub(super) fn has_stored_outputs(feature: &Feature, scope: &DesignParameterScope) -> bool {
    use cadmpeg_ir::features::selections::InsertedBodies;

    bound_result_bodies(feature).is_some()
        || matches!(
            feature.evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::InsertBodies {
                bodies: InsertedBodies::Resolved { .. },
            })
        )
        || (scope.kind() == DesignFeatureKind::BaseFeature
            && matches!(
                feature.evaluation.definition(),
                FeatureDefinition::Operation(FeatureOperation::MoveBody { .. })
            ))
}

fn is_base_feature_scope(feature: &Feature, scopes: &[DesignParameterScope]) -> bool {
    feature
        .native_ref
        .as_deref()
        .and_then(|id| scopes.iter().find(|scope| scope.id == id))
        .is_some_and(|scope| scope.kind() == DesignFeatureKind::BaseFeature)
}

/// The bodies that a Base Feature scope's feature produces at its own
/// state: its resolved stored bodies, or the copies that a paste into
/// another component inserts.
pub(super) fn base_feature_result_bodies<'a>(
    feature: &'a Feature,
    scopes: &[DesignParameterScope],
) -> Option<&'a [BodyId]> {
    if let Some(bodies) = bound_result_bodies(feature) {
        return Some(bodies.as_slice());
    }
    (matches!(
        feature.evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::InsertBodies { .. })
    ) && is_base_feature_scope(feature, scopes))
    .then(|| feature.evaluation.outputs().as_slice())
}

pub(super) fn bind_history_outputs(
    feature: &mut Feature,
    scope: &DesignParameterScope,
    slots: &[i64],
    source: Option<&str>,
    active: &ActiveBodies<'_>,
) -> bool {
    if scope.kind() != DesignFeatureKind::BaseFeature
        && !crate::records::feature::derived_base::is_derived_base(scope)
    {
        return false;
    }
    let native = match feature.evaluation.definition() {
        FeatureDefinition::Operation(FeatureOperation::Native { .. }) => scope.id.clone(),
        FeatureDefinition::Operation(FeatureOperation::BaseFeature {
            bodies: BodySelection::Native(native),
        }) => native.clone(),
        _ => return false,
    };
    if scope
        .base_feature_construction()
        .is_some_and(|construction| construction.body_entity_suffixes().len() != slots.len())
    {
        return false;
    }
    let Some(bodies) = active.resolve(slots, source) else {
        return false;
    };
    feature.evaluation.set_outputs(bodies);
    feature
        .evaluation
        .set_definition(FeatureDefinition::Operation(
            FeatureOperation::BaseFeature {
                bodies: BodySelection::Native(native),
            },
        ));
    true
}

pub(super) fn finalize_body_sets(feature: &mut Feature, base_scope: Option<&str>) {
    if let Some(bodies) = bound_result_bodies(feature) {
        let outputs = bodies.clone();
        feature.evaluation.set_outputs(outputs);
        return;
    }
    if let Some(scope) = base_scope {
        if matches!(
            feature.evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::Native { .. })
        ) {
            feature
                .evaluation
                .set_definition(FeatureDefinition::Operation(
                    FeatureOperation::BaseFeature {
                        bodies: BodySelection::Native(scope.to_owned()),
                    },
                ));
        }
        return;
    }
    if matches!(
        feature.evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::BaseFeature {
            bodies: BodySelection::Native(_) | BodySelection::Unresolved,
        })
    ) {
        feature
            .evaluation
            .set_definition(FeatureDefinition::Operation(FeatureOperation::Native {
                kind: "Base Feature".into(),
                parameters: std::collections::BTreeMap::default(),
            }));
    }
}

pub(crate) fn losses(
    features: &[Feature],
    scopes: &[DesignParameterScope],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let mut losses = Vec::new();
    for scope in scopes {
        let feature = features
            .iter()
            .find(|feature| feature.native_ref.as_deref() == Some(scope.id.as_str()))
            .or_else(|| {
                crate::records::feature::derived_base::group_feature(features, scopes, scope)
            });
        match scope.kind_name() {
            "Base Feature" => {
                let selection = match feature.map(|feature| feature.evaluation.definition()) {
                    Some(FeatureDefinition::Operation(FeatureOperation::MoveBody { .. })) => {
                        losses.push(F3dLossCode::FeaturePasteCopyPlacementAssumed.note(format!(
                            "{} pastes copies with zero translation and no rotation; the paste stores no placement.",
                            scope.id
                        )));
                        continue;
                    }
                    Some(FeatureDefinition::Operation(FeatureOperation::InsertBodies {
                        ..
                    })) => {
                        continue;
                    }
                    Some(FeatureDefinition::Operation(FeatureOperation::BaseFeature {
                        bodies,
                    })) => Some(bodies),
                    _ => None,
                };
                if let Some(BodySelection::Resolved { bodies, .. }) = selection {
                    if bodies.is_empty() {
                        losses.push(F3dLossCode::FeatureStoredBodiesEmpty.note(format!(
                            "{} has an empty stored-body set and is a no-op.",
                            scope.id
                        )));
                    } else {
                        losses.push(F3dLossCode::FeatureStoredBodiesRecipeAbsent.note(format!(
                            "{} supplies stored bodies without a construction recipe.",
                            scope.id
                        )));
                    }
                } else {
                    losses.push(F3dLossCode::FeatureStoredBodiesUnbound.note(format!(
                        "{} has no complete unique stored-body binding.",
                        scope.id
                    )));
                }
            }
            "Derived Base Feature" | "DerivedBaseFeature" => {
                if scope
                    .derived_base_source
                    .as_ref()
                    .is_some_and(|source| source.snapshot.is_some())
                    && feature.is_some()
                {
                    losses.push(F3dLossCode::FeatureStoredBodiesRecipeAbsent.note(format!(
                        "{} supplies the captured derived result body.",
                        scope.id
                    )));
                    continue;
                }
                let stored = feature.and_then(|feature| match feature.evaluation.definition() {
                    FeatureDefinition::Operation(FeatureOperation::BaseFeature {
                        bodies: BodySelection::Resolved { bodies, .. },
                    }) => Some(bodies.is_empty()),
                    _ => None,
                });
                match stored {
                    Some(true) => losses.push(F3dLossCode::FeatureStoredBodiesEmpty.note(format!(
                        "{} has an empty stored-body set and is a no-op.",
                        scope.id
                    ))),
                    Some(false) => losses.push(F3dLossCode::FeatureDerivedBaseUnresolved.note(format!(
                        "{} retains its result bodies as a stored snapshot; its derived source and frame remain unresolved.",
                        scope.id
                    ))),
                    None => losses.push(F3dLossCode::FeatureDerivedBaseUnresolved.note(format!(
                        "{} retains its native derived source and frame.",
                        scope.id
                    ))),
                }
            }
            "BoxPrimitive" if scope.payload().is_uninterpreted() => {
                losses.push(F3dLossCode::FeatureBoxPrimitiveUnresolved.note(format!(
                    "{} has no fully decoded box dimensions and local frame.",
                    scope.id
                )));
            }
            _ => {}
        }
    }
    losses
}

#[cfg(test)]
mod tests;

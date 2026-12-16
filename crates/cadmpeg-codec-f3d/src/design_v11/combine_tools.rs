// SPDX-License-Identifier: Apache-2.0
//! The bodies of inserted designs that the tools of a `Combine` name
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{PickContext, Picked};
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::F3dLossCode;
use crate::records::bodies::BodyVisibility;
use crate::records::feature::combine::{
    DesignCombineBodySelection, DesignCombineLegacyExternalBodyIdentity, DesignCombineOperation,
};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::xref::XrefReference;

/// The designs that an archive inserts and the records that name their bodies.
pub(super) struct Inserted<'a> {
    pub(super) references: &'a [XrefReference],
    pub(super) visibilities: &'a [BodyVisibility],
    pub(super) definitions: &'a [ProductDefinition],
    pub(super) occurrences: &'a [Occurrence],
    /// The bodies that the current state of each design scope holds.
    pub(super) current: BTreeMap<ProductDefinitionId, BTreeSet<BodyId>>,
}

/// The body of an inserted design that one tool names.
struct Tool<'a> {
    occurrence: &'a OccurrenceId,
    prototype: &'a ProductDefinitionId,
    body: &'a BodyId,
    context: PickContext,
}

/// The identity of the body of another design that `tool` names.
fn external(tool: &DesignCombineBodySelection) -> Option<String> {
    match (&tool.external_identity, &tool.legacy_external_identity) {
        (Some(identity), None) => Some(crate::record_ids::neutral_combine_external_body_id(
            identity,
        )),
        (None, Some(identity)) => Some(crate::record_ids::neutral_combine_legacy_external_body_id(
            identity,
        )),
        _ => None,
    }
}

/// The loss for a Combine `feature` with a legacy selector whose tools the
/// selectors do not tell apart: one tool stores no cross-document selector, or
/// two selectors have one identity.
pub(super) fn refusal(feature: &FeatureId, operation: &DesignCombineOperation) -> Option<LossNote> {
    let mut identities = BTreeSet::new();
    let legacy = operation
        .tools
        .iter()
        .any(|tool| tool.legacy_external_identity.is_some());
    let distinct = operation
        .tools
        .iter()
        .all(|tool| external(tool).is_some_and(|identity| identities.insert(identity)));
    (legacy && !distinct).then(|| {
        F3dLossCode::FeatureCombineToolExternalBodyUnbound.note(format!(
            "Combine {feature}: the legacy cross-document tool selectors name one body twice or mix with tools of the same design; the design does not state the body of another design that a tool names"
        ))
    })
}

/// The sole item of `items`, or the `reason` for their count.
fn one<T>(
    items: impl Iterator<Item = T>,
    reason: impl FnOnce(usize) -> String,
) -> Result<T, String> {
    let items = items.collect::<Vec<_>>();
    <[T; 1]>::try_from(items)
        .map(|[item]| item)
        .map_err(|items| reason(items.len()))
}

impl Inserted<'_> {
    /// State in `picks`, the picks of the tools of `operation`, the bodies of
    /// the inserted designs that the tools name. `context` gives the context
    /// of a pick of `feature` in an occurrence.
    pub(super) fn state(
        &self,
        (feature, scope): (&FeatureId, &DesignParameterScope),
        operation: &DesignCombineOperation,
        context: impl Fn(&OccurrenceId) -> Option<PickContext>,
        picks: &mut [Picked],
    ) -> Option<LossNote> {
        if !operation.tools.iter().any(|tool| external(tool).is_some()) {
            return None;
        }
        let unbound = |reason: String| {
            F3dLossCode::FeatureCombineToolExternalBodyUnbound.note(format!(
                "Combine {feature}: {reason}; the design does not state the body of another design that a tool names"
            ))
        };
        let tools = match self.tools(scope, operation, context) {
            Ok(tools) => tools,
            Err(reason) => return Some(unbound(reason)),
        };
        for (pick, tool) in picks.iter_mut().zip(&tools) {
            pick.context = Some(tool.context.clone());
        }
        let stray = tools.iter().find(|tool| {
            !self
                .current
                .get(tool.prototype)
                .is_some_and(|bodies| bodies.contains(tool.body))
        });
        if let Some(tool) = stray {
            return Some(unbound(format!(
                "no current state of {} holds the body {}",
                tool.prototype, tool.body
            )));
        }
        for (pick, tool) in picks.iter_mut().zip(&tools) {
            pick.resolved = Some(vec![EntityRef::Body(tool.body.clone())]);
        }
        let bound = tools
            .iter()
            .map(|tool| format!("{} of occurrence {}", tool.body, tool.occurrence))
            .collect::<Vec<_>>();
        Some(
            F3dLossCode::FeatureCombineToolExternalFinalStateAssumed.note(format!(
                "Combine {feature}: the tool bodies are the final bodies {}",
                bound.join(", ")
            )),
        )
    }

    /// The bodies that the tools of `operation` name, in tool order.
    fn tools(
        &self,
        scope: &DesignParameterScope,
        operation: &DesignCombineOperation,
        context: impl Fn(&OccurrenceId) -> Option<PickContext>,
    ) -> Result<Vec<Tool<'_>>, String> {
        let mut tools = Vec::<Tool<'_>>::new();
        for selection in operation.tools.iter() {
            let (None, Some(identity)) = (
                &selection.external_identity,
                &selection.legacy_external_identity,
            ) else {
                return Err(format!(
                    "tool record {} stores a selector other than a legacy cross-document selector",
                    selection.record_index
                ));
            };
            let tool = self.tool(scope, identity, &context)?;
            if tools
                .iter()
                .any(|found| (found.occurrence, found.body) == (tool.occurrence, tool.body))
            {
                return Err(format!("two tools name the body {}", tool.body));
            }
            tools.push(tool);
        }
        Ok(tools)
    }

    fn tool(
        &self,
        scope: &DesignParameterScope,
        identity: &DesignCombineLegacyExternalBodyIdentity,
        context: &impl Fn(&OccurrenceId) -> Option<PickContext>,
    ) -> Result<Tool<'_>, String> {
        let member = crate::ids::member_key(&scope.id);
        let reference = one(
            self.references.iter().filter(|reference| {
                crate::ids::member_key(&reference.id) == member
                    && reference.placement_source.as_ref().is_some_and(|source| {
                        crate::xref::legacy_source_occurrence_identity(&source.frame_bytes)
                            == Some(identity.source_occurrence_identity)
                    })
            }),
            |count| {
                format!(
                    "{count} occurrence placements of its document store the source occurrence identity {}",
                    identity.source_occurrence_identity
                )
            },
        )?;
        let occurrence = one(
            self.occurrences.iter().filter(|occurrence| {
                occurrence
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    == Some(reference.id.as_str())
            }),
            |count| format!("{count} occurrences project the reference {}", reference.id),
        )?;
        let definition = one(
            self.definitions
                .iter()
                .filter(|definition| definition.id == occurrence.prototype),
            |count| {
                format!(
                    "{count} product definitions have the identity {} of the prototype of occurrence {}",
                    occurrence.prototype, occurrence.id
                )
            },
        )?;
        let bodies = self
            .visibilities
            .iter()
            .filter(|visibility| {
                visibility.browser_node_entity == identity.browser_node_entity
                    && definition.bodies.contains(&visibility.body)
            })
            .map(|visibility| &visibility.body)
            .collect::<BTreeSet<_>>();
        let body = one(bodies.into_iter(), |count| {
            format!(
                "{count} bodies of {} have the browser-node entity {}",
                definition.id, identity.browser_node_entity
            )
        })?;
        let Some(context) = context(&occurrence.id) else {
            return Err(format!(
                "neither the component of the feature nor the definition of its scope places occurrence {}",
                occurrence.id
            ));
        };
        Ok(Tool {
            occurrence: &occurrence.id,
            prototype: &definition.id,
            body,
            context,
        })
    }
}

#[cfg(test)]
mod tests;

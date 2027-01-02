// SPDX-License-Identifier: Apache-2.0
//! The bodies of inserted designs that the tools of a `Combine` name
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{OccurrencePath, PickContext, PickTarget, Picked};
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition};
use cadmpeg_ir::report::loss::LossNote;

use super::joint::Places;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::ids::{member_definition_key, member_key};
use cadmpeg_f3d_native::records::bodies::BodyVisibility;
use cadmpeg_f3d_native::records::feature::combine::{
    DesignCombineBodySelection, DesignCombineLegacyExternalBodyIdentity, DesignCombineOperation,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::sketch_links::PersistentSubentityTag;
use cadmpeg_f3d_native::records::xref::XrefReference;

pub(super) struct Inserted<'a> {
    pub(super) references: &'a [XrefReference],
    pub(super) visibilities: &'a [BodyVisibility],
    pub(super) definitions: &'a [ProductDefinition],
    pub(super) occurrences: &'a [Occurrence],
    pub(super) places: &'a Places<'a>,
    /// The Design assets of the documents in the container, in lowercase, where
    /// each one is known.
    pub(super) assets: Option<&'a BTreeSet<String>>,
    pub(super) current: BTreeMap<ProductDefinitionId, BTreeSet<BodyId>>,
    /// The persistent names of the faces, where an Extrude names one of an
    /// inserted design.
    pub(super) face_tags: &'a [PersistentSubentityTag],
    pub(super) geometry: &'a Topology,
}

struct Tool<'a> {
    occurrence: &'a OccurrenceId,
    prototype: &'a ProductDefinitionId,
    body: &'a BodyId,
    context: PickContext,
}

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

/// The asset GUID of the design that the cross-document selector of `tool`
/// names.
fn selector_asset(tool: &DesignCombineBodySelection) -> Option<&str> {
    let linked = tool.external_identity.as_ref();
    let legacy = tool.legacy_external_identity.as_ref();
    linked
        .map(|identity| identity.selector().selector_asset_id.as_str())
        .or_else(|| legacy.map(|identity| identity.selector_asset_id.as_str()))
}

fn not_contained(tool: &DesignCombineBodySelection) -> String {
    format!(
        "the design that tool record {} names is not in the container",
        tool.record_index
    )
}

/// The loss for a Combine `feature` of a document that inserts no design, where
/// a tool selector names a design other than those with the assets `held` and the
/// pick of the tool in `picks` states no body.
pub(super) fn absent(
    feature: &FeatureId,
    operation: &DesignCombineOperation,
    picks: &[Picked],
    held: Option<&BTreeSet<String>>,
) -> Option<LossNote> {
    let (tool, _) = operation.tools.iter().zip(picks).find(|(tool, pick)| {
        selector_asset(tool).is_some_and(|asset| {
            held.is_none_or(|held| !held.contains(&asset.to_ascii_lowercase()))
        }) && matches!(pick.target, PickTarget::Native { .. })
            && pick.resolved.is_none()
            && pick.witness.is_none()
    })?;
    Some(F3dLossCode::FeatureCombineToolExternalBodyUnbound.note(format!(
        "Combine {feature}: {}; the design does not state the body of another design that a tool names",
        not_contained(tool)
    )))
}

fn one<T>(
    items: impl Iterator<Item = T>,
    reason: impl FnOnce(usize) -> String,
) -> Result<T, String> {
    let items = items.collect::<Vec<_>>();
    <[T; 1]>::try_from(items)
        .map(|[item]| item)
        .map_err(|items| reason(items.len()))
}

/// `context` with the steps `inner` below the instance that it reaches.
fn within(context: PickContext, inner: OccurrencePath) -> PickContext {
    if inner.0.is_empty() {
        return context;
    }
    match context {
        PickContext::Occurrence(mut path) => {
            path.0.extend(inner.0);
            PickContext::Occurrence(path)
        }
        PickContext::InContext {
            assembly,
            own,
            target,
        } => {
            let mut path = target.unwrap_or_else(|| OccurrencePath(Vec::new()));
            path.0.extend(inner.0);
            PickContext::InContext {
                assembly,
                own,
                target: Some(path),
            }
        }
        definition @ PickContext::Definition(_) => definition,
    }
}

impl Inserted<'_> {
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
            F3dLossCode::FeatureCombineToolExternalFinalStateAssumed
                .note(format!(
                    "Combine {feature}: the tool bodies are the final bodies {}",
                    bound
                        .iter()
                        .collect::<crate::loss::named_records::NamedRecords>()
                ))
                .with_entity(feature.as_str()),
        )
    }

    fn tools(
        &self,
        scope: &DesignParameterScope,
        operation: &DesignCombineOperation,
        context: impl Fn(&OccurrenceId) -> Option<PickContext>,
    ) -> Result<Vec<Tool<'_>>, String> {
        let mut tools = Vec::<Tool<'_>>::new();
        for selection in operation.tools.iter() {
            let named = match (
                &selection.external_identity,
                &selection.legacy_external_identity,
            ) {
                (None, Some(identity)) => self.tool(scope, identity, &context),
                _ => Err(format!(
                    "tool record {} stores a selector other than a legacy cross-document selector",
                    selection.record_index
                )),
            };
            let tool = named.map_err(|reason| match selector_asset(selection) {
                Some(asset) if self.lacks(asset) => not_contained(selection),
                _ => reason,
            })?;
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

    /// Whether no document in the container has the Design asset `asset`.
    fn lacks(&self, asset: &str) -> bool {
        self.assets
            .is_some_and(|assets| !assets.contains(&asset.to_ascii_lowercase()))
    }

    fn tool(
        &self,
        scope: &DesignParameterScope,
        identity: &DesignCombineLegacyExternalBodyIdentity,
        context: &impl Fn(&OccurrenceId) -> Option<PickContext>,
    ) -> Result<Tool<'_>, String> {
        let member = member_key(&scope.id);
        let reference = one(
            self.references.iter().filter(|reference| {
                member_key(&reference.id) == member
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
        let named = self
            .visibilities
            .iter()
            .filter(|visibility| visibility.browser_node_entity == identity.browser_node_entity);
        let mut bodies = named
            .clone()
            .map(|visibility| &visibility.body)
            .filter(|body| definition.bodies.contains(body))
            .collect::<BTreeSet<_>>();
        if let Some(key) =
            member_definition_key(definition.id.as_str()).filter(|_| bodies.is_empty())
        {
            bodies = named
                .filter(|visibility| member_key(visibility.id()) == Some(key))
                .map(|visibility| &visibility.body)
                .collect();
        }
        let body = one(bodies.into_iter(), |count| {
            format!(
                "{count} bodies of {} have the browser-node entity {}",
                definition.id, identity.browser_node_entity
            )
        })?;
        let inner = self.inside(definition, body)?;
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
            context: within(context, inner),
        })
    }

    /// The path from `definition` to its one component that holds `body`.
    fn inside(
        &self,
        definition: &ProductDefinition,
        body: &BodyId,
    ) -> Result<OccurrencePath, String> {
        if definition.bodies.contains(body) {
            return Ok(OccurrencePath(Vec::new()));
        }
        let holders = self
            .definitions
            .iter()
            .filter(|holder| holder.bodies.contains(body))
            .map(|holder| &holder.id)
            .collect::<BTreeSet<_>>();
        let paths = self
            .places
            .occurrences
            .iter()
            .filter(|occurrence| holders.contains(&occurrence.prototype))
            .map(|occurrence| self.places.every_path(&occurrence.id, &definition.id, 1))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| format!("several places of {} hold the body {body}", definition.id))?;
        one(paths.into_iter().flatten(), |count| {
            format!("{count} places of {} hold the body {body}", definition.id)
        })
    }
}

#[cfg(test)]
mod tests;

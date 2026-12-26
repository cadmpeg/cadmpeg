// SPDX-License-Identifier: Apache-2.0
//! The bodies that new-body extrusions and boundary patches generate, stated
//! as names of the current geometry ([spec §13](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/inventor.md#13-feature-records)).

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{GenerationRole, NameEntry, NameKind, TopoName};
use cadmpeg_ir::design::options::Boolean;
use cadmpeg_ir::design::refs::{EntityRef, Member, Position, RecordRef};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::CadIr;

use crate::feature::result::FeatureResult;

pub(crate) fn project(ir: &mut CadIr, results: &[FeatureResult], bodies: &HashMap<String, BodyId>) {
    let Some(scope) = ir.design.scopes.first() else {
        return;
    };
    let Some(Position::After(Member::Feature(last))) =
        scope.current.first().map(|state| state.at.clone())
    else {
        return;
    };
    let at = Position::After(Member::Feature(last.clone()));
    let Some(Container::Ordered { members, .. }) = super::timeline_of(ir, &at) else {
        return;
    };
    let Some(end) = members
        .iter()
        .position(|member| member == &Member::Feature(last.clone()))
    else {
        return;
    };
    let Ok(state) = ir.resolved_current_state(&scope.definition, &at) else {
        return;
    };
    let held = state
        .records()
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<std::collections::HashSet<_>>();
    let mut claims = BTreeMap::<BodyId, Vec<_>>::new();
    for result in results {
        let [wrapper] = result.bodies.as_slice() else {
            continue;
        };
        let Some(body) = bodies.get(wrapper.as_str()) else {
            continue;
        };
        let Some(feature) = ir
            .design
            .features
            .iter()
            .find(|feature| feature.id == result.output_of)
        else {
            continue;
        };
        let creates_body = match &feature.definition.operation {
            FeatureOperation::Extrude(extrude) => {
                matches!(extrude.output.boolean, Some(Boolean::NewBody))
            }
            FeatureOperation::Patch(patch) => {
                matches!(patch.output.boolean, Some(Boolean::NewBody))
            }
            _ => false,
        };
        if !creates_body {
            continue;
        }
        let placed = members
            .iter()
            .position(|member| member == &Member::Feature(feature.id.clone()));
        if placed.is_some_and(|index| index <= end) {
            claims.entry(body.clone()).or_default().push(&feature.id);
        }
    }
    let mut named = BTreeMap::new();
    for (body, features) in claims {
        let [feature] = features.as_slice() else {
            continue;
        };
        let entity = EntityRef::Body(body.clone());
        if !held.contains(&body) || ir.design.names.entries().contains_key(&entity) {
            continue;
        }
        named.insert(
            entity,
            NameEntry {
                name: Some(TopoName::Generated {
                    kind: NameKind::Body,
                    feature: (*feature).clone(),
                    role: Some(GenerationRole::Body),
                    generator: None,
                    index: None,
                }),
                ..NameEntry::new()
            },
        );
    }
    if named.is_empty() {
        return;
    }
    for evaluation in &mut ir.design.evaluations {
        let Some(content) = evaluation.content.as_mut() else {
            continue;
        };
        for entity in named.keys() {
            let EntityRef::Body(body) = entity else {
                continue;
            };
            if content
                .delta
                .removed
                .contains(&RecordRef::Body(body.clone()))
            {
                content.delta.names.entry(entity.clone()).or_insert(None);
            }
        }
    }
    let mut entries = ir.design.names.entries().clone();
    entries.extend(named);
    ir.design.names = entries.into();
}

#[cfg(test)]
mod tests;

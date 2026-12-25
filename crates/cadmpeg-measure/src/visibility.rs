// SPDX-License-Identifier: Apache-2.0
//! Body display state in the selected assembly instances.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::display::DisplayIndex;
use cadmpeg_ir::ids::{BodyId, OccurrenceId};
use cadmpeg_ir::products::{instance_bodies, owner, Occurrence, ProductDefinition};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::CadIr;

use crate::Selection;

/// Effective display state of one placed instance `(body, chain)`.
pub(crate) fn body_instance(
    ir: &CadIr,
    body: &BodyId,
    chain: &[&OccurrenceId],
    ctx: &DecodeContext<'_>,
) -> Result<Option<bool>, CodecError> {
    ctx.charge_entities(1, "measure visibility body")?;
    let path = chain.iter().copied().cloned().collect::<OccurrencePath>();
    let target = InstanceTarget {
        entity: AppearanceTarget::Body(body.clone()),
        path: (!path.0.is_empty()).then_some(path),
        state: None,
    };
    Ok(ir.effective_visibility(&target).ok())
}

pub(crate) fn bodies<'ir>(
    ir: &'ir CadIr,
    selection: &Selection,
    ctx: &DecodeContext<'_>,
) -> Result<HashMap<&'ir str, Option<bool>>, CodecError> {
    let definitions: HashMap<_, _> = ir
        .model
        .product_definitions
        .iter()
        .map(|definition| (&definition.id, definition))
        .collect();
    let occurrences: HashMap<_, _> = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| (&occurrence.id, occurrence))
        .collect();
    // Each entry: the definition that the path starts in, the definition
    // that the last instance of the path places, and the path.
    let mut pending: Vec<(&ProductDefinition, &ProductDefinition, Vec<&Occurrence>)> = Vec::new();
    if let Some(id) = &selection.occurrence {
        let above = selection
            .occurrence_above
            .iter()
            .map(|id| occurrences.get(id).copied())
            .collect::<Option<Vec<_>>>();
        if let Some(path) = above
            .and_then(|above| crate::occurrence::chain(ir, &above, occurrences.get(id).copied()?))
        {
            let from = path
                .first()
                .and_then(|step| owner(&ir.model.product_definitions, &step.id));
            let definition = path
                .last()
                .and_then(|step| definitions.get(&step.prototype));
            if let (Some(from), Some(definition)) = (from, definition) {
                pending.push((from, *definition, path));
            }
        }
    } else {
        let placed: HashSet<_> = occurrences.values().map(|entry| &entry.prototype).collect();
        pending.extend(
            definitions
                .values()
                .filter(|definition| definition.is_root() || !placed.contains(&definition.id))
                .map(|definition| (*definition, *definition, Vec::new())),
        );
    }
    let display = DisplayIndex::of(ir);
    let mut out = HashMap::new();
    while let Some((from, definition, path)) = pending.pop() {
        ctx.charge_entities(1, "measure visibility instance")?;
        let shown = instance_bodies(from, &path, |id| definitions.get(id).copied())
            .unwrap_or(&definition.bodies);
        let steps = path
            .iter()
            .map(|step| step.id.clone())
            .collect::<OccurrencePath>();
        for body in shown {
            if out.get(body.as_str()) == Some(&Some(true)) {
                continue;
            }
            ctx.charge_entities(1, "measure visibility body")?;
            let visible = if path.is_empty() {
                Some(display.is_shown(body))
            } else {
                let target = InstanceTarget {
                    entity: AppearanceTarget::Body(body.clone()),
                    path: Some(steps.clone()),
                    state: None,
                };
                ir.effective_visibility(&target).ok()
            };
            out.entry(body.as_str())
                .and_modify(|held| *held = either(*held, visible))
                .or_insert(visible);
        }
        for id in &definition.occurrences {
            let Some(&occurrence) = occurrences.get(id) else {
                continue;
            };
            let Some(child) = definitions.get(&occurrence.prototype) else {
                continue;
            };
            if path.iter().any(|step| &step.id == id) {
                continue;
            }
            let mut next = path.clone();
            next.push(occurrence);
            pending.push((from, *child, next));
        }
    }
    for body in &ir.geometry.bodies {
        out.entry(body.id.as_str())
            .or_insert_with(|| Some(display.is_shown(&body.id)));
    }
    Ok(out)
}

fn either(left: Option<bool>, right: Option<bool>) -> Option<bool> {
    match (left, right) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests;

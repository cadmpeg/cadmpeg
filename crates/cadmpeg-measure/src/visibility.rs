// SPDX-License-Identifier: Apache-2.0
//! Body display state in the selected assembly instances.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::display::DisplayIndex;
use cadmpeg_ir::ids::{BodyId, OccurrenceId};
use cadmpeg_ir::products::{owner, Occurrence, ProductDefinition};
use cadmpeg_ir::queries::DisplayQueries;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::CadIr;

use crate::instances::{owned_occurrences, path_cycles, resolve_shown_bodies};
use crate::{fast_map_with_capacity, FastMap, Selection};

pub(crate) fn body_instance(
    display: &DisplayQueries<'_>,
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
    Ok(display.visibility(&target).ok())
}

pub(crate) fn bodies<'ir>(
    ir: &'ir CadIr,
    selection: &Selection,
    ctx: &DecodeContext<'_>,
) -> Result<HashMap<&'ir str, Option<bool>>, CodecError> {
    let mut definitions: FastMap<&'ir str, &'ir ProductDefinition> =
        fast_map_with_capacity(ir.model.product_definitions.len());
    for definition in &ir.model.product_definitions {
        definitions.insert(definition.id.as_str(), definition);
    }
    let mut occurrences: FastMap<&'ir str, &'ir Occurrence> =
        fast_map_with_capacity(ir.model.occurrences.len());
    for occurrence in &ir.model.occurrences {
        occurrences.insert(occurrence.id.as_str(), occurrence);
    }
    // Each entry: the definition that the path starts in, the definition
    // that the last instance of the path places, and the path.
    let mut pending: Vec<(&ProductDefinition, &ProductDefinition, Vec<&Occurrence>)> = Vec::new();
    if let Some(id) = &selection.occurrence {
        let above = selection
            .occurrence_above
            .iter()
            .map(|id| occurrences.get(id.as_str()).copied())
            .collect::<Option<Vec<_>>>();
        if let Some(path) = above.and_then(|above| {
            crate::occurrence::chain(ir, &above, occurrences.get(id.as_str()).copied()?)
        }) {
            let from = path
                .first()
                .and_then(|step| owner(&ir.model.product_definitions, &step.id));
            let definition = path
                .last()
                .and_then(|step| definitions.get(step.prototype.as_str()));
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
    let placed = DisplayQueries::of(ir);
    let mut out = HashMap::new();
    while let Some((from, definition, path)) = pending.pop() {
        ctx.charge_entities(1, "measure visibility instance")?;
        let shown = resolve_shown_bodies(from, definition, &path, &definitions);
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
                placed.visibility(&target).ok()
            };
            out.entry(body.as_str())
                .and_modify(|held| *held = either(*held, visible))
                .or_insert(visible);
        }
        for occurrence in owned_occurrences(definition, &occurrences) {
            let Some(child) = definitions.get(occurrence.prototype.as_str()) else {
                continue;
            };
            let mut next = path.clone();
            next.push(occurrence);
            if path_cycles(&next) {
                continue;
            }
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

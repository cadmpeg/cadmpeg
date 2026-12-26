// SPDX-License-Identifier: Apache-2.0
//! Bind the tools of a `Combine` that belong to another component than its
//! target.

use super::binding_histories::BindingHistories;
use super::body_recipe_operands::{
    bind_body_recipe_operand_history_candidates, body_link_length_assumed, recipe_identity,
    recipes_by_id, LastBodyLinks,
};
use super::brep_source::{historical_brep_source, is_history_of_blob};
use super::linked_states::inferred_history_losses;
use super::{finalized_documents, projection_was_finalized};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::ids::document_prefix;
use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, DesignComponentNamingSpace};
use cadmpeg_f3d_native::records::topology::body_recipe::{
    DesignBodyRecipeOperand, DesignComponentBody,
};
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{BTreeSet, HashSet};

pub(crate) fn bind_body_operands(
    operands: &mut [DesignBodyRecipeOperand],
    recipes: &[ConstructionRecipe],
    scopes: &[DesignParameterScope],
    naming_spaces: &[DesignComponentNamingSpace],
    histories: &[AsmHistory],
) -> Result<Vec<(usize, LossNote)>, cadmpeg_core::CodecError> {
    let mut losses = inferred_history_losses(operands, recipes, scopes, histories);
    losses.extend(bind_body_recipe_operand_history_candidates(
        operands,
        recipes,
        scopes,
        BindingHistories::Shared(histories),
    )?);
    bind_combine_tools(
        operands,
        recipes,
        scopes,
        naming_spaces,
        histories,
        &mut losses,
    );
    Ok(losses)
}

pub(crate) fn bind_combine_tools(
    operands: &mut [DesignBodyRecipeOperand],
    recipes: &[ConstructionRecipe],
    scopes: &[DesignParameterScope],
    naming_spaces: &[DesignComponentNamingSpace],
    histories: &[AsmHistory],
    losses: &mut Vec<(usize, LossNote)>,
) {
    if projection_was_finalized(histories) {
        return;
    }
    let finalized = finalized_documents(histories);
    let is_finalized = |id: &str| finalized.contains(document_prefix(id));
    for operand in operands.iter_mut() {
        if !is_finalized(&operand.id) {
            operand.component_body = None;
        }
    }
    let mut positions = FastMap::default();
    for (position, operand) in operands.iter().enumerate() {
        positions
            .entry((
                cadmpeg_f3d_native::ids::native_stream(&operand.id),
                operand.scope_record_index,
                operand.record_index(),
            ))
            .and_modify(|held| *held = None)
            .or_insert(Some(position));
    }
    let recipes = recipes_by_id(recipes);
    let links = std::cell::OnceCell::new();
    let mut separated = Vec::new();
    let mut elsewhere = Vec::new();
    let mut charged = Vec::new();
    for scope in scopes {
        if is_finalized(&scope.id) {
            continue;
        }
        let Some(combine) = scope.combine_operation() else {
            continue;
        };
        let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id);
        let find = |record: u32| {
            let position = positions
                .get(&(stream, scope.record_index, record))
                .copied()
                .flatten()?;
            Some((position, operands.get(position)?))
        };
        let Some((_, target)) = find(combine.target_record_index) else {
            continue;
        };
        let target_component = component(target, naming_spaces);
        for tool in combine.tools.iter() {
            let Some((position, operand)) = find(tool.record_index) else {
                continue;
            };
            let tool_component = component(operand, naming_spaces);
            let components_known = target_component.is_some() && tool_component.is_some();
            let other = tool_component.filter(|tool| {
                target_component
                    .as_ref()
                    .is_some_and(|target| target.record_index != tool.record_index)
            });
            if let Some(other) = other {
                let body = other
                    .history(document_prefix(&operand.id), histories)
                    .and_then(|history| {
                        let linked = links
                            .get_or_init(|| LastBodyLinks::new(histories))
                            .select_in(history, operand, &recipes)?;
                        let brep_source =
                            historical_brep_source(&histories[history].id)?.to_owned();
                        if linked.length_assumed {
                            charged.push((position, body_link_length_assumed(&operand.id)));
                        }
                        Some(DesignComponentBody {
                            brep_source,
                            slot: linked.body,
                        })
                    });
                separated.push((position, body));
                elsewhere.push(position);
            } else if let Some(slot) = operand.resolved_body_slot {
                if Some(slot) == target.resolved_body_slot {
                    separated.push((position, None));
                } else if !components_known
                    && !operand
                        .context_id
                        .as_str()
                        .eq_ignore_ascii_case(target.context_id.as_str())
                {
                    let loss = F3dLossCode::HistoricalBodyRecipeHistoryInferred.note(format!(
                        "Combine tool {} of scope {}: its context GUID is not that of the target, and the component of one of the two is not known; the tool is assumed to be a body of the component of the target and selects body slot {slot} of the history of the target",
                        operand.id, scope.record_index
                    ));
                    charged.push((position, loss));
                }
            }
        }
    }
    let copies = copies_of_tools(operands, &elsewhere, &recipes);
    separated.extend(copies.into_iter().map(|position| (position, None)));
    let cleared = separated
        .iter()
        .map(|(position, _)| *position)
        .collect::<BTreeSet<_>>();
    losses.retain(|(position, _)| !cleared.contains(position));
    losses.extend(charged);
    for (position, body) in separated {
        let Some(operand) = operands.get_mut(position) else {
            continue;
        };
        operand.resolved_face_slot = None;
        operand.resolved_body_state_id = None;
        operand.resolved_body_slot = None;
        operand.disputed_body_slot = None;
        operand.resolved_body_face_slots.clear();
        operand.component_body = body;
    }
}

/// The operands that hold no state and took their body from one of `tools` by its
/// recipe. The tools are bodies of another component than the history that gave
/// these operands their body. An operand with that recipe which reads its body in a
/// state of its own keeps its copies.
fn copies_of_tools(
    operands: &[DesignBodyRecipeOperand],
    tools: &[usize],
    recipes: &FastMap<&str, Option<&ConstructionRecipe>>,
) -> BTreeSet<usize> {
    let tools_by_recipe = tools
        .iter()
        .filter_map(|&position| {
            let tool = operands.get(position)?;
            tool.resolved_body_slot?;
            recipe_identity(tool, recipes)
        })
        .collect::<HashSet<_>>();
    if tools_by_recipe.is_empty() {
        return BTreeSet::new();
    }
    let mut stated = HashSet::new();
    let mut copies = Vec::new();
    for (position, operand) in operands.iter().enumerate() {
        if operand.resolved_body_slot.is_none() || tools.contains(&position) {
            continue;
        }
        let Some(identity) =
            recipe_identity(operand, recipes).filter(|held| tools_by_recipe.contains(held))
        else {
            continue;
        };
        if operand.resolved_body_state_id.is_some() {
            stated.insert(identity);
        } else {
            copies.push((position, identity));
        }
    }
    copies.retain(|(_, identity)| !stated.contains(identity));
    copies.into_iter().map(|(position, _)| position).collect()
}

pub(crate) fn tool_occurrence_losses(
    operands: &[DesignBodyRecipeOperand],
    naming_spaces: &[DesignComponentNamingSpace],
    carriers: &[DesignComponentOccurrence],
    occurrences: &[Occurrence],
) -> Vec<LossNote> {
    operands
        .iter()
        .filter(|operand| operand.component_body.is_some())
        .filter(|operand| {
            component(operand, naming_spaces).is_some_and(|component| {
                let stream = cadmpeg_f3d_native::ids::native_stream(&operand.id);
                let placed = carriers
                    .iter()
                    .filter(|carrier| {
                        carrier.component_record_index == component.definition_record_index
                            && cadmpeg_f3d_native::ids::native_stream(&carrier.id) == stream
                    })
                    .map(|carrier| carrier.id.as_str())
                    .collect::<BTreeSet<_>>();
                let instances = occurrences
                    .iter()
                    .filter_map(|occurrence| occurrence.native_ref.as_ref())
                    .filter(|native| placed.contains(native.as_str()))
                    .count();
                placed.len().max(instances) > 1
            })
        })
        .map(|operand| {
            F3dLossCode::FeatureOccurrencePathUnresolved.note(format!(
                "Combine tool {}: the design places the component of the tool several times; the pick states the body, and the occurrence that supplies it is not decoded",
                operand.id
            ))
        })
        .collect()
}

pub(super) struct OperandComponent<'a> {
    record_index: u64,
    definition_record_index: u64,
    blob_names: &'a [String],
}

impl OperandComponent<'_> {
    pub(super) fn history(&self, document: &str, histories: &[AsmHistory]) -> Option<usize> {
        let [blob] = self.blob_names else {
            return None;
        };
        sole(histories.iter().enumerate().filter(|(_, history)| {
            document_prefix(&history.id) == document && is_history_of_blob(&history.id, blob)
        }))
        .map(|(position, _)| position)
    }
}

fn component<'a>(
    operand: &DesignBodyRecipeOperand,
    naming_spaces: &'a [DesignComponentNamingSpace],
) -> Option<OperandComponent<'a>> {
    component_of_context(
        cadmpeg_f3d_native::ids::native_stream(&operand.id),
        operand.context_id.as_str(),
        naming_spaces,
    )
}

pub(super) fn component_of_context<'a>(
    stream: Option<&str>,
    context: &str,
    naming_spaces: &'a [DesignComponentNamingSpace],
) -> Option<OperandComponent<'a>> {
    let mut matching = naming_spaces
        .iter()
        .filter(|space| cadmpeg_f3d_native::ids::native_stream(&space.id) == stream)
        .filter_map(|space| Some((space.component_record_index, space.body_context.as_ref()?)))
        .filter(|(_, held)| held.uuid.as_str().eq_ignore_ascii_case(context));
    let (record_index, context) = matching.next()?;
    matching
        .all(|(other, _)| other == record_index)
        .then_some(OperandComponent {
            record_index,
            definition_record_index: context.definition_record_index,
            blob_names: &context.blob_names,
        })
}

#[cfg(test)]
mod tests;

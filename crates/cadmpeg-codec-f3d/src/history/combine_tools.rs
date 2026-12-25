// SPDX-License-Identifier: Apache-2.0
//! Bind the tools of a `Combine` that belong to another component than its
//! target.

use super::binding_histories::BindingHistories;
use super::body_recipe_operands::{
    bind_body_recipe_operand_history_candidates, body_link_length_assumed, recipes_by_id,
    LastBodyLinks,
};
use super::brep_source::{historical_brep_source, is_history_of_blob};
use super::linked_states::inferred_history_losses;
use super::{finalized_documents, projection_was_finalized};
use crate::history_records::fast_map::FastMap;
use crate::history_records::AsmHistory;
use crate::ids::document_prefix;
use crate::loss::F3dLossCode;
use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::scope_layout::sole;
use crate::records::recipes::{ConstructionRecipe, DesignComponentNamingSpace};
use crate::records::topology::body_recipe::{DesignBodyRecipeOperand, DesignComponentBody};
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::BTreeSet;

/// Bind each body operand to a body of the state before its feature, then the
/// tools of each `Combine`. Each loss comes with the position of its operand.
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

/// Take from each `Combine` tool the body slot that the tool cannot select.
///
/// The context of a body operand names the component that holds its body. A
/// tool of another component than the target selects no slot of the history of
/// the `Combine`; it selects the body of the one history of its component
/// whose last design link the recipe of the tool stores. No tool selects the
/// slot of the target. The records can hold several documents of an archive;
/// a tool selects bodies of its own document.
///
/// `losses` holds the losses of the earlier binding, each with the position of
/// its operand. Those of a tool that loses its slot here are removed.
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
                crate::ids::native_stream(&operand.id),
                operand.scope_record_index,
                operand.record_index(),
            ))
            .and_modify(|held| *held = None)
            .or_insert(Some(position));
    }
    let recipes = recipes_by_id(recipes);
    let links = std::cell::OnceCell::new();
    let mut separated = Vec::new();
    let mut charged = Vec::new();
    for scope in scopes {
        if is_finalized(&scope.id) {
            continue;
        }
        let Some(combine) = scope.combine_operation() else {
            continue;
        };
        let stream = crate::ids::native_stream(&scope.id);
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

/// The loss of each tool whose bound body belongs to a component that the
/// design places several times. The context of the tool names the component,
/// and the pick states the body without the occurrence.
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
                let stream = crate::ids::native_stream(&operand.id);
                let placed = carriers
                    .iter()
                    .filter(|carrier| {
                        carrier.component_record_index == component.record_index
                            && crate::ids::native_stream(&carrier.id) == stream
                    })
                    .map(|carrier| carrier.id.as_str())
                    .collect::<BTreeSet<_>>();
                // An occurrence below a component that is placed several times
                // has one carrier and several expanded instances.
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

/// The component that a context GUID names.
pub(super) struct OperandComponent<'a> {
    record_index: u64,
    blob_names: &'a [String],
}

impl OperandComponent<'_> {
    /// The position of the history of the component in the document with the
    /// prefix `document`, when it has exactly one.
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
        crate::ids::native_stream(&operand.id),
        operand.context_id.as_str(),
        naming_spaces,
    )
}

/// The one component of the Design stream `stream` with the body context
/// `context`.
pub(super) fn component_of_context<'a>(
    stream: Option<&str>,
    context: &str,
    naming_spaces: &'a [DesignComponentNamingSpace],
) -> Option<OperandComponent<'a>> {
    let mut matching = naming_spaces
        .iter()
        .filter(|space| crate::ids::native_stream(&space.id) == stream)
        .filter_map(|space| Some((space.component_record_index, space.body_context.as_ref()?)))
        .filter(|(_, held)| held.uuid.as_str().eq_ignore_ascii_case(context));
    let (record_index, context) = matching.next()?;
    matching
        .all(|(other, _)| other == record_index)
        .then_some(OperandComponent {
            record_index,
            blob_names: &context.blob_names,
        })
}

#[cfg(test)]
mod tests;

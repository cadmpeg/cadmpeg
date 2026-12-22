// SPDX-License-Identifier: Apache-2.0
//! Bind the tools of a `Combine` that belong to another component than its
//! target.

use super::binding_histories::scope_index;
use super::face_resolution::historical_brep_source;
use super::{projection_was_finalized, selection};
use crate::history_records::fast_map::FastMap;
use crate::history_records::AsmHistory;
use crate::records::bodies::DesignBodyBinding;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::recipes::{
    ConstructionRecipe, ConstructionRecipeKind, DesignComponentNamingSpace,
};
use crate::records::topology::body_recipe::{DesignBodyRecipeOperand, DesignComponentBody};

/// Take from each `Combine` tool the body slot that the tool cannot select.
///
/// The context of a body operand names the component that holds its body. A
/// tool whose context names the history of another component selects no slot
/// of the history of the `Combine`; it selects the body of that component
/// whose last design link the recipe of the tool stores. No tool selects the
/// slot of the target.
pub(crate) fn bind_combine_tools(
    operands: &mut [DesignBodyRecipeOperand],
    recipes: &[ConstructionRecipe],
    scopes: &[DesignParameterScope],
    naming_spaces: &[DesignComponentNamingSpace],
    body_bindings: &[DesignBodyBinding],
    histories: &[AsmHistory],
) {
    if projection_was_finalized(histories) {
        return;
    }
    let scopes_by_key = scope_index(scopes);
    for operand in operands.iter_mut() {
        operand.component_body = None;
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
    let mut links = FastMap::default();
    let mut separated = Vec::new();
    for scope in scopes {
        let Some(combine) = scope.combine_operation() else {
            continue;
        };
        let stream = crate::ids::native_stream(&scope.id);
        let find = |record: u32| {
            positions
                .get(&(stream, scope.record_index, record))
                .copied()
                .flatten()
        };
        let target = find(combine.target_record_index)
            .and_then(|position| operands.get(position)?.resolved_body_slot);
        for tool in combine.tools.iter() {
            let Some(position) = find(tool.record_index) else {
                continue;
            };
            let Some(operand) = operands.get(position) else {
                continue;
            };
            let own = super::body_recipe_operands::body_recipe_operand_state_indexes(
                operand,
                &scopes_by_key,
                histories,
            )
            .and_then(|(history, _, _)| histories.get(history));
            let other = own.and_then(|own| {
                let named = selection::component_histories(
                    operand.context_id.as_str(),
                    naming_spaces,
                    body_bindings,
                    histories,
                )?;
                match named.as_slice() {
                    [history] if history.id != own.id => Some(*history),
                    _ => None,
                }
            });
            if let Some(history) = other {
                let body = recipe_design_link(operand, recipes).and_then(|link| {
                    let slot = links
                        .entry(history.id.as_str())
                        .or_insert_with(|| last_design_links(history))
                        .get(&link)
                        .copied()
                        .flatten()?;
                    Some(DesignComponentBody {
                        brep_source: historical_brep_source(&history.id)?.to_owned(),
                        slot,
                    })
                });
                separated.push((position, body));
            } else if target.is_some() && operand.resolved_body_slot == target {
                separated.push((position, None));
            }
        }
    }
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

/// The Design id and the selector that the body recipe of `operand` stores.
fn recipe_design_link(
    operand: &DesignBodyRecipeOperand,
    recipes: &[ConstructionRecipe],
) -> Option<(String, i64)> {
    let mut matching = recipes
        .iter()
        .filter(|recipe| recipe.id == operand.recipe_id);
    let recipe = matching.next()?;
    if matching.next().is_some() || recipe.kind != ConstructionRecipeKind::Body {
        return None;
    }
    let design = recipe.design.as_ref()?;
    Some((
        design.id.value.clone(),
        i64::from(design.selector.as_ref()?.value),
    ))
}

/// The one body of `history` that has each design link as its last link in
/// some state, or `None` where several bodies have it.
fn last_design_links(history: &AsmHistory) -> FastMap<(String, i64), Option<i64>> {
    let mut links = FastMap::default();
    for link in history
        .states()
        .iter()
        .filter_map(|state| state.transition.as_ref())
        .flat_map(|transition| &transition.rows.body_design_links.set)
    {
        links
            .entry((link.design_id.clone(), link.design_reference))
            .and_modify(|body| {
                if *body != Some(link.body) {
                    *body = None;
                }
            })
            .or_insert(Some(link.body));
    }
    links
}

#[cfg(test)]
mod tests;

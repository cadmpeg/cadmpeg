// SPDX-License-Identifier: Apache-2.0
//! Bind the tools of a `Combine` and a `Split` that belong to another component
//! than their targets.

use super::body_recipe_operands::{
    bind_body_recipe_operand_history_candidates, body_link_length_assumed, design_link,
    recipe_identity, recipes_by_id, LastBodyLinks,
};
use super::brep_source::{entity_slot, historical_brep_source, is_history_of_blob};
use super::linked_states::inferred_history_losses;
use super::recipe_chains::named_body;
use super::{finalized_documents, projection_was_finalized};
use crate::design::decode::operands::limit_places::combine_tools::operations;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::ids::document_prefix;
use cadmpeg_f3d_native::records::bodies::by_entity::BodyRows;
use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence;
use cadmpeg_f3d_native::records::feature::combine::{
    DesignCombineBodyNode, DesignCombineOperation, DesignCombineToolPlaces,
};
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, DesignComponentNamingSpace};
use cadmpeg_f3d_native::records::topology::body_recipe::{
    DesignBodyRecipeOperand, DesignComponentBody,
};
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::{BTreeSet, HashSet};

/// The components of a design and the bodies that their body maps name.
#[derive(Clone, Copy)]
pub(crate) struct ComponentSources<'a> {
    pub(crate) naming_spaces: &'a [DesignComponentNamingSpace],
    pub(crate) bindings: &'a [DesignBodyBinding],
}

pub(crate) fn bind_body_operands(
    operands: &mut [DesignBodyRecipeOperand],
    recipes: &[ConstructionRecipe],
    scopes: &[DesignParameterScope],
    components: ComponentSources<'_>,
    histories: &[AsmHistory],
) -> Vec<(usize, LossNote)> {
    let naming_spaces = components.naming_spaces;
    let mut losses = inferred_history_losses(operands, recipes, scopes, naming_spaces, histories);
    losses.extend(bind_body_recipe_operand_history_candidates(
        operands,
        recipes,
        scopes,
        naming_spaces,
        histories,
    ));
    bind_combine_tools(
        operands,
        recipes,
        scopes,
        components,
        histories,
        &mut losses,
    );
    losses
}

pub(crate) fn bind_combine_tools(
    operands: &mut [DesignBodyRecipeOperand],
    recipes: &[ConstructionRecipe],
    scopes: &[DesignParameterScope],
    ComponentSources {
        naming_spaces,
        bindings,
    }: ComponentSources<'_>,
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
        cadmpeg_core::decode::insert_unique(
            &mut positions,
            (
                cadmpeg_f3d_native::ids::native_stream(&operand.id),
                operand.scope_record_index,
                operand.record_index(),
            ),
            position,
        );
    }
    let recipes = recipes_by_id(recipes);
    let links = std::cell::OnceCell::new();
    let rows = std::cell::OnceCell::new();
    let mut separated = Vec::new();
    let mut elsewhere = Vec::new();
    let mut charged = Vec::new();
    for scope in scopes {
        if is_finalized(&scope.id) {
            continue;
        }
        let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id);
        let find = |record: u32| {
            let position = positions
                .get(&(stream, scope.record_index, record))
                .copied()
                .flatten()?;
            Some((position, operands.get(position)?))
        };
        let Some(combine) = scope.combine_operation() else {
            for (position, operand, other) in split_tools(scope, find, naming_spaces) {
                let links = links.get_or_init(|| LastBodyLinks::new(histories));
                let linked = other
                    .history(document_prefix(&operand.id), histories)
                    .and_then(|history| {
                        linked_body(links, histories, history, operand, &recipes).or_else(|| {
                            Some((chained_body(&histories[history], operand, &recipes)?, None))
                        })
                    });
                let body = linked.map(|(body, assumed)| {
                    charged.extend(assumed.map(|loss| (position, loss)));
                    body
                });
                separated.push((position, body));
                elsewhere.push(position);
            }
            continue;
        };
        let Some((_, target)) = find(combine.target_record_index) else {
            continue;
        };
        let target_component = component(target, naming_spaces);
        let of_scope = separated.len();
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
                let history = other.history(document_prefix(&operand.id), histories);
                let linked = history
                    .and_then(|history| {
                        let links = links.get_or_init(|| LastBodyLinks::new(histories));
                        linked_body(links, histories, history, operand, &recipes)
                    })
                    .map(|(body, assumed)| {
                        charged.extend(assumed.map(|loss| (position, loss)));
                        body
                    });
                let body = linked.or_else(|| {
                    let node = tool.body_node?;
                    let rows = rows.get_or_init(|| BodyRows::new(bindings));
                    if names_shared_body(rows, stream?, combine, &node) {
                        return None;
                    }
                    let history = &histories[history?];
                    node_body(rows, stream?, &node, history).filter(|body| {
                        design_link(operand, &recipes)
                            .is_none_or(|link| !links_other_bodies(history, link, body.slot))
                    })
                });
                let body = body.or_else(|| chained_body(&histories[history?], operand, &recipes));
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
        release_shared_bodies(&mut separated[of_scope..]);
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

/// The body tools of a `Split` whose component is not that of a target. The
/// first reference of the scope is the tool group.
fn split_tools<'o, 'n>(
    scope: &DesignParameterScope,
    find: impl Fn(u32) -> Option<(usize, &'o DesignBodyRecipeOperand)>,
    naming_spaces: &'n [DesignComponentNamingSpace],
) -> Vec<(usize, &'o DesignBodyRecipeOperand, OperandComponent<'n>)> {
    if scope.kind() != DesignFeatureKind::Split {
        return Vec::new();
    }
    let mut records = scope.reference_members().values().copied();
    let Some(tool_group) = records.next() else {
        return Vec::new();
    };
    let (tools, targets): (Vec<_>, Vec<_>) = records.filter_map(find).partition(|(_, operand)| {
        operand
            .owner
            .group()
            .is_some_and(|(group, _)| group == tool_group)
    });
    let target_components = targets
        .into_iter()
        .map(|(_, target)| Some(component(target, naming_spaces)?.record_index))
        .collect::<Option<BTreeSet<_>>>()
        .unwrap_or_default();
    if target_components.is_empty() {
        return Vec::new();
    }
    tools
        .into_iter()
        .filter_map(|(position, tool)| {
            let held = component(tool, naming_spaces)?;
            (!target_components.contains(&held.record_index)).then_some((position, tool, held))
        })
        .collect()
}

/// The body of `history` whose last Design link the recipe of `operand` stores,
/// with the loss of a link whose stored length is not that of its Design id.
fn linked_body(
    links: &LastBodyLinks<'_>,
    histories: &[AsmHistory],
    history: usize,
    operand: &DesignBodyRecipeOperand,
    recipes: &FastMap<&str, Option<&ConstructionRecipe>>,
) -> Option<(DesignComponentBody, Option<LossNote>)> {
    let linked = links.select_in(history, operand, recipes)?;
    let body = DesignComponentBody {
        brep_source: historical_brep_source(&histories[history].id)?.to_owned(),
        slot: linked.body,
        named_by_node: false,
        named_by_chain: false,
    };
    let assumed = linked
        .length_assumed
        .then(|| body_link_length_assumed(&operand.id));
    Some((body, assumed))
}

/// The current body that the browser node of a body selection names, where
/// `history` is that of its BREP blob.
fn node_body(
    rows: &BodyRows<'_>,
    stream: &str,
    node: &DesignCombineBodyNode,
    history: &AsmHistory,
) -> Option<DesignComponentBody> {
    let row = rows.row(stream, u64::from(node.body_entity_suffix))?;
    if !is_history_of_blob(&history.id, row.blob_name()) {
        return None;
    }
    Some(DesignComponentBody {
        brep_source: historical_brep_source(&history.id)?.to_owned(),
        slot: entity_slot(row.body.as_ref()?.as_str())?,
        named_by_node: true,
        named_by_chain: false,
    })
}

/// The body of `history` that all Design links of the recipe of `operand` name
/// together.
fn chained_body(
    history: &AsmHistory,
    operand: &DesignBodyRecipeOperand,
    recipes: &FastMap<&str, Option<&ConstructionRecipe>>,
) -> Option<DesignComponentBody> {
    let last = design_link(operand, recipes)?;
    let links = operand
        .earlier_links
        .iter()
        .map(|link| (link.design_id.as_str(), link.design_reference))
        .chain([last])
        .collect::<Vec<_>>();
    Some(DesignComponentBody {
        brep_source: historical_brep_source(&history.id)?.to_owned(),
        slot: named_body(history, &links)?,
        named_by_node: false,
        named_by_chain: true,
    })
}

/// Whether states of `history` store the Design link for bodies other than
/// `slot` alone.
fn links_other_bodies(history: &AsmHistory, (design_id, selector): (&str, i64), slot: i64) -> bool {
    let mut linked = history
        .states()
        .iter()
        .filter_map(|state| state.transition.as_ref())
        .flat_map(|transition| &transition.rows.body_design_links.set)
        .filter(|link| link.design_id == design_id && link.design_reference == selector)
        .map(|link| link.body)
        .peekable();
    linked.peek().is_some() && linked.all(|body| body != slot)
}

/// Whether `node` names the body that the node of the target or of a second tool
/// names.
fn names_shared_body(
    rows: &BodyRows<'_>,
    stream: &str,
    combine: &DesignCombineOperation,
    node: &DesignCombineBodyNode,
) -> bool {
    let body = |node: &DesignCombineBodyNode| {
        rows.row(stream, u64::from(node.body_entity_suffix))
            .map(DesignBodyBinding::brep_body)
    };
    let named = body(node);
    combine
        .target_body_node
        .is_some_and(|target| body(&target) == named)
        || combine
            .tools
            .iter()
            .filter_map(|tool| tool.body_node.as_ref())
            .filter(|tool| body(tool) == named)
            .count()
            > 1
}

/// Leaves a tool without a body where its node or the chain of its links names
/// the body of another tool of the same `Combine`.
fn release_shared_bodies(tools: &mut [(usize, Option<DesignComponentBody>)]) {
    let named = tools
        .iter()
        .filter_map(|(_, body)| body.as_ref())
        .map(|body| (body.brep_source.clone(), body.slot))
        .collect::<Vec<_>>();
    for (_, body) in tools {
        if body.as_ref().is_some_and(|body| {
            (body.named_by_node || body.named_by_chain)
                && named
                    .iter()
                    .filter(|(source, slot)| (source, *slot) == (&body.brep_source, body.slot))
                    .count()
                    > 1
        }) {
            *body = None;
        }
    }
}

/// The operands that hold no state and took their body from one of `tools` by its
/// recipe. The tools are bodies of another component than the history that gave
/// these operands their body. An operand of that recipe that holds a state keeps its
/// body, and so do the operands that share it.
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

/// Charge each body tool whose component stands several times and whose pick
/// states no occurrence. The locators of the tool name one.
pub(crate) fn tool_occurrence_losses(
    operands: &[DesignBodyRecipeOperand],
    scopes: &[DesignParameterScope],
    naming_spaces: &[DesignComponentNamingSpace],
    carriers: &[DesignComponentOccurrence],
    occurrences: &[Occurrence],
) -> Vec<LossNote> {
    operands
        .iter()
        .filter(|operand| operand.component_body.is_some())
        .filter(|operand| !is_located(operand, scopes))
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
                "body tool {}: the design places the component of the tool several times; the pick states the body, and the occurrence that supplies it is not decoded",
                operand.id
            ))
        })
        .collect()
}

/// Whether the locators of `operand` store the places of two components.
fn is_located(operand: &DesignBodyRecipeOperand, scopes: &[DesignParameterScope]) -> bool {
    let stream = cadmpeg_f3d_native::ids::native_stream(&operand.id);
    scopes.iter().any(|scope| {
        scope.record_index == operand.scope_record_index
            && cadmpeg_f3d_native::ids::native_stream(&scope.id) == stream
            && tool_places(scope, operand).is_some()
    })
}

/// The places of two components that `scope` stores for the tool `operand` of a
/// `Split` or a `Combine`.
pub(crate) fn tool_places<'a>(
    scope: &'a DesignParameterScope,
    operand: &DesignBodyRecipeOperand,
) -> Option<&'a DesignProfilePlaces> {
    if let Some(located) = combine_tool_places(scope, operand.record_index()) {
        return Some(&located.places);
    }
    let (group, _) = operand.owner.group()?;
    let mut stored = scope.operand_places.iter();
    stored.find(|places| places.group_record_index == group)
}

/// What the locators of the recipe tool `record` of the `Combine` `scope` name.
pub(crate) fn combine_tool_places(
    scope: &DesignParameterScope,
    record: u32,
) -> Option<&DesignCombineToolPlaces> {
    let stored = &scope.combine_tool_places;
    if stored.is_empty() {
        return None;
    }
    let (operation, _) = operations(scope).find(|(_, selection)| *selection == record)?;
    stored
        .iter()
        .find(|located| located.places.group_record_index == operation)
}

pub(super) struct OperandComponent<'a> {
    record_index: u64,
    definition_record_index: u64,
    blob_names: &'a [String],
}

impl OperandComponent<'_> {
    pub(super) fn holds_blob(&self, name: &str) -> bool {
        self.blob_names.iter().any(|blob| blob == name)
    }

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

/// The UUID, in lower case, of the component that the context GUID of `operand`
/// names.
pub(crate) fn component_uuid(
    operand: &DesignBodyRecipeOperand,
    naming_spaces: &[DesignComponentNamingSpace],
) -> Option<String> {
    let stream = cadmpeg_f3d_native::ids::native_stream(&operand.id);
    context_uuid(stream, operand.context_id.as_str(), naming_spaces)
}

/// The UUID, in lower case, of the component of `stream` with the body context
/// `context`.
pub(crate) fn context_uuid(
    stream: Option<&str>,
    context: &str,
    naming_spaces: &[DesignComponentNamingSpace],
) -> Option<String> {
    let held = component_of_context(stream, context, naming_spaces)?;
    let space = naming_spaces.iter().find(|space| {
        space.component_record_index == held.record_index
            && cadmpeg_f3d_native::ids::native_stream(&space.id) == stream
    })?;
    Some(space.context_uuid.as_str().to_ascii_lowercase())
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

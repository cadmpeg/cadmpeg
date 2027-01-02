// SPDX-License-Identifier: Apache-2.0
//! Product definitions and occurrences from the reference and instance records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{CadIr, ExternalDocument};

use crate::loss::ThreeDxmlLossCode;
use crate::package::ProductGraphMaps;
use crate::xml::{ModelInventory, ProductRefRecord, RepRefRecord};
use crate::xml_util::{increment_u64, matrix_to_transform, UniqueKeys};

// resource-cap: MAX_KEY_CHARS = 4
const MAX_KEY_CHARS: usize = 96;

#[derive(Default)]
struct Stats {
    dangling: u64,
    cyclic: u64,
    duplicate_ids: u64,
    singular_matrices: u64,
}

/// Adds the product definitions and occurrences of `inventory` to the model
/// and reports the records that do not fit the graph.
pub(crate) fn build(
    ctx: &DecodeContext<'_>,
    inventory: &ModelInventory,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<ProductGraphMaps, CodecError> {
    let mut stats = Stats::default();
    let mut graph = ProductGraphMaps::default();
    if !inventory.product_refs.is_empty() {
        build_graph(ctx, inventory, ir, &mut graph, &mut stats)?;
    }
    report(inventory, &stats, losses);
    Ok(graph)
}

fn build_graph(
    ctx: &DecodeContext<'_>,
    inventory: &ModelInventory,
    ir: &mut CadIr,
    graph: &mut ProductGraphMaps,
    stats: &mut Stats,
) -> Result<(), CodecError> {
    let mut refs: Vec<&ProductRefRecord> = Vec::new();
    let mut index_by_id: BTreeMap<&str, usize> = BTreeMap::new();
    for product in &inventory.product_refs {
        if index_by_id.contains_key(product.id.as_str()) {
            increment_u64(&mut stats.duplicate_ids);
        } else {
            index_by_id.insert(product.id.as_str(), refs.len());
            refs.push(product);
        }
    }

    // The declared root, else the first reference that nothing instances.
    let instanced: BTreeSet<&str> = inventory
        .product_instances
        .iter()
        .filter_map(|instance| instance.instance_of.as_deref())
        .collect();
    let root_index = inventory
        .root_id
        .as_deref()
        .and_then(|id| index_by_id.get(id).copied())
        .or_else(|| {
            refs.iter()
                .position(|node| !instanced.contains(node.id.as_str()))
        })
        .unwrap_or(0);

    let mut edges = Vec::new();
    for (ordinal, instance) in inventory.product_instances.iter().enumerate() {
        let ends = instance
            .aggregated_by
            .as_deref()
            .and_then(|id| index_by_id.get(id))
            .zip(
                instance
                    .instance_of
                    .as_deref()
                    .and_then(|id| index_by_id.get(id)),
            );
        match ends {
            Some((&parent, &child)) => edges.push((ordinal, parent, child)),
            None => increment_u64(&mut stats.dangling),
        }
    }
    let rejected = cycle_edges(refs.len(), root_index, &edges);
    stats.cyclic = u64_from_index(rejected.len());

    let rep_by_id: BTreeMap<&str, &RepRefRecord> = inventory
        .rep_refs
        .iter()
        .map(|rep| (rep.id.as_str(), rep))
        .collect();
    let mut reps_by_owner: BTreeMap<&str, Vec<&RepRefRecord>> = BTreeMap::new();
    for instance in &inventory.rep_instances {
        let owner = instance
            .aggregated_by
            .as_deref()
            .filter(|owner| index_by_id.contains_key(owner));
        let rep = instance
            .instance_of
            .as_deref()
            .and_then(|target| rep_by_id.get(target));
        match (owner, rep) {
            (Some(owner), Some(rep)) => reps_by_owner.entry(owner).or_default().push(*rep),
            _ => increment_u64(&mut stats.dangling),
        }
    }

    let mut used_keys = UniqueKeys::default();
    let mut definitions = Vec::with_capacity(refs.len());
    for (index, product) in refs.iter().enumerate() {
        let key = used_keys.take(&key_stem(&product.id, index), '_');
        let id =
            ProductDefinitionId::mint(format!("3dxml:model:product#{key}")).map_err(|err| {
                CodecError::malformed(format!("invalid product definition id: {err}"))
            })?;
        let mut definition = if index == root_index {
            let mut root = ProductDefinition::root(id, ExternalDocument::default());
            root.title.clone_from(&inventory.header.title);
            root
        } else {
            ProductDefinition::new(id, Storage::Embedded)
        };
        describe(&mut definition, product);
        for rep in reps_by_owner.get(product.id.as_str()).into_iter().flatten() {
            describe_representation(&mut definition, rep);
        }
        definitions.push(definition);
    }

    let mut occurrence_keys = UniqueKeys::default();
    for &(ordinal, parent, child) in &edges {
        if rejected.contains(&ordinal) {
            continue;
        }
        let Some(instance) = inventory.product_instances.get(ordinal) else {
            continue;
        };
        let Some(prototype) = definitions
            .get(child)
            .map(|definition: &ProductDefinition| definition.id.clone())
        else {
            continue;
        };
        let key = occurrence_keys.take(&key_stem(&instance.id, ordinal), '_');
        let id = OccurrenceId::mint(format!("3dxml:model:occurrence#{key}"))
            .map_err(|err| CodecError::malformed(format!("invalid occurrence id: {err}")))?;
        let transform = instance.relative_matrix.and_then(|matrix| {
            let converted = matrix_to_transform(matrix);
            if converted.is_none() {
                increment_u64(&mut stats.singular_matrices);
            }
            converted
        });
        let mut occurrence = Occurrence::new(id.clone(), prototype, transform);
        occurrence.name = instance.name.clone().or_else(|| {
            attribute(&instance.attributes, "V_Name")
                .or_else(|| attribute(&instance.attributes, "PLM_ExternalID"))
        });

        ctx.charge_entities(1, "3DXML product occurrence")?;
        if let Some(definition) = definitions.get_mut(parent) {
            definition.occurrences.push(id);
        }
        graph
            .occ_index_by_xml_id
            .entry(instance.id.clone())
            .or_insert(ir.model.occurrences.len());
        ir.model.occurrences.push(occurrence);
    }

    for definition in &mut definitions {
        definition.kind = Some(if definition.occurrences.is_empty() {
            ProductDefinitionKind::Part
        } else {
            ProductDefinitionKind::Assembly
        });
    }

    // The root definition comes first.
    ctx.charge_entities(
        u64_from_index(definitions.len()),
        "3DXML product definitions",
    )?;
    let root = definitions.remove(root_index);
    ir.model.product_definitions.push(root);
    ir.model.product_definitions.extend(definitions);

    for (xml_id, index) in index_by_id {
        let placed = match index.cmp(&root_index) {
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Less => index.checked_add(1).unwrap_or(index),
            std::cmp::Ordering::Greater => index,
        };
        graph.def_index_by_xml_id.insert(xml_id.to_owned(), placed);
    }
    graph.root_def_index = Some(0);
    Ok(())
}

/// The ordinals of the instances that would close a cycle or place the root
/// definition. `edges` holds `(ordinal, parent, child)`.
fn cycle_edges(nodes: usize, root: usize, edges: &[(usize, usize, usize)]) -> BTreeSet<usize> {
    #[derive(Clone, Copy, PartialEq)]
    enum State {
        New,
        Open,
        Done,
    }
    let mut outgoing: Vec<Vec<(usize, usize)>> =
        std::iter::repeat_with(Vec::new).take(nodes).collect();
    let mut rejected = BTreeSet::new();
    for &(ordinal, parent, child) in edges {
        if child == root {
            rejected.insert(ordinal);
        } else if let Some(list) = outgoing.get_mut(parent) {
            list.push((ordinal, child));
        }
    }
    let mut states: Vec<State> = std::iter::repeat_with(|| State::New).take(nodes).collect();
    for start in std::iter::once(root).chain(0..nodes) {
        if states.get(start) != Some(&State::New) {
            continue;
        }
        let mut stack = vec![(start, 0_usize)];
        while let Some(&(node, next)) = stack.last() {
            if let Some(state) = states.get_mut(node) {
                *state = State::Open;
            }
            let Some(&(ordinal, child)) = outgoing.get(node).and_then(|list| list.get(next)) else {
                if let Some(state) = states.get_mut(node) {
                    *state = State::Done;
                }
                stack.pop();
                continue;
            };
            if let Some(top) = stack.last_mut() {
                top.1 = next.checked_add(1).unwrap_or(next);
            }
            match states.get(child) {
                Some(State::Open) => {
                    rejected.insert(ordinal);
                }
                Some(State::New) => stack.push((child, 0)),
                _ => {}
            }
        }
    }
    rejected
}

fn attribute(attributes: &[(String, String)], name: &str) -> Option<String> {
    attributes
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.clone())
}

fn insert_property(definition: &mut ProductDefinition, key: &str, value: &str) {
    if let Some(key) = NonBlankString::new(key.to_owned()) {
        definition
            .bom_properties
            .entry(key)
            .or_insert_with(|| value.to_owned());
    }
}

fn describe(definition: &mut ProductDefinition, product: &ProductRefRecord) {
    definition.source_name.clone_from(&product.name);
    for (name, value) in &product.attributes {
        match name.as_str() {
            "V_Name" => {
                if definition.source_name.is_none() {
                    definition.source_name = Some(value.clone());
                } else if definition.source_name.as_ref() != Some(value) {
                    definition.label = Some(value.clone());
                }
            }
            "PLM_ExternalID" => definition.part_number = Some(value.clone()),
            "V_description" => definition.description = Some(value.clone()),
            _ => insert_property(definition, name, value),
        }
    }
    if definition.source_name.is_none() {
        definition.source_name.clone_from(&definition.part_number);
    }
}

fn describe_representation(definition: &mut ProductDefinition, rep: &RepRefRecord) {
    let target = rep
        .associated_file
        .as_deref()
        .or(rep.name.as_deref())
        .unwrap_or(rep.id.as_str());
    let summary = match rep.format.as_deref() {
        Some(format) => format!("{target}({format})"),
        None => target.to_owned(),
    };
    let key = cadmpeg_core::nonblank_const!("3dxml.representations");
    definition
        .bom_properties
        .entry(key)
        .and_modify(|list| {
            list.push(',');
            list.push_str(&summary);
        })
        .or_insert(summary);
    for (name, value) in &rep.attributes {
        insert_property(
            definition,
            &format!("3dxml.representation.{}.{name}", rep.id),
            value,
        );
    }
}

/// A bounded id stem from the source id, taken from the end so that the
/// record id survives a long member name.
fn key_stem(raw: &str, ordinal: usize) -> String {
    let kept: Vec<char> = raw
        .chars()
        .map(|ch| if ch == '#' { '-' } else { ch })
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
        .collect();
    let mut tail: Vec<char> = kept.into_iter().rev().take(MAX_KEY_CHARS).collect();
    tail.reverse();
    let base: String = tail.into_iter().collect();
    if base.is_empty() {
        format!("n{ordinal}")
    } else {
        base
    }
}

fn report(inventory: &ModelInventory, stats: &Stats, losses: &mut Vec<LossNote>) {
    let malformed = inventory.malformed_matrix_count;
    let singular = stats.singular_matrices;
    if stats.dangling > 0
        || stats.cyclic > 0
        || stats.duplicate_ids > 0
        || malformed > 0
        || singular > 0
        || inventory.structure_capped
    {
        losses.push(ThreeDxmlLossCode::ProductStructureIncomplete.note(format!(
            "product structure is incomplete: {} dangling link(s), {} cyclic or root-placing instance(s), {} repeated reference id(s), {malformed} malformed and {singular} singular RelativeMatrix value(s), capped={}",
            stats.dangling, stats.cyclic, stats.duplicate_ids, inventory.structure_capped
        )));
    }

    let instance_attributes: Vec<&[(String, String)]> = inventory
        .product_instances
        .iter()
        .map(|instance| instance.attributes.as_slice())
        .chain(
            inventory
                .rep_instances
                .iter()
                .map(|instance| instance.attributes.as_slice()),
        )
        .filter(|attributes| !attributes.is_empty())
        .collect();
    if !instance_attributes.is_empty() {
        let names: BTreeSet<&str> = instance_attributes
            .iter()
            .flat_map(|attributes| attributes.iter().map(|(name, _)| name.as_str()))
            .collect();
        losses.push(ThreeDxmlLossCode::AttributesNotTransferred.note(format!(
            "attributes of {} instance record(s) are not transferred: {}",
            instance_attributes.len(),
            names.into_iter().collect::<Vec<_>>().join(", ")
        )));
    }

    if !inventory.unread_elements.is_empty() {
        let list = inventory
            .unread_elements
            .iter()
            .map(|(name, count)| format!("{name} ({count})"))
            .collect::<Vec<_>>()
            .join(", ");
        losses.push(
            ThreeDxmlLossCode::StructureElementUnread
                .note(format!("document elements that are not read: {list}")),
        );
    }
}

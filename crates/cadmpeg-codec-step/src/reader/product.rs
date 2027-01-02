// SPDX-License-Identifier: Apache-2.0
//! STEP product prototypes, occurrence identity, and relative placement.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::ids::{key_word, kind};
use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::{named_parameter, RecordExt, ValueExt};
use cadmpeg_core::decode::{u64_from_index, unique_index, DecodeContext};
use cadmpeg_core::graph::{reached, Descent, Refusal};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, IdentityKey, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::{Transform, TransformError};
use cadmpeg_ir::unknown::part::Cause;
use cadmpeg_ir::ExternalDocument;

use crate::ids;
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};

use super::decode_text;
use super::geometry::GeometryData;
use super::header::application_context;
use super::topology::TopologyData;
use super::StageOutcome;

mod bodies;
pub(super) mod placement;

use placement::{usage_placements, ProductRecords, UsagePlacements};

// resource-cap: MAX_OCCURRENCES = 4
pub(crate) const MAX_OCCURRENCES: usize = 100_000;
pub(super) const PRODUCT_DEFINITION_FORMATION_TYPES: &[&str] = &[
    "PRODUCT_DEFINITION_FORMATION",
    "PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE",
    "FINAL_SOLUTION",
];
pub(super) const LAMINATE_TABLE_TYPES: [&str; 4] = [
    "LAMINATE_TABLE",
    "PART_LAMINATE_TABLE",
    "PLY_LAMINATE_TABLE",
    "COMPOSITE_ASSEMBLY_TABLE",
];
pub(super) const PRODUCT_DEFINITION_TYPES: &[&str] = &[
    LAMINATE_TABLE_TYPES[0],
    LAMINATE_TABLE_TYPES[1],
    LAMINATE_TABLE_TYPES[2],
    LAMINATE_TABLE_TYPES[3],
    "PRODUCT_DEFINITION",
    "PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS",
    "DUCTING_SYSTEM",
    "INSTRUMENTATION_AND_CONTROL_SYSTEM",
    "PIPING_COMPONENT_DEFINITION",
    "PIPING_SYSTEM",
    "PLANT_LINE_DEFINITION",
    "PLANT_LINE_SEGMENT_DEFINITION",
    "STRUCTURAL_SYSTEM",
];
const DRAWING_ITEM_OWNER_TYPES: &[&str] = &[
    "DRAWING_SHEET_REVISION",
    "PRESENTATION_VIEW",
    "DRAUGHTING_MODEL",
    "DRAUGHTING_CALLOUT",
];

pub(super) struct ProductData {
    pub(super) product_definition_ids_by_source: BTreeMap<u64, Vec<ProductDefinitionId>>,
    pub(super) product_definition_ids_by_shape: BTreeMap<u64, ProductDefinitionId>,
    pub(super) prototypes_by_definition: BTreeMap<u64, ProductDefinitionId>,
    pub(super) placements: UsagePlacements,
    /// The loss of each definition whose shape representation holds no body.
    pub(super) without_body: BTreeMap<u64, LossNote>,
}

fn join_product_references(ids: impl IntoIterator<Item = u64>) -> String {
    ids.into_iter()
        .map(|id| format!("#{id}"))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn decode(
    exchange: &Exchange,
    geometry: &GeometryData,
    topology: &TopologyData,
    ir: &mut CadIr,
    ctx: &DecodeContext<'_>,
    admitted_ir_entities: &mut u64,
    max_occurrences: usize,
) -> Result<StageOutcome<ProductData>, CodecError> {
    let mut typed = HashSet::new();
    let mut losses = Vec::new();
    let mut formations = BTreeMap::new();
    for (id, record) in exchange.entities_any(PRODUCT_DEFINITION_FORMATION_TYPES) {
        let Some(product) = subtype_parameters(
            record,
            "PRODUCT_DEFINITION_FORMATION",
            PRODUCT_DEFINITION_FORMATION_TYPES,
        )
        .and_then(|parameters| parameters.get(2))
        .and_then(ValueExt::reference) else {
            continue;
        };
        formations.insert(id, product);
    }
    let mut definitions = BTreeMap::new();
    for (id, record) in exchange.entities_any(PRODUCT_DEFINITION_TYPES) {
        let Some(product) = product_definition_parameters(record)
            .and_then(|parameters| parameters.get(2))
            .and_then(ValueExt::reference)
            .and_then(|formation| formations.get(&formation).copied())
        else {
            continue;
        };
        definitions.insert(id, product);
    }
    let mut definitions_by_product_in_source_order = BTreeMap::<u64, Vec<u64>>::new();
    for (&definition, &product) in &definitions {
        let grouped = definitions_by_product_in_source_order
            .entry(product)
            .or_default();

        grouped.push(definition);
    }
    for definitions in definitions_by_product_in_source_order.values_mut() {
        definitions.sort_by(|left, right| {
            let start = |definition: &u64| {
                exchange
                    .records()
                    .get(*definition)
                    .map(|record| record.span.start)
            };
            let left = start(left);
            let right = start(right);
            (left.is_none(), left).cmp(&(right.is_none(), right))
        });
    }
    let mut definition_descriptions = BTreeMap::<u64, String>::new();
    for (id, record) in exchange.entities_any(PRODUCT_DEFINITION_TYPES) {
        let Some(parameters) = product_definition_parameters(record) else {
            continue;
        };
        let Some(_) = parameters
            .get(2)
            .and_then(ValueExt::reference)
            .and_then(|formation| formations.get(&formation).copied())
        else {
            continue;
        };
        let Some(description) = parameters.get(1).and_then(|value| {
            decode_text(
                exchange,
                value,
                &mut losses,
                id,
                "product definition description",
                StepLossCode::MetadataStringInvalid,
            )
        }) else {
            continue;
        };
        if !description.is_empty() {
            definition_descriptions.entry(id).or_insert(description);
        }
    }
    let mut pds = BTreeMap::new();
    for (id, record) in exchange.entities("PRODUCT_DEFINITION_SHAPE") {
        if let Some(definition) =
            named_parameter(record, "PRODUCT_DEFINITION_SHAPE", 2).and_then(ValueExt::reference)
        {
            pds.insert(id, definition);
        }
    }
    let definition_representations = definition_representations(exchange, &pds);
    let mut usages = BTreeMap::new();
    for (id, record) in exchange.entities("NEXT_ASSEMBLY_USAGE_OCCURRENCE") {
        let name = named_parameter(record, "NEXT_ASSEMBLY_USAGE_OCCURRENCE", 1).and_then(|value| {
            decode_text(
                exchange,
                value,
                &mut losses,
                id,
                "assembly occurrence name",
                StepLossCode::MetadataStringInvalid,
            )
        });
        let Some(parent_definition) = named_parameter(record, "NEXT_ASSEMBLY_USAGE_OCCURRENCE", 3)
            .and_then(ValueExt::reference)
        else {
            continue;
        };
        let Some(child_definition) = named_parameter(record, "NEXT_ASSEMBLY_USAGE_OCCURRENCE", 4)
            .and_then(ValueExt::reference)
        else {
            continue;
        };
        usages.insert(
            id,
            Usage {
                parent_definition,
                child_definition,
                name: name.filter(|name| !name.is_empty()),
            },
        );
    }
    let mut shape_bindings = shape_bindings(
        &definition_representations,
        &definitions,
        &usages,
        exchange,
        topology,
        ctx,
    )?;
    // ISO 10303-44 names the relating definition of a usage the assembly. Its
    // shape representation places its components and holds no body of its own.
    let mut assemblies = HashSet::new();
    for usage in usages.values() {
        assemblies.insert(usage.parent_definition);
    }
    let defined_products = unique_index(definitions.values().map(|product| (*product, ())));
    let definition_units = definition_unit_systems(exchange, &definition_representations, ctx)?;

    let mut without_body = BTreeMap::new();
    let mut definition_prototypes = BTreeMap::<u64, ProductDefinitionId>::new();
    let mut product_definition_ids_by_source = BTreeMap::<u64, Vec<ProductDefinitionId>>::new();
    let committed_bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<HashSet<BodyId>>();

    for (step_id, record) in exchange.entities("PRODUCT") {
        let Some(parameters) = record
            .partial("PRODUCT")
            .map(|partial| partial.parameters.as_slice())
        else {
            continue;
        };
        let product_id = parameters
            .first()
            .and_then(|value| {
                decode_text(
                    exchange,
                    value,
                    &mut losses,
                    step_id,
                    "product identifier",
                    StepLossCode::MetadataStringInvalid,
                )
            })
            .filter(|id| !id.is_empty());
        let name = parameters
            .get(1)
            .and_then(|value| {
                decode_text(
                    exchange,
                    value,
                    &mut losses,
                    step_id,
                    "product name",
                    StepLossCode::MetadataStringInvalid,
                )
            })
            .filter(|name| !name.is_empty());
        let product_description = parameters
            .get(2)
            .and_then(|value| {
                decode_text(
                    exchange,
                    value,
                    &mut losses,
                    step_id,
                    "product description",
                    StepLossCode::MetadataStringInvalid,
                )
            })
            .filter(|description| !description.is_empty());
        let product_definitions = definitions_by_product_in_source_order
            .get(&step_id)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let defined = defined_products.get(&step_id);
        let definition_iter = std::iter::once(None)
            .filter(|_| product_definitions.is_empty())
            .chain(product_definitions.iter().copied().map(Some));
        for definition in definition_iter {
            let product_definition_id = definition.map_or_else(
                || Ok::<ProductDefinitionId, CodecError>(product_ir_id(step_id)),
                |definition| {
                    let id =
                        product_definition_ir_id(step_id, definition, defined == Some(&Some(())));

                    definition_prototypes.insert(definition, id.clone());
                    Ok(id)
                },
            )?;
            let definition_description = definition
                .and_then(|definition| definition_descriptions.get(&definition))
                .map(std::borrow::ToOwned::to_owned);
            let description = if defined == Some(&None) {
                definition_description.or_else(|| product_description.clone())
            } else {
                product_description.clone().or(definition_description)
            };
            let bound = definition
                .and_then(|definition| Some((definition, shape_bindings.remove(&definition)?)));
            let bound_definition = bound.as_ref().map(|(definition, _)| *definition);
            let mut bodies = bound.map(|(_, bodies)| bodies).unwrap_or_default();
            let missing = bodies
                .iter()
                .filter(|body| !committed_bodies.contains(*body))
                .map(cadmpeg_ir::ids::BodyId::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            bodies.retain(|body| committed_bodies.contains(body));
            bodies.sort_by(Ord::cmp);
            bodies.dedup();
            let owner = definition.map_or_else(
                || format!("PRODUCT #{step_id}"),
                |definition| format!("PRODUCT_DEFINITION #{definition}"),
            );
            if !missing.is_empty() {
                losses.push(StepLossCode::DecodeWarning.note(format!(
                    "{owner} omitted uncommitted shape body reference(s): {missing}"
                )));
            }
            let is_assembly = definition.is_some_and(|definition| assemblies.contains(&definition));
            if let Some(definition) = bound_definition.filter(|_| bodies.is_empty() && !is_assembly)
            {
                without_body.insert(
                    definition,
                    StepLossCode::DecodeWarning.note(format!(
                        "{owner} has a shape representation with no committed topology body"
                    )),
                );
            }

            let units =
                definition.and_then(|definition| definition_units.get(&definition).cloned());
            ir.model.product_definitions.push(ProductDefinition {
                id: product_definition_id.clone(),
                kind: Some(if is_assembly {
                    ProductDefinitionKind::Assembly
                } else {
                    ProductDefinitionKind::Part
                }),
                source_name: name.as_deref().map(std::borrow::ToOwned::to_owned),
                label: name.as_deref().map(std::borrow::ToOwned::to_owned),
                description,
                part_number: product_id.clone(),
                title: None,
                bom_properties: BTreeMap::new(),
                generated_from: None,
                bodies,
                native_ref: None,
                storage: cadmpeg_ir::products::Storage::Embedded,
                occurrences: Vec::new(),
                instance_bodies: Vec::new(),
                representations: None,
                default_representation: None,
                units,
                general_tolerance: None,
                unstated: None,
                active: None,
            });

            let grouped = product_definition_ids_by_source.entry(step_id).or_default();

            grouped.push(product_definition_id);
        }
        typed.insert(step_id);
    }
    let mut product_definition_ids_by_shape = BTreeMap::new();
    for (&shape_id, &definition) in &pds {
        if let Some(prototype) = definition_prototypes.get(&definition) {
            product_definition_ids_by_shape.insert(shape_id, prototype.clone());
        }
    }
    for id in formations.keys().chain(definitions.keys()) {
        typed.insert(*id);
    }

    let mut child_definitions = BTreeSet::new();
    for usage in usages.values() {
        child_definitions.insert(usage.child_definition);
    }

    let mut roots = Vec::new();
    for &definition in definitions.keys() {
        if child_definitions.contains(&definition) {
            continue;
        }
        let Some(prototype) = definition_prototypes.get(&definition).cloned() else {
            exchange.lost().give_up_for(
                definition,
                Cause::Undecoded,
                &StepLossCode::DecodeWarning.note(format!(
                    "PRODUCT_DEFINITION #{definition} has no local product prototype"
                )),
            );
            continue;
        };
        roots.push((definition, prototype));
    }
    let mut output_truncated_at = None;
    let mut owned = BTreeMap::<ProductDefinitionId, Vec<OccurrenceId>>::new();
    match roots.as_slice() {
        [] => {}
        [(_, prototype)] => {
            owned.entry(prototype.clone()).or_default();
        }
        _ => {
            let document = document_definition_id();
            let root_ids: Vec<_> = roots
                .iter()
                .map(|(_, prototype)| prototype.clone())
                .collect();
            if let Some(stopped) = ir.place_multiple_roots(
                ctx,
                document.clone(),
                &root_ids,
                &mut cadmpeg_ir::changes::products::RootPlacement {
                    max_occurrences,
                    admitted: admitted_ir_entities,
                    label: "step_assembly_occurrence",
                },
                |slot| {
                    OccurrenceId::from(ids::product(
                        kind!("occurrence"),
                        key_word!("definition").dash(roots[slot].0),
                    ))
                },
            )? {
                output_truncated_at = Some((
                    format!("root PRODUCT_DEFINITION #{}", roots[stopped].0),
                    None,
                    if roots.len() >= stopped {
                        roots.len().abs_diff(stopped)
                    } else {
                        0
                    },
                ));
            }
            owned.entry(document).or_default();
        }
    }
    let top = match (
        roots.as_slice(),
        ir.model.product_definitions.as_mut_slice(),
    ) {
        ([(_, prototype)], definitions) => definitions
            .iter_mut()
            .find(|definition| &definition.id == prototype),
        ([], [definition]) if definitions.is_empty() => Some(definition),
        _ => None,
    };
    if let Some(definition) = top {
        definition.storage = Storage::File {
            document: ExternalDocument::default(),
            source: None,
        };
    }
    let placements = usage_placements(ProductRecords {
        exchange,
        geometry,
        pds: &pds,
        definition_representations: &definition_representations,
        usages: &usages,
    });
    let mut usages_by_parent = BTreeMap::<u64, Vec<u64>>::new();
    for (&usage_id, usage) in &usages {
        let grouped = usages_by_parent.entry(usage.parent_definition).or_default();
        grouped.push(usage_id);
    }
    let had_roots = !roots.is_empty();
    let depth_limit = ctx.policy().limits.max_recursion_depth;
    let mut depth_truncated = Vec::new();
    let children = |definition: u64| {
        usages_by_parent
            .get(&definition)
            .map_or(&[][..], Vec::as_slice)
    };
    let mut walk = Descent::new(depth_limit);
    let mut processed_usages = HashSet::new();
    'roots: for (root, _) in &roots {
        if output_truncated_at.is_some() {
            break;
        }
        walk.start(*root);
        while let Some((parent_definition, next)) =
            walk.next_edge(|definition| children(definition).len())
        {
            let usage_id = children(parent_definition)[next];
            let usage = &usages[&usage_id];
            let Some(prototype) = definition_prototypes.get(&usage.child_definition).cloned()
            else {
                processed_usages.insert(usage_id);
                if !placements.is_ambiguous(usage_id) {
                    exchange.lost().give_up_for(
                        usage_id,
                        Cause::Undecoded,
                        &StepLossCode::DecodeWarning.note(format!(
                            "NAUO #{usage_id} references an unresolved child definition"
                        )),
                    );
                }
                continue;
            };
            let Some(owner) = definition_prototypes.get(&parent_definition).cloned() else {
                processed_usages.insert(usage_id);
                continue;
            };
            match walk.enter(usage.child_definition) {
                Ok(()) => {}
                Err(Refusal::Depth) => {
                    processed_usages.insert(usage_id);
                    if !placements.is_ambiguous(usage_id) {
                        depth_truncated.push(usage_id);
                    }
                    continue;
                }
                Err(Refusal::Cycle) => {
                    processed_usages.insert(usage_id);
                    if !placements.is_ambiguous(usage_id) {
                        exchange.lost().give_up_for(
                            usage_id,
                            Cause::Unreadable,
                            &StepLossCode::DecodeWarning.note(format!(
                                "NAUO #{usage_id} closes an assembly definition cycle"
                            )),
                        );
                    }
                    continue;
                }
            }
            if placements.is_ambiguous(usage_id) {
                processed_usages.insert(usage_id);
                continue;
            }
            let id = OccurrenceId::from(ids::product(
                kind!("occurrence"),
                IdentityKey::from(usage_id),
            ));
            if ir.model.occurrences.len() >= max_occurrences {
                output_truncated_at = Some((format!("NAUO #{usage_id}"), Some(usage_id), 0));
                break 'roots;
            }
            processed_usages.insert(usage_id);
            let mut occurrence =
                Occurrence::new(id.clone(), prototype, placements.transform(usage_id));
            occurrence.name = usage.name.as_deref().map(std::borrow::ToOwned::to_owned);
            ir.model.occurrences.push(occurrence);
            owned.entry(owner).or_default().push(id);
            ctx.admit_entities(
                u64_from_index(ir.entity_count()),
                admitted_ir_entities,
                "step_assembly_occurrence",
            )?;
            typed.insert(usage_id);
        }
    }
    placements.charge(exchange, |usage| typed.contains(&usage), &mut losses);
    for definition in &mut ir.model.product_definitions {
        if let Some(occurrences) = owned.remove(&definition.id) {
            definition.occurrences.extend(occurrences);
        }
    }
    for &usage in &depth_truncated {
        exchange.lost().give_up(
            usage,
            Cause::Undecoded,
            format!(
                "NAUO #{usage} is past the recursion depth limit of {depth_limit} \
                 product definition levels"
            ),
        );
    }
    let tops = definitions
        .keys()
        .copied()
        .filter(|definition| !child_definitions.contains(definition));
    let placed = reached(tops, |definition| {
        children(definition)
            .iter()
            .map(|usage| usages[usage].child_definition)
    });
    if let Some((start, usage, mut dropped)) = output_truncated_at {
        if usage.is_some() {
            dropped = usages
                .iter()
                .filter(|(id, candidate)| {
                    placed.contains(&candidate.parent_definition) && !processed_usages.contains(id)
                })
                .count();
        }
        let why = StepLossCode::OccurrenceExpansionOutputTruncated.note(format!(
            "product occurrence decoding stopped at its limit of {max_occurrences} occurrences; \
             {dropped} occurrence(s) starting at {start} are not decoded"
        ));
        match usage {
            Some(usage) => exchange.lost().give_up_for(usage, Cause::Undecoded, &why),
            None => losses.push(why),
        }
    }
    if had_roots {
        for (&usage_id, _) in usages
            .iter()
            .filter(|(_, usage)| !placed.contains(&usage.parent_definition))
        {
            exchange.lost().give_up_for(
                usage_id,
                Cause::Unreadable,
                &StepLossCode::DecodeWarning.note(format!(
                    "NAUO #{usage_id} is reached from no root product definition"
                )),
            );
        }
    }
    if !had_roots && !usages.is_empty() {
        losses.push(
            StepLossCode::DecodeWarning.note("assembly occurrence graph has no resolvable root"),
        );
    }
    let unclaimed_body_mapped_items = apply_body_placements(
        exchange,
        BodyPlacementSources {
            geometry,
            topology,
            definition_representations: &definition_representations,
            usages: &usages,
        },
        ir,
        &mut losses,
        ctx,
    )?;
    for (id, record) in exchange.entities_any(&[
        "APPLICATION_CONTEXT",
        "PRODUCT_CONTEXT",
        "PRODUCT_DEFINITION_CONTEXT",
        "PRODUCT_DEFINITION_SHAPE",
        "SHAPE_DEFINITION_REPRESENTATION",
        "ITEM_DEFINED_TRANSFORMATION",
        "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION",
        "REPRESENTATION_MAP",
        "MAPPED_ITEM",
        "SHAPE_REPRESENTATION_RELATIONSHIP",
        "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION",
    ]) {
        if record.partial("APPLICATION_CONTEXT").is_some()
            && application_context(exchange, record).is_none()
        {
            continue;
        }
        if [
            "APPLICATION_CONTEXT",
            "PRODUCT_CONTEXT",
            "PRODUCT_DEFINITION_CONTEXT",
            "PRODUCT_DEFINITION_SHAPE",
            "SHAPE_DEFINITION_REPRESENTATION",
            "ITEM_DEFINED_TRANSFORMATION",
            "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION",
            "REPRESENTATION_MAP",
            "MAPPED_ITEM",
            "SHAPE_REPRESENTATION_RELATIONSHIP",
        ]
        .iter()
        .any(|name| record.partial(name).is_some())
            || record
                .partial("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION")
                .is_some()
        {
            typed.insert(id);
        }
    }
    for source_id in placements.opaque().chain(unclaimed_body_mapped_items) {
        typed.remove(&source_id);
    }
    Ok(StageOutcome {
        value: ProductData {
            product_definition_ids_by_source,
            product_definition_ids_by_shape,
            prototypes_by_definition: definition_prototypes,
            placements,
            without_body,
        },
        claims: typed.into(),
        losses,
        notes: Vec::new(),
    })
}

#[derive(Clone, Copy)]
struct BodyPlacementSources<'a> {
    geometry: &'a GeometryData,
    topology: &'a TopologyData,
    definition_representations: &'a BTreeMap<u64, BTreeSet<u64>>,
    usages: &'a BTreeMap<u64, Usage>,
}

fn apply_body_placements(
    exchange: &Exchange,
    sources: BodyPlacementSources<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<BTreeSet<u64>, CodecError> {
    let BodyPlacementSources {
        geometry,
        topology,
        definition_representations,
        usages,
    } = sources;
    let mut assembly_representations = BTreeSet::new();
    for representation in usages.values().flat_map(|usage| {
        definition_representations
            .get(&usage.child_definition)
            .into_iter()
            .flatten()
    }) {
        assembly_representations.insert(*representation);
    }

    let mut body_indices = BTreeMap::new();
    for (index, body) in ir.geometry.bodies.iter().enumerate() {
        body_indices.insert(body.id.clone(), index);
    }
    let mut represented = super::topology::representation_bodies::RepresentationBodies::default();
    let mut placements_by_body = BTreeMap::<BodyId, Vec<(u64, Transform)>>::new();
    let mut unclaimed = BTreeSet::new();
    let drawing_owned_items = drawing_owned_items(exchange, ctx)?;
    for (id, item) in exchange.entities("MAPPED_ITEM") {
        if item.partial("MAPPED_ITEM").is_none() {
            continue;
        }
        if drawing_owned_items.contains(&id) {
            continue;
        }
        let Some((representation, origin, target)) = mapped_item_definition(item, exchange) else {
            continue;
        };
        if assembly_representations.contains(&representation) {
            continue;
        }
        if is_two_dimensional_mapping(origin, target, exchange) {
            continue;
        }
        let body_ids = represented.of(representation, exchange, topology, ctx)?;
        if body_ids.is_empty() {
            continue;
        }
        let Ok(Some(transform)) = mapped_item_transform(origin, target, geometry) else {
            unclaimed.insert(id);
            losses.push(
                StepLossCode::DecodeWarning
                    .note(format!("MAPPED_ITEM #{id} has no resolved body placement")),
            );
            continue;
        };
        for body in body_ids.iter() {
            placements_by_body
                .entry(body.clone())
                .or_default()
                .push((id, transform));
        }
    }
    for (body, placements) in placements_by_body {
        let mut unique = Vec::<(u64, Transform)>::new();
        for placement in placements {
            if unique.iter().all(|(_, existing)| *existing != placement.1) {
                unique.push(placement);
            }
        }
        match unique.as_slice() {
            [(_, transform)] => {
                if let Some(index) = body_indices.get(&body) {
                    ir.geometry.bodies[*index].transform = Some(*transform);
                }
            }
            [] => {}
            _ => {
                for &(id, _) in &unique {
                    unclaimed.insert(id);
                }
                let mapped_items = join_product_references(unique.iter().map(|(id, _)| *id));

                losses.push(StepLossCode::BodyConflictingMappedPlacements.note(format!("body {body} has conflicting standalone MAPPED_ITEM placements ({mapped_items}); no body placement was selected")));
            }
        }
    }
    Ok(unclaimed)
}

fn drawing_owned_items(
    exchange: &Exchange,
    ctx: &DecodeContext<'_>,
) -> Result<BTreeSet<u64>, CodecError> {
    let mut pending = Vec::new();
    for record in exchange.records().values() {
        let drawing_owner = record
            .partials
            .iter()
            .any(|partial| DRAWING_ITEM_OWNER_TYPES.contains(&partial.name.as_str()));
        if drawing_owner {
            for value in record
                .partials
                .iter()
                .flat_map(|partial| partial.parameters.iter())
            {
                super::reference::each_entity(value, ctx, "step_drawing_reference_walk", |id| {
                    pending.push(id);
                })?;
            }
        }
    }
    let mut items = BTreeSet::new();
    let mut visited = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if visited.contains(&id) {
            continue;
        }
        visited.insert(id);
        let Some(record) = exchange.records().get(id) else {
            continue;
        };
        if record.partial("MAPPED_ITEM").is_some() {
            items.insert(id);
            continue;
        }
        if let Some(representation_items) = super::representation::items(record) {
            for item in representation_items {
                pending.push(item);
            }
        }
        for partial in record.partials.iter().filter(|partial| {
            matches!(
                partial.name.as_str(),
                "GEOMETRIC_SET" | "GEOMETRIC_CURVE_SET" | "TESSELLATED_GEOMETRIC_SET"
            )
        }) {
            let Some(values) = partial.parameters.iter().find_map(|value| match value {
                Value::List(values) => Some(&values[..]),
                _ => None,
            }) else {
                continue;
            };
            for value in values {
                super::reference::each_entity(value, ctx, "step_drawing_reference_walk", |id| {
                    pending.push(id);
                })?;
            }
        }
    }
    Ok(items)
}

struct Usage {
    parent_definition: u64,
    child_definition: u64,
    name: Option<String>,
}

fn shape_bindings(
    definition_representations: &BTreeMap<u64, BTreeSet<u64>>,
    definitions: &BTreeMap<u64, u64>,
    usages: &BTreeMap<u64, Usage>,
    exchange: &Exchange,
    topology: &TopologyData,
    ctx: &DecodeContext<'_>,
) -> Result<BTreeMap<u64, Vec<BodyId>>, CodecError> {
    let mut result = BTreeMap::<u64, Vec<BodyId>>::new();
    let mut ownership = bodies::RepresentationOwnership::build(
        exchange,
        topology,
        definition_representations,
        definitions,
        usages,
    );
    for (&definition, representations) in definition_representations {
        if !definitions.contains_key(&definition) {
            continue;
        }
        let bodies = ownership.bodies(definition, representations, ctx)?;
        result.entry(definition).or_default().extend(bodies);
    }
    Ok(result)
}

fn definition_unit_systems(
    exchange: &Exchange,
    representations_by_definition: &BTreeMap<u64, BTreeSet<u64>>,
    ctx: &DecodeContext<'_>,
) -> Result<BTreeMap<u64, UnitSystem>, CodecError> {
    let mut result = BTreeMap::new();
    for (&definition, representations) in representations_by_definition {
        let mut resolved: Vec<(UnitSymbol, Option<UnitSymbol>)> = Vec::new();
        let mut all_have_length = true;
        for &representation_id in representations {
            let Some(representation) = exchange.records().get(representation_id) else {
                continue;
            };
            let Some(context_id) = super::geometry::representation_context(representation) else {
                continue;
            };
            let Some(length) =
                super::geometry::context_length_unit_symbol(context_id, exchange, ctx)?
            else {
                all_have_length = false;
                break;
            };
            let angle = super::geometry::context_angle_unit_symbol(context_id, exchange);
            resolved.push((length, angle));
        }
        if !all_have_length {
            continue;
        }
        let Some(&(first_length, first_angle)) = resolved.first() else {
            continue;
        };
        if resolved.iter().all(|&(length, _)| length == first_length) {
            let angle = resolved
                .iter()
                .all(|&(_, angle)| angle == first_angle)
                .then_some(first_angle)
                .flatten();
            result.insert(
                definition,
                UnitSystem {
                    angle,
                    ..UnitSystem::new(first_length)
                },
            );
        }
    }
    Ok(result)
}

pub(super) fn definition_representations(
    exchange: &Exchange,
    pds: &BTreeMap<u64, u64>,
) -> std::collections::BTreeMap<u64, std::collections::BTreeSet<u64>> {
    let mut result = BTreeMap::<u64, BTreeSet<u64>>::new();
    for (_, record) in exchange.entities("SHAPE_DEFINITION_REPRESENTATION") {
        let Some(shape) = named_parameter(record, "SHAPE_DEFINITION_REPRESENTATION", 0)
            .and_then(ValueExt::reference)
        else {
            continue;
        };
        let Some(&definition) = pds.get(&shape) else {
            continue;
        };
        let Some(representation) = named_parameter(record, "SHAPE_DEFINITION_REPRESENTATION", 1)
            .and_then(ValueExt::reference)
        else {
            continue;
        };

        let representations = result.entry(definition).or_default();
        representations.insert(representation);
    }
    result
}

pub(super) fn mapped_item_transform(
    origin: u64,
    target: u64,
    geometry: &GeometryData,
) -> Result<Option<Transform>, TransformError> {
    let Some(from) = transformation_item(origin, geometry) else {
        return Ok(None);
    };
    let Some(to) = transformation_item(target, geometry) else {
        return Ok(None);
    };
    to.compose(from.try_inverse_affine()?).map(Some)
}

fn is_two_dimensional_mapping(origin: u64, target: u64, exchange: &Exchange) -> bool {
    [origin, target].into_iter().all(|id| {
        exchange.records().get(id).is_some_and(|record| {
            record.partial("AXIS2_PLACEMENT_2D").is_some()
                || record
                    .partial("CARTESIAN_TRANSFORMATION_OPERATOR_2D")
                    .is_some()
        })
    })
}

/// The representation that a `MAPPED_ITEM` maps, the origin of the map, and
/// the target of the item.
pub(super) fn mapped_item_definition(
    item: &RawRecord,
    exchange: &Exchange,
) -> Option<(u64, u64, u64)> {
    let (map_index, target_index) = if item.simple_name().is_some() {
        (1, 2)
    } else {
        (0, 1)
    };
    let map = named_parameter(item, "MAPPED_ITEM", map_index)
        .and_then(ValueExt::reference)
        .and_then(|map| exchange.records().get(map))?;
    let origin = named_parameter(map, "REPRESENTATION_MAP", 0).and_then(ValueExt::reference)?;
    let representation =
        named_parameter(map, "REPRESENTATION_MAP", 1).and_then(ValueExt::reference)?;
    let target =
        named_parameter(item, "MAPPED_ITEM", target_index).and_then(ValueExt::reference)?;
    Some((representation, origin, target))
}

fn transformation_item(id: u64, geometry: &GeometryData) -> Option<Transform> {
    geometry
        .placements
        .get(&id)
        .copied()
        .and_then(super::geometry::placement_transform)
        .or_else(|| geometry.transformation_operators.get(&id).copied())
}

fn product_ir_id(id: u64) -> ProductDefinitionId {
    ProductDefinitionId::from(ids::product(kind!("product"), id))
}

fn product_definition_ir_id(
    product: u64,
    definition: u64,
    only_definition: bool,
) -> ProductDefinitionId {
    if only_definition {
        product_ir_id(product)
    } else {
        ProductDefinitionId::from(ids::product(
            kind!("product"),
            IdentityKey::from(product)
                .dash(key_word!("definition"))
                .dash(definition),
        ))
    }
}

fn subtype_parameters<'a>(
    record: &'a RawRecord,
    keyword: &str,
    subtypes: &[&str],
) -> Option<&'a [Value]> {
    if let Some(partial) = record.partial(keyword) {
        return Some(partial.parameters.as_slice());
    }
    record
        .simple_name()
        .filter(|name| subtypes.contains(name))
        .map(|_| record.partials.first().parameters.as_slice())
}

pub(super) fn product_definition_parameters(record: &RawRecord) -> Option<&[Value]> {
    subtype_parameters(record, "PRODUCT_DEFINITION", PRODUCT_DEFINITION_TYPES)
}

#[cfg(test)]
pub(crate) mod tests;

pub(crate) fn document_definition_id() -> ProductDefinitionId {
    ProductDefinitionId::from(ids::product(kind!("product"), key_word!("document")))
}

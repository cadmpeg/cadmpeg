// SPDX-License-Identifier: Apache-2.0
//! Product structure: the root product, the sub-assemblies stored in its
//! document, and the component instances they place.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::attributes::{AttributeTarget, SourceAttribute};
use cadmpeg_ir::design::nested_override::NestedOverride;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AttributeId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::ExternalDocument;

use crate::container::{ExternalReference, InnerDir, OuterContainerDeclaration, V5DocumentKind};
use crate::legacy_entity::restatement::DesignSource;
use crate::legacy_entity::RunStreams;
use crate::loss::CatiaLossCode;
use crate::native::display::BlockDisplay;
use crate::native::named_records::NamedRecords;
use crate::native::object_layer::ObjectLayer;
use crate::native::CatiaNative;

mod connectors;
mod constraints;
mod graph;
mod joints;
mod paths;
mod placement;
pub(crate) mod structure;

use constraints::{Constraints, Geometry};
use joints::occurrence_path;
use paths::Step;
use structure::{Component, DocumentLink, Instance, Placement, Structure, Texts};

const DOCUMENT_EXTENSIONS: [&str; 4] = [".catpart", ".catproduct", ".catshape", ".cgr"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProductAdmission {
    NotTransferred,
    Transferred(ProductLosses),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProductLosses {
    placements: PlacementLosses,
    unread_instances: bool,
    unread_components: bool,
    recorded_part_number: bool,
    assumed_paths: u64,
    external_occurrences: u64,
    external_documents: u64,
    inactive: u64,
    connections: ConnectionLosses,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct ConnectionLosses {
    unread: u64,
    feature_inputs: u64,
    unread_attributes: u64,
    assumed_kinds: u64,
    unread_geometry: u64,
    assumed_senses: u64,
}

impl ConnectionLosses {
    fn of(constraints: &Constraints) -> Self {
        let elements = |of: fn(&Geometry) -> bool| u64_from_index(constraints.elements(of));
        Self {
            unread: constraints.unread,
            feature_inputs: constraints.feature_inputs,
            unread_attributes: u64_from_index(
                constraints
                    .stated
                    .iter()
                    .filter(|constraint| constraint.has_unread_attribute())
                    .count(),
            ),
            assumed_kinds: u64_from_index(
                constraints
                    .pairs()
                    .filter(|pair| pair.assumed_type.is_some())
                    .count(),
            ),
            unread_geometry: elements(|geometry| *geometry == Geometry::Unread),
            assumed_senses: elements(|geometry| matches!(geometry, Geometry::Unsided(_))),
        }
    }

    fn notes(self) -> impl Iterator<Item = LossNote> {
        [
            (
                self.unread_attributes,
                CatiaLossCode::AssemblyConstraintAttributeUnread,
                "transferred constraint(s) name an attribute that this decode does not read",
            ),
            (
                self.unread,
                CatiaLossCode::AssemblyConstraintsNotTransferred,
                "connection(s) between components were not transferred",
            ),
            (
                self.feature_inputs,
                CatiaLossCode::AssemblyFeatureInputsNotTransferred,
                "connection(s) hold the inputs of a pattern, a symmetry, or another feature of \
                 the assembly, which does not transfer",
            ),
            (
                self.assumed_kinds,
                CatiaLossCode::AssemblyConstraintKindAssumed,
                "constraint(s) have a type whose relation is assumed",
            ),
            (
                self.unread_geometry,
                CatiaLossCode::AssemblyConnectorGeometryUnread,
                "picked element(s) of transferred constraints have no read geometry",
            ),
            (
                self.assumed_senses,
                CatiaLossCode::AssemblyConnectorSenseAssumed,
                "picked face(s) store no side and take the stored normal as the outward normal",
            ),
        ]
        .into_iter()
        .filter(|(count, _, _)| *count > 0)
        .map(|(count, code, message)| code.note(format!("{count} {message}")).with_count(count))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PlacementLosses {
    unread: bool,
    assumed: bool,
    contextual: u64,
    unread_contextual: u64,
}

pub(crate) fn record_losses(
    losses: &mut Vec<LossNote>,
    admission: ProductAdmission,
    kind: V5DocumentKind,
) {
    match admission {
        ProductAdmission::Transferred(found) => {
            if found.placements.unread {
                losses.push(
                    CatiaLossCode::AssemblyPlacementsNotTransferred
                        .note("the product stores a component instance without a rigid position"),
                );
            }
            if found.placements.assumed {
                losses.push(CatiaLossCode::AssemblyInstancePlacementAssumed.note(
                    "a component instance stores no position and takes the frame of its assembly",
                ));
            }
            if found.placements.contextual > 0 {
                losses.push(
                    CatiaLossCode::AssemblyNestedPlacementAssumed
                        .note(format!(
                            "{} position(s) of an instance inside a component are read in the \
                             frame of the component",
                            found.placements.contextual
                        ))
                        .with_count(found.placements.contextual),
                );
            }
            if found.placements.unread_contextual > 0 {
                losses.push(
                    CatiaLossCode::AssemblyNestedStateNotTransferred
                        .note(format!(
                            "{} instance(s) inside a component state a position, a show state, an \
                             activation state, or a flexible component that does not transfer",
                            found.placements.unread_contextual
                        ))
                        .with_count(found.placements.unread_contextual),
                );
            }
            if found.inactive > 0 {
                losses.push(
                    CatiaLossCode::AssemblyActivationAssumed
                        .note(format!(
                            "{} component instance(s) with an activation state of zero are read \
                             as left out of the product or of the bill of materials",
                            found.inactive
                        ))
                        .with_count(found.inactive),
                );
            }
            if found.unread_instances {
                losses.push(
                    CatiaLossCode::AssemblyInstancesNotTransferred.note(
                        "the product stores a component instance this decode does not transfer",
                    ),
                );
            }
            if found.unread_components {
                losses.push(CatiaLossCode::AssemblyComponentLinkUnread.note(
                    "a component instance names its component by a link that this decode does not read",
                ));
            }
            losses.extend(found.connections.notes());
            if found.recorded_part_number {
                losses.push(CatiaLossCode::AssemblyInstancePartNumberAssumed.note(
                    "a component of another document takes the part number that its instance recorded at insertion",
                ));
            }
            if found.assumed_paths > 0 {
                losses.push(
                    CatiaLossCode::AssemblyComponentPathAssumed
                        .note(format!(
                            "{} component(s) take the first of several stored filenames that \
                             have the stem of their part number",
                            found.assumed_paths
                        ))
                        .with_count(found.assumed_paths),
                );
            }
            if found.external_occurrences > 0 {
                losses.push(
                    CatiaLossCode::AssemblyComponentsExternal
                        .note(format!(
                            "{} occurrence(s) reference {} external document(s) that are not opened",
                            found.external_occurrences, found.external_documents
                        ))
                        .with_count(found.external_occurrences),
                );
            }
        }
        ProductAdmission::NotTransferred if kind.is_non_part() => {
            losses.push(CatiaLossCode::SourceNonPartDocumentKind.note(format!(
                "document kind is {}; the container is not a CATPart",
                kind.as_str()
            )));
        }
        ProductAdmission::NotTransferred => {}
    }
}

const READ_CONTAINERS: [&str; 6] = [
    "CATProdCont",
    "CATMechProdCont",
    "CATCtorProxyCont",
    "CATKweProxyCont",
    "CATMaterialCont",
    "CameraStartupContainer",
];
const EMPTY_CONTAINER: usize = 2;

pub(crate) fn application_data_loss(native: &CatiaNative) -> Option<LossNote> {
    let graphs = native
        .object_graphs
        .iter()
        .filter(|graph| graph.legacy_run.is_none())
        .map(|graph| (graph.outer_container.as_ref(), graph.records.len()));
    let runs = native
        .legacy_entity_runs
        .iter()
        .map(|run| (run.outer_container.as_ref(), run.identities.len()));
    let classes = graphs
        .chain(runs)
        .filter(|(_, records)| *records > EMPTY_CONTAINER)
        .filter_map(|(container, _)| Some(container?.class_name.as_str()))
        .filter(|class| !READ_CONTAINERS.contains(class))
        .collect::<BTreeSet<_>>();
    (!classes.is_empty()).then(|| {
        CatiaLossCode::AssemblyApplicationDataNotTransferred
            .note(format!(
                "{} container(s) hold the data of another application, which does not transfer: {}",
                classes.len(),
                classes.iter().copied().collect::<Vec<_>>().join(", ")
            ))
            .with_count(u64_from_index(classes.len()))
    })
}

pub(crate) fn admission(
    ctx: &DecodeContext<'_>,
    kind: V5DocumentKind,
    data: &[u8],
    outer: Option<(&InnerDir, &[OuterContainerDeclaration])>,
) -> Result<ProductAdmission, CodecError> {
    if kind != V5DocumentKind::CatProduct {
        return Ok(ProductAdmission::NotTransferred);
    }
    let streams = RunStreams::of_charged(ctx, data)?;
    let runs = streams.runs();
    let design = DesignSource::new(ctx, data, &runs, outer)?;
    let layer = ObjectLayer::for_design(ctx, &design)?;
    let named = NamedRecords::of(
        design.bytes(),
        &layer.catalogs,
        &layer.object_graphs,
        &layer.entity_records,
    );
    let structure = graph::read(ctx, design.bytes(), &named, &[])?;
    match structure.as_ref() {
        Some(structure) => admitted(structure),
        None => Ok(ProductAdmission::NotTransferred),
    }
}

pub(crate) fn read(
    ctx: &DecodeContext<'_>,
    kind: V5DocumentKind,
    data: &[u8],
    named: &NamedRecords<'_>,
    displays: &[BlockDisplay<'_>],
) -> Result<Option<Structure>, CodecError> {
    if kind != V5DocumentKind::CatProduct {
        return Ok(None);
    }
    graph::read(ctx, data, named, displays)
}

pub(crate) fn apply(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    structure: Option<&Structure>,
    own_name: Option<&str>,
    references: &[ExternalReference],
) -> Result<ProductAdmission, CodecError> {
    let Some(structure) = structure else {
        return Ok(ProductAdmission::NotTransferred);
    };
    let (definitions, assumed_paths) = emit(ctx, ir, structure, own_name, references)?;
    joints::emit(ctx, ir, structure, &definitions)?;
    Ok(ProductAdmission::Transferred(ProductLosses {
        assumed_paths,
        ..losses(structure)?
    }))
}

fn admitted(structure: &Structure) -> Result<ProductAdmission, CodecError> {
    Ok(ProductAdmission::Transferred(losses(structure)?))
}

fn losses(structure: &Structure) -> Result<ProductLosses, CodecError> {
    let placed = |placement| {
        structure
            .instances()
            .any(|instance| instance.placement == placement)
    };
    let inactive_instances = u64_from_index(
        structure
            .instances()
            .map(|instance| instance.activation)
            .filter(|activation| activation.is_inactive())
            .count(),
    );
    let inactive_contextual = u64_from_index(
        structure
            .contextual
            .iter()
            .filter(|instance| instance.state.activation.suppressed() == Some(true))
            .count(),
    );
    let inactive = inactive_instances
        .checked_add(inactive_contextual)
        .ok_or_else(|| CodecError::malformed("CATIA inactive product instance count overflow"))?;
    Ok(ProductLosses {
        placements: PlacementLosses {
            unread: placed(Placement::Unread),
            assumed: placed(Placement::AssumedFrame),
            contextual: u64_from_index(
                structure
                    .contextual
                    .iter()
                    .filter(|instance| instance.state.transform.is_some())
                    .count(),
            ),
            unread_contextual: u64_from_index(structure.unread_contextual),
        },
        unread_instances: structure.unread_instances,
        unread_components: structure
            .instances()
            .any(|instance| matches!(instance.component, Component::Unread(_))),
        recorded_part_number: structure.instances().any(|instance| {
            instance.recorded_part_number.is_some()
                && !matches!(instance.component, Component::Embedded(_))
        }),
        assumed_paths: 0,
        external_occurrences: u64_from_index(
            structure
                .instances()
                .filter(|instance| {
                    matches!(
                        instance.component,
                        Component::Document(_) | Component::Unlinked { .. }
                    )
                })
                .count(),
        ),
        external_documents: u64_from_index(
            structure
                .instances()
                .filter(|instance| {
                    matches!(
                        instance.component,
                        Component::Document(_) | Component::Unlinked { .. }
                    )
                })
                .map(|instance| &instance.component)
                .collect::<HashSet<_>>()
                .len(),
        ),
        inactive,
        connections: ConnectionLosses::of(&structure.constraints),
    })
}

fn occurrence_id(instance: u32) -> OccurrenceId {
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("catia", "product", "occurrence"),
        instance,
    )
}

fn definition_id(
    structure: &Structure,
    root: &ProductDefinitionId,
    entity_id: u32,
) -> ProductDefinitionId {
    if structure
        .definitions
        .first()
        .is_some_and(|definition| definition.entity_id == entity_id)
    {
        return root.clone();
    }
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("catia", "product", "definition"),
        entity_id,
    )
}

pub(crate) struct ColorTarget {
    pub(crate) target: InstanceTarget<AppearanceTarget>,
    pub(crate) ordered: bool,
}

pub(crate) struct ColorTargets<'s> {
    graph: &'s str,
    targets: HashMap<u32, ColorTarget>,
    inner: HashSet<u32>,
}

impl<'s> ColorTargets<'s> {
    pub(crate) fn of(structure: &'s Structure, root: &ProductDefinitionId) -> Option<Self> {
        let graph = structure.graph()?;
        let mut targets = HashMap::new();
        let mut inner = HashSet::new();
        for definition in &structure.definitions {
            let id = definition_id(structure, root, definition.entity_id);
            targets.insert(
                definition.entity_id,
                ColorTarget {
                    target: AppearanceTarget::Definition(id).into(),
                    ordered: !definition.instances.is_empty(),
                },
            );
        }
        for instance in structure.instances() {
            targets.insert(
                instance.entity_id,
                ColorTarget {
                    target: AppearanceTarget::Occurrence(occurrence_id(instance.entity_id)).into(),
                    ordered: true,
                },
            );
        }
        for instance in &structure.contextual {
            let Some((Step::Stored(stored), above)) = instance.path.split_last() else {
                inner.insert(instance.entity_id);
                continue;
            };
            targets.insert(
                instance.entity_id,
                ColorTarget {
                    target: InstanceTarget {
                        entity: AppearanceTarget::Occurrence(occurrence_id(*stored)),
                        path: Some(occurrence_path(above)),
                        state: None,
                    },
                    ordered: true,
                },
            );
        }
        Some(Self {
            graph,
            targets,
            inner,
        })
    }

    pub(crate) fn is_inner(&self, graph: &str, entity_id: u32) -> bool {
        graph == self.graph && self.inner.contains(&entity_id)
    }

    pub(crate) fn get(&self, graph: &str, entity_id: u32) -> Option<&ColorTarget> {
        (graph == self.graph)
            .then(|| self.targets.get(&entity_id))
            .flatten()
    }
}

fn emit(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    structure: &Structure,
    own_name: Option<&str>,
    references: &[ExternalReference],
) -> Result<(HashMap<u32, ProductDefinitionId>, u64), CodecError> {
    let Some(root) = ir
        .model
        .product_definitions
        .iter()
        .position(ProductDefinition::is_root)
    else {
        return Ok((HashMap::new(), 0));
    };
    let root_id = &ir.model.product_definitions[root].id;
    let embedded = structure
        .definitions
        .iter()
        .map(|definition| {
            let entity_id = definition.entity_id;
            (entity_id, definition_id(structure, root_id, entity_id))
        })
        .collect::<HashMap<_, _>>();
    let mut overrides = overrides(ctx, structure)?;
    let (documents, assumed_paths) = emit_documents(ctx, ir, structure, own_name, references)?;
    for (index, definition) in structure.definitions.iter().enumerate() {
        let mut occurrences = Vec::with_capacity(definition.instances.len());
        for instance in &definition.instances {
            let prototype = match &instance.component {
                Component::Embedded(entity_id) => embedded.get(entity_id),
                component => documents.get(component),
            }
            .ok_or_else(|| CodecError::malformed("product instance without a component"))?;
            ctx.charge_entities(1, "catia product occurrence")?;
            let id = occurrence_id(instance.entity_id);
            let mut occurrence = Occurrence::new(
                id.clone(),
                prototype.clone(),
                instance.placement.transform(),
            );
            occurrence.name.clone_from(&instance.name);
            occurrence.visible = instance.visible;
            occurrence.suppressed = instance.activation.suppressed();
            occurrence.excluded_from_bom =
                instance.activation.bill_of_materials.map(|active| !active);
            occurrence.overrides = overrides.remove(&instance.entity_id).unwrap_or_default();
            ir.model.occurrences.push(occurrence);
            emit_attributes(ctx, ir, instance, &id)?;
            occurrences.push(id);
        }
        if index == 0 {
            let root = &mut ir.model.product_definitions[root];
            root.kind = Some(ProductDefinitionKind::Assembly);
            if definition.name.is_some() {
                root.source_name.clone_from(&definition.name);
            }
            root.part_number.clone_from(&definition.part_number);
            state_texts(root, &definition.texts);
            if let (Some(own), Storage::File { document, .. }) = (own_name, &mut root.storage) {
                document.path = NonBlankString::new(own);
            }
            root.occurrences.extend(occurrences);
        } else if let Some(id) = embedded.get(&definition.entity_id) {
            ctx.charge_entities(1, "catia embedded product")?;
            let mut product = ProductDefinition::new(id.clone(), Storage::Embedded);
            product.kind = (!occurrences.is_empty()).then_some(ProductDefinitionKind::Assembly);
            product.source_name.clone_from(&definition.name);
            product.part_number.clone_from(&definition.part_number);
            state_texts(&mut product, &definition.texts);
            product.occurrences = occurrences;
            ir.model.product_definitions.push(product);
        }
    }
    Ok((embedded, assumed_paths))
}

fn state_texts(definition: &mut ProductDefinition, texts: &Texts) {
    definition.description.clone_from(&texts.description);
    definition
        .bom_properties
        .extend(texts.others.iter().filter_map(|(name, text)| {
            let name = NonBlankString::new(*name)?;
            Some((name, text.clone()))
        }));
}

fn overrides(
    ctx: &DecodeContext<'_>,
    structure: &Structure,
) -> Result<HashMap<u32, Vec<NestedOverride>>, CodecError> {
    let mut overrides = HashMap::<u32, Vec<NestedOverride>>::new();
    for instance in &structure.contextual {
        let state = instance.state;
        if !state.overrides() {
            continue;
        }
        let Some((Step::Stored(outermost), below)) = instance.path.split_first() else {
            continue;
        };
        ctx.charge_entities(1, "catia nested occurrence state")?;
        overrides
            .entry(*outermost)
            .or_default()
            .push(NestedOverride {
                transform: state.transform,
                suppressed: state.activation.suppressed(),
                visible: state.visible,
                ..NestedOverride::new(occurrence_path(below))
            });
    }
    Ok(overrides)
}

fn emit_attributes(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    instance: &Instance,
    occurrence: &OccurrenceId,
) -> Result<(), CodecError> {
    for (index, (name, value)) in instance.attributes.iter().enumerate() {
        ctx.charge_entities(1, "catia occurrence attribute")?;
        let id = format!("catia:product:attribute#{}-{index}", instance.entity_id);
        ir.model.attributes.push(SourceAttribute {
            values: vec![value.clone()],
            ..SourceAttribute::new(
                AttributeId::mint(id).map_err(CodecError::malformed)?,
                AttributeTarget::Occurrence(occurrence.clone()).into(),
                name.clone(),
            )
        });
    }
    Ok(())
}

fn emit_documents<'s>(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    structure: &'s Structure,
    own_name: Option<&str>,
    references: &[ExternalReference],
) -> Result<(HashMap<&'s Component, ProductDefinitionId>, u64), CodecError> {
    let mut latest = HashMap::<&Component, &Instance>::new();
    let mut components = Vec::new();
    for instance in structure.instances() {
        if matches!(instance.component, Component::Embedded(_)) {
            continue;
        }
        latest
            .entry(&instance.component)
            .and_modify(|last| {
                if instance.entity_id > last.entity_id {
                    *last = instance;
                }
            })
            .or_insert_with(|| {
                components.push(&instance.component);
                instance
            });
    }
    let unique_stems = cadmpeg_core::decode::unique_keys(
        latest
            .values()
            .filter_map(|instance| instance.recorded_part_number.as_deref().map(stem)),
    );
    let mut ids = HashMap::new();
    let mut assumed_paths = 0_u64;
    for (index, component) in components.into_iter().enumerate() {
        ctx.charge_entities(1, "catia product document")?;
        let ordinal = u32::try_from(index)
            .map_err(|_| CodecError::malformed("product document ordinal overflow"))?;
        let id = ProductDefinitionId::compose(
            &cadmpeg_ir::identity_namespace!("catia", "product", "document"),
            ordinal,
        );
        let latest = latest.get(component);
        let part_number = latest.and_then(|instance| instance.recorded_part_number.clone());
        let stated_kind = match component {
            Component::Document(_) => latest.and_then(|instance| instance.document_kind),
            _ => None,
        };
        let linked = part_number
            .as_deref()
            .filter(|name| unique_stems.contains(&stem(name)))
            .and_then(|name| linked_path(name, stated_kind, own_name, references));
        assumed_paths = assumed_paths
            .checked_add(u64::from(linked.as_ref().is_some_and(|path| path.assumed)))
            .ok_or_else(|| CodecError::malformed("CATIA assumed product path count overflow"))?;
        let mut document = ExternalDocument {
            path: linked.and_then(|path| NonBlankString::new(path.name)),
            ..ExternalDocument::default()
        };
        let kind = stated_kind.or_else(|| {
            document
                .path
                .as_ref()
                .and_then(|path| definition_kind(path.as_str()))
        });
        if let Component::Document(link) = component {
            document.document_id = NonBlankString::new(document_id(link));
            document.object = NonBlankString::new(link.entity_id.to_string());
        }
        let mut definition = ProductDefinition::new(id.clone(), Storage::External(document));
        definition.part_number = part_number;
        definition.kind = kind;
        ir.model.product_definitions.push(definition);
        ids.insert(component, id);
    }
    Ok((ids, assumed_paths))
}

fn document_id(link: &DocumentLink) -> String {
    let document = link
        .document
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .concat();
    format!("{document}-{:08x}", link.time)
}

struct LinkedPath<'a> {
    name: &'a str,
    assumed: bool,
}

fn linked_path<'a>(
    part_number: &'a str,
    stated_kind: Option<ProductDefinitionKind>,
    own_name: Option<&str>,
    references: &'a [ExternalReference],
) -> Option<LinkedPath<'a>> {
    let wanted = stem(part_number);
    if own_name.map(stem).as_ref() == Some(&wanted) {
        return None;
    }
    let mut files = BTreeSet::new();
    let names = references
        .iter()
        .map(|reference| reference.target.as_str())
        .filter(|target| stem(target) == wanted && files.insert(file_name(target)))
        .collect::<Vec<_>>();
    let Some(&first) = names.first() else {
        let lower = part_number.to_ascii_lowercase();
        return DOCUMENT_EXTENSIONS
            .iter()
            .any(|extension| lower.ends_with(extension))
            .then_some(LinkedPath {
                name: part_number,
                assumed: false,
            });
    };
    let mut fitting = names.iter().copied().filter(|name| {
        let kind = definition_kind(name);
        kind.is_some() && (stated_kind.is_none() || kind == stated_kind)
    });
    Some(match (fitting.next(), fitting.next()) {
        (Some(name), other) => LinkedPath {
            name,
            assumed: other.is_some(),
        },
        (None, _) => LinkedPath {
            name: first,
            assumed: names.len() > 1,
        },
    })
}

fn definition_kind(filename: &str) -> Option<ProductDefinitionKind> {
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".catpart") {
        Some(ProductDefinitionKind::Part)
    } else if lower.ends_with(".catproduct") {
        Some(ProductDefinitionKind::Assembly)
    } else {
        None
    }
}

fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_lowercase()
}

fn stem(name: &str) -> String {
    let lower = file_name(name);
    DOCUMENT_EXTENSIONS
        .iter()
        .find_map(|extension| lower.strip_suffix(extension))
        .unwrap_or(&lower)
        .to_owned()
}

#[cfg(test)]
mod tests;

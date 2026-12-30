// SPDX-License-Identifier: Apache-2.0
//! Transfer of exact CATIA reference history nodes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::graph::follow;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::ids::{Identity, IdentityComponent};

use crate::operation::{Operation, PrincipalPlane, Record as OperationRecord};
use crate::sketch_record::{ConstraintRecord, ProfileMarks, SketchRecord};
use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;

use crate::ids::neutral_history_id;
use crate::native::entity_record::CatiaEntityRecord;
use crate::native::feature_tree::compact_entries;
use crate::native::named_records::{NamedRecord, NamedRecords};
use crate::native::paired_records::PairedRecords;
use crate::native::{
    CatiaDesignObject, CatiaDesignObjectRelationSource, CatiaNative, CatiaObjectRecord,
};

#[derive(Debug, Default, PartialEq)]
pub(crate) struct DesignFeatureTransfer {
    pub(crate) principal_plane_records: HashSet<String>,
    pub(crate) reference_plane_records: HashSet<String>,
    pub(crate) sketch_owner_records: HashSet<String>,
    pub(crate) operations: Vec<OperationRecord>,
    pub(crate) constraints: Vec<ConstraintRecord>,
    pub(crate) unpaired_compact_count: usize,
}

impl DesignFeatureTransfer {
    pub(crate) fn consumed_records(&self) -> impl Iterator<Item = &String> {
        self.principal_plane_records
            .union(&self.sketch_owner_records)
            .chain(self.reference_plane_records.iter())
    }

    pub(crate) fn sketches(&self) -> impl Iterator<Item = &SketchRecord> {
        self.operations
            .iter()
            .filter_map(|record| match &record.operation {
                Operation::Sketch(sketch) => Some(&**sketch),
                _ => None,
            })
    }

    pub(crate) fn sketches_mut(&mut self) -> impl Iterator<Item = &mut SketchRecord> {
        self.operations
            .iter_mut()
            .filter_map(|record| match &mut record.operation {
                Operation::Sketch(sketch) => Some(&mut **sketch),
                _ => None,
            })
    }

    pub(crate) fn by_design_object(&self) -> HashMap<&str, &OperationRecord> {
        self.operations
            .iter()
            .map(|record| (record.native_ref.as_str(), record))
            .collect()
    }

    fn parents(&self, native: &CatiaNative) -> HashMap<FeatureId, Vec<FeatureId>> {
        let design_objects = design_objects_by_id(native);
        let by_object = self.by_design_object();
        let mut nearest = HashMap::new();
        let mut parents = HashMap::new();
        for record in &self.operations {
            let mut selected = Vec::new();
            let mut seen = HashSet::new();
            let relations = design_objects
                .get(record.native_ref.as_str())
                .map_or(&[][..], |object| &object.relations);
            for relation in relations {
                if !matches!(
                    &relation.source,
                    CatiaDesignObjectRelationSource::Payload { .. }
                ) {
                    continue;
                }
                let target = relation
                    .target_design_object
                    .as_deref()
                    .and_then(|target| {
                        follow(target, &mut nearest, |id| {
                            let Some(object) = design_objects.get(id) else {
                                return ControlFlow::Break(None);
                            };
                            match (by_object.get(id), object.owner_design_object.as_deref()) {
                                (None, Some(owner)) => ControlFlow::Continue(owner),
                                (feature, _) => ControlFlow::Break(feature.copied()),
                            }
                        })
                    })
                    .filter(|target| target.id != record.id && target.ordinal < record.ordinal);
                if let Some(target) = target {
                    if seen.insert(&target.id) {
                        selected.push(target.id.clone());
                    }
                }
            }
            if !selected.is_empty() {
                parents.insert(record.id.clone(), selected);
            }
        }
        parents
    }

    fn assign_dependencies(&mut self, native: &CatiaNative) {
        let mut parents = self.parents(native);
        for record in &mut self.operations {
            record.parents = parents.remove(&record.id).unwrap_or_default();
        }
    }
}

fn design_objects_by_id(native: &CatiaNative) -> HashMap<&str, &CatiaDesignObject> {
    native
        .design_objects
        .iter()
        .map(|object| (object.id.as_str(), object))
        .collect()
}

pub(crate) fn transfer_design_features(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    native: &CatiaNative,
    named: &NamedRecords<'_>,
    graph_scope: &crate::object_graph::ModelingGraphScope,
) -> Result<DesignFeatureTransfer, cadmpeg_core::CodecError> {
    let objects = native
        .object_graphs
        .iter()
        .flat_map(|graph| &graph.records)
        .collect::<Vec<_>>();
    let records = objects
        .iter()
        .map(|record| (record.id.as_str(), *record))
        .collect::<HashMap<_, _>>();
    let pairs = PairedRecords::new(&native.entity_records, &objects);
    let design_objects = design_objects_by_id(native);
    let class_of = |object: &CatiaDesignObject| {
        pairs
            .pair(&object.parent, object.owner_entity_id)
            .filter(|(_, record)| Some(record.id.as_str()) == object.owner_record.as_deref())
            .and_then(|(entity, _)| entity.compact_class.as_ref())
            .and_then(|class| crate::classes::read(&class.name))
    };
    let mut transfer = DesignFeatureTransfer::default();

    for object in native
        .design_objects
        .iter()
        .filter(|object| graph_scope.contains(object.parent.as_str()))
    {
        let is_plane = class_of(object).is_none_or(|class| crate::classes::PLANES.contains(&class));
        let definition = reference_plane_record(object, &records).filter(|_| is_plane);
        if let Some(definition) = definition {
            let plane = object
                .owner_design_object
                .as_deref()
                .and_then(|owner| design_objects.get(owner).copied())
                .filter(|owner| class_of(owner) == Some(crate::classes::PLANE))
                .unwrap_or(object);
            transfer_reference_plane(ctx, &mut transfer, plane, definition)?;
        }
    }

    admit_compact_features(ctx, native, named, graph_scope, &pairs, &mut transfer)?;
    transfer.assign_dependencies(native);
    Ok(transfer)
}

fn record(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    object: &CatiaDesignObject,
    operation: impl FnOnce(&FeatureId) -> Operation,
) -> Result<OperationRecord, CodecError> {
    let id = crate::native::feature_id(&object.id)?;
    ctx.charge_entities(1, "admit CATIA design feature")?;
    let operation = operation(&id);
    Ok(OperationRecord {
        id,
        native_ref: object.id.clone(),
        ordinal: object.first_field_byte_offset,
        operation,
        parents: Vec::new(),
    })
}

fn transfer_reference_plane(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    transfer: &mut DesignFeatureTransfer,
    plane: &CatiaDesignObject,
    definition: &CatiaObjectRecord,
) -> Result<(), CodecError> {
    transfer
        .operations
        .push(record(ctx, plane, |_| Operation::Plane)?);
    transfer
        .reference_plane_records
        .insert(definition.id.clone());
    Ok(())
}

fn reference_plane_record<'a>(
    object: &CatiaDesignObject,
    records: &HashMap<&str, &'a CatiaObjectRecord>,
) -> Option<&'a CatiaObjectRecord> {
    let owner_class = object.owner_class.as_ref()?;
    is_admitted_native_reference_plane_class(&owner_class.name).then_some(())?;
    let owner_record_id = object.owner_record.as_deref()?;
    let owner_record = records.get(owner_record_id).copied()?;
    (owner_record.class_name() == Some(owner_class.name.as_str())
        && owner_record.class_entry() == Some(owner_class.entry.as_str())
        && owner_record.entity_id() == Some(object.owner_entity_id)
        && owner_record.design_object.as_deref() == object.owner_design_object.as_deref())
    .then_some(owner_record)
}

fn is_admitted_native_reference_plane_class(name: &str) -> bool {
    matches!(name, "GSMPlaneAngle" | "GSMPlaneOffset")
}

pub(crate) fn principal_plane(class: &str, second: Option<&str>) -> Option<PrincipalPlane> {
    if class == crate::classes::PLANE {
        return PrincipalPlane::from_class(second?);
    }
    PrincipalPlane::from_class(class)
}

fn history_id(native_id: &str, kind: &IdentityComponent) -> Result<Option<Identity>, CodecError> {
    match neutral_history_id(native_id, kind) {
        Ok(id) => Ok(Some(id)),
        Err(CodecError::Malformed(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

fn is_sketch(
    named: &NamedRecords<'_>,
    entity: &CatiaEntityRecord,
    class: &str,
    second: Option<&str>,
) -> bool {
    use crate::classes::{EARLY_SKETCH, SKETCH, SKETCH_SUPPORTS};
    (class == SKETCH && second == Some("Sketch"))
        || (class == EARLY_SKETCH
            && named
                .record(&entity.object_graph, entity.entity_id)
                .and_then(|record| named.target(record, "AbsoluteAxis"))
                .is_some_and(|support| SKETCH_SUPPORTS.contains(&support.class())))
}

/// Whether the owner chain of `record` holds the `GenerativeTool` that the
/// `GenerTool` field of its own owner selects. `record` then restates a record
/// of a feature that the pattern repeats.
fn is_pattern_copy<'n>(
    named: &NamedRecords<'_>,
    record: &'n NamedRecord<'_>,
    known: &mut HashMap<(&'n str, u32), Option<()>>,
) -> bool {
    let start = (record.entity.object_graph.as_str(), record.entity.entity_id);
    follow(start, known, |(graph, id)| {
        let link = named.record(graph, id);
        let Some((link, owner)) = link.and_then(|it| Some((it, it.object.owner_entity_id()?)))
        else {
            return ControlFlow::Break(None);
        };
        let is_tool = link.class() == crate::classes::GENERATIVE_TOOL
            && named
                .record(graph, owner)
                .is_some_and(|pattern| pattern.fields().entity("GenerTool") == Some(id));
        if is_tool {
            ControlFlow::Break(Some(()))
        } else {
            ControlFlow::Continue((graph, owner))
        }
    })
    .is_some()
}

fn admit_compact_features(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    native: &CatiaNative,
    named: &NamedRecords<'_>,
    graph_scope: &crate::object_graph::ModelingGraphScope,
    pairs: &PairedRecords<'_, '_>,
    transfer: &mut DesignFeatureTransfer,
) -> Result<(), CodecError> {
    let catalogs = native
        .catalogs
        .iter()
        .map(|catalog| (catalog.id.as_str(), catalog))
        .collect::<HashMap<_, _>>();
    let graphs = native
        .object_graphs
        .iter()
        .filter(|graph| graph_scope.contains(graph.id.as_str()))
        .filter_map(|graph| {
            let catalog = catalogs.get(graph.catalog.as_deref()?)?;
            Some((graph.id.as_str(), (graph, *catalog)))
        })
        .collect::<HashMap<_, _>>();
    let design_objects = design_objects_by_id(native);
    let mut admitted = transfer
        .operations
        .iter()
        .map(|record| record.id.clone())
        .collect::<HashSet<_>>();
    let mut pattern_copies = HashMap::new();
    for entity in &native.entity_records {
        let Some((graph, catalog)) = graphs.get(entity.object_graph.as_str()) else {
            continue;
        };
        let Some(class) = entity.compact_class.as_ref() else {
            continue;
        };
        let second = compact_entries(entity.definition_prefix(), catalog)
            .map(|(_, second)| second.value.as_str());
        let plane = principal_plane(&class.name, second);
        if plane.is_none()
            && (!is_sketch(named, entity, &class.name, second)
                || named
                    .record(graph.id.as_str(), entity.entity_id)
                    .is_some_and(|record| is_pattern_copy(named, record, &mut pattern_copies)))
        {
            continue;
        }
        let Some((_, object)) = pairs.pair(graph.id.as_str(), entity.entity_id) else {
            transfer.unpaired_compact_count = transfer
                .unpaired_compact_count
                .checked_add(1)
                .ok_or_else(|| {
                    CodecError::malformed("CATIA unpaired compact feature count overflow")
                })?;
            continue;
        };
        let native_id = crate::native::design_object_id(graph.byte_offset, entity.entity_id);
        let feature = crate::native::feature_id(&native_id)?;
        if !admitted.insert(feature.clone()) {
            continue;
        }
        let (record, ordinal) = match design_objects.get(native_id.as_str()) {
            Some(design_object) => (native_id.clone(), design_object.first_field_byte_offset),
            None => (object.id.clone(), entity.byte_offset),
        };
        let operation = if let Some(plane) = plane {
            transfer.principal_plane_records.insert(object.id.clone());
            Operation::Origin { plane }
        } else {
            let Some(id) = history_id(&native_id, &cadmpeg_ir::identity_component!("sketch"))?
            else {
                transfer.unpaired_compact_count = transfer
                    .unpaired_compact_count
                    .checked_add(1)
                    .ok_or_else(|| {
                        CodecError::malformed("CATIA unpaired compact feature count overflow")
                    })?;
                continue;
            };
            ctx.charge_entities(1, "admit CATIA design sketch")?;
            transfer.sketch_owner_records.insert(object.id.clone());
            Operation::Sketch(Box::new(SketchRecord {
                id: SketchId::from(id),
                feature: feature.clone(),
                name: None,
                native_ref: record.clone(),
                compact: true,
                frame: None,
                curves: Vec::new(),
                splines: Vec::new(),
                projections: Vec::new(),
                minted_points: Vec::new(),
                unstated_constraints: false,
                unread_entities: true,
                profile_marks: ProfileMarks::Settled,
            }))
        };
        ctx.charge_entities(1, "admit CATIA design feature")?;
        transfer.operations.push(OperationRecord {
            id: feature,
            native_ref: record,
            ordinal,
            operation,
            parents: Vec::new(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;

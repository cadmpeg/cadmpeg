// SPDX-License-Identifier: Apache-2.0
//! Transfer of exact CATIA reference history nodes.

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::ids::{Identity, IdentityComponent};

use crate::operation::{Operation, PrincipalPlane, Record as OperationRecord};
use crate::sketch::record::{ConstraintRecord, SketchRecord};
use std::collections::{HashMap, HashSet};

use crate::chain_walk::{ChainStep, ChainStops};

use crate::design_v11;
use crate::ids::neutral_history_id;
use crate::native::entity_record::CatiaEntityRecord;
use crate::native::feature_tree::compact_entries;
use crate::native::named_records::NamedRecords;
use crate::native::paired_records::PairedRecords;
use crate::native::{
    CatiaDesignObject, CatiaDesignObjectRelationSource, CatiaNative, CatiaObjectRecord,
};

#[derive(Debug, Default, PartialEq)]
pub(crate) struct DesignFeatureTransfer {
    pub(crate) principal_plane_records: HashSet<String>,
    pub(crate) reference_plane_records: HashSet<String>,
    pub(crate) sketch_owner_records: HashSet<String>,
    /// The admitted features, in source order. A sketch feature holds its
    /// sketch.
    pub(crate) operations: Vec<OperationRecord>,
    /// Constraint ranges admitted for those sketches.
    pub(crate) constraints: Vec<ConstraintRecord>,
    /// Compact principal-plane or sketch entity records skipped because no
    /// paired object record or neutral identity resolved.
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

    /// The admitted features by the design object they come from.
    pub(crate) fn by_design_object(&self) -> HashMap<&str, &OperationRecord> {
        self.operations
            .iter()
            .map(|record| (record.native_ref.as_str(), record))
            .collect()
    }

    /// The earlier transferred features each exact payload reference selects. A
    /// target may resolve through its complete owner-design-object chain.
    /// Storage selectors, unresolved targets, self-links, and forward targets
    /// do not establish history edges.
    fn parents(&self, native: &CatiaNative) -> HashMap<FeatureId, Vec<FeatureId>> {
        let design_objects = design_objects_by_id(native);
        let by_object = self.by_design_object();
        let mut nearest = nearest_features(&design_objects, &by_object);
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
                    .and_then(|target| nearest.of(target))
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

/// Walk one exact owner-design-object chain to the first object that
/// `is_stop` accepts.
///
/// A missing object, a chain end or a cycle answers `None`.
pub(crate) fn owner_chain_step<'a>(
    id: &'a str,
    object: Option<&'a CatiaDesignObject>,
    is_stop: impl FnOnce(&str) -> bool,
) -> ChainStep<&'a str> {
    let Some(object) = object else {
        return ChainStep::End;
    };
    if is_stop(id) {
        return ChainStep::Stop;
    }
    object
        .owner_design_object
        .as_deref()
        .filter(|parent| *parent != id)
        .map_or(ChainStep::End, ChainStep::Next)
}

/// The nearest transferred feature on each exact owner chain.
///
/// Structural groups may sit between a native feature object and another
/// feature object. Stop at the first transferred feature so a nested feature
/// keeps its immediate structural parent. A missing link or a cycle rejects
/// the chain instead of inferring a relationship from field vocabulary.
struct NearestFeatures<'a, F> {
    stops: ChainStops<&'a str, F>,
    features: &'a HashMap<&'a str, &'a OperationRecord>,
}

fn nearest_features<'a>(
    design_objects: &'a HashMap<&'a str, &'a CatiaDesignObject>,
    features: &'a HashMap<&'a str, &'a OperationRecord>,
) -> NearestFeatures<'a, impl FnMut(&'a str) -> ChainStep<&'a str>> {
    NearestFeatures {
        stops: ChainStops::new(move |id: &'a str| {
            owner_chain_step(id, design_objects.get(id).copied(), |id| {
                features.contains_key(id)
            })
        }),
        features,
    }
}

impl<'a, F: FnMut(&'a str) -> ChainStep<&'a str>> NearestFeatures<'a, F> {
    fn of(&mut self, design_object: &'a str) -> Option<&'a OperationRecord> {
        self.stops
            .stop(design_object)
            .and_then(|object| self.features.get(object).copied())
    }
}

/// Transfer exact owner-bound reference history nodes.
pub(crate) fn transfer_design_features(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    native: &CatiaNative,
    named: &NamedRecords<'_>,
    graph_scope: &crate::decode::ModelingGraphScope,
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
            .and_then(|class| design_v11::classes::read(&class.name))
    };
    let mut transfer = DesignFeatureTransfer::default();

    for object in native
        .design_objects
        .iter()
        .filter(|object| graph_scope.contains(object.parent.as_str()))
    {
        let is_plane =
            class_of(object).is_none_or(|class| design_v11::classes::PLANES.contains(&class));
        let definition = reference_plane_record(object, &records).filter(|_| is_plane);
        if let Some(definition) = definition {
            // A definition record that a plane owns is not a second plane.
            let plane = object
                .owner_design_object
                .as_deref()
                .and_then(|owner| design_objects.get(owner).copied())
                .filter(|owner| class_of(owner) == Some(design_v11::classes::PLANE))
                .unwrap_or(object);
            transfer_reference_plane(ctx, &mut transfer, plane, definition)?;
        }
    }

    admit_compact_features(ctx, native, named, graph_scope, &pairs, &mut transfer)?;
    transfer.assign_dependencies(native);
    Ok(transfer)
}

/// The record of the feature `object` is.
fn record(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    object: &CatiaDesignObject,
    operation: impl FnOnce(&FeatureId) -> Operation,
) -> Result<OperationRecord, CodecError> {
    let id = FeatureId::from(neutral_history_id(
        &object.id,
        &cadmpeg_ir::identity_component!("feature"),
    )?);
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

/// The record that declares `object` as a plane of an admitted class.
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

/// The principal plane that a compact definition states: `GSMPlane` and then
/// the plane name, or the plane name as the class.
pub(crate) fn principal_plane(class: &str, second: Option<&str>) -> Option<PrincipalPlane> {
    if class == design_v11::classes::PLANE {
        return PrincipalPlane::from_class(second?);
    }
    PrincipalPlane::from_class(class)
}

/// A neutral identity, or `None` where the native identity has no such form.
fn history_id(native_id: &str, kind: &IdentityComponent) -> Result<Option<Identity>, CodecError> {
    match neutral_history_id(native_id, kind) {
        Ok(id) => Ok(Some(id)),
        Err(CodecError::Malformed(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Whether an entity is a sketch: its definition selects `PRTSketch` and then
/// `Sketch`, or it has the class `Sketch` and selects a sketch support.
fn is_sketch(
    named: &NamedRecords<'_>,
    entity: &CatiaEntityRecord,
    class: &str,
    second: Option<&str>,
) -> bool {
    use design_v11::classes::{EARLY_SKETCH, SKETCH, SKETCH_SUPPORTS};
    (class == SKETCH && second == Some("Sketch"))
        || (class == EARLY_SKETCH
            && named
                .record(&entity.object_graph, entity.entity_id)
                .and_then(|record| named.target(record, "AbsoluteAxis"))
                .is_some_and(|support| SKETCH_SUPPORTS.contains(&support.class())))
}

/// Admit the entities whose definition states a principal plane, or that are
/// sketches. The feature identity is the design-object
/// identity of the entity, the same identity a listed tree member uses. The
/// native record is the paired object record. A feature already admitted under
/// that identity is left as it is.
fn admit_compact_features(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    native: &CatiaNative,
    named: &NamedRecords<'_>,
    graph_scope: &crate::decode::ModelingGraphScope,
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
        if plane.is_none() && !is_sketch(named, entity, &class.name, second) {
            continue;
        }
        let Some((_, object)) = pairs.pair(graph.id.as_str(), entity.entity_id) else {
            transfer.unpaired_compact_count += 1;
            continue;
        };
        let native_id = crate::native::design_object_id(graph.byte_offset, entity.entity_id);
        let Some(feature) = history_id(&native_id, &cadmpeg_ir::identity_component!("feature"))?
            .map(FeatureId::from)
        else {
            transfer.unpaired_compact_count += 1;
            continue;
        };
        if !admitted.insert(feature.clone()) {
            continue;
        }
        // The design object keys history and constraints like every other
        // feature; the paired object record stands in only when the graph
        // holds no design object for the entity.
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
                transfer.unpaired_compact_count += 1;
                continue;
            };
            ctx.charge_entities(1, "admit CATIA design sketch")?;
            transfer.sketch_owner_records.insert(object.id.clone());
            Operation::Sketch(Box::new(SketchRecord {
                id: SketchId::from(id),
                feature: feature.clone(),
                native_ref: record.clone(),
                compact: true,
                frame: None,
                curves: Vec::new(),
                splines: Vec::new(),
                projections: Vec::new(),
                unstated_constraints: false,
                unread_entities: true,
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

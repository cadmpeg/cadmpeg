// SPDX-License-Identifier: Apache-2.0
//! Transfer of exact CATIA reference history nodes.

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::sketches::SketchId;

use crate::operation::{Operation, PrincipalPlane, Record as OperationRecord};
use crate::sketch::record::{ConstraintRecord, SketchRecord};
use std::collections::{HashMap, HashSet};

use crate::chain_walk::{ChainStep, ChainStops};

use crate::design_v11;
use crate::ids::neutral_history_id;
use crate::native::paired_records::PairedRecords;
use crate::native::{
    CatiaDesignObject, CatiaDesignObjectRelationSource, CatiaNative, CatiaObjectRecord,
};
use crate::object_graph::{PayloadField, PayloadSubtype};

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

    /// Write the copies the feature and sketch arenas carry.
    pub(crate) fn write_arenas(&self, ir: &mut CadIr) -> Result<(), CodecError> {
        ir.model
            .sketches
            .extend(self.sketches().map(SketchRecord::arena));
        ir.model
            .sketch_constraints
            .extend(self.constraints.iter().map(ConstraintRecord::arena));
        ir.model
            .features
            .extend(self.operations.iter().filter_map(OperationRecord::arena));
        for record in &self.operations {
            if let Some(owner) = &record.owner {
                ir.model
                    .set_feature_regeneration_parent(&record.id, owner)?;
            }
        }
        Ok(())
    }

    /// The structural parent of each feature, as the object graph states it.
    ///
    /// The object graph records an exact owner-design-object chain. The
    /// nearest transferred feature on a complete chain is a feature parent;
    /// intermediate non-feature groups do not change that identity. Do not use
    /// a field relation here: those relations are typed incidences, but their
    /// operation roles remain unresolved. A malformed owner cycle or a parent
    /// that does not precede its child is omitted rather than creating an
    /// invalid history.
    fn owners(&self, native: &CatiaNative) -> HashMap<FeatureId, FeatureId> {
        let design_objects = design_objects_by_id(native);
        let by_object = self.by_design_object();
        let mut nearest = nearest_features(&design_objects, &by_object);
        let mut owners = HashMap::new();
        for record in &self.operations {
            let owner = design_objects
                .get(record.native_ref.as_str())
                .and_then(|object| object.owner_design_object.as_deref())
                .and_then(|owner| nearest.of(owner))
                .filter(|owner| owner.id != record.id && owner.ordinal < record.ordinal);
            if let Some(owner) = owner {
                owners.insert(record.id.clone(), owner.id.clone());
            }
        }
        for feature in cyclic_feature_parents(&owners) {
            owners.remove(&feature);
        }
        owners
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
        let mut owners = self.owners(native);
        let mut parents = self.parents(native);
        for record in &mut self.operations {
            record.owner = owners.remove(&record.id);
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

/// Features whose parent chain reaches a cycle.
fn cyclic_feature_parents(parents: &HashMap<FeatureId, FeatureId>) -> Vec<FeatureId> {
    let mut chain_ends = ChainStops::new(|feature: &FeatureId| {
        parents
            .get(feature)
            .map_or(ChainStep::Stop, ChainStep::Next)
    });
    let mut cyclic = Vec::new();
    for feature in parents.keys() {
        if chain_ends.stop(feature).is_none() {
            cyclic.push(feature.clone());
        }
    }
    cyclic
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
    let mut transfer = DesignFeatureTransfer::default();

    for object in native
        .design_objects
        .iter()
        .filter(|object| graph_scope.contains(object.parent.as_str()))
    {
        let class = pairs
            .pair(&object.parent, object.owner_entity_id)
            .filter(|(_, record)| Some(record.id.as_str()) == object.owner_record.as_deref())
            .and_then(|(entity, _)| entity.compact_class.as_ref())
            .and_then(|class| design_v11::classes::read(&class.name));
        let admits = |classes: &[&str]| class.is_none_or(|class| classes.contains(&class));
        let plane_candidate = principal_plane_candidate(object, &records)
            .filter(|_| admits(&[design_v11::classes::PLANE]));
        let sketch_owner =
            sketch_candidate(object, &records).filter(|_| admits(&[design_v11::classes::SKETCH]));
        let reference_plane = reference_plane_candidate(object, &records)
            .filter(|_| admits(&design_v11::classes::PLANES));
        match (plane_candidate, sketch_owner, reference_plane) {
            (Some(candidate), None, None) => {
                transfer_principal_plane(ctx, &mut transfer, &candidate)?;
            }
            (None, Some(owner_record), None) => {
                transfer_sketch(ctx, &mut transfer, object, owner_record)?;
            }
            (None, None, Some(candidate)) => {
                transfer_reference_plane(ctx, &mut transfer, &candidate)?;
            }
            _ => {
                // One object cannot safely occupy two neutral feature identities.
                // Leave all declarations unresolved so the feature-id map cannot
                // overwrite one transfer with another.
            }
        }
    }

    transfer.assign_dependencies(native);
    Ok(transfer)
}

/// The record of the feature `object` is.
fn record(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    object: &CatiaDesignObject,
    class: &str,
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
        class: class.to_owned(),
        operation,
        owner: None,
        parents: Vec::new(),
    })
}

fn transfer_principal_plane(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    transfer: &mut DesignFeatureTransfer,
    candidate: &PrincipalPlaneCandidate<'_>,
) -> Result<(), CodecError> {
    let plane = candidate.plane;
    transfer.operations.push(record(
        ctx,
        candidate.object,
        candidate.declaration_class,
        |_| Operation::Origin { plane },
    )?);
    transfer.principal_plane_records.extend(
        candidate
            .declarations
            .iter()
            .map(|record| record.id.clone()),
    );
    Ok(())
}

fn transfer_reference_plane(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    transfer: &mut DesignFeatureTransfer,
    candidate: &ReferencePlaneCandidate<'_>,
) -> Result<(), CodecError> {
    transfer
        .operations
        .push(record(ctx, candidate.object, candidate.kind, |_| {
            Operation::Plane
        })?);
    transfer
        .reference_plane_records
        .insert(candidate.owner_record.id.clone());
    Ok(())
}

fn transfer_sketch(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    transfer: &mut DesignFeatureTransfer,
    object: &CatiaDesignObject,
    owner_record: &CatiaObjectRecord,
) -> Result<(), CodecError> {
    let id = match neutral_history_id(&object.id, &cadmpeg_ir::identity_component!("sketch")) {
        Ok(id) => SketchId::from(id),
        Err(CodecError::Malformed(_)) => return Ok(()),
        Err(error) => return Err(error),
    };
    ctx.charge_entities(1, "admit CATIA design sketch")?;
    transfer
        .operations
        .push(record(ctx, object, "Sketch", |feature| {
            Operation::Sketch(Box::new(SketchRecord {
                id,
                feature: feature.clone(),
                native_ref: object.id.clone(),
                frame: None,
            }))
        })?);
    transfer
        .sketch_owner_records
        .insert(owner_record.id.clone());
    Ok(())
}

struct ReferencePlaneCandidate<'a> {
    object: &'a CatiaDesignObject,
    owner_record: &'a CatiaObjectRecord,
    kind: &'a str,
}

fn reference_plane_candidate<'a>(
    object: &'a CatiaDesignObject,
    records: &HashMap<&str, &'a CatiaObjectRecord>,
) -> Option<ReferencePlaneCandidate<'a>> {
    let owner_class = object.owner_class.as_ref()?;
    is_admitted_native_reference_plane_class(&owner_class.name).then_some(())?;
    let owner_record_id = object.owner_record.as_deref()?;
    let owner_record = records.get(owner_record_id).copied()?;
    (owner_record.class_name() == Some(owner_class.name.as_str())
        && owner_record.class_entry() == Some(owner_class.entry.as_str())
        && owner_record.entity_id() == Some(object.owner_entity_id)
        && owner_record.design_object.as_deref() == object.owner_design_object.as_deref())
    .then_some(ReferencePlaneCandidate {
        object,
        owner_record,
        kind: owner_class.name.as_str(),
    })
}

fn is_admitted_native_reference_plane_class(name: &str) -> bool {
    matches!(name, "GSMPlaneAngle" | "GSMPlaneOffset")
}

struct PrincipalPlaneCandidate<'a> {
    object: &'a CatiaDesignObject,
    declarations: Vec<&'a CatiaObjectRecord>,
    plane: PrincipalPlane,
    declaration_class: &'a str,
}
fn principal_plane_candidate<'a>(
    object: &'a CatiaDesignObject,
    records: &HashMap<&str, &'a CatiaObjectRecord>,
) -> Option<PrincipalPlaneCandidate<'a>> {
    object.owner_record.as_ref()?;
    let declarations = object
        .fields
        .iter()
        .map(|field| records.get(field.as_str()).copied())
        .collect::<Option<Vec<_>>>()?;
    let first = declarations.first()?;
    let class_name = first.class_name()?;
    let class_entry = first.class_entry()?;
    let plane = principal_plane(class_name)?;
    declarations
        .iter()
        .all(|record| {
            record.class_name() == Some(class_name)
                && record.class_entry() == Some(class_entry)
                && complete_empty_declaration(record, &object.id, object.owner_entity_id)
        })
        .then_some(PrincipalPlaneCandidate {
            object,
            declarations,
            plane,
            declaration_class: class_name,
        })
}

fn sketch_candidate<'a>(
    object: &CatiaDesignObject,
    records: &HashMap<&str, &'a CatiaObjectRecord>,
) -> Option<&'a CatiaObjectRecord> {
    let owner_class = object.owner_class.as_ref()?;
    (owner_class.name == "Sketch").then_some(())?;
    let owner_record_id = object.owner_record.as_deref()?;
    let owner_record = records.get(owner_record_id).copied()?;
    (owner_record.class_name() == Some("Sketch")
        && owner_record.class_entry() == Some(owner_class.entry.as_str())
        && owner_record.design_object.as_deref() == object.owner_design_object.as_deref())
    .then_some(owner_record)
}

fn principal_plane(class_name: &str) -> Option<PrincipalPlane> {
    match class_name {
        "xy-plane" => Some(PrincipalPlane::Xy),
        "yz-plane" => Some(PrincipalPlane::Yz),
        "zx-plane" => Some(PrincipalPlane::Zx),
        _ => None,
    }
}

fn bound_declaration(
    record: &CatiaObjectRecord,
    design_object: &str,
    owner_entity_id: u32,
) -> bool {
    record.design_object.as_deref() == Some(design_object)
        && record.owner_entity_id() == Some(owner_entity_id)
}

fn complete_empty_declaration(
    record: &CatiaObjectRecord,
    design_object: &str,
    owner_entity_id: u32,
) -> bool {
    bound_declaration(record, design_object, owner_entity_id)
        && record.storage_ref().is_none()
        && record.references.is_empty()
        && record.subtype() == PayloadSubtype::Empty
        && record.payload.size == 1
        && record.payload.fields == [PayloadField::Terminator]
}

#[cfg(test)]
mod tests;

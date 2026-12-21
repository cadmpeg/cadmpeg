// SPDX-License-Identifier: Apache-2.0
//! Compact `ConstraintDYS` records of an admitted compact sketch.
//!
//! The sketch owns a `ConstraintDYS` record when the roster holds it, or when
//! a head reference of the object selects the `SolveManager` whose entity
//! identity is one greater than the sketch. The 46-byte blob carries the
//! type. The first counted reference group carries the operands.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;

use super::record::{ConstraintOperand, ConstraintRecord, SketchRecord, TypedConstraint};
use crate::design_feature::DesignFeatureTransfer;
use crate::ids::neutral_history_id;
use crate::native::entity_record::CatiaEntityRecord;
use crate::native::paired_records::PairedRecords;
use crate::native::{CatiaDesignObject, CatiaNative, CatiaObjectRecord};
use crate::object_graph::{HeadToken, PayloadField};

const BLOB_LEN: usize = 46;
const TYPE_MARKER_OFFSET: usize = 22;
const TYPE_MARKER: [u8; 3] = [0x05, 0x00, 0x09];
const TYPE_OFFSET: usize = 25;
const TYPE_VERTICAL: u32 = 49;
const TYPE_HORIZONTAL: u32 = 50;
const TYPE_PARALLEL: u32 = 46;
// resource-cap: MAX_GROUP = 2
const MAX_GROUP: u32 = 16;

/// Transfer compact sketch constraints whose type and operands close.
pub(crate) fn transfer(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    native: &CatiaNative,
    feature_transfer: &mut DesignFeatureTransfer,
    graph_scope: &crate::decode::ModelingGraphScope,
) -> Result<(), cadmpeg_core::CodecError> {
    let objects = native
        .object_graphs
        .iter()
        .flat_map(|graph| &graph.records)
        .collect::<Vec<_>>();
    let pairs = PairedRecords::new(&native.entity_records, &objects);
    let records = unique_records(
        objects
            .iter()
            .copied()
            .map(|record| (record.id.as_str(), record)),
    );
    let design_objects = unique_records(
        native
            .design_objects
            .iter()
            .map(|object| (object.id.as_str(), object)),
    );
    let entities = unique_records(
        native
            .entity_records
            .iter()
            .map(|entity| ((entity.object_graph.as_str(), entity.entity_id), entity)),
    );
    let mut claimed = HashMap::<(String, u32), usize>::new();
    let sketches = feature_transfer.sketches().cloned().collect::<Vec<_>>();
    let mut owned = Vec::new();
    for sketch in &sketches {
        let Some(object) = roster_record(sketch, &records, &design_objects) else {
            owned.push(Vec::new());
            continue;
        };
        if !graph_scope.contains(object.parent.as_str()) {
            owned.push(Vec::new());
            continue;
        }
        let members = members(sketch, object, native, &pairs, &entities);
        for entity in &members {
            *claimed
                .entry((entity.object_graph.clone(), entity.entity_id))
                .or_insert(0) += 1;
        }
        owned.push(members);
    }
    let mut admitted = HashSet::new();
    let mut transferred = Vec::new();
    let mut unstated = Vec::new();
    for (sketch, members) in sketches.iter().zip(owned) {
        let mut leftover = false;
        let mut records_out = Vec::new();
        for entity in members {
            if claimed
                .get(&(entity.object_graph.clone(), entity.entity_id))
                .copied()
                != Some(1)
            {
                leftover = true;
                continue;
            }
            let Some((_, object)) = pairs.pair(entity.object_graph.as_str(), entity.entity_id)
            else {
                leftover = true;
                continue;
            };
            let Some(typed) = read_typed(sketch, entity, object, &entities) else {
                leftover = true;
                continue;
            };
            let Ok(id) = neutral_history_id(
                &entity.id,
                &cadmpeg_ir::identity_component!("sketch-constraint"),
            )
            .map(SketchConstraintId::from) else {
                leftover = true;
                continue;
            };
            if !admitted.insert(id.clone()) {
                leftover = true;
                continue;
            }
            ctx.charge_entities(1, "admit CATIA sketch constraint")?;
            records_out.push(ConstraintRecord {
                id,
                sketch: sketch.id.clone(),
                kind: typed.kind(),
                properties: BTreeMap::default(),
                operand: ConstraintOperand {
                    native_kind: typed.kind(),
                    field: None,
                    role: None,
                    object_index: None,
                    native_ref: None,
                },
                typed: Some(typed),
                native_ref: Some(entity.id.clone()),
            });
        }
        transferred.extend(records_out);
        unstated.push(leftover);
    }
    feature_transfer.constraints.extend(transferred);
    for (sketch, leftover) in feature_transfer.sketches_mut().zip(unstated) {
        sketch.unstated_constraints = leftover;
    }
    Ok(())
}

fn members<'a>(
    sketch: &SketchRecord,
    object: &CatiaObjectRecord,
    native: &'a CatiaNative,
    pairs: &PairedRecords<'_, '_>,
    entities: &HashMap<(&str, u32), &'a CatiaEntityRecord>,
) -> Vec<&'a CatiaEntityRecord> {
    let graph = object.parent.as_str();
    let mut roster = Vec::new();
    let mut seen = HashSet::new();
    for reference in &object.references {
        let entity_id = reference.entity_id();
        if !seen.insert(entity_id) {
            continue;
        }
        roster.push(entity_id);
    }
    let solver = sketch_solver(sketch, graph, entities);
    let mut members = Vec::new();
    let mut taken = HashSet::new();
    for entity_id in &roster {
        let Some(entity) = entities.get(&(graph, *entity_id)).copied() else {
            continue;
        };
        if class_name(entity) != Some("ConstraintDYS") {
            continue;
        }
        if taken.insert(entity.entity_id) {
            members.push(entity);
        }
    }
    let Some(solver) = solver else {
        return members;
    };
    for entity in &native.entity_records {
        if entity.object_graph != graph || class_name(entity) != Some("ConstraintDYS") {
            continue;
        }
        if taken.contains(&entity.entity_id) {
            continue;
        }
        let Some((_, record)) = pairs.pair(graph, entity.entity_id) else {
            continue;
        };
        if record
            .head
            .iter()
            .any(|token| matches!(token, HeadToken::Reference(id) if *id == solver))
            && taken.insert(entity.entity_id)
        {
            members.push(entity);
        }
    }
    members
}

fn sketch_solver(
    sketch: &SketchRecord,
    graph: &str,
    entities: &HashMap<(&str, u32), &CatiaEntityRecord>,
) -> Option<u32> {
    let sketch_id = sketch_entity_id(sketch)?;
    let solver = sketch_id.checked_add(1)?;
    let entity = entities.get(&(graph, solver)).copied()?;
    (class_name(entity) == Some("SolveManager")).then_some(solver)
}

fn sketch_entity_id(sketch: &SketchRecord) -> Option<u32> {
    sketch
        .id
        .as_str()
        .rsplit_once('-')
        .and_then(|(_, id)| id.parse().ok())
}

fn read_typed(
    sketch: &SketchRecord,
    entity: &CatiaEntityRecord,
    object: &CatiaObjectRecord,
    entities: &HashMap<(&str, u32), &CatiaEntityRecord>,
) -> Option<TypedConstraint> {
    let kind = blob_type(&object.payload.fields)?;
    let group = first_group(&object.payload.fields)?;
    let operands = geometric_operands(entity.object_graph.as_str(), &group, entities);
    match kind {
        TYPE_VERTICAL => {
            let [Operand::Line(line), Operand::AxisV] = operands.as_slice() else {
                return None;
            };
            Some(TypedConstraint::Vertical(line_entity(sketch, line)?))
        }
        TYPE_HORIZONTAL => {
            let [Operand::Line(line)] = operands.as_slice() else {
                return None;
            };
            Some(TypedConstraint::Horizontal(line_entity(sketch, line)?))
        }
        TYPE_PARALLEL => {
            let [Operand::Line(a), Operand::Line(b)] = operands.as_slice() else {
                return None;
            };
            Some(TypedConstraint::Parallel(
                line_entity(sketch, a)?,
                line_entity(sketch, b)?,
            ))
        }
        _ => None,
    }
}

enum Operand<'a> {
    Line(&'a CatiaEntityRecord),
    AxisV,
    Other,
}

fn geometric_operands<'a>(
    graph: &str,
    group: &[u32],
    entities: &HashMap<(&str, u32), &'a CatiaEntityRecord>,
) -> Vec<Operand<'a>> {
    let mut operands = Vec::new();
    for entity_id in group {
        let Some(entity) = entities.get(&(graph, *entity_id)).copied() else {
            continue;
        };
        match class_name(entity) {
            Some("2DLine") => operands.push(Operand::Line(entity)),
            Some("2DAxis_VDirection") => operands.push(Operand::AxisV),
            Some("2DPoint" | "2DCircle" | "2DAxis_Origin" | "2DAxis_HDirection") => {
                operands.push(Operand::Other);
            }
            _ => {}
        }
    }
    operands
}

fn line_entity(sketch: &SketchRecord, entity: &CatiaEntityRecord) -> Option<SketchEntityId> {
    sketch.curves.iter().find_map(|curve| {
        (curve.native_ref == entity.id && matches!(curve.curve, PlanarCurve::Line { .. }))
            .then(|| curve.id.clone())
    })
}

fn blob_type(fields: &[PayloadField]) -> Option<u32> {
    fields.iter().find_map(|field| match field {
        PayloadField::Blob { bytes, .. } => type_from_blob(bytes),
        _ => None,
    })
}

fn type_from_blob(bytes: &[u8]) -> Option<u32> {
    if bytes.len() != BLOB_LEN {
        return None;
    }
    if bytes.get(TYPE_MARKER_OFFSET..TYPE_MARKER_OFFSET + 3) != Some(TYPE_MARKER.as_slice()) {
        return None;
    }
    View::u32_le_at(bytes, TYPE_OFFSET)
}

fn first_group(fields: &[PayloadField]) -> Option<Vec<u32>> {
    let mut index = 0;
    while index < fields.len() {
        match &fields[index] {
            PayloadField::Terminator => return None,
            PayloadField::Atom { value, .. } if (1..=MAX_GROUP).contains(value) => {
                let Ok(count) = usize::try_from(*value) else {
                    index += 1;
                    continue;
                };
                let mut refs = Vec::new();
                let mut cursor = index + 1;
                while refs.len() < count {
                    match fields.get(cursor) {
                        Some(PayloadField::Reference { value, .. }) => {
                            refs.push(*value);
                            cursor += 1;
                        }
                        _ => break,
                    }
                }
                if refs.len() == count {
                    return Some(refs);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn class_name(entity: &CatiaEntityRecord) -> Option<&str> {
    entity
        .compact_class
        .as_ref()
        .map(|class| class.name.as_str())
}

fn unique_records<'a, K: Copy + Eq + std::hash::Hash, T>(
    items: impl Iterator<Item = (K, &'a T)>,
) -> HashMap<K, &'a T> {
    let mut records = HashMap::new();
    let mut ambiguous = HashSet::new();
    for (id, item) in items {
        if records.insert(id, item).is_some() {
            ambiguous.insert(id);
        }
    }
    for id in ambiguous {
        records.remove(&id);
    }
    records
}

fn roster_record<'a>(
    sketch: &SketchRecord,
    records: &HashMap<&str, &'a CatiaObjectRecord>,
    design_objects: &HashMap<&str, &CatiaDesignObject>,
) -> Option<&'a CatiaObjectRecord> {
    if let Some(record) = records.get(sketch.native_ref.as_str()).copied() {
        return Some(record);
    }
    let object = design_objects.get(sketch.native_ref.as_str()).copied()?;
    records.get(object.owner_record.as_deref()?).copied()
}

#[cfg(test)]
mod tests {
    use super::{first_group, type_from_blob};
    use crate::object_graph::PayloadField;

    #[test]
    fn a_constraint_blob_holds_the_type_at_offset_twenty_five() {
        let mut blob = vec![0; 46];
        blob[22..25].copy_from_slice(&[0x05, 0x00, 0x09]);
        blob[25..29].copy_from_slice(&49u32.to_le_bytes());
        assert_eq!(type_from_blob(&blob), Some(49));
        blob[22] = 0;
        assert_eq!(type_from_blob(&blob), None);
    }

    #[test]
    fn the_first_counted_reference_group_skips_a_leading_blob() {
        let fields = vec![
            PayloadField::Atom {
                value: 32,
                offset: 0,
            },
            PayloadField::Blob {
                bytes: vec![0; 46].into(),
                offset: 1,
            },
            PayloadField::Atom {
                value: 5,
                offset: 52,
            },
            PayloadField::Reference {
                value: 9,
                offset: 53,
            },
            PayloadField::Atom {
                value: 3,
                offset: 56,
            },
            PayloadField::Reference {
                value: 10,
                offset: 57,
            },
            PayloadField::Reference {
                value: 11,
                offset: 60,
            },
            PayloadField::Reference {
                value: 12,
                offset: 63,
            },
            PayloadField::Terminator,
        ];
        assert_eq!(first_group(&fields), Some(vec![10, 11, 12]));
    }
}

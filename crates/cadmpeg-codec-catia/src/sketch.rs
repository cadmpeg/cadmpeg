// SPDX-License-Identifier: Apache-2.0
//! Transfer of source-closed CATIA sketch relations.

pub(crate) mod constraints;
pub(crate) mod frame;
pub(crate) mod geometry;
pub(crate) mod outer_sheet;
pub(crate) mod record;

use std::collections::{BTreeMap, HashSet};

use crate::unique_index::UniqueIndex;

use cadmpeg_ir::design::ids::{SketchConstraintId, SketchId};

use record::{ConstraintOperand, ConstraintRecord};

use crate::chain_walk::{ChainStep, ChainStops};
use crate::design_feature::{owner_chain_step, DesignFeatureTransfer};
use crate::ids::neutral_history_id;
use crate::native::entity_record::CatiaEntityRecord;
use crate::native::{
    CatiaConstraintRange, CatiaDesignObject, CatiaEntityEvaluation, CatiaNative, CatiaObjectRecord,
};

fn insert_property(
    properties: &mut BTreeMap<String, String>,
    key: std::fmt::Arguments<'_>,
    value: std::fmt::Arguments<'_>,
) {
    properties.insert(key.to_string(), value.to_string());
}

/// Transfer complete constraint ranges whose structural owner is one
/// transferred sketch.
///
/// A range is an opaque constraint at this layer. Its exact selectors,
/// framing, and evaluation are retained as native properties. The unique
/// source record is retained as a native operand. No geometry, dimensional,
/// or driving-parameter role is inferred from the range alone.
/// The returned object-record identities are the exact range and source
/// operand records represented by the emitted neutral constraints. The source
/// operand's semantic role remains unresolved by design.
pub(crate) fn transfer_constraint_ranges(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    native: &CatiaNative,
    feature_transfer: &mut DesignFeatureTransfer,
    graph_scope: &crate::decode::ModelingGraphScope,
) -> Result<HashSet<String>, cadmpeg_core::CodecError> {
    let indexes = ConstraintIndexes::new(native, feature_transfer);
    let features = feature_transfer.by_design_object();
    let mut sketch_owners = ChainStops::new(|id: &str| {
        owner_chain_step(id, indexes.design_objects.get(id).copied(), |id| {
            features.contains_key(id)
        })
    });
    let mut admitted = HashSet::new();
    let mut transferred = HashSet::new();
    let mut records = Vec::new();

    for entity in &native.entity_records {
        let Some(range) = entity.constraint_range() else {
            continue;
        };
        let Some(binding) =
            constraint_binding(entity, range, &indexes, &mut sketch_owners, graph_scope)
        else {
            continue;
        };

        let constraint_id = match neutral_history_id(
            &entity.id,
            &cadmpeg_ir::identity_component!("sketch-constraint"),
        )
        .map(SketchConstraintId::from)
        {
            Ok(id) => id,
            Err(cadmpeg_core::CodecError::Malformed(_)) => continue,
            Err(error) => return Err(error),
        };
        if !admitted.insert(constraint_id.clone()) {
            continue;
        }
        let constraint_kind = range.constraint.value.clone();
        let record = ConstraintRecord {
            id: constraint_id,
            sketch: binding.sketch,
            kind: cadmpeg_core::text::NonBlankString::new(constraint_kind).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("empty native sketch constraint kind")
            })?,
            properties: constraint_properties(range),
            operand: binding.operand,
            typed: None,
            native_ref: Some(entity.id.clone()),
        };
        ctx.charge_entities(1, "admit CATIA sketch constraint")?;
        records.push(record);
        let range_record = entity.object_record.clone();
        transferred.insert(range_record);
        transferred.insert(binding.source_object_record);
    }
    feature_transfer.constraints.extend(records);

    Ok(transferred)
}

struct ConstraintBinding {
    sketch: SketchId,
    source_object_record: String,
    operand: ConstraintOperand,
}

struct ConstraintIndexes<'a> {
    entity_records: UniqueIndex<&'a str, &'a CatiaEntityRecord>,
    object_records: UniqueIndex<&'a str, &'a CatiaObjectRecord>,
    design_objects: UniqueIndex<&'a str, &'a CatiaDesignObject>,
    sketch_ids: UniqueIndex<String, SketchId>,
}

impl<'a> ConstraintIndexes<'a> {
    fn new(native: &'a CatiaNative, transfer: &DesignFeatureTransfer) -> Self {
        let entity_records = unique_entity_records(native);
        let object_records = unique_object_records(native);
        let design_objects = unique_design_objects(native);
        let mut sketch_ids = UniqueIndex::new();
        for sketch in transfer.sketches() {
            sketch_ids.insert(sketch.native_ref.clone(), sketch.id.clone());
        }
        Self {
            entity_records,
            object_records,
            design_objects,
            sketch_ids,
        }
    }
}

fn constraint_binding<'a>(
    range_entity: &CatiaEntityRecord,
    range: &CatiaConstraintRange,
    indexes: &ConstraintIndexes<'a>,
    sketch_owners: &mut ChainStops<&'a str, impl FnMut(&'a str) -> ChainStep<&'a str>>,
    graph_scope: &crate::decode::ModelingGraphScope,
) -> Option<ConstraintBinding> {
    let selected = (|| {
        if !graph_scope.contains(range_entity.object_graph.as_str()) {
            return None;
        }
        let range_record = indexes
            .object_records
            .get(range_entity.object_record.as_str())
            .copied()?;
        if range_record.parent != range_entity.object_graph
            || range_record.entity_id() != Some(range_entity.entity_id)
            || range_record.entity_record() != Some(range_entity.id.as_str())
        {
            return None;
        }
        let (source_record_id, source_entity) = match (
            range.incoming_references.as_slice(),
            range.incoming_storage_references.as_slice(),
        ) {
            ([reference], []) => (&reference.object_record, reference.source_entity.as_ref()),
            ([], [reference]) => (&reference.object_record, reference.source_entity.as_ref()),
            _ => return None,
        };
        let source_entity = source_entity.filter(|entity| !entity.is_null())?;
        let source_entity_id = source_entity.entity()?;
        let source_record = indexes
            .object_records
            .get(source_record_id.as_str())
            .copied()?;
        if source_record.parent != range_entity.object_graph
            || source_record.entity_id() != Some(source_entity.entity_id())
            || source_record.entity_record() != Some(source_entity_id)
            || source_entity.class_name() != source_record.class_name()
        {
            return None;
        }
        let source_entity_record = indexes.entity_records.get(source_entity_id).copied()?;
        if source_entity_record.object_graph != range_entity.object_graph
            || source_entity_record.object_record != source_record.id
            || source_entity_record.entity_id != source_entity.entity_id()
        {
            return None;
        }
        let source_design_object = source_record.design_object.as_deref()?;
        Some((source_record, source_entity_record, source_design_object))
    })();
    let (source_record, source_entity_record, source_design_object) = selected?;
    let sketch = indexes
        .sketch_ids
        .get(sketch_owners.stop(source_design_object)?)
        .cloned()?;
    let object_index = u32::try_from(source_record.ordinal).ok()?;
    let native_kind = match source_record.class_name().filter(|class| !class.is_empty()) {
        Some(name) => {
            let name = (name).to_owned();

            cadmpeg_core::text::NonBlankString::new(name)?
        }
        None => cadmpeg_core::nonblank_literal!("record"),
    };
    let field_id = source_record.id.clone();
    let field_name = cadmpeg_core::text::NonBlankString::new(field_id)?;
    let source_object_record = source_record.id.clone();
    let native_ref = source_entity_record.id.clone();
    Some(ConstraintBinding {
        sketch,
        source_object_record,
        operand: ConstraintOperand {
            native_kind,
            field: Some(field_name),
            role: None,
            object_index: Some(object_index),
            native_ref: Some(native_ref),
        },
    })
}

fn constraint_properties(range: &CatiaConstraintRange) -> BTreeMap<String, String> {
    let mut properties = BTreeMap::new();
    insert_selector(&mut properties, "catia_range", &range.range);
    insert_selector(&mut properties, "catia_constraint", &range.constraint);
    insert_property(
        &mut properties,
        format_args!("catia_framing"),
        format_args!("{}", framing_name(range.framing)),
    );
    match range.evaluation {
        CatiaEntityEvaluation::Unset => {
            insert_property(
                &mut properties,
                format_args!("catia_evaluation"),
                format_args!("unset"),
            );
        }
        CatiaEntityEvaluation::Scalar { bits } => {
            insert_property(
                &mut properties,
                format_args!("catia_evaluation"),
                format_args!("scalar"),
            );
            insert_property(
                &mut properties,
                format_args!("catia_evaluation_bits"),
                format_args!("{bits:016x}"),
            );
        }
        CatiaEntityEvaluation::UnitLiteral | CatiaEntityEvaluation::ZeroLiteral => {
            let (name, bits) = match range.evaluation {
                CatiaEntityEvaluation::UnitLiteral => ("unit_literal", 1.0_f64.to_bits()),
                _ => ("zero_literal", 0.0_f64.to_bits()),
            };
            insert_property(
                &mut properties,
                format_args!("catia_evaluation"),
                format_args!("{name}"),
            );
            insert_property(
                &mut properties,
                format_args!("catia_evaluation_bits"),
                format_args!("{bits:016x}"),
            );
        }
    }
    insert_property(
        &mut properties,
        format_args!("catia_evaluation_opcode_offset"),
        format_args!("{}", range.evaluation_opcode_offset),
    );
    properties
}

fn insert_selector(
    properties: &mut BTreeMap<String, String>,
    prefix: &str,
    selector: &crate::native::CatiaEntitySchemaValue,
) {
    insert_property(
        properties,
        format_args!("{prefix}_entry"),
        format_args!("{}", selector.entry),
    );
    insert_property(
        properties,
        format_args!("{prefix}_ordinal"),
        format_args!("{}", selector.ordinal),
    );
    insert_property(
        properties,
        format_args!("{prefix}_offset"),
        format_args!("{}", selector.offset),
    );
    insert_property(
        properties,
        format_args!("{prefix}_value"),
        format_args!("{}", selector.value),
    );
}

fn framing_name(framing: crate::native::CatiaConstraintRangeFraming) -> &'static str {
    match framing {
        crate::native::CatiaConstraintRangeFraming::DimensionB8 => "DimensionB8",
        crate::native::CatiaConstraintRangeFraming::DimensionC1 => "DimensionC1",
        crate::native::CatiaConstraintRangeFraming::DimensionDC => "DimensionDC",
        crate::native::CatiaConstraintRangeFraming::DimensionDF => "DimensionDF",
        crate::native::CatiaConstraintRangeFraming::ComplexC9 => "ComplexC9",
    }
}

fn unique_entity_records(native: &CatiaNative) -> UniqueIndex<&str, &CatiaEntityRecord> {
    UniqueIndex::collect(
        native
            .entity_records
            .iter()
            .map(|entity| (entity.id.as_str(), entity)),
    )
}

fn unique_object_records(native: &CatiaNative) -> UniqueIndex<&str, &CatiaObjectRecord> {
    UniqueIndex::collect(
        native
            .object_graphs
            .iter()
            .flat_map(|graph| &graph.records)
            .map(|record| (record.id.as_str(), record)),
    )
}

fn unique_design_objects(native: &CatiaNative) -> UniqueIndex<&str, &CatiaDesignObject> {
    UniqueIndex::collect(
        native
            .design_objects
            .iter()
            .map(|object| (object.id.as_str(), object)),
    )
}

#[cfg(test)]
mod tests {
    use super::transfer_constraint_ranges;
    use crate::native::entity_record::CatiaEntityRecord;
    use crate::native::CatiaConstraintRange;
    use crate::native::CatiaNative;
    use crate::native::CatiaObjectRecord;
    use crate::operation::{Operation, Record};
    use crate::sketch::record::SketchRecord;
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::design::ids::SketchId;
    use std::collections::HashSet;

    use crate::design_feature::DesignFeatureTransfer;
    use crate::native::entity_record::CatiaEntityRecordBody;
    use crate::native::{
        CatiaConstraintRangeFraming, CatiaEntityEvaluation, CatiaEntityIncomingReference,
        CatiaEntitySchemaValue, CatiaObjectGraph, CatiaObjectOwner, CatiaObjectRecordReference,
        CatiaObjectRecordReferenceSource,
    };
    use crate::object_graph::{ObjectPayload, PayloadField};
    use crate::test_support::test_object_graph::design_object;

    fn object_record(
        id: &str,
        design_object: Option<&str>,
        entity_id: u32,
        entity_record: &str,
        class_name: &str,
    ) -> CatiaObjectRecord {
        CatiaObjectRecord {
            id: id.to_string(),
            parent: "graph".to_string(),
            design_object: design_object.map(str::to_string),
            entity: Some(crate::native::CatiaObjectEntity {
                record: entity_record.to_string(),
                id: entity_id,
            }),
            ordinal: 0,
            byte_offset: 0,
            byte_len: 0,
            lead: 0,
            head: Vec::new(),
            inline_body: None,
            owner: Some(CatiaObjectOwner::Entity(entity_id)),
            class: Some(crate::native::CatiaObjectClass {
                ordinal: 0,
                name: Some(class_name.to_string()),
                entry: Some("entry".to_string()),
            }),
            storage: None,
            payload: ObjectPayload {
                size: 1,
                fields: vec![PayloadField::Terminator],
            },
            repeated_reference_schema_selection: None,
            references: Vec::new(),
        }
    }

    fn entity_record(id: &str, object_record: &str, entity_id: u32) -> CatiaEntityRecord {
        CatiaEntityRecord {
            id: id.to_string(),
            object_graph: "graph".to_string(),
            object_record: object_record.to_string(),
            ordinal: 0,
            byte_offset: 0,
            lead: 0,
            body: CatiaEntityRecordBody::empty_nested(),
            definition_schema_selections: Vec::new(),
            compact_class: None,
            entity_id,
            value_schema_selections: Vec::new(),
            range_interval: None,
            object_production: None,
            value_production: None,

            reference_signature: None,
            suffix: None,
            suffix_schema_selection: None,
            cached_value_views: crate::native::entity_record::CachedValueViews::default(),
        }
    }

    fn feature(id: FeatureId, native_ref: &str, operation: Operation) -> Record {
        Record {
            id,
            native_ref: native_ref.to_string(),
            ordinal: 0,
            operation,
            parents: Vec::new(),
        }
    }

    fn fixture(
        storage: bool,
    ) -> (
        CatiaNative,
        DesignFeatureTransfer,
        crate::decode::ModelingGraphScope,
    ) {
        let mut range_entity = entity_record("catia:outer:entity-record#range", "range-record", 10);
        range_entity.value_production = Some(
            crate::native::entity_record::CatiaEntityValueProduction::ConstraintRange(
                CatiaConstraintRange {
                    range: CatiaEntitySchemaValue {
                        offset: 2,
                        ordinal: 3,
                        entry: "range-entry".to_string(),
                        value: "Range".to_string(),
                    },
                    constraint: CatiaEntitySchemaValue {
                        offset: 4,
                        ordinal: 5,
                        entry: "constraint-entry".to_string(),
                        value: "CstAttr_Dimension".to_string(),
                    },
                    framing: CatiaConstraintRangeFraming::DimensionC1,
                    evaluation: CatiaEntityEvaluation::Scalar {
                        bits: 128.0_f64.to_bits(),
                    },
                    evaluation_opcode_offset: 6,
                    incoming_references: Vec::new(),
                    incoming_storage_references: Vec::new(),
                },
            ),
        );
        let mut source_record = object_record(
            "source-record",
            Some("source-object"),
            11,
            "catia:outer:entity-record#source",
            "ConstraintField",
        );
        if storage {
            range_entity
                .constraint_range_mut()
                .expect("constraint range")
                .incoming_storage_references
                .push(crate::native::CatiaEntityIncomingStorageReference {
                    object_record: "source-record".to_string(),
                    source_entity: Some(
                        crate::native::CatiaEntityReference::resolved_or_unresolved(
                            11,
                            Some("catia:outer:entity-record#source".to_string()),
                            Some("ConstraintField".to_string()),
                        ),
                    ),
                });
            source_record.storage = Some(crate::native::CatiaObjectStorage {
                reference: 10,
                record: None,
                design_object: None,
            });
        } else {
            range_entity
                .constraint_range_mut()
                .expect("constraint range")
                .incoming_references
                .push(CatiaEntityIncomingReference {
                    object_record: "source-record".to_string(),
                    source_entity: Some(
                        crate::native::CatiaEntityReference::resolved_or_unresolved(
                            11,
                            Some("catia:outer:entity-record#source".to_string()),
                            Some("ConstraintField".to_string()),
                        ),
                    ),
                    payload_offset: 9,
                    source: CatiaObjectRecordReferenceSource::Field,
                });
            source_record
                .references
                .push(CatiaObjectRecordReference::from_parts(
                    10,
                    9,
                    CatiaObjectRecordReferenceSource::Field,
                    false,
                    Some("range-record".to_string()),
                    None,
                ));
        }
        let range_record = object_record(
            "range-record",
            None,
            10,
            "catia:outer:entity-record#range",
            "RangeField",
        );
        let native = CatiaNative {
            design_objects: vec![
                design_object("sketch-object", None),
                design_object("source-object", Some("sketch-object")),
            ],
            entity_records: vec![
                range_entity,
                entity_record("catia:outer:entity-record#source", "source-record", 11),
            ],
            object_graphs: vec![CatiaObjectGraph {
                id: "graph".to_string(),
                byte_offset: 0,
                byte_len: 0,
                finjpl_segment: None,
                outer_container: None,
                catalog_byte_offset: None,
                catalog: None,
                records: vec![range_record, source_record],
            }],
            ..CatiaNative::default()
        };
        let id = FeatureId::mint("synthetic:test:feature#0").expect("identity grammar");
        let sketch = SketchRecord {
            id: SketchId::mint("synthetic:test:sketch#0").expect("valid test fixture"),
            feature: id.clone(),
            native_ref: "sketch-object".to_string(),
            compact: true,
            frame: None,
            curves: Vec::new(),
            unstated_constraints: false,
        };
        let feature_transfer = DesignFeatureTransfer {
            operations: vec![feature(
                id,
                "sketch-object",
                Operation::Sketch(Box::new(sketch)),
            )],
            ..DesignFeatureTransfer::default()
        };
        (
            native,
            feature_transfer,
            crate::decode::ModelingGraphScope::Scoped("graph".to_string()),
        )
    }

    #[test]
    fn blank_native_operand_fields_remain_unresolved() {
        for name in ["", " \t"] {
            let (mut native, mut transfer, graph_scope) = fixture(false);
            native.object_graphs[0].records[1].id = name.to_owned();
            native.entity_records[1].object_record = name.to_owned();
            native.entity_records[0]
                .constraint_range_mut()
                .expect("constraint range")
                .incoming_references[0]
                .object_record = name.to_owned();

            let transferred = crate::test_support::with_service_context(|ctx| {
                transfer_constraint_ranges(ctx, &native, &mut transfer, &graph_scope)
            })
            .expect("unresolved source operand");
            assert!(transferred.is_empty());
            assert!(transfer.constraints.is_empty());
        }
    }

    #[test]
    fn blank_native_operand_classes_remain_unresolved() {
        let (mut native, mut transfer, graph_scope) = fixture(false);
        native.object_graphs[0].records[1]
            .class
            .as_mut()
            .expect("source class")
            .name = Some(" \t".to_owned());
        native.entity_records[0]
            .constraint_range_mut()
            .expect("constraint range")
            .incoming_references[0]
            .source_entity = Some(crate::native::CatiaEntityReference::resolved_or_unresolved(
            11,
            Some("catia:outer:entity-record#source".to_owned()),
            Some(" \t".to_owned()),
        ));

        let transferred = crate::test_support::with_service_context(|ctx| {
            transfer_constraint_ranges(ctx, &native, &mut transfer, &graph_scope)
        })
        .expect("unresolved source operand");
        assert!(transferred.is_empty());
        assert!(transfer.constraints.is_empty());
    }

    #[test]
    fn transfers_a_uniquely_owned_constraint_range_as_opaque_native_constraint() {
        let (native, mut transfer, graph_scope) = fixture(false);

        assert_eq!(
            crate::test_support::with_service_context(|ctx| transfer_constraint_ranges(
                ctx,
                &native,
                &mut transfer,
                &graph_scope
            ))
            .expect("valid sketch constraint transfer"),
            HashSet::from(["range-record".to_string(), "source-record".to_string()])
        );
        assert_eq!(transfer.constraints.len(), 1);
        let constraint = &transfer.constraints[0];
        assert_eq!(constraint.sketch.as_str(), "synthetic:test:sketch#0");
        assert_eq!(
            constraint.native_ref.as_deref(),
            Some("catia:outer:entity-record#range")
        );
        assert_eq!(constraint.kind.as_str(), "CstAttr_Dimension");
        assert_eq!(constraint.properties["catia_range_value"], "Range");
        assert_eq!(
            constraint.properties["catia_constraint_value"],
            "CstAttr_Dimension"
        );
        assert_eq!(
            constraint.properties["catia_evaluation_bits"],
            "4060000000000000"
        );
        assert_eq!(constraint.properties["catia_framing"], "DimensionC1");
        let operand = &constraint.operand;
        assert_eq!(operand.native_kind, "ConstraintField");
        assert_eq!(
            operand
                .field
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some("source-record")
        );
        assert_eq!(
            operand.native_ref.as_deref(),
            Some("catia:outer:entity-record#source")
        );
    }

    #[test]
    fn sketch_range_entity_limit_refuses_before_constraint_push() {
        let (native, mut transfer, graph_scope) = fixture(false);
        let error = crate::test_support::with_entity_limit(0, |ctx| {
            transfer_constraint_ranges(ctx, &native, &mut transfer, &graph_scope)
        })
        .expect_err("one range constraint exceeds zero entities");
        assert!(
            matches!(error, cadmpeg_core::CodecError::ResourceLimit(limit)
            if limit.dimension == cadmpeg_core::decode::ResourceDimension::Entities
                && limit.operation == "admit CATIA sketch constraint")
        );
        assert!(transfer.constraints.is_empty());
    }

    #[test]
    fn sketch_dimension_scalar_remains_native_without_a_quantity() {
        let (mut native, mut transfer, graph_scope) = fixture(false);
        native.entity_records[0].range_interval = Some(crate::native::CatiaRangeInterval {
            range: CatiaEntitySchemaValue {
                offset: 0,
                ordinal: 3,
                entry: "range-entry".to_string(),
                value: "Range".to_string(),
            },
            interval: crate::entity_table::RangeInterval {
                prefix: crate::entity_table::RangeIntervalPrefix::Compact { value: 7, width: 1 },
                slots: None,
            },
            nominal: Some(crate::native::CatiaRangeNominal {
                framing: crate::native::CatiaRangeNominalFraming::DCToken81DB,
                bits: 128.0_f64.to_bits(),
                evaluation_opcode_offset: 4,
            }),
            incoming_references: Vec::new(),
            incoming_storage_references: Vec::new(),
            project_target: None,
        });

        crate::test_support::with_service_context(|ctx| {
            transfer_constraint_ranges(ctx, &native, &mut transfer, &graph_scope)
        })
        .expect("valid sketch constraint transfer");

        assert_eq!(transfer.constraints.len(), 1);
        assert!(!transfer.constraints[0]
            .properties
            .keys()
            .any(|key| key.contains("quantity")));
    }

    #[test]
    fn transfers_a_unique_storage_owned_constraint_range() {
        let (native, mut transfer, graph_scope) = fixture(true);

        assert_eq!(
            crate::test_support::with_service_context(|ctx| transfer_constraint_ranges(
                ctx,
                &native,
                &mut transfer,
                &graph_scope
            ))
            .expect("valid sketch constraint transfer"),
            HashSet::from(["range-record".to_string(), "source-record".to_string()])
        );
        assert_eq!(transfer.constraints.len(), 1);
    }

    #[test]
    fn refuses_a_constraint_range_with_repeated_incidences() {
        let (mut native, mut transfer, graph_scope) = fixture(false);
        let range = native.entity_records[0]
            .constraint_range_mut()
            .expect("constraint range");
        range
            .incoming_references
            .push(range.incoming_references[0].clone());

        assert_eq!(
            crate::test_support::with_service_context(|ctx| transfer_constraint_ranges(
                ctx,
                &native,
                &mut transfer,
                &graph_scope
            ))
            .expect("valid sketch constraint transfer"),
            HashSet::new()
        );
        assert!(transfer.constraints.is_empty());
    }

    #[test]
    fn constraint_ranges_bind_through_a_long_owner_chain_and_refuse_a_cycle() {
        const CHAIN: usize = 4096;
        let link = |index: usize| format!("synthetic:test:object#link-{index}");
        let transferred = |closes: bool| {
            let (mut native, mut transfer, graph_scope) = fixture(false);
            native.design_objects.truncate(1);
            native
                .design_objects
                .push(design_object("source-object", Some(&link(0))));
            for index in 1..CHAIN {
                native
                    .design_objects
                    .push(design_object(&link(index - 1), Some(&link(index))));
            }
            let last = if closes {
                "sketch-object".to_string()
            } else {
                link(0)
            };
            native
                .design_objects
                .push(design_object(&link(CHAIN - 1), Some(&last)));
            crate::test_support::with_service_context(|ctx| {
                transfer_constraint_ranges(ctx, &native, &mut transfer, &graph_scope)
            })
            .expect("valid sketch constraint transfer");
            transfer.constraints.len()
        };
        assert_eq!(transferred(true), 1);
        assert_eq!(transferred(false), 0);
    }

    #[test]
    fn refuses_a_constraint_range_owned_by_a_non_sketch_feature() {
        let (native, mut transfer, graph_scope) = fixture(false);
        transfer.operations.push(feature(
            FeatureId::mint("synthetic:test:id#source-object:feature").expect("identity grammar"),
            "source-object",
            Operation::Plane,
        ));

        assert_eq!(
            crate::test_support::with_service_context(|ctx| transfer_constraint_ranges(
                ctx,
                &native,
                &mut transfer,
                &graph_scope
            ))
            .expect("valid sketch constraint transfer"),
            HashSet::new()
        );
        assert!(transfer.constraints.is_empty());
    }

    #[test]
    fn unique_entity_records_index_the_fixture_entity() {
        let (native, _, _) = fixture(false);
        let admitted = super::unique_entity_records(&native);
        assert!(admitted.get(native.entity_records[0].id.as_str()).is_some());
    }

    #[test]
    fn constraint_range_properties_carry_the_constraint_value() {
        let (native, _, _) = fixture(false);
        let range = native.entity_records[0]
            .constraint_range()
            .expect("constraint range");
        let admitted = super::constraint_properties(range);
        assert_eq!(admitted["catia_constraint_value"], "CstAttr_Dimension");
    }

    #[test]
    fn a_repeated_constraint_identity_is_admitted_once() {
        let (mut native, mut transfer, graph_scope) = fixture(false);
        let repeated = native.entity_records[0].clone();
        let transferred = |native: &CatiaNative, transfer: &mut DesignFeatureTransfer| {
            crate::test_support::with_service_context(|ctx| {
                transfer_constraint_ranges(ctx, native, transfer, &graph_scope)
            })
            .expect("valid sketch constraint transfer")
        };
        assert_eq!(transferred(&native, &mut transfer).len(), 2);
        native.entity_records.push(repeated);
        let (_, mut again, _) = fixture(false);
        transferred(&native, &mut again);
        assert_eq!(transfer.constraints.len(), 1);
        assert_eq!(again.constraints.len(), 1);
    }
}

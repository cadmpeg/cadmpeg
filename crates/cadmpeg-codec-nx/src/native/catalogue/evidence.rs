// SPDX-License-Identifier: Apache-2.0
//! Evidence attached to a feature's named native operation label.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::{AnnotationBuilder, Exactness, NativeConvertError, NativeNamespace};
use serde::Serialize;

use super::{
    emit_arena, native_key, note_container, CatalogueRow, FeatureOperationLabel, NativeModel,
};

/// Source evidence joined to the operation label the design feature names.
#[derive(Serialize)]
struct LabelWithEvidence<'a> {
    #[serde(flatten)]
    label: &'a FeatureOperationLabel,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    payload_text: Vec<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    body_writes: Vec<BodyWriteEvidence<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    operation: Option<OperationEvidence<'a>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    records: BTreeMap<&'static str, Vec<&'a str>>,
}

#[derive(Serialize)]
struct BodyWriteEvidence<'a> {
    #[serde(flatten)]
    write: &'a super::super::features::FeatureOperationBodyWrite,
    #[serde(skip_serializing_if = "Option::is_none")]
    body_id: Option<super::super::parasolid::body_id::BodyIdMatch<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    image_uses: Vec<&'a super::super::features::FeatureOperationBodyImageSegmentUse>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    identity_uses: Vec<&'a super::super::features::FeatureOperationBodyIdentitySegmentUse>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    partition_uses: Vec<&'a super::super::features::FeatureOperationBodyPartitionUse>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    group_partition_uses: Vec<&'a super::super::features::FeatureBodyWriteGroupPartitionUse>,
}

/// The unique operation and its admitted frame and linked-face evidence.
#[derive(Serialize)]
struct OperationEvidence<'a> {
    record: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    boolean_mode: Option<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    common_frames: Vec<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    terminal_frame: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    linked_face: Option<LinkedFaceEvidence<'a>>,
}

#[derive(Serialize)]
struct LinkedFaceEvidence<'a> {
    source_part: &'a str,
    source_face_handle: &'a str,
    source_face_definition: &'a str,
    source_part_specification: &'a str,
    destination_part: &'a str,
    interpart_link_type: &'a str,
    assembly_context: &'a str,
    arrangement: &'a str,
}

fn operation_evidence(model: &NativeModel) -> BTreeMap<&str, OperationEvidence<'_>> {
    let features = &model.features;
    let mut records = BTreeMap::new();
    for record in &features.feature_operation_records {
        records
            .entry(record.operation_label.as_str())
            .and_modify(|entry| *entry = None)
            .or_insert(Some(record));
    }
    let mut common = BTreeMap::<&str, Vec<_>>::new();
    for frame in &features.feature_operation_common_frames {
        common
            .entry(frame.operation_record.as_str())
            .or_default()
            .push(frame);
    }
    let mut terminals = BTreeMap::new();
    for frame in &features.feature_operation_terminal_frames {
        terminals
            .entry(frame.operation_record.as_str())
            .and_modify(|entry| *entry = None)
            .or_insert(Some(frame));
    }
    records
        .into_iter()
        .filter_map(|(label, record)| {
            let record = record?;
            let frames = common.remove(record.id.as_str()).unwrap_or_default();
            let common_frames = if frames
                .iter()
                .enumerate()
                .all(|(ordinal, frame)| usize::try_from(frame.ordinal) == Ok(ordinal))
            {
                frames.into_iter().map(|frame| frame.id.as_str()).collect()
            } else {
                Vec::new()
            };
            let linked_face = record
                .linked_face_payload
                .as_ref()
                .and_then(|payload| payload.tables())
                .and_then(|[body, face, wave]| {
                    (body[1] == "Body" && face[1] == "Face").then_some(LinkedFaceEvidence {
                        source_part: face[2],
                        source_face_handle: face[5],
                        source_face_definition: face[7],
                        source_part_specification: face[8],
                        destination_part: wave[1],
                        interpart_link_type: wave[3],
                        assembly_context: wave[4],
                        arrangement: wave[6],
                    })
                });
            Some((
                label,
                OperationEvidence {
                    record: &record.id,
                    boolean_mode: record
                        .core
                        .as_ref()
                        .and_then(crate::om::operation_core::OperationCore::boolean_property)
                        .map(|(_, mode)| mode),
                    common_frames,
                    terminal_frame: terminals
                        .get(record.id.as_str())
                        .copied()
                        .flatten()
                        .map(|frame| frame.id.as_str()),
                    linked_face,
                },
            ))
        })
        .collect()
}

/// Links whose ownership is stated through an intermediate native record.
fn record_links<'a>(
    features: &'a super::super::model::FeatureRecords,
) -> super::super::model::OperationRecordLinks<'a> {
    let mut links = features.operation_record_links();
    let mut add = |label: &'a str, arena: &'static str, id: &'a str| {
        let ids = links.entry(label).or_default().entry(arena).or_default();
        if !ids.contains(&id) {
            ids.push(id);
        }
    };
    macro_rules! direct {
        ($($arena:ident)*) => {
            $(for record in &features.$arena {
                add(&record.operation_label, stringify!($arena), &record.id);
            })*
        };
    }
    direct!(
        feature_symbolic_threads
        feature_fset_index_lanes
        feature_studio_post_branch_references
        feature_operation_body_operands
        feature_block_payload_scalars
        feature_sketch_payload_scalars
        feature_sketch_points
        feature_boolean_operations
    );
    let references = features
        .feature_body_references
        .iter()
        .map(|record| (record.id.as_str(), record.operation_label.as_str()))
        .collect::<BTreeMap<_, _>>();
    for record in &features.feature_body_reference_occurrences {
        add(
            &record.operation_label,
            "feature_body_reference_occurrences",
            &record.id,
        );
    }
    for record in &features.feature_body_segment_uses {
        if let Some(label) = references.get(record.feature_body_reference.as_str()) {
            add(label, "feature_body_segment_uses", &record.id);
        }
    }
    for record in &features.feature_body_data_block_uses {
        if let Some(label) = references.get(record.feature_body_reference.as_str()) {
            add(label, "feature_body_data_block_uses", &record.id);
        }
    }
    let inputs = features
        .feature_input_blocks
        .iter()
        .map(|record| (record.id.as_str(), record.operation_label.as_str()))
        .collect::<BTreeMap<_, _>>();
    for group in &features.feature_input_block_identity_groups {
        for member in &group.members {
            if let Some(label) = inputs.get(member.input_block.as_str()) {
                add(label, "feature_input_block_identity_groups", &group.id);
            }
        }
    }
    for record in &features.feature_datum_csys_block_uses {
        add(
            &record.input_operation_label,
            "feature_datum_csys_block_uses",
            &record.id,
        );
    }
    for record in &features.feature_datum_plane_block_uses {
        add(
            &record.input_operation_label,
            "feature_datum_plane_block_uses",
            &record.id,
        );
    }
    for record in &features.feature_sketch_datum_csys_dependencies {
        add(
            &record.datum_csys_operation_label,
            "feature_sketch_datum_csys_dependencies",
            &record.id,
        );
    }
    for record in &features.feature_datum_plane_csys_identity_uses {
        for label in [
            &record.datum_plane_operation_label,
            &record.datum_csys_operation_label,
        ] {
            add(label, "feature_datum_plane_csys_identity_uses", &record.id);
        }
    }
    for group in &features.feature_simple_hole_construction_groups {
        for member in group.members.iter() {
            add(
                &member.operation_label,
                "feature_simple_hole_construction_groups",
                &group.id,
            );
        }
    }
    links
}

fn label_payloads<'a>(
    records: impl IntoIterator<Item = (&'a str, &'a str)>,
    strings: impl IntoIterator<Item = (&'a str, u64, &'a str)>,
) -> BTreeMap<&'a str, Vec<&'a str>> {
    let labels = records.into_iter().collect::<BTreeMap<_, _>>();
    let mut grouped = BTreeMap::<&str, Vec<(u64, &str)>>::new();
    for (record, offset, value) in strings {
        if let Some(label) = labels.get(record) {
            grouped.entry(label).or_default().push((offset, value));
        }
    }
    grouped
        .into_iter()
        .map(|(label, mut values)| {
            values.sort_by_key(|(offset, _)| *offset);
            (label, values.into_iter().map(|(_, value)| value).collect())
        })
        .collect()
}

pub(super) fn emit_labels(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    model: &NativeModel,
    row: &CatalogueRow,
    ns: &mut NativeNamespace,
) -> Result<(), NativeConvertError> {
    let features = &model.features;
    let mut operations = operation_evidence(model);
    let mut record_links = record_links(features);
    let mut payloads = label_payloads(
        features
            .feature_operation_records
            .iter()
            .map(|record| (record.id.as_str(), record.operation_label.as_str())),
        features.feature_payload_strings.iter().map(|value| {
            (
                value.operation_record.as_str(),
                value.source_offset,
                value.value.as_str(),
            )
        }),
    );
    let mut image_uses = BTreeMap::<&str, Vec<_>>::new();
    for item in &features.feature_operation_body_image_segment_uses {
        image_uses
            .entry(item.operation_body_write.as_str())
            .or_default()
            .push(item);
    }
    let mut identity_uses = BTreeMap::<&str, Vec<_>>::new();
    for item in &features.feature_operation_body_identity_segment_uses {
        identity_uses
            .entry(item.operation_body_write.as_str())
            .or_default()
            .push(item);
    }
    let mut partition_uses = BTreeMap::<&str, Vec<_>>::new();
    for item in &features.feature_operation_body_partition_uses {
        partition_uses
            .entry(item.operation_body_write.as_str())
            .or_default()
            .push(item);
    }
    let mut group_partition_uses = BTreeMap::<&str, Vec<_>>::new();
    for item in &features.feature_body_write_group_partition_uses {
        group_partition_uses
            .entry(item.body_write.as_str())
            .or_default()
            .push(item);
    }
    // A body_id match is admitted only for the operation encodings that
    // define its meaning. Cache each identity because many writes can use it.
    let mut records = BTreeMap::new();
    for record in &features.feature_operation_records {
        records
            .entry(record.id.as_str())
            .and_modify(|record| *record = None)
            .or_insert(Some(record));
    }
    let mut labels_by_id = BTreeMap::new();
    for label in &features.feature_operation_labels {
        labels_by_id
            .entry(label.id.as_str())
            .and_modify(|label| *label = None)
            .or_insert(Some(label));
    }
    let mut body_ids = BTreeMap::new();
    let mut writes = BTreeMap::<&str, Vec<BodyWriteEvidence<'_>>>::new();
    for write in &features.feature_operation_body_writes {
        if let Some(label) = write.operation_label.as_deref() {
            use super::super::parasolid::body_id::{resolve, BodyIdEncoding};
            let encoding = records
                .get(write.operation_record.as_str())
                .copied()
                .flatten()
                .filter(|record| record.operation_label == label)
                .and_then(|record| {
                    if matches!(
                        record.core,
                        Some(crate::om::operation_core::OperationCore::CurveMesh(_))
                    ) {
                        Some(BodyIdEncoding::CurveMeshIgnored)
                    } else if labels_by_id
                        .get(record.operation_label.as_str())
                        .copied()
                        .flatten()
                        .is_some_and(|owner| owner.value == "BREP")
                    {
                        Some(BodyIdEncoding::BrepInteger)
                    } else {
                        None
                    }
                });
            let body_id = encoding.and_then(|encoding| {
                *body_ids
                    .entry((encoding, write.frame.body_identity()))
                    .or_insert_with(|| {
                        resolve(
                            write.frame.body_identity(),
                            encoding,
                            &model.parasolid.attribute_definitions,
                            &model.parasolid.entity_51_records,
                            &model.parasolid.entity_52_integer_records,
                        )
                    })
            });
            writes.entry(label).or_default().push(BodyWriteEvidence {
                write,
                body_id,
                image_uses: image_uses.remove(write.id.as_str()).unwrap_or_default(),
                identity_uses: identity_uses.remove(write.id.as_str()).unwrap_or_default(),
                partition_uses: partition_uses.remove(write.id.as_str()).unwrap_or_default(),
                group_partition_uses: group_partition_uses
                    .remove(write.id.as_str())
                    .unwrap_or_default(),
            });
        }
    }
    for values in writes.values_mut() {
        values.sort_by_key(|value| value.write.ordinal);
    }
    let labels = features
        .feature_operation_labels
        .iter()
        .map(|label| LabelWithEvidence {
            label,
            payload_text: payloads.remove(label.id.as_str()).unwrap_or_default(),
            body_writes: writes.remove(label.id.as_str()).unwrap_or_default(),
            operation: operations.remove(label.id.as_str()),
            records: record_links.remove(label.id.as_str()).unwrap_or_default(),
        })
        .collect::<Vec<_>>();
    emit_arena(ctx, &labels, row, ns)
}

pub(super) fn note_labels(
    model: &NativeModel,
    row: &CatalogueRow,
    tag: Option<&'static str>,
    annotations: &mut AnnotationBuilder,
) -> Result<(), CodecError> {
    let features = &model.features;
    note_container(&features.feature_operation_labels, row, tag, annotations)?;
    let payloads = label_payloads(
        features
            .feature_operation_records
            .iter()
            .map(|record| (record.id.as_str(), record.operation_label.as_str())),
        features.feature_payload_strings.iter().map(|value| {
            (
                value.operation_record.as_str(),
                value.source_offset,
                value.value.as_str(),
            )
        }),
    );
    let labels = features
        .feature_operation_labels
        .iter()
        .map(|label| label.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    for label in operation_evidence(model)
        .keys()
        .filter(|label| labels.contains(**label))
    {
        annotations.field_exactness(native_key(label)?, "operation", Exactness::Derived)?;
    }
    for label in record_links(features)
        .keys()
        .filter(|label| labels.contains(**label))
    {
        annotations.field_exactness(native_key(label)?, "records", Exactness::Derived)?;
    }
    for label in payloads.keys().filter(|label| labels.contains(**label)) {
        annotations.field_exactness(native_key(label)?, "payload_text", Exactness::Derived)?;
    }
    for label in features
        .feature_operation_body_writes
        .iter()
        .filter_map(|write| write.operation_label.as_deref())
        .filter(|label| labels.contains(label))
        .collect::<std::collections::BTreeSet<_>>()
    {
        annotations.field_exactness(native_key(label)?, "body_writes", Exactness::Derived)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn enriched_label_is_readable_as_an_operation_label() {
        let label = super::FeatureOperationLabel {
            id: "nx:feature-history:operation-label#1".into(),
            section_link: "nx:section#1".into(),
            ordinal: 0,
            value: "TEXT".into(),
            objects: crate::om::header_references::HeaderReferences([None; 4]),
            stable_identity: None,
            source_offset: 10,
        };
        let write = super::super::super::features::FeatureOperationBodyWrite {
            id: "write".into(),
            operation_label: Some(label.id.clone()),
            operation_record: "record".into(),
            ordinal: 0,
            frame: crate::om::body_write::BodyWriteFrame::<u64>::new(
                17,
                crate::om::body_write::BodyWriteIndex::from_wire(1, &[1]).unwrap(),
                std::num::NonZeroU8::new(0x10).unwrap(),
                crate::om::body_write::BodyWriteIndex::from_wire(2, &[2]).unwrap(),
                0,
            )
            .unwrap(),
            body_image_data_block: Some("block".into()),
        };
        let image = super::super::super::features::FeatureOperationBodyImageSegmentUse {
            id: "image-use".into(),
            operation_body_write: "write".into(),
            body_image_data_block: "block".into(),
            segment_body_binding: "binding".into(),
        };
        let enriched = super::LabelWithEvidence {
            label: &label,
            payload_text: vec!["note", "font"],
            operation: None,
            records: std::collections::BTreeMap::new(),
            body_writes: vec![super::BodyWriteEvidence {
                write: &write,
                body_id: Some(super::super::super::parasolid::body_id::BodyIdMatch {
                    stream: 2,
                    body_xmt: 42,
                    definition: "definition",
                    entity: "entity",
                    value_record: "value",
                }),
                image_uses: vec![&image],
                identity_uses: Vec::new(),
                partition_uses: Vec::new(),
                group_partition_uses: Vec::new(),
            }],
        };
        let wire = cadmpeg_core::serde_erase::json::to_value(&enriched).unwrap();
        assert_eq!(wire["payload_text"], cadmpeg_core::json!(["note", "font"]));
        assert_eq!(wire["body_writes"][0]["body_identity"], 17);
        assert_eq!(
            wire["body_writes"][0]["body_id"],
            cadmpeg_core::json!({
                "stream":2, "body_xmt":42, "definition":"definition", "entity":"entity", "value_record":"value"
            })
        );
        assert_eq!(
            wire["body_writes"][0]["image_uses"][0]["segment_body_binding"],
            "binding"
        );
        let read: super::FeatureOperationLabel =
            cadmpeg_core::serde_erase::json::from_value(wire).unwrap();
        assert_eq!(read, label);
    }

    #[test]
    fn label_payload_text_follows_source_order_and_only_its_operation() {
        let grouped = super::label_payloads(
            [("record-a", "label-a"), ("record-b", "label-b")],
            [
                ("record-a", 20, "second"),
                ("record-b", 5, "other"),
                ("record-a", 10, "first"),
                ("unknown", 0, "unattached"),
            ],
        );
        assert_eq!(grouped["label-a"], ["first", "second"]);
        assert_eq!(grouped["label-b"], ["other"]);
    }
}

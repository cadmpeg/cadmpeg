// SPDX-License-Identifier: Apache-2.0
//! Derived evidence on the native records it describes.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::{AnnotationBuilder, Exactness, NativeConvertError, NativeNamespace};
use serde::Serialize;

use super::super::features::{operation_record::FeatureOperationRecord, FeatureOperationBodyWrite};
use super::super::parasolid::body_id::{resolve, BodyIdEncoding, BodyIdMatch};
use super::{emit_arena, native_key, note_container, CatalogueRow, NativeModel};

#[derive(Serialize)]
struct OperationWithEvidence<'a> {
    #[serde(flatten)]
    record: &'a FeatureOperationRecord,
    #[serde(skip_serializing_if = "Option::is_none")]
    boolean_mode: Option<&'a str>,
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

fn operation(record: &FeatureOperationRecord) -> OperationWithEvidence<'_> {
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
    OperationWithEvidence {
        record,
        boolean_mode: record
            .core
            .as_ref()
            .and_then(crate::om::operation_core::OperationCore::boolean_property)
            .map(|(_, mode)| mode),
        linked_face,
    }
}

pub(super) fn emit_operations(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    model: &NativeModel,
    row: &CatalogueRow,
    ns: &mut NativeNamespace,
) -> Result<(), NativeConvertError> {
    let records = model
        .features
        .feature_operation_records
        .iter()
        .map(operation)
        .collect::<Vec<_>>();
    emit_arena(ctx, &records, row, ns)
}

fn note_with_derived_fields<'b, T: super::ContainerNoted>(
    records: &[T],
    row: &CatalogueRow,
    tag: Option<&'static str>,
    annotations: &mut AnnotationBuilder,
    derived: impl IntoIterator<Item = (&'b str, &'static str)>,
) -> Result<(), CodecError> {
    note_container(records, row, tag, annotations)?;
    for (id, field) in derived {
        annotations.field_exactness(native_key(id)?, field, Exactness::Derived)?;
    }
    Ok(())
}

pub(super) fn note_operations(
    model: &NativeModel,
    row: &CatalogueRow,
    tag: Option<&'static str>,
    annotations: &mut AnnotationBuilder,
) -> Result<(), CodecError> {
    let fields = model
        .features
        .feature_operation_records
        .iter()
        .flat_map(|record| {
            let evidence = operation(record);
            [
                evidence
                    .boolean_mode
                    .as_ref()
                    .map(|_| (record.id.as_str(), "boolean_mode")),
                evidence
                    .linked_face
                    .as_ref()
                    .map(|_| (record.id.as_str(), "linked_face")),
            ]
            .into_iter()
            .flatten()
        });
    note_with_derived_fields(
        &model.features.feature_operation_records,
        row,
        tag,
        annotations,
        fields,
    )
}

#[derive(Serialize)]
struct WriteWithEvidence<'a> {
    #[serde(flatten)]
    write: &'a FeatureOperationBodyWrite,
    #[serde(skip_serializing_if = "Option::is_none")]
    body_id: Option<BodyIdMatch<'a>>,
}

fn writes(model: &NativeModel) -> Vec<WriteWithEvidence<'_>> {
    let features = &model.features;
    let mut records = BTreeMap::new();
    for record in &features.feature_operation_records {
        cadmpeg_core::decode::insert_unique(&mut records, record.id.as_str(), record);
    }
    let mut labels = BTreeMap::new();
    for label in &features.feature_operation_labels {
        cadmpeg_core::decode::insert_unique(&mut labels, label.id.as_str(), label);
    }
    let mut matches = BTreeMap::new();
    features
        .feature_operation_body_writes
        .iter()
        .map(|write| {
            let encoding = write
                .operation_label
                .as_deref()
                .and_then(|label| {
                    records
                        .get(write.operation_record.as_str())
                        .copied()
                        .flatten()
                        .filter(|record| record.operation_label == label)
                })
                .and_then(|record| {
                    if matches!(
                        record.core,
                        Some(crate::om::operation_core::OperationCore::CurveMesh(_))
                    ) {
                        Some(BodyIdEncoding::CurveMeshIgnored)
                    } else if labels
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
                *matches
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
            WriteWithEvidence { write, body_id }
        })
        .collect()
}

pub(super) fn emit_writes(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    model: &NativeModel,
    row: &CatalogueRow,
    ns: &mut NativeNamespace,
) -> Result<(), NativeConvertError> {
    emit_arena(ctx, &writes(model), row, ns)
}

pub(super) fn note_writes(
    model: &NativeModel,
    row: &CatalogueRow,
    tag: Option<&'static str>,
    annotations: &mut AnnotationBuilder,
) -> Result<(), CodecError> {
    let entries = writes(model);
    let fields = entries
        .iter()
        .filter(|evidence| evidence.body_id.is_some())
        .map(|evidence| (evidence.write.id.as_str(), "body_id"));
    note_with_derived_fields(
        &model.features.feature_operation_body_writes,
        row,
        tag,
        annotations,
        fields,
    )
}

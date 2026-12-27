// SPDX-License-Identifier: Apache-2.0
//! The pass over the `PmDc` and `AmDc` records that reads the design inventory
//! of a document and the design records of its assembly.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::assembly::features::parse_feature_item;
use crate::assembly::AssemblyDesignRecords;
use crate::design::scope::{self, BrepSegmentName, BrepSegmentRole};
use crate::design::{
    base_unit, binary_operation, has_unscaled_base_unit_layout, parse_base_unit,
    parse_binary_expression, parse_function_expression, parse_parameter,
    parse_reference_expression, parse_unary_expression, parse_unit_definition,
    parse_value_expression, unary_operation, DesignInventory, DocumentDisplayUnits,
    ASSEMBLY_END_MARKER_TYPE, ASSEMBLY_FEATURE_ITEM_TYPE, ASSEMBLY_ROOT_TYPE,
    EXPRESSION_FUNCTION_TYPE, EXPRESSION_REFERENCE_TYPE, EXPRESSION_VALUE_TYPE,
    PARAMETER_FULL_TYPE, UNIT_TYPE,
};
use crate::record_identity::{push_identity, push_record};
use crate::record_issue::{RecordIssue, RecordIssueFamily};
use crate::rse::{RseInventory, SegmentKind, SegmentMetaState};

pub(crate) fn inventory(
    ctx: &DecodeContext<'_>,
    document: &RseInventory<'_>,
) -> Result<(DesignInventory, AssemblyDesignRecords), CodecError> {
    let mut assembly = AssemblyDesignRecords::default();
    let mut inventory = DesignInventory {
        parameters: Vec::new(),
        expressions: Vec::new(),
        units: Vec::new(),
        parameter_tables: Vec::new(),
        model_roots: Vec::new(),
        brep_segments: Vec::new(),
        issues: Vec::new(),
        opaque_base_units: std::collections::HashMap::default(),
        display_units: DocumentDisplayUnits::default(),
    };
    for segment in &document.segments {
        let role = match segment.kind {
            SegmentKind::PmBRep => BrepSegmentRole::Document,
            SegmentKind::MbBRep => BrepSegmentRole::FlatPattern,
            _ => continue,
        };
        let SegmentMetaState::Parsed(meta) = &segment.meta else {
            continue;
        };
        inventory.brep_segments.push(BrepSegmentName {
            display_name: meta.display_name.clone(),
            role,
        });
    }
    for segment in &document.segments {
        if !matches!(segment.kind, SegmentKind::PmDc | SegmentKind::AmDc) {
            continue;
        }
        let Some(version) = segment.readable_version() else {
            continue;
        };
        let Some(table) = segment.record_table() else {
            continue;
        };
        for record in &table.records {
            let result = if record.type_id == PARAMETER_FULL_TYPE {
                parse_parameter(ctx, record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.parameters,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc parameter record",
                    )
                })
            } else if let Some(operation) = binary_operation(record.type_id) {
                parse_binary_expression(record.payload, version, operation).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.expressions,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc expression record",
                    )
                })
            } else if record.type_id == EXPRESSION_FUNCTION_TYPE {
                parse_function_expression(record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.expressions,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc expression record",
                    )
                })
            } else if let Some(operation) = unary_operation(record.type_id) {
                parse_unary_expression(record.payload, version, operation).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.expressions,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc expression record",
                    )
                })
            } else if record.type_id == scope::PARAMETER_TABLE_TYPE
                && segment.kind == SegmentKind::PmDc
            {
                scope::parse_parameter_table(ctx, record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.parameter_tables,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc parameter table record",
                    )
                })
            } else if record.type_id == scope::MODEL_ROOT_TYPE && segment.kind == SegmentKind::PmDc
            {
                scope::parse_model_root(ctx, record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.model_roots,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc model root record",
                    )
                })
            } else if segment.kind == SegmentKind::AmDc
                && record.type_id == crate::label::FEATURE_LABEL_TYPE
            {
                crate::label::parse_label(ctx, record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut assembly.labels,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor AmDc feature label record",
                    )
                })
            } else if segment.kind == SegmentKind::AmDc
                && record.type_id == crate::feature::WORK_PLANE_TYPE
            {
                crate::feature::parse_work_plane(record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut assembly.work_planes,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor AmDc work plane record",
                    )
                })
            } else if segment.kind == SegmentKind::AmDc
                && record.type_id == crate::sketch::spatial::WORK_AXIS_TYPE
            {
                crate::feature::parse_work_axis(ctx, record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut assembly.work_axes,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor AmDc work axis record",
                    )
                })
            } else if segment.kind == SegmentKind::AmDc
                && record.type_id == crate::sketch::spatial::WORK_POINT_TYPE
            {
                crate::feature::parse_work_point(ctx, record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut assembly.work_points,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor AmDc work point record",
                    )
                })
            } else if segment.kind == SegmentKind::AmDc && record.type_id == ASSEMBLY_ROOT_TYPE {
                push_identity(
                    ctx,
                    &mut assembly.roots,
                    record.type_id,
                    segment.pair.token.key(),
                    record.ordinal,
                    "admit Inventor AmDc browser root record",
                )
            } else if segment.kind == SegmentKind::AmDc
                && record.type_id == ASSEMBLY_END_MARKER_TYPE
            {
                push_identity(
                    ctx,
                    &mut assembly.end_markers,
                    record.type_id,
                    segment.pair.token.key(),
                    record.ordinal,
                    "admit Inventor AmDc end marker record",
                )
            } else if segment.kind == SegmentKind::AmDc
                && record.type_id == ASSEMBLY_FEATURE_ITEM_TYPE
            {
                assembly.feature_item_records += 1;
                parse_feature_item(record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut assembly.feature_items,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor AmDc feature item record",
                    )
                })
            } else if segment.kind == SegmentKind::AmDc
                && record.type_id == scope::PARAMETER_TABLE_TYPE
            {
                scope::parse_parameter_table(ctx, record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut assembly.tables,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor AmDc parameter table node record",
                    )
                })
            } else if segment.kind == SegmentKind::AmDc
                && record.type_id == crate::sketch::FACE_PLACEMENT_TYPE
            {
                crate::sketch::parse_face_placement(record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut assembly.face_placements,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor AmDc face placement record",
                    )
                })
            } else if record.type_id == EXPRESSION_VALUE_TYPE {
                parse_value_expression(record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.expressions,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc expression record",
                    )
                })
            } else if record.type_id == EXPRESSION_REFERENCE_TYPE {
                parse_reference_expression(record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.expressions,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc expression record",
                    )
                })
            } else if record.type_id == UNIT_TYPE {
                parse_unit_definition(record.payload, version).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.units,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc unit record",
                    )
                })
            } else if let Some((dimension, scale)) = base_unit(record.type_id) {
                parse_base_unit(record.payload, version, dimension, scale).and_then(|value| {
                    push_record(
                        ctx,
                        &mut inventory.units,
                        value,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc unit record",
                    )
                })
            } else {
                if has_unscaled_base_unit_layout(record.payload) {
                    inventory.opaque_base_units.insert(
                        (segment.pair.token.key().to_string(), record.ordinal),
                        record.type_id,
                    );
                }
                continue;
            };
            if let Err(error) = result {
                RecordIssue::admit(
                    ctx,
                    &mut inventory.issues,
                    RecordIssueFamily::Design {
                        type_id: crate::record_identity::RecordTypeId::from_bytes(record.type_id),
                    },
                    segment.pair.token.key(),
                    record.ordinal,
                    "admit Inventor PmDc design issue",
                    error,
                )?;
            }
        }
    }
    Ok((inventory, assembly))
}

#[cfg(test)]
mod tests;

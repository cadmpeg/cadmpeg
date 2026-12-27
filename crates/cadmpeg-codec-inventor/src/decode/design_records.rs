// SPDX-License-Identifier: Apache-2.0
//! The pass over the `PmDc` and `AmDc` records that reads the design inventory
//! of a document and the design records of its assembly.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::assembly::features::parse_feature_item;
use crate::assembly::AssemblyDesignRecords;
use crate::design::scope::{self, BrepSegmentName, BrepSegmentRole};
use crate::design::{
    base_unit, has_unscaled_base_unit_layout, parse_base_unit, parse_expression_record,
    parse_parameter, parse_unit_definition, DesignInventory, DocumentDisplayUnits,
    ASSEMBLY_END_MARKER_TYPE, ASSEMBLY_FEATURE_ITEM_TYPE, ASSEMBLY_ROOT_TYPE, PARAMETER_FULL_TYPE,
    UNIT_TYPE,
};
use crate::record_identity::RecordSink;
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
        let token = segment.pair.token.key();
        let is_assembly = segment.kind == SegmentKind::AmDc;
        for record in &table.records {
            let sink = RecordSink::new(ctx, token, record.type_id, record.ordinal);
            let result = if record.type_id == PARAMETER_FULL_TYPE {
                sink.admit(
                    &mut inventory.parameters,
                    parse_parameter(ctx, record.payload, version),
                    "admit Inventor PmDc parameter record",
                )
            } else if let Some(parsed) =
                parse_expression_record(record.type_id, record.payload, version)
            {
                sink.admit(
                    &mut inventory.expressions,
                    parsed,
                    "admit Inventor PmDc expression record",
                )
            } else if record.type_id == scope::PARAMETER_TABLE_TYPE && !is_assembly {
                sink.admit(
                    &mut inventory.parameter_tables,
                    scope::parse_parameter_table(ctx, record.payload, version),
                    "admit Inventor PmDc parameter table record",
                )
            } else if record.type_id == scope::MODEL_ROOT_TYPE && !is_assembly {
                sink.admit(
                    &mut inventory.model_roots,
                    scope::parse_model_root(ctx, record.payload, version),
                    "admit Inventor PmDc model root record",
                )
            } else if is_assembly && record.type_id == crate::label::FEATURE_LABEL_TYPE {
                sink.admit(
                    &mut assembly.labels,
                    crate::label::parse_label(ctx, record.payload, version),
                    "admit Inventor AmDc feature label record",
                )
            } else if is_assembly && record.type_id == crate::feature::WORK_PLANE_TYPE {
                sink.admit(
                    &mut assembly.work_planes,
                    crate::feature::parse_work_plane(record.payload, version),
                    "admit Inventor AmDc work plane record",
                )
            } else if is_assembly && record.type_id == crate::sketch::spatial::WORK_AXIS_TYPE {
                sink.admit(
                    &mut assembly.work_axes,
                    crate::feature::parse_work_axis(ctx, record.payload, version),
                    "admit Inventor AmDc work axis record",
                )
            } else if is_assembly && record.type_id == crate::sketch::spatial::WORK_POINT_TYPE {
                sink.admit(
                    &mut assembly.work_points,
                    crate::feature::parse_work_point(ctx, record.payload, version),
                    "admit Inventor AmDc work point record",
                )
            } else if is_assembly && record.type_id == ASSEMBLY_ROOT_TYPE {
                sink.identity(
                    &mut assembly.roots,
                    "admit Inventor AmDc browser root record",
                )
            } else if is_assembly && record.type_id == ASSEMBLY_END_MARKER_TYPE {
                sink.identity(
                    &mut assembly.end_markers,
                    "admit Inventor AmDc end marker record",
                )
            } else if is_assembly && record.type_id == ASSEMBLY_FEATURE_ITEM_TYPE {
                assembly.feature_item_records += 1;
                sink.admit(
                    &mut assembly.feature_items,
                    parse_feature_item(record.payload, version),
                    "admit Inventor AmDc feature item record",
                )
            } else if is_assembly && record.type_id == scope::PARAMETER_TABLE_TYPE {
                sink.admit(
                    &mut assembly.tables,
                    scope::parse_parameter_table(ctx, record.payload, version),
                    "admit Inventor AmDc parameter table node record",
                )
            } else if is_assembly && record.type_id == crate::sketch::FACE_PLACEMENT_TYPE {
                sink.admit(
                    &mut assembly.face_placements,
                    crate::sketch::parse_face_placement(record.payload, version),
                    "admit Inventor AmDc face placement record",
                )
            } else if record.type_id == UNIT_TYPE {
                sink.admit(
                    &mut inventory.units,
                    parse_unit_definition(record.payload, version),
                    "admit Inventor PmDc unit record",
                )
            } else if let Some((dimension, scale)) = base_unit(record.type_id) {
                sink.admit(
                    &mut inventory.units,
                    parse_base_unit(record.payload, version, dimension, scale),
                    "admit Inventor PmDc unit record",
                )
            } else {
                if has_unscaled_base_unit_layout(record.payload) {
                    inventory
                        .opaque_base_units
                        .insert((token.to_string(), record.ordinal), record.type_id);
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
                    token,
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

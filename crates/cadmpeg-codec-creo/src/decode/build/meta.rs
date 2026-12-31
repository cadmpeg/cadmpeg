// SPDX-License-Identifier: Apache-2.0
//! Source metadata and structural decode-coverage census.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use crate::container::ContainerScan;
use crate::feature::definitions::ScalarLane;
use crate::loss::CreoLossCode;

use super::super::expanded::feature_surface_replay_association_count;
use super::super::sketch::coordinates::resolved_section_coordinates_with_losses;
use super::coverage::{legacy_numeric_coverage, torus_parameter_coverage, LegacyNumericCoverage};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::text::insert_attribute_text;
use cadmpeg_core::CodecError;
use cadmpeg_ir::SourceMeta;

fn insert_source_attribute(
    attributes: &mut BTreeMap<String, String>,
    key: impl std::fmt::Display,
    value: impl std::fmt::Display,
) {
    let key = format!("{key}");
    let value = format!("{value}");
    attributes.insert(key, value);
}

fn insert_source_text(
    attributes: &mut BTreeMap<String, String>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    key: impl Into<String>,
    text: &str,
) {
    let key = key.into();
    if insert_attribute_text(attributes, key.clone(), text) {
        losses.push(CreoLossCode::HeaderControlsOmitted.note(format!(
            "source attribute {key} contained control characters that were omitted"
        )));
    }
}

type SourceMetaOutput = (
    SourceMeta,
    cadmpeg_ir::report::decode::Coverage,
    super::super::source_carriers::ResolvedSectionMap,
);

pub(super) fn source_meta(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    classification: &crate::dialect::DialectClassification,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<SourceMetaOutput, cadmpeg_core::CodecError> {
    losses.extend(super::super::feature_history::dimensions::diameter_projection_losses(scan));
    let mut attributes = BTreeMap::new();
    let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
    insert_source_text(
        &mut attributes,
        losses,
        "version_line",
        &scan.framing.version_line,
    );
    if let Some(name) = &scan.framing.model_name {
        insert_source_text(&mut attributes, losses, "model_name", &name.name);
    }
    if let Some(name) = &scan.framing.common_name {
        insert_source_text(&mut attributes, losses, "common_name", &name.name);
    }
    if let Some(legacy) = scan.framing.layout.legacy_ascii() {
        insert_source_text(
            &mut attributes,
            losses,
            "legacy_ascii_schema",
            &legacy.schema,
        );
        if let Some(release) = &legacy.product_release {
            insert_source_text(
                &mut attributes,
                losses,
                "legacy_ascii_product_release",
                release,
            );
        }
    }
    for (index, section) in scan.framing.sections.iter().enumerate() {
        insert_source_text(
            &mut attributes,
            losses,
            format!("section.{index}.raw_name"),
            &section.raw_name,
        );
    }
    if let Some(unit) = &scan.framing.principal_unit {
        insert_source_attribute(&mut attributes, "principal_unit", unit);
        if let Some(scale) = unit.length_scale_mm().filter(|scale| scale.get() != 1.0) {
            insert_source_attribute(&mut attributes, "source_length_scale_mm", scale.get());
        }
    }
    if let Some(legacy) = scan.framing.layout.legacy_ascii() {
        coverage.record(
            crate::coverage::DECODED_LEGACY_PRINCIPAL_UNIT_COUNT,
            usize::from(scan.framing.principal_unit.is_some()),
        );
        let mut object_arrows = 0_usize;
        let mut object_inlines = 0_usize;
        let mut object_nulls = 0_usize;
        let mut object_arrays = 0_usize;
        for record in &legacy.persistence.objects {
            match record.payload {
                crate::legacy::ObjectPayload::Arrow => {
                    object_arrows = object_arrows.checked_add(1_usize).ok_or_else(|| {
                        CodecError::malformed("Creo legacy object arrow count overflows")
                    })?;
                }
                crate::legacy::ObjectPayload::Inline => {
                    object_inlines = object_inlines.checked_add(1_usize).ok_or_else(|| {
                        CodecError::malformed("Creo legacy object inline count overflows")
                    })?;
                }
                crate::legacy::ObjectPayload::Null => {
                    object_nulls = object_nulls.checked_add(1_usize).ok_or_else(|| {
                        CodecError::malformed("Creo legacy object null count overflows")
                    })?;
                }
                crate::legacy::ObjectPayload::Array { .. } => {
                    object_arrays = object_arrays.checked_add(1_usize).ok_or_else(|| {
                        CodecError::malformed("Creo legacy object array count overflows")
                    })?;
                }
                crate::legacy::ObjectPayload::Opaque { .. } => {}
            }
        }
        coverage.record(
            crate::coverage::DECODED_LEGACY_OBJECT_ARROW_COUNT,
            object_arrows,
        );
        coverage.record(
            crate::coverage::DECODED_LEGACY_OBJECT_INLINE_COUNT,
            object_inlines,
        );
        coverage.record(
            crate::coverage::DECODED_LEGACY_OBJECT_NULL_COUNT,
            object_nulls,
        );
        coverage.record(
            crate::coverage::DECODED_LEGACY_OBJECT_ARRAY_COUNT,
            object_arrays,
        );
        coverage.record(
            crate::coverage::INCOMPLETE_LEGACY_OBJECT_ARRAY_COUNT,
            legacy.persistence.incomplete_object_arrays().count(),
        );
        coverage.record(
            crate::coverage::UNRESOLVED_LEGACY_OBJECT_VALUE_COUNT,
            legacy.persistence.unresolved_objects().count(),
        );
        let integer_counts = legacy_numeric_coverage(&legacy.persistence.integer_values.rows)?;
        coverage.record(
            crate::coverage::DECODED_LEGACY_INTEGER_SCALAR_COUNT,
            integer_counts.scalars,
        );
        coverage.record(
            crate::coverage::DECODED_LEGACY_INTEGER_ARRAY_COUNT,
            integer_counts.arrays,
        );
        coverage.record(
            crate::coverage::DECODED_LEGACY_INTEGER_ELEMENT_COUNT,
            integer_counts.elements,
        );
        coverage.record(
            crate::coverage::UNRESOLVED_LEGACY_INTEGER_VALUE_COUNT,
            legacy.persistence.integer_values.unresolved.len(),
        );
        let real_counts = legacy_numeric_coverage(&legacy.persistence.real_values.rows)?;
        coverage.record(
            crate::coverage::DECODED_LEGACY_REAL_SCALAR_COUNT,
            real_counts.scalars,
        );
        coverage.record(
            crate::coverage::DECODED_LEGACY_REAL_ARRAY_COUNT,
            real_counts.arrays,
        );
        coverage.record(
            crate::coverage::DECODED_LEGACY_REAL_ELEMENT_COUNT,
            real_counts.elements,
        );
        coverage.record(
            crate::coverage::UNRESOLVED_LEGACY_REAL_VALUE_COUNT,
            legacy.persistence.real_values.unresolved.len(),
        );
        let (string_scalars, string_arrays, string_elements, undecoded_encodings) =
            legacy.persistence.string_values.iter().try_fold(
                (0_usize, 0_usize, 0_usize, 0_usize),
                |(scalars, arrays, elements, undecoded_encodings),
                 record|
                 -> Result<_, CodecError> {
                    Ok((
                        scalars
                            .checked_add(usize::from(matches!(
                                record.payload,
                                crate::legacy::StringPayload::Scalar { .. }
                            )))
                            .ok_or_else(|| {
                                CodecError::malformed("Creo legacy string scalar count overflows")
                            })?,
                        arrays
                            .checked_add(usize::from(matches!(
                                record.payload,
                                crate::legacy::StringPayload::Array { .. }
                            )))
                            .ok_or_else(|| {
                                CodecError::malformed("Creo legacy string array count overflows")
                            })?,
                        elements
                            .checked_add(record.payload.element_count())
                            .ok_or_else(|| {
                                CodecError::malformed("Creo legacy string element count overflows")
                            })?,
                        undecoded_encodings
                            .checked_add(record.payload.undecoded_encoding_count())
                            .ok_or_else(|| {
                                CodecError::malformed("Creo legacy string encoding count overflows")
                            })?,
                    ))
                },
            )?;
        coverage.record(
            crate::coverage::DECODED_LEGACY_STRING_SCALAR_COUNT,
            string_scalars,
        );
        coverage.record(
            crate::coverage::DECODED_LEGACY_STRING_ARRAY_COUNT,
            string_arrays,
        );
        coverage.record(
            crate::coverage::DECODED_LEGACY_STRING_ELEMENT_COUNT,
            string_elements,
        );
        coverage.record(
            crate::coverage::INCOMPLETE_LEGACY_STRING_ARRAY_COUNT,
            legacy.persistence.incomplete_string_arrays().count(),
        );
        coverage.record(
            crate::coverage::UNRESOLVED_LEGACY_STRING_VALUE_COUNT,
            legacy.persistence.unresolved_string_value_count(),
        );
        coverage.record(
            crate::coverage::UNDECODED_LEGACY_STRING_ENCODING_COUNT,
            undecoded_encodings,
        );
        record_scalar_string_coverage(
            &mut coverage,
            crate::coverage::DECODED_LEGACY_TYPE_3_SCALAR_COUNT,
            crate::coverage::UNRESOLVED_LEGACY_TYPE_3_VALUE_COUNT,
            crate::coverage::UNDECODED_LEGACY_TYPE_3_ENCODING_COUNT,
            &legacy.persistence.type_3_values,
        );
        record_scalar_string_coverage(
            &mut coverage,
            crate::coverage::DECODED_LEGACY_TYPE_4_SCALAR_COUNT,
            crate::coverage::UNRESOLVED_LEGACY_TYPE_4_VALUE_COUNT,
            crate::coverage::UNDECODED_LEGACY_TYPE_4_ENCODING_COUNT,
            &legacy.persistence.type_4_values,
        );
        let mut insert_numbered_numeric_coverage =
            |scalar_key,
             array_key,
             element_key,
             unresolved_key,
             counts: LegacyNumericCoverage,
             unresolved|
             -> Result<(), cadmpeg_core::CodecError> {
                coverage.record(scalar_key, counts.scalars);
                coverage.record(array_key, counts.arrays);
                coverage.record(element_key, counts.elements);
                coverage.record(unresolved_key, unresolved);
                Ok(())
            };
        insert_numbered_numeric_coverage(
            crate::coverage::DECODED_LEGACY_TYPE_5_SCALAR_COUNT,
            crate::coverage::DECODED_LEGACY_TYPE_5_ARRAY_COUNT,
            crate::coverage::DECODED_LEGACY_TYPE_5_ELEMENT_COUNT,
            crate::coverage::UNRESOLVED_LEGACY_TYPE_5_VALUE_COUNT,
            legacy_numeric_coverage(&legacy.persistence.type_5_values.rows)?,
            legacy.persistence.type_5_values.unresolved.len(),
        )?;
        insert_numbered_numeric_coverage(
            crate::coverage::DECODED_LEGACY_TYPE_6_SCALAR_COUNT,
            crate::coverage::DECODED_LEGACY_TYPE_6_ARRAY_COUNT,
            crate::coverage::DECODED_LEGACY_TYPE_6_ELEMENT_COUNT,
            crate::coverage::UNRESOLVED_LEGACY_TYPE_6_VALUE_COUNT,
            legacy_numeric_coverage(&legacy.persistence.type_6_values.rows)?,
            legacy.persistence.type_6_values.unresolved.len(),
        )?;
        insert_numbered_numeric_coverage(
            crate::coverage::DECODED_LEGACY_TYPE_7_SCALAR_COUNT,
            crate::coverage::DECODED_LEGACY_TYPE_7_ARRAY_COUNT,
            crate::coverage::DECODED_LEGACY_TYPE_7_ELEMENT_COUNT,
            crate::coverage::UNRESOLVED_LEGACY_TYPE_7_VALUE_COUNT,
            legacy_numeric_coverage(&legacy.persistence.type_7_values.rows)?,
            legacy.persistence.type_7_values.unresolved.len(),
        )?;
        insert_numbered_numeric_coverage(
            crate::coverage::DECODED_LEGACY_TYPE_9_SCALAR_COUNT,
            crate::coverage::DECODED_LEGACY_TYPE_9_ARRAY_COUNT,
            crate::coverage::DECODED_LEGACY_TYPE_9_ELEMENT_COUNT,
            crate::coverage::UNRESOLVED_LEGACY_TYPE_9_VALUE_COUNT,
            legacy_numeric_coverage(&legacy.persistence.type_9_values.rows)?,
            legacy.persistence.type_9_values.unresolved.len(),
        )?;
        insert_numbered_numeric_coverage(
            crate::coverage::DECODED_LEGACY_TYPE_11_SCALAR_COUNT,
            crate::coverage::DECODED_LEGACY_TYPE_11_ARRAY_COUNT,
            crate::coverage::DECODED_LEGACY_TYPE_11_ELEMENT_COUNT,
            crate::coverage::UNRESOLVED_LEGACY_TYPE_11_VALUE_COUNT,
            legacy_numeric_coverage(&legacy.persistence.type_11_values.rows)?,
            legacy.persistence.type_11_values.unresolved.len(),
        )?;
    }
    coverage.record(
        crate::coverage::DECODED_PRIMITIVE_TRIANGLE_STRIP_COUNT,
        scan.primitives.triangle_strips.len(),
    );
    coverage.record(
        crate::coverage::CONFLICTING_PRIMITIVE_TRIANGLE_STRIP_REPRESENTATION_COUNT,
        scan.primitives.conflicting_triangle_strips.len(),
    );
    coverage.record(
        crate::coverage::DECODED_SURFACE_ROW_COUNT,
        scan.surfaces.rows.len(),
    );
    coverage.record(
        crate::coverage::DECODED_CROSS_SECTION_SURFACE_ROW_COUNT,
        scan.surfaces.cross_section_rows.len(),
    );
    coverage.record(
        crate::coverage::DECODED_SURFACE_PARAMETER_RECORD_COUNT,
        scan.surfaces.parameters.len(),
    );
    coverage.record(
        crate::coverage::DECODED_CROSS_SECTION_SURFACE_PARAMETER_RECORD_COUNT,
        scan.surfaces.cross_section_parameters.len(),
    );
    coverage.record(
        crate::coverage::DECODED_POSITIONAL_EXTRUSION_DIRECTION_COUNT,
        scan.surfaces
            .parameters
            .iter()
            .filter(|record| {
                crate::surface::unique_surface_row(&scan.surfaces.rows, record.surface_id).is_some()
                    && record.extrusion_direction().is_some()
            })
            .count(),
    );
    let torus_coverage = torus_parameter_coverage(scan);
    coverage.record(
        crate::coverage::DECODED_TORUS_RADIUS_OVERRIDE_COUNT,
        torus_coverage.radius_overrides,
    );
    coverage.record(
        crate::coverage::DECODED_TYPE26_REPLAYED_MINOR_RADIUS_COUNT,
        torus_coverage.replayed_minor_radii,
    );
    coverage.record(
        crate::coverage::DECODED_TORUS_OUTLINE_EXTENT_COUNT,
        torus_coverage.outline_extents,
    );
    coverage.record(
        crate::coverage::DECODED_TYPE26_FIVE_COORDINATE_ENVELOPE_COUNT,
        torus_coverage.five_coordinate_envelopes,
    );
    coverage.record(
        crate::coverage::DECODED_TYPE26_SPLIT_COORDINATE_ENVELOPE_COUNT,
        torus_coverage.split_coordinate_envelopes,
    );
    coverage.record(
        crate::coverage::DECODED_PLANE_LOCAL_SYSTEM_COUNT,
        scan.planes.local_systems.len(),
    );
    coverage.record(
        crate::coverage::DECODED_CROSS_SECTION_PLANE_LOCAL_SYSTEM_COUNT,
        scan.planes.cross_section_local_systems.len(),
    );
    coverage.record(
        crate::coverage::DECODED_PLANE_ENVELOPE_COUNT,
        scan.planes.envelopes.len(),
    );
    coverage.record(
        crate::coverage::DECODED_CROSS_SECTION_PLANE_ENVELOPE_COUNT,
        scan.planes.cross_section_envelopes.len(),
    );
    coverage.record(
        crate::coverage::DECODED_OUTLINE_PLANE_COUNT,
        scan.planes.outlines.len(),
    );
    coverage.record(
        crate::coverage::DECODED_POSITIONAL_FRAME_PLANE_COUNT,
        scan.planes.positional_frames.len(),
    );
    coverage.record(
        crate::coverage::DECODED_CROSS_SECTION_OUTLINE_PLANE_COUNT,
        scan.planes.cross_section_outlines.len(),
    );
    coverage.record(
        crate::coverage::DECODED_SURFACE_PROTOTYPE_COUNT,
        scan.surfaces.prototype_count,
    );
    coverage.record(
        crate::coverage::DECODED_NAMED_SURFACE_PROTOTYPE_COUNT,
        scan.surfaces.prototype_records.len(),
    );
    coverage.record(
        crate::coverage::DECODED_REFERENCE_LINE_COUNT,
        scan.references.lines.len(),
    );
    coverage.record(
        crate::coverage::DECODED_REFERENCE_CIRCLE_COUNT,
        scan.references.circles.len(),
    );
    coverage.record(
        crate::coverage::DECODED_REFERENCE_CONIC_COUNT,
        scan.references.conics.len(),
    );
    coverage.record(
        crate::coverage::TRANSFERRED_REFERENCE_ELLIPSE_COUNT,
        scan.references.ellipses.len(),
    );
    coverage.record(
        crate::coverage::DECODED_TABULATED_CYLINDER_CURVE_REPLAY_COUNT,
        scan.curves.tabulated_cylinder_replays.len(),
    );
    coverage.record(
        crate::coverage::DECODED_TABULATED_CYLINDER_CONTROL_POINT_SET_COUNT,
        scan.curves
            .tabulated_cylinder_replays
            .iter()
            .filter(|replay| replay.control_points.iter().all(Option::is_some))
            .count(),
    );
    coverage.record(
        crate::coverage::DECODED_CURVE_PROTOTYPE_COUNT,
        scan.curves.prototypes.len(),
    );
    coverage.record(
        crate::coverage::DECODED_CURVE_PARAMETER_RECORD_COUNT,
        scan.curves.parameters.len(),
    );
    coverage.record(
        crate::coverage::DECODED_CURVE_EXPRESSION_RECORD_COUNT,
        scan.curves.expressions.len(),
    );
    if let Some(family_table) = scan.framing.family_table {
        match family_table.pointer {
            crate::container::FamilyTablePointer::Null => {
                insert_source_attribute(&mut attributes, "family_table_pointer", "null");
            }
            crate::container::FamilyTablePointer::Entity(id) => {
                insert_source_attribute(
                    &mut attributes,
                    "family_table_pointer",
                    format_args!("entity:{id}"),
                );
            }
        }
    }
    let configuration_driver_table_reference_count =
        usize::from(scan.framing.family_table.is_some_and(|table| {
            matches!(
                table.pointer,
                crate::container::FamilyTablePointer::Entity(_)
            )
        }));
    coverage.record(
        crate::coverage::DECODED_CONFIGURATION_DRIVER_TABLE_REFERENCE_COUNT,
        configuration_driver_table_reference_count,
    );
    let legacy_family_table = scan.framing.legacy_family_table.as_ref();
    coverage.record(
        crate::coverage::DECODED_LEGACY_CONFIGURATION_DRIVER_TABLE_COUNT,
        usize::from(legacy_family_table.is_some()),
    );
    coverage.record(
        crate::coverage::DECODED_LEGACY_CONFIGURATION_ITEM_COUNT,
        legacy_family_table.map_or(0, |table| table.items.len()),
    );
    coverage.record(
        crate::coverage::DECODED_LEGACY_CONFIGURATION_INSTANCE_COUNT,
        legacy_family_table.map_or(0, |table| table.instances.len()),
    );
    coverage.record(
        crate::coverage::TRANSFERRED_CONFIGURATION_DRIVER_TABLE_COUNT,
        0,
    );
    coverage.record(
        crate::coverage::DECODED_PCURVE_COUNT,
        scan.curves.pcurves.len(),
    );
    coverage.record(
        crate::coverage::DECODED_TWO_CHART_PCURVE_COUNT,
        scan.curves.two_chart_pcurves.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FC_CURVE_COORDINATE_RECORD_COUNT,
        scan.curves.fc_coordinates.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FC05_CIRCLE_COUNT,
        scan.curves.fc05_circles.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FC05_CYLINDER_CAP_PAIR_COUNT,
        scan.curves.fc05_cylinder_cap_pairs.len(),
    );
    coverage.record(
        crate::coverage::DECODED_PROTOTYPE_PCURVE_COUNT,
        scan.curves.prototype_pcurves.len(),
    );
    coverage.record(
        crate::coverage::DECODED_CURVE_PROTOTYPE_TOPOLOGY_COUNT,
        scan.curves.prototype_topology.len(),
    );
    coverage.record(
        crate::coverage::DECODED_BOUND_PROTOTYPE_PCURVE_COUNT,
        scan.curves.bound_prototype_pcurves.len(),
    );
    coverage.record(
        crate::coverage::DECODED_CURVE_TOPOLOGY_ROW_COUNT,
        scan.curves.topology_rows.len(),
    );
    coverage.record(
        crate::coverage::DECODED_CROSS_SECTION_CURVE_ROW_COUNT,
        scan.curves.cross_section_rows.len(),
    );
    coverage.record(
        crate::coverage::DECODED_CROSS_SECTION_CURVE_PROTOTYPE_COUNT,
        scan.curves.cross_section_prototypes.len(),
    );
    coverage.record(
        crate::coverage::DECODED_HALF_EDGE_COUNT,
        scan.topology.half_edges.len(),
    );
    coverage.record(
        crate::coverage::DECODED_TOPOLOGICAL_VERTEX_COUNT,
        scan.topology.vertices.len(),
    );
    coverage.record(
        crate::coverage::DECODED_LOOP_COUNT,
        scan.topology.loops.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FACE_COMPONENT_COUNT,
        scan.topology.face_components.len(),
    );
    coverage.record(
        crate::coverage::DECODED_DATUM_PLANE_COUNT,
        scan.planes.datums.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_COUNT,
        scan.features.ids.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_ROW_COUNT,
        scan.features.rows.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_CHOICE_COUNT,
        scan.features.choices.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_CHOICE_FIELD_COUNT,
        scan.features.choice_fields.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_GEOMETRY_TABLE_COUNT,
        scan.features.geometry_tables.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_LOOP_HISTORY_ENTRY_COUNT,
        scan.features.loop_history_entries.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_AFFECTED_ID_ARRAY_COUNT,
        scan.features.affected_ids.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_REPLAY_AFFECTED_ID_COUNT,
        scan.features.replay_affected_ids.len(),
    );
    coverage.record(
        crate::coverage::DECODED_SURFACE_MERGE_REPLAY_AFFECTED_ID_COUNT,
        scan.features.surface_merge_replay_affected_ids.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_LOOP_RESTORE_DIRECTION_COUNT,
        scan.features.loop_restore_directions.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_REVOLUTION_EXTENT_COUNT,
        scan.features.revolution_extents.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_DEFINITION_COUNT,
        scan.features.definitions.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_SECTION_TRANSFORM_COUNT,
        scan.features.section_transforms.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_PLACEMENT_INSTRUCTION_COUNT,
        scan.features
            .definitions
            .iter()
            .map(|definition| {
                crate::feature::definitions::placement_instructions(definition).count()
            })
            .sum::<usize>(),
    );
    let projected_ids = scan
        .features
        .operations
        .iter()
        .map(|operation| operation.feature_id)
        .collect::<std::collections::BTreeSet<_>>();
    let rejected_states = scan
        .features
        .operation_states
        .iter()
        .map(|state| state.feature_id)
        .filter(|id| !projected_ids.contains(id))
        .collect::<std::collections::BTreeSet<_>>();
    coverage.record(
        crate::coverage::UNRESOLVED_FEATURE_STATE_SELECTION_COUNT,
        rejected_states.len(),
    );
    let rejected_states = rejected_states
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    losses.extend(
        crate::loss::CreoLossCode::FeatureStateSelectionUnresolved.notes_naming(
            "The operations of these features retain disagreeing state candidates without a \
             current-state selector",
            &rejected_states,
        ),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_OPERATION_STATE_COUNT,
        scan.features.operation_states.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_OPERATION_COUNT,
        scan.features.operations.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_OUTLINE_COUNT,
        scan.features
            .definitions
            .iter()
            .map(|definition| definition.outlines.len())
            .sum::<usize>(),
    );
    let mut section_point_count = 0_usize;
    for variables in scan
        .features
        .definitions
        .iter()
        .filter_map(|definition| definition.variables.as_ref())
    {
        let crate::feature::definitions::ReconciledPoints { points, ambiguous } =
            variables.reconciled_points();
        let variable_points = points
            .len()
            .checked_add(ambiguous.len())
            .ok_or_else(|| CodecError::malformed("Creo section point count overflows"))?;
        section_point_count = section_point_count
            .checked_add(variable_points)
            .ok_or_else(|| CodecError::malformed("Creo section point count overflows"))?;
    }
    coverage.record(
        crate::coverage::DECODED_FEATURE_SECTION_POINT_COUNT,
        section_point_count,
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_SOLVER_VARIABLE_COUNT,
        scan.features
            .definitions
            .iter()
            .filter_map(|definition| definition.variables.as_ref())
            .map(|variables| variables.rows.len())
            .sum::<usize>(),
    );
    for definition in &scan.features.definitions {
        let Some(segments) = definition.segments.as_ref() else {
            continue;
        };
        let declared = cadmpeg_core::decode::index_from_u32(segments.declared_count);
        if segments.rows.len() > declared {
            losses.push(CreoLossCode::SectionSegmentCountExceeded.note(format!(
                "feature definition {} declares {declared} segment rows but contains {}",
                definition.identity.id(),
                segments.rows.len()
            )));
        }
    }
    let mut missing_feature_solver_variable_count = 0_usize;
    for definition in &scan.features.definitions {
        let Some(variables) = definition.variables.as_ref() else {
            continue;
        };
        let declared_count = usize::try_from(variables.declared_count).map_err(|_| {
            cadmpeg_core::CodecError::malformed(
                "feature solver variable count does not fit the host index type",
            )
        })?;
        if variables.rows.len() > declared_count {
            losses.push(CreoLossCode::SectionSolverVariableCountExceeded.note(format!(
                "feature definition {} declares {declared_count} solver variable rows but contains {}",
                definition.identity.id(),
                variables.rows.len()
            )));
        } else {
            let missing_rows = declared_count
                .checked_sub(variables.rows.len())
                .ok_or_else(|| {
                    CodecError::malformed("Creo feature solver variable count underflows")
                })?;
            missing_feature_solver_variable_count = missing_feature_solver_variable_count
                .checked_add(missing_rows)
                .ok_or_else(|| {
                    CodecError::malformed("Creo missing feature solver variable count overflows")
                })?;
        }
    }
    coverage.record(
        crate::coverage::MISSING_FEATURE_SOLVER_VARIABLE_COUNT,
        missing_feature_solver_variable_count,
    );
    let opaque_lanes = scan
        .features
        .definitions
        .iter()
        .filter_map(|definition| definition.variables.as_ref())
        .flat_map(|table| &table.rows)
        .try_fold(0_usize, |count, row| -> Result<usize, CodecError> {
            let row_opaque = usize::from(row.value == ScalarLane::OpaqueFullWidth)
                .checked_add(usize::from(row.guess == ScalarLane::OpaqueFullWidth))
                .ok_or_else(|| {
                    CodecError::malformed("Creo opaque section variable lane count overflows")
                })?;
            count.checked_add(row_opaque).ok_or_else(|| {
                CodecError::malformed("Creo opaque section variable lane count overflows")
            })
        })?;
    coverage.record(
        crate::coverage::OPAQUE_SECTION_VARIABLE_LANE_COUNT,
        opaque_lanes,
    );
    let mut resolved_sections = BTreeMap::new();
    for definition in &scan.features.definitions {
        let coordinates = resolved_section_coordinates_with_losses(ctx, definition, losses)?;
        let points = super::super::sketch::coordinates::resolved_section_points_from_coordinates(
            &coordinates,
        );
        resolved_sections.insert(
            (definition.offset, definition.identity.id()),
            super::super::source_carriers::ResolvedSection {
                coordinates,
                points,
            },
        );
    }
    coverage.record(
        crate::coverage::DECODED_FEATURE_CIRCLE_SEGMENT_COUNT,
        scan.features
            .definitions
            .iter()
            .filter_map(|definition| definition.segments.as_ref())
            .map(|segments| segments.rows.circles().count())
            .sum::<usize>(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_POINT_SEGMENT_COUNT,
        scan.features
            .definitions
            .iter()
            .filter_map(|definition| definition.segments.as_ref())
            .map(|segments| segments.rows.points().count())
            .sum::<usize>(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_CENTERED_LINE_SEGMENT_COUNT,
        scan.features
            .definitions
            .iter()
            .filter_map(|definition| definition.segments.as_ref())
            .map(|segments| segments.rows.centered_lines().count())
            .sum::<usize>(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_REFERENCE_LINE_SEGMENT_COUNT,
        scan.features
            .definitions
            .iter()
            .filter_map(|definition| definition.segments.as_ref())
            .map(|segments| segments.rows.reference_lines().count())
            .sum::<usize>(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_BOUNDED_CURVE_SEGMENT_COUNT,
        scan.features
            .definitions
            .iter()
            .filter_map(|definition| definition.segments.as_ref())
            .map(|segments| segments.rows.bounded_curves().count())
            .sum::<usize>(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_CONIC_SEGMENT_COUNT,
        scan.features
            .definitions
            .iter()
            .filter_map(|definition| definition.segments.as_ref())
            .map(|segments| segments.rows.conics().count())
            .sum::<usize>(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_OPAQUE_SEGMENT_COUNT,
        scan.features
            .definitions
            .iter()
            .filter_map(|definition| definition.segments.as_ref())
            .map(|segments| segments.rows.opaque().count())
            .sum::<usize>(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_TRIM_ENTITY_COUNT,
        scan.features
            .definitions
            .iter()
            .filter_map(|definition| definition.trim_entities.as_ref())
            .map(|entities| entities.rows.len())
            .sum::<usize>(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_TRIM_VERTEX_COUNT,
        scan.features
            .definitions
            .iter()
            .filter_map(|definition| definition.trim_vertices.as_ref())
            .map(|vertices| vertices.rows.len())
            .sum::<usize>(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_ORDER_ENTRY_COUNT,
        scan.features
            .definitions
            .iter()
            .filter_map(|definition| definition.order_table.as_ref())
            .map(|order| order.rows.len())
            .sum::<usize>(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_DIMENSION_COUNT,
        scan.features
            .definitions
            .iter()
            .filter_map(|definition| definition.dimensions.as_ref())
            .map(|dimensions| dimensions.rows.len())
            .sum::<usize>(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_RELATION_COUNT,
        scan.features
            .definitions
            .iter()
            .filter_map(|definition| definition.relations.as_ref())
            .map(|relations| relations.rows.len())
            .sum::<usize>(),
    );
    let mut equation_table_count = 0_usize;
    let mut equation_count = 0_usize;
    for definition in &scan.features.definitions {
        if let Some(equations) =
            crate::feature::definitions::equation_table(&definition.body, 0, definition.body.len())
        {
            equation_table_count = equation_table_count.checked_add(1_usize).ok_or_else(|| {
                CodecError::malformed("Creo feature equation table count overflows")
            })?;
            equation_count = equation_count
                .checked_add(equations.rows.len())
                .ok_or_else(|| CodecError::malformed("Creo feature equation count overflows"))?;
        }
    }
    coverage.record(
        crate::coverage::DECODED_FEATURE_EQUATION_TABLE_COUNT,
        equation_table_count,
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_EQUATION_COUNT,
        equation_count,
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_SAVED_ENTITY_COUNT,
        scan.features
            .definitions
            .iter()
            .filter_map(|definition| definition.saved_section.as_ref())
            .map(|saved| saved.entities.len())
            .sum::<usize>(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_SAVED_CONIC_COUNT,
        scan.features
            .definitions
            .iter()
            .filter_map(|definition| definition.saved_section.as_ref())
            .flat_map(|saved| &saved.entities)
            .filter(|entity| {
                matches!(
                    entity,
                    crate::feature::definitions::FeatureSavedEntity::Conic(_)
                )
            })
            .count(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_ENTITY_COUNT,
        scan.features.entities.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_ENTITY_REFERENCE_COUNT,
        scan.features.entity_references.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_ENTITY_TABLE_COUNT,
        scan.features.entity_tables.len(),
    );
    coverage.record(
        crate::coverage::DECODED_FEATURE_SURFACE_REPLAY_ASSOCIATION_COUNT,
        feature_surface_replay_association_count(scan)?,
    );
    if let Some(count) = scan.framing.declared_body_count {
        insert_source_attribute(&mut attributes, "declared_body_count", count);
    }
    if let Some(value) = scan.framing.solid_geometry_root {
        insert_source_attribute(&mut attributes, "frst_geom_ptr", value);
    }
    if let Some(value) = scan.framing.first_quilt_ptr {
        insert_source_attribute(&mut attributes, "first_quilt_ptr", value);
    }
    Ok((
        SourceMeta::classified(
            DialectLayers::of(classification.matched().clone()),
            cadmpeg_core::text::named_entries("the creo container", attributes)?,
        ),
        coverage,
        resolved_sections,
    ))
}

fn record_scalar_string_coverage<K>(
    coverage: &mut cadmpeg_ir::report::decode::Coverage,
    scalar_key: cadmpeg_ir::report::decode::CoverageKey,
    unresolved_key: cadmpeg_ir::report::decode::CoverageKey,
    undecoded_key: cadmpeg_ir::report::decode::CoverageKey,
    values: &crate::legacy::TypedValues<crate::legacy::ValueRecord<K>>,
) where
    K: crate::legacy::LegacyCode<Payload = crate::legacy::StringValue>,
{
    let undecoded_encodings = values
        .rows
        .iter()
        .map(|record| record.payload.undecoded_encoding_count())
        .sum();
    coverage.record(scalar_key, values.rows.len());
    coverage.record(unresolved_key, values.unresolved.len());
    coverage.record(undecoded_key, undecoded_encodings);
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::insert_source_text;
    use crate::loss::CreoLossCode;

    #[test]
    fn source_text_loses_its_control_characters_with_a_charge() {
        let mut attributes = BTreeMap::new();
        let mut losses = Vec::new();
        insert_source_text(&mut attributes, &mut losses, "common_name", "Lever\u{1b} 7");
        insert_source_text(&mut attributes, &mut losses, "model_name", "   ");
        assert_eq!(attributes["common_name"], "Lever 7");
        assert!(!attributes.contains_key("model_name"));
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].code, CreoLossCode::HeaderControlsOmitted.kind());
    }
}

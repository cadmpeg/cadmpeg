// SPDX-License-Identifier: Apache-2.0
//! Feature-tree emission, dimension parameters, and expression coverage.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::features::FeatureId as IrFeatureId;
use cadmpeg_ir::AnnotationBuilder;
use cadmpeg_ir::Exactness;

use crate::container::{ContainerScan, FeatureScan};
use crate::feature::operations::{FeatureOperation, OperationKind};
use crate::feature::rows::FeatureRow;
use crate::feature::schema::SchemaClass;

use super::super::curve_expressions::transfer_curve_expression_features;
use super::super::feature_history::axes::geometry_generator_features;
use super::super::feature_history::dependencies::{
    reconcile_feature_links, surface_prototype_feature_dependencies,
};
use super::super::feature_history::dimensions::transfer_feature_dimensions;
use super::super::feature_history::draft::{
    datum_plane_operation, schema_operation, unbounded_feature_plane_operation,
};
use super::super::feature_history::knit::transfer_feature_results;
use super::super::feature_history::link::link_feature_sketch_history;
use super::super::feature_history::named::{named_operation_with, named_or_referenced_operation};
use super::super::feature_history::outputs::{
    feature_parameters, feature_reference_name, feature_source_properties_with, has_rejected_state,
    insert_feature_source_property, schema_operation_kind, section_summary, FeatureOutputIndex,
    SchemaClassList,
};
use super::super::feature_record::{ArenaCopy, FeatureRecord, RowClass};
use super::super::native::annotate;
use super::super::operation::Operation;
use super::super::sketch_ids::owning_feature_definition_ref;
use super::super::source_carriers::SourceUnitCarriers;
use super::super::uniqueness::unique_feature_datum_plane;
use crate::decode::sketch_transfer::recipe::{
    admitted_feature_recipe, current_feature_operation, feature_row_schema_classes,
    row_feature_schema_classes, FeatureSchemaClasses,
};

fn compose_feature_id(feature_id: u32) -> Result<IrFeatureId, cadmpeg_core::CodecError> {
    let namespace = &crate::identity::MODEL_FEATURE;
    let text = format!(
        "{}:{}:{}#{feature_id}",
        namespace.format(),
        namespace.scope(),
        namespace.kind()
    );
    IrFeatureId::mint(text).map_err(cadmpeg_core::CodecError::malformed)
}

/// Set each regeneration parent the model admits, and return each refused
/// edge with the model's reason.
/// States the parents of `edges`, pairs of a feature and its recipe parent,
/// on the records of the features. A parent that does not precede its child is
/// refused, and comes back with the reason.
pub(in crate::decode) fn commit_regeneration_edges(
    features: &mut [FeatureRecord],
    edges: Vec<(IrFeatureId, IrFeatureId)>,
) -> Vec<(IrFeatureId, IrFeatureId, String)> {
    let ordinals = features
        .iter()
        .rev()
        .map(|feature| (feature.id.clone(), feature.copy.ordinal))
        .collect::<BTreeMap<_, _>>();
    let mut refused = Vec::new();
    for (child, parent) in edges {
        let precedes = ordinals
            .get(&parent)
            .zip(ordinals.get(&child))
            .is_some_and(|(parent, child)| parent < child);
        if precedes {
            for feature in features.iter_mut().filter(|feature| feature.id == child) {
                feature.copy.regeneration_parent = Some(parent.clone());
            }
        } else {
            let reason = format!("parent feature `{parent}` does not precede child `{child}`");
            let reason = cadmpeg_core::CodecError::malformed(reason).to_string();
            refused.push((child, parent, reason));
        }
    }
    refused
}

pub(in crate::decode) fn refresh_feature_outputs(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<(), cadmpeg_core::CodecError> {
    let output_index = FeatureOutputIndex::new(scan, ir, source_carriers.features());
    let mut outputs = Vec::new();
    for feature in source_carriers.features() {
        outputs.push(
            crate::identity::numbered_identity(feature.id.as_str(), "creo:model:feature#")
                .map(|feature_id| output_index.output_bodies(ctx, feature_id))
                .transpose()?,
        );
    }
    for (feature, outputs) in source_carriers.features_mut().iter_mut().zip(outputs) {
        if let Some(outputs) = outputs {
            feature.outputs = outputs;
        }
    }
    Ok(())
}

/// A record that lists a feature of the model.
#[derive(Debug, Clone, Copy)]
enum Listing<'a> {
    Operation(&'a FeatureOperation),
    Row(&'a FeatureRow),
}

/// The records that list the model's features, one for each feature, in the
/// order the file regenerates them: the stored operations in their order, and
/// each feature that has rows alone directly after the last operation whose
/// row precedes its own.
fn listings(features: &FeatureScan) -> Vec<Listing<'_>> {
    let mut places = BTreeMap::new();
    let mut operations = Vec::new();
    for operation in &features.operations {
        if let Entry::Vacant(place) = places.entry(operation.feature_id) {
            place.insert(operations.len());
            operations.push(operation);
        }
    }
    let mut followers = vec![Vec::new(); operations.len() + 1];
    let mut reached = 0;
    let mut seen = BTreeSet::new();
    for row in &features.rows {
        if !seen.insert(row.feature_id) {
            continue;
        }
        match places.get(&row.feature_id) {
            Some(place) => reached = reached.max(place + 1),
            None => followers[reached].push(row),
        }
    }
    let mut operations = operations.into_iter();
    let mut listings = Vec::new();
    for rows in followers {
        listings.extend(rows.into_iter().map(Listing::Row));
        listings.extend(operations.next().map(Listing::Operation));
    }
    listings
}

pub(super) fn emit_model_features(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    let schema_classes = FeatureSchemaClasses::new(scan);
    let listings = listings(&scan.features);
    let listed_ids = listings
        .iter()
        .map(|listing| match listing {
            Listing::Operation(operation) => operation.feature_id,
            Listing::Row(row) => row.feature_id,
        })
        .collect::<BTreeSet<_>>();
    let listed = |carriers: &SourceUnitCarriers, id: &IrFeatureId| {
        carriers.features().iter().any(|feature| feature.id == *id)
    };
    for datum in &scan.planes.datums {
        if listed_ids.contains(&datum.feature_id) || has_rejected_state(scan, datum.feature_id) {
            continue;
        }
        let id = compose_feature_id(datum.feature_id)?;
        if listed(source_carriers, &id) {
            continue;
        }
        annotate(
            annotations,
            &id,
            "ActDatums",
            cadmpeg_core::decode::u64_from_index(datum.offset_in_payload),
            "datum_plane_feature",
            Exactness::Derived,
        )?;
        ctx.charge_entities(1, "admit Creo model features")?;
        source_carriers.admit_feature(FeatureRecord::new(id, datum_operation(scan, datum)))?;
    }
    let mut geometry_generator_feature_count = 0;
    for generator in geometry_generator_features(scan) {
        let feature_id = generator.feature_id;
        let id = compose_feature_id(feature_id)?;
        if listed(source_carriers, &id) {
            continue;
        }
        annotate(
            annotations,
            &id,
            "VisibGeom",
            cadmpeg_core::decode::u64_from_index(generator.offset),
            "geometry_generator_feature",
            Exactness::ByteExact,
        )?;
        ctx.charge_entities(1, "admit Creo model features")?;
        let operation = if scan
            .features
            .legacy_rounds
            .iter()
            .any(|round| round.feature_id == feature_id)
        {
            schema_operation(
                ctx,
                scan,
                ir,
                source_carriers,
                feature_id,
                Some(SchemaClass::Round),
                "Fillet",
            )?
        } else {
            Operation::StoredGeometry
        };
        source_carriers.admit_feature(FeatureRecord::new(id, operation))?;
        refresh_feature_outputs(ctx, scan, ir, source_carriers)?;
        geometry_generator_feature_count += 1;
    }
    for listing in listings {
        match listing {
            Listing::Operation(operation) => emit_operation_feature(
                ctx,
                scan,
                ir,
                annotations,
                source_carriers,
                operation,
                &schema_classes,
            )?,
            Listing::Row(row) if !has_rejected_state(scan, row.feature_id) => emit_row_feature(
                ctx,
                scan,
                ir,
                annotations,
                source_carriers,
                row,
                &schema_classes,
            )?,
            Listing::Row(_) => {}
        }
        refresh_feature_outputs(ctx, scan, ir, source_carriers)?;
    }
    Ok(geometry_generator_feature_count)
}

/// The operation of a datum plane record.
fn datum_operation(scan: &ContainerScan, datum: &crate::datum::DatumPlaneRecord) -> Operation {
    if unique_feature_datum_plane(&scan.planes.datums, datum.feature_id).is_some() {
        datum_plane_operation(&datum.plane())
    } else {
        Operation::DatumPlane(None)
    }
}

fn row_class(scan: &ContainerScan, schema_class: Option<SchemaClass>, feature_id: u32) -> RowClass {
    if let Some(class) = schema_class {
        return RowClass::One(class);
    }
    let classes = feature_row_schema_classes(scan, feature_id);
    if classes.is_empty() {
        RowClass::Unstated
    } else {
        RowClass::Several(classes)
    }
}

fn has_choices(scan: &ContainerScan, feature_id: u32) -> bool {
    scan.features
        .choice_fields
        .iter()
        .any(|field| field.feature_id == feature_id)
}

fn emit_operation_feature(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
    operation: &FeatureOperation,
    schema_classes: &FeatureSchemaClasses,
) -> Result<(), cadmpeg_core::CodecError> {
    let feature_id = operation.feature_id;
    let id = compose_feature_id(feature_id)?;
    ctx.charge_entities(1, "admit Creo model features")?;
    let schema_class = schema_classes.get(feature_id);
    let current_operation = current_feature_operation(&scan.features.operations, feature_id);
    let read = stated_operation(
        ctx,
        scan,
        ir,
        source_carriers,
        operation,
        current_operation,
        schema_class,
    )?;
    let operation_section = scan
        .framing
        .sections
        .iter()
        .find(|section| section.contains(operation.offset))
        .map_or("MdlStatus", |section| section.name());
    let name = current_operation
        .filter(|operation| operation.display_name_stored())
        .and_then(|operation| operation.name.stored_name_bytes())
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned());
    let (operation_annotation_kind, operation_exactness) = if operation.display_state_conflict {
        ("feature_operation_state_consensus", Exactness::Derived)
    } else if operation.display_name_stored() {
        ("feature_operation_name", Exactness::ByteExact)
    } else {
        ("feature_recipe", Exactness::ByteExact)
    };
    annotate(
        annotations,
        &id,
        operation_section,
        cadmpeg_core::decode::u64_from_index(operation.offset),
        operation_annotation_kind,
        operation_exactness,
    )?;
    let family = match &operation.kind {
        OperationKind::Stored(family) => Some(family.clone()),
        OperationKind::Extrude | OperationKind::Revolve | OperationKind::Native => None,
    };
    source_carriers.admit_feature(FeatureRecord {
        name,
        class: row_class(scan, schema_class, feature_id),
        family,
        choices: has_choices(scan, feature_id),
        parameters: feature_parameters(scan, feature_id),
        native_ref: owning_feature_definition_ref(scan, feature_id),
        copy: ArenaCopy {
            computed: section_summary(scan, feature_id),
            source_properties: feature_source_properties_with(scan, schema_classes, feature_id),
            source_tag: admitted_feature_recipe(scan, feature_id)
                .map(|recipe| recipe.name().to_owned()),
            ..ArenaCopy::default()
        },
        ..FeatureRecord::new(id, read)
    })
}

fn emit_row_feature(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
    row: &FeatureRow,
    schema_classes: &FeatureSchemaClasses,
) -> Result<(), cadmpeg_core::CodecError> {
    let feature_id = row.feature_id;
    let id = compose_feature_id(feature_id)?;
    let schema_class = schema_classes.get(feature_id);
    ctx.charge_entities(1, "admit Creo model features")?;
    let name = feature_reference_name(scan, feature_id)
        .map(|name| String::from_utf8_lossy(name).into_owned());
    let kind = name.as_deref().unwrap_or_else(|| {
        schema_class
            .and_then(schema_operation_kind)
            .unwrap_or("Native Feature")
    });
    annotate(
        annotations,
        &id,
        "AllFeatur",
        cadmpeg_core::decode::u64_from_index(row.offset),
        "schema_feature_operation",
        Exactness::ByteExact,
    )?;
    let datum = scan
        .planes
        .datums
        .iter()
        .find(|datum| datum.feature_id == feature_id);
    let read = match datum {
        Some(datum) => datum_operation(scan, datum),
        None => row_operation(
            ctx,
            scan,
            ir,
            source_carriers,
            feature_id,
            kind,
            schema_classes,
        )?,
    };
    let mut source_properties = feature_source_properties_with(scan, schema_classes, feature_id);
    let row_schema_classes = row_feature_schema_classes(&scan.features.rows, feature_id);
    if schema_class.is_none() {
        insert_feature_source_property(
            &mut source_properties,
            "featdefs_schema_state",
            if row_schema_classes.is_empty() {
                "absent"
            } else {
                "ambiguous"
            },
        );
    }
    if !row_schema_classes.is_empty() {
        insert_feature_source_property(
            &mut source_properties,
            "featdefs_row_schema_classes",
            SchemaClassList(&row_schema_classes),
        );
    }
    let label = format!("{kind} id {feature_id}");
    source_carriers.admit_feature(FeatureRecord {
        name,
        class: row_class(scan, schema_class, feature_id),
        choices: has_choices(scan, feature_id),
        parameters: feature_parameters(scan, feature_id),
        native_ref: owning_feature_definition_ref(scan, feature_id),
        copy: ArenaCopy {
            label: Some(label),
            computed: section_summary(scan, feature_id),
            source_properties,
            ..ArenaCopy::default()
        },
        ..FeatureRecord::new(id, read)
    })
}

/// The operation of a feature with a stored operation state.
fn stated_operation(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &SourceUnitCarriers,
    operation: &crate::feature::operations::FeatureOperation,
    current: Option<&crate::feature::operations::FeatureOperation>,
    schema_class: Option<SchemaClass>,
) -> Result<Operation, cadmpeg_core::CodecError> {
    let feature_id = operation.feature_id;
    if schema_class.is_some() || admitted_feature_recipe(scan, feature_id).is_some() {
        return schema_operation(
            ctx,
            scan,
            ir,
            source_carriers,
            feature_id,
            schema_class,
            operation.kind.as_str(),
        );
    }
    if let Some(current) = current {
        if let Some(read) = named_or_referenced_operation(
            ctx,
            scan,
            ir,
            source_carriers,
            feature_id,
            current.kind.as_str(),
        )? {
            return Ok(read);
        }
    }
    Ok(
        unbounded_feature_plane_operation(scan, ir, source_carriers, feature_id)?.unwrap_or_else(
            || Operation::Native {
                kind: current
                    .map_or("Native Feature", |current| current.kind.as_str())
                    .to_owned(),
            },
        ),
    )
}

/// The operation of a feature with a row and no stored operation state.
fn row_operation(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &SourceUnitCarriers,
    feature_id: u32,
    kind: &str,
    schema_classes: &FeatureSchemaClasses,
) -> Result<Operation, cadmpeg_core::CodecError> {
    if let Some(schema_class) = schema_classes.get(feature_id) {
        return schema_operation(
            ctx,
            scan,
            ir,
            source_carriers,
            feature_id,
            Some(schema_class),
            kind,
        );
    }
    if let Some(read) = named_operation_with(
        ctx,
        scan,
        ir,
        source_carriers,
        feature_id,
        kind,
        schema_classes,
    )? {
        return Ok(read);
    }
    Ok(
        unbounded_feature_plane_operation(scan, ir, source_carriers, feature_id)?.unwrap_or_else(
            || Operation::Native {
                kind: kind.to_owned(),
            },
        ),
    )
}

pub(super) fn finish_feature_transfers(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    coverage: &mut cadmpeg_ir::report::decode::Coverage,
    source_carriers: &mut SourceUnitCarriers,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), cadmpeg_core::CodecError> {
    let prototype_feature_dependencies = surface_prototype_feature_dependencies(scan)?;
    link_feature_sketch_history(scan, source_carriers.features_mut())?;
    reconcile_feature_links(
        ctx,
        scan,
        ir,
        source_carriers,
        &prototype_feature_dependencies,
        losses,
    )?;
    transfer_feature_results(ctx, scan, source_carriers)?;
    let (transferred_feature_dimension_count, dimension_parameters) =
        transfer_feature_dimensions(ctx, scan, annotations, source_carriers)?;
    let transferred_curve_expression_parameter_count = transfer_curve_expression_features(
        ctx,
        scan,
        ir,
        annotations,
        &dimension_parameters,
        source_carriers,
    )?;
    {
        let active_expressions = scan
            .curves
            .expressions
            .iter()
            .filter(|record| !record.backup);
        let decoded_curve_expression_assignment_count = active_expressions
            .clone()
            .map(|record| record.assignments.len())
            .sum::<usize>();
        let decoded_curve_expression_table_cell_assignment_count = active_expressions
            .clone()
            .flat_map(|record| &record.assignments)
            .filter(|assignment| {
                matches!(
                    &assignment.target,
                    crate::curve::CurveExpressionTarget::TableCell { .. }
                )
            })
            .count();
        let decoded_curve_expression_scoped_symbol_assignment_count = active_expressions
            .clone()
            .flat_map(|record| &record.assignments)
            .filter(|assignment| {
                matches!(
                    &assignment.target,
                    crate::curve::CurveExpressionTarget::ScopedSymbol { .. }
                )
            })
            .count();
        let decoded_curve_expression_system_symbol_assignment_count = active_expressions
            .clone()
            .flat_map(|record| &record.assignments)
            .filter(|assignment| {
                matches!(
                    &assignment.target,
                    crate::curve::CurveExpressionTarget::SystemSymbol { .. }
                )
            })
            .count();
        let decoded_curve_expression_function_write_assignment_count = active_expressions
            .clone()
            .flat_map(|record| &record.assignments)
            .filter(|assignment| {
                matches!(
                    &assignment.target,
                    crate::curve::CurveExpressionTarget::FunctionWrite { .. }
                )
            })
            .count();
        let evaluated_curve_expression_assignment_count = active_expressions
            .clone()
            .flat_map(|record| &record.assignments)
            .filter(|assignment| assignment.value.is_some())
            .count();
        let decoded_curve_expression_solve_block_count = active_expressions
            .clone()
            .map(|record| record.solve_blocks.len())
            .sum::<usize>();
        let decoded_curve_expression_simultaneous_equation_count = active_expressions
            .clone()
            .flat_map(|record| &record.solve_blocks)
            .map(|block| block.equations.len())
            .sum::<usize>();
        let decoded_curve_expression_solve_assignment_count = active_expressions
            .clone()
            .flat_map(|record| &record.solve_blocks)
            .map(|block| block.assignments.len())
            .sum::<usize>();
        let decoded_curve_expression_solve_variable_count = active_expressions
            .clone()
            .flat_map(|record| &record.solve_blocks)
            .map(|block| block.unknowns.len())
            .sum::<usize>();
        let evaluated_curve_expression_solve_block_count = active_expressions
            .clone()
            .flat_map(|record| &record.solve_blocks)
            .filter(|block| {
                block
                    .unknowns
                    .iter()
                    .all(|unknown| unknown.solution.is_some())
            })
            .count();
        let evaluated_curve_expression_solve_variable_count = active_expressions
            .clone()
            .flat_map(|record| &record.solve_blocks)
            .flat_map(|block| &block.unknowns)
            .filter(|unknown| unknown.solution.is_some())
            .count();
        let unresolved_curve_expression_solve_control_count = active_expressions
            .clone()
            .filter(|record| record.unresolved_solve_control)
            .count();
        let prohibited_curve_expression_record_count = active_expressions
            .clone()
            .filter(|record| !record.prohibited_constructs.is_empty())
            .count();
        let prohibited_curve_expression_kind_count = active_expressions
            .clone()
            .map(|record| record.prohibited_constructs.len())
            .sum::<usize>();
        let activation_count = |activation| {
            active_expressions
                .clone()
                .flat_map(|record| &record.assignments)
                .filter(|assignment| assignment.activation == activation)
                .count()
        };
        coverage.record(
            crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_ASSIGNMENT_COUNT,
            decoded_curve_expression_assignment_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_CURVE_EXPRESSION_PARAMETER_COUNT,
            transferred_curve_expression_parameter_count,
        );
        coverage.record(
            crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_TABLE_CELL_ASSIGNMENT_COUNT,
            decoded_curve_expression_table_cell_assignment_count,
        );
        coverage.record(
            crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_SCOPED_SYMBOL_ASSIGNMENT_COUNT,
            decoded_curve_expression_scoped_symbol_assignment_count,
        );
        coverage.record(
            crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_SYSTEM_SYMBOL_ASSIGNMENT_COUNT,
            decoded_curve_expression_system_symbol_assignment_count,
        );
        coverage.record(
            crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_FUNCTION_WRITE_ASSIGNMENT_COUNT,
            decoded_curve_expression_function_write_assignment_count,
        );
        coverage.record(
            crate::coverage::EVALUATED_ACTIVE_CURVE_EXPRESSION_ASSIGNMENT_COUNT,
            evaluated_curve_expression_assignment_count,
        );
        coverage.record(
            crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_SOLVE_BLOCK_COUNT,
            decoded_curve_expression_solve_block_count,
        );
        coverage.record(
            crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_SIMULTANEOUS_EQUATION_COUNT,
            decoded_curve_expression_simultaneous_equation_count,
        );
        coverage.record(
            crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_SOLVE_ASSIGNMENT_COUNT,
            decoded_curve_expression_solve_assignment_count,
        );
        coverage.record(
            crate::coverage::DECODED_ACTIVE_CURVE_EXPRESSION_SOLVE_VARIABLE_COUNT,
            decoded_curve_expression_solve_variable_count,
        );
        coverage.record(
            crate::coverage::EVALUATED_ACTIVE_CURVE_EXPRESSION_SOLVE_BLOCK_COUNT,
            evaluated_curve_expression_solve_block_count,
        );
        coverage.record(
            crate::coverage::EVALUATED_ACTIVE_CURVE_EXPRESSION_SOLVE_VARIABLE_COUNT,
            evaluated_curve_expression_solve_variable_count,
        );
        coverage.record(
            crate::coverage::UNRESOLVED_ACTIVE_CURVE_EXPRESSION_SOLVE_CONTROL_COUNT,
            unresolved_curve_expression_solve_control_count,
        );
        coverage.record(
            crate::coverage::PROHIBITED_ACTIVE_CURVE_EXPRESSION_RECORD_COUNT,
            prohibited_curve_expression_record_count,
        );
        coverage.record(
            crate::coverage::PROHIBITED_ACTIVE_CURVE_EXPRESSION_KIND_COUNT,
            prohibited_curve_expression_kind_count,
        );
        for (key, activation) in [
            (
                crate::coverage::ACTIVE_CURVE_EXPRESSION_ASSIGNMENT_COUNT,
                crate::curve::CurveExpressionActivation::Active,
            ),
            (
                crate::coverage::INACTIVE_CURVE_EXPRESSION_ASSIGNMENT_COUNT,
                crate::curve::CurveExpressionActivation::Inactive,
            ),
            (
                crate::coverage::CONDITIONAL_CURVE_EXPRESSION_ASSIGNMENT_COUNT,
                crate::curve::CurveExpressionActivation::Conditional,
            ),
        ] {
            coverage.record(key, activation_count(activation));
        }
        let (decoded_dimension_count, resolved_dimension_count) = scan
            .features
            .definitions
            .iter()
            .filter_map(|definition| definition.dimensions.as_ref())
            .flat_map(|table| &table.rows)
            .fold((0usize, 0usize), |(decoded, resolved), dimension| {
                (
                    decoded + 1,
                    resolved + usize::from(dimension.value.resolved().is_some()),
                )
            });
        coverage.record(
            crate::coverage::DECODED_FEATURE_DIMENSION_COUNT,
            decoded_dimension_count,
        );
        coverage.record(
            crate::coverage::TRANSFERRED_FEATURE_DIMENSION_PARAMETER_COUNT,
            transferred_feature_dimension_count,
        );
        coverage.record(
            crate::coverage::RESOLVED_FEATURE_DIMENSION_VALUE_COUNT,
            resolved_dimension_count,
        );
        coverage.record(
            crate::coverage::UNRESOLVED_FEATURE_DIMENSION_VALUE_COUNT,
            decoded_dimension_count
                .checked_sub(resolved_dimension_count)
                .ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed(
                        "resolved dimension count exceeds decoded count",
                    )
                })?,
        );
    }
    source_carriers.admit_relations();
    Ok(())
}

#[cfg(test)]
mod tests;

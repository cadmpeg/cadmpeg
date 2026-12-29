// SPDX-License-Identifier: Apache-2.0
//! Sketch arena transfer from feature section tables.

use super::super::coverage::SketchSegmentTransferCoverage;
use super::super::feature_history::dimensions::planned_feature_dimension_parameter_ids;
use super::super::feature_history::link::{
    retained_table_circle_profile_source, section_entity_is_generated_profile,
    section_generated_profile_surface_kinds,
};
use super::super::native::annotate;
use super::super::sketch::coordinates::resolved_section_coordinates;
use super::super::sketch::geometry::{
    resolved_section_reference_line_geometry, resolved_section_segment_geometry_with_missing_line,
    saved_profile_chains, saved_section_missing_line_geometry, section_centered_line_geometry,
    section_circle_geometry, section_point_id_geometry,
};
use super::super::sketch::intersect::{
    resolved_trim_vertex_coordinates, trimmed_section_segment_geometry_with_missing_line,
};
use super::super::sketch::radii::{
    section_axis_reference_line_geometry, section_radii_with_coordinates, trim_segment_id,
};
use super::super::sketch::skamp::section_segment_rows;
use super::super::sketch_ids::{
    definition_id_counts, feature_definition_has_sketch_design, listed_section_feature_id,
    model_sketch_id_with_counts, sketch_constraint_id, sketch_entity_id, sketch_feature_id,
    sketch_native_ref,
};
use super::super::uniqueness::unique_feature_section_transform;
use super::entities::{transfer_section_entities, SectionEntityTransfer};
use crate::container::ContainerScan;
use crate::coverage::SketchSegmentFamily;
use crate::decode::section::relation::{SectionRelation, SectionRelationKind};
use crate::decode::section::{Section, SectionCurve, SectionEntity, SectionFrame, SectionGeometry};
use crate::decode::sketch_transfer::constraints::{
    constraint_entities_are_emitted, native_section_segment_verhor_definition,
    reconcile_constraint_parameter_reference, reconcile_section_dimension_constraint,
    relation_incidences, section_dimension_constraints_with_losses_resolved,
    section_equation_axis_distance_constraints_resolved,
    section_equation_equal_distance_constraints,
    section_equation_function_five_scalar_equality_constraints,
    section_equation_function_forty_two_midpoint_coordinate_constraints_resolved,
    section_equation_function_six_distance_constraints_resolved,
    section_equation_function_sixteen_angle_difference_constraints,
    section_equation_function_thirty_one_point_coordinate_constraints_resolved,
    section_equation_native_constraints, section_equation_point_on_line_constraints,
    section_equation_polar_distance_constraints_resolved,
    section_equation_radius_dimension_constraints, section_equation_same_coordinate_constraints,
    section_equation_unsigned_distance_constraints, section_segment_radius_constraints_for_emitted,
    section_segment_verhor_definition,
};
use crate::decode::sketch_transfer::identity::{
    ambiguous_section_segment_external_ids, materialized_saved_section_external_ids,
    opaque_section_segment_identity_suffix, section_segment_identity_suffix,
    unique_saved_section_internal_ids, unique_section_segment_external_ids,
};
use crate::decode::sketch_transfer::loci::section_degenerate_axis_line;
use crate::decode::sketch_transfer::profiles::{
    resolved_profile_chains, solver_only_section_entities, solver_only_section_entity_family,
    SectionEntityIncidenceFamily,
};
use crate::decode::sketch_transfer::skamp_constraints::section_skamp_constraints_for_geometry;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::{AnnotationBuilder, Exactness};
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::decode) fn expected_segment_rows(
    definition_id: u32,
    table: &crate::feature::definitions::FeatureSegmentTable,
) -> Result<usize, CodecError> {
    let declared_count = usize::try_from(table.declared_count).map_err(|_| {
        CodecError::malformed(format!(
            "feature {definition_id} states segment table count {}, which exceeds \
             the addressable row range {}",
            table.declared_count,
            usize::MAX
        ))
    })?;
    let elided_prototype_rows = usize::from(table.has_elided_prototype);
    declared_count
        .checked_sub(elided_prototype_rows)
        .map_or_else(
            || {
                Err(cadmpeg_core::CodecError::malformed(format!(
                    "feature {definition_id} states segment table count {declared_count} and \
         {elided_prototype_rows} elided prototype row(s), so the ordinary row count is below zero"
                )))
            },
            Ok,
        )
}

pub(in super::super) fn transfer_sketches(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<SketchSegmentTransferCoverage, cadmpeg_core::CodecError> {
    let mut coverage = SketchSegmentTransferCoverage::default();
    let available_parameter_ids = planned_feature_dimension_parameter_ids(scan);
    let mut unresolved_rows = 0;
    let mut unresolved_sketches = Vec::new();
    let counts = definition_id_counts(scan);
    let resolved_sections = source_carriers.resolved_sections();
    for definition in &scan.features.definitions {
        if !feature_definition_has_sketch_design(definition) {
            continue;
        }
        let transform = definition.section_3d.as_ref().and_then(|section| {
            unique_feature_section_transform(
                &scan.features.section_transforms,
                definition.identity.id(),
                section.offset,
            )
        });
        let frame = match transform {
            Some(transform) => Some(SectionFrame::read(
                Point3::from(transform.origin()),
                transform.normal_vector(),
                transform.u_axis_vector(),
                source_carriers.length_scale_mm(),
            )?),
            None => None,
        };
        let Some(sketch_id) = model_sketch_id_with_counts(&counts, definition) else {
            continue;
        };
        let segments = section_segment_rows(definition);
        let unique_segment_ids = unique_section_segment_external_ids(definition);
        let ambiguous_segment_ids = ambiguous_section_segment_external_ids(definition);
        let unique_saved_ids = unique_saved_section_internal_ids(definition);
        let complete_segment_table = definition
            .segments
            .as_ref()
            .is_some_and(crate::feature::definitions::FeatureSegmentTable::is_complete);
        if let Some(table) = &definition.segments {
            let decoded_rows = table.rows.len();
            let expected_rows = expected_segment_rows(definition.identity.id(), table)?;
            coverage.record_table_rows(decoded_rows, expected_rows)?;
            for segment in table.rows.ordinary() {
                let family = match segment.kind {
                    crate::feature::definitions::FeatureSegmentKind::Line(_) => {
                        SketchSegmentFamily::Line
                    }
                    crate::feature::definitions::FeatureSegmentKind::Arc(_) => {
                        SketchSegmentFamily::Arc
                    }
                    crate::feature::definitions::FeatureSegmentKind::Point(_) => {
                        SketchSegmentFamily::Point
                    }
                };
                coverage.record_family_rows(family, 1);
            }
            for (family, count) in [
                (SketchSegmentFamily::Circle, table.rows.circles().count()),
                (SketchSegmentFamily::Point, table.rows.points().count()),
                (
                    SketchSegmentFamily::CenteredLine,
                    table.rows.centered_lines().count(),
                ),
                (
                    SketchSegmentFamily::ReferenceLine,
                    table.rows.reference_lines().count(),
                ),
                (
                    SketchSegmentFamily::BoundedCurve,
                    table.rows.bounded_curves().count(),
                ),
                (SketchSegmentFamily::Conic, table.rows.conics().count()),
                (SketchSegmentFamily::Opaque, table.rows.opaque().count()),
            ] {
                coverage.record_family_rows(family, count);
            }
        }
        let owned_coordinates;
        let owned_points;
        let (variable_points, points) = match resolved_sections
            .as_deref()
            .and_then(|sections| sections.get(&(definition.offset, definition.identity.id())))
        {
            Some(section) => (&section.coordinates, &section.points),
            None => {
                owned_coordinates = resolved_section_coordinates(ctx, definition)?;
                owned_points =
                    crate::decode::sketch::coordinates::resolved_section_points_from_coordinates(
                        &owned_coordinates,
                    );
                (&owned_coordinates, &owned_points)
            }
        };
        let radii = section_radii_with_coordinates(definition, variable_points);
        let missing_line_geometry = saved_section_missing_line_geometry(definition);
        let solved = collect_numeric_set(
            definition
                .trim_entities
                .iter()
                .flat_map(|table| &table.rows)
                .filter_map(|row| trim_segment_id(definition, row)),
        );
        let trim_vertex_coordinates = resolved_trim_vertex_coordinates(definition, points, &radii);
        let mut resolved_segment_geometries = BTreeMap::new();
        for segment in &segments {
            resolved_segment_geometries.insert(
                segment.offset,
                resolved_section_segment_geometry_with_missing_line(
                    definition,
                    points,
                    segment,
                    missing_line_geometry.as_ref(),
                ),
            );
        }
        let mut segment_geometries = BTreeMap::new();
        for segment in &segments {
            let geometry = if unique_segment_ids.contains(&segment.external_id)
                && solved.contains(&segment.external_id)
            {
                trimmed_section_segment_geometry_with_missing_line(
                    definition,
                    points,
                    &radii,
                    &trim_vertex_coordinates,
                    segment,
                    missing_line_geometry.as_ref(),
                )
            } else {
                resolved_segment_geometries
                    .get(&segment.offset)
                    .and_then(Option::as_ref)
                    .cloned()
            };
            let geometry = match geometry {
                Some(geometry) => Some(geometry),
                None => section_axis_reference_line_geometry(definition, variable_points, segment),
            };
            segment_geometries.insert(segment.offset, geometry);
        }
        let mut circle_geometries = BTreeMap::new();
        let mut point_geometries = BTreeMap::new();
        let mut centered_line_geometries = BTreeMap::new();
        let mut reference_line_geometries = BTreeMap::new();
        if let Some(table) = &definition.segments {
            for segment in table.rows.circles() {
                if let Some(geometry) = section_circle_geometry(points, &radii, segment) {
                    circle_geometries.insert(segment.offset, geometry);
                }
            }
            for segment in table.rows.points() {
                if let Some(geometry) = section_point_id_geometry(points, segment.point_id) {
                    point_geometries.insert(segment.offset, geometry);
                }
            }
            for segment in table.rows.centered_lines() {
                if let Some(geometry) = section_centered_line_geometry(points, segment) {
                    centered_line_geometries.insert(segment.offset, geometry);
                }
            }
            for segment in table.rows.reference_lines() {
                if let Some(geometry) = resolved_section_reference_line_geometry(
                    definition,
                    variable_points,
                    points,
                    segment,
                ) {
                    reference_line_geometries.insert(segment.offset, geometry);
                }
            }
        }
        let emitted = collect_numeric_set(
            segments
                .iter()
                .filter(|segment| {
                    unique_segment_ids.contains(&segment.external_id)
                        && (section_degenerate_axis_line(definition, segment)
                            || segment_geometries
                                .get(&segment.offset)
                                .is_some_and(Option::is_some))
                })
                .map(|segment| segment.external_id)
                .chain(
                    definition
                        .segments
                        .iter()
                        .flat_map(|table| table.rows.circles())
                        .filter(|segment| {
                            unique_segment_ids.contains(&segment.external_id)
                                && circle_geometries.contains_key(&segment.offset)
                        })
                        .map(|segment| segment.external_id),
                ),
        );
        let resolved_segment_offsets = collect_numeric_set(
            segments
                .iter()
                .filter(|segment| {
                    segment_geometries
                        .get(&segment.offset)
                        .is_some_and(Option::is_some)
                })
                .map(|segment| segment.offset),
        );
        let materialized_saved_section_external_ids =
            materialized_saved_section_external_ids(ctx, definition)?;
        coverage.record_resolved_geometry(resolved_segment_offsets.len());
        for segment in segments
            .iter()
            .filter(|segment| resolved_segment_offsets.contains(&segment.offset))
        {
            let family = match segment.kind {
                crate::feature::definitions::FeatureSegmentKind::Line(_) => {
                    SketchSegmentFamily::Line
                }
                crate::feature::definitions::FeatureSegmentKind::Arc(_) => SketchSegmentFamily::Arc,
                crate::feature::definitions::FeatureSegmentKind::Point(_) => {
                    SketchSegmentFamily::Point
                }
            };
            coverage.record_family_resolution(family, 1);
        }
        let resolved_circles = definition
            .segments
            .iter()
            .flat_map(|table| table.rows.circles())
            .filter(|segment| {
                circle_geometries.contains_key(&segment.offset)
                    || (unique_segment_ids.contains(&segment.external_id)
                        && materialized_saved_section_external_ids.contains(&segment.external_id))
            })
            .count();
        coverage.record_resolved_geometry(resolved_circles);
        coverage.record_family_resolution(SketchSegmentFamily::Circle, resolved_circles);
        let resolved_points = definition
            .segments
            .iter()
            .flat_map(|table| table.rows.points())
            .filter(|segment| {
                point_geometries.contains_key(&segment.offset)
                    || (unique_segment_ids.contains(&segment.external_id)
                        && materialized_saved_section_external_ids.contains(&segment.external_id))
            })
            .count();
        coverage.record_resolved_geometry(resolved_points);
        coverage.record_family_resolution(SketchSegmentFamily::Point, resolved_points);
        let resolved_centered_lines = definition
            .segments
            .iter()
            .flat_map(|table| table.rows.centered_lines())
            .filter(|segment| {
                centered_line_geometries.contains_key(&segment.offset)
                    || (unique_segment_ids.contains(&segment.external_id)
                        && materialized_saved_section_external_ids.contains(&segment.external_id))
            })
            .count();
        coverage.record_resolved_geometry(resolved_centered_lines);
        coverage
            .record_family_resolution(SketchSegmentFamily::CenteredLine, resolved_centered_lines);
        let resolved_reference_lines = definition
            .segments
            .iter()
            .flat_map(|table| table.rows.reference_lines())
            .filter(|segment| reference_line_geometries.contains_key(&segment.offset))
            .count();
        coverage.record_resolved_geometry(resolved_reference_lines);
        coverage
            .record_family_resolution(SketchSegmentFamily::ReferenceLine, resolved_reference_lines);
        let resolved_bounded_curves = definition
            .segments
            .iter()
            .flat_map(|table| table.rows.bounded_curves())
            .filter(|segment| {
                unique_segment_ids.contains(&segment.external_id)
                    && materialized_saved_section_external_ids.contains(&segment.external_id)
            })
            .count();
        coverage.record_resolved_geometry(resolved_bounded_curves);
        coverage
            .record_family_resolution(SketchSegmentFamily::BoundedCurve, resolved_bounded_curves);
        let resolved_conics = definition
            .segments
            .iter()
            .flat_map(|table| table.rows.conics())
            .filter(|segment| {
                unique_segment_ids.contains(&segment.external_id)
                    && materialized_saved_section_external_ids.contains(&segment.external_id)
            })
            .count();
        coverage.record_resolved_geometry(resolved_conics);
        coverage.record_family_resolution(SketchSegmentFamily::Conic, resolved_conics);
        let resolved_opaque = definition
            .segments
            .iter()
            .flat_map(|table| table.rows.opaque())
            .filter(|segment| {
                unique_segment_ids.contains(&segment.external_id)
                    && materialized_saved_section_external_ids.contains(&segment.external_id)
            })
            .count();
        coverage.record_resolved_geometry(resolved_opaque);
        coverage.record_family_resolution(SketchSegmentFamily::Opaque, resolved_opaque);
        let unresolved = coverage
            .decoded_rows()
            .checked_sub(coverage.resolved_geometry())
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(
                    "resolved sketch segments exceed the decoded segments",
                )
            })?;
        if unresolved > unresolved_rows {
            unresolved_sketches.push(format!("{sketch_id} ({})", unresolved - unresolved_rows));
        }
        unresolved_rows = unresolved;
        let mut profiles = resolved_profile_chains(definition, &sketch_id, &emitted);
        let mut generated_profile_geometries = Vec::new();
        for segment in &segments {
            if !unique_segment_ids.contains(&segment.external_id)
                || !emitted.contains(&segment.external_id)
            {
                continue;
            }
            let Some(geometry) = segment_geometries
                .get(&segment.offset)
                .and_then(Option::as_ref)
            else {
                continue;
            };
            let Some(expected_kinds) = section_generated_profile_surface_kinds(geometry) else {
                continue;
            };
            if section_entity_is_generated_profile(
                complete_segment_table,
                definition.identity.owner_feature_id(),
                segment.external_id,
                expected_kinds,
                &scan.features.entity_tables,
                &scan.surfaces.rows,
            ) {
                generated_profile_geometries.push((segment.external_id, geometry.clone()));
            }
        }
        let retained_circle_source = retained_table_circle_profile_source(
            complete_segment_table,
            definition,
            &scan.features.entity_tables,
            &scan.surfaces.rows,
        );
        for segment in definition
            .segments
            .iter()
            .flat_map(|table| table.rows.circles())
        {
            if !unique_segment_ids.contains(&segment.external_id) {
                continue;
            }
            let Some(geometry) = circle_geometries.get(&segment.offset) else {
                continue;
            };
            let Some(expected_kinds) = section_generated_profile_surface_kinds(geometry) else {
                continue;
            };
            if section_entity_is_generated_profile(
                complete_segment_table,
                definition.identity.owner_feature_id(),
                segment.external_id,
                expected_kinds,
                &scan.features.entity_tables,
                &scan.surfaces.rows,
            ) || retained_circle_source == Some(segment.external_id)
            {
                generated_profile_geometries.push((segment.external_id, geometry.clone()));
            }
        }
        let mut profile_entities = BTreeSet::new();
        for entity_use in profiles.iter().flatten() {
            if !profile_entities.contains(&entity_use.entity) {
                profile_entities.insert(entity_use.entity.clone());
            }
        }
        for profile in saved_profile_chains(&sketch_id, &generated_profile_geometries) {
            if profile
                .iter()
                .all(|entity_use| !profile_entities.contains(&entity_use.entity))
            {
                for entity_use in &profile {
                    if !profile_entities.contains(&entity_use.entity) {
                        profile_entities.insert(entity_use.entity.clone());
                    }
                }
                profiles.push(profile);
            }
        }
        let (mut entities, profiles) = transfer_section_entities(
            ctx,
            SectionEntityTransfer {
                scan,
                ir,
                annotations,
                definition,
                transform,
                sketch_id: &sketch_id,
                segments: &segments,
                unique_segment_ids: &unique_segment_ids,
                unique_saved_ids: &unique_saved_ids,
                ambiguous_segment_ids: &ambiguous_segment_ids,
                complete_segment_table,
                solved: &solved,
                retained_circle_source,
                segment_geometries: &segment_geometries,
                resolved_segment_geometries: &resolved_segment_geometries,
                circle_geometries: &circle_geometries,
                point_geometries: &point_geometries,
                centered_line_geometries: &centered_line_geometries,
                reference_line_geometries: &reference_line_geometries,
                materialized_saved_section_external_ids: &materialized_saved_section_external_ids,
                profiles,
                profile_entities: &profile_entities,
                losses,
                source_carriers,
            },
        )?;
        if let Some(external_id) = retained_circle_source {
            let id = sketch_entity_id(&sketch_id, external_id);
            let stated = entities.iter().any(|entity| {
                Some(&entity.id) == id.as_ref()
                    && !entity.construction
                    && matches!(entity.geometry, SectionGeometry::Circle { .. })
            });
            if stated
                && !section_entity_is_generated_profile(
                    complete_segment_table,
                    definition.identity.owner_feature_id(),
                    external_id,
                    &[crate::surface::SurfaceKind::Cylinder],
                    &scan.features.entity_tables,
                    &scan.surfaces.rows,
                )
            {
                losses.push(
                    crate::loss::CreoLossCode::FeatureSweepProfileInferred.note(format!(
                        "Circle {external_id} of feature definition {} is taken as the sweep \
                         profile because it is the only source of the sweep table that the \
                         section holds",
                        definition.identity.id()
                    )),
                );
            }
        }
        for (external_id, offset) in solver_only_section_entities(definition) {
            let Some(id) = sketch_entity_id(&sketch_id, external_id) else {
                continue;
            };
            if entities.iter().any(|entity| entity.id == id) {
                continue;
            }
            annotate(
                annotations,
                &id,
                "FeatDefs",
                cadmpeg_core::decode::u64_from_index(offset),
                "solver_only_section_entity",
                Exactness::ByteExact,
            )?;
            ctx.charge_entities(1, "admit Creo model sketch_entities")?;
            let native_kind = match solver_only_section_entity_family(definition, external_id) {
                Some(SectionEntityIncidenceFamily::Point) => "point",
                Some(SectionEntityIncidenceFamily::BoundedCurve) => "bounded_curve",
                Some(SectionEntityIncidenceFamily::LineOrArc) => "line_or_arc",
                Some(SectionEntityIncidenceFamily::Line) => "line",
                Some(SectionEntityIncidenceFamily::Arc) => "arc",
                Some(SectionEntityIncidenceFamily::Circular) => "circle",
                None => "solver_only_section_entity",
            };
            entities.push(SectionEntity {
                id,
                geometry: SectionGeometry::Native {
                    native_kind: cadmpeg_core::text::NonBlankString::new(native_kind.to_owned())
                        .ok_or_else(|| {
                            cadmpeg_core::CodecError::malformed("native_kind must not be empty")
                        })?,
                },
                construction: true,
                endpoint_refs: Vec::new(),
                native_ref: Some(sketch_native_ref(&sketch_id)),
            });
        }
        let (emitted_entity_ids, emitted_entity_geometry) = emitted_entity_views(&entities);
        let mut constraints = Vec::new();
        for segment in &segments {
            if segment.vertical_horizontal.is_none() {
                continue;
            }
            let suffix = section_segment_identity_suffix(&unique_segment_ids, segment);
            let Some(entity) = sketch_entity_id(&sketch_id, &suffix) else {
                continue;
            };
            if let Some(definition) = section_segment_verhor_definition(segment, entity) {
                emit_verhor_constraint(
                    ctx,
                    (annotations, &mut constraints),
                    &emitted_entity_ids,
                    &sketch_id,
                    &suffix,
                    definition,
                    segment.offset,
                )?;
            }
        }
        for segment in definition
            .segments
            .iter()
            .flat_map(|table| table.rows.centered_lines())
        {
            let suffix = if unique_segment_ids.contains(&segment.external_id) {
                format!("{}", segment.external_id)
            } else {
                format!("centered_line:offset:{}", segment.offset)
            };
            let Some(entity) = sketch_entity_id(&sketch_id, &suffix) else {
                continue;
            };
            let definition = native_section_segment_verhor_definition(entity);
            emit_verhor_constraint(
                ctx,
                (annotations, &mut constraints),
                &emitted_entity_ids,
                &sketch_id,
                &suffix,
                definition,
                segment.offset,
            )?;
        }
        for segment in definition
            .segments
            .iter()
            .flat_map(|table| table.rows.bounded_curves())
        {
            if segment.vertical_horizontal.is_none() {
                continue;
            }
            let suffix = if unique_segment_ids.contains(&segment.external_id) {
                format!("{}", segment.external_id)
            } else {
                format!("bounded_curve:offset:{}", segment.offset)
            };
            let Some(entity) = sketch_entity_id(&sketch_id, &suffix) else {
                continue;
            };
            let definition = native_section_segment_verhor_definition(entity);
            emit_verhor_constraint(
                ctx,
                (annotations, &mut constraints),
                &emitted_entity_ids,
                &sketch_id,
                &suffix,
                definition,
                segment.offset,
            )?;
        }
        for segment in definition
            .segments
            .iter()
            .flat_map(|table| table.rows.reference_lines())
        {
            if segment.vertical_horizontal.is_none() {
                continue;
            }
            let suffix = if unique_segment_ids.contains(&segment.external_id) {
                format!("{}", segment.external_id)
            } else {
                format!("reference_line:offset:{}", segment.offset)
            };
            let Some(entity) = sketch_entity_id(&sketch_id, &suffix) else {
                continue;
            };
            let definition = native_section_segment_verhor_definition(entity);
            emit_verhor_constraint(
                ctx,
                (annotations, &mut constraints),
                &emitted_entity_ids,
                &sketch_id,
                &suffix,
                definition,
                segment.offset,
            )?;
        }
        for segment in definition
            .segments
            .iter()
            .flat_map(|table| table.rows.opaque())
        {
            if segment.vertical_horizontal.is_none() {
                continue;
            }
            let suffix = opaque_section_segment_identity_suffix(&unique_segment_ids, segment);
            let Some(entity) = sketch_entity_id(&sketch_id, &suffix) else {
                continue;
            };
            let definition = native_section_segment_verhor_definition(entity);
            emit_verhor_constraint(
                ctx,
                (annotations, &mut constraints),
                &emitted_entity_ids,
                &sketch_id,
                &suffix,
                definition,
                segment.offset,
            )?;
        }
        let incidences = relation_incidences(definition);
        for (mut constraint, offset, relation_index) in
            section_dimension_constraints_with_losses_resolved(
                variable_points,
                definition,
                &sketch_id,
                losses,
            )?
        {
            let Some(relation) = definition
                .relations
                .as_ref()
                .and_then(|relations| relations.rows.get(relation_index))
            else {
                continue;
            };
            let reconciled = reconcile_section_dimension_constraint(
                &mut constraint.kind,
                definition,
                &sketch_id,
                relation,
                &incidences,
                &emitted_entity_ids,
                &available_parameter_ids,
            )? && constraint.kind.is_stated();
            if !reconciled {
                continue;
            }
            annotate(
                annotations,
                &constraint.id,
                "FeatDefs",
                cadmpeg_core::decode::u64_from_index(offset),
                "section_dimension_constraint",
                Exactness::ByteExact,
            )?;
            admit_constraint_row(ctx, &mut constraints, constraint)?;
        }
        for (constraint, offset) in section_segment_radius_constraints_for_emitted(
            definition,
            &sketch_id,
            &emitted_entity_ids,
            &available_parameter_ids,
        )? {
            annotate(
                annotations,
                &constraint.id,
                "FeatDefs",
                cadmpeg_core::decode::u64_from_index(offset),
                "section_segment_radius_constraint",
                Exactness::ByteExact,
            )?;
            admit_constraint_row(ctx, &mut constraints, constraint)?;
        }
        let equation_constraints = section_equation_axis_distance_constraints_resolved(
            variable_points,
            definition,
            &sketch_id,
        )?
        .into_iter()
        .chain(section_equation_unsigned_distance_constraints(
            variable_points,
            definition,
            &sketch_id,
            losses,
        )?)
        .chain(section_equation_point_on_line_constraints(
            definition, &sketch_id,
        )?)
        .chain(section_equation_same_coordinate_constraints(
            definition, &sketch_id,
        )?)
        .chain(
            section_equation_function_thirty_one_point_coordinate_constraints_resolved(
                variable_points,
                definition,
                &sketch_id,
            )?,
        )
        .chain(
            section_equation_function_forty_two_midpoint_coordinate_constraints_resolved(
                variable_points,
                definition,
                &sketch_id,
            )?,
        )
        .chain(section_equation_function_five_scalar_equality_constraints(
            definition, &sketch_id,
        )?)
        .chain(
            section_equation_function_sixteen_angle_difference_constraints(definition, &sketch_id)?,
        )
        .chain(section_equation_radius_dimension_constraints(
            definition, &sketch_id,
        )?)
        .chain(section_equation_polar_distance_constraints_resolved(
            variable_points,
            definition,
            &sketch_id,
        )?)
        .chain(section_equation_function_six_distance_constraints_resolved(
            variable_points,
            definition,
            &sketch_id,
        )?)
        .chain(section_equation_equal_distance_constraints(
            definition, &sketch_id,
        )?)
        .collect::<Vec<_>>();
        let equation_offsets =
            collect_numeric_set(equation_constraints.iter().map(|(_, offset)| *offset));
        let mut rejected_equation_offsets = BTreeSet::new();
        let mut reconciled_equation_constraints = Vec::new();
        for (mut constraint, offset) in equation_constraints {
            if !constraint_entities_are_emitted(&constraint.kind, &emitted_entity_ids)
                || !reconcile_constraint_parameter_reference(
                    &mut constraint.kind,
                    &available_parameter_ids,
                )
                || !constraint.kind.is_stated()
            {
                rejected_equation_offsets.insert(offset);
                continue;
            }
            reconciled_equation_constraints.push((constraint, offset));
        }
        for (constraint, offset) in reconciled_equation_constraints {
            if rejected_equation_offsets.contains(&offset) {
                continue;
            }
            annotate(
                annotations,
                &constraint.id,
                "FeatDefs",
                cadmpeg_core::decode::u64_from_index(
                    definition.body_position(offset)?.source()?.get(),
                ),
                "section_equation_constraint",
                Exactness::ByteExact,
            )?;
            admit_constraint_row(ctx, &mut constraints, constraint)?;
        }
        let typed_equation_offsets = collect_numeric_set(
            equation_offsets
                .into_iter()
                .filter(|offset| !rejected_equation_offsets.contains(offset)),
        );
        for (constraint, offset) in
            section_equation_native_constraints(definition, &sketch_id, &typed_equation_offsets)?
        {
            annotate(
                annotations,
                &constraint.id,
                "FeatDefs",
                cadmpeg_core::decode::u64_from_index(
                    definition.body_position(offset)?.source()?.get(),
                ),
                "section_native_equation_constraint",
                Exactness::ByteExact,
            )?;
            admit_constraint_row(ctx, &mut constraints, constraint)?;
        }
        for (constraint, offset) in section_skamp_constraints_for_geometry(
            ctx,
            definition,
            &sketch_id,
            Some(&emitted_entity_geometry),
            Some(points),
        )? {
            if !constraint_entities_are_emitted(&constraint.kind, &emitted_entity_ids)
                || !constraint.kind.is_stated()
            {
                continue;
            }
            annotate(
                annotations,
                &constraint.id,
                "FeatDefs",
                cadmpeg_core::decode::u64_from_index(offset),
                "section_solver_constraint",
                Exactness::ByteExact,
            )?;
            admit_constraint_row(ctx, &mut constraints, constraint)?;
        }
        let source_offset = transform.map_or(definition.offset, |transform| transform.offset);
        annotate(
            annotations,
            &sketch_id,
            "FeatDefs",
            cadmpeg_core::decode::u64_from_index(source_offset),
            if transform.is_some() {
                "datum_placed_section"
            } else {
                "unplaced_section"
            },
            Exactness::Derived,
        )?;
        ctx.charge_entities(1, "admit Creo model sketches")?;
        source_carriers.record_resolved_section_radii(
            definition.offset,
            definition.identity.id(),
            radii,
        );
        let length_scale_mm = source_carriers.length_scale_mm();
        source_carriers.admit_section(Section {
            id: sketch_id.clone(),
            frame,
            curves: entities
                .into_iter()
                .map(|entity| SectionCurve::read(entity, length_scale_mm))
                .collect::<Result<_, _>>()?,
            profiles,
            relations: constraints
                .into_iter()
                .map(|constraint| SectionRelation::read(constraint, length_scale_mm))
                .collect::<Result<_, _>>()?,
            native_ref: Some(sketch_native_ref(&sketch_id)),
        });
        if listed_section_feature_id(scan, definition.identity.id()).is_none() {
            let Some(feature_id) = sketch_feature_id(&sketch_id) else {
                continue;
            };
            annotate(
                annotations,
                &feature_id,
                "FeatDefs",
                cadmpeg_core::decode::u64_from_index(source_offset),
                "section_sketch_feature",
                Exactness::Derived,
            )?;
        }
    }
    losses.extend(
        crate::loss::CreoLossCode::SectionSegmentGeometryUnresolved.notes_naming(
            "Decoded section segments of these sketches retain source-native geometry because \
             their exact neutral construction remains unresolved",
            &unresolved_sketches,
        ),
    );
    Ok(coverage)
}

fn emitted_entity_views(
    entities: &[SectionEntity],
) -> (
    std::collections::BTreeSet<cadmpeg_ir::design::ids::SketchEntityId>,
    std::collections::BTreeMap<cadmpeg_ir::design::ids::SketchEntityId, SectionGeometry>,
) {
    let mut ids = BTreeSet::new();
    let mut geometry = BTreeMap::new();
    for entity in entities {
        ids.insert(entity.id.clone());
        geometry.insert(entity.id.clone(), entity.geometry.clone());
    }
    (ids, geometry)
}

fn admit_constraint_row(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    rows: &mut Vec<SectionRelation>,
    constraint: SectionRelation,
) -> Result<(), cadmpeg_core::CodecError> {
    ctx.charge_entities(1, "admit Creo model sketch_constraints")?;
    rows.push(constraint);
    Ok(())
}

fn emit_verhor_constraint(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    output: (&mut AnnotationBuilder, &mut Vec<SectionRelation>),
    emitted_entity_ids: &BTreeSet<SketchEntityId>,
    sketch: &SketchId,
    suffix: &str,
    constraint_definition: SectionRelationKind,
    offset: usize,
) -> Result<(), cadmpeg_core::CodecError> {
    let (annotations, constraints) = output;

    if !constraint_entities_are_emitted(&constraint_definition, emitted_entity_ids) {
        return Ok(());
    }
    let Some(id) = sketch_constraint_id(sketch, format_args!("verhor:{suffix}")) else {
        return Ok(());
    };
    let Some(constraint) = SectionRelation::new(id, constraint_definition, None) else {
        return Ok(());
    };
    annotate(
        annotations,
        &constraint.id,
        "FeatDefs",
        cadmpeg_core::decode::u64_from_index(offset),
        "section_verhor_constraint",
        Exactness::ByteExact,
    )?;
    admit_constraint_row(ctx, constraints, constraint)
}

fn collect_numeric_set<T: Ord>(values: impl IntoIterator<Item = T>) -> BTreeSet<T> {
    let mut result = BTreeSet::new();
    for value in values {
        result.insert(value);
    }
    result
}

#[cfg(test)]
mod tests;

// SPDX-License-Identifier: Apache-2.0
//! Schema, thicken, datum, and sweep-admission feature definitions.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::holes::counterbore::{
    counterbore_axis_placement, counterbore_dimensions, counterbore_directed_placement,
};
use super::super::holes::drilled::body::drilled_hole_from_boundaries;
use super::super::holes::drilled::{
    is_counterbore_hole, simple_drilled_hole_axis_placement, simple_drilled_hole_dimensions,
    simple_drilled_hole_envelope_spans, simple_drilled_hole_placement, simple_drilled_hole_recipe,
};
use super::super::holes::sweep::{
    circular_sweep_geometry, circular_sweep_operation, compact_simple_hole_cylinder_id,
    compact_simple_hole_geometry, extrusion_extent, hole_placement, simple_hole_geometry,
};
use super::super::sketch::equations_coordinate::approximately_equal;
use super::super::sketch_ids::{feature_sketch_record_id, model_sketch_id_with_counts};
use super::super::sweep::extent::{generated_extrusion_travel, GeneratedTravel, SectionPlacement};
use super::super::uniqueness::{
    unique_feature_datum_plane, unique_feature_definition_for_transform,
    unique_feature_section_transform, unique_owned_feature_definition,
};
use super::axes::{model_feature_order, section_profile_ref};
use super::knit::{
    draft_neutral_plane_selection, feature_result_surface_ids_by_feature,
    feature_surface_transitions, fill_operation, merge_operation, thicken_plane_offset,
};
use super::named::{
    extrude_operation, named_or_referenced_operation, reference_named_operation, revolve_operation,
};
use super::outputs::{
    operation_reference_name, schema_operation_kind, section_definition_for_history_feature,
    sweep_output_kind, CommaList,
};
use super::round::{chamfer_constant_distance, round_constant_radius};
use super::selections::{faces_by_id, feature_edge_selection, generated_entity_refs};
use crate::container::ContainerScan;
use crate::decode::analytic::pcurves::NamedSurfaces;
use crate::decode::analytic::planes::{
    placed_plane_surfaces, placed_planes, reconciled_model_plane,
};
use crate::decode::feature_record::FeatureRecord;
use crate::decode::operation::{
    Chamfer, ChamferSize, CoordinateFrame, Edges, Effect, Extrude, Faces, Hole, HoleExtent,
    HoleForm, HolePlacement, Operation, PlaneFrame, Profile, Revolve, Round, Sweep, SweepTravel,
    Thicken,
};
use crate::decode::sketch_transfer::recipe::{
    feature_recipe, feature_recipe_effect, feature_section_sweep_semantics_conflict,
    FeatureSchemaClasses,
};
use crate::decode::source_carriers::PriorBody;
use crate::feature::dimensions::{chamfer_size, ChamferDimensionSize};
use crate::feature::schema::SchemaClass;
use crate::vecmath::{local_system_lanes, normalize};
use cadmpeg_core::decode::exactly_one;
use cadmpeg_core::text::is_decimal_digits;
use cadmpeg_ir::design::options::BodyForm;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, NonzeroVector3};
use cadmpeg_ir::scalar::{InteriorAngle, Length, NonZeroLength, PositiveLength, PositiveReal};
use std::collections::BTreeMap;

pub(super) fn thicken_operation(
    scan: &ContainerScan,
    ir: &CadIr,
    feature_id: u32,
) -> Result<Operation, cadmpeg_core::CodecError> {
    let transitions = feature_surface_transitions(
        feature_id,
        &scan.features.entity_tables,
        &scan.surfaces.rows,
    );
    let faces = if let Some(transitions) = transitions.as_ref() {
        let mut source_ids = Vec::new();
        source_ids.extend(transitions.iter().map(|(source_id, _)| *source_id));
        let available_features = model_feature_order(scan)?;
        let result_surface_ids = feature_result_surface_ids_by_feature(
            &scan.features.entity_tables,
            &scan.surfaces.rows,
        );
        let native = format!(
            "creo:allfeatur:thicken_source_surfaces#{feature_id}:{}",
            CommaList(&source_ids)
        );
        if let Some(faces) = generated_entity_refs(
            scan,
            cadmpeg_ir::design::names::NameKind::Surface,
            feature_id,
            &source_ids,
            &available_features,
            &result_surface_ids,
        )? {
            Faces::generated(faces, native)
        } else {
            let mut faces = Vec::new();
            for surface_id in &source_ids {
                let text = format!("creo:visibgeom:face#{surface_id}");
                let face = FaceId::mint(text).map_err(cadmpeg_core::CodecError::malformed)?;
                faces.push(face);
            }
            if faces.iter().all(|face| {
                ir.geometry
                    .faces
                    .iter()
                    .any(|candidate| candidate.id == *face)
            }) {
                Faces::Current {
                    entities: faces,
                    native,
                }
            } else {
                faces_by_id(scan, feature_id, &source_ids, native)
            }
        }
    } else {
        Faces::Unread
    };
    let offset = match transitions.as_deref() {
        Some(transitions) => {
            thicken_plane_offset(transitions, &placed_planes(scan)?, &scan.surfaces.rows)
        }
        None => None,
    };
    Ok(Operation::Thicken(Thicken { faces, offset }))
}

fn hole_face_selection(
    scan: &ContainerScan,
    ir: &CadIr,
    feature_id: u32,
    surface_id: u32,
    result_surface_ids: &BTreeMap<u32, Vec<u32>>,
    feature_order: &BTreeMap<cadmpeg_ir::design::ids::FeatureId, usize>,
) -> Result<Faces, cadmpeg_core::CodecError> {
    let native = format!("creo:visibgeom:surface#{surface_id}");
    let candidate_id = format!("creo:visibgeom:face#{surface_id}");
    let resolved = ir
        .geometry
        .faces
        .iter()
        .any(|candidate| candidate.id.as_str() == candidate_id);
    if resolved {
        let face =
            FaceId::mint(candidate_id.clone()).map_err(cadmpeg_core::CodecError::malformed)?;
        drop(candidate_id);
        let faces = vec![face];
        return Ok(Faces::Current {
            entities: faces,
            native,
        });
    }
    drop(candidate_id);
    if crate::surface::unique_surface_row(&scan.surfaces.rows, surface_id)
        .is_some_and(|row| row.feature_id == feature_id)
    {
        return Ok(Faces::Native(native));
    }
    if let Some(faces) = generated_entity_refs(
        scan,
        cadmpeg_ir::design::names::NameKind::Surface,
        feature_id,
        &[surface_id],
        feature_order,
        result_surface_ids,
    )? {
        return Ok(Faces::generated(faces, native));
    }
    Ok(Faces::Native(native))
}

pub(super) fn linear_extrusion_extent_and_direction(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
) -> Result<Option<(SweepTravel, bool)>, cadmpeg_core::CodecError> {
    let mut transforms = scan
        .features
        .section_transforms
        .iter()
        .filter(|transform| transform.feature_id == Some(feature_id));
    let (placement, definition) = match (transforms.next(), transforms.next()) {
        (Some(transform), None) => (
            SectionPlacement::Placed(transform),
            unique_feature_definition_for_transform(&scan.features.definitions, transform),
        ),
        (None, _) => (
            SectionPlacement::Unplaced,
            unique_owned_feature_definition(&scan.features.definitions, feature_id),
        ),
        (Some(_), Some(_)) => (SectionPlacement::Ambiguous, None),
    };
    let travel =
        generated_extrusion_travel(scan, ir, source_carriers, feature_id, definition, placement)?;
    Ok(travel.and_then(|travel| match travel {
        GeneratedTravel::Interval { span, normal } => extrusion_extent(span, normal)
            .map(|(extent, direction)| ((Some(extent), direction), span.meets_section())),
        GeneratedTravel::Extent {
            extent,
            direction,
            from_section,
        } => Some(((Some(extent), direction), from_section)),
        GeneratedTravel::Direction(direction) => Some(((None, direction), false)),
    }))
}

fn section_datum_frame(
    features: &crate::container::FeatureScan,
    feature_id: u32,
) -> Option<PlaneFrame> {
    let owner_id = feature_id.checked_sub(1)?;
    let plane_id = feature_id.checked_add(1)?;
    let mut operations = features.operations.iter().collect::<Vec<_>>();
    operations.sort_by_key(|operation| operation.offset);
    exactly_one(operations.windows(2).filter(|pair| {
        pair[0].feature_id == owner_id
            && pair[0].offset < pair[1].offset
            && pair[0].recipe.resolved().is_some()
            && pair[1].feature_id == feature_id
            && pair[1].recipe.resolved().is_none()
    }))?;
    let definition = exactly_one(features.definitions.iter().filter(|definition| {
        definition
            .section_3d
            .as_ref()
            .is_some_and(|section| section.sketch_plane_entity_id == Some(plane_id))
    }))?;
    if definition.identity.owner_feature_id() != Some(owner_id) {
        return None;
    }
    let table = exactly_one(
        features
            .entity_tables
            .iter()
            .filter(|table| table.feature_id == feature_id),
    )?;
    if table.table_class_id != 29
        || table.entries.len() != 1
        || table.entries[0].entity_id != plane_id
    {
        return None;
    }
    let section = definition.section_3d.as_ref()?;
    let transform = unique_feature_section_transform(
        &features.section_transforms,
        definition.identity.id(),
        section.offset,
    )?;
    PlaneFrame::new(
        Point3::from(transform.origin()),
        transform.normal_vector(),
        transform.u_axis_vector(),
    )
}

pub(in super::super) fn schema_operation(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    schema_class: Option<SchemaClass>,
    kind: &str,
) -> Result<Operation, cadmpeg_core::CodecError> {
    if numbered_feature_name_has_family(kind, "Fill") {
        return Ok(fill_operation(scan, source_carriers, feature_id));
    }
    if numbered_feature_name_has_family(kind, "Thicken") {
        return thicken_operation(scan, ir, feature_id);
    }
    if numbered_feature_name_has_family(kind, "Merge") {
        return merge_operation(scan, feature_id);
    }
    if let Some(definition) = reference_named_operation(kind) {
        return Ok(definition);
    }
    if schema_class == Some(SchemaClass::Shell) {
        let thickness =
            crate::feature::dimensions::shell_thickness(&scan.features.dimensions, feature_id)
                .and_then(|value| PositiveLength::new(value.get()));
        let side = super::shell::wall_side(scan, feature_id, ir, source_carriers, thickness);
        let (removed, removed_from_reference) = super::shell::removed_faces(scan, feature_id)?;
        return Ok(Operation::Shell {
            removed,
            removed_from_reference,
            thickness,
            side,
        });
    }
    if schema_class == Some(SchemaClass::Section) {
        let definition = match section_definition_for_history_feature(scan, feature_id) {
            Some(definition) => match definition.section_3d.as_ref() {
                Some(section)
                    if unique_feature_section_transform(
                        &scan.features.section_transforms,
                        definition.identity.id(),
                        section.offset,
                    )
                    .is_some() =>
                {
                    Some(definition)
                }
                _ => None,
            },
            None => None,
        };
        let sketch = match definition {
            Some(definition) => {
                model_sketch_id_with_counts(source_carriers.definition_counts(scan), definition)
                    .filter(|sketch| source_carriers.section(sketch).is_some())
            }
            None => None,
        };
        return Ok(Operation::Sketch(sketch));
    }
    if schema_class == Some(SchemaClass::Hole) {
        let counterbore = is_counterbore_hole(
            feature_id,
            &scan.features.entity_tables,
            &scan.surfaces.rows,
        );
        let stepped_dimensions = if counterbore {
            counterbore_dimensions(scan, ir, source_carriers, feature_id)
        } else {
            None
        };
        let stepped_directed = if counterbore {
            counterbore_directed_placement(scan, ir, source_carriers, feature_id)?
        } else {
            None
        };
        let stepped_axis = if counterbore && stepped_directed.is_none() {
            counterbore_axis_placement(scan, ir, source_carriers, feature_id)
        } else {
            None
        };
        let drilled_recipe = simple_drilled_hole_recipe(
            feature_id,
            &scan.features.entity_tables,
            &scan.surfaces.rows,
        );
        let drilled_dimensions = drilled_recipe.and_then(|recipe| {
            simple_drilled_hole_dimensions(
                scan,
                recipe.table,
                simple_drilled_hole_envelope_spans(scan, recipe.table),
                recipe.dimension_family,
            )
        });
        let placed_drilled_recipe = drilled_recipe.filter(|recipe| {
            recipe.table.surface_ids_iter().all(|surface_id| {
                matches!(
                    source_carriers.visible_face_surface(ir, surface_id),
                    Some(SurfaceGeometry::Solved(
                        SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_)
                    ))
                )
            })
        });
        let drilled_placement = placed_drilled_recipe.zip(drilled_dimensions).and_then(
            |(recipe, (diameter, _, depth))| {
                simple_drilled_hole_placement(scan, recipe.table, diameter, depth)
            },
        );
        let placement = hole_placement(scan, feature_id);
        let compact_cylinder_id = compact_simple_hole_cylinder_id(
            feature_id,
            &scan.features.entity_tables,
            &scan.surfaces.rows,
        );
        let mut solved = simple_hole_geometry(scan, feature_id);
        let direction_from_axis = solved.is_none();
        if direction_from_axis {
            solved = compact_simple_hole_geometry(scan, feature_id);
        }
        let direction_from_axis = direction_from_axis && solved.is_some();
        let simple_form = solved.is_some() || compact_cylinder_id.is_some();
        let boundary_drilled = if drilled_dimensions.is_none()
            && drilled_placement.is_none()
            && !simple_form
            && !counterbore
        {
            placed_drilled_recipe
                .map(|recipe| {
                    drilled_hole_from_boundaries(
                        scan,
                        ir,
                        source_carriers,
                        feature_id,
                        recipe.table,
                    )
                })
                .transpose()?
                .flatten()
        } else {
            None
        };
        let drilled_dimensions = drilled_dimensions
            .or_else(|| boundary_drilled.map(|hole| (hole.diameter, hole.point_angle, hole.depth)));
        let drilled_placement = drilled_placement
            .or_else(|| boundary_drilled.map(|hole| (hole.position, hole.direction)));
        let result_surface_ids = feature_result_surface_ids_by_feature(
            &scan.features.entity_tables,
            &scan.surfaces.rows,
        );
        let available_features = model_feature_order(scan)?;
        let face_selection = |surface_id| {
            hole_face_selection(
                scan,
                ir,
                feature_id,
                surface_id,
                &result_surface_ids,
                &available_features,
            )
        };
        let (entry, position, direction, diameter, depth, flat_bottom) = solved.map_or_else(
            || {
                stepped_directed.map_or_else(
                    || {
                        placement.map_or_else(
                            || {
                                drilled_placement.map_or(
                                    (None, None, None, None, None, false),
                                    |(position, direction)| {
                                        (
                                            boundary_drilled
                                                .map(|hole| face_selection(hole.entry_face)),
                                            FinitePoint3::new(position),
                                            NonzeroVector3::new(direction),
                                            None,
                                            None,
                                            false,
                                        )
                                    },
                                )
                            },
                            |(entry_surface_id, direction, extent)| {
                                let (position, direction) = drilled_placement.map_or(
                                    (None, Vector3::from(direction)),
                                    |(position, direction)| {
                                        (FinitePoint3::new(position), direction)
                                    },
                                );
                                (
                                    Some(face_selection(entry_surface_id)),
                                    position,
                                    NonzeroVector3::new(direction),
                                    None,
                                    Some(extent),
                                    false,
                                )
                            },
                        )
                    },
                    |crate::decode::holes::counterbore::CounterborePlacement {
                         face: entry_surface_id,
                         position,
                         direction,
                         extent,
                     }| {
                        (
                            entry_surface_id.map(face_selection),
                            FinitePoint3::new(position),
                            NonzeroVector3::new(direction),
                            None,
                            Some(extent),
                            false,
                        )
                    },
                )
            },
            |hole| {
                (
                    hole.entry_surface_id.map(face_selection),
                    Some(hole.geometry.origin()),
                    Some(NonzeroVector3::from(*hole.geometry.frame().axis())),
                    Length::new(2.0 * hole.geometry.radius().get()),
                    Some(hole.extent),
                    true,
                )
            },
        );
        let entry = entry.transpose()?;
        let drilled_dimensions =
            drilled_dimensions.filter(|(drilled_diameter, _, drilled_depth)| {
                !simple_form
                    && !counterbore
                    && stepped_dimensions.is_none()
                    && diameter.as_ref().is_none_or(|diameter| {
                        approximately_equal(diameter.get(), *drilled_diameter)
                    })
                    && depth.as_ref().is_none_or(|depth: &NonZeroLength| {
                        approximately_equal(depth.get(), *drilled_depth)
                    })
            });
        let drilled_axis = if drilled_placement.is_none() {
            if let Some((recipe, (diameter, _, _))) = placed_drilled_recipe.zip(drilled_dimensions)
            {
                simple_drilled_hole_axis_placement(scan, recipe.table, diameter)
            } else {
                None
            }
        } else {
            None
        };
        let placements = position
            .zip(direction)
            .map(|(position, direction)| HolePlacement::Directed {
                position,
                direction,
            })
            .into_iter()
            .chain(stepped_axis)
            .chain(drilled_axis)
            .collect();
        let form = match (
            drilled_dimensions,
            simple_form,
            counterbore,
            stepped_dimensions,
        ) {
            (Some((_, point_angle, _)), false, false, None) => InteriorAngle::new(point_angle)
                .map_or(HoleForm::Unread, |point_angle| HoleForm::Drilled {
                    point_angle,
                }),
            (None, true, false, None) => HoleForm::Simple,
            (_, _, true, dimensions) => HoleForm::Counterbore {
                diameter: dimensions.and_then(|(_, diameter, _)| PositiveLength::new(diameter)),
                depth: dimensions.and_then(|(_, _, depth)| PositiveLength::new(depth)),
            },
            (_, _, false, _) => HoleForm::Unread,
        };
        let diameter = diameter
            .or_else(|| drilled_dimensions.and_then(|(diameter, _, _)| Length::new(diameter)))
            .or_else(|| stepped_dimensions.and_then(|(diameter, _, _)| Length::new(diameter)))
            .and_then(|diameter| PositiveLength::try_from(diameter).ok());
        let mut hole_rows = scan
            .features
            .rows
            .iter()
            .filter(|row| {
                row.feature_id == feature_id && row.root_schema_class == Some(SchemaClass::Hole)
            })
            .peekable();
        let extent = if hole_rows.peek().is_some()
            && hole_rows.all(crate::feature::rows::FeatureRow::hole_through_all)
        {
            HoleExtent::ThroughAll
        } else if (depth.is_some() && drilled_dimensions.is_none())
            || (drilled_dimensions.is_some() && boundary_drilled.is_some())
        {
            HoleExtent::Measured
        } else {
            HoleExtent::Stored
        };
        let mut hole = crate::decode::holes::stored::with_stored_placement(
            scan,
            source_carriers,
            feature_id,
            Hole {
                entry,
                placements,
                direction_from_axis,
                form,
                diameter,
                depth: depth.or_else(|| {
                    drilled_dimensions.and_then(|(_, _, depth)| NonZeroLength::new(depth))
                }),
                extent,
                flat_bottom,
            },
        );
        if counterbore && hole.extent != HoleExtent::ThroughAll {
            if let Some(length) = hole.depth.and_then(|measured| {
                crate::decode::holes::counterbore::section::length(scan, feature_id, measured)
            }) {
                hole.depth = Some(length);
                hole.extent = HoleExtent::SectionLength;
            }
        }
        return Ok(Operation::Hole(hole));
    }
    if schema_class == Some(SchemaClass::Round) {
        return Ok(Operation::Round(Round {
            edges: feature_edge_selection(scan, ir, feature_id, schema_class)?
                .unwrap_or(Edges::Unread),
            radius: round_constant_radius(ctx, scan, ir, source_carriers, feature_id)?
                .and_then(PositiveLength::new),
        }));
    }
    if schema_class == Some(SchemaClass::Chamfer) {
        let length = |value: PositiveReal| PositiveLength::new(value.get());
        let size = match chamfer_size(&scan.features.dimensions, feature_id) {
            ChamferDimensionSize::Constant(distance) => length(distance).map(ChamferSize::Distance),
            ChamferDimensionSize::Distances(first, second) => length(first)
                .zip(length(second))
                .map(|(first, second)| ChamferSize::Distances(first, second)),
            ChamferDimensionSize::DistanceAngle(distance, angle) => length(distance)
                .zip(InteriorAngle::new(angle.get().to_radians()))
                .map(|(distance, angle)| ChamferSize::DistanceAngle(distance, angle)),
            ChamferDimensionSize::Ambiguous => None,
            ChamferDimensionSize::NotPresent => {
                chamfer_constant_distance(scan, ir, source_carriers, feature_id)?
                    .and_then(PositiveLength::new)
                    .map(ChamferSize::Distance)
            }
        };
        return Ok(Operation::Chamfer(Chamfer {
            edges: feature_edge_selection(scan, ir, feature_id, schema_class)?
                .unwrap_or(Edges::Unread),
            size,
            reference: Faces::Unread,
        }));
    }
    if schema_class == Some(SchemaClass::Draft) {
        return Ok(Operation::Draft {
            neutral: draft_neutral_plane_selection(scan, feature_id),
        });
    }
    let recipe = feature_recipe(scan, feature_id);
    if recipe.is_none() {
        if let Some(sweep) =
            super::path_sweep::operation(scan, source_carriers, feature_id, schema_class)?
        {
            return Ok(sweep);
        }
    }
    let generic_sweep_without_recipe = matches!(kind, "Protrusion" | "Cut") && recipe.is_none();
    if schema_class == Some(SchemaClass::Protrusion)
        && !generic_sweep_without_recipe
        && !feature_section_sweep_semantics_conflict(scan, feature_id)
        && section_sweep_allows_linear_extrusion(schema_class, recipe)
    {
        if let Some(sweep) = circular_sweep_geometry(scan, feature_id) {
            let definition =
                unique_owned_feature_definition(&scan.features.definitions, feature_id).filter(
                    |definition| {
                        sweep
                            .section_definition_id
                            .is_none_or(|definition_id| definition_id == definition.identity.id())
                    },
                );
            let profile = match definition {
                Some(definition) => section_profile_ref(
                    source_carriers,
                    feature_sketch_record_id(source_carriers.definition_counts(scan), definition),
                ),
                None => Profile::Unread,
            };
            let output_kind = sweep_output_kind(scan, ir, "extrusion", feature_id);
            return Ok(circular_sweep_operation(
                profile,
                &sweep,
                sweep_effect(
                    scan,
                    source_carriers,
                    feature_id,
                    kind,
                    output_kind.is_some(),
                )?,
                output_kind,
            ));
        }
    }
    if recipe == Some(crate::feature::operations::FeatureRecipeKind::Revolve) {
        let output_kind = sweep_output_kind(scan, ir, "revolution", feature_id);
        let effect = sweep_effect(
            scan,
            source_carriers,
            feature_id,
            kind,
            output_kind.is_some(),
        )?;
        return revolve_operation(ctx, scan, ir, source_carriers, feature_id, effect);
    }
    if (!generic_sweep_without_recipe
        && !feature_section_sweep_semantics_conflict(scan, feature_id)
        && section_sweep_allows_linear_extrusion(schema_class, recipe))
        || feature_is_sheet_extrusion(scan, feature_id)
    {
        let output_kind = sweep_output_kind(scan, ir, "extrusion", feature_id);
        let effect = sweep_effect(
            scan,
            source_carriers,
            feature_id,
            kind,
            output_kind.is_some(),
        )?;
        return extrude_operation(scan, ir, source_carriers, feature_id, effect);
    }
    if schema_class == Some(SchemaClass::DatumPlane) {
        if let Some(datum) = unique_feature_datum_plane(&scan.planes.datums, feature_id) {
            return Ok(datum_plane_operation(datum));
        }
        if let Some(frame) = section_datum_frame(&scan.features, feature_id) {
            return Ok(Operation::DatumPlane(Some(frame)));
        }
        if scan
            .planes
            .datums
            .iter()
            .any(|datum| datum.feature_id == feature_id)
        {
            return Ok(Operation::DatumPlane(None));
        }
        let mut plane_ids = scan
            .surfaces
            .rows
            .iter()
            .filter(|row| {
                row.feature_id == feature_id && row.kind == crate::surface::SurfaceKind::Plane
            })
            .map(|row| row.id);
        if let Some(surface_id) = plane_ids.next() {
            if plane_ids.any(|id| id != surface_id)
                || crate::surface::unique_surface_row(&scan.surfaces.rows, surface_id).is_none()
            {
                return Ok(Operation::DatumPlane(None));
            }
            if let Some(definition) =
                reconciled_datum_plane_operation(scan, ir, source_carriers, surface_id)?
            {
                return Ok(definition);
            }
            return Ok(Operation::DatumPlane(None));
        }
        if scan.surfaces.nonvisible_rows.iter().any(|row| {
            row.feature_id == feature_id && row.kind == crate::surface::SurfaceKind::Plane
        }) {
            return Ok(Operation::DatumPlane(nonvisible_datum_plane_frame(
                ctx,
                scan,
                source_carriers,
                feature_id,
            )?));
        }
        if let Some(definition) = exactly_one(
            scan.features
                .definitions
                .iter()
                .filter(|definition| definition.identity.owner_feature_id() == Some(feature_id)),
        ) {
            if let Some(values) = crate::placement::unique_complete_local_system(definition) {
                let [raw_u_axis, _, raw_normal, origin] = local_system_lanes(values.get());
                if let (Some(normal), Some(u_axis)) = (normalize(raw_normal), normalize(raw_u_axis))
                {
                    if let Some(frame) = PlaneFrame::new(
                        Point3::from(origin),
                        Vector3::from(normal),
                        Vector3::from(u_axis),
                    ) {
                        return Ok(Operation::DatumPlane(Some(frame)));
                    }
                }
            }
        }
        return Ok(Operation::DatumPlane(nonvisible_datum_plane_frame(
            ctx,
            scan,
            source_carriers,
            feature_id,
        )?));
    }
    if schema_class == Some(SchemaClass::SurfaceMerge) {
        return merge_operation(scan, feature_id);
    }
    if schema_class == Some(SchemaClass::CoordinateSystem) && kind == "PRT_CSYS_DEF" {
        if let Some(definition) = exactly_one(
            scan.features
                .definitions
                .iter()
                .filter(|definition| definition.identity.owner_feature_id() == Some(feature_id)),
        ) {
            if let Some(values) = crate::placement::unique_complete_local_system(definition) {
                let [raw_x, raw_y, raw_z, origin] = local_system_lanes(values.get());
                let x_axis = normalize(raw_x);
                let y_axis = normalize(raw_y);
                let z_axis = normalize(raw_z);
                if let (Some(x_axis), Some(y_axis), Some(z_axis)) = (x_axis, y_axis, z_axis) {
                    if let Some(frame) = CoordinateFrame::new(
                        Point3::from(origin),
                        Vector3::from(x_axis),
                        Vector3::from(y_axis),
                        Vector3::from(z_axis),
                    ) {
                        return Ok(Operation::CoordinateSystem(Some(frame)));
                    }
                }
            }
        }
        return Ok(Operation::CoordinateSystem(None));
    }
    if numbered_feature_name_has_family(kind, "Extrude")
        && !feature_is_sheet_extrusion(scan, feature_id)
    {
        let output_kind = sweep_output_kind(scan, ir, "extrusion", feature_id);
        let effect = sweep_effect(
            scan,
            source_carriers,
            feature_id,
            kind,
            output_kind.is_some(),
        )?;
        return extrude_operation(scan, ir, source_carriers, feature_id, effect);
    }
    if let Some(flange) = super::flange::flange_operation(scan, feature_id) {
        return Ok(flange);
    }
    if schema_class == Some(SchemaClass::Surface) {
        if let Some(wall) = super::wall::wall_operation(scan, source_carriers, feature_id) {
            return Ok(wall);
        }
    }
    if schema_class == Some(SchemaClass::Surface)
        && class_942_boundary_surface_entity_graph(
            feature_id,
            &scan.features.entity_tables,
            &scan.surfaces.rows,
        )
    {
        return Ok(Operation::BoundaryBlend);
    }
    if schema_class.and_then(schema_operation_kind).is_none() {
        if let Some(definition) =
            named_or_referenced_operation(ctx, scan, ir, source_carriers, feature_id, kind)?
        {
            return Ok(definition);
        }
        if let Some(definition) =
            unbounded_feature_plane_operation(scan, ir, source_carriers, feature_id)?
        {
            return Ok(definition);
        }
    }
    if let Some(operation) = schema_class.and_then(|class| {
        super::class_steps::operation(scan, ir, source_carriers, feature_id, class.code())
    }) {
        return Ok(operation);
    }
    Ok(Operation::Native {
        kind: kind.to_owned(),
    })
}

fn nonvisible_datum_plane_frame(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
) -> Result<Option<PlaneFrame>, cadmpeg_core::CodecError> {
    let Some(row) = exactly_one(scan.surfaces.nonvisible_rows.iter().filter(|row| {
        row.feature_id == feature_id && row.kind == crate::surface::SurfaceKind::Plane
    })) else {
        return Ok(None);
    };
    if crate::surface::unique_surface_row(&scan.surfaces.nonvisible_rows, row.id) != Some(row) {
        return Ok(None);
    }
    let prototype = source_carriers.nonvisible_plane_frame(ctx, scan, row.id)?;
    let stored = exactly_one(
        scan.planes
            .nonvisible_frames
            .iter()
            .filter(|plane| plane.row == *row),
    );
    let frame = stored.map(|plane| {
        (
            plane.frame.origin(),
            plane.frame.axis(),
            plane.frame.ref_direction(),
        )
    });
    if let (Some(frame), Some(prototype)) = (frame, prototype) {
        if !super::super::surfaces::prototypes::frame_places_plane(prototype, frame.0, frame.1) {
            return Ok(None);
        }
    }
    Ok(frame.and_then(|(origin, normal, reference)| {
        PlaneFrame::new(
            Point3::from(origin),
            Vector3::from(normal),
            Vector3::from(reference),
        )
    }))
}

pub(in super::super) fn datum_plane_operation(
    record: &crate::datum::DatumPlaneRecord,
) -> Operation {
    if let Some(frame) = record.stored_frame() {
        return Operation::DatumPlane(PlaneFrame::new(
            Point3::from(frame.origin()),
            Vector3::from(frame.axis()),
            Vector3::from(frame.ref_direction()),
        ));
    }
    let datum = record.plane();
    let normal = datum.normal();
    Operation::DatumPlane(PlaneFrame::new(
        Point3::new(
            normal[0] * datum.offset(),
            normal[1] * datum.offset(),
            normal[2] * datum.offset(),
        ),
        Vector3::from(normal),
        cadmpeg_ir::scalar::reference::derive_reference_direction(Vector3::from(normal)),
    ))
}

fn reconciled_datum_plane_operation(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    surface_id: u32,
) -> Result<Option<Operation>, cadmpeg_core::CodecError> {
    let local_planes = placed_planes(scan)?;
    let Some(plane) = reconciled_model_plane(&local_planes, ir, source_carriers, surface_id) else {
        return Ok(None);
    };
    let normal = Vector3::from(plane.normal);
    let local_surfaces = placed_plane_surfaces(scan)?;
    let u_axis = local_surfaces
        .get(&surface_id)
        .map(|surface| Vector3::from(surface.u_axis))
        .or_else(|| {
            match source_carriers
                .visible_surface(ir, surface_id)
                .and_then(NamedSurfaces::unique)?
            {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) => {
                    let u_axis = plane_surface.frame().reference().as_raw();
                    Some(*u_axis)
                }
                _ => None,
            }
        })
        .unwrap_or_else(|| cadmpeg_ir::scalar::reference::derive_reference_direction(normal));
    Ok(Some(Operation::DatumPlane(PlaneFrame::new(
        Point3::from(plane.origin),
        normal,
        u_axis,
    ))))
}

pub(in super::super) fn unbounded_feature_plane_operation(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
) -> Result<Option<Operation>, cadmpeg_core::CodecError> {
    let Some(row) = exactly_one(scan.surfaces.rows.iter().filter(|row| {
        row.feature_id == feature_id && row.kind == crate::surface::SurfaceKind::Plane
    })) else {
        return Ok(None);
    };
    if !(row.boundary_type == crate::surface::BoundaryType::Code01
        && row.next_surface == 0
        && crate::surface::unique_surface_row(&scan.surfaces.rows, row.id) == Some(row))
    {
        return Ok(None);
    }
    reconciled_datum_plane_operation(scan, ir, source_carriers, row.id)
}

pub(in super::super) fn numbered_feature_name_has_family(name: &str, family: &str) -> bool {
    name.strip_prefix(family)
        .and_then(|suffix| suffix.strip_prefix(' '))
        .is_some_and(is_decimal_digits)
}

pub(in super::super) fn section_sweep_allows_linear_extrusion(
    schema_class: Option<SchemaClass>,
    recipe: Option<crate::feature::operations::FeatureRecipeKind>,
) -> bool {
    recipe == Some(crate::feature::operations::FeatureRecipeKind::Extrude)
        || (matches!(
            schema_class,
            Some(SchemaClass::Cut | SchemaClass::Protrusion)
        ) && recipe != Some(crate::feature::operations::FeatureRecipeKind::Revolve))
}

pub(in super::super) fn feature_is_sheet_extrusion(scan: &ContainerScan, feature_id: u32) -> bool {
    feature_is_sheet_extrusion_with(scan, &FeatureSchemaClasses::new(scan), feature_id)
}

pub(in super::super) fn feature_is_sheet_extrusion_with(
    scan: &ContainerScan,
    schema_classes: &FeatureSchemaClasses,
    feature_id: u32,
) -> bool {
    schema_classes.get(feature_id) == Some(SchemaClass::Surface)
        && operation_reference_name(scan, feature_id)
            .and_then(|name| std::str::from_utf8(name).ok())
            .is_some_and(|name| numbered_feature_name_has_family(name, "Extrude"))
}

pub(in super::super) fn feature_allows_linear_extrusion_with(
    scan: &ContainerScan,
    schema_classes: &FeatureSchemaClasses,
    feature_id: u32,
) -> bool {
    (!feature_section_sweep_semantics_conflict(scan, feature_id)
        && schema_classes.get(feature_id).is_some_and(|schema_class| {
            section_sweep_allows_linear_extrusion(
                Some(schema_class),
                feature_recipe(scan, feature_id),
            )
        }))
        || feature_is_sheet_extrusion_with(scan, schema_classes, feature_id)
}

#[cfg(test)]
pub(in super::super) fn feature_allows_additive_linear_extrusion(
    scan: &ContainerScan,
    feature_id: u32,
) -> bool {
    feature_allows_additive_linear_extrusion_with(
        scan,
        &FeatureSchemaClasses::new(scan),
        feature_id,
    )
}

pub(in super::super) fn feature_allows_additive_linear_extrusion_with(
    scan: &ContainerScan,
    schema_classes: &FeatureSchemaClasses,
    feature_id: u32,
) -> bool {
    !feature_section_sweep_semantics_conflict(scan, feature_id)
        && schema_classes.get(feature_id) == Some(SchemaClass::Protrusion)
        && section_sweep_allows_linear_extrusion(
            Some(SchemaClass::Protrusion),
            feature_recipe(scan, feature_id),
        )
        && feature_recipe_effect(scan, feature_id).is_none_or(|effect| {
            effect == crate::feature::operations::FeatureRecipeEffect::Protrude
        })
}

/// Whether a feature with a stored place can have made a body. A stored-geometry record has no
/// stored place; `SourceUnitCarriers::prior_body` weighs it.
pub(in super::super) fn preceding_features_establish_body(features: &[FeatureRecord]) -> bool {
    use cadmpeg_core::body_count::{no_body_before, BodyEffect};

    !no_body_before(features.iter().map(|feature| {
        match &feature.operation {
            Operation::Extrude(extrude)
                if feature.class == Some(SchemaClass::Surface)
                    && match &extrude.solid {
                        Some(form) => *form == BodyForm::Sheet,
                        None => feature.outputs.is_empty(),
                    } =>
            {
                BodyEffect::None
            }
            Operation::Extrude(Extrude {
                effect: Effect::NewBody,
                ..
            })
            | Operation::Revolve(Revolve {
                effect: Effect::NewBody,
                ..
            })
            | Operation::Sweep(Sweep {
                effect: Effect::NewBody,
                ..
            }) => BodyEffect::Unknown,
            Operation::StoredGeometry => BodyEffect::None,
            _ if feature
                .class
                .is_some_and(SchemaClass::is_reference_geometry) =>
            {
                BodyEffect::None
            }
            Operation::Extrude(Extrude {
                effect: Effect::Unread,
                ..
            })
            | Operation::Revolve(Revolve {
                effect: Effect::Unread,
                ..
            }) if feature.class != Some(SchemaClass::Cut) => BodyEffect::Unknown,
            Operation::Native { .. }
            | Operation::Thicken(_)
            | Operation::Wall { .. }
            | Operation::ClassStep(super::class_steps::ClassStep::Import { .. }) => {
                BodyEffect::Unknown
            }
            _ if !feature.outputs.is_empty() => BodyEffect::Unknown,
            _ => BodyEffect::None,
        }
    }))
}

/// The Boolean effect of a section sweep, from its recipe and the features before it.
pub(super) fn sweep_effect(
    scan: &ContainerScan,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    kind: &str,
    has_evaluated_body: bool,
) -> Result<Effect, cadmpeg_core::CodecError> {
    let recipe_effect = feature_recipe_effect(scan, feature_id);
    let effect_after = |prior_body| {
        section_sweep_boolean_operation(recipe_effect, kind, has_evaluated_body, prior_body)
    };
    let prior = source_carriers.prior_body(feature_id);
    let effect = effect_after(prior == PriorBody::Present);
    if prior == PriorBody::AssumedAbsent && effect != effect_after(true) {
        let feature = crate::identity::compose_checked::<cadmpeg_ir::design::ids::FeatureId>(
            &crate::identity::MODEL_FEATURE,
            feature_id,
        )?;
        source_carriers.push_loss(
            crate::loss::CreoLossCode::FeatureFirstBodyAssumed
                .note(format!(
                    "Sweep feature {feature_id} is read as the first body; features that only their \
                     geometry names have no stored place, and are assumed to follow it because their \
                     identifiers are greater"
                ))
                .with_entity(feature.as_str()),
        );
    }
    Ok(effect)
}

fn section_sweep_boolean_operation(
    recipe_effect: Option<crate::feature::operations::FeatureRecipeEffect>,
    kind: &str,
    has_evaluated_body: bool,
    prior_body: bool,
) -> Effect {
    match recipe_effect {
        Some(crate::feature::operations::FeatureRecipeEffect::Protrude) if prior_body => {
            Effect::Join
        }
        Some(crate::feature::operations::FeatureRecipeEffect::Protrude) => Effect::NewBody,
        Some(crate::feature::operations::FeatureRecipeEffect::Cut) => Effect::Cut,
        None if kind == "Protrusion" && prior_body => Effect::Join,
        None if kind == "Protrusion" => Effect::NewBody,
        None if kind == "Cut" => Effect::Cut,
        None if has_evaluated_body => Effect::NewBody,
        _ => Effect::Unread,
    }
}

pub(in super::super) fn class_942_boundary_surface_entity_graph(
    feature_id: u32,
    tables: &[crate::feature::entity::FeatureEntityTable],
    surface_rows: &[crate::surface::SurfaceRow],
) -> bool {
    let generated_surfaces = surface_rows
        .iter()
        .filter(|row| row.feature_id == feature_id);
    let Some(surface) = cadmpeg_core::decode::exactly_one(generated_surfaces) else {
        return false;
    };
    if !matches!(surface.kind, crate::surface::SurfaceKind::Extrusion(_)) {
        return false;
    }
    let unique_table = |class_id| {
        let matches = tables
            .iter()
            .filter(|table| table.feature_id == feature_id && table.table_class_id == class_id);
        cadmpeg_core::decode::exactly_one(matches)
    };
    let Some(generated) = unique_table(29) else {
        return false;
    };
    let Some(topology) = unique_table(94) else {
        return false;
    };
    let Some(owner) = unique_table(67) else {
        return false;
    };
    let Some(output) = unique_table(100) else {
        return false;
    };
    let [owner_entry] = owner.entries.as_slice() else {
        return false;
    };
    matches!(
        generated.entries.as_slice(),
        [entry]
            if entry.entity_id == surface.id
                && entry.source_entity_id() == Some(0)
                && generated.surface_ids_iter().eq([surface.id])
    ) && topology
        .entries
        .iter()
        .map(crate::feature::entity::FeatureEntityTableEntry::class_id)
        .eq([221, 222, 220, 220])
        && owner_entry.source_entity_id() == Some(feature_id)
        && matches!(
            output.entries.as_slice(),
            [entry]
                if entry.entity_id == owner_entry.entity_id
                    && entry.class_id() == surface.id
        )
}

#[cfg(test)]
mod tests;

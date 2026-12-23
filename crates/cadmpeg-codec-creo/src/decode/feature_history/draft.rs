// SPDX-License-Identifier: Apache-2.0
//! Schema, thicken, datum, and sweep-admission feature definitions.

use super::super::holes::counterbore::{
    counterbore_axis_placement, counterbore_dimensions, counterbore_directed_placement,
};
use super::super::holes::drilled::body::drilled_hole_from_boundaries;
use super::super::holes::drilled::{
    is_counterbore_hole, simple_drilled_hole_axis_placement, simple_drilled_hole_dimensions,
    simple_drilled_hole_envelope_spans, simple_drilled_hole_placement, simple_drilled_hole_recipe,
};
use super::super::holes::placement::hole_placement;
use super::super::holes::sweep::{
    circular_sweep_geometry, circular_sweep_operation, compact_simple_hole_cylinder_id,
    compact_simple_hole_geometry, extrusion_extent_and_direction, simple_hole_geometry,
};
use super::super::sketch::equations_coordinate::approximately_equal;
use super::super::sketch_ids::{feature_sketch_record_id_in_scan, model_sketch_id};
use super::super::sweep::extent::{
    generated_bounded_cylinder_extent, generated_nurbs_translation_extent,
    generated_rectilinear_plane_extent,
};
use super::super::sweep::planes::{
    feature_outline_planes, feature_plane_equations, generated_arc_cylinder_extent,
    generated_cap_plane_extent, start_cap_lies_on_section,
};
use super::super::uniqueness::{
    exactly_one, unique_feature_datum_plane, unique_feature_definition_for_transform,
    unique_feature_section_transform, unique_owned_feature_definition,
};
use super::axes::{model_feature_ids, section_profile_ref};
use super::knit::{
    draft_neutral_plane_selection, feature_result_surface_ids_by_feature,
    feature_surface_transitions, fill_operation, generated_surface_face_refs, merge_operation,
    thicken_plane_offset,
};
use super::named::{
    extrude_operation, named_or_referenced_operation, reference_named_operation, revolve_operation,
};
use super::outputs::{
    feature_reference_name, schema_operation_kind, section_definition_for_history_feature,
    sweep_output_kind, sweep_solid, CommaList,
};
use super::round::{chamfer_constant_distance, round_constant_radius};
use super::selections::feature_edge_selection;
use crate::container::ContainerScan;
use crate::decode::analytic::planes::{
    placed_plane_surfaces, placed_planes, reconciled_model_plane,
};
use crate::decode::feature_record::FeatureRecord;
use crate::decode::operation::{
    Chamfer, CoordinateFrame, Edges, Effect, Extrude, Faces, Hole, HoleForm, HolePlacement,
    Operation, PlaneFrame, Profile, Revolve, Round, SweepTravel, Thicken,
};
use crate::decode::sketch_transfer::recipe::{
    feature_recipe, feature_recipe_effect, feature_section_sweep_semantics_conflict,
    FeatureSchemaClasses,
};
use crate::feature::schema::SchemaClass;
use crate::vecmath::dot;
use crate::vecmath::normalize;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FiniteReal, InteriorAngle, Length, NonZeroLength, PositiveLength};
use cadmpeg_ir::units::{FinitePoint3, NonzeroVector3};
use std::collections::{BTreeMap, BTreeSet};

/// The tolerance a feature definition's `local_sys` parameter frame is written to.
///
/// [`crate::placement::unique_complete_local_system`] yields twelve finite values, and every
/// reader of that record normalizes the columns it takes, so a column's length states nothing
/// and only the mutual orthogonality of the columns and the sign of their determinant remain.
/// This bound gates both: each pairwise dot against zero, and the determinant against one.
/// `placement.rs` reads the same record at the same value under `EPS_PLACEMENT_EXACT_GEOMETRY`.
///
/// [`PlaneFrame::new`] and [`CoordinateFrame::new`] restate these conditions at the
/// tolerances the design layer checks, so this narrower bound is what decides which matrices become a datum plane or a coordinate system.
const EPS_FEATURE_LOCAL_SYSTEM_ORTHOGONAL: f64 = 1.0e-12;
/// Agreement of independently inferred sweep travel directions.
const EPS_SWEEP_DIRECTION_AGREEMENT: f64 = 1.0e-9;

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
        let available_features = model_feature_ids(scan)?;
        let result_surface_ids = feature_result_surface_ids_by_feature(
            &scan.features.entity_tables,
            &scan.surfaces.rows,
        );
        let native = format!(
            "creo:allfeatur:thicken_source_surfaces#{feature_id}:{}",
            CommaList(&source_ids)
        );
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
        } else if let Some(faces) = generated_surface_face_refs(
            &source_ids,
            &scan.surfaces.rows,
            &result_surface_ids,
            &available_features,
        )? {
            Faces::generated(faces, native)
        } else {
            Faces::Native(native)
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
    available_features: &BTreeSet<cadmpeg_ir::design::ids::FeatureId>,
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
    if let Some(faces) = generated_surface_face_refs(
        &[surface_id],
        &scan.surfaces.rows,
        result_surface_ids,
        available_features,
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
    let first = transforms.next();
    let unique_transform = transforms.next().is_none().then_some(first);
    let definition = match unique_transform {
        Some(Some(transform)) => {
            unique_feature_definition_for_transform(&scan.features.definitions, transform)
        }
        Some(None) => unique_owned_feature_definition(&scan.features.definitions, feature_id),
        None => None,
    };
    let section = definition.and_then(|definition| definition.section_3d.as_ref());
    if let (Some(Some(transform)), Some(definition)) = (unique_transform, definition) {
        let mut extent =
            generated_arc_cylinder_extent(scan, ir, source_carriers, definition, transform);
        if extent.is_none() {
            extent =
                feature_plane_equations(scan, ir, source_carriers, feature_id).and_then(|planes| {
                    extrusion_extent_and_direction(
                        transform.origin(),
                        transform.normal(),
                        planes.into_iter().map(|plane| (plane.origin, plane.normal)),
                    )
                });
        }
        if let Some(extent) = extent {
            return Ok(Some(((Some(extent.0), extent.1), true)));
        }
    }
    let cap = generated_cap_plane_extent(scan, ir, source_carriers, feature_id)?;
    let mut extent = cap.and_then(|(extent, direction)| extent.map(|extent| (extent, direction)));
    let mut measured_from_section = match (extent, unique_transform) {
        (Some((_, direction)), Some(Some(transform))) => {
            start_cap_lies_on_section(scan, feature_id, transform, direction)
        }
        _ => false,
    };
    if extent.is_none() {
        if let Some(transform) = unique_transform {
            extent = generated_bounded_cylinder_extent(
                scan,
                ir,
                source_carriers,
                feature_id,
                transform,
            )?;
            measured_from_section = extent.is_some() && transform.is_some();
        }
    }
    if extent.is_none() {
        if let Some(transform) = unique_transform {
            extent = generated_nurbs_translation_extent(
                scan,
                ir,
                source_carriers,
                feature_id,
                transform,
            )?;
            measured_from_section = extent.is_some() && transform.is_some();
        }
    }
    if extent.is_none() && matches!(unique_transform, Some(None)) {
        extent =
            generated_rectilinear_plane_extent(scan, ir, source_carriers, feature_id, section)?;
    }
    match (cap, extent) {
        (Some((None, cap_direction)), Some((extent, direction)))
            if dot(cap_direction, direction) >= 1.0 - EPS_SWEEP_DIRECTION_AGREEMENT =>
        {
            Ok(Some(((Some(extent), direction), measured_from_section)))
        }
        (Some((None, direction)), _) => Ok(Some(((None, direction), false))),
        (_, Some((extent, direction))) => {
            Ok(Some(((Some(extent), direction), measured_from_section)))
        }
        _ => Ok(None),
    }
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
            Some(definition) => model_sketch_id(scan, definition)
                .filter(|sketch| source_carriers.section(sketch).is_some()),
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
            counterbore_dimensions(scan, ir, feature_id)
        } else {
            None
        };
        let stepped_directed = if counterbore {
            counterbore_directed_placement(scan, ir, source_carriers, feature_id)?
        } else {
            None
        };
        let stepped_axis = if counterbore && stepped_directed.is_none() {
            counterbore_axis_placement(scan, ir, feature_id)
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
                let Some(face) = exactly_one(ir.geometry.faces.iter().filter(|face| {
                    crate::identity::matches_numbered_identity(
                        face.id.as_str(),
                        "creo:visibgeom:face#",
                        surface_id,
                    )
                })) else {
                    return false;
                };
                let Some(surface) = exactly_one(
                    ir.geometry
                        .surfaces
                        .iter()
                        .filter(|surface| surface.id == face.surface),
                ) else {
                    return false;
                };
                matches!(
                    source_carriers.surface_geometry(surface),
                    SurfaceGeometry::Solved(
                        SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_)
                    )
                )
            })
        });
        let drilled_placement = placed_drilled_recipe.zip(drilled_dimensions).and_then(
            |(recipe, (diameter, _, depth))| {
                simple_drilled_hole_placement(scan, recipe.table, diameter, depth)
            },
        );
        let placement = feature_outline_planes(scan, feature_id).and_then(hole_placement);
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
        let available_features = model_feature_ids(scan)?;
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
                                (
                                    Some(face_selection(entry_surface_id)),
                                    None,
                                    NonzeroVector3::new(Vector3::from(direction)),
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
                        (FiniteReal::new(diameter.get()))
                            .zip(FiniteReal::new(*drilled_diameter))
                            .is_some_and(|(first, second)| approximately_equal(first, second))
                    })
                    && depth.as_ref().is_none_or(|depth: &NonZeroLength| {
                        FiniteReal::new(depth.get())
                            .zip(FiniteReal::new(*drilled_depth))
                            .is_some_and(|(first, second)| approximately_equal(first, second))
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
        return Ok(Operation::Hole(Hole {
            entry,
            placements,
            direction_from_axis,
            form,
            diameter,
            depth: depth
                .or_else(|| drilled_dimensions.and_then(|(_, _, depth)| NonZeroLength::new(depth))),
            flat_bottom,
        }));
    }
    if schema_class == Some(SchemaClass::Round) {
        return Ok(Operation::Round(Round {
            edges: feature_edge_selection(scan, ir, feature_id)?.unwrap_or(Edges::Unread),
            radius: round_constant_radius(ctx, scan, ir, source_carriers, feature_id)?
                .and_then(PositiveLength::new),
        }));
    }
    if schema_class == Some(SchemaClass::Chamfer) {
        let measured = chamfer_constant_distance(scan, ir, source_carriers, feature_id)?
            .and_then(PositiveLength::new);
        let (distance, distance_from_dimension) = chamfer_setback(measured, || {
            crate::feature::dimensions::chamfer_distance(&scan.features.dimensions, feature_id)
                .and_then(|distance| PositiveLength::new(distance.get()))
        });
        return Ok(Operation::Chamfer(Chamfer {
            edges: feature_edge_selection(scan, ir, feature_id)?.unwrap_or(Edges::Unread),
            distance_from_dimension,
            distance,
        }));
    }
    if schema_class == Some(SchemaClass::Draft) {
        return Ok(Operation::Draft {
            neutral: draft_neutral_plane_selection(scan, feature_id),
        });
    }
    let recipe = feature_recipe(scan, feature_id);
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
                    feature_sketch_record_id_in_scan(scan, definition),
                ),
                None => Profile::Unread,
            };
            let output_kind = sweep_output_kind(scan, ir, "extrusion", feature_id);
            return Ok(circular_sweep_operation(
                profile,
                &sweep,
                section_sweep_boolean_operation(
                    feature_recipe_effect(scan, feature_id),
                    kind,
                    output_kind.is_some(),
                    source_carriers.prior_body(),
                ),
                sweep_solid(output_kind),
            ));
        }
    }
    if recipe == Some(crate::feature::operations::FeatureRecipeKind::Revolve) {
        let output_kind = sweep_output_kind(scan, ir, "revolution", feature_id);
        let effect = section_sweep_boolean_operation(
            feature_recipe_effect(scan, feature_id),
            kind,
            output_kind.is_some(),
            source_carriers.prior_body(),
        );
        return revolve_operation(ctx, scan, ir, source_carriers, feature_id, effect);
    }
    if (!generic_sweep_without_recipe
        && !feature_section_sweep_semantics_conflict(scan, feature_id)
        && section_sweep_allows_linear_extrusion(schema_class, recipe))
        || feature_is_sheet_extrusion(scan, feature_id)
    {
        let output_kind = sweep_output_kind(scan, ir, "extrusion", feature_id);
        let effect = section_sweep_boolean_operation(
            feature_recipe_effect(scan, feature_id),
            kind,
            output_kind.is_some(),
            source_carriers.prior_body(),
        );
        return extrude_operation(scan, ir, source_carriers, feature_id, effect);
    }
    if schema_class == Some(SchemaClass::DatumPlane) {
        if let Some(frame) = section_datum_frame(&scan.features, feature_id) {
            return Ok(Operation::DatumPlane(Some(frame)));
        }
        if let Some(datum) = unique_feature_datum_plane(&scan.planes.datums, feature_id) {
            return Ok(datum_plane_operation(&datum.plane()));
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
        if let Some(definition) = exactly_one(
            scan.features
                .definitions
                .iter()
                .filter(|definition| definition.identity.owner_feature_id() == Some(feature_id)),
        ) {
            if let Some(values) = crate::placement::unique_complete_local_system(definition) {
                let values = values.get();
                let raw_normal = [values[6], values[7], values[8]];
                let raw_u_axis = [values[0], values[1], values[2]];
                if let (Some(normal), Some(u_axis)) = (normalize(raw_normal), normalize(raw_u_axis))
                {
                    if dot(normal, u_axis).abs() <= EPS_FEATURE_LOCAL_SYSTEM_ORTHOGONAL {
                        let origin = [values[9], values[10], values[11]];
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
        }
        return Ok(Operation::DatumPlane(nonvisible_datum_plane_frame(
            ctx, scan, feature_id,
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
                let values = values.get();
                let x_axis = normalize([values[0], values[1], values[2]]);
                let y_axis = normalize([values[3], values[4], values[5]]);
                let z_axis = normalize([values[6], values[7], values[8]]);
                let origin = [values[9], values[10], values[11]];
                if let (Some(x_axis), Some(y_axis), Some(z_axis)) = (x_axis, y_axis, z_axis) {
                    let right_handed = dot(
                        <[f64; 3]>::from(
                            cadmpeg_ir::math::Vector3::from(x_axis)
                                .cross(cadmpeg_ir::math::Vector3::from(y_axis)),
                        ),
                        z_axis,
                    ) >= 1.0 - EPS_FEATURE_LOCAL_SYSTEM_ORTHOGONAL;
                    let orthogonal = dot(x_axis, y_axis).abs()
                        <= EPS_FEATURE_LOCAL_SYSTEM_ORTHOGONAL
                        && dot(x_axis, z_axis).abs() <= EPS_FEATURE_LOCAL_SYSTEM_ORTHOGONAL
                        && dot(y_axis, z_axis).abs() <= EPS_FEATURE_LOCAL_SYSTEM_ORTHOGONAL;
                    if orthogonal && right_handed {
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
        }
        return Ok(Operation::CoordinateSystem(None));
    }
    if numbered_feature_name_has_family(kind, "Extrude")
        && !feature_is_sheet_extrusion(scan, feature_id)
    {
        let output_kind = sweep_output_kind(scan, ir, "extrusion", feature_id);
        let effect = section_sweep_boolean_operation(
            feature_recipe_effect(scan, feature_id),
            kind,
            output_kind.is_some(),
            source_carriers.prior_body(),
        );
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
    Ok(Operation::Native {
        kind: kind.to_owned(),
    })
}

/// The placed plane of a datum feature that owns exactly one plane row of the
/// nonvisible surface namespace, from the complete local system of that row's
/// prototype. Several owned plane rows, a duplicate row identifier, a row
/// without a unique prototype, or an incomplete local system state no plane.
fn nonvisible_datum_plane_frame(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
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
    let mut unreported = Vec::new();
    let frames = super::super::surfaces::prototypes::first_instance_nonvisible_plane_frames(
        ctx,
        scan,
        &mut unreported,
    )?;
    Ok(frames.get(&row.id).and_then(|(origin, normal, reference)| {
        PlaneFrame::new(
            Point3::from(*origin),
            Vector3::from(*normal),
            Vector3::from(*reference),
        )
    }))
}

pub(in super::super) fn datum_plane_operation(datum: &crate::datum::DatumPlane) -> Operation {
    let normal = datum.normal();
    Operation::DatumPlane(PlaneFrame::new(
        Point3::new(
            normal[0] * datum.offset(),
            normal[1] * datum.offset(),
            normal[2] * datum.offset(),
        ),
        Vector3::from(normal),
        cadmpeg_ir::geometry::derive_reference_direction(Vector3::from(normal)),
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
            let surface = exactly_one(ir.geometry.surfaces.iter().filter(|surface| {
                crate::identity::matches_numbered_identity(
                    surface.id.as_str(),
                    "creo:visibgeom:surface#",
                    surface_id,
                )
            }))?;
            match source_carriers.surface_geometry(surface) {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) => {
                    let u_axis = plane_surface.frame().reference().as_raw();
                    Some(*u_axis)
                }
                _ => None,
            }
        })
        .unwrap_or_else(|| cadmpeg_ir::geometry::derive_reference_direction(normal));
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
        .is_some_and(|ordinal| {
            !ordinal.is_empty() && ordinal.bytes().all(|byte| byte.is_ascii_digit())
        })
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
        && feature_reference_name(scan, feature_id)
            .and_then(|name| std::str::from_utf8(name).ok())
            .is_some_and(|name| numbered_feature_name_has_family(name, "Extrude"))
}

/// A chamfer's setback and whether it comes from the dimension table: the
/// generated cone measurement takes precedence, and the stated distance is
/// read only when there is no measurement.
fn chamfer_setback(
    measured: Option<PositiveLength>,
    stated: impl FnOnce() -> Option<PositiveLength>,
) -> (Option<PositiveLength>, bool) {
    match measured {
        Some(distance) => (Some(distance), false),
        None => {
            let stated = stated();
            let from_dimension = stated.is_some();
            (stated, from_dimension)
        }
    }
}

#[cfg(test)]
pub(in super::super) fn feature_allows_linear_extrusion(
    scan: &ContainerScan,
    feature_id: u32,
) -> bool {
    feature_allows_linear_extrusion_with(scan, &FeatureSchemaClasses::new(scan), feature_id)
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

/// Whether a feature before the next one is read to leave a body.
pub(in super::super) fn preceding_features_establish_body(features: &[FeatureRecord]) -> bool {
    features.iter().any(|feature| {
        !feature.outputs.is_empty()
            || matches!(
                feature.operation,
                Operation::Extrude(Extrude {
                    effect: Effect::NewBody,
                    ..
                }) | Operation::Revolve(Revolve {
                    effect: Effect::NewBody,
                    ..
                })
            )
    })
}

pub(in super::super) fn section_sweep_boolean_operation(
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
    let mut generated_surfaces = surface_rows
        .iter()
        .filter(|row| row.feature_id == feature_id);
    let Some(surface) = generated_surfaces.next() else {
        return false;
    };
    if generated_surfaces.next().is_some()
        || !matches!(surface.kind, crate::surface::SurfaceKind::Extrusion(_))
    {
        return false;
    }
    let unique_table = |class_id| {
        let mut matches = tables
            .iter()
            .filter(|table| table.feature_id == feature_id && table.table_class_id == class_id);
        let table = matches.next()?;
        matches.next().is_none().then_some(table)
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

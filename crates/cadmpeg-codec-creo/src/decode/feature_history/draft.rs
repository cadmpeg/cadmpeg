// SPDX-License-Identifier: Apache-2.0
//! Schema, thicken, datum, and sweep-admission feature definitions.

use super::super::holes::counterbore::{
    counterbore_axis_placement, counterbore_dimensions, counterbore_directed_placement,
};
use super::super::holes::drilled::{
    simple_drilled_hole_axis_placement, simple_drilled_hole_dimensions,
    simple_drilled_hole_envelope_spans, simple_drilled_hole_placement, simple_drilled_hole_recipe,
    stepped_hole_form,
};
use super::super::holes::placement::hole_placement;
use super::super::holes::sweep::{
    circular_sweep_feature_definition, circular_sweep_geometry, compact_simple_hole_cylinder_id,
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
    generated_cap_plane_extent,
};
use super::super::uniqueness::{
    exactly_one, unique_feature_datum_plane, unique_feature_definition_for_transform,
    unique_feature_profile_ref, unique_feature_section_transform, unique_owned_feature_definition,
};
use super::axes::{
    feature_revolution_axis_for_transfer, model_feature_ids, section_profile_ref,
    unresolved_feature_profile_ref,
};
use super::knit::{
    draft_neutral_plane_selection, feature_result_surface_ids_by_feature,
    feature_surface_transitions, filled_surface_feature_definition, generated_surface_face_refs,
    knit_surface_feature_definition, thicken_plane_offset,
};
use super::named::{
    extrude_feature_definition_with_profile, named_or_referenced_feature_definition,
    reference_named_feature_definition, unresolved_extrude_extent,
};
use super::outputs::{
    feature_parameters, feature_reference_name, schema_operation_kind,
    section_definition_for_history_feature, sweep_output_kind, sweep_solid, CommaList,
};
use super::round::{chamfer_constant_distance, round_constant_radius};
use super::selections::feature_edge_selection;
use crate::container::ContainerScan;
use crate::decode::analytic::planes::{
    placed_plane_surfaces, placed_planes, reconciled_model_plane,
};
use crate::decode::sketch_transfer::recipe::{
    feature_recipe, feature_recipe_effect, feature_revolution_extent,
    feature_section_sweep_semantics_conflict, FeatureSchemaClasses,
};
use crate::feature::schema::SchemaClass;
use crate::vecmath::dot;
use crate::vecmath::normalize;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::features::edge_treatments::{ChamferSpec, RadiusSpec};
use cadmpeg_ir::features::extents::{ExtrudeExtent, LinearTermination};
use cadmpeg_ir::features::holes::{HoleBottom, HoleForm, HoleKind, HolePlacement};
use cadmpeg_ir::features::operation_settings::BooleanOp;
use cadmpeg_ir::features::revolve::{PartialRevolveConstruction, RevolveConstruction};
use cadmpeg_ir::features::selections::{EdgeSelection, FaceSelection};
use cadmpeg_ir::features::{
    FeatureDefinition as IrFeatureDefinition, FeatureOperation as IrFeatureOperation,
    UnresolvedFamily,
};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::Length;
use std::collections::{BTreeMap, BTreeSet};

/// The tolerance a feature definition's `local_sys` parameter frame is written to.
///
/// [`crate::placement::unique_complete_local_system`] yields twelve finite values, and every
/// reader of that record normalizes the columns it takes, so a column's length states nothing
/// and only the mutual orthogonality of the columns and the sign of their determinant remain.
/// This bound gates both: each pairwise dot against zero, and the determinant against one.
/// `placement.rs` reads the same record at the same value under `EPS_PLACEMENT_EXACT_GEOMETRY`.
///
/// `FeatureDatumPlaneFrame::new` and `FeatureCoordinateFrame::new` restate these conditions at
/// `1.0e-9`, in the one-sided determinant form used below, so this narrower bound is what
/// decides which matrices become a datum plane or a coordinate system.
const EPS_FEATURE_LOCAL_SYSTEM_ORTHOGONAL: f64 = 1.0e-12;

pub(super) fn thicken_feature_definition(
    scan: &ContainerScan,
    ir: &CadIr,
    feature_id: u32,
) -> Result<IrFeatureDefinition, cadmpeg_core::CodecError> {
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
            FaceSelection::Resolved { faces, native }
        } else if let Some(faces) = generated_surface_face_refs(
            &source_ids,
            &scan.surfaces.rows,
            &result_surface_ids,
            &available_features,
        )? {
            FaceSelection::generated(faces, native.clone()).unwrap_or(FaceSelection::Native(native))
        } else {
            FaceSelection::Native(native)
        }
    } else {
        FaceSelection::Unresolved
    };
    let offset = match transitions.as_deref() {
        Some(transitions) => {
            thicken_plane_offset(transitions, &placed_planes(scan)?, &scan.surfaces.rows)
        }
        None => None,
    };
    Ok(IrFeatureDefinition::Operation(IrFeatureOperation::thicken(
        faces,
        offset.and_then(|(magnitude, _)| cadmpeg_ir::scalar::PositiveLength::new(magnitude)),
        offset.map(|(_, side)| side),
    )))
}

fn hole_face_selection(
    scan: &ContainerScan,
    ir: &CadIr,
    feature_id: u32,
    surface_id: u32,
    result_surface_ids: &BTreeMap<u32, Vec<u32>>,
    available_features: &BTreeSet<cadmpeg_ir::features::FeatureId>,
) -> Result<FaceSelection, cadmpeg_core::CodecError> {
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
        return Ok(FaceSelection::Resolved { faces, native });
    }
    drop(candidate_id);
    if crate::surface::unique_surface_row(&scan.surfaces.rows, surface_id)
        .is_some_and(|row| row.feature_id == feature_id)
    {
        return Ok(FaceSelection::Native(native));
    }
    if let Some(faces) = generated_surface_face_refs(
        &[surface_id],
        &scan.surfaces.rows,
        result_surface_ids,
        available_features,
    )? {
        return Ok(FaceSelection::generated(faces, native.clone())
            .unwrap_or(FaceSelection::Native(native)));
    }
    Ok(FaceSelection::Native(native))
}

fn admitted_hole_placements(
    candidates: impl IntoIterator<Item = HolePlacement>,
) -> Vec<HolePlacement> {
    let mut placements = Vec::new();
    for placement in candidates {
        placements.push(placement);
    }
    placements
}

pub(super) fn linear_extrusion_extent_and_direction(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
) -> Result<Option<(ExtrudeExtent, [f64; 3])>, cadmpeg_core::CodecError> {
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
            return Ok(Some(extent));
        }
    }
    let mut extent = generated_cap_plane_extent(scan, ir, source_carriers, feature_id)?;
    if extent.is_none() {
        if let Some(transform) = unique_transform {
            extent = generated_bounded_cylinder_extent(
                scan,
                ir,
                source_carriers,
                feature_id,
                transform,
            )?;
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
        }
    }
    if extent.is_none() && matches!(unique_transform, Some(None)) {
        extent =
            generated_rectilinear_plane_extent(scan, ir, source_carriers, feature_id, section)?;
    }
    Ok(extent)
}

fn section_datum_frame(
    features: &crate::container::FeatureScan,
    feature_id: u32,
) -> Option<cadmpeg_ir::features::geometry::FeatureDatumPlaneFrame> {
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
    cadmpeg_ir::features::geometry::FeatureDatumPlaneFrame::new(
        Point3::from(transform.origin()),
        transform.normal_vector(),
        transform.u_axis_vector(),
    )
}

pub(in super::super) fn schema_feature_definition(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    schema_class: Option<SchemaClass>,
    kind: &str,
) -> Result<IrFeatureDefinition, cadmpeg_core::CodecError> {
    if numbered_feature_name_has_family(kind, "Fill") {
        return Ok(filled_surface_feature_definition(
            scan,
            source_carriers,
            feature_id,
        ));
    }
    if numbered_feature_name_has_family(kind, "Thicken") {
        return thicken_feature_definition(scan, ir, feature_id);
    }
    if numbered_feature_name_has_family(kind, "Merge") {
        return knit_surface_feature_definition(scan, feature_id);
    }
    if let Some(definition) = reference_named_feature_definition(kind) {
        return Ok(definition);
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
            Some(definition) => model_sketch_id(scan, definition).filter(|sketch| {
                source_carriers
                    .sections()
                    .iter()
                    .any(|section| section.id == *sketch)
            }),
            None => None,
        };
        return Ok(IrFeatureDefinition::Operation(IrFeatureOperation::Sketch {
            sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(sketch),
        }));
    }
    if schema_class == Some(SchemaClass::Hole) {
        let stepped_form = stepped_hole_form(
            feature_id,
            &scan.features.entity_tables,
            &scan.surfaces.rows,
        );
        let stepped_dimensions = if stepped_form == Some(HoleForm::Counterbore) {
            counterbore_dimensions(scan, ir, feature_id)
        } else {
            None
        };
        let stepped_directed = if stepped_form == Some(HoleForm::Counterbore) {
            counterbore_directed_placement(scan, ir, source_carriers, feature_id)?
        } else {
            None
        };
        let stepped_axis =
            if stepped_form == Some(HoleForm::Counterbore) && stepped_directed.is_none() {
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
        if solved.is_none() {
            solved = compact_simple_hole_geometry(scan, feature_id);
        }
        let simple_form = solved.is_some() || compact_cylinder_id.is_some();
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
        let (face, position, direction, diameter, extent, bottom) = solved.map_or_else(
            || {
                stepped_directed.map_or_else(
                    || {
                        placement.map_or_else(
                            || {
                                drilled_placement.map_or(
                                    (None, None, None, None, None, None),
                                    |(position, direction)| {
                                        (
                                            None,
                                            cadmpeg_ir::features::geometry::FinitePoint3::new(
                                                position,
                                            ),
                                            cadmpeg_ir::features::geometry::FeatureDirection3::new(
                                                direction,
                                            ),
                                            None,
                                            None,
                                            None,
                                        )
                                    },
                                )
                            },
                            |(entry_surface_id, direction, extent)| {
                                (
                                    Some(face_selection(entry_surface_id)),
                                    None,
                                    cadmpeg_ir::features::geometry::FeatureDirection3::new(
                                        Vector3::from(direction),
                                    ),
                                    None,
                                    Some(extent),
                                    None,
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
                            cadmpeg_ir::features::geometry::FinitePoint3::new(position),
                            cadmpeg_ir::features::geometry::FeatureDirection3::new(direction),
                            None,
                            Some(extent),
                            None,
                        )
                    },
                )
            },
            |hole| {
                (
                    hole.entry_surface_id.map(face_selection),
                    Some(hole.geometry.origin()),
                    Some(cadmpeg_ir::features::geometry::FeatureDirection3::from(
                        *hole.geometry.frame().axis(),
                    )),
                    Length::new(2.0 * hole.geometry.radius().get()),
                    Some(hole.extent),
                    Some(HoleBottom::Flat),
                )
            },
        );
        let face = face.transpose()?;
        let drilled_dimensions =
            drilled_dimensions.filter(|(drilled_diameter, _, drilled_depth)| {
                !simple_form
                    && stepped_form.is_none()
                    && stepped_dimensions.is_none()
                    && diameter.as_ref().is_none_or(|diameter| {
                        (FiniteReal::new(diameter.get()))
                            .zip(FiniteReal::new(*drilled_diameter))
                            .is_some_and(|(first, second)| approximately_equal(first, second))
                    })
                    && extent.as_ref().is_none_or(|extent| {
                        matches!(extent, LinearTermination::Blind { length }
                        if (FiniteReal::new(length.get())).zip(
                            FiniteReal::new(*drilled_depth)
                        ).is_some_and(
                            |(first, second)| approximately_equal(first, second)
                        ))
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
        let placement_candidates = position
            .zip(direction)
            .map(|(position, direction)| HolePlacement::Directed {
                position,
                direction,
            })
            .into_iter()
            .chain(stepped_axis)
            .chain(drilled_axis);
        let placements = admitted_hole_placements(placement_candidates);
        return Ok(IrFeatureDefinition::Operation(IrFeatureOperation::Hole {
            profile: None,
            profile_filter: None,
            face,
            direction: None,
            placements: (!placements.is_empty()).then_some(placements),
            shape: cadmpeg_ir::features::holes::HoleShape::new(
                cadmpeg_ir::features::holes::HoleConstruction::Form {
                    kind: match (
                        drilled_dimensions,
                        simple_form,
                        stepped_form,
                        stepped_dimensions,
                    ) {
                        (Some((_, drill_point_angle, _)), false, None, None) => {
                            cadmpeg_ir::scalar::InteriorAngle::new(drill_point_angle)
                                .map_or(HoleKind::Unresolved(None), |drill_point_angle| {
                                    HoleKind::SimpleDrilled { drill_point_angle }
                                })
                        }
                        (None, true, None, None) => HoleKind::Simple,
                        (_, _, Some(HoleForm::Counterbore), dimensions) if dimensions.is_some() => {
                            match (
                                dimensions.and_then(|(_, diameter, _)| {
                                    cadmpeg_ir::scalar::PositiveLength::new(diameter)
                                }),
                                dimensions.and_then(|(_, _, depth)| {
                                    cadmpeg_ir::scalar::PositiveLength::new(depth)
                                }),
                            ) {
                                (Some(diameter), Some(depth)) => {
                                    HoleKind::Counterbore { diameter, depth }
                                }
                                (Some(diameter), None) => HoleKind::PartialCounterbore(
                                    cadmpeg_ir::features::holes::PartialPair::First(diameter),
                                ),
                                (None, Some(depth)) => HoleKind::PartialCounterbore(
                                    cadmpeg_ir::features::holes::PartialPair::Second(depth),
                                ),
                                (None, None) => HoleKind::Unresolved(Some(HoleForm::Counterbore)),
                            }
                        }
                        (_, _, form, _) => HoleKind::Unresolved(form),
                    },
                    specification: None,
                },
                None,
                diameter
                    .or_else(|| {
                        drilled_dimensions.and_then(|(diameter, _, _)| Length::new(diameter))
                    })
                    .or_else(|| {
                        stepped_dimensions.and_then(|(diameter, _, _)| Length::new(diameter))
                    })
                    .and_then(|diameter| {
                        cadmpeg_ir::scalar::PositiveLength::try_from(diameter).ok()
                    }),
            )
            .map_err(cadmpeg_core::CodecError::malformed)?,

            extent: extent.or_else(|| {
                drilled_dimensions
                    .and_then(|(_, _, depth)| cadmpeg_ir::scalar::NonZeroLength::new(depth))
                    .map(|length| LinearTermination::Blind { length })
            }),
            bottom,
            taper_angle: None,
            allow_multi_profile_faces: None,
        }));
    }
    if schema_class == Some(SchemaClass::Round) {
        let radius = round_constant_radius(ctx, scan, ir, source_carriers, feature_id)?
            .and_then(cadmpeg_ir::scalar::PositiveLength::new)
            .map_or_else(
                || RadiusSpec::Unresolved { form: None },
                |radius| RadiusSpec::Constant { radius },
            );
        return Ok(IrFeatureDefinition::Operation(IrFeatureOperation::Fillet {
            groups: cadmpeg_ir::features::selections::NonEmptyMembers::one(
                cadmpeg_ir::features::edge_treatments::FilletGroup {
                    edges: feature_edge_selection(scan, ir, feature_id)?
                        .unwrap_or(EdgeSelection::Unresolved),
                    radius,
                    tangency_weight: None,
                },
            ),
        }));
    }
    if schema_class == Some(SchemaClass::Chamfer) {
        return Ok(IrFeatureDefinition::Operation(
            IrFeatureOperation::Chamfer {
                groups: cadmpeg_ir::features::selections::NonEmptyMembers::one(
                    cadmpeg_ir::features::edge_treatments::ChamferGroup {
                        edges: feature_edge_selection(scan, ir, feature_id)?
                            .unwrap_or(EdgeSelection::Unresolved),
                        spec: chamfer_constant_distance(scan, ir, source_carriers, feature_id)?
                            .and_then(cadmpeg_ir::scalar::PositiveLength::new)
                            .map_or_else(
                                || ChamferSpec::Unresolved { form: None },
                                |distance| ChamferSpec::Distance { distance },
                            ),
                    },
                ),
                flip_direction: false,
            },
        ));
    }
    if schema_class == Some(SchemaClass::Draft) {
        let neutral_plane = draft_neutral_plane_selection(scan, feature_id);
        let anchor = cadmpeg_ir::features::direct_edit::DraftAnchor::NeutralPlane {
            plane: neutral_plane,
            pull: None,
        };
        return Ok(IrFeatureDefinition::Operation(IrFeatureOperation::Draft {
            faces: FaceSelection::Unresolved,
            anchor,
            angle: None,
            outward: None,
            second_side: None,
        }));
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
                None => unresolved_feature_profile_ref(feature_id),
            };
            let output_kind = sweep_output_kind(scan, ir, "extrusion", feature_id);
            return Ok(circular_sweep_feature_definition(
                profile,
                &sweep,
                section_sweep_boolean_operation(
                    feature_recipe_effect(scan, feature_id),
                    kind,
                    output_kind.is_some(),
                    preceding_features_establish_body(ir),
                ),
                sweep_solid(output_kind),
            ));
        }
    }
    if recipe == Some(crate::feature::operations::FeatureRecipeKind::Revolve) {
        let extent = feature_revolution_extent(scan, feature_id);
        let profile = unique_feature_profile_ref(scan, source_carriers, feature_id);
        let axis = feature_revolution_axis_for_transfer(
            ctx,
            scan,
            ir,
            source_carriers,
            feature_id,
            extent.as_ref(),
        )?;
        let output_kind = sweep_output_kind(scan, ir, "revolution", feature_id);
        let profile = profile.and_then(|profile| match profile {
            cadmpeg_ir::features::profiles::ProfileRef::Planar(profile) => Some(profile),
            _ => None,
        });
        let solid = sweep_solid(output_kind);
        return Ok(IrFeatureDefinition::Operation(
            IrFeatureOperation::Revolve {
                construction: match (profile, axis, extent) {
                    (None, axis, extent) => {
                        RevolveConstruction::Unresolved(PartialRevolveConstruction::Profile {
                            axis,
                            extent,
                            solid,
                            face_maker: None,
                            fuse_order: None,
                            allow_multi_profile_faces: None,
                        })
                    }
                    (Some(profile), None, extent) => {
                        RevolveConstruction::Unresolved(PartialRevolveConstruction::Axis {
                            profile,
                            extent,
                            solid,
                            face_maker: None,
                            fuse_order: None,
                            allow_multi_profile_faces: None,
                        })
                    }
                    (Some(profile), Some(axis), None) => {
                        RevolveConstruction::Unresolved(PartialRevolveConstruction::Extent {
                            profile,
                            axis,
                            solid,
                            face_maker: None,
                            fuse_order: None,
                            allow_multi_profile_faces: None,
                        })
                    }
                    (Some(profile), Some(axis), Some(extent)) => RevolveConstruction::Resolved {
                        profile,
                        axis,
                        extent,
                        solid,
                        face_maker: None,
                        fuse_order: None,
                        allow_multi_profile_faces: None,
                    },
                },
                op: section_sweep_boolean_operation(
                    feature_recipe_effect(scan, feature_id),
                    kind,
                    output_kind.is_some(),
                    preceding_features_establish_body(ir),
                ),
            },
        ));
    }
    if (!generic_sweep_without_recipe
        && !feature_section_sweep_semantics_conflict(scan, feature_id)
        && section_sweep_allows_linear_extrusion(schema_class, recipe))
        || feature_is_sheet_extrusion(scan, feature_id)
    {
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
        let profile = definition.map(|definition| {
            section_profile_ref(
                source_carriers,
                feature_sketch_record_id_in_scan(scan, definition),
            )
        });
        let output_kind = sweep_output_kind(scan, ir, "extrusion", feature_id);
        let op = section_sweep_boolean_operation(
            feature_recipe_effect(scan, feature_id),
            kind,
            output_kind.is_some(),
            preceding_features_establish_body(ir),
        );
        let extent_and_direction =
            linear_extrusion_extent_and_direction(scan, ir, source_carriers, feature_id)?;
        let construction = extent_and_direction
            .map(|(extent, direction)| (Some(Vector3::from(direction)), extent));
        let (direction, extent) = construction.unwrap_or((None, unresolved_extrude_extent()));
        let profile = match profile {
            Some(profile) => profile,
            None => unresolved_feature_profile_ref(feature_id),
        };
        return Ok(IrFeatureDefinition::Operation(
            IrFeatureOperation::Extrude {
                profile,
                direction: direction.map_or(
                    cadmpeg_ir::features::extents::ExtrudeDirection::ProfileNormal {},
                    |vector| {
                        cadmpeg_ir::features::geometry::FeatureDirection3::new(vector).map_or(
                            cadmpeg_ir::features::extents::ExtrudeDirection::Unresolved {},
                            |vector| cadmpeg_ir::features::extents::ExtrudeDirection::Explicit {
                                vector,
                                source: None,
                            },
                        )
                    },
                ),
                start: cadmpeg_ir::features::extents::ExtrudeStart::default(),
                extent,
                op,
                solid: sweep_solid(output_kind),
                face_maker: None,
                inner_wire_taper: None,
                length_along_profile_normal: None,
                allow_multi_profile_faces: None,
            },
        ));
    }
    if schema_class == Some(SchemaClass::DatumPlane) {
        if let Some(frame) = section_datum_frame(&scan.features, feature_id) {
            return Ok(IrFeatureDefinition::Operation(
                IrFeatureOperation::DatumPlane { frame },
            ));
        }
        if let Some(datum) = unique_feature_datum_plane(&scan.planes.datums, feature_id) {
            return Ok(datum_plane_feature_definition(&datum.plane()));
        }
        if scan
            .planes
            .datums
            .iter()
            .any(|datum| datum.feature_id == feature_id)
        {
            return Ok(IrFeatureDefinition::Operation(
                IrFeatureOperation::Unresolved {
                    family: UnresolvedFamily::DatumPlane,
                },
            ));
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
                return Ok(IrFeatureDefinition::Operation(
                    IrFeatureOperation::Unresolved {
                        family: UnresolvedFamily::DatumPlane,
                    },
                ));
            }
            if let Some(definition) =
                reconciled_datum_plane_definition(scan, ir, source_carriers, surface_id)?
            {
                return Ok(definition);
            }
            return Ok(IrFeatureDefinition::Operation(
                IrFeatureOperation::Unresolved {
                    family: UnresolvedFamily::DatumPlane,
                },
            ));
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
                        if let Some(frame) =
                            cadmpeg_ir::features::geometry::FeatureDatumPlaneFrame::new(
                                Point3::from(origin),
                                Vector3::from(normal),
                                Vector3::from(u_axis),
                            )
                        {
                            return Ok(IrFeatureDefinition::Operation(
                                IrFeatureOperation::DatumPlane { frame },
                            ));
                        }
                    }
                }
            }
        }
        return Ok(IrFeatureDefinition::Operation(
            IrFeatureOperation::Unresolved {
                family: UnresolvedFamily::DatumPlane,
            },
        ));
    }
    if schema_class == Some(SchemaClass::SurfaceMerge) {
        return knit_surface_feature_definition(scan, feature_id);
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
                        if let Some(frame) =
                            cadmpeg_ir::features::geometry::FeatureCoordinateFrame::new(
                                Point3::from(origin),
                                Vector3::from(x_axis),
                                Vector3::from(y_axis),
                                Vector3::from(z_axis),
                            )
                        {
                            return Ok(IrFeatureDefinition::Operation(
                                IrFeatureOperation::DatumCoordinateSystem { frame },
                            ));
                        }
                    }
                }
            }
        }
        return Ok(IrFeatureDefinition::Operation(
            IrFeatureOperation::Unresolved {
                family: UnresolvedFamily::DatumCoordinateSystem,
            },
        ));
    }
    if numbered_feature_name_has_family(kind, "Extrude")
        && !feature_is_sheet_extrusion(scan, feature_id)
    {
        let output_kind = sweep_output_kind(scan, ir, "extrusion", feature_id);
        let op = section_sweep_boolean_operation(
            feature_recipe_effect(scan, feature_id),
            kind,
            output_kind.is_some(),
            preceding_features_establish_body(ir),
        );
        return extrude_feature_definition_with_profile(scan, ir, source_carriers, feature_id, op);
    }
    if schema_class == Some(SchemaClass::Surface)
        && class_942_boundary_surface_entity_graph(
            feature_id,
            &scan.features.entity_tables,
            &scan.surfaces.rows,
        )
    {
        return Ok(IrFeatureDefinition::Operation(
            IrFeatureOperation::Unresolved {
                family: UnresolvedFamily::BoundarySurface,
            },
        ));
    }
    if schema_class.and_then(schema_operation_kind).is_none() {
        if let Some(definition) = named_or_referenced_feature_definition(
            ctx,
            scan,
            ir,
            source_carriers,
            feature_id,
            kind,
        )? {
            return Ok(definition);
        }
        if let Some(definition) =
            unbounded_feature_plane_definition(scan, ir, source_carriers, feature_id)?
        {
            return Ok(definition);
        }
    }
    Ok(IrFeatureDefinition::Operation(IrFeatureOperation::Native {
        kind: kind.into(),
        parameters: cadmpeg_core::text::named_entries(
            format_args!("creo:model:feature#{feature_id}"),
            feature_parameters(scan, feature_id),
        )?,
    }))
}

pub(in super::super) fn datum_plane_feature_definition(
    datum: &crate::datum::DatumPlane,
) -> IrFeatureDefinition {
    let normal = datum.normal();
    cadmpeg_ir::features::geometry::FeatureDatumPlaneFrame::new(
        Point3::new(
            normal[0] * datum.offset(),
            normal[1] * datum.offset(),
            normal[2] * datum.offset(),
        ),
        Vector3::from(normal),
        cadmpeg_ir::geometry::derive_reference_direction(Vector3::from(normal)),
    )
    .map_or_else(
        || {
            IrFeatureDefinition::Operation(IrFeatureOperation::Unresolved {
                family: UnresolvedFamily::DatumPlane,
            })
        },
        |frame| IrFeatureDefinition::Operation(IrFeatureOperation::DatumPlane { frame }),
    )
}

fn reconciled_datum_plane_definition(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    surface_id: u32,
) -> Result<Option<IrFeatureDefinition>, cadmpeg_core::CodecError> {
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
    Ok(cadmpeg_ir::features::geometry::FeatureDatumPlaneFrame::new(
        Point3::from(plane.origin),
        normal,
        u_axis,
    )
    .map(|frame| IrFeatureDefinition::Operation(IrFeatureOperation::DatumPlane { frame })))
}

pub(in super::super) fn unbounded_feature_plane_definition(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
) -> Result<Option<IrFeatureDefinition>, cadmpeg_core::CodecError> {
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
    reconciled_datum_plane_definition(scan, ir, source_carriers, row.id)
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

pub(in super::super) fn preceding_features_establish_body(ir: &CadIr) -> bool {
    ir.model.features.iter().any(|feature| {
        feature.suppressed != Some(true)
            && (!feature.evaluation.outputs().is_empty()
                || matches!(
                    feature.evaluation.definition(),
                    IrFeatureDefinition::Operation(
                        IrFeatureOperation::Extrude {
                            op: BooleanOp::NewBody,
                            ..
                        } | IrFeatureOperation::Revolve {
                            op: BooleanOp::NewBody,
                            ..
                        }
                    )
                ))
    })
}

pub(in super::super) fn section_sweep_boolean_operation(
    recipe_effect: Option<crate::feature::operations::FeatureRecipeEffect>,
    kind: &str,
    has_evaluated_body: bool,
    prior_body: bool,
) -> BooleanOp {
    match recipe_effect {
        Some(crate::feature::operations::FeatureRecipeEffect::Protrude) if prior_body => {
            BooleanOp::Join
        }
        Some(crate::feature::operations::FeatureRecipeEffect::Protrude) => BooleanOp::NewBody,
        Some(crate::feature::operations::FeatureRecipeEffect::Cut) => BooleanOp::Cut,
        None if kind == "Protrusion" && prior_body => BooleanOp::Join,
        None if kind == "Protrusion" => BooleanOp::NewBody,
        None if kind == "Cut" => BooleanOp::Cut,
        None if has_evaluated_body => BooleanOp::NewBody,
        _ => BooleanOp::Unresolved,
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

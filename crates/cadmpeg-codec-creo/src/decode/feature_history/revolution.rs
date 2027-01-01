// SPDX-License-Identifier: Apache-2.0
//! Resolved revolution and extrusion surface and vertex-orbit transfer.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::native::annotate;
use super::super::sketch::geometry::{
    resolved_section_segment_geometry, saved_section_entity_geometry,
};
use super::super::sketch::radii::trim_segment_id;
use super::super::sketch::skamp::section_segment_rows;
use super::super::sketch_ids::{definition_id_counts, model_sketch_id_with_counts};
use super::super::sweep::profiles::connected_sketch_profile_vertices;
use super::super::sweep::surfaces::{
    extruded_section_line, revolved_nurbs_surface, revolved_section_circle,
    revolved_section_surface,
};
use super::super::uniqueness::{
    unique_feature_definition_for_transform, unique_feature_section_transform,
    unique_section_transforms,
};
use super::axes::revolution_axis_for_transfer;
use super::draft::feature_allows_linear_extrusion_with;
use super::link::{
    ordered_analytic_surface_id_for_feature, ordered_family_surface_bindings_for_feature,
    profile_segment_ids,
};
use crate::container::ContainerScan;
use crate::decode::sketch_transfer::identity::{
    ambiguous_section_segment_external_ids, saved_section_entities, saved_section_external_id,
    unique_saved_section_internal_ids,
};
use crate::decode::sketch_transfer::recipe::{
    feature_recipe, feature_revolution_extent, unique_feature_revolution_extent,
};
use crate::decode::source_carriers::{CarrierRecord, SourceUnitCarriers};
use crate::identity::{
    compose_checked, FEATURE_EXTRUSION_VERTEX_ORBIT, FEATURE_REVOLUTION_VERTEX_ORBIT,
};
use cadmpeg_core::decode::exactly_one;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::{AnnotationBuilder, Exactness};
use std::collections::{BTreeMap, BTreeSet};

fn revolution_unit_axis(
    feature_id: u32,
    direction: cadmpeg_ir::scalar::NonzeroVector3,
) -> Result<cadmpeg_ir::scalar::UnitVector3, cadmpeg_core::CodecError> {
    let Some(axis) = cadmpeg_ir::scalar::UnitVector3::new(direction.get()) else {
        return Err(cadmpeg_core::CodecError::malformed(format!(
            "feature {feature_id} revolution axis direction does not have unit length"
        )));
    };
    Ok(axis)
}

fn directrix_parameter_range(
    offset: usize,
    knots: &[f64],
) -> Result<[f64; 2], cadmpeg_core::CodecError> {
    let Some((first, last)) = knots.first().zip(knots.last()) else {
        return Err(cadmpeg_core::CodecError::malformed(format!(
            "FeatDefs saved spline at offset {offset} has no knots"
        )));
    };
    Ok([*first, *last])
}

fn insert_generating_segment_id(ids: &mut BTreeSet<u32>, id: u32) {
    ids.insert(id);
}

pub(in super::super) fn transfer_resolved_revolution_surfaces(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    let counts = definition_id_counts(scan);
    let mut transferred = 0_usize;
    for definition in &scan.features.definitions {
        let Some(feature_id) = definition.identity.owner_feature_id() else {
            continue;
        };
        let Some(section) = definition.section_3d.as_ref() else {
            continue;
        };
        if feature_recipe(scan, feature_id)
            != Some(crate::feature::operations::FeatureRecipeKind::Revolve)
            || definition
                .segments
                .as_ref()
                .is_none_or(|table| table.rows.len() == 0)
            || exactly_one(
                scan.features
                    .definitions
                    .iter()
                    .filter(|other| other.identity.id() == definition.identity.id()),
            )
            .is_none()
            || unique_feature_section_transform(
                &scan.features.section_transforms,
                definition.identity.id(),
                section.offset,
            )
            .is_some()
        {
            continue;
        }
        losses.push(crate::loss::CreoLossCode::FeatureSurfaceOperationIncomplete.note(format!(
            "Feature {feature_id} has no resolved section placement; its section remains native and its model-space profile is unresolved"
        )).with_entity(crate::identity::text(&crate::identity::MODEL_FEATURE, feature_id)));
    }
    let resolved_sections = source_carriers.resolved_sections();
    for transform in unique_section_transforms(&scan.features.section_transforms) {
        let Some(feature_id) = transform.feature_id else {
            continue;
        };
        if feature_recipe(scan, feature_id)
            != Some(crate::feature::operations::FeatureRecipeKind::Revolve)
        {
            continue;
        }
        if unique_feature_revolution_extent(&scan.features.revolution_extents, feature_id).is_none()
        {
            continue;
        }
        let Some(definition) =
            unique_feature_definition_for_transform(&scan.features.definitions, transform)
        else {
            continue;
        };
        let extent = feature_revolution_extent(scan, feature_id);
        let Some(axis) = revolution_axis_for_transfer(
            ctx,
            scan,
            ir,
            source_carriers,
            feature_id,
            (definition, transform),
            extent,
        )?
        else {
            continue;
        };
        let points = crate::decode::source_carriers::resolved_points_in_cache(
            resolved_sections.as_deref(),
            ctx,
            definition,
        )?;
        let mut generating_ids = BTreeSet::new();
        for id in definition
            .trim_entities
            .iter()
            .flat_map(|table| &table.rows)
            .filter_map(|row| trim_segment_id(definition, row))
        {
            insert_generating_segment_id(&mut generating_ids, id);
        }
        let Some(sketch_id) = model_sketch_id_with_counts(&counts, definition) else {
            continue;
        };
        let segments = definition
            .segments
            .as_ref()
            .filter(|table| table.is_complete())
            .map(|_| section_segment_rows(definition))
            .unwrap_or_default();
        if let Some(section) = source_carriers.section(&sketch_id) {
            for id in profile_segment_ids(&sketch_id, &segments, &section.profiles) {
                insert_generating_segment_id(&mut generating_ids, id);
            }
        }
        let arc_bindings = match definition.order_table.as_ref() {
            None => BTreeMap::new(),
            Some(order) => ordered_family_surface_bindings_for_feature(
                &scan.surfaces.rows,
                feature_id,
                &scan.features.entity_tables,
                order,
                segments
                    .iter()
                    .filter(|segment| {
                        generating_ids.contains(&segment.external_id)
                            && matches!(
                                segment.kind,
                                crate::feature::definitions::FeatureSegmentKind::Arc(_)
                            )
                    })
                    .map(|segment| segment.external_id),
                crate::surface::SurfaceKind::TorusOrSphere,
            ),
        };
        let unique_saved_ids = unique_saved_section_internal_ids(definition);
        let ambiguous_segment_ids = ambiguous_section_segment_external_ids(definition);
        let spline_bindings = match definition.order_table.as_ref() {
            None => BTreeMap::new(),
            Some(order) => ordered_family_surface_bindings_for_feature(
                &scan.surfaces.rows,
                feature_id,
                &scan.features.entity_tables,
                order,
                saved_section_entities(definition).filter_map(|entity| match entity {
                    crate::feature::definitions::FeatureSavedEntity::Spline(spline) => {
                        saved_section_external_id(
                            order,
                            &unique_saved_ids,
                            &ambiguous_segment_ids,
                            spline.entity_id?,
                        )
                    }
                    _ => None,
                }),
                crate::surface::SurfaceKind::Spline,
            ),
        };
        for segment in segments
            .iter()
            .filter(|segment| generating_ids.contains(&segment.external_id))
        {
            let Some(geometry) = resolved_section_segment_geometry(definition, &points, segment)
            else {
                continue;
            };
            let Some(surface) = revolved_section_surface(transform, &geometry, &axis) else {
                continue;
            };
            let native_surface = match segment.kind {
                crate::feature::definitions::FeatureSegmentKind::Line(_) => {
                    definition.order_table.as_ref().and_then(|order| {
                        ordered_analytic_surface_id_for_feature(
                            &scan.surfaces.rows,
                            &scan.features.entity_tables,
                            feature_id,
                            order,
                            segment.external_id,
                            &surface,
                        )
                    })
                }
                crate::feature::definitions::FeatureSegmentKind::Arc(_) => {
                    arc_bindings.get(&segment.external_id).copied()
                }
                crate::feature::definitions::FeatureSegmentKind::Point(_) => None,
            };
            let surface_id = if let Some(id) = native_surface {
                crate::identity::compose_checked::<SurfaceId>(
                    &crate::identity::VISIBGEOM_SURFACE,
                    id,
                )?
            } else {
                crate::decode::sweep::feature_brep_identity(
                    &crate::identity::FEATURE_REVOLUTION_SURFACE,
                    feature_id,
                    format_args!("segment{}", segment.external_id),
                )?
            };
            let object = match native_surface {
                Some(id) => format!("VisibGeom:{id}"),
                None => format!(
                    "FeatDefs:revolution#{feature_id}:segment{}",
                    segment.external_id
                ),
            };
            transferred = transferred
                .checked_add(usize::from(source_carriers.admit_row_surface(
                    ctx,
                    ir,
                    annotations,
                    surface_id,
                    surface,
                    CarrierRecord {
                        section: "FeatDefs",
                        offset: segment.offset,
                        tag: "evaluated_analytic_revolution_surface",
                        object: format_args!("{object}"),
                    },
                )?))
                .ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("Creo revolution surface count overflows")
                })?;
        }
        if let Some(order) = definition.order_table.as_ref() {
            for (internal_id, section_geometry, offset) in
                saved_section_entities(definition).filter_map(saved_section_entity_geometry)
            {
                let Some(external_id) = saved_section_external_id(
                    order,
                    &unique_saved_ids,
                    &ambiguous_segment_ids,
                    internal_id,
                ) else {
                    continue;
                };
                let Some(surface) = revolved_section_surface(transform, &section_geometry, &axis)
                else {
                    continue;
                };
                let Some(native_surface) = ordered_analytic_surface_id_for_feature(
                    &scan.surfaces.rows,
                    &scan.features.entity_tables,
                    feature_id,
                    order,
                    external_id,
                    &surface,
                ) else {
                    continue;
                };
                let surface_id = crate::identity::compose_checked::<SurfaceId>(
                    &crate::identity::VISIBGEOM_SURFACE,
                    native_surface,
                )?;
                transferred = transferred
                    .checked_add(usize::from(source_carriers.admit_row_surface(
                        ctx,
                        ir,
                        annotations,
                        surface_id,
                        surface,
                        CarrierRecord {
                            section: "FeatDefs",
                            offset,
                            tag: "evaluated_saved_analytic_revolution_surface",
                            object: format_args!("VisibGeom:{native_surface}"),
                        },
                    )?))
                    .ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed(
                            "Creo revolution surface count overflows",
                        )
                    })?;
            }
        }
        let repeated = crate::decode::sweep::surfaces::repeated_saved_spline_entity_ids(definition);
        for spline in saved_section_entities(definition).filter_map(|entity| match entity {
            crate::feature::definitions::FeatureSavedEntity::Spline(spline) => Some(spline),
            _ => None,
        }) {
            let (curve_id, suffix) = crate::decode::sweep::surfaces::saved_spline_curve_id(
                &counts, definition, spline, &repeated,
            )?;
            let Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(directrix))) = exactly_one(
                ir.geometry
                    .curves
                    .iter()
                    .filter(|curve| curve.id == curve_id),
            )
            .map(|curve| source_carriers.curve_geometry(curve)) else {
                continue;
            };
            let directrix_knots = directrix
                .knots()
                .first()
                .zip(directrix.knots().last())
                .map(|(lower, upper)| [*lower, *upper]);
            let mut refusal = crate::lane_refusal::LaneRefusals::new();
            let surface = revolved_nurbs_surface(
                directrix,
                &axis,
                &format_args!(
                    "feature {feature_id} saved spline at offset {}",
                    spline.offset
                ),
                &mut refusal,
            );
            let refused = refusal.take_records();
            let Some(surface) = surface.filter(|_| refused.is_empty()) else {
                for record in &refused {
                    losses.push(
                        crate::loss::CreoLossCode::FeatureSurfaceOperationIncomplete
                            .note(format!(
                                "Feature {feature_id} states a revolved saved spline at offset {} \
                             that forms no surface carrier: {record}",
                                spline.offset
                            ))
                            .with_entity(crate::identity::text(
                                &crate::identity::MODEL_FEATURE,
                                feature_id,
                            )),
                    );
                }
                continue;
            };
            let native_surface = definition
                .order_table
                .as_ref()
                .and_then(|order| {
                    saved_section_external_id(
                        order,
                        &unique_saved_ids,
                        &ambiguous_segment_ids,
                        spline.entity_id?,
                    )
                })
                .and_then(|external_id| spline_bindings.get(&external_id).copied());
            let Some(native_surface) = native_surface else {
                continue;
            };
            let surface_id = crate::identity::compose_checked::<SurfaceId>(
                &crate::identity::VISIBGEOM_SURFACE,
                native_surface,
            )?;
            let procedural_id: ProceduralSurfaceId = crate::decode::sweep::feature_brep_identity(
                &crate::identity::FEATURE_REVOLUTION_CONSTRUCTION,
                feature_id,
                suffix,
            )?;
            if !source_carriers.admit_row_surface(
                ctx,
                ir,
                annotations,
                surface_id.clone(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
                CarrierRecord {
                    section: "FeatDefs",
                    offset: spline.offset,
                    tag: "evaluated_revolution_surface",
                    object: format_args!("VisibGeom:{native_surface}"),
                },
            )? {
                continue;
            }
            annotate(
                annotations,
                &procedural_id,
                "FeatDefs",
                cadmpeg_core::decode::u64_from_index(spline.offset),
                "revolution_surface_construction",
                Exactness::Derived,
            )?;
            source_carriers.admit_procedural(
                ir,
                &surface_id,
                cadmpeg_ir::geometry::surface_payloads::RevolutionSurfaceConstruction::try_new(
                    curve_id,
                    (
                        axis.origin,
                        revolution_unit_axis(feature_id, axis.direction)?,
                    ),
                    [0.0, std::f64::consts::TAU],
                    None,
                    directrix_parameter_range(
                        spline.offset,
                        directrix_knots
                            .as_ref()
                            .map_or(&[][..], |knots| knots.as_slice()),
                    )?
                    .into(),
                    false,
                    None,
                )
                .map(|admitted_payload| {
                    ProceduralSurface::new(
                        procedural_id,
                        ProceduralSurfaceDefinition::Revolution(admitted_payload),
                        None,
                    )
                })
                .map_err(cadmpeg_core::CodecError::malformed)?,
            )?;
            transferred = transferred.checked_add(1_usize).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("Creo revolution surface count overflows")
            })?;
        }
    }
    Ok(transferred)
}

#[cfg(test)]
mod tests;

type VertexOrbit = (CurveId, CurveGeometry, usize, String);

fn admit_vertex_orbit_curves(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
    orbits: Vec<VertexOrbit>,
    tag: &'static str,
) -> Result<usize, cadmpeg_core::CodecError> {
    let mut transferred = 0_usize;
    for (id, geometry, offset, object) in orbits {
        transferred = transferred
            .checked_add(usize::from(source_carriers.admit_row_curve(
                ctx,
                ir,
                annotations,
                id,
                geometry,
                CarrierRecord {
                    section: "FeatDefs",
                    offset,
                    tag,
                    object: format_args!("{object}"),
                },
            )?))
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("Creo vertex orbit curve count overflows")
            })?;
    }
    Ok(transferred)
}

fn resolved_vertex_orbit_curves<S>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    source_carriers: &SourceUnitCarriers,
    namespace: &cadmpeg_ir::ids::IdentityNamespace,
    label_kind: &str,
    mut prepare: impl FnMut(
        u32,
        &crate::feature::definitions::FeatureDefinition,
        &crate::placement::FeatureSectionTransform,
    ) -> Result<Option<S>, cadmpeg_core::CodecError>,
    build_curve: impl Fn(
        &crate::placement::FeatureSectionTransform,
        [f64; 2],
        &S,
    ) -> Result<Option<CurveGeometry>, cadmpeg_core::CodecError>,
) -> Result<Vec<VertexOrbit>, cadmpeg_core::CodecError> {
    let counts = definition_id_counts(scan);
    let mut pending = Vec::new();
    for transform in unique_section_transforms(&scan.features.section_transforms) {
        let Some(feature_id) = transform.feature_id else {
            continue;
        };
        let Some(definition) =
            unique_feature_definition_for_transform(&scan.features.definitions, transform)
        else {
            continue;
        };
        let Some(state) = prepare(feature_id, definition, transform)? else {
            continue;
        };
        let Some(sketch_id) = model_sketch_id_with_counts(&counts, definition) else {
            continue;
        };
        for (profile_index, vertices) in
            connected_sketch_profile_vertices(ctx, source_carriers, &sketch_id)?
        {
            for (vertex_index, point) in vertices.iter().enumerate() {
                let Some(geometry) = build_curve(transform, *point, &state)? else {
                    continue;
                };
                pending.push((
                    compose_checked::<CurveId>(
                        namespace,
                        format_args!(
                            "{feature_id}:profile{profile_index}:vertex{vertex_index}"
                        ),
                    )?,
                    geometry,
                    transform.offset,
                    format!(
                        "FeatDefs:{label_kind}#{feature_id}:profile{profile_index}:vertex{vertex_index}"
                    ),
                ));
            }
        }
    }
    Ok(pending)
}

pub(in super::super) fn transfer_resolved_revolution_vertex_orbit_curves(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    let orbits = resolved_vertex_orbit_curves(
        ctx,
        scan,
        source_carriers,
        &FEATURE_REVOLUTION_VERTEX_ORBIT,
        "revolution",
        |feature_id, definition, transform| {
            if feature_recipe(scan, feature_id)
                != Some(crate::feature::operations::FeatureRecipeKind::Revolve)
            {
                return Ok(None);
            }
            let extent = feature_revolution_extent(scan, feature_id);
            revolution_axis_for_transfer(
                ctx,
                scan,
                ir,
                source_carriers,
                feature_id,
                (definition, transform),
                extent,
            )
        },
        |transform, point, axis| {
            revolved_section_circle(transform, point, axis)
                .map(CurveGeometry::try_from)
                .transpose()
                .map_err(cadmpeg_core::CodecError::malformed)
        },
    )?;
    admit_vertex_orbit_curves(
        ctx,
        ir,
        annotations,
        source_carriers,
        orbits,
        "evaluated_revolution_profile_vertex_orbit",
    )
}

pub(in super::super) fn transfer_resolved_extrusion_vertex_orbit_curves(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    let schema_classes = crate::decode::sketch_transfer::recipe::FeatureSchemaClasses::new(scan);
    let orbits = resolved_vertex_orbit_curves(
        ctx,
        scan,
        source_carriers,
        &FEATURE_EXTRUSION_VERTEX_ORBIT,
        "extrusion",
        |feature_id, _, _| {
            Ok(
                feature_allows_linear_extrusion_with(scan, &schema_classes, feature_id)
                    .then_some(()),
            )
        },
        |transform, point, ()| Ok(extruded_section_line(transform, point)),
    )?;
    admit_vertex_orbit_curves(
        ctx,
        ir,
        annotations,
        source_carriers,
        orbits,
        "evaluated_extrusion_profile_vertex_orbit",
    )
}

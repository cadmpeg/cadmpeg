// SPDX-License-Identifier: Apache-2.0
//! Positional spheres, tori, extrusion planes, and tabulated cylinders.

use crate::feature::schema::SchemaClass;
use crate::vecmath::normalize;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::{AnnotationBuilder, Exactness, SourceObjectAssociation};

use crate::container::ContainerScan;

use super::super::feature_history::round::{
    paired_five_coordinate_sphere_center, round_constant_radius, unique_surface_parameter_record,
};
use super::super::native::annotate;
use super::super::sweep::nurbs::{extruded_nurbs_surface, placed_tabulated_cylinder_directrix};
use super::super::uniqueness::{exactly_one, UniqueById};
use crate::decode::sketch_transfer::recipe::FeatureSchemaClasses;
use crate::decode::source_carriers::SourceUnitCarriers;

use super::prototypes::{prototype_scalar, unique_surface_prototype_associations};

pub(in super::super) fn transfer_paired_envelope_spheres(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    if scan.framing.layout != crate::container::Layout::Nd {
        return Ok(0);
    }
    let mut transferred = 0;
    let associations = unique_surface_prototype_associations(scan)?
        .into_iter()
        .map(|(prototype, row, section, frame)| (prototype.record(), row, section, frame))
        .collect::<Vec<_>>();
    for (prototype, associated_row, section, (frame_start, frame_end)) in &associations {
        if !matches!(
            prototype.family,
            crate::surface::SurfacePrototypeFamily::Torus(_)
        ) || prototype_scalar(prototype, "radius1") != Some(0.0)
        {
            continue;
        }
        let Some(radius) = prototype_scalar(prototype, "radius2")
            .filter(|radius| radius.is_finite() && *radius > 0.0)
        else {
            continue;
        };
        let associated_prototype_count = associations
            .iter()
            .filter(|(candidate, candidate_row, _, candidate_frame)| {
                matches!(
                    candidate.family,
                    crate::surface::SurfacePrototypeFamily::Torus(_)
                ) && candidate_row.feature_id == associated_row.feature_id
                    && candidate_frame == &(*frame_start, *frame_end)
            })
            .count();
        if associated_prototype_count != 1 {
            continue;
        }
        let mut rows = scan.surfaces.rows.iter().filter(|row| {
            row.offset >= *frame_start
                && row.offset < *frame_end
                && row.feature_id == associated_row.feature_id
                && row.kind == crate::surface::SurfaceKind::TorusOrSphere
        });
        let (Some(first_row), Some(second_row), None) = (rows.next(), rows.next(), rows.next())
        else {
            continue;
        };
        let envelopes = [first_row, second_row].map(|row| {
            unique_surface_parameter_record(scan, row)?.type26_five_coordinate_envelope()
        });
        let [Some(first_envelope), Some(second_envelope)] = envelopes else {
            continue;
        };
        let Some(center) =
            paired_five_coordinate_sphere_center([first_envelope, second_envelope], radius)
        else {
            continue;
        };
        for row in [first_row, second_row] {
            let id = crate::identity::compose_checked::<SurfaceId>(
                &crate::identity::VISIBGEOM_SURFACE,
                row.id,
            )?;
            if ir.geometry.surfaces.iter().any(|surface| surface.id == id) {
                continue;
            }
            let Ok(sphere_surface) = cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                Point3::from(center),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            ) else {
                continue;
            };
            annotate(
                annotations,
                &id,
                section.name(),
                cadmpeg_core::decode::u64_from_index(row.offset),
                "paired_type26_sphere_envelope",
                Exactness::Derived,
            )?;
            ctx.charge_entities(1, "admit Creo model surfaces")?;
            source_carriers.admit_surface(
                ctx,
                ir,
                Surface {
                    id,
                    geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
                        sphere_surface,
                    )),
                    source_object: Some(SourceObjectAssociation {
                        geometry_role: None,
                        format: cadmpeg_ir::codec_id!("creo"),
                        object_id: crate::identity::source_object_id_checked(format_args!(
                            "{}:{}",
                            section.name(),
                            row.id
                        ))?,
                        instance_path: Vec::new(),
                    }),
                },
            )?;
            transferred += 1;
        }
    }
    Ok(transferred)
}

#[cfg(test)]
mod tests;

pub(in super::super) fn transfer_positional_tori(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    let schema_classes = FeatureSchemaClasses::new(scan);
    let parameters = UniqueById::new(&scan.surfaces.parameters, |record| record.surface_id);
    let rows = UniqueById::new(&scan.surfaces.rows, |row| row.id);
    let mut round_feature_ids = BTreeSet::new();
    for row in &scan.surfaces.rows {
        if row.kind == crate::surface::SurfaceKind::TorusOrSphere
            && schema_classes.get(row.feature_id) == Some(SchemaClass::Round)
        {
            round_feature_ids.insert(row.feature_id);
        }
    }
    let mut constant_round_feature_ids = BTreeSet::new();
    for feature_id in round_feature_ids {
        if round_constant_radius(ctx, scan, ir, source_carriers, feature_id)?.is_some() {
            constant_round_feature_ids.insert(feature_id);
        }
    }
    let mut transferred = 0;
    for record in &scan.surfaces.parameters {
        let Some(row) = rows.get(record.surface_id) else {
            continue;
        };
        if row.kind != crate::surface::SurfaceKind::TorusOrSphere
            || parameters
                .get(record.surface_id)
                .is_none_or(|unique| unique.offset != record.offset)
        {
            continue;
        }
        // Class-913 type-26 rows can be rolling-radius samples from the same
        // generated round family. A positional torus frame is a neutral
        // carrier only after the complete family proves one constant radius.
        let inline_non_plane = record.has_inline_non_plane_envelope()
            || record.has_inline_non_plane_local_system_suffix(ctx)?;
        if row.kind == crate::surface::SurfaceKind::TorusOrSphere
            && schema_classes.get(row.feature_id) == Some(SchemaClass::Round)
            && !constant_round_feature_ids.contains(&row.feature_id)
            && !inline_non_plane
        {
            continue;
        }
        let Some(frame) = record.positional_torus_frame() else {
            continue;
        };
        let id = crate::identity::compose_checked::<SurfaceId>(
            &crate::identity::VISIBGEOM_SURFACE,
            row.id,
        )?;
        if ir.geometry.surfaces.iter().any(|surface| surface.id == id) {
            continue;
        }
        let Some(section) = scan
            .framing
            .sections
            .iter()
            .find(|section| section.contains(row.offset))
        else {
            continue;
        };
        let center = frame.frame().finite_origin();
        let placement = frame.frame().orthonormal_frame();
        let minor_radius = frame.minor_radius().into();
        let geometry = if let Ok(major_radius) =
            cadmpeg_ir::scalar::PositiveLength::try_from(frame.major_radius())
        {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
                cadmpeg_ir::geometry::analytic::TorusSurface::new(
                    center,
                    placement,
                    major_radius,
                    minor_radius,
                ),
            ))
        } else {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
                cadmpeg_ir::geometry::analytic::SphereSurface::new(center, placement, minor_radius),
            ))
        };
        annotate(
            annotations,
            &id,
            section.name(),
            cadmpeg_core::decode::u64_from_index(row.offset),
            "positional_torus_frame",
            Exactness::Derived,
        )?;
        ctx.charge_entities(1, "admit Creo model surfaces")?;
        source_carriers.admit_surface(
            ctx,
            ir,
            Surface {
                id,
                geometry,
                source_object: Some(SourceObjectAssociation {
                    geometry_role: None,
                    format: cadmpeg_ir::codec_id!("creo"),
                    object_id: crate::identity::source_object_id_checked(format_args!(
                        "{}:{}",
                        section.name(),
                        row.id
                    ))?,
                    instance_path: Vec::new(),
                }),
            },
        )?;
        transferred += 1;
    }
    Ok(transferred)
}

pub(in super::super) fn transfer_positional_line_extrusion_planes(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    let parameters = UniqueById::new(&scan.surfaces.parameters, |record| record.surface_id);
    let rows = UniqueById::new(&scan.surfaces.rows, |row| row.id);
    let mut replay_bound_surfaces = BTreeSet::new();
    for replay in &scan.curves.tabulated_cylinder_replays {
        replay_bound_surfaces.insert(replay.surface_id);
    }
    let mut transferred = 0;
    for record in &scan.surfaces.parameters {
        if replay_bound_surfaces.contains(&record.surface_id) {
            continue;
        }
        if parameters
            .get(record.surface_id)
            .is_none_or(|unique| unique.offset != record.offset)
        {
            continue;
        }
        if rows.get(record.surface_id).is_none() {
            continue;
        }
        let Some(frame) = record.line_extrusion_frame() else {
            continue;
        };
        let directrix =
            std::array::from_fn(|axis| frame.directrix[1][axis] - frame.directrix[0][axis]);
        let (Some(_direction), Some(u_axis), Some(normal)) = (
            normalize(frame.direction),
            normalize(directrix),
            normalize(<[f64; 3]>::from(
                cadmpeg_ir::math::Vector3::from(directrix)
                    .cross(cadmpeg_ir::math::Vector3::from(frame.direction)),
            )),
        ) else {
            continue;
        };
        let surface_id = crate::identity::compose_checked::<SurfaceId>(
            &crate::identity::VISIBGEOM_SURFACE,
            record.surface_id,
        )?;
        if ir
            .geometry
            .surfaces
            .iter()
            .any(|surface| surface.id == surface_id)
        {
            continue;
        }
        let curve_id = crate::identity::compose_checked::<CurveId>(
            &crate::identity::VISIBGEOM_SURFACE_DIRECTRIX,
            record.surface_id,
        )?;
        let procedural_id = crate::identity::compose_checked::<ProceduralSurfaceId>(
            &crate::identity::VISIBGEOM_SURFACE_EXTRUSION,
            record.surface_id,
        )?;
        let Ok(line_curve) = cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::from(frame.directrix[0]),
            Vector3::from(u_axis),
        ) else {
            continue;
        };
        let Ok(plane_surface) = cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::from(frame.directrix[0]),
            Vector3::from(normal),
            Vector3::from(u_axis),
        ) else {
            continue;
        };
        annotate(
            annotations,
            &curve_id,
            "VisibGeom",
            cadmpeg_core::decode::u64_from_index(record.body_offset),
            "positional_line_extrusion_directrix",
            Exactness::Derived,
        )?;
        annotate(
            annotations,
            &surface_id,
            "VisibGeom",
            cadmpeg_core::decode::u64_from_index(record.body_offset),
            "positional_line_extrusion_plane",
            Exactness::Derived,
        )?;
        annotate(
            annotations,
            &procedural_id,
            "VisibGeom",
            cadmpeg_core::decode::u64_from_index(record.body_offset),
            "positional_line_extrusion_construction",
            Exactness::Derived,
        )?;
        ctx.charge_entities(1, "admit Creo model curves")?;
        source_carriers.admit_curve(
            ctx,
            ir,
            Curve {
                parameter_range: None,
                id: curve_id.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)),
                source_object: Some(SourceObjectAssociation {
                    geometry_role: None,
                    format: cadmpeg_ir::codec_id!("creo"),
                    object_id: crate::identity::source_object_id_checked(format_args!(
                        "VisibGeom:surface_directrix#{}",
                        record.surface_id
                    ))?,
                    instance_path: Vec::new(),
                }),
            },
        )?;
        ctx.charge_entities(1, "admit Creo model surfaces")?;
        source_carriers.admit_surface(
            ctx,
            ir,
            Surface {
                id: surface_id.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)),
                source_object: Some(SourceObjectAssociation {
                    geometry_role: None,
                    format: cadmpeg_ir::codec_id!("creo"),
                    object_id: crate::identity::source_object_id_checked(format_args!(
                        "VisibGeom:{}",
                        record.surface_id
                    ))?,
                    instance_path: Vec::new(),
                }),
            },
        )?;
        source_carriers.admit_procedural_surface(
            ir,
            &surface_id,
            cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
                curve_id,
                None,
                Vector3::from(frame.direction),
                None,
                None,
            )
            .map(|admitted_payload| {
                ProceduralSurface::new(
                    procedural_id,
                    ProceduralSurfaceDefinition::Extrusion(admitted_payload),
                    None,
                )
            })
            .map_err(cadmpeg_core::CodecError::malformed)?,
        )?;
        transferred += 1;
    }
    Ok(transferred)
}

fn section_contains_offset(section: &crate::container::Section, offset: usize) -> bool {
    section.contains(offset)
}

/// Report every refused tabulated-cylinder lane against the row that stated it.
fn note_tabulated_cylinder_refusals(
    surface_id: u32,
    replay_offset: usize,
    lane: &str,
    refused: &[String],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    for record in refused {
        let message = format!(
            "VisibGeom surface row {surface_id} states a tabulated-cylinder replay at offset \
         {replay_offset} whose {lane} lane forms no carrier: {record}"
        );
        losses.push(crate::loss::CreoLossCode::VisibGeomSurfaceUntransferred.note(message));
    }
}

fn unique_tabulated_cylinder_prototype<'a>(
    scan: &'a ContainerScan<'_>,
    replay: &crate::surface::TabulatedCylinderCurveReplay,
) -> Option<&'a crate::surface::SurfacePrototypeRecord> {
    let section = exactly_one(
        scan.framing
            .sections
            .iter()
            .filter(|section| section_contains_offset(section, replay.surface_row_offset)),
    )?;
    exactly_one(scan.surfaces.prototype_records.iter().filter(|record| {
        section_contains_offset(section, record.offset)
            && record.tabulated_cylinder_control_point_ids() == Some(replay.control_point_ids)
    }))
}

/// Transfer one exact extrusion carrier per tabulated-cylinder spline replay.
///
/// A refused directrix or extrusion lane leaves the surface row without a
/// carrier, which the model carries, so it is a loss note naming the
/// `VisibGeom` surface row and the replay offset.
pub(in super::super) fn transfer_tabulated_cylinder_spline_extrusions(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    let parameters = UniqueById::new(&scan.surfaces.parameters, |record| record.surface_id);
    let rows = UniqueById::new(&scan.surfaces.rows, |row| row.id);
    let mut replay_counts = BTreeMap::<u32, usize>::new();
    for replay in &scan.curves.tabulated_cylinder_replays {
        *replay_counts.entry(replay.surface_id).or_default() += 1;
    }
    let mut transferred = 0;
    for replay in &scan.curves.tabulated_cylinder_replays {
        if replay_counts.get(&replay.surface_id) != Some(&1) {
            continue;
        }
        let Some(row) = rows.get(replay.surface_id) else {
            continue;
        };
        if row.kind
            != crate::surface::SurfaceKind::Extrusion(
                crate::surface::ExtrusionVariant::TabulatedCylinder,
            )
            || row.offset != replay.surface_row_offset
        {
            continue;
        }
        let Some(parameters) = parameters.get(replay.surface_id) else {
            continue;
        };
        let chart_origin = unique_tabulated_cylinder_prototype(scan, replay)
            .and_then(crate::surface::SurfacePrototypeRecord::tabulated_cylinder_chart_origin);
        let mut refusal = crate::lane_refusal::LaneRefusals::new();
        let directrix =
            placed_tabulated_cylinder_directrix(replay, parameters, chart_origin, &mut refusal);
        let refused = refusal.take_records();
        let Some((directrix, sweep)) = directrix.filter(|_| refused.is_empty()) else {
            note_tabulated_cylinder_refusals(
                replay.surface_id,
                replay.offset,
                "directrix",
                &refused,
                losses,
            );
            continue;
        };
        let mut refusal = crate::lane_refusal::LaneRefusals::new();
        let surface = extruded_nurbs_surface(
            &directrix,
            sweep,
            &format_args!(
                "VisibGeom surface row {} tabulated-cylinder replay at offset {}",
                replay.surface_id, replay.offset
            ),
            &mut refusal,
        );
        let refused = refusal.take_records();
        let Some(surface) = surface.filter(|_| refused.is_empty()) else {
            note_tabulated_cylinder_refusals(
                replay.surface_id,
                replay.offset,
                "extrusion",
                &refused,
                losses,
            );
            continue;
        };
        let curve_id = crate::identity::compose_checked::<CurveId>(
            &crate::identity::VISIBGEOM_TABULATED_DIRECTRIX,
            replay.surface_id,
        )?;
        let surface_id = crate::identity::compose_checked::<SurfaceId>(
            &crate::identity::VISIBGEOM_SURFACE,
            replay.surface_id,
        )?;
        if ir
            .geometry
            .surfaces
            .iter()
            .any(|surface| surface.id == surface_id)
        {
            continue;
        }
        let procedural_id = crate::identity::compose_checked::<ProceduralSurfaceId>(
            &crate::identity::VISIBGEOM_TABULATED_EXTRUSION,
            replay.surface_id,
        )?;
        annotate(
            annotations,
            &curve_id,
            "VisibGeom",
            cadmpeg_core::decode::u64_from_index(replay.offset),
            "tabulated_cylinder_directrix",
            Exactness::Derived,
        )?;
        annotate(
            annotations,
            &surface_id,
            "VisibGeom",
            cadmpeg_core::decode::u64_from_index(replay.surface_row_offset),
            "tabulated_cylinder_surface",
            Exactness::Derived,
        )?;
        annotate(
            annotations,
            &procedural_id,
            "VisibGeom",
            cadmpeg_core::decode::u64_from_index(replay.surface_row_offset),
            "tabulated_cylinder_extrusion",
            Exactness::Derived,
        )?;
        ctx.charge_entities(1, "admit Creo model curves")?;
        source_carriers.admit_curve(
            ctx,
            ir,
            Curve {
                parameter_range: None,
                id: curve_id.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(directrix)),
                source_object: Some(SourceObjectAssociation {
                    geometry_role: None,
                    format: cadmpeg_ir::codec_id!("creo"),
                    object_id: crate::identity::source_object_id_checked(format_args!(
                        "VisibGeom:curve#{}",
                        replay.curve_id
                    ))?,
                    instance_path: Vec::new(),
                }),
            },
        )?;
        ctx.charge_entities(1, "admit Creo model surfaces")?;
        source_carriers.admit_surface(
            ctx,
            ir,
            Surface {
                id: surface_id.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
                source_object: Some(SourceObjectAssociation {
                    geometry_role: None,
                    format: cadmpeg_ir::codec_id!("creo"),
                    object_id: crate::identity::source_object_id_checked(format_args!(
                        "VisibGeom:{}",
                        replay.surface_id
                    ))?,
                    instance_path: Vec::new(),
                }),
            },
        )?;
        source_carriers.admit_procedural_surface(
            ir,
            &surface_id,
            cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
                curve_id,
                Some([0.0, 1.0]),
                Vector3::from(sweep),
                None,
                None,
            )
            .map(|admitted_payload| {
                ProceduralSurface::new(
                    procedural_id,
                    ProceduralSurfaceDefinition::Extrusion(admitted_payload),
                    None,
                )
            })
            .map_err(cadmpeg_core::CodecError::malformed)?,
        )?;
        transferred += 1;
    }
    Ok(transferred)
}

fn admit_ruled_arc_z_rail(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
    record: &crate::surface::SurfaceParameterRecord,
    rail_index: usize,
    rail: crate::surface::PositionalRuledArcZRail,
) -> Result<CurveId, cadmpeg_core::CodecError> {
    let surface_id = record.surface_id;
    let body_offset = record.body_offset;
    let curve_id = crate::identity::compose_checked::<CurveId>(
        &crate::identity::VISIBGEOM_RULED_RAIL,
        format_args!("{surface_id}:{rail_index}"),
    )?;
    let frame = cadmpeg_ir::units::OrthonormalFrame3::from_units(rail.axis, rail.ref_direction)
        .ok_or_else(|| {
            cadmpeg_core::CodecError::malformed(
                "CircleCurve.axis/ref_direction must form an orthonormal frame",
            )
        })?;
    let parameter_range =
        cadmpeg_ir::topology::IncreasingParameterInterval::new([rail.t0, rail.t1]).ok_or_else(
            || {
                cadmpeg_core::CodecError::malformed(
                    "positional ruled rail requires strictly increasing parameter range",
                )
            },
        )?;
    annotate(
        annotations,
        &curve_id,
        "VisibGeom",
        cadmpeg_core::decode::u64_from_index(body_offset),
        "positional_ruled_arc_z_rail",
        Exactness::Derived,
    )?;
    ctx.charge_entities(1, "admit Creo model curves")?;
    source_carriers.admit_curve(
        ctx,
        ir,
        Curve {
            parameter_range: Some(parameter_range),
            id: curve_id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                cadmpeg_ir::geometry::analytic::CircleCurve::new(rail.center, frame, rail.radius),
            )),
            source_object: Some(SourceObjectAssociation {
                geometry_role: None,
                format: cadmpeg_ir::codec_id!("creo"),
                object_id: crate::identity::source_object_id_checked(format_args!(
                    "VisibGeom:ruled_rail#{surface_id}:{rail_index}"
                ))?,
                instance_path: Vec::new(),
            }),
        },
    )?;
    Ok(curve_id)
}

/// Transfer positional `0x2a` `ruled_srf` rows with two `arc_z` rails as
/// `ProceduralSurfaceDefinition::Ruled` surfaces.
pub(in super::super) fn transfer_positional_ruled_arc_z_surfaces(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    let parameters = UniqueById::new(&scan.surfaces.parameters, |record| record.surface_id);
    let rows = UniqueById::new(&scan.surfaces.rows, |row| row.id);
    let mut transferred = 0;
    for record in &scan.surfaces.parameters {
        if parameters
            .get(record.surface_id)
            .is_none_or(|unique| unique.offset != record.offset)
        {
            continue;
        }
        if rows.get(record.surface_id).is_none() {
            continue;
        }
        let Some(frame) = record.ruled_arc_z_frame() else {
            continue;
        };
        let surface_id = crate::identity::compose_checked::<SurfaceId>(
            &crate::identity::VISIBGEOM_SURFACE,
            record.surface_id,
        )?;
        if ir
            .geometry
            .surfaces
            .iter()
            .any(|surface| surface.id == surface_id)
        {
            continue;
        }
        let first_id = admit_ruled_arc_z_rail(
            ctx,
            ir,
            annotations,
            source_carriers,
            record,
            1,
            frame.first,
        )?;
        let second_id = admit_ruled_arc_z_rail(
            ctx,
            ir,
            annotations,
            source_carriers,
            record,
            2,
            frame.second,
        )?;
        let procedural_id = crate::identity::compose_checked::<ProceduralSurfaceId>(
            &crate::identity::VISIBGEOM_RULED_SURFACE,
            record.surface_id,
        )?;
        annotate(
            annotations,
            &surface_id,
            "VisibGeom",
            cadmpeg_core::decode::u64_from_index(record.body_offset),
            "positional_ruled_arc_z_surface",
            Exactness::Derived,
        )?;
        annotate(
            annotations,
            &procedural_id,
            "VisibGeom",
            cadmpeg_core::decode::u64_from_index(record.body_offset),
            "positional_ruled_arc_z_construction",
            Exactness::Derived,
        )?;
        ctx.charge_entities(1, "admit Creo model surfaces")?;
        source_carriers.admit_surface(
            ctx,
            ir,
            Surface {
                id: surface_id.clone(),
                geometry: SurfaceGeometry::Procedural {
                    construction: procedural_id.clone(),
                    cache: None,
                },
                source_object: Some(SourceObjectAssociation {
                    geometry_role: None,
                    format: cadmpeg_ir::codec_id!("creo"),
                    object_id: crate::identity::source_object_id_checked(format_args!(
                        "VisibGeom:{}",
                        record.surface_id
                    ))?,
                    instance_path: Vec::new(),
                }),
            },
        )?;
        source_carriers.admit_procedural_surface(
            ir,
            &surface_id,
            ProceduralSurface::new(
                procedural_id,
                ProceduralSurfaceDefinition::Ruled {
                    first: first_id,
                    second: second_id,
                    cache: None,
                },
                None,
            ),
        )?;
        transferred += 1;
    }
    Ok(transferred)
}

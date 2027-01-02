// SPDX-License-Identifier: Apache-2.0
//! Positional spheres, tori, extrusion planes, and tabulated cylinders.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::feature::schema::SchemaClass;
use crate::uniqueness::UniqueById;
use cadmpeg_core::decode::exactly_one;
use std::collections::BTreeSet;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use crate::container::ContainerScan;

use super::super::feature_history::round::{
    paired_five_coordinate_sphere_center, round_constant_radius, unique_surface_parameter_record,
};
use super::super::native::annotate;
use super::super::sweep::nurbs::{
    placed_tabulated_cylinder_directrix, tabulated_extruded_nurbs_surface,
};
use crate::decode::sketch_transfer::recipe::FeatureSchemaClasses;
use crate::decode::source_carriers::{CarrierRecord, SourceUnitCarriers};

use super::prototypes::{prototype_scalar, unique_surface_prototype_associations};

pub(super) fn add_transferred(
    total: &mut usize,
    delta: usize,
) -> Result<(), cadmpeg_core::CodecError> {
    *total = total.checked_add(delta).ok_or_else(|| {
        cadmpeg_core::CodecError::malformed("Creo surface transfer count overflows")
    })?;
    Ok(())
}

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
    let mut transferred = 0_usize;
    let associations = unique_surface_prototype_associations(scan)?
        .into_iter()
        .map(|(prototype, row, section, frame)| (prototype.record(), row, section, frame))
        .collect::<Vec<_>>();
    for (prototype, associated_row, section, frame) in &associations {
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
                    && candidate_frame == frame
            })
            .count();
        if associated_prototype_count != 1 {
            continue;
        }
        let mut rows = scan.surfaces.rows.iter().filter(|row| {
            frame.contains(&row.offset)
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
            let Ok(sphere_surface) = cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                Point3::from(center),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            ) else {
                continue;
            };
            add_transferred(
                &mut transferred,
                usize::from(source_carriers.admit_row_surface(
                    ctx,
                    ir,
                    annotations,
                    id,
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface)),
                    CarrierRecord {
                        section: section.name(),
                        offset: row.offset,
                        tag: "paired_type26_sphere_envelope",
                        object: format_args!("{}:{}", section.name(), row.id),
                    },
                )?),
            )?;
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
    let mut transferred = 0_usize;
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
        let inline_non_plane = record.has_inline_non_plane_envelope()
            || record.has_inline_non_plane_local_system_suffix(ctx)?
            || crate::surface::revolution::complete_rows::is_complete(record);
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
        add_transferred(
            &mut transferred,
            usize::from(source_carriers.admit_row_surface(
                ctx,
                ir,
                annotations,
                id,
                geometry,
                CarrierRecord {
                    section: section.name(),
                    offset: row.offset,
                    tag: "positional_torus_frame",
                    object: format_args!("{}:{}", section.name(), row.id),
                },
            )?),
        )?;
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
    let mut transferred = 0_usize;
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
        let Some([u_axis, normal]) = frame.plane_axes() else {
            continue;
        };
        let surface_id = crate::identity::compose_checked::<SurfaceId>(
            &crate::identity::VISIBGEOM_SURFACE,
            record.surface_id,
        )?;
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
        if !source_carriers.admit_row_surface(
            ctx,
            ir,
            annotations,
            surface_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)),
            CarrierRecord {
                section: "VisibGeom",
                offset: record.body_offset,
                tag: "positional_line_extrusion_plane",
                object: format_args!("VisibGeom:{}", record.surface_id),
            },
        )? {
            continue;
        }
        annotate(
            annotations,
            &procedural_id,
            "VisibGeom",
            cadmpeg_core::decode::u64_from_index(record.body_offset),
            "positional_line_extrusion_construction",
            Exactness::Derived,
        )?;
        source_carriers.admit_row_curve(
            ctx,
            ir,
            annotations,
            curve_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)),
            CarrierRecord {
                section: "VisibGeom",
                offset: record.body_offset,
                tag: "positional_line_extrusion_directrix",
                object: format_args!("VisibGeom:surface_directrix#{}", record.surface_id),
            },
        )?;
        source_carriers.admit_procedural(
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
        add_transferred(&mut transferred, 1)?;
    }
    Ok(transferred)
}

fn section_contains_offset(section: &crate::container::Section, offset: usize) -> bool {
    section.contains(offset)
}

fn note_tabulated_cylinder_refusals(
    surface_id: u32,
    replay_offset: usize,
    lane: &str,
    refused: &[String],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    for record in refused {
        crate::loss::CreoLossCode::VisibGeomSurfaceUntransferred.push(
            losses,
            format_args!(
                "VisibGeom surface row {surface_id} states a tabulated-cylinder replay at offset \
                 {replay_offset} whose {lane} lane forms no carrier: {record}"
            ),
        );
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
    let unique_replays = cadmpeg_core::decode::unique_keys(
        scan.curves
            .tabulated_cylinder_replays
            .iter()
            .map(|replay| replay.surface_id),
    );
    let mut transferred = 0_usize;
    for replay in &scan.curves.tabulated_cylinder_replays {
        if !unique_replays.contains(&replay.surface_id) {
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
        let surface = tabulated_extruded_nurbs_surface(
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
        let procedural_id = crate::identity::compose_checked::<ProceduralSurfaceId>(
            &crate::identity::VISIBGEOM_TABULATED_EXTRUSION,
            replay.surface_id,
        )?;
        if !source_carriers.admit_row_surface(
            ctx,
            ir,
            annotations,
            surface_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
            CarrierRecord {
                section: "VisibGeom",
                offset: replay.surface_row_offset,
                tag: "tabulated_cylinder_surface",
                object: format_args!("VisibGeom:{}", replay.surface_id),
            },
        )? {
            continue;
        }
        annotate(
            annotations,
            &procedural_id,
            "VisibGeom",
            cadmpeg_core::decode::u64_from_index(replay.surface_row_offset),
            "tabulated_cylinder_extrusion",
            Exactness::Derived,
        )?;
        source_carriers.admit_row_curve(
            ctx,
            ir,
            annotations,
            curve_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(directrix)),
            CarrierRecord {
                section: "VisibGeom",
                offset: replay.offset,
                tag: "tabulated_cylinder_directrix",
                object: format_args!("VisibGeom:curve#{}", replay.curve_id),
            },
        )?;
        source_carriers.admit_procedural(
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
        add_transferred(&mut transferred, 1)?;
    }
    Ok(transferred)
}

fn tabulated_cylinder_dum_array_sweep(
    scan: &ContainerScan<'_>,
    surface_id: u32,
    frame: Option<crate::surface::TabulatedCylinderFrame>,
    axis: [f64; 3],
) -> Option<[f64; 3]> {
    const EPS_AXIS_SPAN: f64 = 1.0e-12;
    const EPS_BOUND_ZERO: f64 = 1.0e-9;

    let frame_span = frame.and_then(|frame| {
        let [x0, y0, z0, x1, y1, z1] = frame.values().get();
        let delta = crate::vecmath::sub([x1, y1, z1], [x0, y0, z0]);
        let along = crate::vecmath::dot(delta, axis);
        (along.is_finite() && along.abs() > EPS_AXIS_SPAN).then_some(along.abs())
    });
    let mut pcurve_v_min = f64::INFINITY;
    let mut pcurve_v_max = f64::NEG_INFINITY;
    for pcurve in &scan.curves.pcurves {
        for (face, endpoints) in pcurve
            .faces
            .into_iter()
            .zip([pcurve.face_0_endpoints, pcurve.face_1_endpoints])
        {
            if face.map(std::num::NonZeroU32::get) != Some(surface_id) {
                continue;
            }
            for [_, v] in endpoints {
                if v.is_finite() {
                    pcurve_v_min = pcurve_v_min.min(v);
                    pcurve_v_max = pcurve_v_max.max(v);
                }
            }
        }
    }
    let pcurve_span = (pcurve_v_min.is_finite()
        && pcurve_v_max.is_finite()
        && pcurve_v_min.abs() <= EPS_BOUND_ZERO
        && pcurve_v_max > EPS_AXIS_SPAN)
        .then_some(pcurve_v_max);
    let length = match (frame_span, pcurve_span) {
        (Some(frame_len), Some(pcurve_len)) => {
            let scale = frame_len.max(pcurve_len).max(1.0);
            ((frame_len - pcurve_len).abs() <= EPS_BOUND_ZERO * scale).then_some(frame_len)?
        }
        (Some(frame_len), None) => frame_len,
        (None, Some(pcurve_len)) => pcurve_len,
        (None, None) => return None,
    };
    Some(crate::vecmath::scale(axis, length))
}

/// The carriers of one tabulated-cylinder row and the records that state them.
pub(super) struct TabulatedExtrusion<'a> {
    pub(super) section: &'a str,
    pub(super) row: &'a crate::surface::SurfaceRow,
    pub(super) surface_tag: &'static str,
    pub(super) construction_tag: &'static str,
    pub(super) directrix_record: CarrierRecord<'a>,
    pub(super) directrix: NurbsCurve,
    pub(super) surface: NurbsSurface,
    /// The part of the directrix on which the construction has points.
    pub(super) parameter_interval: [f64; 2],
    /// The change of a surface point for one unit of its `v` parameter.
    pub(super) direction: [f64; 3],
}

/// Admits the surface, the directrix, and the construction of one row. Returns
/// false and changes nothing when the row has a carrier.
pub(super) fn admit_tabulated_extrusion(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
    extrusion: TabulatedExtrusion<'_>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let TabulatedExtrusion {
        section,
        row,
        surface_tag,
        construction_tag,
        directrix_record,
        directrix,
        surface,
        parameter_interval,
        direction,
    } = extrusion;
    let curve_id = crate::identity::compose_checked::<CurveId>(
        &crate::identity::VISIBGEOM_TABULATED_DIRECTRIX,
        row.id,
    )?;
    let surface_id =
        crate::identity::compose_checked::<SurfaceId>(&crate::identity::VISIBGEOM_SURFACE, row.id)?;
    let procedural_id = crate::identity::compose_checked::<ProceduralSurfaceId>(
        &crate::identity::VISIBGEOM_TABULATED_EXTRUSION,
        row.id,
    )?;
    if !source_carriers.admit_row_surface(
        ctx,
        ir,
        annotations,
        surface_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
        CarrierRecord {
            section,
            offset: row.offset,
            tag: surface_tag,
            object: format_args!("{section}:{}", row.id),
        },
    )? {
        return Ok(false);
    }
    annotate(
        annotations,
        &procedural_id,
        section,
        cadmpeg_core::decode::u64_from_index(row.offset),
        construction_tag,
        Exactness::Derived,
    )?;
    source_carriers.admit_row_curve(
        ctx,
        ir,
        annotations,
        curve_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(directrix)),
        directrix_record,
    )?;
    source_carriers.admit_procedural(
        ir,
        &surface_id,
        cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
            curve_id,
            Some(parameter_interval),
            Vector3::from(direction),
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
    Ok(true)
}

/// Transfer direct `srf_prim_ptr(tab_cyl)` cubic-Bezier prototypes whose
/// local-space control points are stored in `dum_array`.
pub(in super::super) fn transfer_tabulated_cylinder_dum_array_prototypes(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    let parameters = UniqueById::new(&scan.surfaces.parameters, |record| record.surface_id);
    let mut section_arrays =
        std::collections::BTreeMap::<usize, Option<std::rc::Rc<[std::ops::Range<usize>]>>>::new();
    let surface_rows = UniqueById::new(&scan.surfaces.rows, |row| row.id);
    let mut candidates = Vec::new();
    for record in &scan.surfaces.prototype_records {
        let Some(directrix_data) = record.tabulated_cylinder_dum_array_directrix() else {
            continue;
        };
        let Some((section_index, section)) = scan
            .framing
            .sections
            .iter()
            .enumerate()
            .find(|(_, section)| section.contains(record.offset))
        else {
            continue;
        };
        let complete_bounds = match section_arrays.entry(section_index) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => entry.insert(
                super::prototypes::section_complete_surface_arrays(scan, section)?,
            ),
        };
        let Some(frame) = super::prototypes::surface_prototype_frame_bounds(
            section,
            complete_bounds.as_deref(),
            record.offset,
        )?
        else {
            continue;
        };
        let Some(row) = crate::surface::first_instance_row(
            &scan.surfaces.rows,
            &frame,
            record.offset,
            crate::surface::SurfaceKind::Extrusion(
                crate::surface::ExtrusionVariant::TabulatedCylinder,
            ),
        ) else {
            continue;
        };
        if surface_rows
            .get(row.id)
            .is_none_or(|unique| unique.offset != row.offset)
        {
            continue;
        }
        candidates.push((record, row, section, directrix_data));
    }
    let unique_rows =
        cadmpeg_core::decode::unique_keys(candidates.iter().map(|(_, row, _, _)| row.id));
    let mut transferred = 0_usize;
    for (record, row, section, directrix_data) in candidates {
        if !unique_rows.contains(&row.id) {
            continue;
        }
        let param_frame = parameters
            .get(row.id)
            .and_then(crate::surface::SurfaceParameterRecord::tabulated_cylinder_frame);
        let Some(sweep) = tabulated_cylinder_dum_array_sweep(
            scan,
            row.id,
            param_frame,
            directrix_data.sweep_axis,
        ) else {
            continue;
        };
        let controls = directrix_data
            .world_controls
            .into_iter()
            .map(Point3::from)
            .collect::<Vec<_>>();
        let directrix = match cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
            3,
            directrix_data.knots.to_vec(),
            controls,
            None,
            false,
        ) {
            Ok(curve) => curve,
            Err(error) => {
                note_tabulated_cylinder_refusals(
                    row.id,
                    record.offset,
                    "dum_array directrix",
                    &[error.to_string()],
                    losses,
                );
                continue;
            }
        };
        let mut refusal = crate::lane_refusal::LaneRefusals::new();
        let surface = tabulated_extruded_nurbs_surface(
            &directrix,
            sweep,
            &format_args!(
                "{} surface row {} tabulated-cylinder dum_array prototype at offset {}",
                section.name(),
                row.id,
                record.offset
            ),
            &mut refusal,
        );
        let refused = refusal.take_records();
        let Some(surface) = surface.filter(|_| refused.is_empty()) else {
            note_tabulated_cylinder_refusals(
                row.id,
                record.offset,
                "dum_array extrusion",
                &refused,
                losses,
            );
            continue;
        };
        let admitted = admit_tabulated_extrusion(
            ctx,
            ir,
            annotations,
            source_carriers,
            TabulatedExtrusion {
                section: section.name(),
                row,
                surface_tag: "tabulated_cylinder_dum_array_surface",
                construction_tag: "tabulated_cylinder_dum_array_extrusion",
                directrix_record: CarrierRecord {
                    section: section.name(),
                    offset: record.offset,
                    tag: "tabulated_cylinder_dum_array_directrix",
                    object: format_args!("{}:tab_cyl_proto#{}", section.name(), row.id),
                },
                directrix,
                surface,
                parameter_interval: [0.0, 1.0],
                direction: sweep,
            },
        )?;
        add_transferred(&mut transferred, usize::from(admitted))?;
    }
    Ok(transferred)
}

fn ruled_rail_geometry(
    rail: crate::surface::PositionalRuledRail,
    [start, end]: [f64; 2],
) -> Result<SolvedCurveGeometry, cadmpeg_core::CodecError> {
    match rail {
        crate::surface::PositionalRuledRail::ArcZ(rail) => {
            let frame =
                cadmpeg_ir::scalar::OrthonormalFrame3::from_units(rail.axis, rail.ref_direction)
                    .ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed(
                            "CircleCurve.axis/ref_direction must form an orthonormal frame",
                        )
                    })?;
            Ok(SolvedCurveGeometry::Circle(
                cadmpeg_ir::geometry::analytic::CircleCurve::new(rail.center, frame, rail.radius),
            ))
        }
        crate::surface::PositionalRuledRail::Line(rail) => {
            cadmpeg_ir::geometry::nurbs::NurbsCurve::new(
                1,
                vec![start, start, end, end],
                cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial {
                    points: vec![rail.start, rail.end],
                },
                false,
            )
            .map(SolvedCurveGeometry::Nurbs)
            .map_err(|error| cadmpeg_core::CodecError::malformed(error.to_string()))
        }
    }
}

fn admit_ruled_arc_z_rail(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
    record: &crate::surface::SurfaceParameterRecord,
    rail_index: usize,
    (rail, range): (crate::surface::PositionalRuledRail, [f64; 2]),
) -> Result<CurveId, cadmpeg_core::CodecError> {
    let surface_id = record.surface_id;
    let body_offset = record.body_offset;
    let curve_id = crate::identity::ruled_rail(surface_id, rail_index)?;
    let geometry = ruled_rail_geometry(rail, range)?;
    let parameter_range =
        cadmpeg_ir::scalar::IncreasingParameterInterval::new(range).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed(
                "positional ruled rail requires strictly increasing parameter range",
            )
        })?;
    annotate(
        annotations,
        &curve_id,
        "VisibGeom",
        cadmpeg_core::decode::u64_from_index(body_offset),
        "positional_ruled_arc_z_rail",
        if rail.arc_z().is_some_and(|arc| arc.end_bound_assumed) {
            Exactness::Inferred
        } else {
            Exactness::Derived
        },
    )?;
    source_carriers.admit_curve(
        ctx,
        ir,
        Curve {
            parameter_range: Some(parameter_range),
            source_object: Some(crate::identity::source_object(format_args!(
                "VisibGeom:ruled_rail#{surface_id}:{rail_index}"
            ))?),
            ..Curve::new(curve_id.clone(), CurveGeometry::Solved(geometry))
        },
    )?;
    Ok(curve_id)
}

/// Transfer `0x2a` `ruled_srf` rows with at least one `arc_z` rail as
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
    let mut transferred = 0_usize;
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
        let [Some(first_range), Some(second_range)] = [frame.first, frame.second].map(|rail| {
            rail.arc_z()
                .map(|arc| [arc.t0, arc.t1])
                .or_else(|| frame.parameter_range())
        }) else {
            continue;
        };
        let surface_id = crate::identity::compose_checked::<SurfaceId>(
            &crate::identity::VISIBGEOM_SURFACE,
            record.surface_id,
        )?;
        let procedural_id = crate::identity::compose_checked::<ProceduralSurfaceId>(
            &crate::identity::VISIBGEOM_RULED_SURFACE,
            record.surface_id,
        )?;
        if !source_carriers.admit_row_surface(
            ctx,
            ir,
            annotations,
            surface_id.clone(),
            SurfaceGeometry::Procedural {
                construction: procedural_id.clone(),
                cache: None,
            },
            CarrierRecord {
                section: "VisibGeom",
                offset: record.body_offset,
                tag: "positional_ruled_arc_z_surface",
                object: format_args!("VisibGeom:{}", record.surface_id),
            },
        )? {
            continue;
        }
        let first_id = admit_ruled_arc_z_rail(
            ctx,
            ir,
            annotations,
            source_carriers,
            record,
            1,
            (frame.first, first_range),
        )?;
        let second_id = admit_ruled_arc_z_rail(
            ctx,
            ir,
            annotations,
            source_carriers,
            record,
            2,
            (frame.second, second_range),
        )?;
        annotate(
            annotations,
            &procedural_id,
            "VisibGeom",
            cadmpeg_core::decode::u64_from_index(record.body_offset),
            "positional_ruled_arc_z_construction",
            Exactness::Derived,
        )?;
        source_carriers.admit_procedural(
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
        add_transferred(&mut transferred, 1)?;
    }
    Ok(transferred)
}

// SPDX-License-Identifier: Apache-2.0
//! Feature plane equations and generated cylinder and cap extents.

use super::super::uniqueness::exactly_one;
use crate::container::ContainerScan;
use crate::decode::analytic::equations::PlaneEquation;
use crate::decode::analytic::planes::{canonical_plane, placed_planes, reconciled_model_plane};
use crate::decode::operation::{ExtrudeExtent, SweepTravel};
use crate::surface::SurfaceParameterRecord;
use crate::vecmath::dot;
use crate::vecmath::unit_length;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::scalar::NonZeroLength;
use std::collections::{BTreeMap, BTreeSet};

const EPS_CYLINDER_CARRIER: f64 = 1.0e-9;

fn feature_local_plane(scan: &ContainerScan, surface_id: u32) -> Result<Option<PlaneEquation>, ()> {
    if crate::surface::unique_surface_row(&scan.surfaces.rows, surface_id).is_none() {
        return Err(());
    }
    let mut outlines = scan
        .planes
        .outlines
        .iter()
        .filter(|plane| plane.surface_id == surface_id);
    match (outlines.next(), outlines.next()) {
        (Some(plane), None) => Ok(Some(PlaneEquation {
            origin: plane.origin,
            normal: plane.normal(),
        })),
        (None, None) => {
            let mut frames = scan
                .planes
                .local_systems
                .iter()
                .filter(|frame| frame.surface_id == surface_id);
            match (frames.next(), frames.next()) {
                (None, None) => Ok(None),
                (Some(frame), None) => {
                    let frame = frame.frame();
                    Ok(frame
                        .origin
                        .zip(frame.normal())
                        .map(|(origin, normal)| PlaneEquation { origin, normal }))
                }
                _ => Err(()),
            }
        }
        _ => Err(()),
    }
}

const EPS_GEOMETRY_AGREEMENT: f64 = 1.0e-9;
const EPS_AXIS_ALIGNMENT: f64 = 1.0e-10;
const EPS_SIGNED_LENGTH: f64 = 1.0e-9;

pub(in super::super) fn feature_plane_equations(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
) -> Option<Vec<crate::decode::analytic::equations::PlaneEquation>> {
    let mut ids = BTreeSet::new();
    for row in scan.surfaces.rows.iter().filter(|row| {
        row.feature_id == feature_id && row.kind == crate::surface::SurfaceKind::Plane
    }) {
        ids.insert(row.id);
    }
    let mut local_planes = BTreeMap::new();
    for id in &ids {
        match feature_local_plane(scan, *id) {
            Ok(Some(plane)) => {
                local_planes.insert(*id, plane);
            }
            Ok(None) => {}
            Err(()) => return None,
        }
    }
    let mut equations = Vec::new();
    for id in ids {
        let plane = reconciled_model_plane(&local_planes, ir, source_carriers, id)?;
        equations.push(plane);
    }
    Some(equations)
}

pub(in super::super) type FeatureOutlinePlane = (u32, [f64; 3], [f64; 3]);

/// Resolve one uniquely identified plane row to one unambiguous placed plane
/// equation. The equation may be carried by one outline and one positional
/// frame; both carriers are valid only when they agree on origin and normal.
pub(in super::super) fn feature_outline_plane(
    scan: &ContainerScan,
    feature_id: u32,
    surface_id: u32,
) -> Option<FeatureOutlinePlane> {
    let row = crate::surface::unique_surface_row(&scan.surfaces.rows, surface_id)?;
    (row.feature_id == feature_id && row.kind == crate::surface::SurfaceKind::Plane)
        .then_some(())?;
    let mut outlines = scan
        .planes
        .outlines
        .iter()
        .filter(|plane| plane.surface_id == surface_id);
    let outline = outlines.next();
    if outlines.next().is_some() {
        return None;
    }
    let mut positional_frames = scan
        .planes
        .positional_frames
        .iter()
        .filter(|plane| plane.surface_id == surface_id);
    let positional = positional_frames.next();
    if positional_frames.next().is_some() {
        return None;
    }
    let agrees = |left: &crate::surface::OutlinePlane, right: &crate::surface::OutlinePlane| {
        left.origin
            .into_iter()
            .zip(right.origin)
            .all(|(left, right)| {
                (left - right).abs()
                    <= EPS_GEOMETRY_AGREEMENT * left.abs().max(right.abs()).max(1.0)
            })
            && left
                .normal()
                .into_iter()
                .zip(right.normal())
                .all(|(left, right)| {
                    (left - right).abs()
                        <= EPS_GEOMETRY_AGREEMENT * left.abs().max(right.abs()).max(1.0)
                })
    };
    let plane = match (outline, positional) {
        (None, None) => return None,
        (Some(plane), None) | (None, Some(plane)) => plane,
        (Some(outline), Some(positional)) if agrees(outline, positional) => outline,
        _ => return None,
    };
    Some((surface_id, plane.origin, plane.normal()))
}

/// Collect every same-feature plane row only when all rows have complete,
/// unambiguous placed equations. Partial collections cannot establish ordered
/// caps.
pub(in super::super) fn feature_outline_planes(
    scan: &ContainerScan,
    feature_id: u32,
) -> Option<Vec<FeatureOutlinePlane>> {
    let mut planes = Vec::new();
    for row in scan.surfaces.rows.iter().filter(|row| {
        row.feature_id == feature_id && row.kind == crate::surface::SurfaceKind::Plane
    }) {
        let plane = feature_outline_plane(scan, feature_id, row.id)?;
        planes.push(plane);
    }
    Some(planes)
}

pub(in super::super) fn generated_arc_cylinder_extent(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    definition: &crate::feature::definitions::FeatureDefinition,
    transform: &crate::placement::FeatureSectionTransform,
) -> Option<(ExtrudeExtent, [f64; 3])> {
    let feature_id = definition.identity.owner_feature_id()?;
    let segments = definition
        .segments
        .as_ref()
        .filter(|segments| segments.is_complete())?;
    let mut surface_ids = BTreeSet::new();
    for (_, entry) in scan
        .features
        .entity_tables
        .iter()
        .filter(|table| table.feature_id == feature_id)
        .flat_map(|table| table.entries.iter().map(move |entry| (table, entry)))
        .filter(|(table, entry)| table.contains_surface_id(entry.entity_id))
    {
        let Some(source_id) = entry.source_entity_id() else {
            continue;
        };
        let Some(segment) = segments.segment(source_id) else {
            continue;
        };
        if !matches!(
            segment.kind,
            crate::feature::definitions::FeatureSegmentKind::Arc(_)
        ) {
            continue;
        }
        let Some(row) = crate::surface::unique_surface_row(&scan.surfaces.rows, entry.entity_id)
            .filter(|row| {
                row.feature_id == feature_id && row.kind == crate::surface::SurfaceKind::Cylinder
            })
        else {
            continue;
        };
        if surface_ids.contains(&row.id) {
            return None;
        }
        surface_ids.insert(row.id);
    }
    let frame_records = unique_available_positional_cylinder_frame_records(
        &surface_ids,
        &scan.surfaces.parameters,
    )?;
    if frame_records.is_empty()
        || !frame_records.iter().all(|(surface_id, frame)| {
            cylinder_frame_agrees_with_model(ir, *surface_id, frame, source_carriers)
        })
    {
        return None;
    }
    agreed_generated_cylinder_extent(transform, frame_records.iter().map(|(_, frame)| frame))
}

fn cylinder_frame_agrees_with_model(
    ir: &CadIr,
    surface_id: u32,
    frame: &crate::surface::PositionalCylinderFrame,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
) -> bool {
    let mut model_surfaces = ir.geometry.surfaces.iter().filter(|surface| {
        crate::identity::matches_numbered_identity(
            surface.id.as_str(),
            "creo:visibgeom:surface#",
            surface_id,
        )
    });
    let surface = match (model_surfaces.next(), model_surfaces.next()) {
        (None, None) => return true,
        (Some(surface), None) => surface,
        _ => return false,
    };
    let geometry = source_carriers.surface_geometry(surface);
    let Some(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) = geometry.solved() else {
        return matches!(
            geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
        );
    };
    let origin = cylinder_surface.origin().get();
    let radius = cylinder_surface.radius().get();
    let frame_axis = unit_length(*frame.frame().orthonormal_frame().axis());
    let model_axis = unit_length(*cylinder_surface.frame().axis());
    let frame_ref = unit_length(*frame.frame().orthonormal_frame().reference());
    let model_ref = unit_length(*cylinder_surface.frame().reference());
    let close = |left: f64, right: f64| {
        (left - right).abs() <= EPS_CYLINDER_CARRIER * left.abs().max(right.abs()).max(1.0)
    };
    if !frame_axis
        .into_iter()
        .zip(model_axis)
        .all(|(left, right)| close(left, right))
        || !frame_ref
            .into_iter()
            .zip(model_ref)
            .all(|(left, right)| close(left, right))
        || !close(frame.radius().get(), radius)
    {
        return false;
    }
    let model_origin = [origin.x, origin.y, origin.z];
    let relative = std::array::from_fn(|index| model_origin[index] - frame.frame().origin()[index]);
    let axial = dot(relative, frame_axis);
    let radial = std::array::from_fn(|index| relative[index] - axial * frame_axis[index]);
    let scale = frame
        .frame()
        .origin()
        .into_iter()
        .chain(model_origin)
        .map(f64::abs)
        .fold(1.0, f64::max);
    dot(radial, radial).sqrt() <= EPS_CYLINDER_CARRIER * scale
}

pub(super) fn ordered_parallel_cap_extent(
    start: PlaneEquation,
    end: PlaneEquation,
) -> Option<(ExtrudeExtent, [f64; 3])> {
    let start = canonical_plane(start)?;
    let end = canonical_plane(end)?;
    start
        .normal
        .into_iter()
        .zip(end.normal)
        .all(|(left, right)| (left - right).abs() <= EPS_AXIS_ALIGNMENT)
        .then_some(())?;
    let signed_length = dot(
        std::array::from_fn(|axis| end.origin[axis] - start.origin[axis]),
        start.normal,
    );
    let scale = start
        .origin
        .into_iter()
        .chain(end.origin)
        .map(f64::abs)
        .fold(1.0, f64::max);
    (signed_length.abs() > EPS_SIGNED_LENGTH * scale).then_some(())?;
    Some((
        ExtrudeExtent::OneSided(NonZeroLength::new(signed_length.abs())?),
        start
            .normal
            .map(|component| component * signed_length.signum()),
    ))
}

/// Whether the start cap of an ordered extrusion lies on the section plane.
///
/// The stored envelope of the class-204 cap states one constant model axis. The
/// cap lies on the section plane when the section normal and the travel follow
/// that axis and the cap station is the station of the section origin. A missing
/// or repeated envelope states nothing.
pub(in super::super) fn start_cap_lies_on_section(
    scan: &ContainerScan,
    feature_id: u32,
    transform: &crate::placement::FeatureSectionTransform,
    travel: [f64; 3],
) -> bool {
    let station = || {
        let table = exactly_one(scan.features.entity_tables.iter().filter(|table| {
            table.feature_id == feature_id && table.ordered_extrusion_caps().is_some()
        }))?;
        let (start, _) = table.ordered_extrusion_caps()?;
        let envelope = exactly_one(
            scan.planes
                .envelopes
                .iter()
                .chain(&scan.planes.nonvisible_envelopes)
                .filter(|envelope| envelope.surface_id == start.entity_id),
        )?;
        let crate::surface::PlaneEnvelope::Standard { corners_3d, .. } = &envelope.envelope else {
            return None;
        };
        let mut axes = (0..3).filter(|&axis| envelope.corner_coordinate_equal[axis] == Some(true));
        let axis = axes.next()?;
        axes.next().is_none().then_some(())?;
        Some((axis, (*corners_3d.first()?.get(axis)?)?))
    };
    let Some((axis, station)) = station() else {
        return false;
    };
    let follows_axis = |vector: [f64; 3]| {
        vector
            .get(axis)
            .is_some_and(|component| (component.abs() - 1.0).abs() <= EPS_AXIS_ALIGNMENT)
    };
    let Some(&origin) = transform.origin().get(axis) else {
        return false;
    };
    follows_axis(transform.normal())
        && follows_axis(travel)
        && (station - origin).abs() <= EPS_GEOMETRY_AGREEMENT * station.abs().max(1.0)
}

pub(in super::super) fn generated_cap_plane_extent(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
) -> Result<Option<SweepTravel>, CodecError> {
    let mut plane_error = None;
    let retained_caps = (|| {
        let table = exactly_one(scan.features.entity_tables.iter().filter(|table| {
            table.feature_id == feature_id && table.ordered_extrusion_caps().is_some()
        }))?;
        let (start, end) = table.ordered_extrusion_caps()?;
        let unsupported_side = table.entries[2..]
            .iter()
            .filter(|side| side.source_entity_id().is_none())
            .any(|side| {
                !crate::surface::unique_surface_row(&scan.surfaces.rows, side.entity_id)
                    .is_some_and(|row| {
                        row.feature_id == feature_id
                            && (row.kind == crate::surface::SurfaceKind::Cylinder
                                || (table.table_class_id == 29
                                    && matches!(
                                        row.kind,
                                        crate::surface::SurfaceKind::Extrusion(_)
                                    )))
                    })
            });
        let cap = |id| {
            let row = exactly_one(
                scan.surfaces
                    .rows
                    .iter()
                    .chain(&scan.surfaces.nonvisible_rows)
                    .filter(|row| row.id == id),
            )?;
            (row.feature_id == feature_id && row.kind == crate::surface::SurfaceKind::Plane)
                .then_some(())?;
            let envelope = exactly_one(
                scan.planes
                    .envelopes
                    .iter()
                    .chain(&scan.planes.nonvisible_envelopes)
                    .filter(|envelope| envelope.surface_id == id),
            )?;
            let crate::surface::PlaneEnvelope::Standard { corners_3d, .. } = &envelope.envelope
            else {
                return None;
            };
            let mut axes =
                (0..3).filter(|&axis| envelope.corner_coordinate_equal[axis] == Some(true));
            let axis = axes.next()?;
            (axes.next().is_none()
                && (0..3)
                    .filter(|&other| other != axis)
                    .all(|other| envelope.corner_coordinate_equal[other] == Some(false)))
            .then_some(())?;
            let corners = [
                [corners_3d[0][0]?, corners_3d[0][1]?, corners_3d[0][2]?],
                [corners_3d[1][0]?, corners_3d[1][1]?, corners_3d[1][2]?],
            ];
            Some((axis, corners))
        };
        let (axis, first) = cap(start.entity_id)?;
        let Some((other_axis, second)) = cap(end.entity_id) else {
            (!unsupported_side).then_some(())?;
            // A trimmed end envelope can collapse to an edge. In this table
            // form the stored end-plane frame and the owned cylinder must
            // independently agree with the complete start cap.
            (table.table_class_id == 29).then_some(())?;
            let [linked, side] = &table.entries[2..] else {
                return None;
            };
            (linked.source_entity_id().is_some() && side.source_entity_id().is_none())
                .then_some(())?;
            let side_row = crate::surface::unique_surface_row(&scan.surfaces.rows, side.entity_id)?;
            (side_row.feature_id == feature_id
                && side_row.kind == crate::surface::SurfaceKind::Cylinder)
                .then_some(())?;
            let end_row = exactly_one(
                scan.surfaces
                    .rows
                    .iter()
                    .chain(&scan.surfaces.nonvisible_rows)
                    .filter(|row| row.id == end.entity_id),
            )?;
            (end_row.feature_id == feature_id
                && end_row.kind == crate::surface::SurfaceKind::Plane
                && crate::surface::unique_surface_row(&scan.surfaces.rows, end.entity_id)
                    == Some(end_row))
            .then_some(())?;
            let envelope = exactly_one(
                scan.planes
                    .envelopes
                    .iter()
                    .chain(&scan.planes.nonvisible_envelopes)
                    .filter(|record| record.surface_id == end.entity_id),
            )?;
            let crate::surface::PlaneEnvelope::Standard { corners_3d, .. } = &envelope.envelope
            else {
                return None;
            };
            let end_corners = [
                [corners_3d[0][0]?, corners_3d[0][1]?, corners_3d[0][2]?],
                [corners_3d[1][0]?, corners_3d[1][1]?, corners_3d[1][2]?],
            ];
            let local_planes = match placed_planes(scan) {
                Ok(planes) => planes,
                Err(error) => {
                    plane_error = Some(error);
                    return None;
                }
            };
            let end_plane =
                reconciled_model_plane(&local_planes, ir, source_carriers, end.entity_id)?;
            let mut normal = [0.0; 3];
            normal[axis] = 1.0;
            ((dot(end_plane.normal, normal).abs() - 1.0).abs() <= EPS_AXIS_ALIGNMENT)
                .then_some(())?;
            let start_station = first[0][axis];
            let end_station = dot(end_plane.origin, normal);
            let scale = start_station.abs().max(end_station.abs()).max(1.0);
            let tolerance = EPS_GEOMETRY_AGREEMENT * scale;
            end_corners
                .iter()
                .all(|corner| (corner[axis] - end_station).abs() <= tolerance)
                .then_some(())?;
            let ids = BTreeSet::from([side.entity_id]);
            let records = unique_available_positional_cylinder_frame_records(
                &ids,
                &scan.surfaces.parameters,
            )?;
            let [(surface_id, frame)] = records.as_slice() else {
                return None;
            };
            cylinder_frame_agrees_with_model(ir, *surface_id, frame, source_carriers)
                .then_some(())?;
            let direction = unit_length(*frame.frame().orthonormal_frame().axis());
            let distance = end_station - start_station;
            let length = frame.length()?.get();
            let radius = frame.radius().get();
            for coordinate in (0..3).filter(|&coordinate| coordinate != axis) {
                let center = (first[0][coordinate] + first[1][coordinate]) * 0.5;
                let half_span = (first[1][coordinate] - first[0][coordinate]).abs() * 0.5;
                ((frame.frame().origin()[coordinate] - center).abs() <= tolerance
                    && (half_span - radius).abs() <= tolerance)
                    .then_some(())?;
            }
            ((frame.frame().origin()[axis] - start_station).abs() <= tolerance
                && (dot(direction, normal) - distance.signum()).abs() <= EPS_AXIS_ALIGNMENT
                && length <= distance.abs() + tolerance)
                .then_some(())?;
            return ordered_parallel_cap_extent(
                PlaneEquation {
                    origin: first[0],
                    normal,
                },
                end_plane,
            )
            .map(|(extent, direction)| (Some(extent), direction));
        };
        (axis == other_axis).then_some(())?;
        let bounds_match = (0..3)
            .filter(|&coordinate| coordinate != axis)
            .all(|coordinate| {
                (0..2).all(|corner| {
                    let left = first[corner][coordinate];
                    let right = second[corner][coordinate];
                    (left - right).abs()
                        <= EPS_GEOMETRY_AGREEMENT * left.abs().max(right.abs()).max(1.0)
                })
            });
        if !bounds_match {
            let mut matching_sides = table.entries[2..]
                .iter()
                .filter(|side| side.source_entity_id().is_some())
                .filter(|side| {
                    let Some(row) = exactly_one(
                        scan.surfaces
                            .nonvisible_rows
                            .iter()
                            .filter(|row| row.id == side.entity_id),
                    ) else {
                        return false;
                    };
                    if row.feature_id != feature_id
                        || row.kind != crate::surface::SurfaceKind::Plane
                    {
                        return false;
                    }
                    let Some(envelope) = exactly_one(
                        scan.planes
                            .nonvisible_envelopes
                            .iter()
                            .filter(|e| e.surface_id == side.entity_id),
                    ) else {
                        return false;
                    };
                    let crate::surface::PlaneEnvelope::Standard { corners_3d, .. } =
                        &envelope.envelope
                    else {
                        return false;
                    };
                    if envelope.corner_coordinate_equal[axis] != Some(false)
                        || !(0..3)
                            .any(|i| i != axis && envelope.corner_coordinate_equal[i] == Some(true))
                    {
                        return false;
                    }
                    let Some(a) = corners_3d[0][axis] else {
                        return false;
                    };
                    let Some(b) = corners_3d[1][axis] else {
                        return false;
                    };
                    let start = first[0][axis];
                    let end = second[0][axis];
                    let tolerance = EPS_GEOMETRY_AGREEMENT * start.abs().max(end.abs()).max(1.0);
                    if !(((a - start).abs() <= tolerance && (b - end).abs() <= tolerance)
                        || ((b - start).abs() <= tolerance && (a - end).abs() <= tolerance))
                    {
                        return false;
                    }
                    corners_3d.iter().all(|corner| {
                        (0..3).filter(|&i| i != axis).all(|i| {
                            let Some(value) = corner[i] else {
                                return false;
                            };
                            [first, second].iter().all(|cap| {
                                let lo = cap[0][i].min(cap[1][i]);
                                let hi = cap[0][i].max(cap[1][i]);
                                let tolerance =
                                    EPS_GEOMETRY_AGREEMENT * lo.abs().max(hi.abs()).max(1.0);
                                value >= lo - tolerance && value <= hi + tolerance
                            })
                        })
                    })
                });
            let first_side = matching_sides.next();
            let second_side = matching_sides.next();
            if first_side.is_some() && second_side.is_some() {
                let distance = second[0][axis] - first[0][axis];
                (distance.abs() > EPS_SIGNED_LENGTH).then_some(())?;
                let mut direction = [0.0; 3];
                direction[axis] = distance.signum();
                return Some((None, direction));
            }
            if first_side.is_none() {
                (table.table_class_id == 29).then_some(())?;
                let matching_cylinders = table.entries[2..]
                    .iter()
                    .filter(|side| side.source_entity_id().is_some())
                    .filter_map(|side| {
                        let row = crate::surface::unique_surface_row(
                            &scan.surfaces.rows,
                            side.entity_id,
                        )?;
                        (row.feature_id == feature_id
                            && row.kind == crate::surface::SurfaceKind::Cylinder)
                            .then_some(())?;
                        let parameter = exactly_one(
                            scan.surfaces
                                .parameters
                                .iter()
                                .filter(|p| p.surface_id == side.entity_id),
                        )?;
                        let frame = parameter.positional_cylinder_frame()?;
                        cylinder_frame_agrees_with_model(
                            ir,
                            side.entity_id,
                            &frame,
                            source_carriers,
                        )
                        .then_some(())?;
                        let direction = unit_length(*frame.frame().orthonormal_frame().axis());
                        let distance = second[0][axis] - first[0][axis];
                        let start = first[0][axis];
                        let end = second[0][axis];
                        let tolerance =
                            EPS_GEOMETRY_AGREEMENT * start.abs().max(end.abs()).max(1.0);
                        let origin = frame.frame().origin();
                        let length = frame.length()?.get();
                        ((distance.abs() > EPS_SIGNED_LENGTH)
                            && (direction[axis] - distance.signum()).abs() <= EPS_AXIS_ALIGNMENT
                            && (origin[axis] - start).abs() <= tolerance
                            && (origin[axis] + direction[axis] * length - end).abs() <= tolerance
                            && (0..3).filter(|&i| i != axis).all(|i| {
                                let lo = first[0][i]
                                    .min(first[1][i])
                                    .min(second[0][i])
                                    .min(second[1][i]);
                                let hi = first[0][i]
                                    .max(first[1][i])
                                    .max(second[0][i])
                                    .max(second[1][i]);
                                origin[i] >= lo - tolerance && origin[i] <= hi + tolerance
                            }))
                        .then_some(direction)
                    });
                if let Some(direction) = exactly_one(matching_cylinders) {
                    return Some((None, direction));
                }
                if let [linked, unlinked] = &table.entries[2..] {
                    if linked.source_entity_id().is_some() && unlinked.source_entity_id().is_none()
                    {
                        let candidate = (|| {
                            let row = crate::surface::unique_surface_row(
                                &scan.surfaces.rows,
                                unlinked.entity_id,
                            )?;
                            (row.feature_id == feature_id
                                && row.kind == crate::surface::SurfaceKind::Cylinder)
                                .then_some(())?;
                            let parameter = exactly_one(
                                scan.surfaces
                                    .parameters
                                    .iter()
                                    .filter(|p| p.surface_id == unlinked.entity_id),
                            )?;
                            let frame = parameter.positional_cylinder_frame()?;
                            cylinder_frame_agrees_with_model(
                                ir,
                                unlinked.entity_id,
                                &frame,
                                source_carriers,
                            )
                            .then_some(())?;
                            let direction = unit_length(*frame.frame().orthonormal_frame().axis());
                            let start = first[0][axis];
                            let end = second[0][axis];
                            let distance = end - start;
                            let tolerance =
                                EPS_GEOMETRY_AGREEMENT * start.abs().max(end.abs()).max(1.0);
                            let origin = frame.frame().origin();
                            let length = frame.length()?.get();
                            let radius = frame.radius().get();
                            ((distance.abs() > EPS_SIGNED_LENGTH)
                                && (direction[axis] - distance.signum()).abs()
                                    <= EPS_AXIS_ALIGNMENT
                                && (origin[axis] - start).abs() <= tolerance
                                && length <= distance.abs() + tolerance
                                && (0..3).filter(|&i| i != axis).all(|i| {
                                    let lo = first[0][i].min(first[1][i]);
                                    let hi = first[0][i].max(first[1][i]);
                                    origin[i] - radius >= lo - tolerance
                                        && origin[i] + radius <= hi + tolerance
                                }))
                            .then_some(direction)
                        })();
                        if let Some(direction) = candidate {
                            return Some((None, direction));
                        }
                    }
                }
                let mut side_spans = Vec::new();
                for side in table.entries[2..]
                    .iter()
                    .filter(|side| side.source_entity_id().is_some())
                {
                    let Some(row) = exactly_one(
                        scan.surfaces
                            .rows
                            .iter()
                            .chain(&scan.surfaces.nonvisible_rows)
                            .filter(|row| row.id == side.entity_id),
                    ) else {
                        continue;
                    };
                    if row.feature_id != feature_id
                        || row.kind != crate::surface::SurfaceKind::Plane
                    {
                        continue;
                    }
                    let Some(envelope) = exactly_one(
                        scan.planes
                            .envelopes
                            .iter()
                            .chain(&scan.planes.nonvisible_envelopes)
                            .filter(|e| e.surface_id == side.entity_id),
                    ) else {
                        continue;
                    };
                    let crate::surface::PlaneEnvelope::Standard { corners_3d, .. } =
                        &envelope.envelope
                    else {
                        continue;
                    };
                    if envelope.corner_coordinate_equal[axis] != Some(false) {
                        continue;
                    }
                    let mut normals = (0..3).filter(|&i| {
                        i != axis && envelope.corner_coordinate_equal[i] == Some(true)
                    });
                    let Some(normal) = normals.next() else {
                        continue;
                    };
                    if normals.next().is_some() {
                        continue;
                    }
                    let Some(a) = corners_3d[0][axis] else {
                        continue;
                    };
                    let Some(b) = corners_3d[1][axis] else {
                        continue;
                    };
                    let inside = corners_3d.iter().all(|corner| {
                        (0..3).all(|i| {
                            let Some(value) = corner[i] else {
                                return false;
                            };
                            let lo = first[0][i]
                                .min(first[1][i])
                                .min(second[0][i])
                                .min(second[1][i]);
                            let hi = first[0][i]
                                .max(first[1][i])
                                .max(second[0][i])
                                .max(second[1][i]);
                            let tolerance =
                                EPS_GEOMETRY_AGREEMENT * lo.abs().max(hi.abs()).max(1.0);
                            value >= lo - tolerance && value <= hi + tolerance
                        })
                    });
                    if inside {
                        side_spans.push((normal, corners_3d[0][normal]?, a.min(b), a.max(b)));
                    }
                }
                let agrees = side_spans.iter().enumerate().any(|(i, a)| {
                    side_spans[i + 1..].iter().any(|b| {
                        let distinct = a.0 != b.0
                            || (a.1 - b.1).abs()
                                > EPS_GEOMETRY_AGREEMENT * a.1.abs().max(b.1.abs()).max(1.0);
                        distinct && a.3.min(b.3) - a.2.max(b.2) > EPS_SIGNED_LENGTH
                    })
                });
                agrees.then_some(())?;
                let distance = second[0][axis] - first[0][axis];
                (distance.abs() > EPS_SIGNED_LENGTH).then_some(())?;
                let mut direction = [0.0; 3];
                direction[axis] = distance.signum();
                return Some((None, direction));
            }
        }
        if unsupported_side {
            (table.table_class_id == 29).then_some(())?;
            let supported = table.entries[2..]
                .iter()
                .filter(|side| side.source_entity_id().is_some())
                .any(|side| {
                    let Some(row) =
                        crate::surface::unique_surface_row(&scan.surfaces.rows, side.entity_id)
                    else {
                        return false;
                    };
                    if row.feature_id != feature_id
                        || row.kind != crate::surface::SurfaceKind::Plane
                    {
                        return false;
                    }
                    let Some(envelope) = exactly_one(
                        scan.planes
                            .envelopes
                            .iter()
                            .filter(|e| e.surface_id == side.entity_id),
                    ) else {
                        return false;
                    };
                    let crate::surface::PlaneEnvelope::Standard { corners_3d, .. } =
                        &envelope.envelope
                    else {
                        return false;
                    };
                    let equal = &envelope.corner_coordinate_equal;
                    if equal[axis] != Some(false)
                        || !(0..3).any(|i| i != axis && equal[i] == Some(true))
                    {
                        return false;
                    }
                    corners_3d.iter().all(|corner| {
                        (0..3).all(|i| {
                            let Some(value) = corner[i] else {
                                return false;
                            };
                            let lo = first[0][i]
                                .min(first[1][i])
                                .min(second[0][i])
                                .min(second[1][i]);
                            let hi = first[0][i]
                                .max(first[1][i])
                                .max(second[0][i])
                                .max(second[1][i]);
                            let tolerance =
                                EPS_GEOMETRY_AGREEMENT * lo.abs().max(hi.abs()).max(1.0);
                            value >= lo - tolerance && value <= hi + tolerance
                        })
                    })
                });
            supported.then_some(())?;
        }
        let mut normal = [0.0; 3];
        normal[axis] = 1.0;
        ordered_parallel_cap_extent(
            PlaneEquation {
                origin: first[0],
                normal,
            },
            PlaneEquation {
                origin: second[0],
                normal,
            },
        )
        .map(|(extent, direction)| (Some(extent), direction))
    })();
    if let Some(error) = plane_error {
        return Err(error);
    }
    if matches!(retained_caps, Some((Some(_), _))) {
        return Ok(retained_caps);
    }
    let Some((start_id, end_id)) = (|| {
        let table = exactly_one(
            scan.features
                .entity_tables
                .iter()
                .filter(|table| table.feature_id == feature_id && table.table_class_id == 29),
        )?;
        let mut start_id = None;
        let mut end_id = None;
        let mut side_count = 0_usize;
        for entry in &table.entries {
            match (entry.class_id(), entry.source_entity_id()) {
                (204, None) if start_id.replace(entry.entity_id).is_none() => {}
                (203, None) if end_id.replace(entry.entity_id).is_none() => {}
                (200, Some(_)) => side_count += 1,
                _ => return None,
            }
        }
        (side_count > 0
            && table.contains_surface_id(start_id?)
            && table.contains_surface_id(end_id?))
        .then_some(())?;
        Some((start_id?, end_id?))
    })() else {
        return Ok(retained_caps);
    };
    let local_planes = placed_planes(scan)?;
    let plane = |surface_id: u32| {
        let row = crate::surface::unique_surface_row(&scan.surfaces.rows, surface_id)?;
        (row.feature_id == feature_id && row.kind == crate::surface::SurfaceKind::Plane)
            .then_some(())?;
        reconciled_model_plane(&local_planes, ir, source_carriers, surface_id)
    };
    let legacy = plane(start_id)
        .zip(plane(end_id))
        .and_then(|(start, end)| ordered_parallel_cap_extent(start, end))
        .map(|(extent, direction)| (Some(extent), direction));
    Ok(match (retained_caps, legacy) {
        (Some((None, retained)), Some((Some(extent), direction)))
            if dot(retained, direction) >= 1.0 - EPS_AXIS_ALIGNMENT =>
        {
            Some((Some(extent), direction))
        }
        (Some(retained), _) => Some(retained),
        (None, legacy) => legacy,
    })
}

pub(in super::super) fn unique_available_positional_cylinder_frame_records(
    surface_ids: &BTreeSet<u32>,
    parameters: &[crate::surface::SurfaceParameterRecord],
) -> Option<Vec<(u32, crate::surface::PositionalCylinderFrame)>> {
    let mut frames = Vec::new();
    for surface_id in surface_ids {
        let mut matching = parameters
            .iter()
            .filter(|record| record.surface_id == *surface_id);
        let first = matching.next();
        if matching.next().is_some() {
            return None;
        }
        if let Some(frame) = first.and_then(SurfaceParameterRecord::positional_cylinder_frame) {
            frames.push((*surface_id, frame));
        }
    }
    Some(frames)
}

pub(in super::super) fn agreed_generated_cylinder_extent<'a>(
    transform: &crate::placement::FeatureSectionTransform,
    frames: impl IntoIterator<Item = &'a crate::surface::PositionalCylinderFrame>,
) -> Option<(ExtrudeExtent, [f64; 3])> {
    let normal = transform.normal();
    let mut frames = frames.into_iter();
    let first = *frames.next()?;
    let length = first.length()?;
    let direction = unit_length(*first.frame().orthonormal_frame().axis());
    let close = |left: f64, right: f64| {
        (left - right).abs() <= EPS_GEOMETRY_AGREEMENT * left.abs().max(right.abs()).max(1.0)
    };
    let agrees = |frame: &crate::surface::PositionalCylinderFrame| {
        frame
            .length()
            .is_some_and(|candidate| close(candidate.get(), length.get()))
            && unit_length(*frame.frame().orthonormal_frame().axis())
                .iter()
                .zip(direction)
                .all(|(left, right)| close(*left, right))
            && close(
                dot(
                    std::array::from_fn(|index| {
                        frame.frame().origin()[index] - transform.origin()[index]
                    }),
                    normal,
                ),
                0.0,
            )
    };
    (agrees(&first) && frames.all(agrees)).then_some(())?;
    close(dot(direction, normal).abs(), 1.0).then_some(())?;
    Some((
        ExtrudeExtent::OneSided(NonZeroLength::from(length)),
        direction,
    ))
}

#[cfg(test)]
mod tests;

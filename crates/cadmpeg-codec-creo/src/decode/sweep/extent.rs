// SPDX-License-Identifier: Apache-2.0
//! Extrusion span resolution from carriers, cylinders, NURBS translation, and rectilinear planes.

use super::super::holes::placement::ExtrusionSpan;
use super::super::holes::sweep::{extrusion_extent_and_direction, extrusion_span};
use super::planes::{
    feature_plane_equations, generated_arc_cylinder_extent, generated_cap_plane_extent,
    start_cap_point,
};
use crate::container::ContainerScan;
use crate::decode::analytic::equations::PlaneEquation;
use crate::decode::analytic::planes::{canonical_plane, placed_planes, reconciled_model_plane};
use crate::decode::operation::ExtrudeExtent;
use crate::decode::uniqueness::exactly_one;
use crate::vecmath::dot;
use crate::vecmath::normalize;
use crate::vecmath::unit_length;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{nurbs::NurbsSurface, parallel, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::NonZeroLength;
use cadmpeg_ir::units::UnitVector3;

/// General reconstructed sweep-extent geometry tolerance.
const EPS_SWEEP_EXTENT_GEOMETRY: f64 = 1.0e-9;
/// Threshold for degenerate sweep-extent configurations.
const EPS_SWEEP_EXTENT_DEGENERATE: f64 = 1.0e-10;
/// Agreement of independently inferred sweep travel directions.
const EPS_SWEEP_DIRECTION_AGREEMENT: f64 = 1.0e-9;

pub(in super::super) struct ExtrusionCarrierSpan {
    pub(in super::super) starts: Vec<[f64; 3]>,
    pub(in super::super) vector: [f64; 3],
}

enum SourceSurfaceGeometry<'a> {
    Missing,
    Present(&'a SurfaceGeometry),
}

fn unique_source_surface_geometry<'a>(
    ir: &'a CadIr,
    source_carriers: &'a crate::decode::source_carriers::SourceUnitCarriers,
    surface_id: u32,
) -> Option<SourceSurfaceGeometry<'a>> {
    let mut surfaces = ir.geometry.surfaces.iter().filter(|surface| {
        crate::identity::matches_numbered_identity(
            surface.id.as_str(),
            "creo:visibgeom:surface#",
            surface_id,
        )
    });
    let surface = surfaces.next();
    surfaces.next().is_none().then(|| {
        surface.map_or(SourceSurfaceGeometry::Missing, |surface| {
            SourceSurfaceGeometry::Present(source_carriers.surface_geometry(surface))
        })
    })
}

fn blind_extrusion_from_carriers(
    carriers: &[ExtrusionCarrierSpan],
    planes: &[([f64; 3], [f64; 3])],
    transform: Option<&crate::placement::FeatureSectionTransform>,
    end_cap: Option<PlaneEquation>,
) -> Option<(ExtrudeExtent, [f64; 3])> {
    let first = carriers.first()?;
    let first_start = *first.starts.first()?;
    let direction = normalize(first.vector)?;
    let length = first.vector.into_iter().fold(0.0_f64, f64::hypot);
    (length.is_finite() && length > 0.0).then_some(())?;
    let coordinate_scale = carriers
        .iter()
        .flat_map(|carrier| carrier.starts.iter().flatten().copied())
        .chain(planes.iter().flat_map(|(origin, _)| *origin))
        .chain(
            transform
                .into_iter()
                .flat_map(crate::placement::FeatureSectionTransform::origin),
        )
        .map(f64::abs)
        .fold(length.max(1.0), f64::max);
    if !coordinate_scale.is_finite() {
        return None;
    }
    let tolerance = EPS_SWEEP_EXTENT_GEOMETRY * coordinate_scale;
    let vector_tolerance = EPS_SWEEP_EXTENT_GEOMETRY * length.max(1.0);
    let start_station = dot(first_start, direction);
    let end_station = start_station + length;
    let mut has_opposed_carrier = false;
    carriers
        .iter()
        .all(|carrier| {
            if carrier.starts.is_empty() {
                return false;
            }
            let same_direction = carrier
                .vector
                .into_iter()
                .zip(first.vector)
                .all(|(candidate, reference)| (candidate - reference).abs() <= vector_tolerance);
            let opposite_direction = carrier
                .vector
                .into_iter()
                .zip(first.vector)
                .all(|(candidate, reference)| (candidate + reference).abs() <= vector_tolerance);
            has_opposed_carrier |= opposite_direction;
            (same_direction
                && carrier
                    .starts
                    .iter()
                    .all(|start| (dot(*start, direction) - start_station).abs() <= tolerance))
                || (opposite_direction
                    && carrier
                        .starts
                        .iter()
                        .all(|start| (dot(*start, direction) - end_station).abs() <= tolerance))
        })
        .then_some(())?;
    let mut unique_stations = [0.0; 2];
    let mut station_count = 0;
    for (origin, normal) in planes {
        let normal = normalize(*normal)?;
        let alignment = dot(normal, direction).abs();
        if alignment >= 1.0 - EPS_SWEEP_EXTENT_DEGENERATE {
            let station = dot(*origin, direction);
            if unique_stations[..station_count]
                .iter()
                .all(|existing| (station - existing).abs() > tolerance)
            {
                if station_count == unique_stations.len() {
                    return None;
                }
                unique_stations[station_count] = station;
                station_count += 1;
            }
        } else if alignment > EPS_SWEEP_EXTENT_DEGENERATE || !alignment.is_finite() {
            return None;
        }
    }
    let reverse = if let (None, Some(cap)) = (transform, end_cap) {
        let normal = normalize(cap.normal)?;
        ((dot(normal, direction).abs() - 1.0).abs() <= EPS_SWEEP_EXTENT_DEGENERATE).then_some(())?;
        let station = dot(cap.origin, direction);
        if (station - end_station).abs() <= tolerance {
            false
        } else if (station - start_station).abs() <= tolerance {
            true
        } else {
            return None;
        }
    } else if has_opposed_carrier {
        if let Some(transform) = transform {
            let transform_station = dot(transform.origin(), direction);
            if (transform_station - start_station).abs() <= tolerance {
                false
            } else if (transform_station - end_station).abs() <= tolerance {
                true
            } else {
                return None;
            }
        } else {
            let [terminal_station] = &unique_stations[..station_count] else {
                return None;
            };
            if (*terminal_station - end_station).abs() <= tolerance {
                false
            } else if (*terminal_station - start_station).abs() <= tolerance {
                true
            } else {
                return None;
            }
        }
    } else {
        false
    };
    let (direction, start_station, end_station) = if reverse {
        (
            direction.map(|component| -component),
            -end_station,
            -start_station,
        )
    } else {
        (direction, start_station, end_station)
    };
    if let Some(cap) = end_cap {
        let normal = normalize(cap.normal)?;
        ((dot(normal, direction).abs() - 1.0).abs() <= EPS_SWEEP_EXTENT_DEGENERATE
            && (dot(cap.origin, direction) - end_station).abs() <= tolerance)
            .then_some(())?;
    }
    if let Some(transform) = transform {
        let normal = transform.normal();
        ((dot(direction, normal).abs() - 1.0).abs() <= EPS_SWEEP_EXTENT_DEGENERATE
            && (dot(transform.origin(), direction) - start_station).abs() <= tolerance)
            .then_some(())?;
    }
    if reverse {
        for station in &mut unique_stations[..station_count] {
            *station = -*station;
        }
    }
    let cap_matches = |cap: f64| {
        (cap - start_station).abs() <= tolerance || (cap - end_station).abs() <= tolerance
    };
    match &unique_stations[..station_count] {
        [] => {}
        [cap] if cap_matches(*cap) => {}
        [first_cap, second_cap]
            if cap_matches(*first_cap)
                && cap_matches(*second_cap)
                && ((first_cap - second_cap).abs() - length).abs() <= tolerance => {}
        _ => return None,
    }
    Some((
        ExtrudeExtent::OneSided(NonZeroLength::new(length)?),
        direction,
    ))
}

#[cfg(test)]
mod tests {
    use super::{blind_extrusion_from_carriers, ExtrusionCarrierSpan};

    #[test]
    fn infinite_carrier_origin_does_not_expand_station_tolerance() {
        let carriers = [
            ExtrusionCarrierSpan {
                starts: vec![[0.0, 0.0, 0.0]],
                vector: [0.0, 0.0, 1.0],
            },
            ExtrusionCarrierSpan {
                starts: vec![[0.0, 0.0, f64::INFINITY]],
                vector: [0.0, 0.0, 1.0],
            },
        ];
        assert!(blind_extrusion_from_carriers(&carriers, &[], None, None).is_none());
    }
}

pub(in super::super) fn generated_bounded_cylinder_extent(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    transform: Option<&crate::placement::FeatureSectionTransform>,
) -> Result<Option<(ExtrudeExtent, [f64; 3])>, CodecError> {
    enum CylinderExtentSurface {
        Plane,
        Carrier,
    }
    // A source-less side can be a later or differently placed result. When
    // the table retains nonvisible caps, their ordered evidence must decide
    // the sweep; this fallback cannot substitute the side's bounds.
    if scan.features.entity_tables.iter().any(|table| {
        table.feature_id == feature_id
            && table.ordered_extrusion_caps().is_some_and(|(start, end)| {
                table.entries[2..].iter().any(|side| {
                    side.source_entity_id().is_none()
                        && scan.surfaces.rows.iter().any(|row| {
                            row.feature_id == feature_id
                                && row.id == side.entity_id
                                && row.kind == crate::surface::SurfaceKind::Cylinder
                        })
                }) && scan.surfaces.nonvisible_rows.iter().any(|row| {
                    row.feature_id == feature_id
                        && row.kind == crate::surface::SurfaceKind::Plane
                        && (row.id == start.entity_id || row.id == end.entity_id)
                })
            })
    }) {
        return Ok(None);
    }
    let parameters =
        crate::decode::uniqueness::UniqueById::new(&scan.surfaces.parameters, |record| {
            record.surface_id
        });
    let rows = crate::decode::uniqueness::UniqueById::new(&scan.surfaces.rows, |row| row.id);
    let local_planes = placed_planes(scan)?;
    let mut frames = Vec::new();
    let mut planes = Vec::new();
    let mut saw_row = false;
    for row in scan
        .surfaces
        .rows
        .iter()
        .filter(|row| row.feature_id == feature_id)
    {
        saw_row = true;
        let kind = match row.kind {
            crate::surface::SurfaceKind::Plane => CylinderExtentSurface::Plane,
            crate::surface::SurfaceKind::Cylinder => CylinderExtentSurface::Carrier,
            _ => return Ok(None),
        };
        if rows.get(row.id) != Some(row) {
            return Ok(None);
        }
        let Some(source_geometry) = unique_source_surface_geometry(ir, source_carriers, row.id)
        else {
            return Ok(None);
        };
        match kind {
            CylinderExtentSurface::Plane => match source_geometry {
                SourceSurfaceGeometry::Missing => {
                    if let Some(plane) = local_planes.get(&row.id) {
                        planes.push((plane.origin, plane.normal));
                    }
                }
                SourceSurfaceGeometry::Present(SurfaceGeometry::Solved(
                    SolvedSurfaceGeometry::Plane(_),
                )) => {
                    let Some(plane) =
                        reconciled_model_plane(&local_planes, ir, source_carriers, row.id)
                    else {
                        return Ok(None);
                    };
                    planes.push((plane.origin, plane.normal));
                }
                SourceSurfaceGeometry::Present(SurfaceGeometry::Solved(
                    SolvedSurfaceGeometry::Unknown { .. },
                )) => {
                    if let Some(plane) = local_planes.get(&row.id) {
                        planes.push((plane.origin, plane.normal));
                    }
                }
                SourceSurfaceGeometry::Present(_) => return Ok(None),
            },
            CylinderExtentSurface::Carrier => match source_geometry {
                SourceSurfaceGeometry::Present(SurfaceGeometry::Solved(
                    SolvedSurfaceGeometry::Unknown { .. },
                )) => {}
                SourceSurfaceGeometry::Present(SurfaceGeometry::Solved(
                    SolvedSurfaceGeometry::Cylinder(cylinder_surface),
                )) => {
                    let origin = cylinder_surface.origin().get();
                    let axis = *cylinder_surface.frame().axis();
                    let Some(parameters) = parameters.get(row.id) else {
                        return Ok(None);
                    };
                    let Some(frame) = parameters.positional_cylinder_frame() else {
                        return Ok(None);
                    };
                    let transferred_origin = [origin.x, origin.y, origin.z];
                    let transferred_axis = unit_length(axis);
                    let frame_axis = unit_length(*frame.frame().orthonormal_frame().axis());
                    let scale = transferred_origin
                        .into_iter()
                        .chain(frame.frame().origin())
                        .map(f64::abs)
                        .fold(1.0, f64::max);
                    if !(transferred_origin
                        .into_iter()
                        .zip(frame.frame().origin())
                        .all(|(left, right)| {
                            (left - right).abs() <= EPS_SWEEP_EXTENT_GEOMETRY * scale
                        })
                        && transferred_axis
                            .into_iter()
                            .zip(frame_axis)
                            .all(|(left, right)| {
                                (left - right).abs() <= EPS_SWEEP_EXTENT_DEGENERATE
                            }))
                    {
                        return Ok(None);
                    }
                    frames.push(frame);
                }
                _ => return Ok(None),
            },
        }
    }
    if !saw_row {
        return Ok(None);
    }
    let mut carriers = Vec::new();
    for frame in frames {
        let Some(span) = bounded_cylinder_span(frame, &planes) else {
            return Ok(None);
        };
        carriers.push(span);
    }
    Ok(blind_extrusion_from_carriers(
        &carriers, &planes, transform, None,
    ))
}

pub(in super::super) fn bounded_cylinder_span(
    frame: crate::surface::PositionalCylinderFrame,
    planes: &[([f64; 3], [f64; 3])],
) -> Option<ExtrusionCarrierSpan> {
    let axis = unit_length(*frame.frame().orthonormal_frame().axis());
    let vector = (|| -> Option<[f64; 3]> {
        let vector = match frame.length() {
            Some(length) => axis.map(|component| component * length.get()),
            None => {
                let scale = planes
                    .iter()
                    .flat_map(|(origin, _)| *origin)
                    .chain(frame.frame().origin())
                    .map(f64::abs)
                    .fold(1.0, f64::max);
                let tolerance = EPS_SWEEP_EXTENT_GEOMETRY * scale;
                let start_station = dot(frame.frame().origin(), axis);
                let mut terminal_offset: Option<f64> = None;
                for (origin, normal) in planes {
                    let normal = normalize(*normal)?;
                    let alignment = dot(normal, axis).abs();
                    if alignment >= 1.0 - EPS_SWEEP_EXTENT_DEGENERATE {
                        let offset = dot(*origin, axis) - start_station;
                        if offset.abs() > tolerance {
                            if let Some(existing) = terminal_offset {
                                if (offset - existing).abs() > tolerance {
                                    return None;
                                }
                            } else {
                                terminal_offset = Some(offset);
                            }
                        }
                    } else if alignment > EPS_SWEEP_EXTENT_DEGENERATE {
                        return None;
                    }
                }
                let offset = terminal_offset?;
                axis.map(|component| component * offset)
            }
        };
        Some(vector)
    })();
    let vector = vector?;
    let starts = vec![frame.frame().origin()];
    Some(ExtrusionCarrierSpan { starts, vector })
}

fn nurbs_translation_candidate(
    nurbs: &NurbsSurface,
    along_v: bool,
) -> Option<ExtrusionCarrierSpan> {
    let (degree, count, knots, periodic) = if along_v {
        (
            nurbs.v_degree(),
            nurbs.v_count(),
            nurbs.v_knots(),
            nurbs.v_periodic(),
        )
    } else {
        (
            nurbs.u_degree(),
            nurbs.u_count(),
            nurbs.u_knots(),
            nurbs.u_periodic(),
        )
    };
    let [first, second, third, fourth] = knots.as_slice() else {
        return None;
    };
    if !(degree == 1
        && count == 2
        && !periodic
        && first == second
        && third == fourth
        && first < third)
    {
        return None;
    }
    let u_count = nurbs.u_count();
    let v_count = nurbs.v_count();
    let pair_count = if along_v { u_count } else { v_count };
    let mut starts = Vec::new();
    let mut vector: Option<[f64; 3]> = None;
    for index in 0..pair_count {
        let (start_index, end_index) = if along_v {
            ((index, 0), (index, 1))
        } else {
            ((0, index), (1, index))
        };
        let start = nurbs.pole(start_index.0, start_index.1)?;
        let end = nurbs.pole(end_index.0, end_index.1)?;
        let start = [start.x, start.y, start.z];
        let end = [end.x, end.y, end.z];
        if let Some(start_weight) = nurbs.weight(start_index.0, start_index.1) {
            let start_weight = start_weight.get();
            let end_weight = nurbs.weight(end_index.0, end_index.1)?;
            let end_weight = end_weight.get();
            if (start_weight - end_weight).abs()
                > EPS_SWEEP_EXTENT_DEGENERATE * start_weight.abs().max(end_weight.abs()).max(1.0)
            {
                return None;
            }
        }
        let candidate = std::array::from_fn(|axis| end[axis] - start[axis]);
        if let Some(reference) = vector {
            let scale = reference
                .into_iter()
                .chain(candidate)
                .map(f64::abs)
                .fold(1.0, f64::max);
            if !candidate
                .into_iter()
                .zip(reference)
                .all(|(left, right)| (left - right).abs() <= EPS_SWEEP_EXTENT_GEOMETRY * scale)
            {
                return None;
            }
        } else {
            vector = Some(candidate);
        }
        starts.push(start);
    }
    vector.map(|vector| ExtrusionCarrierSpan { starts, vector })
}

pub(in super::super) fn nurbs_translation_span(
    nurbs: &NurbsSurface,
) -> Option<ExtrusionCarrierSpan> {
    let along_v = nurbs_translation_candidate(nurbs, true);
    let along_u = nurbs_translation_candidate(nurbs, false);
    match (along_v, along_u) {
        (Some(candidate), None) | (None, Some(candidate)) => Some(candidate),
        _ => None,
    }
}

pub(in super::super) fn generated_nurbs_translation_extent(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    transform: Option<&crate::placement::FeatureSectionTransform>,
) -> Result<Option<(ExtrudeExtent, [f64; 3])>, CodecError> {
    enum TranslationExtentSurface {
        Plane,
        Carrier,
    }
    let mut carriers = Vec::new();
    let mut planes = Vec::new();
    let local_planes = placed_planes(scan)?;
    let visible = crate::decode::uniqueness::UniqueById::new(&scan.surfaces.rows, |row| row.id);
    let mut saw_row = false;
    for row in scan
        .surfaces
        .rows
        .iter()
        .filter(|row| row.feature_id == feature_id)
    {
        saw_row = true;
        let kind = match row.kind {
            crate::surface::SurfaceKind::Plane => TranslationExtentSurface::Plane,
            crate::surface::SurfaceKind::Extrusion(_) => TranslationExtentSurface::Carrier,
            _ => return Ok(None),
        };
        if visible.get(row.id) != Some(row) {
            return Ok(None);
        }
        let Some(source_geometry) = unique_source_surface_geometry(ir, source_carriers, row.id)
        else {
            return Ok(None);
        };
        match kind {
            TranslationExtentSurface::Plane => {
                let plane = match source_geometry {
                    SourceSurfaceGeometry::Missing
                    | SourceSurfaceGeometry::Present(SurfaceGeometry::Solved(
                        SolvedSurfaceGeometry::Unknown { .. },
                    )) => local_planes.get(&row.id).copied(),
                    SourceSurfaceGeometry::Present(SurfaceGeometry::Solved(
                        SolvedSurfaceGeometry::Plane(_),
                    )) => Some(
                        match reconciled_model_plane(&local_planes, ir, source_carriers, row.id) {
                            Some(plane) => plane,
                            None => return Ok(None),
                        },
                    ),
                    SourceSurfaceGeometry::Present(_) => return Ok(None),
                };
                if let Some(plane) = plane {
                    planes.push((plane.origin, plane.normal));
                }
            }
            TranslationExtentSurface::Carrier => match source_geometry {
                SourceSurfaceGeometry::Missing => {}
                SourceSurfaceGeometry::Present(SurfaceGeometry::Solved(
                    SolvedSurfaceGeometry::Nurbs(nurbs),
                )) => {
                    let Some(span) = nurbs_translation_span(nurbs) else {
                        return Ok(None);
                    };
                    carriers.push(span);
                }
                SourceSurfaceGeometry::Present(SurfaceGeometry::Solved(
                    SolvedSurfaceGeometry::Unknown { .. },
                )) => {}
                SourceSurfaceGeometry::Present(_) => return Ok(None),
            },
        }
    }
    if !saw_row || carriers.is_empty() {
        return Ok(None);
    }
    let end_cap = (|| {
        let table = exactly_one(
            scan.features
                .entity_tables
                .iter()
                .filter(|table| table.feature_id == feature_id && table.table_class_id == 29),
        )?;
        let mut start = None;
        let mut end = None;
        let mut linked_sides = 0;
        for entry in &table.entries {
            match (entry.class_id(), entry.source_entity_id()) {
                (204, None) if start.replace(entry.entity_id).is_none() => {}
                (203, None) if end.replace(entry.entity_id).is_none() => {}
                (200, Some(_)) => {
                    let row = visible.get(entry.entity_id)?;
                    (row.feature_id == feature_id
                        && matches!(
                            row.kind,
                            crate::surface::SurfaceKind::Plane
                                | crate::surface::SurfaceKind::Extrusion(_)
                        ))
                    .then_some(())?;
                    linked_sides += 1;
                }
                (200, None) => {
                    let row = visible.get(entry.entity_id)?;
                    (row.feature_id == feature_id
                        && matches!(row.kind, crate::surface::SurfaceKind::Extrusion(_)))
                    .then_some(())?;
                }
                _ => return None,
            }
        }
        (linked_sides > 0).then_some(())?;
        let start = start?;
        let end = end?;
        (start != end).then_some(())?;
        for id in [start, end] {
            let row = exactly_one(
                scan.surfaces
                    .rows
                    .iter()
                    .chain(&scan.surfaces.nonvisible_rows)
                    .filter(|row| row.id == id),
            )?;
            (row.feature_id == feature_id && row.kind == crate::surface::SurfaceKind::Plane)
                .then_some(())?;
        }
        reconciled_model_plane(&local_planes, ir, source_carriers, end)
    })();
    Ok(blind_extrusion_from_carriers(
        &carriers, &planes, transform, end_cap,
    ))
}

struct RectilinearPlaneStation {
    pub(in super::super) coordinate: FiniteReal,
    pub(in super::super) reversed: bool,
}

struct RectilinearPlaneFamily {
    pub(in super::super) normal: UnitVector3,
    pub(in super::super) stations: Vec<RectilinearPlaneStation>,
}

#[derive(Clone, Copy)]
enum SectionPlaneEvidence {
    Missing,
    Ambiguous,
    Resolved(PlaneEquation),
}

fn normalized_plane(normal: [f64; 3], distance: f64) -> Option<PlaneEquation> {
    let magnitude = dot(normal, normal).sqrt();
    (magnitude.is_finite() && magnitude > 0.0 && distance.is_finite()).then_some(())?;
    let normal = normal.map(|component| component / magnitude);
    let distance = distance / magnitude;
    Some(PlaneEquation {
        origin: normal.map(|component| component * distance),
        normal,
    })
}

fn unit_plane(normal: cadmpeg_ir::units::UnitVector3, origin: [f64; 3]) -> Option<PlaneEquation> {
    let normal: [f64; 3] = cadmpeg_ir::math::Vector3::from(normal).into();
    let distance = dot(normal, origin);
    distance.is_finite().then_some(PlaneEquation {
        origin: normal.map(|component| component * distance),
        normal,
    })
}

fn section_plane_evidence(scan: &ContainerScan, id: u32) -> SectionPlaneEvidence {
    let mut datums = scan.planes.datums.iter().filter(|datum| datum.id == id);
    let datum = datums.next();
    let duplicate_datums = datums.next().is_some();
    let mut model_planes = scan
        .planes
        .local_systems
        .iter()
        .filter(|plane| plane.surface_id == id);
    let model_plane = model_planes.next();
    let duplicate_model_planes = model_planes.next().is_some();
    let model_equation = if duplicate_model_planes {
        None
    } else {
        model_plane.and_then(|plane| {
            let frame = plane.frame();
            frame
                .normal
                .zip(frame.origin)
                .and_then(|(normal, origin)| unit_plane(normal, origin))
        })
    };
    let has_outline = scan
        .planes
        .outlines
        .iter()
        .any(|plane| plane.surface_id == id);
    let (outline_equation, duplicate_outline_planes) = if has_outline {
        let mut planes = scan
            .planes
            .outlines
            .iter()
            .filter(|plane| plane.surface_id == id);
        let first = planes.next();
        let duplicate = planes.next().is_some();
        (
            first
                .filter(|_| !duplicate)
                .and_then(|plane| unit_plane(plane.normal, plane.origin)),
            duplicate,
        )
    } else {
        let mut planes = scan
            .planes
            .positional_frames
            .iter()
            .filter(|plane| plane.surface_id == id);
        let first = planes.next();
        let duplicate = planes.next().is_some();
        (
            first
                .filter(|_| !duplicate)
                .and_then(|plane| unit_plane(plane.normal, plane.origin)),
            duplicate,
        )
    };

    if duplicate_datums
        || (datum.is_some() && (model_equation.is_some() || outline_equation.is_some()))
    {
        return SectionPlaneEvidence::Ambiguous;
    }
    if let Some(datum) = datum {
        return normalized_plane(datum.plane().normal(), datum.plane().offset()).map_or(
            SectionPlaneEvidence::Ambiguous,
            SectionPlaneEvidence::Resolved,
        );
    }
    if let Some(equation) = model_equation {
        return SectionPlaneEvidence::Resolved(equation);
    }
    if duplicate_model_planes || duplicate_outline_planes {
        return SectionPlaneEvidence::Ambiguous;
    }
    outline_equation.map_or(
        SectionPlaneEvidence::Missing,
        SectionPlaneEvidence::Resolved,
    )
}

fn rectilinear_family_extent(
    family: &RectilinearPlaneFamily,
    start_reversed: bool,
    station_tolerance: f64,
) -> Option<([f64; 3], f64)> {
    let first = family
        .stations
        .iter()
        .min_by(|left, right| left.coordinate.get().total_cmp(&right.coordinate.get()))?;
    let last = family
        .stations
        .iter()
        .max_by(|left, right| left.coordinate.get().total_cmp(&right.coordinate.get()))?;
    ((last.coordinate.get() - first.coordinate.get()).abs() > station_tolerance).then_some(())?;
    let (start, end) = if first.reversed == start_reversed && last.reversed != start_reversed {
        (first.coordinate.get(), last.coordinate.get())
    } else if last.reversed == start_reversed && first.reversed != start_reversed {
        (last.coordinate.get(), first.coordinate.get())
    } else {
        return None;
    };
    let signed_length = end - start;
    let direction = if first.reversed == start_reversed {
        family.normal
    } else {
        family.normal.negated()
    };
    (signed_length.abs() > station_tolerance)
        .then_some(((*direction.as_raw()).into(), signed_length.abs()))
}

fn rectilinear_extent_from_section_plane(
    family: &RectilinearPlaneFamily,
    section_origin: [f64; 3],
    section_normal: [f64; 3],
    start_reversed: bool,
    station_tolerance: f64,
) -> Option<(ExtrudeExtent, [f64; 3])> {
    let (cap_direction, _) = rectilinear_family_extent(family, start_reversed, station_tolerance)?;
    let section_normal = normalize(section_normal)?;
    let family_normal: [f64; 3] = (*family.normal.as_raw()).into();
    (dot(section_normal, family_normal).abs() >= 1.0 - EPS_SWEEP_EXTENT_DEGENERATE).then_some(())?;
    let planes = family.stations.iter().map(|station| {
        (
            family_normal.map(|component| component * station.coordinate.get()),
            family_normal,
        )
    });
    let (extent, direction) =
        extrusion_extent_and_direction(section_origin, section_normal, planes)?;
    if matches!(extent, ExtrudeExtent::OneSided(_))
        && dot(cap_direction, direction) < 1.0 - EPS_SWEEP_EXTENT_DEGENERATE
    {
        return None;
    }
    Some((extent, direction))
}

pub(in super::super) fn generated_rectilinear_plane_extent(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    section: Option<&crate::feature::definitions::FeatureSection3d>,
) -> Result<Option<(ExtrudeExtent, [f64; 3])>, CodecError> {
    let Some(section) = section else {
        return Ok(None);
    };
    let Some(section_plane_id) = section.sketch_plane_entity_id else {
        return Ok(None);
    };
    let Some(sketch_plane_flip) = section.sketch_plane_flip else {
        return Ok(None);
    };
    let plane_flip = match sketch_plane_flip {
        crate::feature::definitions::BinaryFlag::Clear => false,
        crate::feature::definitions::BinaryFlag::Set => true,
    };
    let Some(orientation_flip) = section.orientation.section_flip else {
        return Ok(None);
    };
    let section_flip = match orientation_flip {
        crate::feature::definitions::BinaryFlag::Clear => false,
        crate::feature::definitions::BinaryFlag::Set => true,
    };
    let start_reversed = plane_flip ^ section_flip;
    let rows = || {
        scan.surfaces
            .rows
            .iter()
            .filter(|row| row.feature_id == feature_id)
    };
    if rows().count() < 4 || !rows().all(|row| row.kind == crate::surface::SurfaceKind::Plane) {
        return Ok(None);
    }

    let local_planes = placed_planes(scan)?;
    let mut planes = Vec::new();
    for row in rows() {
        if crate::surface::unique_surface_row(&scan.surfaces.rows, row.id) != Some(row) {
            return Ok(None);
        }
        let Some(SourceSurfaceGeometry::Present(source_geometry)) =
            unique_source_surface_geometry(ir, source_carriers, row.id)
        else {
            return Ok(None);
        };
        let plane = match source_geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. }) => {
                local_planes.get(&row.id).copied()
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_)) => {
                let Some(plane) =
                    reconciled_model_plane(&local_planes, ir, source_carriers, row.id)
                else {
                    return Ok(None);
                };
                Some(plane)
            }
            _ => return Ok(None),
        };
        let Some(plane) = plane else {
            continue;
        };
        let Some(plane) = canonical_plane(PlaneEquation {
            origin: plane.origin,
            normal: plane.normal,
        }) else {
            return Ok(None);
        };
        planes.push((plane, row.reversed));
    }

    let coordinate_scale = planes
        .iter()
        .flat_map(|(plane, _)| plane.origin)
        .map(f64::abs)
        .fold(1.0, f64::max);
    let station_tolerance = EPS_SWEEP_EXTENT_GEOMETRY * coordinate_scale;
    let mut families: Vec<RectilinearPlaneFamily> = Vec::new();
    for (plane, reversed) in planes {
        let Some((_, normal)) = plane.directed() else {
            return Ok(None);
        };
        let family = families.iter_mut().find(|family| {
            parallel::directions(family.normal, normal, EPS_SWEEP_EXTENT_DEGENERATE).is_some()
        });
        let family_normal = family.as_ref().map_or(normal, |family| family.normal);
        let Some(coordinate) =
            FiniteReal::new(Vector3::from(plane.origin).dot(*family_normal.as_raw()))
        else {
            return Ok(None);
        };
        let station = RectilinearPlaneStation {
            coordinate,
            reversed,
        };
        if let Some(family) = family {
            if let Some(known) = family.stations.iter().find(|known| {
                (coordinate.get() - known.coordinate.get()).abs() <= station_tolerance
            }) {
                if known.reversed != reversed {
                    return Ok(None);
                }
            } else {
                family.stations.push(station);
            }
        } else {
            if !families.iter().all(|family| {
                family.normal.as_raw().dot(*normal.as_raw()).abs() <= EPS_SWEEP_EXTENT_DEGENERATE
            }) {
                return Ok(None);
            }
            families.push(RectilinearPlaneFamily {
                normal,
                stations: vec![station],
            });
        }
    }
    if !(families.len() >= 2
        && families
            .iter()
            .filter(|family| family.stations.len() >= 2)
            .count()
            >= 2)
    {
        return Ok(None);
    }

    match section_plane_evidence(scan, section_plane_id) {
        SectionPlaneEvidence::Ambiguous => return Ok(None),
        SectionPlaneEvidence::Resolved(section_plane) => {
            let mut section_normal = section_plane.normal;
            if plane_flip {
                section_normal = section_normal.map(|component| -component);
            }
            if section_flip {
                section_normal = section_normal.map(|component| -component);
            }
            let mut axial_families = families.iter().filter(|family| {
                Vector3::from(section_normal)
                    .dot(*family.normal.as_raw())
                    .abs()
                    >= 1.0 - EPS_SWEEP_EXTENT_DEGENERATE
            });
            let Some(family) = axial_families.next() else {
                return Ok(None);
            };
            if axial_families.next().is_some() {
                return Ok(None);
            }
            return Ok(rectilinear_extent_from_section_plane(
                family,
                section_plane.origin,
                section_normal,
                start_reversed,
                station_tolerance,
            ));
        }
        SectionPlaneEvidence::Missing => {}
    }

    let mut candidates = families.iter().filter_map(|family| {
        let (direction, length) =
            rectilinear_family_extent(family, start_reversed, station_tolerance)?;
        Some((direction.map(|component| component * length), length))
    });
    let Some((vector, length)) = candidates.next() else {
        return Ok(None);
    };
    if candidates.next().is_some() {
        return Ok(None);
    }
    let Some(direction) = normalize(vector) else {
        return Ok(None);
    };
    let Some(length) = NonZeroLength::new(length) else {
        return Ok(None);
    };
    Ok(Some((ExtrudeExtent::OneSided(length), direction)))
}

pub(in super::super) fn directed_blind_extrusion_span(
    profile_direction: [f64; 3],
    extrusion_direction: [f64; 3],
    length: f64,
) -> Option<ExtrusionSpan> {
    let profile_direction = normalize(profile_direction)?;
    let extrusion_direction = normalize(extrusion_direction)?;
    let alignment = dot(profile_direction, extrusion_direction);
    (alignment.abs() >= 1.0 - EPS_SWEEP_EXTENT_GEOMETRY).then_some(())?;
    if alignment.is_sign_positive() {
        ExtrusionSpan::new(0.0, length)
    } else {
        ExtrusionSpan::new(-length, 0.0)
    }
}

fn feature_id_for_section_transform(
    definition: &crate::feature::definitions::FeatureDefinition,
    transform: &crate::placement::FeatureSectionTransform,
) -> Option<u32> {
    match (definition.identity.owner_feature_id(), transform.feature_id) {
        (Some(definition_feature_id), Some(transform_feature_id))
            if definition_feature_id != transform_feature_id =>
        {
            None
        }
        (Some(feature_id), _) | (_, Some(feature_id)) => Some(feature_id),
        (None, None) => None,
    }
}

/// Where the section of a feature lies in the model.
#[derive(Clone, Copy)]
pub(in super::super) enum SectionPlacement<'a> {
    Placed(&'a crate::placement::FeatureSectionTransform),
    Unplaced,
    /// Several section transforms name the feature.
    Ambiguous,
}

/// The interval between two caps along the section normal of `transform`, from a
/// point of the `start` cap and the travel to the end cap.
fn cap_interval(
    transform: &crate::placement::FeatureSectionTransform,
    start: [f64; 3],
    direction: [f64; 3],
    length: f64,
) -> Option<ExtrusionSpan> {
    let normal = normalize(transform.normal())?;
    let travel = directed_blind_extrusion_span(normal, direction, length)?;
    let [start, section] = [start, transform.origin()].map(|point| dot(point, normal));
    let tolerance = EPS_SWEEP_EXTENT_GEOMETRY * start.abs().max(section.abs()).max(length).max(1.0);
    let [lower, upper] = [travel.lower(), travel.upper()].map(|offset| {
        let offset = start - section + offset;
        if offset.abs() <= tolerance {
            0.0
        } else {
            offset
        }
    });
    ExtrusionSpan::new(lower, upper)
}

/// What the generated surfaces of a linear extrusion prove about its travel.
pub(in super::super) enum GeneratedTravel {
    /// The interval along the section normal, measured from the section plane.
    Interval {
        span: ExtrusionSpan,
        normal: [f64; 3],
    },
    Extent {
        extent: ExtrudeExtent,
        direction: [f64; 3],
        /// Whether the extent starts on the section plane.
        from_section: bool,
    },
    /// The caps fix the direction, and no surface that agrees with it fixes the
    /// extent.
    Direction([f64; 3]),
}

/// Reads the travel of a linear extrusion from its generated surfaces.
///
/// The first proof that gives an extent decides: arc cylinders of the placed
/// section, the ordered caps where they give its distance from the start cap,
/// planes normal to it, the ordered caps alone, then bounded cylinder or
/// translated spline sides. Caps can prove a direction without an extent. An
/// extent of a later proof must follow that direction.
pub(in super::super) fn generated_extrusion_travel(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    definition: Option<&crate::feature::definitions::FeatureDefinition>,
    placement: SectionPlacement<'_>,
) -> Result<Option<GeneratedTravel>, CodecError> {
    if let (SectionPlacement::Placed(transform), Some(definition)) = (placement, definition) {
        if let Some((extent, direction)) =
            generated_arc_cylinder_extent(scan, ir, source_carriers, definition, transform)
        {
            return Ok(Some(GeneratedTravel::Extent {
                extent,
                direction,
                from_section: true,
            }));
        }
    }
    let caps = generated_cap_plane_extent(scan, ir, source_carriers, feature_id)?;
    if let SectionPlacement::Placed(transform) = placement {
        let normal = transform.normal();
        if let Some((Some(ExtrudeExtent::OneSided(length)), direction)) = caps {
            let start = start_cap_point(scan, ir, source_carriers, feature_id, direction)?;
            let span =
                start.and_then(|start| cap_interval(transform, start, direction, length.get()));
            if let Some(span) = span {
                return Ok(Some(GeneratedTravel::Interval { span, normal }));
            }
        }
        let planes =
            definition.and_then(|_| feature_plane_equations(scan, ir, source_carriers, feature_id));
        if let Some(span) = planes.and_then(|planes| {
            let planes = planes.into_iter().map(|plane| (plane.origin, plane.normal));
            extrusion_span(transform.origin(), normal, planes)
        }) {
            return Ok(Some(GeneratedTravel::Interval { span, normal }));
        }
    }
    if let Some((Some(extent), direction)) = caps {
        return Ok(Some(GeneratedTravel::Extent {
            extent,
            direction,
            from_section: false,
        }));
    }
    let sides = match placement {
        SectionPlacement::Placed(transform) => {
            generated_side_extent(scan, ir, source_carriers, feature_id, Some(transform))?
        }
        SectionPlacement::Unplaced => {
            match generated_side_extent(scan, ir, source_carriers, feature_id, None)? {
                Some(extent) => Some(extent),
                None => generated_rectilinear_plane_extent(
                    scan,
                    ir,
                    source_carriers,
                    feature_id,
                    definition.and_then(|definition| definition.section_3d.as_ref()),
                )?,
            }
        }
        SectionPlacement::Ambiguous => None,
    };
    let from_section = matches!(placement, SectionPlacement::Placed(_));
    Ok(match (caps, sides) {
        (Some((_, caps)), Some((extent, direction)))
            if dot(caps, direction) >= 1.0 - EPS_SWEEP_DIRECTION_AGREEMENT =>
        {
            Some(GeneratedTravel::Extent {
                extent,
                direction,
                from_section,
            })
        }
        (Some((_, caps)), _) => Some(GeneratedTravel::Direction(caps)),
        (None, Some((extent, direction))) => Some(GeneratedTravel::Extent {
            extent,
            direction,
            from_section,
        }),
        (None, None) => None,
    })
}

/// The extent of the bounded cylinder sides, or of the translated spline sides.
fn generated_side_extent(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    transform: Option<&crate::placement::FeatureSectionTransform>,
) -> Result<Option<(ExtrudeExtent, [f64; 3])>, CodecError> {
    let cylinders =
        generated_bounded_cylinder_extent(scan, ir, source_carriers, feature_id, transform)?;
    if cylinders.is_some() {
        return Ok(cylinders);
    }
    generated_nurbs_translation_extent(scan, ir, source_carriers, feature_id, transform)
}

/// The interval of a linear extrusion about its placed section plane.
pub(in super::super) fn resolved_feature_extrusion_span(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    definition: &crate::feature::definitions::FeatureDefinition,
    transform: &crate::placement::FeatureSectionTransform,
) -> Result<Option<ExtrusionSpan>, CodecError> {
    let Some(feature_id) = feature_id_for_section_transform(definition, transform) else {
        return Ok(None);
    };
    let travel = generated_extrusion_travel(
        scan,
        ir,
        source_carriers,
        feature_id,
        Some(definition),
        SectionPlacement::Placed(transform),
    )?;
    Ok(travel.and_then(|travel| match travel {
        GeneratedTravel::Interval { span, .. } => Some(span),
        GeneratedTravel::Extent {
            extent: ExtrudeExtent::OneSided(length),
            direction,
            ..
        } => directed_blind_extrusion_span(transform.normal(), direction, length.get()),
        GeneratedTravel::Extent { .. } | GeneratedTravel::Direction(_) => None,
    }))
}

#[cfg(test)]
mod blind_tests;

#[cfg(test)]
mod rectilinear_tests;

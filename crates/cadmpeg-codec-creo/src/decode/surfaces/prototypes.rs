// SPDX-License-Identifier: Apache-2.0
//! Surface prototype parameters and first-instance prototype surfaces.

use crate::decode::source_carriers::SurfaceRecord;
use crate::vecmath::normalize;
use std::collections::BTreeMap;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{nurbs::NurbsSurface, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::AnnotationBuilder;

use crate::container::ContainerScan;
use crate::lane_refusal::JoinedLaneRecords;
use crate::legacy_geometry::LegacySurfaceNamespace;
use crate::surface::cylinder_frame_readers::CylinderRotationFrame;
use crate::surface::revolution::complete_rows;
use crate::surface::{SurfaceParameterRecord, SurfacePrototypeRecord};

use super::super::sweep::nurbs::interpolation_spline_surface;
use crate::vecmath::{dot, local_system_lanes};

const EPS_PROTOTYPE_AGREEMENT: f64 = 1.0e-10;

fn push_prototype_loss(
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    code: crate::loss::CreoLossCode,
    message: impl std::fmt::Display,
) {
    let message = format!("{message}");
    losses.push(code.note(message));
}

pub(in super::super) fn prototype_scalar(
    record: &crate::surface::SurfacePrototypeRecord,
    name: &str,
) -> Option<f64> {
    match &record.field(name)?.value {
        crate::surface::SurfaceNamedValue::ScalarSequence(values) if values.len() == 1 => {
            Some(values[0])
        }
        _ => None,
    }
}

fn prototype_vector_array(
    record: &crate::surface::SurfacePrototypeRecord,
    name: &str,
) -> Option<Vec<[f64; 3]>> {
    let field = record.field(name)?;
    let crate::surface::SurfaceNamedValue::ScalarArray(array) = &field.value else {
        return None;
    };
    if array.count() != 3 {
        return None;
    }
    let mut triples = Vec::new();
    for coordinates in array.values().chunks_exact(3) {
        let [Some(x), Some(y), Some(z)] = coordinates else {
            return None;
        };
        triples.push([*x, *y, *z]);
    }
    Some(triples)
}

fn prototype_parameter_array(
    record: &crate::surface::SurfacePrototypeRecord,
    name: &str,
) -> Option<Vec<f64>> {
    let field = record.field(name)?;
    let crate::surface::SurfaceNamedValue::CountedScalarArray(array) = &field.value else {
        return None;
    };
    let mut parameters = Vec::new();
    for value in array.values() {
        let Some(value) = value else {
            return None;
        };
        parameters.push(*value);
    }
    Some(parameters)
}

fn prototype_spline_nurbs(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    record: &crate::surface::SurfacePrototypeRecord,
    refusal: &mut crate::lane_refusal::LaneRefusals,
) -> Result<Option<NurbsSurface>, cadmpeg_core::CodecError> {
    let Some(points) = prototype_vector_array(record, "i_points") else {
        return Ok(None);
    };
    let Some(u_parameters) = prototype_parameter_array(record, "u_params") else {
        return Ok(None);
    };
    let Some(v_parameters) = prototype_parameter_array(record, "v_params") else {
        return Ok(None);
    };
    let Some(u_derivatives) = prototype_vector_array(record, "end_u_tangts") else {
        return Ok(None);
    };
    let Some(v_derivatives) = prototype_vector_array(record, "end_v_tangts") else {
        return Ok(None);
    };
    let Some(mixed) = prototype_vector_array(record, "end_uv_deriv") else {
        return Ok(None);
    };
    let Ok(mixed_derivatives) = <[[f64; 3]; 4]>::try_from(mixed) else {
        return Ok(None);
    };
    let Some(grid) = crate::interpolation_grid::InterpolationGrid::try_new(
        points,
        u_parameters,
        v_parameters,
        u_derivatives,
        v_derivatives,
        mixed_derivatives,
    )?
    else {
        return Ok(None);
    };
    interpolation_spline_surface(
        ctx,
        &grid,
        &format_args!(
            "VisibGeom surface prototype record at offset {}",
            record.offset
        ),
        refusal,
    )
}

pub(in super::super) type PrototypeLocalFrame = ([f64; 3], [f64; 3], [f64; 3]);

fn prototype_local_frame(
    record: &crate::surface::SurfacePrototypeRecord,
) -> Option<PrototypeLocalFrame> {
    let crate::surface::SurfaceNamedValue::ScalarArray(array) = &record.field("local_sys")?.value
    else {
        return None;
    };
    (array.dimensions() == 4 && array.count() == 3).then_some(())?;
    let values: &[Option<f64>; 12] = array.values().try_into().ok()?;
    let mut slots = [0.0; 12];
    for (slot, value) in slots.iter_mut().zip(values) {
        *slot = (*value)?;
    }
    slots.iter().all(|value| value.is_finite()).then_some(())?;
    let [first, middle, third, origin] = local_system_lanes(slots);
    let first_norm = dot(first, first).sqrt();
    let reference = normalize(first)?;
    let torus = matches!(
        record.family,
        crate::surface::SurfacePrototypeFamily::Torus(_)
    );
    let mut second_candidates =
        [(middle, torus), (third, true)]
            .into_iter()
            .filter_map(|(candidate, eligible)| {
                let candidate_norm = dot(candidate, candidate).sqrt();
                let equal_scale = (first_norm - candidate_norm).abs()
                    <= EPS_PROTOTYPE_AGREEMENT * first_norm.max(candidate_norm);
                eligible
                    .then_some(())
                    .filter(|()| {
                        equal_scale
                            && dot(reference, candidate).abs()
                                <= EPS_PROTOTYPE_AGREEMENT * candidate_norm
                    })
                    .and_then(|()| normalize(candidate))
            });
    let second = second_candidates.next()?;
    second_candidates.next().is_none().then_some(())?;
    let axis = normalize(<[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(reference).cross(cadmpeg_ir::math::Vector3::from(second)),
    ))?;
    Some((origin, axis, reference))
}

fn prototype_analytic_local_frame(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    record: &crate::surface::SurfacePrototypeRecord,
    surface_id: u32,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<PrototypeLocalFrame>, cadmpeg_core::CodecError> {
    let generic = prototype_local_frame(record);
    let Some(field) = record.field("local_sys") else {
        return Ok(generic);
    };
    let Some(body) = field
        .body
        .strip_prefix(&[crate::psb::token::SCALAR_BODY, 4, 3])
    else {
        return Ok(generic);
    };
    let cache = crate::scalar::ScalarCache::default();
    if matches!(
        record.family,
        crate::surface::SurfacePrototypeFamily::Cylinder
            | crate::surface::SurfacePrototypeFamily::Torus(_)
    ) {
        if let Some((values, end)) = crate::scalar::decode_cylinder_rotation_prefix(body, &cache) {
            if end != body.len() && body.get(end..) != Some(&[0xe1]) {
                losses.push(crate::loss::CreoLossCode::CylinderRotationFrameUnresolved.note(format!(
                    "Cylinder {surface_id} prototype at byte {} has trailing rotation-frame bytes; its source remains native",
                    field.value_offset,
                )));
                return Ok(None);
            }
            let slots = values.get();
            let reference = [slots[0], slots[3], slots[6]];
            let axis = [slots[2], slots[5], slots[8]];
            return Ok(Some(([slots[9], slots[10], slots[11]], axis, reference)));
        }
        if matches!(
            record.family,
            crate::surface::SurfacePrototypeFamily::Torus(_)
        ) {
            if let Some((values, end)) =
                crate::scalar::decode_positional_torus_local_system_prefix(body, &cache)
            {
                if (end == body.len() || body.get(end..) == Some(&[0xe1]))
                    && crate::scalar::rotation_plane_axes(values.as_raw()).is_some()
                {
                    let slots = values.get();
                    let reference = [slots[0], slots[3], slots[6]];
                    let axis = [slots[2], slots[5], slots[8]];
                    return Ok(Some(([slots[9], slots[10], slots[11]], axis, reference)));
                }
            }
        }
    }
    if !crate::scalar::axis_unit_matrix_body(body, &cache) {
        return Ok(generic);
    }
    let parsed = crate::surface::complete_plane_local_system(
        ctx,
        body,
        &crate::scalar::ScalarCache::default(),
        losses,
    )?;
    let frame = parsed.and_then(|(slots, layout)| {
        let local = crate::surface::PlaneLocalSystem {
            surface_id,
            body: Vec::new(),
            slots: slots.get().map(Some),
            layout: Some(layout),
            classification: crate::surface::LocalSystemClassification::Simple,
            row_offset: record.offset,
            offset: field.value_offset,
        };
        let frame = local.frame();
        Some((frame.origin?, frame.normal()?, frame.u_axis()?))
    });
    if frame.is_none() {
        losses.push(crate::loss::CreoLossCode::PrototypeLocalSystemUnresolved.note(format!(
            "Surface {surface_id} prototype local system at byte {} has no complete admitted plane frame; its bytes remain native",
            field.value_offset
        )));
    }
    Ok(frame)
}

fn first_instance_surface_row(
    rows: &[crate::surface::SurfaceRow],
    frame_start: usize,
    frame_end: usize,
    prototype_offset: usize,
    row_kind: crate::surface::SurfaceKind,
) -> Option<&crate::surface::SurfaceRow> {
    let previous = rows
        .iter()
        .filter(|row| {
            row.offset >= frame_start && row.offset < frame_end && row.offset < prototype_offset
        })
        .max_by_key(|row| row.offset);
    if previous.is_some_and(|row| row.kind == row_kind) {
        return previous;
    }
    rows.iter()
        .filter(|row| row.offset >= frame_start && row.offset < frame_end)
        .filter(|row| row.offset > prototype_offset && row.kind == row_kind)
        .min_by_key(|row| row.offset)
}

fn section_complete_surface_arrays(
    scan: &ContainerScan<'_>,
    section: &crate::container::Section,
) -> Result<Option<Vec<(usize, usize)>>, cadmpeg_core::CodecError> {
    if scan.framing.data.is_empty() {
        return Ok(None);
    }
    let Some(payload) = crate::container::section_region(&scan.framing.data, section) else {
        return Err(cadmpeg_core::CodecError::malformed(format!(
            "creo section `{}` declares the region {}..{}, past the scanned file length {}",
            section.name(),
            section.offset(),
            section.end(),
            scan.framing.data.len(),
        )));
    };
    Ok(Some(crate::surface::complete_surface_array_bounds(payload)))
}

fn surface_prototype_frame_bounds(
    section: &crate::container::Section,
    complete_bounds: Option<&[(usize, usize)]>,
    prototype_offset: usize,
) -> Result<Option<(usize, usize)>, cadmpeg_core::CodecError> {
    let Some(complete_bounds) = complete_bounds else {
        return Ok(Some((section.offset(), section.end())));
    };
    let Some(relative_prototype_offset) = prototype_offset.checked_sub(section.offset()) else {
        return Ok(None);
    };
    let mut matches = complete_bounds.iter().filter(|(start, end)| {
        relative_prototype_offset >= *start && relative_prototype_offset < *end
    });
    let Some(&(start, end)) = matches.next() else {
        return Ok(None);
    };
    if matches.next().is_some() {
        return Ok(None);
    }
    Ok(Some((
        frame_bound(section, start)?,
        frame_bound(section, end)?,
    )))
}

fn frame_bound(
    section: &crate::container::Section,
    relative: usize,
) -> Result<usize, cadmpeg_core::CodecError> {
    let Some(bound) = section.offset().checked_add(relative) else {
        return Err(cadmpeg_core::CodecError::malformed(format!(
            "section {} states offset {} and a surface array bound at {relative}, which do not \
         form an address",
            section.name(),
            section.offset()
        )));
    };
    Ok(bound)
}

#[derive(Clone, Copy)]
pub(in super::super) enum SupportedPrototype<'a> {
    Plane(&'a crate::surface::SurfacePrototypeRecord),
    Cylinder(&'a crate::surface::SurfacePrototypeRecord),
    Cone(&'a crate::surface::SurfacePrototypeRecord),
    Torus(&'a crate::surface::SurfacePrototypeRecord),
    Spline(&'a crate::surface::SurfacePrototypeRecord),
}

impl<'a> SupportedPrototype<'a> {
    pub(in super::super) fn record(self) -> &'a crate::surface::SurfacePrototypeRecord {
        match self {
            Self::Plane(record)
            | Self::Cylinder(record)
            | Self::Cone(record)
            | Self::Torus(record)
            | Self::Spline(record) => record,
        }
    }
}

pub(in super::super) type PrototypeAssociation<'a> = (
    SupportedPrototype<'a>,
    &'a crate::surface::SurfaceRow,
    &'a crate::container::Section,
    (usize, usize),
);

pub(in super::super) fn unique_surface_prototype_associations<'a>(
    scan: &'a ContainerScan<'_>,
) -> Result<Vec<PrototypeAssociation<'a>>, cadmpeg_core::CodecError> {
    let mut associations = Vec::new();
    let mut section_arrays = BTreeMap::<usize, Option<Vec<(usize, usize)>>>::new();
    for record in &scan.surfaces.prototype_records {
        let (prototype, row_kind) = match record.family {
            crate::surface::SurfacePrototypeFamily::Plane => (
                SupportedPrototype::Plane(record),
                crate::surface::SurfaceKind::Plane,
            ),
            crate::surface::SurfacePrototypeFamily::Cylinder => (
                SupportedPrototype::Cylinder(record),
                crate::surface::SurfaceKind::Cylinder,
            ),
            crate::surface::SurfacePrototypeFamily::Cone => (
                SupportedPrototype::Cone(record),
                crate::surface::SurfaceKind::Cone,
            ),
            crate::surface::SurfacePrototypeFamily::Torus(_) => (
                SupportedPrototype::Torus(record),
                crate::surface::SurfaceKind::TorusOrSphere,
            ),
            crate::surface::SurfacePrototypeFamily::Spline(_) => (
                SupportedPrototype::Spline(record),
                crate::surface::SurfaceKind::Spline,
            ),
            _ => continue,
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
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(section_complete_surface_arrays(scan, section)?)
            }
        };
        let Some((adjacent_start, adjacent_end)) =
            surface_prototype_frame_bounds(section, complete_bounds.as_deref(), record.offset)?
        else {
            continue;
        };
        let Some(row) = first_instance_surface_row(
            &scan.surfaces.rows,
            adjacent_start,
            adjacent_end,
            record.offset,
            row_kind,
        ) else {
            continue;
        };
        if crate::surface::unique_surface_row(&scan.surfaces.rows, row.id)
            .is_none_or(|unique| unique.offset != row.offset)
        {
            continue;
        }
        if scan
            .surfaces
            .withheld_cone_origin_surface_ids
            .contains(&row.id)
        {
            continue;
        }
        associations.push((prototype, row, section, (adjacent_start, adjacent_end)));
    }
    let mut association_counts = BTreeMap::<usize, usize>::new();
    for (_, row, _, _) in &associations {
        let count = match association_counts.entry(row.offset) {
            std::collections::btree_map::Entry::Vacant(entry) => entry.insert(0),
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
        };
        *count += 1;
    }
    associations.retain(|(_, row, _, _)| association_counts.get(&row.offset) == Some(&1));
    Ok(associations)
}

pub(in super::super) fn first_instance_plane_frames(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
) -> Result<BTreeMap<u32, PrototypeLocalFrame>, cadmpeg_core::CodecError> {
    let mut frames = BTreeMap::new();
    if scan.framing.layout != crate::container::Layout::Nd {
        return Ok(frames);
    }
    let mut losses_reported_at_transfer = Vec::new();
    for (prototype, row, _, _) in unique_surface_prototype_associations(scan)? {
        let SupportedPrototype::Plane(record) = prototype else {
            continue;
        };
        if let Some(frame) =
            prototype_analytic_local_frame(ctx, record, row.id, &mut losses_reported_at_transfer)?
        {
            frames.insert(row.id, frame);
        }
    }
    Ok(frames)
}

pub(in super::super) fn first_instance_nonvisible_plane_frames(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<BTreeMap<u32, PrototypeLocalFrame>, cadmpeg_core::CodecError> {
    let mut frames = BTreeMap::new();
    if scan.framing.layout != crate::container::Layout::Nd {
        return Ok(frames);
    }
    let rows = &scan.surfaces.nonvisible_rows;
    let mut bound = BTreeMap::<usize, Vec<&crate::surface::SurfacePrototypeRecord>>::new();
    for record in &scan.surfaces.nonvisible_prototype_records {
        if record.family != crate::surface::SurfacePrototypeFamily::Plane {
            continue;
        }
        let Some(section) = scan
            .framing
            .sections
            .iter()
            .find(|section| section.contains(record.offset))
        else {
            continue;
        };
        let Some(payload) = scan.framing.data.get(section.offset()..section.end()) else {
            continue;
        };
        let complete = crate::surface::counted_row_bounds(payload);
        let Some(relative) = record.offset.checked_sub(section.offset()) else {
            continue;
        };
        let mut owners = complete.iter().enumerate().filter(|(index, (row, end))| {
            let next = complete
                .get(index + 1)
                .filter(|(_, next_end)| next_end == end)
                .map_or(*end, |(next, _)| next.offset);
            row.offset < relative && relative < next
        });
        let Some((_, (local_row, _))) = owners.next() else {
            continue;
        };
        if owners.next().is_some() {
            continue;
        }
        let Some(offset) = section.offset().checked_add(local_row.offset) else {
            continue;
        };
        let Some(row) = rows.iter().find(|row| row.offset == offset) else {
            continue;
        };
        if row.kind == crate::surface::SurfaceKind::Plane
            && crate::surface::unique_surface_row(rows, row.id) == Some(row)
        {
            bound.entry(row.offset).or_default().push(record);
        }
    }
    for (offset, records) in bound {
        let [record] = records.as_slice() else {
            continue;
        };
        let Some(row) = rows.iter().find(|row| row.offset == offset) else {
            continue;
        };
        if let Some(frame) = prototype_analytic_local_frame(ctx, record, row.id, losses)? {
            frames.insert(row.id, frame);
        }
    }
    Ok(frames)
}

pub(in super::super) fn frame_places_plane(
    (frame_origin, axis, _): PrototypeLocalFrame,
    origin: [f64; 3],
    normal: [f64; 3],
) -> bool {
    let Some(axis) = normalize(axis) else {
        return false;
    };
    let offset: [f64; 3] = std::array::from_fn(|index| frame_origin[index] - origin[index]);
    let scale = frame_origin
        .into_iter()
        .chain(origin)
        .map(f64::abs)
        .fold(1.0, f64::max);
    dot(axis, normal).abs() >= 1.0 - EPS_PROTOTYPE_AGREEMENT
        && dot(offset, normal).abs() <= EPS_PROTOTYPE_AGREEMENT * scale
}

fn first_instance_parameter<'a>(
    scan: &'a ContainerScan<'_>,
    row: &crate::surface::SurfaceRow,
) -> Option<&'a SurfaceParameterRecord> {
    crate::surface::unique_surface_parameter(&scan.surfaces.parameters, row.id)
        .filter(|parameter| parameter.offset == row.offset)
}

fn complete_named_carrier<T>(
    scan: &ContainerScan<'_>,
    row: &crate::surface::SurfaceRow,
    record: &SurfacePrototypeRecord,
    read: fn(Option<&SurfaceParameterRecord>, &SurfacePrototypeRecord) -> Option<T>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<T> {
    let parameter = first_instance_parameter(scan, row);
    let stated = scan
        .surfaces
        .parameters
        .iter()
        .any(|candidate| candidate.surface_id == row.id);
    (parameter.is_some() || !stated).then_some(())?;
    let carrier = read(parameter, record)?;
    if complete_rows::named_extent_assumed(row.kind, parameter, record) {
        losses.push(complete_rows::extent_assumed_note(row.id, row.offset));
    }
    Some(carrier)
}

pub(in super::super) fn transfer_first_instance_prototype_surfaces(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    if scan.framing.layout != crate::container::Layout::Nd {
        return Ok(0);
    }
    let mut transferred = 0;
    let mut section_replays = BTreeMap::<usize, SectionSplineReplays>::new();
    for (prototype, row, section, _) in unique_surface_prototype_associations(scan)? {
        let record = prototype.record();
        let geometry = match prototype {
            SupportedPrototype::Plane(_) => {
                let Some((origin, axis, reference)) =
                    prototype_analytic_local_frame(ctx, record, row.id, losses)?
                else {
                    continue;
                };
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    match cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::from(origin),
                        Vector3::from(axis),
                        Vector3::from(reference),
                    ) {
                        Ok(payload) => payload,
                        Err(_) => continue,
                    },
                ))
            }
            SupportedPrototype::Cylinder(_) => {
                if crate::surface::unique_surface_parameter(&scan.surfaces.parameters, row.id)
                    .is_some_and(crate::surface::SurfaceParameterRecord::rotation_cylinder_refused)
                {
                    continue;
                }
                let named = crate::surface::unique_surface_parameter(
                    &scan.surfaces.parameters,
                    row.id,
                )
                .and_then(|parameter| {
                    crate::surface::cylinder_frame_readers::named_rotation_cylinder_parameter_frame(
                        parameter,
                        record,
                        &crate::scalar::ScalarCache::default(),
                    )
                });
                let (origin, axis, reference, radius) = match named {
                    Some(
                        CylinderRotationFrame::Admitted(frame)
                        | CylinderRotationFrame::CompleteRow(frame),
                    ) => (
                        frame.frame().origin(),
                        frame.frame().axis(),
                        frame.frame().ref_direction(),
                        frame.radius().get(),
                    ),
                    Some(CylinderRotationFrame::Unresolved) => continue,
                    None => {
                        let Some((origin, axis, reference)) =
                            prototype_analytic_local_frame(ctx, record, row.id, losses)?
                        else {
                            continue;
                        };
                        let Some(radius) = prototype_scalar(record, "radius")
                            .filter(|radius| radius.is_finite() && *radius > 0.0)
                        else {
                            continue;
                        };
                        (origin, axis, reference, radius)
                    }
                };
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                    match cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                        Point3::from(origin),
                        Vector3::from(axis),
                        Vector3::from(reference),
                        radius,
                    ) {
                        Ok(payload) => payload,
                        Err(_) => continue,
                    },
                ))
            }
            SupportedPrototype::Torus(_) => {
                let parameter = first_instance_parameter(scan, row);
                let complete =
                    complete_named_carrier(scan, row, record, complete_rows::named_torus, losses);
                let (origin, axis, reference, radius1, radius2) = if let Some(frame) = complete {
                    (
                        frame.frame().origin(),
                        frame.frame().axis(),
                        frame.frame().ref_direction(),
                        frame.major_radius().get(),
                        frame.minor_radius().get(),
                    )
                } else {
                    let Some((origin, axis, reference)) =
                        prototype_analytic_local_frame(ctx, record, row.id, losses)?
                    else {
                        continue;
                    };
                    let prototype_radii = match (
                        prototype_scalar(record, "radius1")
                            .filter(|radius| radius.is_finite() && *radius >= 0.0),
                        prototype_scalar(record, "radius2")
                            .filter(|radius| radius.is_finite() && *radius > 0.0),
                    ) {
                        (Some(radius1), Some(radius2)) => Some([radius1, radius2]),
                        _ => None,
                    };
                    let radii = parameter
                        .and_then(SurfaceParameterRecord::torus_radius_overrides)
                        .map(|overrides| [overrides.radius1, overrides.radius2])
                        .or(prototype_radii);
                    let Some([radius1, radius2]) = radii else {
                        continue;
                    };
                    (origin, axis, reference, radius1, radius2)
                };
                let point = Point3::from(origin);
                let axis = Vector3::from(axis);
                let reference = Vector3::from(reference);
                if radius1 == 0.0 {
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
                        match cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                            point, axis, reference, radius2,
                        ) {
                            Ok(payload) => payload,
                            Err(_) => continue,
                        },
                    ))
                } else {
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
                        match cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
                            point, axis, reference, radius1, radius2,
                        ) {
                            Ok(payload) => payload,
                            Err(_) => continue,
                        },
                    ))
                }
            }
            SupportedPrototype::Cone(_) => {
                let complete =
                    complete_named_carrier(scan, row, record, complete_rows::named_cone, losses);
                let Some(frame) = complete.or_else(|| crate::surface::prototype_cone_frame(record))
                else {
                    continue;
                };
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(super::apex_cone(
                    frame.frame(),
                    frame.half_angle(),
                )))
            }
            SupportedPrototype::Spline(_) => {
                let mut refusal = crate::lane_refusal::LaneRefusals::new();
                if owns_spline_row(scan, section, row, &mut section_replays)? {
                    continue;
                }
                let nurbs = prototype_spline_nurbs(ctx, record, &mut refusal)?;
                let refused = refusal.take_records();
                let Some(nurbs) = nurbs.filter(|_| refused.is_empty()) else {
                    if !refused.is_empty() {
                        push_prototype_loss(
                            losses,
                            crate::loss::CreoLossCode::VisibGeomSurfaceUntransferred,
                            format_args!(
                                "VisibGeom surface row {} states a spline prototype at offset {} \
                                 that forms no NURBS carrier: {}",
                                row.id,
                                record.offset,
                                JoinedLaneRecords(&refused)
                            ),
                        );
                    }
                    continue;
                };
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs))
            }
        };
        let id = crate::identity::compose_checked::<SurfaceId>(
            &crate::identity::VISIBGEOM_SURFACE,
            row.id,
        )?;
        if ir.geometry.surfaces.iter().any(|surface| surface.id == id) {
            continue;
        }
        source_carriers.admit_row_surface(
            ctx,
            ir,
            annotations,
            id,
            geometry,
            SurfaceRecord {
                section: section.name(),
                offset: record.offset,
                tag: "first_instance_surface_prototype",
                object: format_args!("{}:{}", section.name(), row.id),
            },
        )?;
        transferred += 1;
    }
    Ok(transferred)
}

struct SectionSplineReplays {
    relative_rows: Vec<crate::surface::SurfaceRow>,
    prototypes: crate::surface::SplineReplayPrototypes,
    cache: Option<crate::scalar::ScalarCache>,
}

impl SectionSplineReplays {
    fn new(scan: &ContainerScan, section: &crate::container::Section) -> Self {
        Self {
            relative_rows: relative_surface_rows(&scan.surfaces.rows, section),
            prototypes: crate::surface::SplineReplayPrototypes::default(),
            cache: None,
        }
    }
}

fn owns_spline_row(
    scan: &ContainerScan,
    section: &crate::container::Section,
    row: &crate::surface::SurfaceRow,
    sections: &mut BTreeMap<usize, SectionSplineReplays>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let Some(payload) = crate::container::section_region(&scan.framing.data, section) else {
        return Ok(false);
    };
    let Some(offset) = row.offset.checked_sub(section.offset()) else {
        return Ok(false);
    };
    let state = sections
        .entry(section.offset())
        .or_insert_with(|| SectionSplineReplays::new(scan, section));
    state
        .prototypes
        .owns_row(payload, &state.relative_rows, offset)
}

fn relative_surface_rows(
    rows: &[crate::surface::SurfaceRow],
    section: &crate::container::Section,
) -> Vec<crate::surface::SurfaceRow> {
    let mut relative = Vec::new();
    for candidate in rows.iter().filter(|row| section.contains(row.offset)) {
        let Some(offset) = candidate.offset.checked_sub(section.offset()) else {
            continue;
        };
        let mut row = candidate.clone();
        row.offset = offset;
        relative.push(row);
    }
    relative
}

pub(in super::super) fn transfer_positional_spline_replays(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    if scan.framing.layout != crate::container::Layout::Nd {
        return Ok(0);
    }
    let mut transferred = 0;
    let mut section_replays = BTreeMap::<usize, SectionSplineReplays>::new();
    for parameter in &scan.surfaces.parameters {
        let Some(row) =
            crate::surface::unique_surface_row(&scan.surfaces.rows, parameter.surface_id)
        else {
            continue;
        };
        if row.kind != crate::surface::SurfaceKind::Spline || row.offset != parameter.offset {
            continue;
        }
        let mut sections = scan
            .framing
            .sections
            .iter()
            .enumerate()
            .filter(|(_, section)| section.contains(row.offset));
        let Some((section_index, section)) = sections.next() else {
            continue;
        };
        if sections.next().is_some() {
            continue;
        }
        let Some(payload) = crate::container::section_region(&scan.framing.data, section) else {
            continue;
        };
        let Some(relative_row_offset) = row.offset.checked_sub(section.offset()) else {
            continue;
        };
        let relative_row = {
            let mut row = row.clone();
            row.offset = relative_row_offset;
            row
        };
        let SectionSplineReplays {
            relative_rows,
            prototypes,
            cache,
        } = section_replays
            .entry(section_index)
            .or_insert_with(|| SectionSplineReplays::new(scan, section));
        let recognized = prototypes.owns_row(payload, relative_rows, relative_row_offset)?;
        let complete = prototypes.complete_row(payload, relative_rows, relative_row_offset)?;
        let inherited_extents = complete.is_some_and(|read| read.inherited_extents);
        let replay = if let Some(read) = complete {
            read.grid.clone()
        } else if recognized
            || parameter.boundary != crate::surface::SurfaceBodyBoundary::CompoundClose
        {
            continue;
        } else {
            let Some(prototype) = crate::surface::positional_spline_replay_prototype(
                ctx,
                payload,
                relative_rows,
                &relative_row,
                prototypes,
            )?
            else {
                continue;
            };
            let cache =
                cache.get_or_insert_with(|| crate::scalar::ScalarCache::from_section(payload));
            let Some(replay) =
                crate::surface::decode_positional_spline_replay(&parameter.body, prototype, cache)?
            else {
                continue;
            };
            replay
        };
        let mut refusal = crate::lane_refusal::LaneRefusals::new();
        let nurbs = interpolation_spline_surface(
            ctx,
            &replay,
            &format_args!(
                "VisibGeom surface row {} positional spline replay at offset {}",
                row.id, parameter.body_offset
            ),
            &mut refusal,
        )?;
        let refused = refusal.take_records();
        let Some(nurbs) = nurbs.filter(|_| refused.is_empty()) else {
            if !refused.is_empty() {
                push_prototype_loss(
                    losses,
                    crate::loss::CreoLossCode::VisibGeomSurfaceUntransferred,
                    format_args!(
                        "VisibGeom surface row {} states a positional spline replay at offset {} \
                         that forms no NURBS carrier: {}",
                        row.id,
                        parameter.body_offset,
                        JoinedLaneRecords(&refused)
                    ),
                );
            }
            continue;
        };
        let id = crate::identity::compose_checked::<SurfaceId>(
            &crate::identity::VISIBGEOM_SURFACE,
            row.id,
        )?;
        if ir.geometry.surfaces.iter().any(|surface| surface.id == id) {
            continue;
        }
        source_carriers.admit_row_surface(
            ctx,
            ir,
            annotations,
            id,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
            SurfaceRecord {
                section: section.name(),
                offset: parameter.body_offset,
                tag: "positional_spline_prototype_replay",
                object: format_args!("{}:{}", section.name(), row.id),
            },
        )?;
        if inherited_extents {
            losses.push(crate::loss::CreoLossCode::SplineRowExtentsAssumed.note(format!(
                "Spline surface {} assumes omitted array extents from the preceding complete spline row", row.id
            )));
        }
        transferred += 1;
    }
    Ok(transferred)
}

fn legacy_carrier_counts(ids: impl IntoIterator<Item = u32>) -> BTreeMap<u32, usize> {
    let mut counts = BTreeMap::new();
    for id in ids {
        if let Some(count) = counts.get_mut(&id) {
            *count += 1;
        } else {
            counts.insert(id, 1);
        }
    }
    counts
}

pub(in super::super) fn transfer_legacy_ascii_surface_carriers(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    if !matches!(
        scan.framing.layout,
        crate::container::Layout::LegacyAscii(_)
    ) {
        return Ok(0);
    }
    let carrier_counts = legacy_carrier_counts(
        scan.surfaces
            .legacy_carriers
            .iter()
            .map(|carrier| carrier.surface_id),
    );

    let mut transferred = 0;
    for carrier in &scan.surfaces.legacy_carriers {
        if carrier_counts.get(&carrier.surface_id) != Some(&1) {
            continue;
        }
        let rows = match carrier.namespace {
            LegacySurfaceNamespace::Visible => &scan.surfaces.rows,
            LegacySurfaceNamespace::NonVisible => &scan.surfaces.nonvisible_rows,
        };
        let Some(row) = crate::surface::unique_surface_row(rows, carrier.surface_id) else {
            continue;
        };
        let geometry = match &carrier.geometry {
            crate::legacy_geometry::LegacySurfaceGeometry::Plane { frame }
                if row.kind == crate::surface::SurfaceKind::Plane =>
            {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::new(
                        frame.finite_origin(),
                        frame.orthonormal_frame(),
                    ),
                ))
            }
            crate::legacy_geometry::LegacySurfaceGeometry::Cylinder { frame, radius }
                if row.kind == crate::surface::SurfaceKind::Cylinder =>
            {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                    cadmpeg_ir::geometry::analytic::CylinderSurface::new(
                        frame.finite_origin(),
                        frame.orthonormal_frame(),
                        *radius,
                    ),
                ))
            }
            crate::legacy_geometry::LegacySurfaceGeometry::Cone {
                frame, half_angle, ..
            } if row.kind == crate::surface::SurfaceKind::Cone => SurfaceGeometry::Solved(
                SolvedSurfaceGeometry::Cone(super::apex_cone(frame, *half_angle)),
            ),
            crate::legacy_geometry::LegacySurfaceGeometry::Torus {
                frame,
                major_radius,
                minor_radius,
            } if row.kind == crate::surface::SurfaceKind::TorusOrSphere => SurfaceGeometry::Solved(
                SolvedSurfaceGeometry::Torus(cadmpeg_ir::geometry::analytic::TorusSurface::new(
                    frame.finite_origin(),
                    frame.orthonormal_frame(),
                    *major_radius,
                    (*minor_radius).into(),
                )),
            ),
            crate::legacy_geometry::LegacySurfaceGeometry::Sphere { frame, radius }
                if row.kind == crate::surface::SurfaceKind::TorusOrSphere =>
            {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
                    cadmpeg_ir::geometry::analytic::SphereSurface::new(
                        frame.finite_origin(),
                        frame.orthonormal_frame(),
                        (*radius).into(),
                    ),
                ))
            }
            crate::legacy_geometry::LegacySurfaceGeometry::Spline(spline)
                if row.kind == crate::surface::SurfaceKind::Spline =>
            {
                let mut refusal = crate::lane_refusal::LaneRefusals::new();
                let nurbs = interpolation_spline_surface(
                    ctx,
                    spline,
                    &format_args!(
                        "legacy {}{} spline carrier at offset {}",
                        carrier.namespace.source_prefix(),
                        carrier.surface_id,
                        carrier.offset
                    ),
                    &mut refusal,
                )?;
                let refused = refusal.take_records();
                let Some(nurbs) = nurbs.filter(|_| refused.is_empty()) else {
                    if !refused.is_empty() {
                        push_prototype_loss(
                            losses,
                            crate::loss::CreoLossCode::LegacySurfaceCarrierUnresolved,
                            format_args!(
                                "{}{} states a legacy spline carrier at offset {} that forms no \
                                 NURBS carrier: {}",
                                carrier.namespace.source_prefix(),
                                carrier.surface_id,
                                carrier.offset,
                                JoinedLaneRecords(&refused)
                            ),
                        );
                    }
                    continue;
                };
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs))
            }
            crate::legacy_geometry::LegacySurfaceGeometry::Fillet(fillet)
                if row.kind == crate::surface::SurfaceKind::Fillet =>
            {
                let Some(nurbs) =
                    crate::decode::sweep::nurbs::rolling_ball_fillet_nurbs_surface(ctx, fillet)?
                else {
                    continue;
                };
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs))
            }
            crate::legacy_geometry::LegacySurfaceGeometry::TabulatedCylinder {
                frame,
                directrix,
                v_bounds,
            } if matches!(row.kind, crate::surface::SurfaceKind::Extrusion(_)) => {
                let Some(nurbs) =
                    crate::decode::sweep::nurbs::legacy_tabulated_cylinder_nurbs_surface(
                        *frame, directrix, *v_bounds,
                    )
                else {
                    continue;
                };
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs))
            }
            crate::legacy_geometry::LegacySurfaceGeometry::RuledSpline {
                frame,
                first,
                second,
                v_bounds,
            } if matches!(row.kind, crate::surface::SurfaceKind::Extrusion(_)) => {
                let Some(nurbs) = crate::decode::sweep::nurbs::legacy_ruled_spline_nurbs_surface(
                    *frame, first, second, *v_bounds,
                ) else {
                    continue;
                };
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs))
            }
            crate::legacy_geometry::LegacySurfaceGeometry::RevolvedSpline {
                frame,
                profile,
                u_bounds,
            } if row.kind == crate::surface::SurfaceKind::Revolution => {
                let Some(nurbs) =
                    crate::decode::sweep::nurbs::legacy_revolved_spline_nurbs_surface(
                        ctx, *frame, profile, *u_bounds,
                    )?
                else {
                    continue;
                };
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs))
            }
            _ => continue,
        };
        let namespace = match carrier.namespace {
            LegacySurfaceNamespace::Visible => &crate::identity::VISIBGEOM_SURFACE,
            LegacySurfaceNamespace::NonVisible => &crate::identity::NOVISGEOM_SURFACE,
        };
        let id = crate::identity::compose_checked::<SurfaceId>(namespace, carrier.surface_id)?;
        if ir.geometry.surfaces.iter().any(|surface| surface.id == id) {
            continue;
        }
        source_carriers.admit_row_surface(
            ctx,
            ir,
            annotations,
            id,
            geometry,
            SurfaceRecord {
                section: "legacy_ascii",
                offset: carrier.offset,
                tag: "legacy_surface_prototype_carrier",
                object: format_args!(
                    "{}{}",
                    carrier.namespace.source_prefix(),
                    carrier.surface_id
                ),
            },
        )?;
        transferred += 1;
    }
    Ok(transferred)
}

#[cfg(test)]
mod tests;

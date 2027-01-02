// SPDX-License-Identifier: Apache-2.0
//! Surface prototype parameters and first-instance prototype surfaces.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::decode::source_carriers::CarrierRecord;
use crate::vecmath::normalize;
use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;

use crate::plane::PlaneEquation;
use crate::uniqueness::UniqueById;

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
use crate::vecmath::{cross, dot, local_system_columns, local_system_lanes};

const EPS_PROTOTYPE_AGREEMENT: f64 = 1.0e-10;
/// The sine of the angle whose cosine is `1 - EPS_PROTOTYPE_AGREEMENT`.
const PARALLEL_SINE: f64 = 1.414_213_562_337_741_2e-5;

fn add_transferred(total: &mut usize, delta: usize) -> Result<(), cadmpeg_core::CodecError> {
    *total = total.checked_add(delta).ok_or_else(|| {
        cadmpeg_core::CodecError::malformed("Creo prototype surface transfer count overflows")
    })?;
    Ok(())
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
    let crate::surface::SurfaceNamedValue::ScalarArray(array) = &record.field(name)?.value else {
        return None;
    };
    (array.count() == 3).then_some(())?;
    array
        .values()
        .chunks_exact(3)
        .map(|vector| Some([vector[0]?, vector[1]?, vector[2]?]))
        .collect()
}

fn prototype_parameter_array(
    record: &crate::surface::SurfacePrototypeRecord,
    name: &str,
) -> Option<Vec<f64>> {
    match &record.field(name)?.value {
        crate::surface::SurfaceNamedValue::CountedScalarArray(array) => {
            array.values().iter().copied().collect()
        }
        _ => None,
    }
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
    let slots = record.field("local_sys")?.value.local_system_slots()?;
    let [first, middle, third, origin] = local_system_lanes(slots);
    let first_norm = dot(first, first).sqrt();
    let reference = normalize(first)?;
    let torus = matches!(
        record.family,
        crate::surface::SurfacePrototypeFamily::Torus(_)
    );
    let second_candidates =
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
    let second = cadmpeg_core::decode::exactly_one(second_candidates)?;
    let axis = normalize(cross(reference, second))?;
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
        .strip_prefix(&crate::psb::token::LOCAL_SYSTEM_PREFIX)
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
            let [reference, _, axis, origin] = local_system_columns(values.get());
            return Ok(Some((origin, axis, reference)));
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
                    let [reference, _, axis, origin] = local_system_columns(values.get());
                    return Ok(Some((origin, axis, reference)));
                }
            }
        }
    }
    if matches!(
        record.family,
        crate::surface::SurfacePrototypeFamily::Plane
            | crate::surface::SurfacePrototypeFamily::Cylinder
            | crate::surface::SurfacePrototypeFamily::Torus(_)
    ) {
        if let Some((values, end)) = crate::scalar::decode_grouped_frame_local_system_prefix(body) {
            if end == body.len() || body.get(end..) == Some(&[0xe1]) {
                if let Some((reference, axis)) = crate::scalar::rotation_plane_axes(values.as_raw())
                {
                    let [.., origin] = local_system_lanes(values.get());
                    return Ok(Some((origin, axis, reference)));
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

pub(super) fn section_complete_surface_arrays(
    scan: &ContainerScan<'_>,
    section: &crate::container::Section,
) -> Result<Option<Rc<[Range<usize>]>>, cadmpeg_core::CodecError> {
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
    Ok(Some(scan.surface_arrays.of(section.offset(), payload)))
}

pub(super) fn surface_prototype_frame_bounds(
    section: &crate::container::Section,
    complete_bounds: Option<&[Range<usize>]>,
    prototype_offset: usize,
) -> Result<Option<Range<usize>>, cadmpeg_core::CodecError> {
    let Some(complete_bounds) = complete_bounds else {
        return Ok(Some(section.offset()..section.end()));
    };
    let Some(relative_prototype_offset) = prototype_offset.checked_sub(section.offset()) else {
        return Ok(None);
    };
    let Some(frame) =
        crate::surface::frame_containing(complete_bounds, relative_prototype_offset, |span| span)
    else {
        return Ok(None);
    };
    Ok(Some(
        frame_bound(section, frame.start)?..frame_bound(section, frame.end)?,
    ))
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
    Range<usize>,
);

pub(in super::super) fn unique_surface_prototype_associations<'a>(
    scan: &'a ContainerScan<'_>,
) -> Result<Vec<PrototypeAssociation<'a>>, cadmpeg_core::CodecError> {
    let mut associations = Vec::new();
    let unique_rows_by_id = UniqueById::new(&scan.surfaces.rows, |row| row.id);
    let mut section_arrays = BTreeMap::<usize, Option<Rc<[Range<usize>]>>>::new();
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
        let Some(frame) =
            surface_prototype_frame_bounds(section, complete_bounds.as_deref(), record.offset)?
        else {
            continue;
        };
        let Some(row) = crate::surface::first_instance_row(
            &scan.surfaces.rows,
            &frame,
            record.offset,
            row_kind,
        ) else {
            continue;
        };
        if unique_rows_by_id
            .get(row.id)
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
        associations.push((prototype, row, section, frame));
    }
    let unique_rows =
        cadmpeg_core::decode::unique_keys(associations.iter().map(|(_, row, _, _)| row.offset));
    associations.retain(|(_, row, _, _)| unique_rows.contains(&row.offset));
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
    let mut bound = BTreeMap::new();
    let rows_by_id = UniqueById::new(rows, |row| row.id);
    let rows_by_offset = rows
        .iter()
        .map(|row| (row.offset, row))
        .collect::<BTreeMap<_, _>>();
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
        let owners = complete.iter().enumerate().filter(|(index, (row, end))| {
            let next = index
                .checked_add(1)
                .and_then(|next_index| complete.get(next_index))
                .filter(|(_, next_end)| next_end == end)
                .map_or(*end, |(next, _)| next.offset);
            row.offset < relative && relative < next
        });
        let Some((_, (local_row, _))) = cadmpeg_core::decode::exactly_one(owners) else {
            continue;
        };
        let Some(offset) = section.offset().checked_add(local_row.offset) else {
            continue;
        };
        let Some(row) = rows_by_offset.get(&offset).copied() else {
            continue;
        };
        if row.kind == crate::surface::SurfaceKind::Plane && rows_by_id.get(row.id) == Some(row) {
            cadmpeg_core::decode::insert_unique(&mut bound, row.offset, record);
        }
    }
    for (offset, record) in bound {
        let Some(record) = record else {
            continue;
        };
        let Some(row) = rows_by_offset.get(&offset).copied() else {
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
    let scale = frame_origin
        .into_iter()
        .chain(origin)
        .map(f64::abs)
        .fold(1.0, f64::max);
    let plane = PlaneEquation { origin, normal };
    let frame = PlaneEquation {
        origin: frame_origin,
        normal: axis,
    };
    plane
        .parallel_to(frame, PARALLEL_SINE)
        .is_some_and(|(_, distance)| distance.abs() <= EPS_PROTOTYPE_AGREEMENT * scale)
}

fn first_instance_parameter<'a>(
    parameters: &UniqueById<'a, SurfaceParameterRecord>,
    row: &crate::surface::SurfaceRow,
) -> Option<&'a SurfaceParameterRecord> {
    parameters
        .get(row.id)
        .filter(|parameter| parameter.offset == row.offset)
}

fn complete_named_carrier<T>(
    parameters: &UniqueById<'_, SurfaceParameterRecord>,
    row: &crate::surface::SurfaceRow,
    record: &SurfacePrototypeRecord,
    read: fn(Option<&SurfaceParameterRecord>, &SurfacePrototypeRecord) -> Option<T>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<T> {
    let parameter = first_instance_parameter(parameters, row);
    (parameter.is_some() || !parameters.contains(row.id)).then_some(())?;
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
    let parameters = UniqueById::new(&scan.surfaces.parameters, |record| record.surface_id);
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
                if parameters
                    .get(row.id)
                    .is_some_and(crate::surface::SurfaceParameterRecord::rotation_cylinder_refused)
                {
                    continue;
                }
                let named = parameters.get(row.id).and_then(|parameter| {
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
                let parameter = first_instance_parameter(&parameters, row);
                let complete = complete_named_carrier(
                    &parameters,
                    row,
                    record,
                    complete_rows::named_torus,
                    losses,
                );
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
                let complete = complete_named_carrier(
                    &parameters,
                    row,
                    record,
                    complete_rows::named_cone,
                    losses,
                );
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
                        crate::loss::CreoLossCode::VisibGeomSurfaceUntransferred.push(
                            losses,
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
        let is_plane = matches!(prototype, SupportedPrototype::Plane(_));
        let admitted = source_carriers.admit_row_surface(
            ctx,
            ir,
            annotations,
            id.clone(),
            geometry,
            CarrierRecord {
                section: section.name(),
                offset: record.offset,
                tag: "first_instance_surface_prototype",
                object: format_args!("{}:{}", section.name(), row.id),
            },
        )?;
        if admitted && is_plane {
            source_carriers.mark_prototype_plane(id);
        }
        add_transferred(&mut transferred, usize::from(admitted))?;
    }
    Ok(transferred)
}

struct SectionSplineReplays {
    relative_rows: Vec<crate::surface::SurfaceRow>,
    records: Vec<crate::surface::SurfacePrototypeRecord>,
    prototypes: crate::surface::SplineReplayPrototypes,
    cache: Option<crate::scalar::ScalarCache>,
}

impl SectionSplineReplays {
    fn new(scan: &ContainerScan, section: &crate::container::Section) -> Self {
        Self {
            relative_rows: relative_records(
                &scan.surfaces.rows,
                section,
                |row| row.offset,
                |row, offset| row.offset = offset,
            ),
            records: relative_records(
                &scan.surfaces.prototype_records,
                section,
                |record| record.offset,
                |record, offset| record.offset = offset,
            ),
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

/// The records of a section, with offsets from the section start.
pub(super) fn relative_records<T: Clone>(
    records: &[T],
    section: &crate::container::Section,
    offset: impl Fn(&T) -> usize,
    place: impl Fn(&mut T, usize),
) -> Vec<T> {
    records
        .iter()
        .filter_map(|record| {
            let at = offset(record);
            section.contains(at).then_some(())?;
            let relative = at.checked_sub(section.offset())?;
            let mut record = record.clone();
            place(&mut record, relative);
            Some(record)
        })
        .collect()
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
    let unique_rows = crate::uniqueness::UniqueById::new(&scan.surfaces.rows, |row| row.id);
    for parameter in &scan.surfaces.parameters {
        let Some(row) = unique_rows.get(parameter.surface_id) else {
            continue;
        };
        if row.kind != crate::surface::SurfaceKind::Spline || row.offset != parameter.offset {
            continue;
        }
        let sections = scan
            .framing
            .sections
            .iter()
            .enumerate()
            .filter(|(_, section)| section.contains(row.offset));
        let Some((section_index, section)) = cadmpeg_core::decode::exactly_one(sections) else {
            continue;
        };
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
            records,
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
            let Some(prototype) = crate::surface::associated_spline_replay_prototype(
                payload,
                relative_rows,
                &relative_row,
                records,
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
                crate::loss::CreoLossCode::VisibGeomSurfaceUntransferred.push(
                    losses,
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
        if !source_carriers.admit_row_surface(
            ctx,
            ir,
            annotations,
            id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
            CarrierRecord {
                section: section.name(),
                offset: parameter.body_offset,
                tag: "positional_spline_prototype_replay",
                object: format_args!("{}:{}", section.name(), row.id),
            },
        )? {
            continue;
        }
        if inherited_extents {
            losses.push(crate::loss::CreoLossCode::SplineRowExtentsAssumed.note(format!(
                "Spline surface {} assumes omitted array extents from the preceding complete spline row", row.id
            )).with_entity(id.as_str()));
        }
        add_transferred(&mut transferred, 1)?;
    }
    Ok(transferred)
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
    let [visible, nonvisible] = [
        LegacySurfaceNamespace::Visible,
        LegacySurfaceNamespace::NonVisible,
    ]
    .map(|namespace| {
        let carriers = scan.surfaces.legacy_carriers.iter();
        UniqueById::new(
            carriers.filter(|carrier| carrier.namespace == namespace),
            |carrier| carrier.surface_id,
        )
    });

    let [visible_rows, nonvisible_rows] = [&scan.surfaces.rows, &scan.surfaces.nonvisible_rows]
        .map(|rows| UniqueById::new(rows, |row| row.id));
    let mut transferred = 0;
    for carrier in &scan.surfaces.legacy_carriers {
        let (carriers, rows, namespace) = match carrier.namespace {
            LegacySurfaceNamespace::Visible => {
                (&visible, &visible_rows, &crate::identity::VISIBGEOM_SURFACE)
            }
            LegacySurfaceNamespace::NonVisible => (
                &nonvisible,
                &nonvisible_rows,
                &crate::identity::NOVISGEOM_SURFACE,
            ),
        };
        if carriers.get(carrier.surface_id).is_none() {
            continue;
        }
        let Some(row) = rows.get(carrier.surface_id) else {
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
                        crate::loss::CreoLossCode::LegacySurfaceCarrierUnresolved.push(
                            losses,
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
                let Some(nurbs) = crate::decode::sweep::nurbs::legacy_revolved_spline_nurbs_surface(
                    *frame, profile, *u_bounds,
                ) else {
                    continue;
                };
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs))
            }
            _ => continue,
        };
        let id = crate::identity::compose_checked::<SurfaceId>(namespace, carrier.surface_id)?;
        add_transferred(
            &mut transferred,
            usize::from(source_carriers.admit_row_surface(
                ctx,
                ir,
                annotations,
                id,
                geometry,
                CarrierRecord {
                    section: "legacy_ascii",
                    offset: carrier.offset,
                    tag: "legacy_surface_prototype_carrier",
                    object: format_args!(
                        "{}{}",
                        carrier.namespace.source_prefix(),
                        carrier.surface_id
                    ),
                },
            )?),
        )?;
    }
    Ok(transferred)
}

#[cfg(test)]
mod tests;

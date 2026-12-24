// SPDX-License-Identifier: Apache-2.0
//! Feature plane equations and generated cylinder and cap extents.

use super::super::uniqueness::exactly_one;
use crate::container::ContainerScan;
use crate::decode::analytic::equations::PlaneEquation;
use crate::decode::analytic::planes::{canonical_plane, placed_planes, reconciled_model_plane};
use crate::decode::operation::{ExtrudeExtent, SweepTravel};
use crate::feature::entity::{FeatureEntityTable, FeatureEntityTableEntry};
use crate::surface::{
    PlaneEnvelope, PlaneEnvelopeRecord, PositionalCylinderFrame, SurfaceKind,
    SurfaceParameterRecord, SurfaceRow,
};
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
    for row in scan
        .surfaces
        .rows
        .iter()
        .filter(|row| row.feature_id == feature_id && row.kind == SurfaceKind::Plane)
    {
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
    (row.feature_id == feature_id && row.kind == SurfaceKind::Plane).then_some(())?;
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
    for row in scan
        .surfaces
        .rows
        .iter()
        .filter(|row| row.feature_id == feature_id && row.kind == SurfaceKind::Plane)
    {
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
            .filter(|row| row.feature_id == feature_id && row.kind == SurfaceKind::Cylinder)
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
    frame: &PositionalCylinderFrame,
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

/// The one table of a feature that names ordered extrusion caps, with its start
/// and end cap entries.
fn ordered_cap_table<'a>(
    scan: &'a ContainerScan<'_>,
    feature_id: u32,
) -> Option<(
    &'a FeatureEntityTable,
    &'a FeatureEntityTableEntry,
    &'a FeatureEntityTableEntry,
)> {
    exactly_one(
        scan.features
            .entity_tables
            .iter()
            .filter(|table| table.feature_id == feature_id)
            .filter_map(|table| {
                let (start, end) = table.ordered_extrusion_caps()?;
                Some((table, start, end))
            }),
    )
}

/// The two model corners of an envelope, with the coordinates that it stores.
type StoredCorners = [[Option<f64>; 3]; 2];

/// The one standard envelope that `envelopes` state for a surface: its two model
/// corners, and on which axes they are equal.
fn standard_envelope<'a>(
    surface_id: u32,
    envelopes: impl IntoIterator<Item = &'a PlaneEnvelopeRecord>,
) -> Option<(&'a StoredCorners, [Option<bool>; 3])> {
    let record = exactly_one(
        envelopes
            .into_iter()
            .filter(|record| record.surface_id == surface_id),
    )?;
    match &record.envelope {
        PlaneEnvelope::Standard { corners_3d, .. } => {
            Some((corners_3d, record.corner_coordinate_equal))
        }
        PlaneEnvelope::Compact { .. } => None,
    }
}

/// The stored model box of one plane of a feature.
struct PlaneBox {
    corners: [[f64; 3]; 2],
    /// Whether the two corners are equal on each axis, when the stored scalars
    /// decide it.
    equal: [Option<bool>; 3],
}

impl PlaneBox {
    /// Reads the box of a surface that `rows` state once, as a plane of the
    /// feature, and that has one complete standard envelope in `envelopes`.
    fn read<'a>(
        feature_id: u32,
        surface_id: u32,
        rows: impl IntoIterator<Item = &'a SurfaceRow>,
        envelopes: impl IntoIterator<Item = &'a PlaneEnvelopeRecord>,
    ) -> Option<Self> {
        let row = exactly_one(rows.into_iter().filter(|row| row.id == surface_id))?;
        (row.feature_id == feature_id && row.kind == SurfaceKind::Plane).then_some(())?;
        let ([low, high], equal) = standard_envelope(surface_id, envelopes)?;
        Some(Self {
            corners: [[low[0]?, low[1]?, low[2]?], [high[0]?, high[1]?, high[2]?]],
            equal,
        })
    }

    /// Reads the box from the visible and the nonvisible records together.
    fn read_retained(scan: &ContainerScan, feature_id: u32, surface_id: u32) -> Option<Self> {
        Self::read(
            feature_id,
            surface_id,
            scan.surfaces
                .rows
                .iter()
                .chain(&scan.surfaces.nonvisible_rows),
            scan.planes
                .envelopes
                .iter()
                .chain(&scan.planes.nonvisible_envelopes),
        )
    }

    /// The axis on which the box is flat, when there is exactly one.
    fn held_axis(&self) -> Option<usize> {
        exactly_one((0..3).filter(|&axis| self.equal[axis] == Some(true)))
    }

    /// Whether the plane contains the direction of `axis`.
    fn runs_along(&self, axis: usize) -> bool {
        self.equal[axis] == Some(false) && self.equal.contains(&Some(true))
    }
}

/// An axis-aligned model box around stored corners.
struct Bounds {
    low: [f64; 3],
    high: [f64; 3],
}

impl Bounds {
    fn around<'a>(corners: impl IntoIterator<Item = &'a [f64; 3]>) -> Self {
        let mut bounds = Self {
            low: [f64::INFINITY; 3],
            high: [f64::NEG_INFINITY; 3],
        };
        for corner in corners {
            bounds.low = std::array::from_fn(|axis| bounds.low[axis].min(corner[axis]));
            bounds.high = std::array::from_fn(|axis| bounds.high[axis].max(corner[axis]));
        }
        bounds
    }

    fn holds(&self, axis: usize, coordinate: f64) -> bool {
        let (low, high) = (self.low[axis], self.high[axis]);
        let tolerance = EPS_GEOMETRY_AGREEMENT * low.abs().max(high.abs()).max(1.0);
        coordinate >= low - tolerance && coordinate <= high + tolerance
    }
}

/// The stored frame of a cylinder of a feature that has one row and one
/// parameter record, when the model surface agrees with it.
fn feature_cylinder_frame(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    surface_id: u32,
) -> Option<PositionalCylinderFrame> {
    let row = crate::surface::unique_surface_row(&scan.surfaces.rows, surface_id)?;
    (row.feature_id == feature_id && row.kind == SurfaceKind::Cylinder).then_some(())?;
    let frame = crate::surface::unique_surface_parameter(&scan.surfaces.parameters, surface_id)?
        .positional_cylinder_frame()?;
    cylinder_frame_agrees_with_model(ir, surface_id, &frame, source_carriers).then_some(frame)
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
        let (_, start, _) = ordered_cap_table(scan, feature_id)?;
        let (corners, equal) = standard_envelope(
            start.entity_id,
            scan.planes
                .envelopes
                .iter()
                .chain(&scan.planes.nonvisible_envelopes),
        )?;
        let axis = exactly_one((0..3).filter(|&axis| equal[axis] == Some(true)))?;
        Some((axis, corners[0][axis]?))
    };
    let Some((axis, station)) = station() else {
        return false;
    };
    let follows_axis = |vector: [f64; 3]| (vector[axis].abs() - 1.0).abs() <= EPS_AXIS_ALIGNMENT;
    follows_axis(transform.normal())
        && follows_axis(travel)
        && (station - transform.origin()[axis]).abs()
            <= EPS_GEOMETRY_AGREEMENT * station.abs().max(1.0)
}

/// The travel that a trimmed end cap still proves in a class-29 table with one
/// linked side and one own cylinder.
///
/// The envelope of the end cap can collapse to an edge. The stored frame of the
/// end plane and the cylinder must then agree with the complete start cap, each
/// without the other.
fn trimmed_end_cap_travel(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    table: &FeatureEntityTable,
    (axis, start): (usize, [[f64; 3]; 2]),
) -> Result<Option<SweepTravel>, CodecError> {
    let [_, end, linked, side] = table.entries.as_slice() else {
        return Ok(None);
    };
    if table.table_class_id != 29
        || linked.source_entity_id().is_none()
        || side.source_entity_id().is_some()
        || crate::surface::unique_surface_row(&scan.surfaces.rows, end.entity_id).is_none()
    {
        return Ok(None);
    }
    let Some((end_box, frame)) = PlaneBox::read_retained(scan, feature_id, end.entity_id).zip(
        feature_cylinder_frame(scan, ir, source_carriers, feature_id, side.entity_id),
    ) else {
        return Ok(None);
    };
    let local_planes = placed_planes(scan)?;
    let travel = || {
        let end_plane = reconciled_model_plane(&local_planes, ir, source_carriers, end.entity_id)?;
        let mut normal = [0.0; 3];
        normal[axis] = 1.0;
        ((dot(end_plane.normal, normal).abs() - 1.0).abs() <= EPS_AXIS_ALIGNMENT).then_some(())?;
        let start_station = start[0][axis];
        let end_station = dot(end_plane.origin, normal);
        let tolerance =
            EPS_GEOMETRY_AGREEMENT * start_station.abs().max(end_station.abs()).max(1.0);
        end_box
            .corners
            .iter()
            .all(|corner| (corner[axis] - end_station).abs() <= tolerance)
            .then_some(())?;
        let direction = unit_length(*frame.frame().orthonormal_frame().axis());
        let distance = end_station - start_station;
        let length = frame.length()?.get();
        let radius = frame.radius().get();
        for coordinate in (0..3).filter(|&coordinate| coordinate != axis) {
            let center = (start[0][coordinate] + start[1][coordinate]) * 0.5;
            let half_span = (start[1][coordinate] - start[0][coordinate]).abs() * 0.5;
            ((frame.frame().origin()[coordinate] - center).abs() <= tolerance
                && (half_span - radius).abs() <= tolerance)
                .then_some(())?;
        }
        ((frame.frame().origin()[axis] - start_station).abs() <= tolerance
            && (dot(direction, normal) - distance.signum()).abs() <= EPS_AXIS_ALIGNMENT
            && length <= distance.abs() + tolerance)
            .then_some(())?;
        let (extent, direction) = ordered_parallel_cap_extent(
            PlaneEquation {
                origin: start[0],
                normal,
            },
            end_plane,
        )?;
        Some((Some(extent), direction))
    };
    Ok(travel())
}

/// The travel between two complete parallel caps, given as their corners.
///
/// The caps give the direction and the length when their transverse corners
/// match, or when a nonvisible side plane inside both caps joins them. Caps that
/// a later feature trimmed need another side as a witness, and then give only
/// the direction.
fn cap_pair_travel(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    table: &FeatureEntityTable,
    axis: usize,
    [first, second]: [[[f64; 3]; 2]; 2],
) -> Option<SweepTravel> {
    let sides = table.entries.get(2..)?;
    let linked = || {
        sides
            .iter()
            .filter(|side| side.source_entity_id().is_some())
    };
    let transverse = || (0..3).filter(move |&coordinate| coordinate != axis);
    let (start, end) = (first[0][axis], second[0][axis]);
    let distance = end - start;
    (distance.abs() > EPS_SIGNED_LENGTH).then_some(())?;
    let mut normal = [0.0; 3];
    normal[axis] = 1.0;
    let direction = normal.map(|component| component * distance.signum());
    let station_tolerance = EPS_GEOMETRY_AGREEMENT * start.abs().max(end.abs()).max(1.0);
    let at_station =
        |coordinate: f64, station: f64| (coordinate - station).abs() <= station_tolerance;
    let start_bounds = Bounds::around(&first);
    let end_bounds = Bounds::around(&second);
    let both_bounds = Bounds::around(first.iter().chain(&second));
    let inside_both = |plane: &PlaneBox| {
        plane.corners.iter().all(|corner| {
            (0..3).all(|coordinate| both_bounds.holds(coordinate, corner[coordinate]))
        })
    };

    let bounds_match = transverse().all(|coordinate| {
        first.iter().zip(&second).all(|(left, right)| {
            let (left, right) = (left[coordinate], right[coordinate]);
            (left - right).abs() <= EPS_GEOMETRY_AGREEMENT * left.abs().max(right.abs()).max(1.0)
        })
    });
    let plane_joins_caps = |side: &&FeatureEntityTableEntry| {
        PlaneBox::read(
            feature_id,
            side.entity_id,
            &scan.surfaces.nonvisible_rows,
            &scan.planes.nonvisible_envelopes,
        )
        .is_some_and(|plane| {
            let [low, high] = plane.corners.map(|corner| corner[axis]);
            plane.runs_along(axis)
                && ((at_station(low, start) && at_station(high, end))
                    || (at_station(high, start) && at_station(low, end)))
                && plane.corners.iter().all(|corner| {
                    transverse().all(|coordinate| {
                        start_bounds.holds(coordinate, corner[coordinate])
                            && end_bounds.holds(coordinate, corner[coordinate])
                    })
                })
        })
    };
    let joining = if bounds_match {
        0
    } else {
        linked().filter(plane_joins_caps).take(2).count()
    };

    if !bounds_match && joining == 0 {
        (table.table_class_id == 29).then_some(())?;
        let cylinder = |side: &FeatureEntityTableEntry| {
            let frame =
                feature_cylinder_frame(scan, ir, source_carriers, feature_id, side.entity_id)?;
            let travel = unit_length(*frame.frame().orthonormal_frame().axis())[axis];
            let origin = frame.frame().origin();
            ((travel - distance.signum()).abs() <= EPS_AXIS_ALIGNMENT
                && at_station(origin[axis], start))
            .then_some((origin, travel * frame.length()?.get(), frame.radius().get()))
        };
        let cylinder_joins_caps = |side: &&FeatureEntityTableEntry| {
            cylinder(side).is_some_and(|(origin, travel, _)| {
                at_station(origin[axis] + travel, end)
                    && transverse()
                        .all(|coordinate| both_bounds.holds(coordinate, origin[coordinate]))
            })
        };
        let starts_inside_cap = |side: &FeatureEntityTableEntry| {
            cylinder(side).is_some_and(|(origin, travel, radius)| {
                travel.abs() <= distance.abs() + station_tolerance
                    && transverse().all(|coordinate| {
                        start_bounds.holds(coordinate, origin[coordinate] - radius)
                            && start_bounds.holds(coordinate, origin[coordinate] + radius)
                    })
            })
        };
        let overlapping_planes = || {
            let planes = linked()
                .filter_map(|side| {
                    let plane = PlaneBox::read_retained(scan, feature_id, side.entity_id)?;
                    let held = plane.held_axis()?;
                    (plane.runs_along(axis) && inside_both(&plane)).then_some(())?;
                    let [low, high] = plane.corners.map(|corner| corner[axis]);
                    Some((held, plane.corners[0][held], low.min(high), low.max(high)))
                })
                .collect::<Vec<_>>();
            planes.iter().enumerate().any(|(index, left)| {
                planes[index + 1..].iter().any(|right| {
                    let distinct = left.0 != right.0
                        || (left.1 - right.1).abs()
                            > EPS_GEOMETRY_AGREEMENT * left.1.abs().max(right.1.abs()).max(1.0);
                    distinct && left.3.min(right.3) - left.2.max(right.2) > EPS_SIGNED_LENGTH
                })
            })
        };
        let proved = exactly_one(linked().filter(cylinder_joins_caps)).is_some()
            || matches!(sides, [source, own]
                if source.source_entity_id().is_some()
                    && own.source_entity_id().is_none()
                    && starts_inside_cap(own))
            || overlapping_planes();
        return proved.then_some((None, direction));
    }

    if joining < 2 && has_unsupported_side(scan, feature_id, table) {
        let supported = table.table_class_id == 29
            && linked().any(|side| {
                PlaneBox::read(
                    feature_id,
                    side.entity_id,
                    &scan.surfaces.rows,
                    &scan.planes.envelopes,
                )
                .is_some_and(|plane| plane.runs_along(axis) && inside_both(&plane))
            });
        supported.then_some(())?;
    }
    let (extent, direction) = ordered_parallel_cap_extent(
        PlaneEquation {
            origin: first[0],
            normal,
        },
        PlaneEquation {
            origin: second[0],
            normal,
        },
    )?;
    Some((Some(extent), direction))
}

/// Whether a side without a section source is neither a cylinder nor, in a
/// class-29 table, an extrusion of the feature.
fn has_unsupported_side(scan: &ContainerScan, feature_id: u32, table: &FeatureEntityTable) -> bool {
    table
        .entries
        .iter()
        .skip(2)
        .filter(|side| side.source_entity_id().is_none())
        .any(|side| {
            !crate::surface::unique_surface_row(&scan.surfaces.rows, side.entity_id).is_some_and(
                |row| {
                    row.feature_id == feature_id
                        && (row.kind == SurfaceKind::Cylinder
                            || (table.table_class_id == 29
                                && matches!(row.kind, SurfaceKind::Extrusion(_))))
                },
            )
        })
}

/// The travel that the stored envelopes of the ordered caps prove.
fn retained_cap_travel(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
) -> Result<Option<SweepTravel>, CodecError> {
    let Some((table, start, end)) = ordered_cap_table(scan, feature_id) else {
        return Ok(None);
    };
    let cap = |surface_id| {
        let plane = PlaneBox::read_retained(scan, feature_id, surface_id)?;
        let axis = plane.held_axis()?;
        (0..3)
            .all(|other| other == axis || plane.equal[other] == Some(false))
            .then_some((axis, plane.corners))
    };
    let Some((axis, first)) = cap(start.entity_id) else {
        return Ok(None);
    };
    match cap(end.entity_id) {
        Some((end_axis, second)) if end_axis == axis => Ok(cap_pair_travel(
            scan,
            ir,
            source_carriers,
            feature_id,
            table,
            axis,
            [first, second],
        )),
        Some(_) => Ok(None),
        None if has_unsupported_side(scan, feature_id, table) => Ok(None),
        None => trimmed_end_cap_travel(scan, ir, source_carriers, feature_id, table, (axis, first)),
    }
}

pub(in super::super) fn generated_cap_plane_extent(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
) -> Result<Option<SweepTravel>, CodecError> {
    let retained_caps = retained_cap_travel(scan, ir, source_carriers, feature_id)?;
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
        (row.feature_id == feature_id && row.kind == SurfaceKind::Plane).then_some(())?;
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
) -> Option<Vec<(u32, PositionalCylinderFrame)>> {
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
    frames: impl IntoIterator<Item = &'a PositionalCylinderFrame>,
) -> Option<(ExtrudeExtent, [f64; 3])> {
    let normal = transform.normal();
    let mut frames = frames.into_iter();
    let first = *frames.next()?;
    let length = first.length()?;
    let direction = unit_length(*first.frame().orthonormal_frame().axis());
    let close = |left: f64, right: f64| {
        (left - right).abs() <= EPS_GEOMETRY_AGREEMENT * left.abs().max(right.abs()).max(1.0)
    };
    let agrees = |frame: &PositionalCylinderFrame| {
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

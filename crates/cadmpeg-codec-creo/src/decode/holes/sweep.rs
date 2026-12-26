// SPDX-License-Identifier: Apache-2.0
//! Compact hole and circular-sweep geometry.

use crate::decode::analytic::equations::PlaneEquation;
use crate::decode::operation::{Effect, Extrude, ExtrudeExtent, Operation, Profile, Travel};
use crate::vecmath::normalize;
use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::scalar::NonZeroLength;

use crate::container::ContainerScan;

use super::super::sweep::planes::{
    feature_outline_plane, feature_outline_planes, plane_travel, FeatureOutlinePlane,
};
use super::super::uniqueness::exactly_one;
use super::placement::{
    axis_aligned_with, cap_square_center_radius, cylinder_from_cap_circles, plane_envelope_corners,
    ExtrusionSpan, SimpleHoleGeometry,
};

const EPS_AXIS_ALIGNMENT: f64 = 1.0e-9;
const HOLE_PARALLEL_SINE: f64 = 4.472_135_953_881_546e-5;
const EPS_OFFSET_NONZERO: f64 = 1.0e-12;
const EPS_EXTENT_AGREEMENT: f64 = 1.0e-9;

fn hole_travel(
    (_, entry_origin, entry_normal): FeatureOutlinePlane,
    (_, end_origin, end_normal): FeatureOutlinePlane,
) -> Option<([f64; 3], NonZeroLength)> {
    plane_travel(
        PlaneEquation {
            origin: entry_origin,
            normal: entry_normal,
        },
        PlaneEquation {
            origin: end_origin,
            normal: end_normal,
        },
        HOLE_PARALLEL_SINE,
    )
}

pub(in crate::decode) fn hole_placement(
    scan: &ContainerScan<'_>,
    feature_id: u32,
) -> Option<(u32, [f64; 3], NonZeroLength)> {
    let planes = feature_outline_planes(scan, feature_id)?;
    let [entry, end] = <[_; 2]>::try_from(planes).ok()?;
    let (direction, extent) = hole_travel(entry, end)?;
    Some((entry.0, direction, extent))
}

pub(in crate::decode) fn simple_hole_geometry<'a>(
    scan: &'a ContainerScan<'_>,
    feature_id: u32,
) -> Option<SimpleHoleGeometry<'a>> {
    let cap_rows = feature_outline_planes(scan, feature_id)?;
    let candidate = (|| {
        let [first, second] = cap_rows.as_slice() else {
            return None;
        };
        let table = exactly_one(scan.features.entity_tables.iter().filter(|table| {
            table.feature_id == feature_id && table.surface_ids_iter().next().is_some()
        }))?;
        let [entry_plane, termination_plane, first_cylinder, second_cylinder] =
            table.entries.as_slice()
        else {
            return None;
        };
        if entry_plane.entity_id != first.0 || termination_plane.entity_id != second.0 {
            return None;
        }
        let cylinder_row = |id| {
            crate::surface::unique_surface_row(&scan.surfaces.rows, id).filter(|row| {
                row.feature_id == feature_id && row.kind == crate::surface::SurfaceKind::Cylinder
            })
        };
        let first_row = cylinder_row(first_cylinder.entity_id)?;
        let second_row = cylinder_row(second_cylinder.entity_id)?;
        let (axis, extent) = hole_travel(*first, *second)?;
        let aligned_axis = axis_aligned_with(axis)?;
        let square = |(surface_id, ..): &FeatureOutlinePlane| {
            cap_square_center_radius(cap_corners(scan, *surface_id)?, aligned_axis)
        };
        let geometry =
            cylinder_from_cap_circles(axis, aligned_axis, [square(first)?, square(second)?])?;
        Some((
            entry_plane.entity_id,
            first_row,
            second_row,
            extent,
            geometry,
        ))
    })();
    let (entry_surface_id, first_row, second_row, extent, geometry) = candidate?;
    let mut cylinder_rows = Vec::new();
    cylinder_rows.extend([first_row, second_row]);
    Some(SimpleHoleGeometry {
        entry_surface_id: Some(entry_surface_id),
        cylinder_rows,
        extent,
        geometry,
    })
}

fn cap_corners(scan: &ContainerScan<'_>, surface_id: u32) -> Option<[[f64; 3]; 2]> {
    let envelope = exactly_one(
        scan.planes
            .envelopes
            .iter()
            .filter(|envelope| envelope.surface_id == surface_id),
    )?;
    plane_envelope_corners(envelope)
}

fn has_exact_materialized_surface_roster(
    table: &crate::feature::entity::FeatureEntityTable,
    expected_ids: &(impl IntoIterator<Item = u32> + Clone),
) -> bool {
    let expected_count = (*expected_ids).clone().into_iter().count();
    if table.surface_ids_iter().count() != expected_count
        || table.unique_surface_ids().len() != expected_count
    {
        return false;
    }
    (*expected_ids)
        .clone()
        .into_iter()
        .enumerate()
        .all(|(index, id)| {
            table.unique_surface_ids().contains(&id)
                && !expected_ids
                    .clone()
                    .into_iter()
                    .take(index)
                    .any(|previous| previous == id)
        })
}

pub(in crate::decode) fn compact_simple_hole_cylinder_id(
    feature_id: u32,
    tables: &[crate::feature::entity::FeatureEntityTable],
    rows: &[crate::surface::SurfaceRow],
) -> Option<u32> {
    exactly_one(
        tables
            .iter()
            .filter(|table| table.feature_id == feature_id && table.table_class_id == 29)
            .filter_map(|table| {
                let topology_candidates =
                    table
                        .entries
                        .windows(2)
                        .enumerate()
                        .filter_map(|(index, pair)| {
                            let [class_204, class_203] = pair.first_chunk::<2>()?;
                            (class_204.class_id() == 204
                                && class_203.class_id() == 203
                                && class_204.source_entity_id().is_none()
                                && class_203.source_entity_id().is_none())
                            .then_some(())?;
                            let mut planes = pair.iter().filter(|candidate| {
                                table.contains_surface_id(candidate.entity_id)
                                    && rows
                                        .iter()
                                        .filter(|row| row.id == candidate.entity_id)
                                        .count()
                                        == 1
                                    && rows.iter().any(|row| {
                                        row.id == candidate.entity_id
                                            && row.feature_id == feature_id
                                            && row.kind == crate::surface::SurfaceKind::Plane
                                    })
                            });
                            let plane = match (planes.next(), planes.next()) {
                                (None, None) if table.entries.len() == 4 => None,
                                (Some(plane), None) => Some(plane.entity_id),
                                _ => return None,
                            };
                            pair.iter()
                                .filter(|candidate| Some(candidate.entity_id) != plane)
                                .all(|candidate| {
                                    !table.contains_surface_id(candidate.entity_id)
                                        && !rows.iter().any(|row| row.id == candidate.entity_id)
                                })
                                .then_some((index, plane))
                        });
                let (topology_index, plane) = exactly_one(topology_candidates)?;
                let bottoms = table.entries.iter().enumerate().filter(|(_, candidate)| {
                    candidate.source_entity_id() == Some(0)
                        && !table.contains_surface_id(candidate.entity_id)
                        && !rows.iter().any(|row| row.id == candidate.entity_id)
                });
                let (bottom_index, _) = exactly_one(bottoms)?;
                let sides = table.entries.iter().enumerate().filter(|(_, candidate)| {
                    candidate.class_id() == 200
                        && candidate.source_entity_id().is_none()
                        && table.contains_surface_id(candidate.entity_id)
                        && rows
                            .iter()
                            .filter(|row| row.id == candidate.entity_id)
                            .count()
                            == 1
                        && rows.iter().any(|row| {
                            row.id == candidate.entity_id
                                && row.feature_id == feature_id
                                && row.kind == crate::surface::SurfaceKind::Cylinder
                        })
                });
                let (side_index, side) = exactly_one(sides)?;
                let roster_matches = match plane {
                    Some(plane_id) if plane_id != side.entity_id => {
                        has_exact_materialized_surface_roster(table, &([side.entity_id, plane_id]))
                    }
                    _ => has_exact_materialized_surface_roster(table, &([side.entity_id])),
                };
                (roster_matches && topology_index < bottom_index && bottom_index < side_index)
                    .then_some(side.entity_id)
            }),
    )
}

pub(in crate::decode) fn compact_simple_hole_geometry<'a>(
    scan: &'a ContainerScan<'_>,
    feature_id: u32,
) -> Option<SimpleHoleGeometry<'a>> {
    let candidate = (|| {
        let cylinder_id = compact_simple_hole_cylinder_id(
            feature_id,
            &scan.features.entity_tables,
            &scan.surfaces.rows,
        )?;
        let frame =
            crate::surface::unique_surface_parameter(&scan.surfaces.parameters, cylinder_id)?
                .positional_cylinder_frame()?;
        let length = frame.length()?;
        let row = crate::surface::unique_surface_row(&scan.surfaces.rows, cylinder_id)?;
        Some((frame, length, row))
    })();
    let (frame, length, row) = candidate?;
    let cylinder_rows = vec![row];
    Some(SimpleHoleGeometry {
        entry_surface_id: None,
        cylinder_rows,
        extent: NonZeroLength::from(length),
        geometry: CylinderSurface::new(
            frame.frame().finite_origin(),
            frame.frame().orthonormal_frame(),
            frame.radius(),
        ),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::decode) struct CircularSweepGeometry<'a> {
    pub(in crate::decode) cylinder_rows: Vec<&'a crate::surface::SurfaceRow>,
    pub(in crate::decode) section_definition_id: Option<u32>,
    pub(in crate::decode) direction: [f64; 3],
    pub(in crate::decode) extent: ExtrudeExtent,
    pub(in crate::decode) geometry: CylinderSurface,
}

/// Whether a cap outline can state the radius of the swept cylinder.
///
/// A round or chamfer between the two faces shrinks the cap. The cap's edges
/// then bound that face and not the cylinder. A cap without edge rows states
/// no contradiction.
fn cap_meets_cylinder(
    topology_rows: &[crate::curve::CurveTopologyRow],
    cap_id: u32,
    cylinder_id: u32,
) -> bool {
    let mut edges = topology_rows
        .iter()
        .filter(|row| row.bounds_face(cap_id))
        .peekable();
    edges.peek().is_none() || edges.any(|row| row.bounds_face(cylinder_id))
}

pub(in crate::decode) fn single_cap_circular_sweep_geometry<'a>(
    scan: &'a ContainerScan<'_>,
    feature_id: u32,
) -> Option<CircularSweepGeometry<'a>> {
    let candidate = (|| {
        let table = exactly_one(scan.features.entity_tables.iter().filter(|table| {
            table.feature_id == feature_id && table.surface_ids_iter().next().is_some()
        }))?;
        let [first_cap, second_cap, profile_id, cylinder_id] = table.entries.as_slice() else {
            return None;
        };
        let (rowless_cap, cap_id) = match (
            table.contains_surface_id(first_cap.entity_id),
            table.contains_surface_id(second_cap.entity_id),
        ) {
            (true, false) => (second_cap, first_cap),
            (false, true) => (first_cap, second_cap),
            _ => return None,
        };
        if [
            first_cap.class_id(),
            second_cap.class_id(),
            profile_id.class_id(),
            cylinder_id.class_id(),
        ] != [204, 203, 200, 200]
            || profile_id.source_entity_id().is_none()
            || cylinder_id.source_entity_id().is_some()
            || !has_exact_materialized_surface_roster(
                table,
                &([cap_id.entity_id, cylinder_id.entity_id]),
            )
            || !table.contains_non_surface_entity_id(rowless_cap.entity_id)
            || !table.contains_non_surface_entity_id(profile_id.entity_id)
        {
            return None;
        }
        crate::surface::unique_surface_row(&scan.surfaces.rows, cap_id.entity_id)
            .is_some_and(|row| {
                row.feature_id == feature_id && row.kind == crate::surface::SurfaceKind::Plane
            })
            .then_some(())?;
        let cylinder_row = crate::surface::unique_surface_row(
            &scan.surfaces.rows,
            cylinder_id.entity_id,
        )
        .filter(|row| {
            row.feature_id == feature_id && row.kind == crate::surface::SurfaceKind::Cylinder
        })?;
        cap_meets_cylinder(
            &scan.curves.topology_rows,
            cap_id.entity_id,
            cylinder_row.id,
        )
        .then_some(())?;
        let plane = feature_outline_plane(scan, feature_id, cap_id.entity_id)?;
        let axis = normalize(plane.2)?;
        let aligned_axis = axis_aligned_with(axis)?;
        let square = cap_square_center_radius(cap_corners(scan, plane.0)?, aligned_axis)?;
        let transform = exactly_one(
            scan.features
                .section_transforms
                .iter()
                .filter(|transform| transform.feature_id == Some(feature_id)),
        )?;
        let (extent, direction) = extrusion_extent_and_direction(
            transform.origin(),
            transform.normal(),
            [(plane.1, plane.2)],
        )?;
        Some((
            cylinder_row,
            transform.definition_id,
            direction,
            extent,
            cylinder_from_cap_circles(axis, aligned_axis, [square])?,
        ))
    })();
    let (cylinder_row, definition_id, direction, extent, geometry) = candidate?;
    let cylinder_rows = vec![cylinder_row];
    Some(CircularSweepGeometry {
        cylinder_rows,
        section_definition_id: Some(definition_id),
        direction,
        extent,
        geometry,
    })
}

pub(in crate::decode) fn circular_sweep_operation(
    profile: Profile,
    sweep: &CircularSweepGeometry<'_>,
    effect: Effect,
    solid: Option<bool>,
) -> Operation {
    Operation::Extrude(Extrude {
        profile,
        travel: Travel::new(sweep.direction),
        extent: Some(sweep.extent),
        measured_from_section: sweep.section_definition_id.is_some(),
        effect,
        solid,
    })
}

pub(in crate::decode) fn circular_sweep_geometry<'a>(
    scan: &'a ContainerScan<'_>,
    feature_id: u32,
) -> Option<CircularSweepGeometry<'a>> {
    let two_cap = two_cap_circular_sweep_geometry(scan, feature_id);
    if two_cap.is_some() {
        two_cap
    } else {
        single_cap_circular_sweep_geometry(scan, feature_id)
    }
}

pub(in crate::decode) fn two_cap_circular_sweep_geometry<'a>(
    scan: &'a ContainerScan<'_>,
    feature_id: u32,
) -> Option<CircularSweepGeometry<'a>> {
    let candidate = (|| {
        let table = exactly_one(scan.features.entity_tables.iter().filter(|table| {
            table.feature_id == feature_id && table.surface_ids_iter().next().is_some()
        }))?;
        let [first_plane_entry, second_plane_entry, profile_entry, cylinder_entry] =
            table.entries.as_slice()
        else {
            return None;
        };
        if [
            first_plane_entry.class_id(),
            second_plane_entry.class_id(),
            profile_entry.class_id(),
            cylinder_entry.class_id(),
        ] != [204, 203, 200, 200]
            || first_plane_entry.source_entity_id().is_some()
            || second_plane_entry.source_entity_id().is_some()
            || profile_entry.source_entity_id().is_none()
            || cylinder_entry.source_entity_id().is_some()
            || !has_exact_materialized_surface_roster(
                table,
                &([
                    first_plane_entry.entity_id,
                    second_plane_entry.entity_id,
                    cylinder_entry.entity_id,
                ]),
            )
            || table.contains_surface_id(profile_entry.entity_id)
            || !table.contains_non_surface_entity_id(profile_entry.entity_id)
        {
            return None;
        }
        let first = feature_outline_plane(scan, feature_id, first_plane_entry.entity_id)?;
        let second = feature_outline_plane(scan, feature_id, second_plane_entry.entity_id)?;
        let cylinder_row =
            crate::surface::unique_surface_row(&scan.surfaces.rows, cylinder_entry.entity_id)
                .filter(|row| {
                    row.feature_id == feature_id
                        && row.kind == crate::surface::SurfaceKind::Cylinder
                })?;
        let (direction, termination) = hole_travel(first, second)?;
        let extent = ExtrudeExtent::OneSided(termination);
        let aligned_axis = axis_aligned_with(direction)?;
        let squares = [first, second].into_iter().filter_map(|(surface_id, ..)| {
            cap_meets_cylinder(&scan.curves.topology_rows, surface_id, cylinder_row.id)
                .then_some(())?;
            cap_square_center_radius(cap_corners(scan, surface_id)?, aligned_axis)
        });
        let geometry = cylinder_from_cap_circles(direction, aligned_axis, squares)?;
        Some((cylinder_row, direction, extent, geometry))
    })();
    let (cylinder_row, direction, extent, geometry) = candidate?;
    let cylinder_rows = vec![cylinder_row];
    Some(CircularSweepGeometry {
        cylinder_rows,
        section_definition_id: None,
        direction,
        extent,
        geometry,
    })
}

pub(in crate::decode) fn extrusion_span(
    profile_origin: [f64; 3],
    direction: [f64; 3],
    planes: impl IntoIterator<Item = ([f64; 3], [f64; 3])>,
) -> Option<ExtrusionSpan> {
    let direction_length = direction
        .iter()
        .map(|value| value * value)
        .sum::<f64>()
        .sqrt();
    if direction_length <= f64::EPSILON {
        return None;
    }
    let direction = direction.map(|value| value / direction_length);
    let mut smallest_positive: Option<f64> = None;
    let mut largest_positive: Option<f64> = None;
    let mut smallest_negative: Option<f64> = None;
    let mut largest_negative: Option<f64> = None;
    for (origin, normal) in planes {
        let normal_length = normal.iter().map(|value| value * value).sum::<f64>().sqrt();
        if normal_length <= f64::EPSILON {
            continue;
        }
        let parallel = normal
            .iter()
            .zip(direction)
            .map(|(left, right)| left * right)
            .sum::<f64>()
            .abs();
        if (parallel / normal_length - 1.0).abs() > EPS_AXIS_ALIGNMENT {
            continue;
        }
        let offset = origin
            .iter()
            .zip(profile_origin)
            .zip(direction)
            .map(|((coordinate, base), axis)| (coordinate - base) * axis)
            .sum::<f64>();
        if offset.abs() <= EPS_OFFSET_NONZERO {
            continue;
        }
        let scale = offset.abs().max(1.0);
        let duplicate = [
            smallest_positive,
            largest_positive,
            smallest_negative,
            largest_negative,
        ]
        .into_iter()
        .flatten()
        .any(|known| (known - offset).abs() <= EPS_EXTENT_AGREEMENT * scale);
        if duplicate {
            continue;
        }
        if offset > 0.0 {
            smallest_positive = Some(smallest_positive.map_or(offset, |known| known.min(offset)));
            largest_positive = Some(largest_positive.map_or(offset, |known| known.max(offset)));
        } else if offset < 0.0 {
            smallest_negative = Some(smallest_negative.map_or(offset, |known| known.min(offset)));
            largest_negative = Some(largest_negative.map_or(offset, |known| known.max(offset)));
        }
    }
    let lower = smallest_negative;
    let upper = largest_positive;
    match (lower, upper) {
        (Some(lower), Some(upper)) => ExtrusionSpan::new(lower, upper),
        (Some(lower), None) => ExtrusionSpan::new(lower, 0.0),
        (None, Some(upper)) => ExtrusionSpan::new(0.0, upper),
        (None, None) => None,
    }
}

pub(in crate::decode) fn extrusion_extent_and_direction(
    profile_origin: [f64; 3],
    direction: [f64; 3],
    planes: impl IntoIterator<Item = ([f64; 3], [f64; 3])>,
) -> Option<(ExtrudeExtent, [f64; 3])> {
    extrusion_extent(
        extrusion_span(profile_origin, direction, planes)?,
        direction,
    )
}

pub(in crate::decode) fn extrusion_extent(
    span: ExtrusionSpan,
    normal: [f64; 3],
) -> Option<(ExtrudeExtent, [f64; 3])> {
    let direction = normalize(normal)?;
    if span.lower() >= 0.0 || span.upper() <= 0.0 {
        let side = if span.lower() >= 0.0 { 1.0 } else { -1.0 };
        return Some((
            ExtrudeExtent::OneSided(NonZeroLength::new(span.upper() - span.lower())?),
            direction.map(|value| value * side),
        ));
    }
    let first = span.upper();
    let second = -span.lower();
    let scale = first.max(second).max(1.0);
    let extent = if (first - second).abs() <= EPS_EXTENT_AGREEMENT * scale {
        ExtrudeExtent::Symmetric(NonZeroLength::new(first + second)?)
    } else {
        ExtrudeExtent::TwoSided {
            first: NonZeroLength::new(first)?,
            second: NonZeroLength::new(second)?,
        }
    };
    Some((extent, direction))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod cap_tests {
    use super::cap_meets_cylinder;
    use crate::curve::CurveTopologyRow;
    use std::num::NonZeroU32;

    fn edge(id: u32, faces: [u32; 2]) -> CurveTopologyRow {
        CurveTopologyRow {
            id,
            type_byte: 0,
            feature_id: 7,
            directions: [0xf6, 1],
            faces: faces.map(NonZeroU32::new),
            next_edges: [id, id],
            offset: 0,
        }
    }

    #[test]
    fn a_blended_cap_does_not_state_the_cylinder_radius() {
        let shared = [edge(1, [10, 20])];
        let blended = [edge(1, [10, 30]), edge(2, [20, 30])];
        assert!(cap_meets_cylinder(&shared, 10, 20));
        assert!(!cap_meets_cylinder(&blended, 10, 20));
        assert!(cap_meets_cylinder(&[], 10, 20));
    }
}

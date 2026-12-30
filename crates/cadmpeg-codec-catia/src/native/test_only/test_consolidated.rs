// SPDX-License-Identifier: Apache-2.0

use super::require_ordered_records;
use crate::checked::UnitFrame3;
use crate::families::b2::records::{B2PlaneCarrierLayout, B2PlaneCarrierPayload};
use crate::native::chamfer::{CatiaConsolidatedChamfer, CatiaObjectChamfer};
use crate::native::class5b5c::CatiaConsolidatedClass5b5cRecord;
use crate::native::{
    CatiaConsolidatedCircle, CatiaConsolidatedCone, CatiaConsolidatedCylinder,
    CatiaConsolidatedLineProfile, CatiaConsolidatedParameterPoint, CatiaConsolidatedPcurve,
    CatiaConsolidatedPlaneCarrier, CatiaConsolidatedReferenceList, CatiaConsolidatedRevolution,
    CatiaConsolidatedSphere, CatiaConsolidatedTorus,
};
use cadmpeg_ir::geometry::nurbs::knots_strictly_increasing;
use cadmpeg_ir::scalar::FiniteReal;
use std::collections::HashMap;
use std::mem::size_of;

fn cross_departs(first: [f64; 3], second: [f64; 3], axis: [f64; 3], tolerance: f64) -> bool {
    let cross = [
        first[1] * second[2] - first[2] * second[1],
        first[2] * second[0] - first[0] * second[2],
        first[0] * second[1] - first[1] * second[0],
    ];
    cross
        .iter()
        .zip(axis)
        .any(|(cross, axis)| (cross - axis).abs() > tolerance)
}

pub(super) fn validate_consolidated_class5b5c_records(
    records: &[CatiaConsolidatedClass5b5cRecord],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    require_ordered_records(
        records,
        "consolidated:class5b5c-record",
        |record| (&record.id, (record.source_index, record.source_offset)),
        |_| false,
        |id| format!("consolidated class-0x5b/0x5c record `{id}` is structurally invalid"),
    )
}

pub(super) fn validate_consolidated_chamfers(
    rows: &[CatiaConsolidatedChamfer],
    parameter_points: &[CatiaConsolidatedParameterPoint],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    let points = parameter_points
        .iter()
        .map(|point| (point.id.as_str(), point))
        .collect::<HashMap<_, _>>();
    require_ordered_records(
        rows,
        "consolidated:chamfer",
        |row| (&row.id, row.byte_offset),
        |row| {
            let mut next = row.byte_offset.checked_add(row.byte_len);
            let valid_contacts = row.parameter_points.iter().enumerate().all(|(index, id)| {
                let Some(point) = points.get(id.as_str()) else {
                    return false;
                };
                if Some(point.byte_offset) != next
                    || point.operand.value() != u32::try_from(index + 1).unwrap_or(u32::MAX)
                {
                    return false;
                }
                next = point.byte_offset.checked_add(point.byte_len);
                next.is_some()
            });
            let payload_len = 24
                + row
                    .support_surfaces
                    .iter()
                    .chain(&row.support_pcurves)
                    .map(|reference| u64::from(reference.byte_len()))
                    .sum::<u64>();
            !matches!(row.byte_len.checked_sub(payload_len), Some(5..=7))
                || row
                    .support_surfaces
                    .iter()
                    .any(|reference| reference.byte_len() == 1)
                || (row.support_pcurves[0].byte_len() == 1)
                    != (row.support_pcurves[1].byte_len() == 1)
                || !matches!(row.parameter_points.len(), 0 | 2 | 4)
                || !valid_contacts
        },
        |id| format!("consolidated chamfer `{id}` is structurally invalid"),
    )
}

pub(super) fn validate_object_chamfers(
    rows: &[CatiaObjectChamfer],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    require_ordered_records(
        rows,
        "object:chamfer",
        |row| (&row.id, row.byte_offset),
        |row| {
            let payload_len = 23
                + row
                    .references
                    .iter()
                    .map(|reference| u64::from(reference.byte_len()))
                    .sum::<u64>();
            row.byte_len != payload_len + 8
        },
        |id| format!("object chamfer `{id}` is structurally invalid"),
    )
}

pub(super) fn validate_consolidated_pcurves(
    pcurves: &[CatiaConsolidatedPcurve],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    require_ordered_records(
        pcurves,
        "consolidated:pcurve",
        |pcurve| (&pcurve.id, pcurve.byte_offset),
        |pcurve| {
            let count = pcurve.knots.len();
            pcurve.degree != 5
                || count < 2
                || pcurve.points.len() != count
                || pcurve.first_derivatives.len() != count
                || pcurve.second_derivatives.len() != count
                || !knots_strictly_increasing(&FiniteReal::raw_lane(&pcurve.knots))
                || !matches!(pcurve.tail.as_slice(), [0x07] | [0x07, 0x00])
        },
        |id| format!("consolidated pcurve `{id}` is structurally invalid"),
    )
}

pub(super) fn validate_consolidated_circles(
    circles: &[CatiaConsolidatedCircle],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    require_ordered_records(
        circles,
        "consolidated:circle",
        |circle| (&circle.id, circle.byte_offset),
        |circle| {
            let compact_len =
                usize::from(u8::from(circle.layout)).checked_sub(5 * size_of::<f64>() + 9);
            let record_id_fits_layout = matches!(
                (compact_len, circle.record_id),
                (Some(1), 0..=63) | (Some(2), 0..=255) | (Some(3), 0..=65_535)
            );
            !record_id_fits_layout || circle.center_pair.iter().any(|value| value.abs() > 1e6)
        },
        |id| format!("consolidated circle `{id}` is structurally invalid"),
    )
}

pub(super) fn validate_consolidated_cones(
    cones: &[CatiaConsolidatedCone],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    require_ordered_records(
        cones,
        "consolidated:cone",
        |cone| (&cone.id, cone.byte_offset),
        |cone| !cone.is_valid(),
        |id| format!("consolidated cone `{id}` is structurally invalid"),
    )
}

pub(super) fn validate_consolidated_cylinders(
    cylinders: &[CatiaConsolidatedCylinder],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    require_ordered_records(
        cylinders,
        "consolidated:cylinder",
        |cylinder| (&cylinder.id, cylinder.byte_offset),
        |_| false,
        |id| format!("consolidated cylinder `{id}` is structurally invalid"),
    )
}

pub(super) fn validate_consolidated_parameter_points(
    points: &[CatiaConsolidatedParameterPoint],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    require_ordered_records(
        points,
        "consolidated:parameter-point",
        |point| (&point.id, point.byte_offset),
        |point| {
            let frame_overhead = point
                .byte_len
                .checked_sub(u64::from(point.payload.byte_len(point.operand)));
            !matches!(frame_overhead, Some(5..=7)) || !point.payload.matches_control(point.control)
        },
        |id| format!("consolidated parameter point `{id}` is structurally invalid"),
    )
}

pub(super) fn validate_consolidated_plane_carriers(
    carriers: &[CatiaConsolidatedPlaneCarrier],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    for (index, carrier) in carriers.iter().enumerate() {
        let (scalar_count, payload_valid) = match &carrier.payload {
            B2PlaneCarrierPayload::Plane { layout, .. } => {
                (layout.scalar_count(), carrier.payload.valid_plane())
            }
            B2PlaneCarrierPayload::ScalarLane { selector, values } => (
                values.len(),
                !values.is_empty() && B2PlaneCarrierLayout::try_from(*selector).is_err(),
            ),
        };
        let header_limit = 1u32 << (8 * u8::from(carrier.width));
        let scalar_count = u64::try_from(scalar_count).map_err(|_| {
            cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "consolidated plane carrier `{}` has too many scalars",
                carrier.id
            ))
        })?;
        let expected_len = 4 + u64::from(u8::from(carrier.width)) + 2 + 8 * scalar_count;
        if carrier.id != format!("catia:consolidated:plane-carrier#{index}")
            || carrier.header_token >= header_limit
            || carrier.byte_len != expected_len
            || !payload_valid
            || index > 0 && carriers[index - 1].byte_offset >= carrier.byte_offset
        {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(format!(
                "consolidated plane carrier `{}` is structurally invalid",
                carrier.id
            )));
        }
    }
    Ok(())
}

pub(super) fn validate_consolidated_reference_lists(
    lists: &[CatiaConsolidatedReferenceList],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    require_ordered_records(
        lists,
        "consolidated:reference-list",
        |list| (&list.id, list.byte_offset),
        |list| list.references.is_empty(),
        |id| format!("consolidated reference list `{id}` is structurally invalid"),
    )
}

pub(super) fn validate_consolidated_revolutions(
    revolutions: &[CatiaConsolidatedRevolution],
    circles: &[CatiaConsolidatedCircle],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    require_ordered_records(
        revolutions,
        "consolidated:revolution",
        |revolution| (&revolution.id, revolution.byte_offset),
        |revolution| {
            let mut profile_candidates = circles.iter().filter(|circle| {
                circle.range.lower().to_bits() == revolution.profile_range.lower().to_bits()
                    && circle.range.upper().to_bits() == revolution.profile_range.upper().to_bits()
            });
            let expected_profile = profile_candidates.next().and_then(|circle| {
                profile_candidates
                    .next()
                    .is_none()
                    .then_some(circle.id.as_str())
            });
            let direction_x = revolution.direction_x.get();
            let direction_y = revolution.direction_y.get();
            let axis = revolution.axis.get();
            revolution.profile_reference == 0
                || revolution.profile_circle.as_deref() != expected_profile
                || cross_departs(direction_x, direction_y, axis, 1.0e-12)
                || revolution.angular_range.lower() / revolution.angular_scale.get() != 0.5
                || (revolution.angular_range.upper() - revolution.angular_range.lower())
                    / revolution.angular_scale.get()
                    != std::f64::consts::TAU
        },
        |id| format!("consolidated revolution `{id}` is structurally invalid"),
    )
}

pub(super) fn validate_consolidated_line_profiles(
    lines: &[CatiaConsolidatedLineProfile],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    require_ordered_records(
        lines,
        "consolidated:line-profile",
        |line| (&line.id, line.byte_offset),
        |_| false,
        |id| format!("consolidated line profile `{id}` is structurally invalid"),
    )
}

pub(super) fn validate_consolidated_spheres(
    spheres: &[CatiaConsolidatedSphere],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    require_ordered_records(
        spheres,
        "consolidated:sphere",
        |sphere| (&sphere.id, sphere.byte_offset),
        |sphere| {
            UnitFrame3::right_handed(sphere.axis, sphere.direction_x, sphere.direction_y).is_none()
                || !crate::analytic::sphere_angular_ranges_are_valid(
                    sphere.azimuth_range.endpoints(),
                    sphere.latitude_range.endpoints(),
                )
        },
        |id| format!("consolidated sphere `{id}` is structurally invalid"),
    )
}

pub(super) fn validate_consolidated_tori(
    tori: &[CatiaConsolidatedTorus],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    require_ordered_records(
        tori,
        "consolidated:torus",
        |torus| (&torus.id, torus.byte_offset),
        |torus| {
            UnitFrame3::either_handed(torus.axis, torus.direction_x, torus.direction_y).is_none()
                || !crate::analytic::periodic_angular_range_is_valid(
                    torus.major_angular_range.endpoints(),
                    torus.major_angular_domain.endpoints(),
                )
                || !crate::analytic::torus_tube_range_is_valid(
                    [torus.major_radius.get(), torus.minor_radius.get()],
                    torus.minor_angular_range.endpoints(),
                    torus.minor_angular_domain.endpoints(),
                )
        },
        |id| format!("consolidated torus `{id}` is structurally invalid"),
    )
}

#[cfg(test)]
mod tests {
    use super::validate_consolidated_tori;
    use crate::checked::ExactUnitVector3;
    use crate::native::CatiaConsolidatedTorus;
    use cadmpeg_ir::scalar::{
        FinitePoint3, FiniteReal, IncreasingParameterInterval, PositiveLength, PositiveReal,
    };

    #[test]
    fn validate_consolidated_tori_accepts_left_handed_frame() {
        let torus = CatiaConsolidatedTorus {
            id: "catia:consolidated:torus#0".to_owned(),
            byte_offset: 0,
            center: FinitePoint3::from_coordinates(
                FiniteReal::ZERO,
                FiniteReal::ZERO,
                FiniteReal::ZERO,
            )
            .coordinates()
            .into(),
            direction_x: ExactUnitVector3::new([1.0, 0.0, 0.0]).expect("dx"),
            direction_y: ExactUnitVector3::new([0.0, -1.0, 0.0]).expect("dy"),
            axis: ExactUnitVector3::new([0.0, 0.0, 1.0]).expect("axis"),
            major_radius: PositiveLength::new(10.0).expect("major"),
            minor_radius: PositiveLength::new(2.0).expect("minor"),
            major_angular_range: IncreasingParameterInterval::new([0.0, 1.0]).expect("range"),
            major_angular_domain: IncreasingParameterInterval::new([
                0.5 - std::f64::consts::PI,
                0.5 + std::f64::consts::PI,
            ])
            .expect("domain"),
            minor_angular_range: IncreasingParameterInterval::new([0.0, 1.0]).expect("range"),
            minor_angular_domain: IncreasingParameterInterval::new([
                0.5 - std::f64::consts::PI,
                0.5 + std::f64::consts::PI,
            ])
            .expect("domain"),
            major_scale: PositiveReal::new(10.0).expect("scale"),
            minor_scale: PositiveReal::new(2.0).expect("scale"),
        };
        assert!(validate_consolidated_tori(&[torus]).is_ok());
    }
}

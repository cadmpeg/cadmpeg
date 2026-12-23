// SPDX-License-Identifier: Apache-2.0
//! Bounded cylinders with complete rotation frames.

use super::{
    InlineSurfaceBody, InlineSurfaceCarrier, PositionalCylinderFrame, SurfaceParameterRecord,
    SurfacePrototypeFamily, SurfacePrototypeRecord, SurfaceRow, EPS_INLINE_WITNESS,
};
use crate::scalar::revolution_frames;
use crate::{psb, scalar};

const EPS_ROTATION_DOT_ROUNDOFF: f64 = 8.0 * f64::EPSILON;
const ENVELOPE_EXTENT_TOLERANCE: f64 = 1.0e-4;

#[derive(Clone, Copy)]
struct Envelope {
    bounds: [[f64; 2]; 2],
    corners: [[f64; 3]; 2],
    end: usize,
    parameter_literal: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Admission {
    Admitted(PositionalCylinderFrame),
    Refused,
}

impl Admission {
    pub(super) fn frame(self) -> Option<PositionalCylinderFrame> {
        match self {
            Self::Admitted(frame) => Some(frame),
            Self::Refused => None,
        }
    }
}

fn envelope(body: &[u8], cache: &scalar::ScalarCache) -> Option<Envelope> {
    fn decode(
        body: &[u8],
        cache: &scalar::ScalarCache,
        rotation_lane: bool,
    ) -> Option<(Envelope, bool)> {
        let mut values = [0.0; 10];
        let mut cursor = 0;
        let mut slot = 0usize;
        let mut parameter_literal = false;
        let mut quarter_turn = false;
        while slot < values.len() {
            if slot == 2 && body.get(cursor) == Some(&0x12) {
                quarter_turn = values[0] == 0.0;
            }
            let decoded = if slot == 0 || slot == 2 {
                revolution_frames::parameter_literal(body, cursor)
                    .map(|(value, end)| (value, 1, end))
            } else {
                None
            };
            parameter_literal |= decoded.is_some();
            let (value, count, end) = decoded.or_else(|| {
                if rotation_lane {
                    revolution_frames::run_rotation(
                        body,
                        cursor,
                        slot.checked_sub(1).map(|i| values[i]),
                        cache,
                    )
                } else {
                    revolution_frames::run(
                        body,
                        cursor,
                        slot.checked_sub(1).map(|i| values[i]),
                        cache,
                    )
                }
            })?;
            let next = slot.checked_add(count)?;
            values.get_mut(slot..next)?.fill(value);
            cursor = end;
            slot = next;
        }
        if body.get(cursor) == Some(&psb::token::ENTITY_REF) {
            cursor = psb::reference_id(body, cursor + 1).ok()?.1;
        }
        Some((
            Envelope {
                bounds: [[values[0], values[2]], [values[1], values[3]]],
                corners: [
                    [values[4], values[5], values[6]],
                    [values[7], values[8], values[9]],
                ],
                end: cursor,
                parameter_literal,
            },
            quarter_turn,
        ))
    }
    // The quarter-turn positional cylinder keeps the signed first-coordinate
    // lane; every other bounded rotation envelope uses the rotation lane.
    if let Some((envelope, true)) = decode(body, cache, false) {
        return Some(envelope);
    }
    decode(body, cache, true)
        .map(|(envelope, _)| envelope)
        .or_else(|| decode(body, cache, false).map(|(envelope, _)| envelope))
}

fn angular_interval_valid(bounds: [f64; 2]) -> bool {
    let span = bounds[1] - bounds[0];
    span > 0.0 && span <= std::f64::consts::TAU + EPS_INLINE_WITNESS
}

pub(super) fn has_invalid_inline_angular_domain(body: &[u8], cache: &scalar::ScalarCache) -> bool {
    envelope(body, cache).is_some_and(|envelope| {
        envelope.parameter_literal && !angular_interval_valid(envelope.bounds[0])
    })
}

fn bounded_frame(
    envelope: Envelope,
    slots: cadmpeg_ir::units::FiniteVector<12>,
    radius: f64,
) -> Option<PositionalCylinderFrame> {
    angular_interval_valid(envelope.bounds[0]).then_some(())?;
    let m = slots.get();
    let columns = [[m[0], m[3], m[6]], [m[1], m[4], m[7]], [m[2], m[5], m[8]]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    (dot(columns[0], columns[1]) == 0.0 && dot(columns[0], columns[2]) == 0.0).then_some(())?;
    (dot(columns[1], columns[2]).abs() <= EPS_ROTATION_DOT_ROUNDOFF).then_some(())?;
    let origin = [m[9], m[10], m[11]];
    let axis = [m[2], m[5], m[8]];
    let reference = [m[0], m[3], m[6]];
    let mut frame = PositionalCylinderFrame::new(
        origin,
        axis,
        reference,
        radius,
        Some((envelope.bounds[1][1] - envelope.bounds[1][0]).abs()),
    )?;
    agrees(envelope, frame, false).then_some(())?;
    frame.parameter_bounds = Some(envelope.bounds);
    Some(frame)
}

fn agrees(envelope: Envelope, frame: PositionalCylinderFrame, exact: bool) -> bool {
    let u = frame.frame().ref_direction();
    let axis = frame.frame().axis();
    let v = <[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(axis).cross(cadmpeg_ir::math::Vector3::from(u)),
    );
    let origin = frame.frame().origin();
    let radius = frame.radius().get();
    let [angular, axial] = envelope.bounds;
    let lower = angular[0].rem_euclid(std::f64::consts::TAU);
    let upper = lower + angular[1] - angular[0];
    let scale = envelope
        .corners
        .into_iter()
        .flatten()
        .chain(origin)
        .map(f64::abs)
        .fold(radius.max(1.0), f64::max);
    for coordinate in 0..3 {
        let at = |angle: f64| radius * (u[coordinate] * angle.cos() + v[coordinate] * angle.sin());
        let mut radial_min = at(lower).min(at(upper));
        let mut radial_max = at(lower).max(at(upper));
        let stationary = v[coordinate].atan2(u[coordinate]);
        for angle in [stationary, stationary + std::f64::consts::PI] {
            let lifted = lower + (angle - lower).rem_euclid(std::f64::consts::TAU);
            if lifted <= upper + EPS_INLINE_WITNESS {
                radial_min = radial_min.min(at(lifted));
                radial_max = radial_max.max(at(lifted));
            }
        }
        let heights = axial.map(|value| axis[coordinate] * value);
        let computed = [
            origin[coordinate] + radial_min + heights[0].min(heights[1]),
            origin[coordinate] + radial_max + heights[0].max(heights[1]),
        ];
        let stored = [
            envelope.corners[0][coordinate].min(envelope.corners[1][coordinate]),
            envelope.corners[0][coordinate].max(envelope.corners[1][coordinate]),
        ];
        if computed.into_iter().any(|value| !value.is_finite()) {
            return false;
        }
        let tolerance = EPS_INLINE_WITNESS * scale;
        let extent_tolerance = ENVELOPE_EXTENT_TOLERANCE * scale;
        let axial_coordinate = axis[coordinate].abs() >= 1.0 - super::EPS_INLINE_FRAME;
        if stored[0] < computed[0] - extent_tolerance
            || stored[1] > computed[1] + extent_tolerance
            || ((exact || axial_coordinate)
                && computed
                    .into_iter()
                    .zip(stored)
                    .any(|(a, b)| (a - b).abs() > tolerance))
        {
            return false;
        }
    }
    true
}

pub(super) fn named_boundary(body: &[u8], cache: &scalar::ScalarCache) -> Option<usize> {
    let envelope = envelope(body, cache)?;
    body.get(envelope.end..)?
        .starts_with(b"\xe0\0srf_prim_ptr(cylinder)\0")
        .then_some(envelope.end)
}

fn inline_matrix<'a>(body: &'a [u8], cache: &scalar::ScalarCache) -> Option<&'a [u8]> {
    let envelope = envelope(body, cache)?;
    (body.get(envelope.end) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
    body.get(envelope.end + 1..)
}

pub(super) fn has_inline_rotation_prefix(body: &[u8], cache: &scalar::ScalarCache) -> bool {
    inline_matrix(body, cache)
        .is_some_and(|matrix| revolution_frames::cylinder_prefix(matrix, cache).is_some())
}

pub(super) fn has_inline_floating_rotation_prefix(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> bool {
    inline_matrix(body, cache)
        .is_some_and(|matrix| revolution_frames::cylinder_rotation_prefix(matrix, cache).is_some())
}

fn cylinder_radius(
    body: &[u8],
    offset: usize,
    cache: &scalar::ScalarCache,
) -> Option<(f64, usize)> {
    let (value, end) = match *body.get(offset)? {
        0x0e => (0.5, offset + 1),
        0x0f => (1.0, offset + 1),
        0x18 => (0.0, offset + 1),
        0x2d => scalar::ieee8(body, offset, 0x40)?,
        _ => {
            if let Some(decoded) = scalar::decode_inline_surface_suffix_scalar(body, offset, cache)
            {
                decoded
            } else {
                let mut view = cadmpeg_core::decode::View::over_retained(body);
                view.seek(offset)?;
                let head = view.u8()?;
                let value = crate::assembly::frame_scalar(head, &mut view)?;
                (value, view.read_len())
            }
        }
    };
    (value.is_finite() && value > 0.0).then_some((value, end))
}

pub(super) fn inline_body(body: &[u8], cache: &scalar::ScalarCache) -> Option<InlineSurfaceBody> {
    let envelope = envelope(body, cache)?;
    (body.get(envelope.end) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
    let start = envelope.end + 1;
    let matrix = body.get(start..)?;
    let floating_prefix = revolution_frames::cylinder_rotation_prefix(matrix, cache);
    let floating = floating_prefix.is_some();
    let explicit = floating_prefix.or_else(|| revolution_frames::cylinder_prefix(matrix, cache));
    let (slots, end, plane_frames) = match explicit {
        Some(frame) => {
            let (slots, end) = frame.ok()?;
            (slots, end, None)
        }
        None => {
            let (frames, end) = scalar::sheet_frames::plane_rotation_candidates(matrix, cache)?;
            (*frames.first()?, end, Some(frames))
        }
    };
    let (radius, mut close) = cylinder_radius(body, start + end, cache)?;
    if !matches!(body.get(close), Some(&psb::token::COMPOUND_CLOSE | &0xe1)) {
        let (repeated_radius, end) = cylinder_radius(body, close, cache)?;
        (radius == repeated_radius).then_some(())?;
        close = end;
    }
    if body.get(close) == Some(&0xe1) {
        close = close.checked_add(1)?;
        if body.get(close) == Some(&psb::token::ENTITY_REF) {
            close = psb::reference_id(body, close + 1).ok()?.1;
        }
    }
    (body.get(close) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
    let frame = match plane_frames {
        None => bounded_frame(envelope, slots, radius),
        Some(frames) => {
            let mut selected: Option<super::PositionalCylinderFrame> = None;
            let mut ambiguous = false;
            for slots in frames {
                let Some(candidate) = bounded_frame(envelope, slots, radius) else {
                    continue;
                };
                match &selected {
                    Some(previous)
                        if previous.frame() != candidate.frame()
                            || previous.parameter_bounds() != candidate.parameter_bounds()
                            || previous.length() != candidate.length() =>
                    {
                        ambiguous = true;
                        break;
                    }
                    Some(_) => {}
                    None => selected = Some(candidate),
                }
            }
            if ambiguous {
                None
            } else {
                selected
            }
        }
    };
    if !floating && frame.is_none() {
        return None;
    }
    Some(InlineSurfaceBody {
        terminal_close: Some(close),
        type26_minor_radius: super::InlineType26MinorRadius::Absent,
        withheld_cone_origin_start: None,
        rotation_frame: true,
        matrix_frame: false,
        carrier: frame.map(|frame| InlineSurfaceCarrier::Cylinder {
            frame,
            split_bounds: None,
        }),
        rotation_cylinder: false,
    })
}

pub(super) fn exact_inline_body(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<InlineSurfaceBody> {
    let envelope = envelope(body, cache)?;
    let layout = inline_body(body, cache)?;
    let Some(InlineSurfaceCarrier::Cylinder { frame, .. }) = layout.carrier else {
        return None;
    };
    agrees(envelope, frame, true).then_some(layout)
}

pub(super) fn inline_cone_body(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<InlineSurfaceBody> {
    let (bounds, corners, end) =
        super::cylinder_frame_readers::bounded_rotation_envelope(body, cache)?;
    let end = if body.get(end) == Some(&psb::token::ENTITY_REF) {
        psb::reference_id(body, end.checked_add(1)?).ok()?.1
    } else {
        end
    };
    (body.get(end) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
    let start = end.checked_add(1)?;
    let (slots, consumed) = scalar::decode_cylinder_rotation_prefix(body.get(start..)?, cache)?;
    let (angle, close) =
        scalar::decode_inline_surface_suffix_scalar(body, start + consumed, cache)?;
    (body.get(close) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
    let frame = bounded_cone_frame(bounds, corners, slots, angle)?;
    Some(InlineSurfaceBody {
        terminal_close: Some(close),
        rotation_frame: true,
        matrix_frame: false,
        carrier: Some(InlineSurfaceCarrier::Cone(frame)),
        rotation_cylinder: false,
        type26_minor_radius: super::InlineType26MinorRadius::Absent,
        withheld_cone_origin_start: None,
    })
}

pub(crate) fn named_cone_frame(
    parameter: &SurfaceParameterRecord,
    prototype: &SurfacePrototypeRecord,
) -> Option<super::PositionalConeFrame> {
    let cache = scalar::ScalarCache::default();
    let (bounds, corners, end) =
        super::cylinder_frame_readers::bounded_rotation_envelope(&parameter.body, &cache)?;
    (end == parameter.body.len()).then_some(())?;
    let body = prototype
        .field("local_sys")?
        .body
        .strip_prefix(&[psb::token::SCALAR_BODY, 4, 3])?;
    let (slots, end) = scalar::decode_cylinder_rotation_prefix(body, &cache)?;
    (end == body.len() || body.get(end..) == Some(&[0xe1])).then_some(())?;
    let super::SurfaceNamedValue::ScalarSequence(angles) = &prototype.field("half_angle")?.value
    else {
        return None;
    };
    let [angle] = angles.as_slice() else {
        return None;
    };
    bounded_cone_frame(bounds, corners, slots, *angle)
}

fn bounded_cone_frame(
    bounds: [f64; 4],
    corners: [f64; 6],
    slots: cadmpeg_ir::units::FiniteVector<12>,
    angle: f64,
) -> Option<super::PositionalConeFrame> {
    angular_interval_valid([bounds[0], bounds[2]]).then_some(())?;
    (bounds[1] >= 0.0 && bounds[3] > bounds[1]).then_some(())?;
    let half_angle = super::ApexConeHalfAngle::new(angle)?;
    let m = slots.get();
    let origin = [m[9], m[10], m[11]];
    let (reference, axis) = scalar::rotation_plane_axes(slots.as_raw())?;
    let transverse = <[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(axis).cross(cadmpeg_ir::math::Vector3::from(reference)),
    );
    let scale = corners
        .into_iter()
        .chain(origin)
        .map(f64::abs)
        .fold(1.0, f64::max);
    let lower_angle = bounds[0].rem_euclid(std::f64::consts::TAU);
    let upper_angle = lower_angle + bounds[2] - bounds[0];
    for coordinate in 0..3 {
        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        let stationary = transverse[coordinate].atan2(reference[coordinate]);
        let angles = [
            lower_angle,
            upper_angle,
            stationary,
            stationary + std::f64::consts::PI,
        ];
        for candidate in angles {
            let candidate =
                lower_angle + (candidate - lower_angle).rem_euclid(std::f64::consts::TAU);
            if candidate > upper_angle + EPS_INLINE_WITNESS {
                continue;
            }
            let radial =
                reference[coordinate] * candidate.cos() + transverse[coordinate] * candidate.sin();
            for v in [bounds[1], bounds[3]] {
                let point = origin[coordinate] + v * (axis[coordinate] + angle.tan() * radial);
                min = min.min(point);
                max = max.max(point);
            }
        }
        let stored = [corners[coordinate], corners[coordinate + 3]];
        let low = stored[0].min(stored[1]);
        let high = stored[0].max(stored[1]);
        let tolerance = EPS_INLINE_WITNESS * scale;
        (min.is_finite() && max.is_finite() && low >= min - tolerance && high <= max + tolerance)
            .then_some(())?;
        if axis[coordinate].abs() >= 1.0 - super::EPS_INLINE_FRAME {
            ((low - min).abs() <= tolerance && (high - max).abs() <= tolerance).then_some(())?;
        }
    }
    super::PositionalConeFrame::new(origin, axis, reference, half_angle)
}

pub(super) fn named_frame(
    row: &SurfaceRow,
    parameter: &SurfaceParameterRecord,
    rows: &[SurfaceRow],
    prototypes: &[SurfacePrototypeRecord],
    bounds: &[(usize, usize)],
    cache: &scalar::ScalarCache,
) -> Option<(Admission, bool)> {
    let envelope = envelope(&parameter.body, cache)?;
    (envelope.end == parameter.body.len()).then_some(())?;
    let (frame_start, frame_end) = crate::decode::uniqueness::exactly_one(
        bounds
            .iter()
            .copied()
            .filter(|(start, end)| row.offset >= *start && row.offset < *end),
    )?;
    let next_row = rows
        .iter()
        .filter(|next| next.offset > row.offset && next.offset < frame_end)
        .map(|next| next.offset)
        .min()
        .unwrap_or(frame_end);
    let prototype = crate::decode::uniqueness::exactly_one(prototypes.iter().filter(|p| {
        p.family == SurfacePrototypeFamily::Cylinder
            && p.offset > row.offset
            && p.offset < next_row
            && p.offset >= frame_start
    }))?;
    let field = prototype.field("local_sys")?;
    let body = field.body.strip_prefix(&[psb::token::SCALAR_BODY, 4, 3])?;
    let floating = revolution_frames::cylinder_rotation_prefix(body, cache).is_some();
    let decoded = revolution_frames::cylinder_prefix(body, cache)?;
    let admitted = (|| {
        let (slots, end) = decoded.ok()?;
        (end == body.len() || body.get(end..) == Some(&[0xe1])).then_some(())?;
        let radius_field = prototype.field("radius")?;
        let (radius, end) = scalar::decode_named_surface_radius(&radius_field.body, 0, cache)?;
        matches!(
            radius_field.body.get(end..),
            Some([] | [0xe1] | [0xf1, 0xf7, 0x0e])
        )
        .then_some(())?;
        bounded_frame(envelope, slots, radius)
    })();
    Some((
        admitted.map_or(Admission::Refused, Admission::Admitted),
        floating,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_cylinder_accepts_roundoff_but_rejects_a_skewed_rotation() {
        let sine = 3.0_f64.sqrt() / 2.0;
        let envelope = Envelope {
            bounds: [[0.0, std::f64::consts::FRAC_PI_2], [0.0, 1.0]],
            corners: [[-sine, -sine - 0.5, -1.0], [0.5, 0.0, 0.0]],
            end: 0,
            parameter_literal: false,
        };
        let mut values = [
            0.0,
            0.5 + 3.0 * f64::EPSILON,
            -sine,
            0.0,
            -sine,
            -0.5,
            -1.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
        ];
        assert!(bounded_frame(
            envelope,
            cadmpeg_ir::units::FiniteVector::new(values).expect("finite rotation"),
            1.0
        )
        .is_some());
        values[1] = 0.5 + 1.0e-10;
        assert!(bounded_frame(
            envelope,
            cadmpeg_ir::units::FiniteVector::new(values).expect("finite rotation"),
            1.0
        )
        .is_none());
        values[1] = 0.5;
        values[8] = 1.0e-17;
        assert!(bounded_frame(
            envelope,
            cadmpeg_ir::units::FiniteVector::new(values).expect("finite rotation"),
            1.0
        )
        .is_none());
    }

    fn cone_body(z_high: f64) -> Vec<u8> {
        fn scalar(body: &mut Vec<u8>, value: f64) {
            let raw = value.to_be_bytes();
            body.push(if value < 0.0 { 0x46 } else { 0x2d });
            body.extend_from_slice(&raw[1..]);
        }
        let radius = 2.0 * 0.5_f64.tan();
        let mut body = vec![0x15, 0x18, 0x18];
        scalar(&mut body, 2.0);
        for value in [-10.0 - radius, -12.0, -10.0, -10.0 + radius, -10.0, z_high] {
            scalar(&mut body, value);
        }
        body.extend_from_slice(&[0xf7, 28, 0xe3]);
        body.extend_from_slice(&[0x10, 0x18, 0x18, 0x18, 0x18, 0x10, 0x18, 0x10, 0x18]);
        for value in [-10.0, -10.0, -10.0] {
            scalar(&mut body, value);
        }
        body.extend_from_slice(&[0x0e, 0xe3]);
        body
    }

    #[test]
    fn bounded_cone_uses_signed_frame_and_checks_extent() {
        let cache = scalar::ScalarCache::default();
        let body = cone_body(-10.0 + 2.0 * 0.5_f64.tan());
        let layout = inline_cone_body(&body, &cache).expect("bounded cone");
        let Some(InlineSurfaceCarrier::Cone(frame)) = layout.carrier else {
            panic!("bounded cone carrier");
        };
        for (actual, expected) in frame
            .frame()
            .origin()
            .into_iter()
            .zip([-10.0, -10.0, -10.0])
        {
            assert!((actual - expected).abs() < 1.0e-12);
        }
        for (actual, expected) in frame.frame().axis().into_iter().zip([0.0, -1.0, 0.0]) {
            assert!((actual - expected).abs() < 1.0e-12);
        }
        for (actual, expected) in frame
            .frame()
            .ref_direction()
            .into_iter()
            .zip([-1.0, 0.0, 0.0])
        {
            assert!((actual - expected).abs() < 1.0e-12);
        }
        assert!(inline_cone_body(&cone_body(-8.0), &cache).is_none());
    }

    #[test]
    fn bounded_cylinder_reads_negative_41_corner_and_entity_reference() {
        let mut body = vec![0x18, 0x18, 0x12, 0x0f];
        body.extend_from_slice(&[0x10, 0x10, 0x41, 0xd0, 0, 0, 0, 0, 0, 0]);
        body.extend_from_slice(&[0x18, 0x18, 0x28, 0xe8, 0, 0, 0, 0, 0, 0]);
        body.extend_from_slice(&[0xf7, 0x19, 0xe3]);
        body.extend_from_slice(&[0x18, 0xe4, 0x10, 0xe4, 0x18, 0xe5, 0x0f, 0x18]);
        body.extend_from_slice(&[0x18, 0x18, 0x41, 0xd0, 0, 0, 0, 0, 0, 0]);
        body.extend_from_slice(&[0x0f, 0xe3]);
        let cache = scalar::ScalarCache::default();
        let layout =
            super::super::cylinder_frame_readers::compact_rotation_cylinder_body(&body, &cache)
                .expect("bounded rotation matrix cylinder");
        let Some(InlineSurfaceCarrier::Cylinder { frame, .. }) = layout.carrier else {
            panic!("bounded rotation cylinder carrier");
        };
        for (actual, expected) in frame.frame().origin().into_iter().zip([0.0, 0.0, -0.25]) {
            assert!((actual - expected).abs() < 1.0e-12);
        }
        for (actual, expected) in frame.frame().axis().into_iter().zip([-1.0, 0.0, 0.0]) {
            assert!((actual - expected).abs() < 1.0e-12);
        }
    }

    #[test]
    fn quarter_turn_envelope_reads_41_as_positive() {
        let mut body = vec![0x18, 0x18, 0x12, 0x0f];
        body.extend_from_slice(&[0x18, 0x18, 0x41, 0xd0, 0, 0, 0, 0, 0, 0]);
        body.extend_from_slice(&[0x0f, 0x0f, 0x28, 0xf4, 0, 0, 0, 0, 0, 0]);
        body.extend_from_slice(&[0xf7, 0x19, 0xe3]);
        body.extend_from_slice(&[0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x0f]);
        body.extend_from_slice(&[0x18, 0x18, 0x28, 0xd0, 0, 0, 0, 0, 0, 0]);
        body.extend_from_slice(&[0x0f, 0xe3]);
        let cache = scalar::ScalarCache::default();
        let layout = inline_body(&body, &cache).expect("quarter-turn cylinder");
        let Some(InlineSurfaceCarrier::Cylinder { frame, .. }) = layout.carrier else {
            panic!("quarter-turn cylinder carrier");
        };
        for (actual, expected) in frame.frame().origin().into_iter().zip([0.0, 0.0, 0.25]) {
            assert!((actual - expected).abs() < 1.0e-12);
        }
    }

    #[test]
    fn bounded_cylinder_accepts_repeated_radius_and_rejects_conflict() {
        fn scalar(body: &mut Vec<u8>, value: f64) {
            let raw = value.to_be_bytes();
            body.push(if value < 0.0 { 0x46 } else { 0x2d });
            body.extend_from_slice(&raw[1..]);
        }
        let mut body = vec![0x18];
        scalar(&mut body, 2.0);
        body.push(0x12);
        scalar(&mut body, 3.0);
        scalar(&mut body, 2.0);
        body.push(0x18);
        scalar(&mut body, -5.0);
        scalar(&mut body, 3.0);
        scalar(&mut body, 5.0);
        body.extend_from_slice(&[0x18, 0xe3]);
        body.extend_from_slice(&[0x18, 0xe4, 0x0f, 0x18, 0x0f, 0x18, 0x10, 0x18, 0xe4]);
        body.extend_from_slice(&[0x18, 0x18, 0x18]);
        let mut compact = body.clone();
        compact.extend_from_slice(&[0x2f, 0x14, 0x00]);
        let last_radius = compact.len();
        compact.extend_from_slice(&[0x2f, 0x14, 0x00, 0xe3]);
        let cache = scalar::ScalarCache::default();
        assert!(matches!(
            inline_body(&compact, &cache).and_then(|layout| layout.carrier),
            Some(InlineSurfaceCarrier::Cylinder { .. })
        ));
        compact[last_radius..last_radius + 3].copy_from_slice(&[0x2f, 0x18, 0x00]);
        assert!(inline_body(&compact, &cache).is_none());
        body.push(0x2d);
        body.extend_from_slice(&5.0_f64.to_be_bytes()[1..]);
        let repeated = body.len();
        body.push(0x2d);
        body.extend_from_slice(&5.0_f64.to_be_bytes()[1..]);
        body.push(0xe3);
        let layout = inline_body(&body, &cache).expect("bounded cylinder");
        assert!(matches!(
            layout.carrier,
            Some(InlineSurfaceCarrier::Cylinder { .. })
        ));
        body.truncate(repeated);
        body.extend_from_slice(&[0x2f, 0x18, 0x00]);
        body.push(0xe3);
        assert!(inline_body(&body, &cache).is_none());
    }

    #[test]
    fn rotation_cylinder_radius_and_trailer_use_the_frame_slot_lane() {
        fn scalar(body: &mut Vec<u8>, value: f64) {
            let raw = value.to_be_bytes();
            body.push(if value < 0.0 { 0x46 } else { 0x2d });
            body.extend_from_slice(&raw[1..]);
        }
        let cache = scalar::ScalarCache::default();
        let lattice = [0x23, 0xe4, 0xf8, 0xb5, 0x88, 0xe3, 0x68, 0xf1];
        assert_eq!(
            cylinder_radius(&lattice, 0, &cache).map(|(value, end)| (value.to_bits(), end)),
            Some((1.0e-5_f64.to_bits(), lattice.len()))
        );
        let dict = [0x52, 0x7a, 0xe1, 0x47, 0xae, 0x14, 0x7b];
        let (value, end) = cylinder_radius(&dict, 0, &cache).expect("positive DICT radius");
        assert!((value - 0.16).abs() < 1.0e-15);
        assert_eq!(end, dict.len());
        let short = [0x2f, 0x14, 0x00];
        assert_eq!(cylinder_radius(&short, 0, &cache), Some((5.0, short.len())));

        let prefix = || {
            let mut body = vec![0x18];
            scalar(&mut body, 2.0);
            body.push(0x12);
            scalar(&mut body, 3.0);
            scalar(&mut body, 2.0);
            body.push(0x18);
            scalar(&mut body, -5.0);
            scalar(&mut body, 3.0);
            scalar(&mut body, 5.0);
            body.extend_from_slice(&[0x18, 0xe3]);
            body.extend_from_slice(&[0x18, 0xe4, 0x0f, 0x18, 0x0f, 0x18, 0x10, 0x18, 0xe4]);
            body.extend_from_slice(&[0x18, 0x18, 0x18]);
            body
        };
        for trailer in [&[0xe1, 0xe3][..], &[0xe1, 0xf7, 0x17, 0xe3][..]] {
            let mut body = prefix();
            body.extend_from_slice(&[0x2f, 0x14, 0x00]);
            body.extend_from_slice(trailer);
            let layout = inline_body(&body, &cache).expect("bounded cylinder with terminal marker");
            assert_eq!(layout.terminal_close, Some(body.len() - 1));
        }
    }

    #[test]
    fn rotation_prefix_reads_41_as_a_negative_literal_in_the_origin() {
        let cache = scalar::ScalarCache::default();
        let mut matrix = vec![
            0x0f, 0x32, 0, 0, 0, 0, 0, 0, 0, 0x18, 0x18, 0x10, 0x18, 0x18, 0x18, 0x10, 0x18, 0x18,
        ];
        matrix.push(0x41);
        matrix.extend_from_slice(&0.5_f64.to_be_bytes()[1..]);
        let (slots, end) = revolution_frames::prefix(&matrix, &cache)
            .expect("plane rotation prefix")
            .expect("valid plane frame");
        assert_eq!(end, matrix.len());
        assert_eq!(slots.get()[11], 0.5);
        let (slots, end) = revolution_frames::cylinder_rotation_prefix(&matrix, &cache)
            .expect("cylinder rotation prefix")
            .expect("valid cylinder frame");
        assert_eq!(end, matrix.len());
        assert_eq!(slots.get()[11], -0.5);
        let (slots, end) = revolution_frames::cylinder_prefix(&matrix, &cache)
            .expect("complete rotation prefix")
            .expect("valid frame");
        assert_eq!(end, matrix.len());
        assert_eq!(slots.get()[11], -0.5);
    }

    #[test]
    fn revolution_envelope_agreement_limits_stored_extents_to_the_carrier_box() {
        let frame = PositionalCylinderFrame::new(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            1.0,
            Some(2.0),
        )
        .expect("cylinder frame");
        let interior = Envelope {
            bounds: [[0.0, std::f64::consts::FRAC_PI_2], [0.0, 2.0]],
            corners: [[0.25, 0.25, 0.0], [0.75, 0.75, 2.0]],
            end: 0,
            parameter_literal: false,
        };
        assert!(agrees(interior, frame, false));
        let rounded = Envelope {
            corners: [[-1.0e-5, -1.0e-5, 0.0], [1.00001, 1.00001, 2.0]],
            ..interior
        };
        assert!(agrees(rounded, frame, false));
        assert!(!agrees(rounded, frame, true));
        let outside = Envelope {
            corners: [[-0.25, -0.25, 0.0], [1.25, 1.25, 2.0]],
            ..interior
        };
        assert!(!agrees(outside, frame, false));
        let axial_mismatch = Envelope {
            corners: [[0.25, 0.25, 0.0], [0.75, 0.75, 1.9]],
            ..interior
        };
        assert!(!agrees(axial_mismatch, frame, false));
    }
}

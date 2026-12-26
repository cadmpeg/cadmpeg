// SPDX-License-Identifier: Apache-2.0
//! Complete cone, torus, and sphere rows: limits, corners, frame, and suffix.

use super::super::{
    ApexConeHalfAngle, InlineSurfaceBody, InlineSurfaceCarrier, InlineType26MinorRadius,
    PositionalConeFrame, PositionalTorusFrame, SurfaceKind, SurfaceParameterRecord,
    SurfacePrototypeRecord, EPS_INLINE_WITNESS,
};
use crate::psb::token::LOCAL_SYSTEM_PREFIX;
use crate::{psb, scalar};
use cadmpeg_core::decode::View;

const NAMED_FIELD_CLOSE: [u8; 2] = [0xf1, psb::token::ENTITY_REF];

#[derive(Debug, Clone, Copy)]
struct Envelope {
    lower: [f64; 2],
    upper: [f64; 2],
    corners: [[f64; 3]; 2],
}

#[derive(Debug, Clone, Copy)]
enum Suffix {
    Cone { half_angle: f64 },
    Torus { major: f64, minor: f64 },
}

#[derive(Debug, Clone, Copy)]
struct Frame {
    reference: [f64; 3],
    transverse: [f64; 3],
    axis: [f64; 3],
    origin: [f64; 3],
}

fn constant(selector: u8) -> Option<f64> {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    Some(match selector {
        0x04 => 1.0_f64.next_down(),
        0x05 => -1.0_f64.next_down(),
        0x0b => 0.06,
        0x0c => 0.1,
        0x0d => 0.25,
        0x0e => 0.5,
        0x0f => 1.0,
        0x10 => -1.0,
        0x11 => PI,
        0x12 => FRAC_PI_2,
        0x13 => TAU,
        0x14 => 3.0 * FRAC_PI_2,
        0x15 => -PI,
        0x16 => -FRAC_PI_2,
        0x17 => -TAU,
        _ => return None,
    })
}

fn token(view: &mut View<'_>, previous: Option<f64>) -> Option<(f64, usize)> {
    let head = view.u8()?;
    let value = match head {
        0xe4..=0xe6 => return Some((previous?, usize::from(head - 0xe3))),
        0x00..=0x02 => {
            let mut raw = constant(view.u8()?)?.to_be_bytes();
            let low = usize::from(head) + 1;
            raw.get_mut(8_usize.checked_sub(low)?..)?
                .copy_from_slice(view.take(low)?);
            // endian-exception: reconstructed-scalar
            f64::from_be_bytes(raw)
        }
        0xa4 => {
            let mut raw = [0xbf, 0xc0, 0, 0, 0, 0, 0, 0];
            raw[2..].copy_from_slice(view.take(6)?);
            // endian-exception: reconstructed-scalar
            f64::from_be_bytes(raw)
        }
        _ => match constant(head) {
            Some(value) => value,
            None => crate::scalar::frame_scalar(head, view)?,
        },
    };
    value.is_finite().then_some((value, 1))
}

fn slots<const N: usize>(view: &mut View<'_>) -> Option<[f64; N]> {
    let mut values = [0.0; N];
    let mut slot = 0_usize;
    let mut previous = None;
    while slot < N {
        let (value, count) = token(view, previous)?;
        let next = slot.checked_add(count)?;
        values.get_mut(slot..next)?.fill(value);
        previous = Some(value);
        slot = next;
    }
    Some(values)
}

fn run<const N: usize>(body: &[u8], offset: usize) -> Option<([f64; N], usize)> {
    let mut view = View::over_retained(body);
    view.seek(offset)?;
    let values = slots::<N>(&mut view)?;
    Some((values, view.read_len()))
}

fn skip_optional_ref(body: &[u8], offset: usize) -> Option<usize> {
    if body.get(offset) == Some(&psb::token::ENTITY_REF) {
        psb::reference_id(body, offset.checked_add(1)?)
            .ok()
            .map(|(_, end)| end)
    } else {
        Some(offset)
    }
}

fn read_envelope(body: &[u8]) -> Option<(Envelope, usize)> {
    let ([u0, v0, u1, v1, x0, y0, z0, x1, y1, z1], end) = run::<10>(body, 0)?;
    let envelope = Envelope {
        lower: [u0, v0],
        upper: [u1, v1],
        corners: [[x0, y0, z0], [x1, y1, z1]],
    };
    Some((envelope, skip_optional_ref(body, end)?))
}

/// The length of an envelope that a prototype record of its own family follows.
pub(in crate::surface) fn envelope_len_before_prototype(
    kind: SurfaceKind,
    body: &[u8],
) -> Option<usize> {
    let labels: &[&[u8]] = match kind {
        SurfaceKind::Cone => &[b"\xe0\x00srf_prim_ptr(cone)\0"],
        SurfaceKind::TorusOrSphere => &[
            b"\xe0\x00srf_prim_ptr(torus)\0",
            b"\xe0\x00srf_prim_ptr(sphere)\0",
        ],
        _ => return None,
    };
    let (_, end) = read_envelope(body)?;
    let record = body.get(end..)?;
    labels
        .iter()
        .any(|label| record.starts_with(label))
        .then_some(end)
}

fn read_frame(body: &[u8], offset: usize) -> Option<(Frame, usize)> {
    let (slots, end) = run::<12>(body, offset)?;
    scalar::rotation_plane_axes(&slots)?;
    let [ux, vx, nx, uy, vy, ny, uz, vz, nz, ox, oy, oz] = slots;
    let frame = Frame {
        reference: [ux, uy, uz],
        transverse: [vx, vy, vz],
        axis: [nx, ny, nz],
        origin: [ox, oy, oz],
    };
    Some((frame, end))
}

fn read_suffix(body: &[u8], offset: usize, kind: SurfaceKind) -> Option<(Suffix, usize)> {
    match kind {
        SurfaceKind::Cone => {
            let ([half_angle], end) = run::<1>(body, offset)?;
            Some((cone_suffix(half_angle)?, end))
        }
        SurfaceKind::TorusOrSphere => {
            let ([major], next) = run::<1>(body, offset)?;
            let ([minor], end) = run::<1>(body, next)?;
            Some((torus_suffix(major, minor)?, end))
        }
        _ => None,
    }
}

fn cone_suffix(half_angle: f64) -> Option<Suffix> {
    ApexConeHalfAngle::new(half_angle.abs())?;
    Some(Suffix::Cone { half_angle })
}

fn torus_suffix(major: f64, minor: f64) -> Option<Suffix> {
    (major >= 0.0 && minor > 0.0).then_some(Suffix::Torus { major, minor })
}

fn angles_inside(interval: [f64; 2], candidate: f64) -> [Option<f64>; 4] {
    let [lower, upper] = interval;
    let lift = |angle: f64| {
        let lifted = lower + (angle - lower).rem_euclid(std::f64::consts::TAU);
        (lifted <= upper + EPS_INLINE_WITNESS).then_some(lifted)
    };
    [
        Some(lower),
        Some(upper),
        lift(candidate),
        lift(candidate + std::f64::consts::PI),
    ]
}

fn angular_span_valid(lower: f64, upper: f64) -> bool {
    upper > lower && upper - lower <= std::f64::consts::TAU + EPS_INLINE_WITNESS
}

fn coordinate_extent(
    envelope: &Envelope,
    frame: &Frame,
    suffix: Suffix,
    index: usize,
) -> Option<[f64; 2]> {
    let reference = *frame.reference.get(index)?;
    let transverse = *frame.transverse.get(index)?;
    let axis = *frame.axis.get(index)?;
    let origin = *frame.origin.get(index)?;
    let [u0, v0] = envelope.lower;
    let [u1, v1] = envelope.upper;
    let mut finite = true;
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    let mut include = |value: f64| {
        finite &= value.is_finite();
        low = low.min(value);
        high = high.max(value);
    };
    for u in angles_inside([u0, u1], transverse.atan2(reference))
        .into_iter()
        .flatten()
    {
        let radial = reference * u.cos() + transverse * u.sin();
        match suffix {
            Suffix::Cone { half_angle } => {
                for v in [v0, v1] {
                    include(origin + v * (axis + half_angle.tan() * radial));
                }
            }
            Suffix::Torus { major, minor } => {
                for v in angles_inside([v0, v1], axis.atan2(radial))
                    .into_iter()
                    .flatten()
                {
                    include(origin + (major + minor * v.cos()) * radial + minor * v.sin() * axis);
                }
            }
        }
    }
    (finite && low.is_finite() && high.is_finite()).then_some([low, high])
}

fn extent_scale(envelope: &Envelope, frame: &Frame) -> f64 {
    let [first, second] = envelope.corners;
    first
        .into_iter()
        .chain(second)
        .chain(frame.origin)
        .map(f64::abs)
        .fold(1.0, f64::max)
}

fn reproduces_extent(envelope: &Envelope, frame: &Frame, suffix: Suffix) -> Option<bool> {
    let [u0, v0] = envelope.lower;
    let [u1, v1] = envelope.upper;
    (angular_span_valid(u0, u1) && v1 > v0).then_some(())?;
    if matches!(suffix, Suffix::Torus { .. }) {
        angular_span_valid(v0, v1).then_some(())?;
    }
    let [first, second] = envelope.corners;
    let tolerance = EPS_INLINE_WITNESS * extent_scale(envelope, frame);
    let mut inside = 0_usize;
    let mut inside_on_axis = false;
    for (index, (a, b)) in first.into_iter().zip(second).enumerate() {
        let [low, high] = coordinate_extent(envelope, frame, suffix, index)?;
        let on_axis = frame.axis.get(index)?.abs() >= 1.0 - super::super::EPS_INLINE_FRAME;
        for excess in [a.min(b) - low, high - a.max(b)] {
            (excess >= -tolerance).then_some(())?;
            let shortened = excess > tolerance;
            inside = inside.checked_add(usize::from(shortened))?;
            inside_on_axis |= shortened && on_axis;
        }
    }
    let radial_cone = matches!(suffix, Suffix::Cone { .. }) && !inside_on_axis;
    (inside <= 1 || radial_cone).then_some(inside > 0)
}

fn carrier(frame: &Frame, suffix: Suffix) -> Option<InlineSurfaceCarrier> {
    match suffix {
        Suffix::Cone { half_angle } => {
            // The chart is `apex + v * (axis + tan(a) * radial(u))`. The
            // opposite reference direction keeps the stored `(u, v)` of each
            // point when the angle is negative.
            let reference = if half_angle < 0.0 {
                frame.reference.map(|value| -value)
            } else {
                frame.reference
            };
            PositionalConeFrame::new(
                frame.origin,
                frame.axis,
                reference,
                ApexConeHalfAngle::new(half_angle.abs())?,
            )
            .map(InlineSurfaceCarrier::Cone)
        }
        Suffix::Torus { major, minor } => {
            PositionalTorusFrame::new(frame.origin, frame.axis, frame.reference, major, minor)
                .map(InlineSurfaceCarrier::Torus)
        }
    }
}

struct CompleteRow {
    carrier: InlineSurfaceCarrier,
    suffix: Suffix,
    suffix_start: usize,
    end: usize,
    assumed_extent: bool,
}

fn complete_row(kind: SurfaceKind, body: &[u8]) -> Option<CompleteRow> {
    matches!(kind, SurfaceKind::Cone | SurfaceKind::TorusOrSphere).then_some(())?;
    let (envelope, envelope_end) = read_envelope(body)?;
    (body.get(envelope_end) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
    let (frame, suffix_start) = read_frame(body, envelope_end.checked_add(1)?)?;
    let (suffix, end) = read_suffix(body, suffix_start, kind)?;
    let assumed_extent = reproduces_extent(&envelope, &frame, suffix)?;
    Some(CompleteRow {
        carrier: carrier(&frame, suffix)?,
        suffix,
        suffix_start,
        end,
        assumed_extent,
    })
}

pub(in crate::surface) fn inline_body(kind: SurfaceKind, body: &[u8]) -> Option<InlineSurfaceBody> {
    let row = complete_row(kind, body)?;
    (body.get(row.end) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
    let mut type26_minor_radius = InlineType26MinorRadius::Absent;
    if let Suffix::Torus { major, minor } = row.suffix {
        type26_minor_radius.observe(major, minor, row.suffix_start, row.end);
    }
    Some(InlineSurfaceBody {
        rotation_frame: true,
        terminal_close: Some(row.end),
        matrix_frame: false,
        carrier: Some(row.carrier),
        rotation_cylinder: false,
        type26_minor_radius,
        withheld_cone_origin_start: None,
    })
}

pub(crate) fn extent_assumed_note(id: u32, offset: usize) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::CreoLossCode::RevolvedRowExtentAssumed.note(format!(
        "Surface {id} at byte {offset} assumes its shortened outline preserves its stored carrier"
    ))
}

pub(crate) fn extent_assumed(record: &SurfaceParameterRecord) -> bool {
    complete_row(record.kind(), &record.body)
        .is_some_and(|row| row.end == record.body.len() && row.assumed_extent)
}

pub(crate) fn named_extent_assumed(
    kind: SurfaceKind,
    parameter: Option<&SurfaceParameterRecord>,
    prototype: &SurfacePrototypeRecord,
) -> bool {
    parameter
        .and_then(whole_envelope)
        .and_then(|envelope| {
            let frame = named_frame(prototype)?;
            let suffix = named_suffix(kind, prototype)?;
            reproduces_extent(&envelope, &frame, suffix)
        })
        .unwrap_or(false)
}

pub(crate) fn is_complete(record: &SurfaceParameterRecord) -> bool {
    complete_row(record.kind(), &record.body).is_some_and(|row| row.end == record.body.len())
}

pub(in crate::surface) fn closed_local_system_len(body: &[u8]) -> Option<usize> {
    body.starts_with(&LOCAL_SYSTEM_PREFIX).then_some(())?;
    let (_, end) = read_frame(body, LOCAL_SYSTEM_PREFIX.len())?;
    let reference = body.get(end..)?.strip_prefix(&NAMED_FIELD_CLOSE)?;
    let (_, close) = psb::reference_id(reference, 0).ok()?;
    (reference.get(close) == Some(&psb::token::COMPOUND_CLOSE)).then_some(end)
}

fn named_scalar(prototype: &SurfacePrototypeRecord, name: &str) -> Option<f64> {
    let body = &prototype.field(name)?.body;
    let ([value], end) = run::<1>(body, 0)?;
    match body.get(end..)? {
        [] => Some(value),
        [first, second, class @ ..] if [*first, *second] == NAMED_FIELD_CLOSE => {
            let (_, end) = psb::reference_id(class, 0).ok()?;
            (end == class.len()).then_some(value)
        }
        _ => None,
    }
}

fn named_frame(prototype: &SurfacePrototypeRecord) -> Option<Frame> {
    let body = &prototype.field("local_sys")?.body;
    body.starts_with(&LOCAL_SYSTEM_PREFIX).then_some(())?;
    let (frame, end) = read_frame(body, LOCAL_SYSTEM_PREFIX.len())?;
    matches!(body.get(end..)?, [] | [0xe1]).then_some(frame)
}

fn whole_envelope(parameter: &SurfaceParameterRecord) -> Option<Envelope> {
    let (envelope, end) = read_envelope(&parameter.body)?;
    (end == parameter.body.len()).then_some(envelope)
}

fn named_suffix(kind: SurfaceKind, prototype: &SurfacePrototypeRecord) -> Option<Suffix> {
    match kind {
        SurfaceKind::Cone => cone_suffix(named_scalar(prototype, "half_angle")?),
        SurfaceKind::TorusOrSphere => torus_suffix(
            named_scalar(prototype, "radius1")?,
            named_scalar(prototype, "radius2")?,
        ),
        _ => None,
    }
}

fn named_carrier(
    kind: SurfaceKind,
    parameter: Option<&SurfaceParameterRecord>,
    prototype: &SurfacePrototypeRecord,
) -> Option<InlineSurfaceCarrier> {
    let frame = named_frame(prototype)?;
    let suffix = named_suffix(kind, prototype)?;
    if let Some(parameter) = parameter {
        let envelope = whole_envelope(parameter)?;
        reproduces_extent(&envelope, &frame, suffix)?;
    }
    carrier(&frame, suffix)
}

pub(crate) fn named_cone(
    parameter: Option<&SurfaceParameterRecord>,
    prototype: &SurfacePrototypeRecord,
) -> Option<PositionalConeFrame> {
    match named_carrier(SurfaceKind::Cone, parameter, prototype)? {
        InlineSurfaceCarrier::Cone(frame) => Some(frame),
        _ => None,
    }
}

pub(crate) fn named_torus(
    parameter: Option<&SurfaceParameterRecord>,
    prototype: &SurfacePrototypeRecord,
) -> Option<PositionalTorusFrame> {
    match named_carrier(SurfaceKind::TorusOrSphere, parameter, prototype)? {
        InlineSurfaceCarrier::Torus(frame) => Some(frame),
        _ => None,
    }
}

#[cfg(test)]
mod tests;

// SPDX-License-Identifier: Apache-2.0
//! Cylinder rows read whole in one scalar lane: parameter limits, outline,
//! rotation frame, and radius.

use cadmpeg_core::decode::View;

use super::super::{
    InlineSurfaceBody, InlineSurfaceCarrier, InlineType26MinorRadius, PositionalCylinderFrame,
    SurfaceParameterRecord, SurfacePrototypeRecord, EPS_INLINE_WITNESS,
};
use crate::psb::token::{
    COMPOUND_CLOSE, ENTITY_REF, LOCAL_SYSTEM_PREFIX, NAMED_RECORD, SCALAR_BODY,
};
use crate::{psb, scalar};

const FRAME_END: u8 = 0xe1;

// Each angular bound may carry 1e-9 from low-byte constant replacement, so a
// padded half or full turn exceeds the exact angle by more than EPS_INLINE_WITNESS.
const EPS_ANGULAR_LIMITS: f64 = 4.0e-9;

enum Token {
    Value(f64),
    Repeat(usize),
}

fn constant(selector: u8) -> Option<f64> {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    match selector {
        0x04 => Some(f64::from_bits(0x3fef_ffff_ffff_ffff)),
        0x0b => Some(0.06),
        0x0d => Some(0.25),
        0x0e => Some(0.5),
        0x0f => Some(1.0),
        0x10 => Some(-1.0),
        0x11 => Some(PI),
        0x12 => Some(FRAC_PI_2),
        0x13 => Some(TAU),
        0x14 => Some(3.0 * FRAC_PI_2),
        0x15 => Some(-PI),
        0x16 => Some(-FRAC_PI_2),
        0x18 => Some(0.0),
        _ => None,
    }
}

fn replacement_constant(selector: u8) -> Option<f64> {
    if selector == 0x0c {
        return Some(0.1);
    }
    constant(selector)
}

fn token(view: &mut View<'_>) -> Option<Token> {
    let head = view.u8()?;
    let value = match head {
        0x00..=0x02 => {
            let mut raw = replacement_constant(view.u8()?)?.to_be_bytes();
            let low = usize::from(head).checked_add(1)?;
            raw.get_mut(8usize.checked_sub(low)?..)?
                .copy_from_slice(view.take(low)?);
            scalar::be_f64(raw)
        }
        0xe4..=0xe7 => {
            let at = view.read_len().checked_sub(1)?;
            let (count, end) = psb::repeat_run(view.window(), at, |data, offset| {
                let count = usize::from(*data.get(offset)?);
                (1..=0x7f)
                    .contains(&count)
                    .then_some((count, offset.checked_add(1)?))
            })?;
            view.seek(view.start().checked_add(end)?)?;
            return Some(Token::Repeat(count));
        }
        0xeb => {
            let [a, b, c, d] = view.array::<4>()?;
            scalar::be_f64([a, b, c, d, 0, 0, 0, 0])
        }
        0xee => return None,
        0x19..=0x4a if scalar::grouped_ieee_variant(head)?.1 == 3 => {
            return None;
        }
        _ => match constant(head) {
            Some(value) => value,
            None => crate::scalar::frame_scalar(head, view)?,
        },
    };
    value.is_finite().then_some(Token::Value(value))
}

fn run<const N: usize>(view: &mut View<'_>) -> Option<[f64; N]> {
    let mut values = [0.0; N];
    let mut filled = 0usize;
    let mut cursor = view.read_len();
    scalar::fill_scalar_runs(&mut values, &mut filled, &mut cursor, N, |at, previous| {
        view.seek(at)?;
        let (value, count) = match token(view)? {
            Token::Value(value) => (value, 1),
            Token::Repeat(count) => (previous?, count),
        };
        Some((value, count, view.read_len()))
    })?;
    Some(values)
}

fn skip_reference(body: &[u8], view: &mut View<'_>) -> Option<()> {
    let at = view.read_len();
    if body.get(at) == Some(&ENTITY_REF) {
        let (_, end) = psb::reference_id(body, at.checked_add(1)?).ok()?;
        view.seek(end)?;
    }
    Some(())
}

#[derive(Clone, Copy)]
struct Envelope {
    angular: [f64; 2],
    axial: [f64; 2],
    corners: [[f64; 3]; 2],
}

impl Envelope {
    fn new([u0, v0, u1, v1]: [f64; 4], [x0, y0, z0, x1, y1, z1]: [f64; 6]) -> Self {
        Self {
            angular: [u0, u1],
            axial: [v0, v1],
            corners: [[x0, y0, z0], [x1, y1, z1]],
        }
    }

    fn read(body: &[u8], view: &mut View<'_>) -> Option<Self> {
        let [u0, v0, u1, v1, x0, y0, z0, x1, y1, z1] = run::<10>(view)?;
        skip_reference(body, view)?;
        Some(Self::new([u0, v0, u1, v1], [x0, y0, z0, x1, y1, z1]))
    }

    fn cylinder(&self, slots: [f64; 12], radius: f64) -> Option<PositionalCylinderFrame> {
        let (reference, axis) = scalar::rotation_plane_axes(&slots)?;
        let [.., x, y, z] = slots;
        let [lower, upper] = self.axial;
        let mut frame =
            PositionalCylinderFrame::new([x, y, z], axis, reference, radius, Some(upper - lower))?;
        self.agrees(frame).then_some(())?;
        frame.parameter_bounds = Some([self.angular, self.axial]);
        Some(frame)
    }

    fn agrees(&self, frame: PositionalCylinderFrame) -> bool {
        let [lower, upper] = self.angular;
        let span = upper - lower;
        if span <= 0.0 || span > std::f64::consts::TAU + EPS_ANGULAR_LIMITS {
            return false;
        }
        let [first, second] = self.corners;
        if first == second {
            return (span - std::f64::consts::PI).abs() <= EPS_ANGULAR_LIMITS;
        }
        let origin = frame.frame().origin();
        let radius = frame.radius().get();
        let tolerance = EPS_INLINE_WITNESS
            * [origin, first, second]
                .into_iter()
                .flatten()
                .chain(self.axial)
                .map(f64::abs)
                .fold(radius.max(1.0), f64::max);
        frame
            .patch_box_intervals([self.angular, self.axial], self.corners)
            .is_some_and(|axes| {
                axes.into_iter().all(|[stored, computed]| {
                    (stored[0] - computed[0]).abs() <= tolerance
                        && (stored[1] - computed[1]).abs() <= tolerance
                })
            })
    }
}

fn positional(body: &[u8]) -> Option<(PositionalCylinderFrame, usize)> {
    let mut view = View::over_retained(body);
    let envelope = Envelope::read(body, &mut view)?;
    (view.u8()? == COMPOUND_CLOSE).then_some(())?;
    let slots = run::<12>(&mut view)?;
    let [radius] = run::<1>(&mut view)?;
    if body.get(view.read_len()) == Some(&FRAME_END) {
        view.skip(1)?;
        skip_reference(body, &mut view)?;
    }
    Some((envelope.cylinder(slots, radius)?, view.read_len()))
}

#[cfg(test)]
fn row_frame(body: &[u8]) -> Option<PositionalCylinderFrame> {
    let (frame, end) = positional(body)?;
    (end == body.len()).then_some(frame)
}

pub(in crate::surface) fn layout(
    bytes: &[u8],
) -> Option<(PositionalCylinderFrame, InlineSurfaceBody)> {
    let (frame, close) = positional(bytes)?;
    (bytes.get(close) == Some(&COMPOUND_CLOSE)).then_some(())?;
    Some((
        frame,
        InlineSurfaceBody {
            terminal_close: Some(close),
            type26_minor_radius: InlineType26MinorRadius::Absent,
            withheld_cone_origin_start: None,
            ruled: None,
            rotation_frame: true,
            matrix_frame: false,
            carrier: Some(InlineSurfaceCarrier::Cylinder {
                frame,
                split_bounds: None,
            }),
            rotation_cylinder: false,
        },
    ))
}

fn frame_field(body: &[u8]) -> Option<([f64; 12], usize)> {
    let mut view = View::over_retained(body);
    (view.array::<3>()? == LOCAL_SYSTEM_PREFIX).then_some(())?;
    let slots = run::<12>(&mut view)?;
    Some((slots, view.read_len()))
}

pub(in crate::surface) fn frame_field_len(body: &[u8]) -> Option<usize> {
    frame_field(body).map(|(_, end)| end)
}

/// The length of an envelope that a `srf_prim_ptr(cylinder)` record follows.
pub(in crate::surface) fn envelope_len_before_prototype(bytes: &[u8]) -> Option<usize> {
    let mut view = View::over_retained(bytes);
    Envelope::read(bytes, &mut view)?;
    let end = view.read_len();
    super::super::starts_with_cylinder_prototype(bytes, end).then_some(end)
}

/// The length of the scalar of a named `radius` field that ends at its record
/// close.
pub(in crate::surface) fn radius_field_len(field: &[u8]) -> Option<usize> {
    let mut view = View::over_retained(field);
    run::<1>(&mut view)?;
    let end = view.read_len();
    matches!(
        field.get(end..),
        Some([] | [FRAME_END, ..] | [0xf1, ENTITY_REF, ..])
    )
    .then_some(end)
}

fn prototype_fields(prototype: &SurfacePrototypeRecord) -> Option<([f64; 12], f64)> {
    let local_system = &prototype.field("local_sys")?.body;
    let (slots, end) = frame_field(local_system)?;
    matches!(local_system.get(end..), Some([] | [FRAME_END])).then_some(())?;
    let stored = &prototype.field("radius")?.body;
    let mut view = View::over_retained(stored);
    let [radius] = run::<1>(&mut view)?;
    match stored.get(view.read_len()..)? {
        [] | [FRAME_END] => Some((slots, radius)),
        tail @ [0xf1, ENTITY_REF, ..] => {
            let (reference, end) = psb::reference_id(tail, 2).ok()?;
            (reference != 0 && matches!(tail.get(end..), Some([] | [COMPOUND_CLOSE | FRAME_END])))
                .then_some((slots, radius))
        }
        _ => None,
    }
}

pub(crate) fn point_outline(body: &[u8]) -> bool {
    let mut view = View::over_retained(body);
    Envelope::read(body, &mut view).is_some_and(|envelope| {
        let [first, second] = envelope.corners;
        let [lower, upper] = envelope.angular;
        first == second && (upper - lower - std::f64::consts::PI).abs() <= EPS_ANGULAR_LIMITS
    })
}

pub(super) fn prototype_frame(
    parameter: &SurfaceParameterRecord,
    prototype: &SurfacePrototypeRecord,
) -> Option<PositionalCylinderFrame> {
    let mut view = View::over_retained(&parameter.body);
    let envelope = Envelope::read(&parameter.body, &mut view)?;
    (view.read_len() == parameter.body.len()).then_some(())?;
    let (slots, radius) = prototype_fields(prototype)?;
    envelope.cylinder(slots, radius)
}

fn named_slots<const N: usize>(row: &[u8], label: &[u8]) -> Option<[f64; N]> {
    let start = cadmpeg_core::bytes::find_from(row, label, 0)?.checked_add(label.len())?;
    cadmpeg_core::bytes::find_from(row, label, start)
        .is_none()
        .then_some(())?;
    let mut view = View::over_retained(row);
    view.seek(start)?;
    let [open, dimensions, count] = view.array::<3>()?;
    (open == SCALAR_BODY && usize::from(dimensions).checked_mul(usize::from(count))? == N)
        .then_some(())?;
    let slots = run::<N>(&mut view)?;
    (view.u8()? == NAMED_RECORD).then_some(slots)
}

pub(crate) fn named_row_frame(
    row: &[u8],
    prototype: &SurfacePrototypeRecord,
) -> Option<(PositionalCylinderFrame, bool)> {
    let limits = named_slots::<4>(row, b"\xe0\x02envlp\0")?;
    let outline = named_slots::<6>(row, b"\xe0\x02outline\0")?;
    let (slots, radius) = prototype_fields(prototype)?;
    let envelope = Envelope::new(limits, outline);
    let [first, second] = envelope.corners;
    Some((envelope.cylinder(slots, radius)?, first == second))
}

#[cfg(test)]
mod tests;

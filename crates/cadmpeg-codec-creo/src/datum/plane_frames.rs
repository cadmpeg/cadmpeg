// SPDX-License-Identifier: Apache-2.0
//! Complete stored plane envelopes and frames in construction geometry.

use crate::surface::fillet::{read_scalars_with, ScalarLane};
use crate::surface::{PositionalFrame, SurfaceKind, SurfaceRow};
use crate::{psb, vecmath};

const EPS_FRAME: f64 = 1.0e-9;
const EPS_OUTLINE: f64 = 1.0e-9;

#[derive(Debug, Clone)]
pub(crate) struct StoredPlane {
    pub(crate) row: SurfaceRow,
    pub(crate) frame: PositionalFrame,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    Array,
    Envelope,
    Frame,
    FrameOutline,
    FrameDefinition,
}

fn matrix(values: [f64; 12]) -> Option<PositionalFrame> {
    let [ux, vx, nx, uy, vy, ny, uz, vz, nz, origin @ ..] = values;
    let (first, second, normal) = ([ux, uy, uz], [vx, vy, vz], [nx, ny, nz]);
    ([first, second, normal]
        .into_iter()
        .all(|axis| (vecmath::dot(axis, axis) - 1.0).abs() <= EPS_FRAME)
        && vecmath::cross(first, second)
            .into_iter()
            .zip(normal)
            .all(|(turned, stored)| (turned - stored).abs() <= EPS_FRAME))
    .then_some(())?;
    PositionalFrame::new(origin, normal, first)
}

pub(crate) fn definition_agrees(frame: PositionalFrame, values: [f64; 12]) -> bool {
    let [_, _, normal, origin] = vecmath::local_system_lanes(values);
    let Some(normal) = vecmath::normalize(normal) else {
        return false;
    };
    let delta = std::array::from_fn(|i| origin[i] - frame.origin()[i]);
    let scale = origin
        .into_iter()
        .chain(frame.origin())
        .map(f64::abs)
        .fold(1.0, f64::max);
    vecmath::dot(normal, frame.axis()).abs() >= 1.0 - EPS_FRAME
        && vecmath::dot(delta, frame.axis()).abs() <= EPS_OUTLINE * scale
}

fn check_outline(
    envelope: [f64; 10],
    frame: PositionalFrame,
    allow_off_plane_point: bool,
) -> Result<(), Refusal> {
    let [u0, v0, u1, v1, x0, y0, z0, x1, y1, z1] = envelope;
    let (a, b) = ([x0, y0, z0], [x1, y1, z1]);
    let origin = frame.origin();
    let scale = envelope
        .into_iter()
        .chain(origin)
        .map(f64::abs)
        .fold(1.0, f64::max);
    let close = |a: f64, b: f64| (a - b).abs() <= EPS_OUTLINE * scale;
    if a == b
        && !allow_off_plane_point
        && ![a, b].into_iter().all(|p| {
            let delta = std::array::from_fn(|i| p[i] - origin[i]);
            close(vecmath::dot(delta, frame.axis()), 0.0)
        })
    {
        return Err(Refusal::FrameOutline);
    }
    if a != b {
        if u0 >= u1 || v0 >= v1 {
            return Err(Refusal::Envelope);
        }
        let u = frame.ref_direction();
        let v: [f64; 3] = cadmpeg_ir::math::Vector3::from(frame.axis())
            .cross(cadmpeg_ir::math::Vector3::from(u))
            .into();
        let corners = [[u0, v0], [u0, v1], [u1, v0], [u1, v1]]
            .map(|[s, t]| std::array::from_fn::<_, 3, _>(|i| origin[i] + s * u[i] + t * v[i]));
        if !(0..3).all(|i| {
            close(
                corners.iter().map(|p| p[i]).fold(f64::INFINITY, f64::min),
                a[i].min(b[i]),
            ) && close(
                corners
                    .iter()
                    .map(|p| p[i])
                    .fold(f64::NEG_INFINITY, f64::max),
                a[i].max(b[i]),
            )
        }) {
            return Err(Refusal::FrameOutline);
        }
    }
    Ok(())
}

pub(crate) fn positional(body: &[u8]) -> Result<([f64; 10], PositionalFrame), Refusal> {
    positional_with(body, false)
}

fn positional_with(
    body: &[u8],
    allow_off_plane_point: bool,
) -> Result<([f64; 10], PositionalFrame), Refusal> {
    let (values, end) =
        read_scalars_with(body, 0, 10, ScalarLane::SurfaceRow).ok_or(Refusal::Envelope)?;
    let envelope = values.try_into().map_err(|_| Refusal::Envelope)?;
    let end = skip_ref(body, end).ok_or(Refusal::Frame)?;
    if body.get(end) != Some(&psb::token::COMPOUND_CLOSE) {
        return Err(Refusal::Frame);
    }
    let start = end.checked_add(1).ok_or(Refusal::Frame)?;
    let (values, end) =
        read_scalars_with(body, start, 12, ScalarLane::SurfaceRow).ok_or(Refusal::Frame)?;
    let frame = matrix(values.try_into().map_err(|_| Refusal::Frame)?).ok_or(Refusal::Frame)?;
    let end = if body.get(end) == Some(&0xe1) {
        end.checked_add(1).ok_or(Refusal::Frame)?
    } else {
        end
    };
    let end = skip_ref(body, end).ok_or(Refusal::Frame)?;
    if body.get(end) != Some(&psb::token::COMPOUND_CLOSE) {
        return Err(Refusal::Frame);
    }
    check_outline(envelope, frame, allow_off_plane_point)?;
    Ok((envelope, frame))
}

pub(crate) fn named(body: &[u8], start: usize) -> Result<([f64; 10], PositionalFrame), Refusal> {
    named_with(body, start, false)
}

fn named_with(
    body: &[u8],
    start: usize,
    allow_off_plane_point: bool,
) -> Result<([f64; 10], PositionalFrame), Refusal> {
    let (mut values, end) =
        read_scalars_with(body, start, 4, ScalarLane::SurfaceRow).ok_or(Refusal::Envelope)?;
    let outline = b"\xe0\x02outline\0\xf9\x02\x03";
    if !body
        .get(end..)
        .is_some_and(|tail| tail.starts_with(outline))
    {
        return Err(Refusal::Envelope);
    }
    let start = end.checked_add(outline.len()).ok_or(Refusal::Envelope)?;
    let (corners, end) =
        read_scalars_with(body, start, 6, ScalarLane::SurfaceRow).ok_or(Refusal::Envelope)?;
    values.extend(corners);
    let envelope = values.try_into().map_err(|_| Refusal::Envelope)?;
    let next = b"\xe0\x00srf_prim_ptr(plane)\0\xe3\xe0\x02local_sys\0\xf9\x04\x03";
    if !body.get(end..).is_some_and(|tail| tail.starts_with(next)) {
        return Err(Refusal::Frame);
    }
    let start = end.checked_add(next.len()).ok_or(Refusal::Frame)?;
    let (values, end) =
        read_scalars_with(body, start, 12, ScalarLane::SurfaceRow).ok_or(Refusal::Frame)?;
    if !body
        .get(end..)
        .is_some_and(|tail| tail.starts_with(b"\xe0\x00frst_cntr_ptr\0"))
    {
        return Err(Refusal::Frame);
    }
    let frame = matrix(values.try_into().map_err(|_| Refusal::Frame)?).ok_or(Refusal::Frame)?;
    check_outline(envelope, frame, allow_off_plane_point)?;
    Ok((envelope, frame))
}

fn skip_ref(body: &[u8], offset: usize) -> Option<usize> {
    if body.get(offset) == Some(&psb::token::ENTITY_REF) {
        psb::packed_compact_int(body, offset.checked_add(1)?).map(|(_, end)| end)
    } else {
        Some(offset)
    }
}

pub(crate) fn scan(
    payload: &[u8],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Vec<StoredPlane> {
    let rows = crate::surface::rows(payload);
    let counted = crate::surface::counted_row_bounds(payload);
    let mut result = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        if row.kind != SurfaceKind::Plane || row.id == 0 {
            continue;
        }
        let Some((_, end)) = counted.iter().find(|(counted, _)| counted == row) else {
            note(losses, row.id, row.offset, Refusal::Array);
            continue;
        };
        let end = index
            .checked_add(1)
            .and_then(|next| rows.get(next))
            .map_or(*end, |next| (*end).min(next.offset));
        let reading =
            if let Some(start) = crate::surface::row_prefix::positional_body_start(payload, row) {
                payload
                    .get(start..end)
                    .ok_or(Refusal::Envelope)
                    .and_then(|body| positional_with(body, true))
            } else {
                let Some(body) = payload.get(row.offset..end) else {
                    note(losses, row.id, row.offset, Refusal::Envelope);
                    continue;
                };
                let label = b"\xe0\x02envlp\0\xf9\x02\x02";
                cadmpeg_core::bytes::find_from(body, label, 0)
                    .and_then(|at| at.checked_add(label.len()))
                    .ok_or(Refusal::Envelope)
                    .and_then(|start| named_with(body, start, true))
            };
        match reading {
            Ok((_, frame)) => result.push(StoredPlane {
                row: row.clone(),
                frame,
            }),
            Err(reason) => note(losses, row.id, row.offset, reason),
        }
    }
    result
}

pub(crate) fn note(
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    id: u32,
    offset: usize,
    reason: Refusal,
) {
    losses.push(
        crate::loss::CreoLossCode::ConstructionPlaneUnread.note(format!(
            "plane {id} at byte {offset}: {}",
            match reason {
                Refusal::Array => "stored surface array is incomplete",
                Refusal::Envelope => "stored envelope is incomplete or has invalid bounds",
                Refusal::Frame => "stored local frame is incomplete or invalid",
                Refusal::FrameOutline => "stored local frame and stored outline disagree",
                Refusal::FrameDefinition =>
                    "stored local frame and stored definition local_sys disagree",
            }
        )),
    );
}

#[cfg(test)]
mod tests;

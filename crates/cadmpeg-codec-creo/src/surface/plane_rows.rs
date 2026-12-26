// SPDX-License-Identifier: Apache-2.0
//! Envelope and rotation fields owned by one positional plane row.

use super::{BoundaryType, SurfaceRow};
use crate::{psb, scalar};
use cadmpeg_core::decode::View;
use cadmpeg_ir::units::FiniteVector;

const NAMED_FRAME: &[u8] = b"\xe0\x00srf_prim_ptr(plane)\0\xe3\xe0\x02local_sys\0\xf9\x04\x03";

#[derive(Debug, PartialEq)]
pub(super) struct PlaneRow<'a> {
    pub(super) envelope: [f64; 10],
    pub(super) tokens: [&'a [u8]; 10],
    pub(super) envelope_body: &'a [u8],
    pub(super) frame: FiniteVector<12>,
    pub(super) frame_body: &'a [u8],
    pub(super) slots_body: &'a [u8],
    pub(super) frame_start: usize,
    pub(super) frame_close: usize,
    pub(super) compound_closed: bool,
    pub(super) point_box: bool,
}

pub(super) fn read_row<'a>(
    payload: &'a [u8],
    row: &SurfaceRow,
    start: usize,
    end: usize,
) -> Option<PlaneRow<'a>> {
    read_body(payload.get(start..end)?).filter(|plane| {
        !plane.point_box
            || matches!(
                row.boundary_type,
                BoundaryType::Code06 | BoundaryType::CodeF6
            )
    })
}

pub(super) fn read_body(body: &[u8]) -> Option<PlaneRow<'_>> {
    let (envelope, tokens, scalar_end) = slots::<10>(body, 0)?;
    let envelope_end = if body.get(scalar_end) == Some(&psb::token::ENTITY_REF) {
        let (id, end) = psb::reference_id(body, scalar_end.checked_add(1)?).ok()?;
        (id != 0).then_some(())?;
        end
    } else {
        scalar_end
    };
    let compound_closed = body.get(envelope_end) == Some(&psb::token::COMPOUND_CLOSE);
    let frame_start = if compound_closed {
        envelope_end.checked_add(1)?
    } else {
        body.get(envelope_end..)?
            .starts_with(NAMED_FRAME)
            .then_some(())?;
        envelope_end.checked_add(NAMED_FRAME.len())?
    };
    let (values, _, frame_end) = slots::<12>(body, frame_start)?;
    let frame_close = if compound_closed {
        positional_close(body, frame_end)?
    } else {
        let [0xf1, psb::token::ENTITY_REF, ..] = body.get(frame_end..)? else {
            return None;
        };
        reference_close(body, frame_end.checked_add(2)?)?;
        frame_end
    };
    scalar::rotation_plane_axes(&values)?;
    let frame = FiniteVector::new(values)?;
    let point_box = !scalar::sheet_frames::plane_reproduces_envelope(&frame, &envelope);
    if point_box && envelope.get(4..7)? != envelope.get(7..10)? {
        return None;
    }
    Some(PlaneRow {
        envelope,
        tokens,
        envelope_body: body.get(..envelope_end)?,
        frame,
        frame_body: body.get(frame_start..frame_close)?,
        slots_body: body.get(frame_start..frame_end)?,
        frame_start,
        frame_close,
        compound_closed,
        point_box,
    })
}

fn reference_close(body: &[u8], start: usize) -> Option<usize> {
    let (id, end) = psb::reference_id(body, start).ok()?;
    (id != 0 && body.get(end) == Some(&psb::token::COMPOUND_CLOSE)).then_some(end)
}

fn positional_close(body: &[u8], end: usize) -> Option<usize> {
    match body.get(end..)? {
        [psb::token::COMPOUND_CLOSE, ..] => Some(end),
        [0xe1, psb::token::COMPOUND_CLOSE, ..] => end.checked_add(1),
        [0xe1, 0xe1, psb::token::COMPOUND_CLOSE | psb::token::NAMED_RECORD, ..] => {
            end.checked_add(2)
        }
        [0xe1, psb::token::ENTITY_REF, ..] => reference_close(body, end.checked_add(2)?),
        _ => None,
    }
}

type SlotRun<'a, const N: usize> = ([f64; N], [&'a [u8]; N], usize);

fn slots<const N: usize>(body: &[u8], start: usize) -> Option<SlotRun<'_, N>> {
    let mut view = View::over_retained(body);
    view.seek(start)?;
    let mut values = [0.0; N];
    let mut tokens: [&[u8]; N] = [&[]; N];
    let mut slot = 0usize;
    let mut previous = None;
    while slot < N {
        let start = view.position();
        let (value, count) = run(body, &mut view, previous)?;
        (value.is_finite() && count != 0).then_some(())?;
        let next = slot.checked_add(count)?;
        values.get_mut(slot..next)?.fill(value);
        tokens
            .get_mut(slot..next)?
            .fill(body.get(start..view.position())?);
        previous = Some(value);
        slot = next;
    }
    Some((values, tokens, view.position()))
}

fn run(body: &[u8], view: &mut View<'_>, previous: Option<f64>) -> Option<(f64, usize)> {
    let head = view.u8()?;
    if let Some(value) = super::plane_envelope_constant(head).or(match head {
        0x0f => Some(1.0),
        0x10 => Some(-1.0),
        0x18 => Some(0.0),
        _ => None,
    }) {
        return Some((value, 1));
    }
    let value = match head {
        0x19..=0x4a => lattice(head, view)?,
        0xe4..=0xe6 => return Some((previous?, usize::from(head.checked_sub(0xe3)?))),
        0xe7 => {
            let (count, end) = psb::reference_id(body, view.position()).ok()?;
            view.seek(end)?;
            return Some((previous?, usize::try_from(count).ok()?));
        }
        _ => leading_bytes(&scalar::dict_head(head)?.to_be_bytes(), view.take(6)?)?,
    };
    Some((value, 1))
}

fn lattice(head: u8, view: &mut View<'_>) -> Option<f64> {
    let (rank, first) = match head {
        0x19..=0x31 => (head.checked_sub(0x19)?, 0x3cu8),
        0x32..=0x4a => (head.checked_sub(0x32)?, 0xbcu8),
        _ => return None,
    };
    let lead = [first.checked_add(rank / 5)?];
    match rank % 5 {
        0 => leading_bytes(&lead, view.take(7)?),
        1 => {
            let [second, fill] = view.array()?;
            leading_bytes(&lead, &[second, fill, fill, fill, fill, fill, fill])
        }
        2 => leading_bytes(&lead, view.take(2)?),
        3 => leading_bytes(&lead, view.take(3)?),
        _ => leading_bytes(&lead, view.take(6)?),
    }
}

fn leading_bytes(lead: &[u8], tail: &[u8]) -> Option<f64> {
    let mut image = [0; 8];
    let (head, rest) = image.split_at_mut_checked(lead.len())?;
    head.copy_from_slice(lead);
    rest.get_mut(..tail.len())?.copy_from_slice(tail);
    View::f64_be_at(&image, 0)
}

#[cfg(test)]
mod tests;

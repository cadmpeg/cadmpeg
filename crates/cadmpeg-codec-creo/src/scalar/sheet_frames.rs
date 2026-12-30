// SPDX-License-Identifier: Apache-2.0
//! Complete angular-stream rotations for planar wall charts.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{
    complete_frame_origins, fill_scalar_runs, rotation_plane_axes, sweep, ScalarCache,
    EPS_SUPPORT_FRAME_AGREEMENT,
};
use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::FiniteVector;

struct DirectionSlots {
    values: [f64; 12],
    cursor: usize,
    sign_groups: [Option<usize>; 9],
    group_count: usize,
}

impl DirectionSlots {
    fn for_each_rotation(&self, mut visit: impl FnMut([f64; 12]) -> bool) -> Option<()> {
        let count = 1usize.checked_shl(u32::try_from(self.group_count).ok()?)?;
        for mask in 0usize..count {
            let mut candidate = self.values;
            for (index, group) in self.sign_groups.iter().enumerate() {
                if let Some(group) = group {
                    let bit = 1_usize.checked_shl(u32::try_from(*group).ok()?)?;
                    if mask & bit != 0 {
                        candidate[index] = -candidate[index];
                    }
                }
            }
            if rotation_plane_axes(&candidate).is_some() && !visit(candidate) {
                break;
            }
        }
        Some(())
    }
}

fn direction_slots(body: &[u8], cache: &ScalarCache) -> Option<DirectionSlots> {
    let mut values = [0.0; 12];
    let mut cursor = 0;
    let mut slot = 0usize;
    let mut explicit_direction = false;
    let mut sign_groups = [None; 9];
    let mut group_count = 0usize;
    let mut view = View::over_retained(body);
    while slot < 9 {
        view.seek(cursor)?;
        let tag = view.u8()?;
        let (value, count, end) = sweep::run(
            body,
            cursor,
            slot.checked_sub(1).map(|index| values[index]),
            cache,
        )?;
        let next = slot.checked_add(count)?;
        (next <= 9).then_some(())?;
        let group = if tag == 0x41 {
            let group = group_count;
            group_count = group_count.checked_add(1)?;
            Some(group)
        } else if matches!(tag, 0xe4..=0xe6) {
            slot.checked_sub(1)
                .and_then(|previous| sign_groups[previous])
        } else {
            None
        };
        sign_groups.get_mut(slot..next)?.fill(group);
        values.get_mut(slot..next)?.fill(value);
        explicit_direction |= matches!(tag, 0x00 | 0x19..=0xdf);
        cursor = end;
        slot = next;
    }
    explicit_direction.then_some(())?;
    Some(DirectionSlots {
        values,
        cursor,
        sign_groups,
        group_count,
    })
}

fn directions(
    body: &[u8],
    cache: &ScalarCache,
    require_axis_column: bool,
) -> Option<([f64; 12], usize)> {
    let slots = direction_slots(body, cache)?;
    let axis_column = |values: &[f64; 12]| {
        [[0_usize, 3, 6], [1, 4, 7], [2, 5, 8]]
            .into_iter()
            .any(|column_indices| {
                [0_usize, 2].into_iter().any(|axis| {
                    column_indices
                        .into_iter()
                        .enumerate()
                        .all(|(row, slot_index)| {
                            let value = values[slot_index].abs();
                            (value - if row == axis { 1.0 } else { 0.0 }).abs()
                                <= EPS_SUPPORT_FRAME_AGREEMENT
                        })
                })
            })
    };
    let mut valid = None;
    let mut ambiguous = false;
    slots.for_each_rotation(|candidate| {
        if require_axis_column && !axis_column(&candidate) {
            return true;
        }
        if valid.is_some() && !require_axis_column {
            ambiguous = true;
            return false;
        }
        if valid.is_none_or(|previous: [f64; 12]| {
            // The base `41` reading is negative; when several sign
            // assignments are right-handed, keep the one closest to the
            // positive `3f` reading.
            candidate.iter().sum::<f64>() > previous.iter().sum::<f64>()
        }) {
            valid = Some(candidate);
        }
        true
    })?;
    if ambiguous {
        return None;
    }
    let values = valid?;
    (!require_axis_column || axis_column(&values)).then_some(())?;
    rotation_plane_axes(&values)?;
    Some((values, slots.cursor))
}

fn origins(
    body: &[u8],
    cache: &ScalarCache,
    values: [f64; 12],
    cursor: usize,
) -> Option<(FiniteVector<12>, usize)> {
    complete_frame_origins(values, 9, cursor, |cursor, previous| {
        sweep::run(body, cursor, previous, cache)
    })
}

pub(crate) fn plane_prefix(body: &[u8], cache: &ScalarCache) -> Option<(FiniteVector<12>, usize)> {
    let (values, cursor) = directions(body, cache, true)?;
    origins(body, cache, values, cursor)
}

/// Every right-handed twelve-slot rotation the angular-stream sign groups admit,
/// with the offset after its origin slots.
pub(crate) fn plane_rotation_candidates(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<(Vec<FiniteVector<12>>, usize)> {
    let slots = direction_slots(body, cache)?;
    let mut frames = Vec::new();
    let mut end = None;
    slots.for_each_rotation(|candidate| {
        if let Some((frame, frame_end)) = origins(body, cache, candidate, slots.cursor) {
            end = Some(frame_end);
            frames.push(frame);
        }
        true
    })?;
    Some((frames, end?))
}

pub(crate) fn plane(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<Result<FiniteVector<12>, &'static str>> {
    let (values, cursor) = directions(body, cache, true)?;
    let complete = origins(body, cache, values, cursor)
        .filter(|(_, end)| *end == body.len())
        .map(|(slots, _)| slots);
    Some(complete.ok_or("angular plane rotation requires exactly twelve finite slots and complete field consumption"))
}

pub(crate) enum EnvelopeRotation {
    Unique(FiniteVector<12>),
    Ambiguous,
}

pub(crate) fn plane_with_envelope(
    body: &[u8],
    cache: &ScalarCache,
    envelope: &[f64; 10],
) -> Option<EnvelopeRotation> {
    let slots = direction_slots(body, cache)?;
    let mut selected: Option<FiniteVector<12>> = None;
    let mut ambiguous = false;
    slots.for_each_rotation(|candidate| {
        let Some((candidate, end)) = origins(body, cache, candidate, slots.cursor) else {
            return true;
        };
        if end != body.len() || !plane_reproduces_envelope(&candidate, envelope) {
            return true;
        }
        if let Some(previous) = selected {
            if previous.get() != candidate.get() {
                ambiguous = true;
                return false;
            }
        } else {
            selected = Some(candidate);
        }
        true
    })?;
    if ambiguous {
        return Some(EnvelopeRotation::Ambiguous);
    }
    selected.map(EnvelopeRotation::Unique)
}

pub(crate) fn envelope(body: &[u8], cache: &ScalarCache) -> Option<[f64; 10]> {
    let mut values = [0.0; 10];
    let mut cursor = 0;
    let mut slot = 0usize;
    fill_scalar_runs(
        &mut values,
        &mut slot,
        &mut cursor,
        10,
        |cursor, previous| sweep::run(body, cursor, previous, cache),
    )?;
    let tail = body.get(cursor..)?;
    (tail.is_empty() || crate::psb::is_entity_reference(tail)).then_some(())?;
    values
        .iter()
        .all(|value| value.is_finite())
        .then_some(values)
}

pub(crate) fn chart_reproduces_envelope(
    envelope: &[f64; 10],
    origin: [f64; 3],
    first: [f64; 3],
    second: [f64; 3],
) -> bool {
    let [u0, v0, u1, v1, min_x, min_y, min_z, max_x, max_y, max_z] = *envelope;
    let corner = |u: f64, v: f64| -> [f64; 3] {
        std::array::from_fn(|axis| origin[axis] + u * first[axis] + v * second[axis])
    };
    let corners = [
        corner(u0, v0),
        corner(u0, v1),
        corner(u1, v0),
        corner(u1, v1),
    ];
    [
        (0_usize, min_x, max_x),
        (1, min_y, max_y),
        (2, min_z, max_z),
    ]
    .into_iter()
    .all(|(axis, stored_low, stored_high)| {
        let low = corners
            .iter()
            .map(|point| point[axis])
            .fold(f64::INFINITY, f64::min);
        let high = corners
            .iter()
            .map(|point| point[axis])
            .fold(f64::NEG_INFINITY, f64::max);
        [(low, stored_low), (high, stored_high)]
            .into_iter()
            .all(|(chart, stored)| {
                (chart - stored).abs() <= EPS_SUPPORT_FRAME_AGREEMENT * stored.abs().max(1.0)
            })
    })
}

pub(crate) fn plane_reproduces_envelope(slots: &FiniteVector<12>, envelope: &[f64; 10]) -> bool {
    let m = slots.as_raw();
    chart_reproduces_envelope(
        envelope,
        [m[9], m[10], m[11]],
        [m[0], m[3], m[6]],
        [m[1], m[4], m[7]],
    )
}

pub(crate) fn pcurve(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<Result<super::PcurveScalarFrame, &'static str>> {
    let mut frame = super::PcurveScalarFrame {
        values: [0.0; 8],
        tokens: [None; 8],
        token_count: 0,
    };
    let mut slot = 0usize;
    let mut cursor = 0;
    let mut extended_literal = false;
    let mut full_width = false;
    while slot < frame.values.len() {
        let start = cursor;
        let mut view = View::over_retained(body);
        view.seek(start)?;
        if view.take(super::HELD_PCURVE_OPEN.len()) == Some(super::HELD_PCURVE_OPEN) {
            return None;
        }
        view.seek(start)?;
        let tag = view.u8()?;
        full_width |= tag == 0x41;
        extended_literal |= match tag {
            0x1a => true,
            0x00 => view.u8() == Some(0x04),
            _ => false,
        };
        let (value, count, end) = sweep::run(
            body,
            cursor,
            slot.checked_sub(1).map(|index| frame.values[index]),
            cache,
        )?;
        let next = slot.checked_add(count)?;
        frame.values.get_mut(slot..next)?.fill(value);
        *frame.tokens.get_mut(frame.token_count)? = Some(super::StatefulScalarToken {
            value,
            offset: start,
            end,
            repeat: count,
        });
        frame.token_count = frame.token_count.checked_add(1)?;
        slot = next;
        cursor = end;
    }
    (extended_literal && cursor == body.len()).then_some(())?;
    Some(if full_width {
        Err("full-width subunit literal has unresolved signed ownership in the angular endpoint body")
    } else {
        Ok(frame)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_rejects_ambiguous_sign_assignments() {
        let mut body = vec![0x41];
        body.extend_from_slice(&1.0_f64.to_be_bytes()[1..]);
        body.extend_from_slice(&[0x18, 0x18, 0x18, 0x41]);
        body.extend_from_slice(&1.0_f64.to_be_bytes()[1..]);
        body.extend_from_slice(&[0x18, 0x18, 0x18, 0x0f, 0x18, 0x18, 0x18]);
        let symmetric = [-1.0, -1.0, 1.0, 1.0, -1.0, -1.0, 0.0, 1.0, 1.0, 0.0];
        assert!(matches!(
            plane_with_envelope(&body, &ScalarCache::default(), &symmetric),
            Some(EnvelopeRotation::Ambiguous)
        ));
        let asymmetric = [0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0];
        assert!(matches!(
            plane_with_envelope(&body, &ScalarCache::default(), &asymmetric),
            Some(EnvelopeRotation::Unique(_))
        ));
    }
}

// SPDX-License-Identifier: Apache-2.0
//! Complete angular-stream rotations for planar wall charts.

use super::{rotation_plane_axes, sweep, ScalarCache, EPS_SUPPORT_FRAME_AGREEMENT};
use cadmpeg_core::decode::View;
use cadmpeg_ir::units::FiniteVector;

struct DirectionSlots {
    values: [f64; 12],
    cursor: usize,
    sign_groups: [Option<usize>; 9],
    group_count: usize,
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
            group_count += 1;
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
    let DirectionSlots {
        mut values,
        cursor,
        sign_groups,
        group_count,
    } = direction_slots(body, cache)?;
    let axis_column = |values: &[f64; 12]| {
        (0..3).any(|column| {
            [0usize, 2].into_iter().any(|axis| {
                (0..3).all(|row| {
                    let value = values[row * 3 + column].abs();
                    (value - if row == axis { 1.0 } else { 0.0 }).abs()
                        <= EPS_SUPPORT_FRAME_AGREEMENT
                })
            })
        })
    };
    let mut valid = None;
    for mask in 0usize..(1usize.checked_shl(u32::try_from(group_count).ok()?)?) {
        let mut candidate = values;
        for (index, group) in sign_groups.iter().enumerate() {
            if group.is_some_and(|group| mask & (1 << group) != 0) {
                candidate[index] = -candidate[index];
            }
        }
        if rotation_plane_axes(&candidate).is_none() {
            continue;
        }
        if require_axis_column && !axis_column(&candidate) {
            continue;
        }
        if valid.is_some() && !require_axis_column {
            return None;
        }
        if valid.is_none_or(|previous: [f64; 12]| {
            // The base `41` reading is negative; when several sign
            // assignments are right-handed, keep the one closest to the
            // positive `3f` reading.
            candidate.iter().sum::<f64>() > previous.iter().sum::<f64>()
        }) {
            valid = Some(candidate);
        }
    }
    values = valid?;
    (!require_axis_column || axis_column(&values)).then_some(())?;
    rotation_plane_axes(&values)?;
    Some((values, cursor))
}

fn origins(
    body: &[u8],
    cache: &ScalarCache,
    mut values: [f64; 12],
    mut cursor: usize,
) -> Option<(FiniteVector<12>, usize)> {
    let mut slot = 9usize;
    while slot < values.len() {
        let (value, count, end) = sweep::run(body, cursor, Some(values[slot - 1]), cache)?;
        let next = slot.checked_add(count)?;
        values.get_mut(slot..next)?.fill(value);
        cursor = end;
        slot = next;
    }
    Some((FiniteVector::new(values)?, cursor))
}

pub(crate) fn plane_prefix(body: &[u8], cache: &ScalarCache) -> Option<(FiniteVector<12>, usize)> {
    let (values, cursor) = directions(body, cache, true)?;
    origins(body, cache, values, cursor)
}

#[cfg(test)]
pub(crate) fn plane_prefix_with_envelope(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<(FiniteVector<12>, usize)> {
    let (values, cursor) = directions(body, cache, false)?;
    origins(body, cache, values, cursor)
}

/// Every right-handed twelve-slot rotation the angular-stream sign groups admit,
/// with the offset after its origin slots.
pub(crate) fn plane_rotation_candidates(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<(Vec<FiniteVector<12>>, usize)> {
    let DirectionSlots {
        values,
        cursor,
        sign_groups,
        group_count,
    } = direction_slots(body, cache)?;
    let mut frames = Vec::new();
    let mut end = None;
    for mask in 0usize..(1usize.checked_shl(u32::try_from(group_count).ok()?)?) {
        let mut candidate = values;
        for (index, group) in sign_groups.iter().enumerate() {
            if group.is_some_and(|group| mask & (1 << group) != 0) {
                candidate[index] = -candidate[index];
            }
        }
        if rotation_plane_axes(&candidate).is_none() {
            continue;
        }
        let (frame, frame_end) = origins(body, cache, candidate, cursor)?;
        end = Some(frame_end);
        frames.push(frame);
    }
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
    let DirectionSlots {
        values,
        cursor,
        sign_groups,
        group_count,
    } = direction_slots(body, cache)?;
    let mut selected: Option<FiniteVector<12>> = None;
    for mask in 0usize..(1usize.checked_shl(u32::try_from(group_count).ok()?)?) {
        let mut candidate = values;
        for (index, group) in sign_groups.iter().enumerate() {
            if group.is_some_and(|group| mask & (1 << group) != 0) {
                candidate[index] = -candidate[index];
            }
        }
        if rotation_plane_axes(&candidate).is_none() {
            continue;
        }
        let (candidate, end) = origins(body, cache, candidate, cursor)?;
        (end == body.len()).then_some(())?;
        if !plane_reproduces_envelope(&candidate, envelope) {
            continue;
        }
        if let Some(previous) = selected {
            if previous.get() != candidate.get() {
                return Some(EnvelopeRotation::Ambiguous);
            }
        } else {
            selected = Some(candidate);
        }
    }
    selected.map(EnvelopeRotation::Unique)
}

/// The ten angular-stream scalars that open a plane envelope: the parameter
/// rectangle `u0, v0, u1, v1`, then the XYZ minima and the XYZ maxima.
pub(crate) fn envelope(body: &[u8], cache: &ScalarCache) -> Option<[f64; 10]> {
    let mut values = [0.0; 10];
    let mut cursor = 0;
    let mut slot = 0usize;
    while slot < values.len() {
        let (value, count, end) = sweep::run(
            body,
            cursor,
            slot.checked_sub(1).map(|index| values[index]),
            cache,
        )?;
        let next = slot.checked_add(count)?;
        values.get_mut(slot..next)?.fill(value);
        cursor = end;
        slot = next;
    }
    let tail = body.get(cursor..)?;
    if !tail.is_empty() {
        (tail.first() == Some(&crate::psb::token::ENTITY_REF)).then_some(())?;
        let (_, end) = crate::psb::reference_id(tail, 1).ok()?;
        (end == tail.len()).then_some(())?;
    }
    values
        .iter()
        .all(|value| value.is_finite())
        .then_some(values)
}

/// Whether the parameter rectangle of a plane envelope, mapped through the
/// chart `origin + u * first + v * second`, has exactly the XYZ minima and
/// maxima the envelope stores.
pub(crate) fn chart_reproduces_envelope(
    envelope: &[f64; 10],
    origin: [f64; 3],
    first: [f64; 3],
    second: [f64; 3],
) -> bool {
    let [u0, v0, u1, v1, ..] = *envelope;
    let corner = |u: f64, v: f64| -> [f64; 3] {
        std::array::from_fn(|axis| origin[axis] + u * first[axis] + v * second[axis])
    };
    let corners = [
        corner(u0, v0),
        corner(u0, v1),
        corner(u1, v0),
        corner(u1, v1),
    ];
    (0..3).all(|axis| {
        let low = corners
            .iter()
            .map(|point| point[axis])
            .fold(f64::INFINITY, f64::min);
        let high = corners
            .iter()
            .map(|point| point[axis])
            .fold(f64::NEG_INFINITY, f64::max);
        [(low, envelope[4 + axis]), (high, envelope[7 + axis])]
            .into_iter()
            .all(|(chart, stored)| {
                (chart - stored).abs() <= EPS_SUPPORT_FRAME_AGREEMENT * stored.abs().max(1.0)
            })
    })
}

/// Whether a complete angular-stream rotation (nine row-major direction slots,
/// three origin slots) has a chart whose columns reproduce the envelope.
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
        frame.token_count += 1;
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
    fn envelope_frame_resolves_a_signed_rotation_literal() {
        let positive = 0.6_f64.to_be_bytes();
        let negative = (-0.8_f64).to_be_bytes();
        let mut body = vec![0x6e];
        body.extend_from_slice(&positive[2..]);
        body.extend_from_slice(&[0x18, 0x45]);
        body.extend_from_slice(&negative[1..7]);
        body.extend_from_slice(&[0xe4, 0x18, 0x41]);
        body.extend_from_slice(&positive[1..]);
        body.extend_from_slice(&[0x18, 0x0f, 0x18, 0x18, 0x18, 0x18]);
        let (frame, end) =
            plane_prefix_with_envelope(&body, &ScalarCache::default()).expect("rotation framing");
        assert_eq!(end, body.len());
        let (_, normal) = rotation_plane_axes(frame.as_raw()).expect("right-handed rotation");
        assert!((normal[0] + 0.8).abs() < 1.0e-9);
        assert!((normal[1] + 0.6).abs() < 1.0e-9);
        assert!(normal[2].abs() < 1.0e-9);
    }

    #[test]
    fn axis_column_rotation_prefers_the_positive_right_handed_assignment() {
        let mut body = Vec::new();
        for _ in 0..2 {
            body.push(0x41);
            body.extend_from_slice(&1.0_f64.to_be_bytes()[1..]);
            body.extend_from_slice(&[0x18, 0x18, 0x18]);
        }
        body.extend_from_slice(&[0x0f, 0x18, 0x18, 0x18]);
        let (frame, end) =
            plane_prefix(&body, &ScalarCache::default()).expect("axis-column rotation");
        assert_eq!(end, body.len());
        assert_eq!(
            frame.get(),
            [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]
        );
    }

    #[test]
    fn envelope_admits_an_angular_rotation_with_full_width_28_directions() {
        fn scalar(bytes: &mut Vec<u8>, value: f64) {
            if value == 0.0 {
                bytes.push(0x18);
                return;
            }
            if value == 1.0 {
                bytes.push(0x0f);
                return;
            }
            if value == -1.0 {
                bytes.push(0x10);
                return;
            }
            let raw = value.to_be_bytes();
            match raw[0] {
                0x3f => bytes.push(0x28),
                0xbf => bytes.push(0x41),
                0x40 => bytes.push(0x2d),
                _ => panic!("test scalar {value} has no compact form"),
            }
            bytes.extend_from_slice(&raw[1..]);
        }
        let mut body = Vec::new();
        for value in [0.8, -0.6, 0.0, 0.6, 0.8, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0] {
            scalar(&mut body, value);
        }
        let mut envelope = Vec::new();
        for value in [-1.0, -1.0, 1.0, 1.0, -1.4, -1.4, 0.0, 1.4, 1.4, 0.0] {
            scalar(&mut envelope, value);
        }
        let envelope = super::envelope(&envelope, &ScalarCache::default()).expect("envelope");
        let Some(EnvelopeRotation::Unique(frame)) =
            plane_with_envelope(&body, &ScalarCache::default(), &envelope)
        else {
            panic!("rotation with 28 direction literals must be admitted");
        };
        let (_, normal) = rotation_plane_axes(frame.as_raw()).expect("right-handed rotation");
        assert!((normal[0]).abs() < 1.0e-12);
        assert!((normal[1]).abs() < 1.0e-12);
        assert!((normal[2] - 1.0).abs() < 1.0e-12);
    }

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

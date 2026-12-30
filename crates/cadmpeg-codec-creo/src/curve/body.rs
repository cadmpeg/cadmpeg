// SPDX-License-Identifier: Apache-2.0
//! Complete parameter frames owned by curve rows.

use crate::scalar::{self, PcurveScalarFrame, ScalarCache};

pub(crate) fn endpoint_prefix(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<(PcurveScalarFrame, usize)> {
    let (mut frame, end) = scalar::decode_pcurve_scalar_frame_prefix(body, cache)?;
    correct_quarter(body, &mut frame)?;
    Some((frame, end))
}

fn correct_quarter(body: &[u8], frame: &mut PcurveScalarFrame) -> Option<()> {
    let mut slot = 0usize;
    let mut previous = None;
    for token in frame.tokens.iter_mut().flatten() {
        let value = match body.get(token.offset)? {
            0x0d => scalar::named_constant(0x0d)?,
            0xe4..=0xe7 => previous?,
            _ => token.value,
        };
        token.value = value;
        let next = slot.checked_add(token.repeat)?;
        frame.values.get_mut(slot..next)?.fill(value);
        slot = next;
        previous = Some(value);
    }
    Some(())
}

pub(super) fn endpoint(body: &[u8], cache: &ScalarCache) -> Option<PcurveScalarFrame> {
    scalar::decode_pcurve_scalar_frame(body, cache)
        .and_then(|mut frame| {
            correct_quarter(body, &mut frame)?;
            Some(frame)
        })
        .or_else(|| {
            let mut frame = scalar::sheet_frames::pcurve(body, cache).and_then(Result::ok)?;
            correct_quarter(body, &mut frame)?;
            Some(frame)
        })
}

pub(super) fn complete_samples(body: &[u8], cache: &ScalarCache) -> bool {
    if endpoint(body, cache).is_some() {
        return true;
    }
    [
        super::TwoChartScalarMode::Angular,
        super::TwoChartScalarMode::Legacy,
    ]
    .into_iter()
    .any(|mode| {
        let mut cursor = 0;
        let mut slots = 0usize;
        let mut previous = None;
        while cursor < body.len() {
            let Some((value, repeat, end)) =
                super::two_chart_scalar_run(body, cursor, slots, previous, cache, mode)
            else {
                return false;
            };
            if repeat == 0 || end <= cursor || end > body.len() {
                return false;
            }
            let Some(next) = slots.checked_add(repeat) else {
                return false;
            };
            slots = next;
            previous = Some(value);
            cursor = end;
        }
        slots >= 8 && slots.is_multiple_of(4)
    })
}

#[cfg(test)]
mod tests;

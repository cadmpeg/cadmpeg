// SPDX-License-Identifier: Apache-2.0
//! Sampled minima of a parameter objective over selected knot spans.

use cadmpeg_ir::math::minimum::{narrowed, Minimum};

use super::{f64_from_index, INVERSE_SAMPLE_COUNT, NEAREST_REFINEMENTS};

/// [`super::sampled_parameter_minima`] over the knot spans `keep_span` admits, by
/// span index. A span it refuses is not sampled and states no candidate.
pub(super) fn sampled_parameter_minima_in<F, K>(
    knots: &[f64],
    domain: [f64; 2],
    mut objective: F,
    mut keep_span: K,
) -> Result<Option<Vec<(f64, f64)>>, cadmpeg_core::CodecError>
where
    F: FnMut(f64) -> Result<Option<f64>, cadmpeg_core::CodecError>,
    K: FnMut(usize) -> bool,
{
    let mut candidates = Vec::new();
    for (span_index, span) in knots
        .windows(2)
        .enumerate()
        .filter(|(_, span)| span[0] < span[1])
    {
        if !keep_span(span_index) {
            continue;
        }
        let start = span[0].max(domain[0]);
        let end = span[1].min(domain[1]);
        if start >= end {
            continue;
        }
        let mut samples = Vec::new();
        for index in 0..=INVERSE_SAMPLE_COUNT {
            let (Some(position), Some(span_count)) =
                (f64_from_index(index), f64_from_index(INVERSE_SAMPLE_COUNT))
            else {
                return Ok(None);
            };
            let Some(parameter) = cadmpeg_ir::math::interpolate(start, end, position / span_count)
            else {
                return Ok(None);
            };
            let parameter = parameter.get();
            let Some(distance) = objective(parameter)? else {
                return Ok(None);
            };
            samples.push((parameter, distance));
        }
        candidates.extend(samples.iter().copied());
        for index in 1..INVERSE_SAMPLE_COUNT {
            if samples[index].1 <= samples[index - 1].1 && samples[index].1 <= samples[index + 1].1
            {
                let (parameter, value) = samples[index];
                let found = narrowed(
                    [samples[index - 1].0, samples[index + 1].0],
                    Minimum { parameter, value },
                    NEAREST_REFINEMENTS,
                    f64::NEG_INFINITY,
                    |parameter| objective(parameter).map_err(Some)?.ok_or(None),
                );
                match found {
                    Ok(found) => candidates.push((found.parameter, found.value)),
                    Err(None) => return Ok(None),
                    Err(Some(error)) => return Err(error),
                }
            }
        }
    }
    Ok(Some(candidates))
}

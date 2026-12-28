// SPDX-License-Identifier: Apache-2.0
//! Sampled minima of a parameter objective over selected knot spans.

use cadmpeg_ir::numeric::minimum::{narrowed, Minimum};

use super::{f64_from_index, INVERSE_SAMPLE_COUNT, NEAREST_REFINEMENTS};

/// The parameter and value of each sample of the kept knot spans, and of the
/// refined minimum about each lowest one. `objective` is a squared distance. An
/// end of a span that lies within `settled` is a minimum as it stands.
pub(super) fn sampled_parameter_minima<F, K>(
    knots: &[f64],
    domain: [f64; 2],
    settled: f64,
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
            let Some(parameter) =
                cadmpeg_ir::scalar::interpolate(start, end, position / span_count)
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
        for (index, &(parameter, value)) in samples.iter().enumerate() {
            let [before, after] = [
                index - usize::from(index > 0),
                (index + 1).min(INVERSE_SAMPLE_COUNT),
            ];
            if before + 1 == after && value <= settled * settled {
                continue;
            }
            if value <= samples[before].1 && value <= samples[after].1 {
                let found = narrowed(
                    [samples[before].0, samples[after].0],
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

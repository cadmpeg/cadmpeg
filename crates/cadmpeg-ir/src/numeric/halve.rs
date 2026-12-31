// SPDX-License-Identifier: Apache-2.0
//! Adaptive span halving of a sampled curve polyline.

/// A pending parameter span between `start` and `end`.
#[derive(Debug, Clone, Copy)]
pub struct Span<P> {
    /// Start parameter.
    pub start: f64,
    /// Value at `start`.
    pub from: P,
    /// End parameter.
    pub end: f64,
    /// Value at `end`.
    pub to: P,
    /// Current subdivision depth.
    pub depth: u32,
}

/// Decision for one pending span.
pub enum Step<P> {
    /// Split the span at `middle_t` with value `middle`.
    Split {
        /// Parameter between `start` and `end`.
        middle_t: f64,
        /// Value at `middle_t`.
        middle: P,
    },
    /// Accept the span as a chord segment.
    Accept,
}

/// Refines each span `(parameters[i], points[i])..=(parameters[i+1], points[i+1])`
/// in order by pushing split sub-spans onto a stack.
///
/// The callback receives the current [`Span`] and `total`, the number of output
/// vertices currently committed plus pending right ends and remaining unstarted
/// spans (excluding the span being tested's potential new midpoint).
///
/// # Errors
///
/// Returns the first error produced by `step`.
pub fn halve_spans<P: Copy, E>(
    parameters: &[f64],
    points: &[P],
    mut step: impl FnMut(&Span<P>, usize) -> Result<Step<P>, E>,
) -> Result<(Vec<f64>, Vec<P>), E> {
    let mut out_params: Vec<f64> = parameters.first().copied().into_iter().collect();
    let mut out_points: Vec<P> = points.first().copied().into_iter().collect();
    let mut pending = Vec::new();
    let spans = parameters.windows(2).zip(points.windows(2));
    let count = spans.len();
    for (index, (range, ends)) in spans.enumerate() {
        let Some(remaining) = count.checked_sub(index).and_then(|n| n.checked_sub(1)) else {
            break;
        };
        pending.push(Span {
            start: range[0],
            from: ends[0],
            end: range[1],
            to: ends[1],
            depth: 0,
        });
        while let Some(span) = pending.pop() {
            let Some(total) = out_points
                .len()
                .checked_add(pending.len())
                .and_then(|n| n.checked_add(remaining))
                .and_then(|n| n.checked_add(1))
            else {
                break;
            };
            match step(&span, total)? {
                Step::Split { middle_t, middle } => {
                    let Some(depth) = span.depth.checked_add(1) else {
                        out_params.push(span.end);
                        out_points.push(span.to);
                        continue;
                    };
                    pending.push(Span {
                        start: middle_t,
                        from: middle,
                        end: span.end,
                        to: span.to,
                        depth,
                    });
                    pending.push(Span {
                        start: span.start,
                        from: span.from,
                        end: middle_t,
                        to: middle,
                        depth,
                    });
                }
                Step::Accept => {
                    out_params.push(span.end);
                    out_points.push(span.to);
                }
            }
        }
    }
    Ok((out_params, out_points))
}

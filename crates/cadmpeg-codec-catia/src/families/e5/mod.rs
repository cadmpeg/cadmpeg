//! `e5` family record decoders.

mod conics;

use cadmpeg_core::decode::{index_from_u32, u64_from_index, View};
use cadmpeg_ir::scalar::FiniteReal;
pub(super) mod decode;
pub(crate) mod early_form;
pub(crate) mod graph;
pub(crate) mod limit_program;
mod parameters;
pub(in crate::families) mod records;
mod ruled;
mod select;
pub(crate) mod support;
mod sweeps;

fn finite_f64_le(view: &mut View<'_>) -> Option<FiniteReal> {
    FiniteReal::new(view.f64_le()?)
}

/// Read `count` values of `stride` stored bytes each.
fn read_lane<'a, T>(
    view: &mut View<'a>,
    count: usize,
    stride: usize,
    read: impl Fn(&mut View<'a>) -> Option<T>,
) -> Option<Vec<T>> {
    view.counted(u64_from_index(count), stride)?;
    let mut values = Vec::new();

    for _ in 0..count {
        values.push(read(view)?);
    }
    Some(values)
}

/// Repeat strictly increasing knots by multiplicity. Returns the flat knot
/// vector with its control count when `degree` admits that count and `admits`
/// accepts the flat knot count and control count.
fn expand_knots<T: Copy + PartialOrd>(
    degree: u32,
    knots: &[T],
    multiplicities: &[u32],
    admits: impl Fn(usize, usize) -> bool,
) -> Option<(Vec<T>, usize)> {
    if knots.len() != multiplicities.len()
        || knots.windows(2).any(|pair| pair[0] >= pair[1])
        || multiplicities.contains(&0)
    {
        return None;
    }

    let total = multiplicities
        .iter()
        .try_fold(0usize, |total, &multiplicity| {
            total.checked_add(index_from_u32(multiplicity))
        })?;
    let (degree, control_count) = usize::try_from(degree)
        .ok()
        .and_then(|degree| Some((degree, total.checked_sub(degree.checked_add(1)?)?)))?;
    if control_count <= degree || !admits(total, control_count) {
        return None;
    }

    let mut expanded = Vec::new();

    for (knot, multiplicity) in knots.iter().zip(multiplicities) {
        expanded.extend(std::iter::repeat_with(|| *knot).take(index_from_u32(*multiplicity)));
    }
    (expanded.len() == total).then_some((expanded, control_count))
}

#[cfg(test)]
mod tests;

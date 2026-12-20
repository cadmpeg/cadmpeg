// SPDX-License-Identifier: Apache-2.0
//! Written XT cone half-angle fields.
//!
//! A CONE record states the sine and cosine of its half-angle, and the reader
//! takes the half-angle as the arctangent of their rounded quotient. A common
//! factor of the two fields keeps the angle, and the rounding of the quotient
//! changes with that factor. The search here scales the direct sine and
//! cosine by factors near one and steps the scaled sine by one unit in the
//! last place on each side. The first pair that reads back to the source
//! half-angle exactly is written. A half-angle with no exact pair takes the
//! pair that reads back nearest to it.

/// The scaled cosines searched on each side of the direct cosine.
// resource-cap: MAX_SCALED_PAIRS = N
const MAX_SCALED_PAIRS: u64 = 32;

/// The units in the last place between two scaled cosines. The value is
/// prime, so the quotient rounding of successive pairs does not repeat, and
/// the largest factor departs from one by less than `1e-10`.
const COSINE_SPREAD_ULPS: u64 = 7_919;

/// The sine and cosine fields that the reader maps back to `half_angle`.
#[must_use]
pub(super) fn cone_half_angle_fields(half_angle: f64) -> [f64; 2] {
    let (direct_sine, direct_cosine) = half_angle.sin_cos();
    let error = |pair: [f64; 2]| {
        crate::geometry::cone_half_angle(pair[0], pair[1])
            .map_or(f64::INFINITY, |read| (read.get() - half_angle).abs())
    };
    let mut best = [direct_sine, direct_cosine];
    let mut best_error = error(best);
    let bits = direct_cosine.to_bits();
    let offsets = (1..=MAX_SCALED_PAIRS).flat_map(|step| {
        let offset = step * COSINE_SPREAD_ULPS;
        [bits.checked_add(offset), bits.checked_sub(offset)]
    });
    for cosine in std::iter::once(Some(bits))
        .chain(offsets)
        .flatten()
        .map(f64::from_bits)
    {
        let sine = direct_sine * (cosine / direct_cosine);
        for candidate in [sine, sine.next_up(), sine.next_down()].map(|sine| [sine, cosine]) {
            if best_error == 0.0 {
                return best;
            }
            let candidate_error = error(candidate);
            if candidate_error < best_error {
                best = candidate;
                best_error = candidate_error;
            }
        }
    }
    best
}

#[cfg(test)]
mod tests;

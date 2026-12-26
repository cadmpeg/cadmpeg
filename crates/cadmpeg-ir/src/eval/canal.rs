// SPDX-License-Identifier: Apache-2.0
//! The inverse of a surface that a circle arc sweeps along a spine, such as
//! the surface of a rolling-ball blend.
//!
//! The first parameter runs along the spine. The second is 0 at the start of
//! the arc and 1 at its end.

use super::foot::nearest_starts;
use crate::math::period::nearest_turn;
use std::f64::consts::TAU;

/// Places of a grid from which a search starts, the nearest first. The nearest
/// place of a coarse grid can lie on another fold of the surface.
const GRID_STARTS: usize = 4;

/// The section parameter at `angle` from the start of an arc that turns by
/// `sweep`, on the turn nearest to the parameter `near`.
#[must_use]
pub fn section_turn(angle: f64, sweep: f64, near: f64) -> f64 {
    nearest_turn(angle, near * sweep, TAU) / sweep
}

/// The first parameters that `admit` gives for a start: `seed`, then the place
/// in the section of the nearest spine point, then the nearest places of a
/// `grid` with their distances.
///
/// # Errors
///
/// Returns the first error of a closure.
pub fn canal_parameters<G: IntoIterator<Item = (f64, [f64; 2])>, E>(
    seed: Option<[f64; 2]>,
    section: impl FnOnce() -> Result<Option<[f64; 2]>, E>,
    grid: impl FnOnce() -> Result<G, E>,
    mut admit: impl FnMut([f64; 2]) -> Result<Option<[f64; 2]>, E>,
) -> Result<Option<[f64; 2]>, E> {
    if let Some(found) = seed.map(&mut admit).transpose()?.flatten() {
        return Ok(Some(found));
    }
    if let Some(found) = section()?.map(&mut admit).transpose()?.flatten() {
        return Ok(Some(found));
    }
    for start in nearest_starts(grid()?, GRID_STARTS) {
        if let Some(found) = admit(start)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::convert::Infallible;

    #[test]
    fn a_section_turn_is_the_one_nearest_to_the_arc() {
        let sweep = 3.0;
        for (angle, parameter) in [(1.5, 0.5), (-0.6, -0.2), (3.3 - TAU, 1.1)] {
            for sign in [1.0, -1.0] {
                let found = section_turn(sign * angle, sign * sweep, 0.5);
                assert!((found - parameter).abs() < 1.0e-12, "{found}");
            }
        }
    }

    #[test]
    fn a_search_leaves_the_fold_of_the_nearest_grid_place() {
        let grid = [(3.0, [3.0, 0.0]), (1.0, [1.0, 0.0]), (2.0, [2.0, 0.0])];
        let found = canal_parameters(
            Some([9.0, 0.0]),
            || Ok::<_, Infallible>(Some([8.0, 0.0])),
            || Ok(grid),
            |start| Ok((start[0] < 3.0 && start[0] > 1.0).then_some(start)),
        );
        assert_eq!(found, Ok(Some([2.0, 0.0])));
    }
}

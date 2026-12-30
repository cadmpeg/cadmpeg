// SPDX-License-Identifier: Apache-2.0
//! The border curves of a NURBS surface.

use super::{KnotVector, NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface};
use super::{SurfaceParameterAxis, SurfaceParameterAxis::U};

impl NurbsSurface {
    /// The border of the surface where the parameter `fixed` has its lowest
    /// value, or its highest where `upper`: the outer pole row with the degree,
    /// knots and periodic flag of the other parameter.
    ///
    /// `None` where that row is not on the surface: the axis is periodic, or
    /// its knots do not repeat degree + 1 times at that end.
    #[must_use]
    pub fn clamped_border(&self, fixed: SurfaceParameterAxis, upper: bool) -> Option<NurbsCurve> {
        fn outer<P: Copy>(rows: &[Vec<P>], fixed: SurfaceParameterAxis, upper: bool) -> Vec<P> {
            let end = |lane: &[P]| {
                if upper {
                    lane.last().copied()
                } else {
                    lane.first().copied()
                }
            };
            if fixed == U {
                let row = if upper { rows.last() } else { rows.first() };
                row.cloned().unwrap_or_default()
            } else {
                rows.iter().filter_map(|row| end(row)).collect()
            }
        }

        let u = (self.u_degree(), self.u_knots(), self.u_periodic());
        let v = (self.v_degree(), self.v_knots(), self.v_periodic());
        let ((fixed_degree, fixed_knots, closed), (degree, knots, periodic)) =
            if fixed == U { (u, v) } else { (v, u) };
        if closed || !clamped(fixed_knots, fixed_degree, upper)? {
            return None;
        }
        let poles = match self.pole_grid() {
            NurbsPoleGrid::Polynomial { rows } => NurbsPoles3::Polynomial {
                points: outer(rows, fixed, upper),
            },
            NurbsPoleGrid::Rational { rows } => NurbsPoles3::Rational {
                points: outer(rows, fixed, upper),
            },
        };
        NurbsCurve::new(degree, knots.clone(), poles, periodic).ok()
    }
}

/// Whether the first knot, or the last where `upper`, repeats degree + 1 times.
fn clamped(knots: &KnotVector, degree: u32, upper: bool) -> Option<bool> {
    let repeats = usize::try_from(degree).ok()?.checked_add(1)?;
    let end = if upper {
        knots.get(knots.len().checked_sub(repeats)?..)?
    } else {
        knots.get(..repeats)?
    };
    Some(end.first() == end.last())
}

#[cfg(test)]
mod tests;

// SPDX-License-Identifier: Apache-2.0
//! Splines whose stated active range leaves their knot domain.
//!
//! The first and the last knot span each state one polynomial, which has a
//! value past the end of the knot domain. Its blossom gives the poles that
//! state the same polynomial over a knot domain that reaches the active range.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::index_from_u32;
use cadmpeg_ir::geometry::nurbs::homogeneous::HomogeneousSpline;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::math::Point3;

type HomogeneousPole = [f64; 4];

/// The active range lies so far from the knot domain that the end spans say
/// nothing about it.
pub(super) struct RangeOutsideDomain;

/// `curve` over the union of its knot domain and `range`. `None` where the
/// knot domain holds `range`.
pub(super) fn extended_curve(
    curve: &NurbsCurve,
    range: [f64; 2],
) -> Result<Option<NurbsCurve>, RangeOutsideDomain> {
    let degree = index_from_u32(curve.degree());
    if !leaves_domain(degree, curve.knots(), range)? {
        return Ok(None);
    }
    let rational = curve.weights().is_some();
    let mut knots = curve.knots().to_vec();
    let mut lanes = vec![HomogeneousSpline::from(curve).poles().to_vec()];
    let extent = PoleExtent::of(&lanes);
    extend_lanes(degree, &mut knots, &mut lanes, range)?;
    extent.admit(&mut lanes, rational)?;
    lanes
        .pop()
        .and_then(|poles| {
            HomogeneousSpline::new(curve.degree(), knots, poles, rational)
                .and_then(HomogeneousSpline::into_curve)
                .ok()
        })
        .map(Some)
        .ok_or(RangeOutsideDomain)
}

/// `surface` over the union of its knot domain and `ranges`, which are for `u`
/// and `v`. `None` where the knot domain holds both. The error names the axis.
pub(super) fn extended_surface(
    surface: &NurbsSurface,
    [u_range, v_range]: [[f64; 2]; 2],
) -> Result<Option<NurbsSurface>, &'static str> {
    let on_axis = |axis| move |RangeOutsideDomain| axis;
    let u_degree = index_from_u32(surface.u_degree());
    let v_degree = index_from_u32(surface.v_degree());
    let leaves_u = leaves_domain(u_degree, surface.u_knots(), u_range).map_err(on_axis("u"))?;
    let leaves_v = leaves_domain(v_degree, surface.v_knots(), v_range).map_err(on_axis("v"))?;
    if !leaves_u && !leaves_v {
        return Ok(None);
    }
    let weights = surface.weights();
    let rational = weights.is_some();
    let rows = surface
        .control_grid()
        .into_iter()
        .enumerate()
        .map(|(u, row)| {
            row.into_iter()
                .enumerate()
                .map(|(v, point)| {
                    let point = point.get();
                    let weight = weights.as_ref().map_or(1.0, |weights| weights[u][v].get());
                    [point.x * weight, point.y * weight, point.z * weight, weight]
                })
                .collect()
        })
        .collect::<Vec<Vec<HomogeneousPole>>>();
    let extent = PoleExtent::of(&rows);
    let mut u_knots = surface.u_knots().to_vec();
    let mut v_knots = surface.v_knots().to_vec();
    let mut columns = transposed(&rows);
    extend_lanes(u_degree, &mut u_knots, &mut columns, u_range).map_err(on_axis("u"))?;
    extent.admit(&mut columns, rational).map_err(on_axis("u"))?;
    let mut rows = transposed(&columns);
    extend_lanes(v_degree, &mut v_knots, &mut rows, v_range).map_err(on_axis("v"))?;
    extent.admit(&mut rows, rational).map_err(on_axis("v"))?;
    let points = rows
        .iter()
        .map(|row| row.iter().copied().map(projected).collect())
        .collect::<Vec<Vec<_>>>();
    let weights = rational.then(|| {
        rows.iter()
            .map(|row| row.iter().map(|pole| pole[3]).collect())
            .collect()
    });
    NurbsPoleGrid::from_lanes(points, weights)
        .and_then(|poles| {
            NurbsSurface::new(
                NurbsSurfaceAxis::new(surface.u_degree(), u_knots, surface.u_periodic()),
                NurbsSurfaceAxis::new(surface.v_degree(), v_knots, surface.v_periodic()),
                poles,
                surface.normal_reversed(),
            )
        })
        .map(Some)
        .map_err(|_| if leaves_u { "u" } else { "v" })
}

/// Whether `range` leaves the knot domain. A range that does not meet the
/// domain is an error.
fn leaves_domain(
    degree: usize,
    knots: &[f64],
    [start, end]: [f64; 2],
) -> Result<bool, RangeOutsideDomain> {
    let last_index = knots
        .len()
        .checked_sub(degree)
        .and_then(|value| value.checked_sub(1))
        .ok_or(RangeOutsideDomain)?;
    let first = *knots.get(degree).ok_or(RangeOutsideDomain)?;
    let last = *knots.get(last_index).ok_or(RangeOutsideDomain)?;
    if start >= last || end <= first {
        return Err(RangeOutsideDomain);
    }
    Ok(start < first || end > last)
}

fn projected([x, y, z, weight]: HomogeneousPole) -> Point3 {
    Point3::new(x / weight, y / weight, z / weight)
}

/// The box of the stated poles, grown on each side by its diagonal. An
/// extension that keeps its poles here is no longer than the spline.
struct PoleExtent {
    low: [f64; 3],
    high: [f64; 3],
}

impl PoleExtent {
    fn of(lanes: &[Vec<HomogeneousPole>]) -> Self {
        let mut low = [f64::INFINITY; 3];
        let mut high = [f64::NEG_INFINITY; 3];
        for pole in lanes.iter().flatten().copied().map(projected) {
            for (axis, value) in [pole.x, pole.y, pole.z].into_iter().enumerate() {
                low[axis] = low[axis].min(value);
                high[axis] = high[axis].max(value);
            }
        }
        let diagonal =
            Point3::new(low[0], low[1], low[2]).distance(Point3::new(high[0], high[1], high[2]));
        Self {
            low: low.map(|value| value - diagonal),
            high: high.map(|value| value + diagonal),
        }
    }

    /// Refuses a weight that is not positive and a pole outside the extent, and
    /// removes the roundoff from the weights of a polynomial.
    fn admit(
        &self,
        lanes: &mut [Vec<HomogeneousPole>],
        rational: bool,
    ) -> Result<(), RangeOutsideDomain> {
        for pole in lanes.iter_mut().flatten() {
            if !rational {
                pole[3] = 1.0;
            }
            let point = projected(*pole);
            let inside = [point.x, point.y, point.z]
                .into_iter()
                .enumerate()
                .all(|(axis, value)| (self.low[axis]..=self.high[axis]).contains(&value));
            if !(pole[3] > 0.0 && inside) {
                return Err(RangeOutsideDomain);
            }
        }
        Ok(())
    }
}

fn transposed(rows: &[Vec<HomogeneousPole>]) -> Vec<Vec<HomogeneousPole>> {
    let width = rows.first().map_or(0, Vec::len);
    (0..width)
        .map(|column| rows.iter().map(|row| row[column]).collect())
        .collect()
}

fn extend_lanes(
    degree: usize,
    knots: &mut [f64],
    lanes: &mut [Vec<HomogeneousPole>],
    range: [f64; 2],
) -> Result<(), RangeOutsideDomain> {
    extend_start(degree, knots, lanes, range[0])?;
    reflect(knots, lanes);
    extend_start(degree, knots, lanes, -range[1])?;
    reflect(knots, lanes);
    Ok(())
}

fn reflect(knots: &mut [f64], lanes: &mut [Vec<HomogeneousPole>]) {
    knots.reverse();
    for knot in knots {
        *knot = -*knot;
    }
    for lane in lanes {
        lane.reverse();
    }
}

fn extend_start(
    degree: usize,
    knots: &mut [f64],
    lanes: &mut [Vec<HomogeneousPole>],
    start: f64,
) -> Result<(), RangeOutsideDomain> {
    if start >= *knots.get(degree).ok_or(RangeOutsideDomain)? {
        return Ok(());
    }
    let stated_end = degree.checked_mul(2).ok_or(RangeOutsideDomain)?;
    let stated = knots.get(..=stated_end).ok_or(RangeOutsideDomain)?.to_vec();
    knots
        .get_mut(..=degree)
        .ok_or(RangeOutsideDomain)?
        .fill(start);
    for lane in lanes {
        let span = lane.get(..=degree).ok_or(RangeOutsideDomain)?.to_vec();
        for (index, pole) in lane.iter_mut().enumerate().take(degree) {
            let arg_start = index.checked_add(1).ok_or(RangeOutsideDomain)?;
            let arg_end = index.checked_add(degree).ok_or(RangeOutsideDomain)?;
            let arguments = knots.get(arg_start..=arg_end).ok_or(RangeOutsideDomain)?;
            *pole = blossom(&stated, &span, arguments)?;
        }
    }
    Ok(())
}

/// The blossom of the polynomial of the first knot span at `arguments`, one
/// for each degree.
fn blossom(
    knots: &[f64],
    poles: &[HomogeneousPole],
    arguments: &[f64],
) -> Result<HomogeneousPole, RangeOutsideDomain> {
    let degree = arguments.len();
    let mut poles = poles.to_vec();
    for (level, argument) in arguments.iter().enumerate() {
        let start = level.checked_add(1).ok_or(RangeOutsideDomain)?;
        for index in (start..=degree).rev() {
            let low = *knots.get(index).ok_or(RangeOutsideDomain)?;
            let high_index = index
                .checked_add(degree)
                .and_then(|value| value.checked_sub(level))
                .ok_or(RangeOutsideDomain)?;
            let high = *knots.get(high_index).ok_or(RangeOutsideDomain)?;
            let fraction = (argument - low) / (high - low);
            let prev_index = index.checked_sub(1).ok_or(RangeOutsideDomain)?;
            let prev = *poles.get(prev_index).ok_or(RangeOutsideDomain)?;
            let curr = *poles.get(index).ok_or(RangeOutsideDomain)?;
            let slot = poles.get_mut(index).ok_or(RangeOutsideDomain)?;
            *slot =
                std::array::from_fn(|lane| (1.0 - fraction) * prev[lane] + fraction * curr[lane]);
        }
    }
    poles.get(degree).copied().ok_or(RangeOutsideDomain)
}

#[cfg(test)]
mod tests;

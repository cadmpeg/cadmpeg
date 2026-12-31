// SPDX-License-Identifier: Apache-2.0
//! A spline surface, or the surface at a distance from one.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::OnceCell;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::eval::{
    finite_or_refusal, nurbs_surface_partials, nurbs_surface_second_partials,
    offset_surface_partials, SurfacePartials,
};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

use crate::nurbs::nurbs_surface_parameter_domain;

const STILL_MM: f64 = 1.0e-9;
const STILL_WEIGHT: f64 = 1.0e-11;

pub(crate) struct OffsetNurbs<'a> {
    base: &'a NurbsSurface,
    distance: f64,
    still: OnceCell<[Vec<Still>; 2]>,
}

/// An interval of one parameter over which a surface stays in place. The poles
/// there differ by their rounding, which gives the partials any direction.
struct Still {
    from: f64,
    to: f64,
    beside: f64,
}

impl<'a> OffsetNurbs<'a> {
    /// The surface at `distance` along the normals of `base`, or `base` itself
    /// for the distance zero.
    pub(crate) const fn new(base: &'a NurbsSurface, distance: f64) -> Self {
        Self {
            base,
            distance,
            still: OnceCell::new(),
        }
    }

    fn beside_still(&self, uv: Point2) -> Point2 {
        let [u, v] = self.still.get_or_init(|| still_intervals(self.base));
        let beside = |value: f64, still: &[Still]| {
            still
                .iter()
                .find(|still| still.from <= value && value < still.to)
                .map_or(value, |still| still.beside)
        };
        Point2::new(beside(uv.u, u), beside(uv.v, v))
    }

    pub(crate) fn partials(
        &self,
        ctx: &DecodeContext<'_>,
        uv: Point2,
    ) -> Result<Option<SurfacePartials<FinitePoint3, FiniteVector3>>, ResourceLimit> {
        let uv = self.beside_still(uv);
        if self.distance == 0.0 {
            return finite_or_refusal(nurbs_surface_partials(ctx, self.base, uv.u, uv.v, None));
        }
        let second = nurbs_surface_second_partials(ctx, self.base, uv.u, uv.v, None);
        match finite_or_refusal(second)? {
            Some(second) => finite_or_refusal(offset_surface_partials(second, self.distance)),
            None => Ok(None),
        }
    }

    pub(crate) fn point(
        &self,
        ctx: &DecodeContext<'_>,
        uv: Point2,
    ) -> Result<Option<Point3>, ResourceLimit> {
        if self.distance == 0.0 {
            let found = cadmpeg_ir::eval::decode::nurbs_surface_point(ctx, self.base, uv.u, uv.v);
            return Ok(finite_or_refusal(found)?.map(FinitePoint3::get));
        }
        let uv = self.beside_still(uv);
        let found = finite_or_refusal(nurbs_surface_partials(ctx, self.base, uv.u, uv.v, None))?;
        Ok(found.and_then(|at| {
            let at = at.into_raw();
            let normal = at.du.cross(at.dv).unit()?;
            Some(at.point.translated(normal, self.distance))
        }))
    }
}

fn still_intervals(nurbs: &NurbsSurface) -> [Vec<Still>; 2] {
    let (u_count, v_count) = (nurbs.u_count(), nurbs.v_count());
    let moves = |from: [usize; 2], to: [usize; 2]| {
        let pole = |[u, v]: [usize; 2]| nurbs.pole(u, v).map(cadmpeg_ir::scalar::FinitePoint3::get);
        let weight = |[u, v]: [usize; 2]| {
            nurbs
                .weight(u, v)
                .map_or(1.0, cadmpeg_ir::scalar::NonZeroReal::get)
        };
        let (before, after) = (weight(from), weight(to));
        pole(from)
            .zip(pole(to))
            .is_none_or(|(from, to)| from.distance(to) > STILL_MM)
            || (after - before).abs() > STILL_WEIGHT * before.abs()
    };
    let Some([u_domain, v_domain]) = nurbs_surface_parameter_domain(nurbs) else {
        return Default::default();
    };
    [
        still_lane(nurbs.u_degree(), nurbs.u_knots(), u_domain, |u| {
            (0..v_count).any(|v| {
                u.checked_add(1)
                    .is_some_and(|next| moves([u, v], [next, v]))
            })
        }),
        still_lane(nurbs.v_degree(), nurbs.v_knots(), v_domain, |v| {
            (0..u_count).any(|u| {
                v.checked_add(1)
                    .is_some_and(|next| moves([u, v], [u, next]))
            })
        }),
    ]
}

fn still_lane(
    degree: u32,
    knots: &[f64],
    [start, end]: [f64; 2],
    moves: impl Fn(usize) -> bool,
) -> Vec<Still> {
    let Ok(degree) = usize::try_from(degree) else {
        return Vec::new();
    };
    let mut intervals = Vec::<[f64; 2]>::new();
    for (index, pair) in knots.windows(2).enumerate().skip(degree) {
        let [low, high] = [pair[0], pair[1]];
        if low >= end {
            break;
        }
        if low >= high
            || index
                .checked_sub(degree)
                .is_none_or(|start| (start..index).any(&moves))
        {
            continue;
        }
        match intervals.last_mut() {
            Some(last) if last[1] >= low => last[1] = high,
            _ => intervals.push([low, high]),
        }
    }
    intervals
        .into_iter()
        .filter_map(|[from, high]| {
            let to = if high < end { high } else { high.next_up() };
            let beside = if from > start {
                from.next_down()
            } else if high < end {
                high
            } else {
                return None;
            };
            Some(Still { from, to, beside })
        })
        .collect()
}

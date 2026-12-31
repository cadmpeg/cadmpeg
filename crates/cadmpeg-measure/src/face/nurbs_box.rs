// SPDX-License-Identifier: Apache-2.0
//! Trimmed positive-weight surface bounds from homogeneous Bézier patches.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::geometry::nurbs::bezier::homogeneous_spans;
use cadmpeg_ir::math::Point3;

use crate::boundary::ResolvedFace;
use crate::canonical::surface::{Chart, NurbsChart};
use crate::context::Eval;
use crate::extent::boundary_parameter_ranges;
use crate::failure::{Measure, MeasureFailure};
use crate::geom::Aabb;
use crate::reason::UnavailableReason;
use crate::region::{winding_number, LoopShape, Region};

const BOX_RELATIVE_RESOLUTION: f64 = 1.0e-8;
// resource-cap: MAX_NURBS_BOX_WORK = 4
const MAX_NURBS_BOX_WORK: usize = 1 << 20;
// resource-cap: MAX_NURBS_BOX_PATCHES = 4
const MAX_NURBS_BOX_PATCHES: usize = 65_536;

type Control = [f64; 4];

#[derive(Clone, Copy)]
pub(super) struct Trims<'a, 'ir> {
    pub(super) shapes: &'a [Option<LoopShape>],
    pub(super) resolved: Option<&'a ResolvedFace<'ir>>,
}

const INLINE_SPLIT_CAP: usize = 16;

#[derive(Default)]
struct SplitScratch {
    work: Vec<Control>,
}

#[derive(Clone)]
struct Patch {
    domain: [[f64; 2]; 2],
    nu: usize,
    nv: usize,
    controls: Box<[Control]>,
    axis: usize,
}

fn no_bound() -> MeasureFailure {
    MeasureFailure::unavailable(
        UnavailableReason::BboxInteriorUnbounded,
        None,
        "the trimmed surface bound did not converge within MAX_NURBS_BOX_PATCHES",
    )
}

fn charge(eval: &Eval<'_, '_>, factors: &[usize]) -> Measure<()> {
    let units = factors
        .iter()
        .try_fold(1_usize, |work, factor| work.checked_mul(*factor))
        .ok_or_else(no_bound)?;
    eval.charge(units)
}

fn within(outer: Aabb, inner: Aabb, precision: f64) -> bool {
    (0..3).all(|axis| {
        outer.min[axis] >= inner.min[axis] - precision
            && outer.max[axis] <= inner.max[axis] + precision
    })
}

fn split_polygon_in_place(
    work: &mut [Control],
    fraction: f64,
    out_left: &mut [Control],
    left_stride: usize,
    out_right: &mut [Control],
    right_stride: usize,
) -> Measure<()> {
    let len = work.len();
    let last = len.checked_sub(1_usize).ok_or_else(no_bound)?;
    out_left[0] = work[0];
    let right_last = last.checked_mul(right_stride).ok_or_else(no_bound)?;
    out_right[right_last] = work[last];
    for step in 1..len {
        let length = len.checked_sub(step).ok_or_else(no_bound)?;
        let prev_last = length.checked_sub(1_usize).ok_or_else(no_bound)?;
        for index in 0..length {
            let next_index = index.checked_add(1_usize).ok_or_else(no_bound)?;
            let mut point = [0.0; 4];
            for ((value, start), end) in point.iter_mut().zip(work[index]).zip(work[next_index]) {
                *value = cadmpeg_ir::scalar::interpolate(start, end, fraction)
                    .ok_or_else(no_bound)?
                    .get();
            }
            if point[3] <= 0.0 {
                return Err(no_bound());
            }
            work[index] = point;
        }
        let left_slot = step.checked_mul(left_stride).ok_or_else(no_bound)?;
        let right_slot = prev_last.checked_mul(right_stride).ok_or_else(no_bound)?;
        out_left[left_slot] = work[0];
        out_right[right_slot] = work[prev_last];
    }
    Ok(())
}

impl Patch {
    fn split(self, scratch: &mut SplitScratch) -> Measure<(Self, Self)> {
        let middle = self.domain[self.axis][0].midpoint(self.domain[self.axis][1]);
        self.split_at(middle, scratch)
    }

    fn split_at(mut self, parameter: f64, scratch: &mut SplitScratch) -> Measure<(Self, Self)> {
        let fraction = cadmpeg_ir::scalar::parameter_fraction(
            parameter,
            self.domain[self.axis][0],
            self.domain[self.axis][1],
        )
        .ok_or_else(no_bound)?
        .get();
        if fraction <= 0.0 || fraction >= 1.0 {
            return Err(no_bound());
        }
        let nu = self.nu;
        let nv = self.nv;
        let mut right_controls = vec![[0.0; 4]; self.controls.len()].into_boxed_slice();
        if self.axis == 0 {
            let mut stack_col = [[0.0; 4]; INLINE_SPLIT_CAP];
            for v in 0..nv {
                let col: &mut [Control] = if nu <= INLINE_SPLIT_CAP {
                    for (u, slot) in stack_col.iter_mut().take(nu).enumerate() {
                        let idx = u
                            .checked_mul(nv)
                            .and_then(|base| base.checked_add(v))
                            .ok_or_else(no_bound)?;
                        *slot = self.controls[idx];
                    }
                    &mut stack_col[..nu]
                } else {
                    scratch.work.clear();
                    for u in 0..nu {
                        let idx = u
                            .checked_mul(nv)
                            .and_then(|base| base.checked_add(v))
                            .ok_or_else(no_bound)?;
                        scratch.work.push(self.controls[idx]);
                    }
                    &mut scratch.work[..nu]
                };
                split_polygon_in_place(
                    col,
                    fraction,
                    &mut self.controls[v..],
                    nv,
                    &mut right_controls[v..],
                    nv,
                )?;
            }
        } else {
            let mut stack_row = [[0.0; 4]; INLINE_SPLIT_CAP];
            for u in 0..nu {
                let row_start = u.checked_mul(nv).ok_or_else(no_bound)?;
                let row_end = row_start.checked_add(nv).ok_or_else(no_bound)?;
                if nv <= INLINE_SPLIT_CAP {
                    stack_row[..nv].copy_from_slice(&self.controls[row_start..row_end]);
                    split_polygon_in_place(
                        &mut stack_row[..nv],
                        fraction,
                        &mut self.controls[row_start..row_end],
                        1,
                        &mut right_controls[row_start..row_end],
                        1,
                    )?;
                } else {
                    scratch.work.clear();
                    scratch
                        .work
                        .extend_from_slice(&self.controls[row_start..row_end]);
                    split_polygon_in_place(
                        &mut scratch.work[..nv],
                        fraction,
                        &mut self.controls[row_start..row_end],
                        1,
                        &mut right_controls[row_start..row_end],
                        1,
                    )?;
                }
            }
        }
        let mut low = self.domain;
        let mut high = self.domain;
        low[self.axis][1] = parameter;
        high[self.axis][0] = parameter;
        let next_axis = match self.axis {
            0 => 1_usize,
            1 => 0_usize,
            _ => return Err(no_bound()),
        };
        Ok((
            Self {
                domain: low,
                nu,
                nv,
                controls: self.controls,
                axis: next_axis,
            },
            Self {
                domain: high,
                nu,
                nv,
                controls: right_controls,
                axis: next_axis,
            },
        ))
    }

    fn charge(&self, eval: &Eval<'_, '_>) -> Measure<()> {
        charge(
            eval,
            &[
                4,
                self.nu,
                self.nv,
                self.nu.checked_add(self.nv).ok_or_else(no_bound)?,
            ],
        )
    }

    fn clip(mut self, domain: [[f64; 2]; 2], scratch: &mut SplitScratch) -> Measure<Option<Self>> {
        for (axis, range) in domain.iter().enumerate() {
            let low = range[0].max(self.domain[axis][0]);
            let high = range[1].min(self.domain[axis][1]);
            if low >= high {
                return Ok(None);
            }
            self.axis = axis;
            if high < self.domain[axis][1] {
                self = self.split_at(high, scratch)?.0;
            }
            self.axis = axis;
            if low > self.domain[axis][0] {
                self = self.split_at(low, scratch)?.1;
            }
        }
        Ok(Some(self))
    }

    fn hull(&self) -> Aabb {
        let point = |p: &Control| Point3::new(p[0] / p[3], p[1] / p[3], p[2] / p[3]);
        let mut result = Aabb::of_point(point(&self.controls[0]));
        for p in &self.controls {
            result.include(point(p));
        }
        result
    }
}

fn patches(eval: &Eval<'_, '_>, chart: &NurbsChart<'_>) -> Measure<Vec<Patch>> {
    let surface = chart.surface;
    let mut columns = Vec::new();
    let weights = surface.pole_weights();
    let weight_scale = weights.as_ref().map_or(1.0, |weights| {
        weights
            .iter()
            .map(|weight| weight.get())
            .fold(0.0, f64::max)
    });
    for v in 0..surface.v_count() {
        let mut controls = Vec::new();
        for u in 0..surface.u_count() {
            let p = chart
                .placement
                .point(surface.pole(u, v).ok_or_else(no_bound)?.get());
            let w = surface
                .weight(u, v)
                .map_or(1.0, cadmpeg_ir::scalar::NonZeroReal::get)
                / weight_scale;
            let control = [p.x * w, p.y * w, p.z * w, w];
            if [p.x, p.y, p.z]
                .iter()
                .zip(control)
                .any(|(raw, value)| *raw != 0.0 && value == 0.0)
            {
                return Err(no_bound());
            }
            controls.push(control);
        }
        charge(
            eval,
            &[
                surface.u_knots().as_slice().len(),
                controls.len(),
                controls.len(),
            ],
        )?;
        if controls
            .iter()
            .any(|p| p[3] <= 0.0 || p.iter().any(|value| !value.is_finite()))
        {
            return Err(no_bound());
        }
        columns.push(
            homogeneous_spans(
                usize::try_from(surface.u_degree()).map_err(|_| no_bound())?,
                surface.u_knots().as_slice(),
                &controls,
            )
            .ok_or_else(no_bound)?,
        );
    }
    let mut result = Vec::new();
    for span in 0..columns[0].len() {
        let mut rows = Vec::new();
        for u in 0..columns[0][span].controls.len() {
            let controls: Vec<_> = columns
                .iter()
                .map(|column| column[span].controls[u])
                .collect();
            charge(
                eval,
                &[
                    surface.v_knots().as_slice().len(),
                    controls.len(),
                    controls.len(),
                ],
            )?;
            rows.push(
                homogeneous_spans(
                    usize::try_from(surface.v_degree()).map_err(|_| no_bound())?,
                    surface.v_knots().as_slice(),
                    &controls,
                )
                .ok_or_else(no_bound)?,
            );
        }
        for v in 0..rows[0].len() {
            charge(eval, &[rows.len(), rows[0][v].controls.len()])?;
            if result.len() == MAX_NURBS_BOX_PATCHES {
                return Err(no_bound());
            }
            let nu = rows.len();
            let nv = rows[0][v].controls.len();
            let mut controls = Vec::with_capacity(nu.checked_mul(nv).ok_or_else(no_bound)?);
            for row in &rows {
                controls.extend_from_slice(&row[v].controls);
            }
            result.push(Patch {
                domain: [columns[0][span].domain, rows[0][v].domain],
                nu,
                nv,
                controls: controls.into_boxed_slice(),
                axis: 0,
            });
        }
    }
    Ok(result)
}

fn crosses(domain: [[f64; 2]; 2], a: [f64; 2], b: [f64; 2]) -> bool {
    let mut range = [0.0_f64, 1.0_f64];
    for axis in 0..2 {
        let delta = b[axis] - a[axis];
        if delta == 0.0 {
            if a[axis] < domain[axis][0] || a[axis] > domain[axis][1] {
                return false;
            }
        } else {
            let first = (domain[axis][0] - a[axis]) / delta;
            let last = (domain[axis][1] - a[axis]) / delta;
            range[0] = range[0].max(first.min(last));
            range[1] = range[1].min(first.max(last));
            if range[0] > range[1] {
                return false;
            }
        }
    }
    true
}

pub(super) fn bound(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    region: &Region,
    trims: Trims<'_, '_>,
    boundary: Option<Aabb>,
    tolerance: f64,
    complement: bool,
) -> Measure<(Aabb, f64)> {
    let slice = eval
        .work
        .local_slice(MAX_NURBS_BOX_WORK.min(eval.work.remaining() / 16));
    let local = Eval {
        work: &slice,
        ..*eval
    };
    refine(
        &local, chart, region, trims, boundary, tolerance, complement,
    )
}

fn refine(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    region: &Region,
    trims: Trims<'_, '_>,
    boundary: Option<Aabb>,
    tolerance: f64,
    complement: bool,
) -> Measure<(Aabb, f64)> {
    let shapes = trims.shapes;
    let Chart::Nurbs(nurbs) = chart else {
        return Err(no_bound());
    };
    if nurbs.evaluation.is_some()
        || nurbs.offset_reach != 0.0
        || nurbs.periods.iter().any(Option::is_some)
            && region.loops.iter().any(|role| role.factor != 0.0)
    {
        return Err(no_bound());
    }
    charge(eval, &[nurbs.surface.u_count(), nurbs.surface.v_count()])?;
    let hull = nurbs.control_hull().map_err(|reason| {
        MeasureFailure::unavailable(reason, None, "the carrier has no positive control hull")
    })?;
    let precision = tolerance.max(hull.diagonal() * BOX_RELATIVE_RESOLUTION);
    if !precision.is_finite() {
        return Err(no_bound());
    }
    if boundary.is_some_and(|inner| within(hull, inner, precision)) {
        return Ok((boundary.ok_or_else(no_bound)?, precision));
    }
    let member = |uv| -> Measure<bool> {
        eval.charge(
            shapes
                .iter()
                .flatten()
                .try_fold(0_usize, |sum, shape| sum.checked_add(shape.points.len()))
                .ok_or_else(no_bound)?,
        )?;
        let mut indicator = region.exterior;
        for (shape, role) in shapes.iter().zip(&region.loops) {
            if let Some(shape) = shape {
                let winding = winding_number(&shape.points, uv);
                indicator += role.factor
                    * cadmpeg_core::convert::f64_from_i64(winding).ok_or_else(no_bound)?;
            }
        }
        Ok(if complement {
            indicator == 0.0
        } else {
            indicator == 1.0
        })
    };
    let reach = |domain: [[f64; 2]; 2]| -> Measure<Option<bool>> {
        if member(domain.map(|range| range[0].midpoint(range[1])))? {
            return Ok(Some(true));
        }
        for (shape, role) in shapes.iter().zip(&region.loops) {
            if role.factor == 0.0 {
                continue;
            }
            if let Some(shape) = shape {
                eval.charge(shape.points.len())?;
                if shape
                    .points
                    .windows(2)
                    .any(|pair| crosses(domain, pair[0], pair[1]))
                    || shape
                        .points
                        .last()
                        .zip(shape.points.first())
                        .is_some_and(|(last, first)| crosses(domain, *last, *first))
                {
                    return Ok(Some(false));
                }
            }
        }
        Ok(None)
    };
    let mut whole = patches(eval, nurbs)?;
    let mut scratch = SplitScratch::default();
    if let (true, Some(resolved)) = (
        region.exterior == if complement { 1.0 } else { 0.0 },
        trims.resolved,
    ) {
        let ranges = boundary_parameter_ranges(eval, chart, resolved)?;
        let domain = ranges.map(|range| {
            [
                range.min - range.numeric_error,
                range.max + range.numeric_error,
            ]
        });
        let mut clipped = Vec::new();
        for patch in whole {
            patch.charge(eval)?;
            if let Some(patch) = patch.clip(domain, &mut scratch)? {
                clipped.push(patch);
            }
        }
        whole = clipped;
    }
    let mut pending = Vec::new();
    for patch in whole {
        if let Some(middle_inside) = reach(patch.domain)? {
            pending.push((patch, middle_inside));
        }
    }
    let mut result = boundary;
    let mut visited = 0_usize;
    while let Some((patch, middle_inside)) = pending.pop() {
        visited = visited.checked_add(1_usize).ok_or_else(no_bound)?;
        if visited > MAX_NURBS_BOX_PATCHES {
            return Err(no_bound());
        }
        patch.charge(eval)?;
        let middle = patch.domain.map(|range| range[0].midpoint(range[1]));
        let [u, v] = patch.domain;
        for (uv, known) in [
            (middle, Some(middle_inside)),
            ([u[0], v[0]], None),
            ([u[0], v[1]], None),
            ([u[1], v[0]], None),
            ([u[1], v[1]], None),
        ] {
            let inside = match known {
                Some(inside) => inside,
                None => member(uv)?,
            };
            if inside {
                let point = chart.point(eval, uv[0], uv[1])?;
                result = Some(result.map_or_else(
                    || Aabb::of_point(point),
                    |mut aabb| {
                        aabb.include(point);
                        aabb
                    },
                ));
            }
        }
        let outer = patch.hull();
        if result.is_some_and(|inner| within(outer, inner, precision)) {
            continue;
        }
        if patch.domain.iter().any(|range| {
            range[0].midpoint(range[1]) == range[0] || range[0].midpoint(range[1]) == range[1]
        }) {
            return Err(no_bound());
        }
        let mut alternate = patch.clone();
        alternate.axis = match patch.axis {
            0 => 1,
            _ => 0,
        };
        let first = patch.split(&mut scratch)?;
        let second = alternate.split(&mut scratch)?;
        let score = |pair: &(Patch, Patch)| -> Measure<(f64, [Option<bool>; 2])> {
            let inner = result.unwrap_or(hull);
            let mut score = 0.0_f64;
            let reached = [reach(pair.0.domain)?, reach(pair.1.domain)?];
            for (child, reached) in [&pair.0, &pair.1].into_iter().zip(reached) {
                if reached.is_some() {
                    let outer = child.hull();
                    let excess = (0..3)
                        .map(|axis| {
                            (inner.min[axis] - outer.min[axis]).max(0.0)
                                + (outer.max[axis] - inner.max[axis]).max(0.0)
                        })
                        .sum::<f64>();
                    score = score.max(excess);
                }
            }
            Ok((score, reached))
        };
        let (second_score, second_reached) = score(&second)?;
        let (first_score, first_reached) = score(&first)?;
        let ((a, b), [a_reached, b_reached]) = if second_score < first_score {
            (second, second_reached)
        } else {
            (first, first_reached)
        };
        pending.extend(a_reached.map(|middle_inside| (a, middle_inside)));
        pending.extend(b_reached.map(|middle_inside| (b, middle_inside)));
    }
    Ok((result.ok_or_else(no_bound)?, precision))
}

#[cfg(test)]
fn split_polygon(points: &[Control], fraction: f64) -> Measure<(Vec<Control>, Vec<Control>)> {
    let mut work = points.to_vec();
    let mut left = vec![[0.0; 4]; points.len()];
    let mut right = vec![[0.0; 4]; points.len()];
    split_polygon_in_place(&mut work, fraction, &mut left, 1, &mut right, 1)?;
    Ok((left, right))
}

#[cfg(test)]
mod tests;

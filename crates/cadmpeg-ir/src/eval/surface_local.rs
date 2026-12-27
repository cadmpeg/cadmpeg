// SPDX-License-Identifier: Apache-2.0
//! NURBS surface evaluation at a parameter: the local spans, bases and base
//! sum, the point, and the first and second partials, by [`super::fast_nurbs`]
//! where it accepts them and by the exact path otherwise.

use std::cell::OnceCell;

use super::admission;
use super::basis;
use super::decode;
use super::fast_nurbs;
use super::rational::{finite_lanes, polynomial_weight_only, Homogeneous, LanePass};
use super::{
    finite_point, finite_vector, nurbs_surface_partials_evaluation_cost, pay_at_once,
    periodic_parameter, EvaluationFailure, SurfaceFirstOrder, SurfaceJet,
};
use crate::geometry::nurbs::{NurbsPoleGrid, NurbsSurface};
use crate::math::Point3;
use crate::scalar::{FiniteReal, NonZeroReal};
use crate::units::{FinitePoint3, FiniteVector3};

pub(super) struct NurbsSurfaceLocal<'a> {
    pub(super) surface: &'a NurbsSurface,
    parameters: [f64; 2],
    pub(super) point: [FiniteReal; 3],
    point_cache: Option<fast_nurbs::FastPointCache>,
    base: LocalBase,
}

enum LocalBase {
    Exact(Box<ExactLocal>),
    Fast(OnceCell<Box<ExactLocal>>),
}

struct ExactLocal {
    degrees: [usize; 2],
    spans: [usize; 2],
    bases: [decode::SupportValues<f64>; 2],
    base: Homogeneous,
    point: [FiniteReal; 3],
}

pub(super) struct NurbsSurfaceFirstPartials {
    bases: [decode::SupportValues<f64>; 2],
    sums: [Homogeneous; 2],
    pub(super) lanes: [[FiniteReal; 3]; 2],
}

fn nurbs_local_sum(
    scratch: &decode::Scratch<'_, '_>,
    surface: &NurbsSurface,
    [u_degree, v_degree]: [usize; 2],
    [u_span, v_span]: [usize; 2],
    u_values: &[f64],
    v_values: &[f64],
) -> Option<Homogeneous> {
    let first = [u_span - u_degree, v_span - v_degree];
    if let Some(sum) =
        Homogeneous::grid_sum(scratch, surface.pole_grid(), first, [u_values, v_values])
    {
        return Some(sum);
    }
    scratch.admit(Homogeneous::sum(
        scratch,
        LocalPoleTerms {
            surface,
            first,
            values: [u_values, v_values],
            at: [0, 0],
        },
    ))?
}

#[derive(Clone)]
pub(super) struct LocalPoleTerms<'a> {
    pub(super) surface: &'a NurbsSurface,
    pub(super) first: [usize; 2],
    pub(super) values: [&'a [f64]; 2],
    pub(super) at: [usize; 2],
}

impl Iterator for LocalPoleTerms<'_> {
    type Item = Option<([f64; 2], f64, FinitePoint3)>;

    fn next(&mut self) -> Option<Self::Item> {
        let [i, j] = self.at;
        let u_value = *self.values[0].get(i)?;
        let Some(&v_value) = self.values[1].get(j) else {
            self.at = [self.values[0].len(), 0];
            return None;
        };
        self.at = if j + 1 < self.values[1].len() {
            [i, j + 1]
        } else {
            [i + 1, 0]
        };
        let (pole_u, pole_v) = (self.first[0] + i, self.first[1] + j);
        Some(Some((
            [u_value, v_value],
            self.surface
                .weight(pole_u, pole_v)
                .map_or(1.0, NonZeroReal::get),
            match self.surface.pole(pole_u, pole_v) {
                Some(pole) => pole,
                None => return Some(None),
            },
        )))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let [rows, columns] = [self.values[0].len(), self.values[1].len()];
        let [i, j] = self.at;
        let drawn = if j == 0 { i } else { i + 1 };
        let in_row = if j == 0 { 0 } else { columns - j };
        if drawn < rows {
            (in_row, None)
        } else {
            (in_row, Some(in_row))
        }
    }
}

impl NurbsSurfaceLocal<'_> {
    fn exact(&self) -> Result<&ExactLocal, EvaluationFailure<()>> {
        match &self.base {
            LocalBase::Exact(local) => Ok(local),
            LocalBase::Fast(exact) => {
                if let Some(local) = exact.get() {
                    return Ok(local);
                }
                let local = super::finite_or_refusal(nurbs_surface_local_unsettled(
                    &unpaid_scratch(),
                    self.surface,
                    self.parameters,
                ))?
                .ok_or(EvaluationFailure::NonFinite(()))?;
                Ok(exact.get_or_init(|| Box::new(local)))
            }
        }
    }

    pub(super) fn first(
        &self,
        scratch: &decode::Scratch<'_, '_>,
    ) -> Result<NurbsSurfaceFirstPartials, EvaluationFailure<()>> {
        scratch.settle((|| {
            let local = self.exact()?;
            let non_finite = EvaluationFailure::NonFinite(());
            let knots = [self.surface.u_knots(), self.surface.v_knots()];

            let derivative = |axis: usize| {
                basis::bspline_basis_derivative(
                    scratch,
                    knots[axis],
                    local.degrees[axis],
                    local.spans[axis],
                    self.parameters[axis],
                )
                .ok_or_else(|| scratch.failure(non_finite))
            };
            let (base, point) = (local.base, local.point);
            let bases = [derivative(0)?, derivative(1)?];
            let u = local
                .sum(scratch, self.surface, &bases[0], &local.bases[1])
                .ok_or(non_finite)?;
            let v = local
                .sum(scratch, self.surface, &local.bases[0], &bases[1])
                .ok_or(non_finite)?;
            let lane = |sum: Homogeneous| {
                finite_lanes(sum.project(base, &[(sum, point)]).ok_or(non_finite)?)
                    .map_err(|_| non_finite)
            };
            let lanes = [lane(u)?, lane(v)?];
            Ok(NurbsSurfaceFirstPartials {
                bases,
                sums: [u, v],
                lanes,
            })
        })())
    }

    pub(super) fn second(
        &self,
        scratch: &decode::Scratch<'_, '_>,
        first: &NurbsSurfaceFirstPartials,
    ) -> Result<[[FiniteReal; 3]; 3], EvaluationFailure<()>> {
        scratch.settle((|| {
            let local = self.exact()?;
            let non_finite = EvaluationFailure::NonFinite(());
            let knots = [self.surface.u_knots(), self.surface.v_knots()];

            let second = |axis: usize| {
                basis::bspline_basis_second_derivative(
                    scratch,
                    knots[axis],
                    local.degrees[axis],
                    local.spans[axis],
                    self.parameters[axis],
                )
                .ok_or_else(|| scratch.failure(non_finite))
            };
            let (base, point) = (local.base, local.point);
            let [u_second, v_second] = [second(0)?, second(1)?];
            let [u, v] = first.sums;
            let [du, dv] = first.lanes;
            let uu = local
                .sum(scratch, self.surface, &u_second, &local.bases[1])
                .ok_or(non_finite)?;
            let uv = local
                .sum(scratch, self.surface, &first.bases[0], &first.bases[1])
                .ok_or(non_finite)?;
            let vv = local
                .sum(scratch, self.surface, &local.bases[0], &v_second)
                .ok_or(non_finite)?;
            let lane = |sum: Homogeneous, corrections: &[(Homogeneous, [FiniteReal; 3])]| {
                finite_lanes(sum.project(base, corrections).ok_or(non_finite)?)
                    .map_err(|_| non_finite)
            };
            Ok([
                lane(uu, &[(uu, point), (u, du), (u, du)])?,
                lane(uv, &[(uv, point), (u, dv), (v, du)])?,
                lane(vv, &[(vv, point), (v, dv), (v, dv)])?,
            ])
        })())
    }

    pub(super) fn third_partials(
        &self,
        scratch: &decode::Scratch<'_, '_>,
        first: &NurbsSurfaceFirstPartials,
        second_lanes: [[FiniteReal; 3]; 3],
    ) -> Result<[[FiniteReal; 3]; 4], EvaluationFailure<()>> {
        scratch.settle((|| {
            let local = self.exact()?;
            let non_finite = EvaluationFailure::NonFinite(());
            let knots = [self.surface.u_knots(), self.surface.v_knots()];
            let second_basis = |axis: usize| {
                basis::bspline_basis_second_derivative(
                    scratch,
                    knots[axis],
                    local.degrees[axis],
                    local.spans[axis],
                    self.parameters[axis],
                )
                .ok_or_else(|| scratch.failure(non_finite))
            };
            let third_basis = |axis: usize| {
                basis::bspline_basis_third_derivative(
                    scratch,
                    knots[axis],
                    local.degrees[axis],
                    local.spans[axis],
                    self.parameters[axis],
                )
                .ok_or_else(|| scratch.failure(non_finite))
            };
            let (base, point) = (local.base, local.point);
            let [u_second, v_second] = [second_basis(0)?, second_basis(1)?];
            let [u_third, v_third] = [third_basis(0)?, third_basis(1)?];
            let [u, v] = first.sums;
            let [du, dv] = first.lanes;
            let [duu, duv, dvv] = second_lanes;
            let uu = local
                .sum(scratch, self.surface, &u_second, &local.bases[1])
                .ok_or(non_finite)?;
            let uv = local
                .sum(scratch, self.surface, &first.bases[0], &first.bases[1])
                .ok_or(non_finite)?;
            let vv = local
                .sum(scratch, self.surface, &local.bases[0], &v_second)
                .ok_or(non_finite)?;
            let uuu = local
                .sum(scratch, self.surface, &u_third, &local.bases[1])
                .ok_or(non_finite)?;
            let uuv = local
                .sum(scratch, self.surface, &u_second, &first.bases[1])
                .ok_or(non_finite)?;
            let uvv = local
                .sum(scratch, self.surface, &first.bases[0], &v_second)
                .ok_or(non_finite)?;
            let vvv = local
                .sum(scratch, self.surface, &local.bases[0], &v_third)
                .ok_or(non_finite)?;
            let lane = |sum: Homogeneous, corrections: &[(Homogeneous, [FiniteReal; 3])]| {
                finite_lanes(sum.project(base, corrections).ok_or(non_finite)?)
                    .map_err(|_| non_finite)
            };
            Ok([
                lane(
                    uuu,
                    &[
                        (uuu, point),
                        (u, duu),
                        (u, duu),
                        (u, duu),
                        (uu, du),
                        (uu, du),
                        (uu, du),
                    ],
                )?,
                lane(
                    uuv,
                    &[
                        (uuv, point),
                        (v, duu),
                        (u, duv),
                        (u, duv),
                        (uu, dv),
                        (uv, du),
                        (uv, du),
                    ],
                )?,
                lane(
                    uvv,
                    &[
                        (uvv, point),
                        (u, dvv),
                        (v, duv),
                        (v, duv),
                        (vv, du),
                        (uv, dv),
                        (uv, dv),
                    ],
                )?,
                lane(
                    vvv,
                    &[
                        (vvv, point),
                        (v, dvv),
                        (v, dvv),
                        (v, dvv),
                        (vv, dv),
                        (vv, dv),
                        (vv, dv),
                    ],
                )?,
            ])
        })())
    }
}

impl ExactLocal {
    fn sum(
        &self,
        scratch: &decode::Scratch<'_, '_>,
        surface: &NurbsSurface,
        u_values: &[f64],
        v_values: &[f64],
    ) -> Option<Homogeneous> {
        nurbs_local_sum(
            scratch,
            surface,
            self.degrees,
            self.spans,
            u_values,
            v_values,
        )
    }
}

/// A tensor-product NURBS surface at `(u, v)`, or why it has no finite
/// point there.
///
/// A basis that leaves the finite range reaches no coordinate, and each
/// coordinate reads NaN; a projection that overflows carries each coordinate
/// it reached. A parameter that is not finite, a knot vector or pole net that
/// states no span at the parameter, and a zero weight sum have no value.
#[inline]
pub(super) fn nurbs_surface_point_only(
    scratch: &decode::Scratch<'_, '_>,
    surface: &NurbsSurface,
    u_at: f64,
    v_at: f64,
) -> Result<[FiniteReal; 3], EvaluationFailure<Point3>> {
    nurbs_surface_point_only_with_hint(scratch, surface, u_at, v_at, None).map(|(point, _)| point)
}

type PointWithSpans = ([FiniteReal; 3], Option<[usize; 2]>);

#[inline]
pub(super) fn nurbs_surface_point_only_with_hint(
    scratch: &decode::Scratch<'_, '_>,
    surface: &NurbsSurface,
    u_at: f64,
    v_at: f64,
    span_hints: Option<[usize; 2]>,
) -> Result<PointWithSpans, EvaluationFailure<Point3>> {
    let result = nurbs_surface_parameters(surface, u_at, v_at).and_then(|at| {
        if fast_nurbs::enabled() {
            if let Some((point, work, spans)) = fast_nurbs::surface_point_only_hinted(
                surface,
                at,
                span_hints,
                scratch.admission.counted_work().is_some(),
            ) {
                if pay_at_once(scratch, work).is_some() {
                    return Ok((point, Some(spans)));
                }
            }
        }
        nurbs_surface_local_unsettled(scratch, surface, at)
            .map(|local| (local.point, Some(local.spans)))
    });
    scratch.settle(result)
}

#[inline]
pub(super) fn nurbs_surface_local<'a>(
    scratch: &decode::Scratch<'_, '_>,
    surface: &'a NurbsSurface,
    u_at: f64,
    v_at: f64,
) -> Result<NurbsSurfaceLocal<'a>, EvaluationFailure<Point3>> {
    nurbs_surface_local_with_hint(scratch, surface, u_at, v_at, None)
}

#[inline]
pub(super) fn nurbs_surface_local_with_hint<'a>(
    scratch: &decode::Scratch<'_, '_>,
    surface: &'a NurbsSurface,
    u_at: f64,
    v_at: f64,
    span_hints: Option<[usize; 2]>,
) -> Result<NurbsSurfaceLocal<'a>, EvaluationFailure<Point3>> {
    let result =
        nurbs_surface_parameters(surface, u_at, v_at).and_then(
            |at| match fast_nurbs_surface_local(scratch, surface, at, span_hints) {
                Some(local) => Ok(local),
                None => nurbs_surface_local_exact(scratch, surface, at),
            },
        );
    scratch.settle(result)
}

fn nurbs_surface_local_exact<'a>(
    scratch: &decode::Scratch<'_, '_>,
    surface: &'a NurbsSurface,
    at: [f64; 2],
) -> Result<NurbsSurfaceLocal<'a>, EvaluationFailure<Point3>> {
    let local = scratch.settle(nurbs_surface_local_unsettled(scratch, surface, at))?;
    Ok(NurbsSurfaceLocal {
        surface,
        parameters: at,
        point: local.point,
        point_cache: None,
        base: LocalBase::Exact(Box::new(local)),
    })
}

fn fast_nurbs_surface_local<'a>(
    scratch: &decode::Scratch<'_, '_>,
    surface: &'a NurbsSurface,
    at: [f64; 2],
    span_hints: Option<[usize; 2]>,
) -> Option<NurbsSurfaceLocal<'a>> {
    if !fast_nurbs::enabled() {
        return None;
    }
    let lanes = fast_nurbs::surface_point_lanes_hinted(
        surface,
        at,
        span_hints,
        scratch.admission.counted_work().is_some(),
    )?;
    pay_at_once(scratch, lanes.point_work)?;
    Some(fast_nurbs_local(
        surface,
        at,
        lanes.point,
        lanes.point_cache,
    ))
}

fn unpaid_scratch() -> decode::Scratch<'static, 'static> {
    decode::Scratch::new(admission::EvaluationAdmission::Standard)
}

fn fast_nurbs_local(
    surface: &NurbsSurface,
    at: [f64; 2],
    point: [FiniteReal; 3],
    point_cache: Option<fast_nurbs::FastPointCache>,
) -> NurbsSurfaceLocal<'_> {
    NurbsSurfaceLocal {
        surface,
        parameters: at,
        point_cache,
        base: LocalBase::Fast(OnceCell::new()),
        point,
    }
}

pub(super) fn nurbs_surface_parameters(
    surface: &NurbsSurface,
    u_at: f64,
    v_at: f64,
) -> Result<[f64; 2], EvaluationFailure<Point3>> {
    let no_value = EvaluationFailure::NoValue;
    let u_degree = usize::try_from(surface.u_degree()).map_err(|_| no_value)?;
    let v_degree = usize::try_from(surface.v_degree()).map_err(|_| no_value)?;
    let u_count = surface.u_count();
    let v_count = surface.v_count();
    let u_at = periodic_parameter(
        surface.u_knots(),
        u_degree,
        u_count,
        surface.u_periodic(),
        FiniteReal::new(u_at).ok_or(no_value)?,
    )
    .ok_or(no_value)?
    .get();
    let v_at = periodic_parameter(
        surface.v_knots(),
        v_degree,
        v_count,
        surface.v_periodic(),
        FiniteReal::new(v_at).ok_or(no_value)?,
    )
    .ok_or(no_value)?
    .get();
    Ok([u_at, v_at])
}

fn nurbs_surface_local_unsettled(
    scratch: &decode::Scratch<'_, '_>,
    surface: &NurbsSurface,
    [u_at, v_at]: [f64; 2],
) -> Result<ExactLocal, EvaluationFailure<Point3>> {
    let no_value = EvaluationFailure::NoValue;
    let unreached = EvaluationFailure::NonFinite(Point3::new(f64::NAN, f64::NAN, f64::NAN));
    let u_degree = usize::try_from(surface.u_degree()).map_err(|_| no_value)?;
    let v_degree = usize::try_from(surface.v_degree()).map_err(|_| no_value)?;
    let u_count = surface.u_count();
    let v_count = surface.v_count();
    let u_span = scratch
        .admit(basis::bspline_span(
            scratch.admission,
            surface.u_knots(),
            u_degree,
            u_count,
            u_at,
        ))
        .flatten()
        .ok_or(no_value)?;
    let v_span = scratch
        .admit(basis::bspline_span(
            scratch.admission,
            surface.v_knots(),
            v_degree,
            v_count,
            v_at,
        ))
        .flatten()
        .ok_or(no_value)?;
    let u_basis = basis::bspline_basis(scratch, surface.u_knots(), u_degree, u_span, u_at)
        .ok_or(unreached)?;
    let v_basis = basis::bspline_basis(scratch, surface.v_knots(), v_degree, v_span, v_at)
        .ok_or(unreached)?;
    if !basis::all_finite(scratch, &u_basis).ok_or_else(|| scratch.failure(unreached))?
        || !basis::all_finite(scratch, &v_basis).ok_or_else(|| scratch.failure(unreached))?
    {
        return Err(unreached);
    }
    let degrees = [u_degree, v_degree];
    let spans = [u_span, v_span];
    let base =
        nurbs_local_sum(scratch, surface, degrees, spans, &u_basis, &v_basis).ok_or(no_value)?;
    let point = finite_lanes(base.project(base, &[]).ok_or(no_value)?)
        .map_err(|[x, y, z]| EvaluationFailure::NonFinite(Point3::new(x, y, z)))?;
    Ok(ExactLocal {
        degrees,
        spans,
        bases: [u_basis, v_basis],
        base,
        point,
    })
}

pub(super) fn nurbs_surface_first_order(
    scratch: &decode::Scratch<'_, '_>,
    surface: &NurbsSurface,
    u_at: f64,
    v_at: f64,
) -> Result<SurfaceFirstOrder, EvaluationFailure<Point3>> {
    let mut span_hint = None;
    nurbs_surface_first_order_with_hint(scratch, surface, u_at, v_at, &mut span_hint)
}

pub(super) fn nurbs_surface_first_order_with_hint(
    scratch: &decode::Scratch<'_, '_>,
    surface: &NurbsSurface,
    u_at: f64,
    v_at: f64,
    span_hint: &mut Option<[usize; 2]>,
) -> Result<SurfaceFirstOrder, EvaluationFailure<Point3>> {
    nurbs_surface_first_order_with_patch(scratch, surface, u_at, v_at, span_hint, None)
}

/// [`nurbs_surface_first_order_with_hint`] additionally reusing a caller-owned
/// [`fast_nurbs::LocalSpanPatch`] across Newton iterates on the same span.
pub(super) fn nurbs_surface_first_order_with_patch(
    scratch: &decode::Scratch<'_, '_>,
    surface: &NurbsSurface,
    u_at: f64,
    v_at: f64,
    span_hint: &mut Option<[usize; 2]>,
    patch: Option<&mut Option<fast_nurbs::LocalSpanPatch>>,
) -> Result<SurfaceFirstOrder, EvaluationFailure<Point3>> {
    scratch
        .admission
        .independent_cost(nurbs_surface_partials_evaluation_cost(surface))?;
    let result = nurbs_surface_parameters(surface, u_at, v_at).and_then(|at| {
        if fast_nurbs::enabled() {
            let charged = scratch.admission.counted_work().is_some();
            if let Some(lanes) =
                fast_nurbs::surface_first_lanes_patched(surface, at, *span_hint, patch, charged)
            {
                *span_hint = Some(lanes.spans);
                let point = finite_point(lanes.point);
                if let Some((first, work)) = lanes.first {
                    if pay_at_once(scratch, lanes.point_work + work).is_some() {
                        return Ok(SurfaceFirstOrder {
                            point,
                            first: Ok(first.map(finite_vector)),
                        });
                    }
                }
                if pay_at_once(scratch, lanes.point_work).is_some() {
                    return Ok(
                        fast_nurbs_local(surface, at, lanes.point, None).first_order_exact(scratch)
                    );
                }
            }
        }
        nurbs_surface_local_exact(scratch, surface, at).map(|local| local.first_order(scratch))
    });
    scratch.settle(result)
}

/// A NURBS surface's point, first partials (with full `2^-40` fast acceptance
/// or exact fallback), and optional approximate binary64 second partials for
/// Newton Hessian formation without calling [`exact_second_with_bases`].
pub(super) fn nurbs_surface_foot_jet_with_hint(
    scratch: &decode::Scratch<'_, '_>,
    surface: &NurbsSurface,
    u_at: f64,
    v_at: f64,
    span_hint: &mut Option<[usize; 2]>,
) -> Result<super::SurfaceFootJet<FinitePoint3, FiniteVector3>, EvaluationFailure<Point3>> {
    nurbs_surface_foot_jet_with_patch(scratch, surface, u_at, v_at, span_hint, None)
}

/// [`nurbs_surface_foot_jet_with_hint`] additionally reusing a caller-owned
/// [`fast_nurbs::LocalSpanPatch`] across Newton iterates on the same span.
pub(super) fn nurbs_surface_foot_jet_with_patch(
    scratch: &decode::Scratch<'_, '_>,
    surface: &NurbsSurface,
    u_at: f64,
    v_at: f64,
    span_hint: &mut Option<[usize; 2]>,
    patch: Option<&mut Option<fast_nurbs::LocalSpanPatch>>,
) -> Result<super::SurfaceFootJet<FinitePoint3, FiniteVector3>, EvaluationFailure<Point3>> {
    scratch
        .admission
        .independent_cost(nurbs_surface_partials_evaluation_cost(surface))?;
    let result = nurbs_surface_parameters(surface, u_at, v_at).and_then(|at| {
        if fast_nurbs::enabled() {
            let charged = scratch.admission.counted_work().is_some();
            if let Some(lanes) =
                fast_nurbs::surface_foot_jet_lanes_patched(surface, at, *span_hint, patch, charged)
            {
                *span_hint = Some(lanes.spans);
                let point = finite_point(lanes.point);
                if let Some((first, first_work)) = lanes.first {
                    if let Some((second, second_work)) = lanes.second {
                        if pay_at_once(scratch, lanes.point_work + first_work + second_work)
                            .is_some()
                        {
                            let [du, dv] = first.map(finite_vector);
                            return Ok(super::SurfaceFootJet {
                                point,
                                du,
                                dv,
                                second: Some(second.map(finite_vector)),
                            });
                        }
                    } else if pay_at_once(scratch, lanes.point_work + first_work).is_some() {
                        let [du, dv] = first.map(finite_vector);
                        return Ok(super::SurfaceFootJet {
                            point,
                            du,
                            dv,
                            second: None,
                        });
                    }
                }
                if pay_at_once(scratch, lanes.point_work).is_some() {
                    let order =
                        fast_nurbs_local(surface, at, lanes.point, None).first_order_exact(scratch);
                    let partials = order.partials()?;
                    return Ok(super::SurfaceFootJet {
                        point: partials.point,
                        du: partials.du,
                        dv: partials.dv,
                        second: None,
                    });
                }
            }
        }
        let partials = nurbs_surface_local_exact(scratch, surface, at)?
            .first_order(scratch)
            .partials()?;
        Ok(super::SurfaceFootJet {
            point: partials.point,
            du: partials.du,
            dv: partials.dv,
            second: None,
        })
    });
    scratch.settle(result)
}

impl NurbsSurfaceLocal<'_> {
    pub(super) fn first_order(&self, scratch: &decode::Scratch<'_, '_>) -> SurfaceFirstOrder {
        match self.fast_first(scratch) {
            Some(first) => SurfaceFirstOrder {
                point: finite_point(self.point),
                first: Ok(first.map(finite_vector)),
            },
            None => self.first_order_exact(scratch),
        }
    }

    fn fast_first(&self, scratch: &decode::Scratch<'_, '_>) -> Option<[[FiniteReal; 3]; 2]> {
        if matches!(self.base, LocalBase::Exact(_)) || !fast_nurbs::enabled() {
            return None;
        }
        let charged = scratch.admission.counted_work().is_some();
        let (first, work) = match &self.point_cache {
            Some(cache) => fast_nurbs::surface_first_from_cached(self.surface, cache, charged)?,
            None => {
                fast_nurbs::surface_first_lanes(self.surface, self.parameters, charged)?.first?
            }
        };
        pay_at_once(scratch, work)?;
        Some(first)
    }

    fn first_order_exact(&self, scratch: &decode::Scratch<'_, '_>) -> SurfaceFirstOrder {
        SurfaceFirstOrder {
            point: finite_point(self.point),
            first: self
                .first(scratch)
                .map(|first| first.lanes.map(finite_vector)),
        }
    }
}

pub(super) fn nurbs_surface_jet(
    scratch: &decode::Scratch<'_, '_>,
    surface: &NurbsSurface,
    u_at: f64,
    v_at: f64,
) -> Result<SurfaceJet, EvaluationFailure<Point3>> {
    let mut span_hint = None;
    nurbs_surface_jet_with_hint(scratch, surface, u_at, v_at, &mut span_hint)
}

pub(super) fn nurbs_surface_jet_with_hint(
    scratch: &decode::Scratch<'_, '_>,
    surface: &NurbsSurface,
    u_at: f64,
    v_at: f64,
    span_hint: &mut Option<[usize; 2]>,
) -> Result<SurfaceJet, EvaluationFailure<Point3>> {
    scratch
        .admission
        .independent_cost(nurbs_surface_partials_evaluation_cost(surface))?;
    let result = nurbs_surface_parameters(surface, u_at, v_at).and_then(|at| {
        if let Some(jet) = fast_nurbs_surface_jet(scratch, surface, at, span_hint) {
            return Ok(jet);
        }
        nurbs_surface_local_exact(scratch, surface, at).map(|local| local.jet_exact(scratch))
    });
    scratch.settle(result)
}

fn fast_nurbs_surface_jet(
    scratch: &decode::Scratch<'_, '_>,
    surface: &NurbsSurface,
    at: [f64; 2],
    span_hint: &mut Option<[usize; 2]>,
) -> Option<SurfaceJet> {
    if !fast_nurbs::enabled() {
        return None;
    }
    let charged = scratch.admission.counted_work().is_some();
    let mut basis_pair = None;
    let lanes =
        fast_nurbs::surface_jet_lanes_hinted(surface, at, *span_hint, charged, &mut basis_pair)?;
    *span_hint = Some(lanes.spans);
    let point = finite_point(lanes.point);
    if let (Some((first, first_work)), Some((second, second_work))) = (lanes.first, lanes.second) {
        if pay_at_once(scratch, lanes.point_work + first_work + second_work).is_some() {
            return Some(SurfaceJet {
                point,
                first: Ok(first.map(finite_vector)),
                second: Ok(second.map(finite_vector)),
            });
        }
    }
    let local = fast_nurbs_local(surface, at, lanes.point, None);
    if let Some((first, first_work)) = lanes.first {
        if pay_at_once(scratch, lanes.point_work + first_work).is_some() {
            let second = basis_pair
                .as_ref()
                .and_then(|bases| exact_second_with_bases(scratch, surface, bases))
                .unwrap_or_else(|| {
                    local
                        .first(&unpaid_scratch())
                        .and_then(|exact| local.second(scratch, &exact))
                });
            return Some(SurfaceJet {
                point,
                first: Ok(first.map(finite_vector)),
                second: second.map(|lanes| lanes.map(finite_vector)),
            });
        }
    }
    pay_at_once(scratch, lanes.point_work)?;
    Some(local.jet_exact(scratch))
}

impl NurbsSurfaceLocal<'_> {
    fn jet_exact(&self, scratch: &decode::Scratch<'_, '_>) -> SurfaceJet {
        let first = self.first(scratch);
        let second = first
            .as_ref()
            .map_err(|failure| *failure)
            .and_then(|first| self.second(scratch, first));
        SurfaceJet {
            point: finite_point(self.point),
            first: first.map(|first| first.lanes.map(finite_vector)),
            second: second.map(|lanes| lanes.map(finite_vector)),
        }
    }
}

pub(super) fn exact_second_with_bases(
    scratch: &decode::Scratch<'_, '_>,
    surface: &NurbsSurface,
    bases: &fast_nurbs::FastBasisPair,
) -> Option<Result<[[FiniteReal; 3]; 3], EvaluationFailure<()>>> {
    if super::charges_each_step() {
        return None;
    }
    let charged = scratch.admission.work_slice().is_some();
    if !charged && scratch.refused().is_some() {
        return None;
    }
    let [u_deg, v_deg] = bases.degrees();
    let spans = bases.spans();
    let u_values = bases.u_level(0);
    let u_slopes = bases.u_level(1);
    let u_curvatures = bases.u_level(2);
    let v_values = bases.v_level(0);
    let v_slopes = bases.v_level(1);
    let v_curvatures = bases.v_level(2);
    if u_values.is_empty()
        || v_values.is_empty()
        || !u_values
            .iter()
            .chain(u_slopes)
            .chain(u_curvatures)
            .chain(v_values)
            .chain(v_slopes)
            .chain(v_curvatures)
            .all(|v| v.is_finite())
    {
        return None;
    }
    let first = [spans[0].checked_sub(u_deg)?, spans[1].checked_sub(v_deg)?];
    let rows = first[0]..first[0].checked_add(u_values.len())?;
    let columns = first[1]..first[1].checked_add(v_values.len())?;

    let (base, point, u, v, du, dv, uu, uv, vv) = match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows: grid } => {
            let rows_slice = grid.get(rows)?;
            if rows_slice
                .iter()
                .any(|row| row.get(columns.clone()).is_none())
            {
                return None;
            }
            let base_w = polynomial_weight_only(u_values, v_values)?;
            let need_uu_poles = u_deg >= 2;
            let need_uv_poles = u_deg >= 1 && v_deg >= 1;
            let need_vv_poles = v_deg >= 2;
            let mut uu_pass = LanePass::default();
            let mut uv_pass = LanePass::default();
            let mut vv_pass = LanePass::default();
            if need_uu_poles || need_uv_poles || need_vv_poles {
                for (i, row) in rows_slice.iter().enumerate() {
                    let (u_val, u_slp, u_crv) = (u_values[i], u_slopes[i], u_curvatures[i]);
                    if u_val == 0.0 && u_slp == 0.0 && u_crv == 0.0 {
                        continue;
                    }
                    let row = &row[columns.clone()];
                    for (j, &point) in row.iter().enumerate() {
                        let (v_val, v_slp, v_crv) = (v_values[j], v_slopes[j], v_curvatures[j]);
                        if need_uu_poles && u_crv != 0.0 && v_val != 0.0 {
                            uu_pass.add_polynomial(u_crv, v_val, point);
                        }
                        if need_uv_poles && u_slp != 0.0 && v_slp != 0.0 {
                            uv_pass.add_polynomial(u_slp, v_slp, point);
                        }
                        if need_vv_poles && u_val != 0.0 && v_crv != 0.0 {
                            vv_pass.add_polynomial(u_val, v_crv, point);
                        }
                    }
                }
            }
            let uu_done = need_uu_poles.then(|| uu_pass.finish_lanes());
            let uv_done = need_uv_poles.then(|| uv_pass.finish_lanes());
            let vv_done = need_vv_poles.then(|| vv_pass.finish_lanes());
            let uu_replays = uu_done.as_ref().map_or(0, |(_, r)| *r);
            let uv_replays = uv_done.as_ref().map_or(0, |(_, r)| *r);
            let vv_replays = vv_done.as_ref().map_or(0, |(_, r)| *r);
            let sum_work = if charged {
                let n = u_values.len().checked_mul(v_values.len())?;
                (15_usize + uu_replays + uv_replays + vv_replays).checked_mul(n)?
            } else {
                0
            };
            let needed_work = bases.curvature_work().checked_add(sum_work)?;
            if !scratch.can_pay(needed_work) {
                return None;
            }
            let uu = match uu_done {
                Some((uu_lanes, _)) => uu_pass.settle_polynomial(
                    uu_lanes,
                    rows_slice,
                    columns.clone(),
                    u_curvatures,
                    v_values,
                ),
                None => Homogeneous::zero(),
            };
            let uv = match uv_done {
                Some((uv_lanes, _)) => uv_pass.settle_polynomial(
                    uv_lanes,
                    rows_slice,
                    columns.clone(),
                    u_slopes,
                    v_slopes,
                ),
                None => Homogeneous::zero(),
            };
            let vv = match vv_done {
                Some((vv_lanes, _)) => vv_pass.settle_polynomial(
                    vv_lanes,
                    rows_slice,
                    columns.clone(),
                    u_values,
                    v_curvatures,
                ),
                None => Homogeneous::zero(),
            };

            let u_w = (u_deg >= 1)
                .then(|| polynomial_weight_only(u_slopes, v_values))
                .flatten();
            let v_w = (v_deg >= 1)
                .then(|| polynomial_weight_only(u_values, v_slopes))
                .flatten();
            let need_first = u_w.is_some() || v_w.is_some();
            let need_point = uu.has_weight() || uv.has_weight() || vv.has_weight() || need_first;
            let (base, point, u, v, du, dv) = if need_first {
                let mut base_pass = LanePass::default();
                let mut u_pass = LanePass::default();
                let mut v_pass = LanePass::default();
                for (i, row) in rows_slice.iter().enumerate() {
                    let (u_val, u_slp) = (u_values[i], u_slopes[i]);
                    if u_val == 0.0 && u_slp == 0.0 {
                        continue;
                    }
                    let row = &row[columns.clone()];
                    for (j, &point) in row.iter().enumerate() {
                        let (v_val, v_slp) = (v_values[j], v_slopes[j]);
                        if u_val != 0.0 && v_val != 0.0 {
                            base_pass.add_polynomial(u_val, v_val, point);
                        }
                        if u_slp != 0.0 && v_val != 0.0 {
                            u_pass.add_polynomial(u_slp, v_val, point);
                        }
                        if u_val != 0.0 && v_slp != 0.0 {
                            v_pass.add_polynomial(u_val, v_slp, point);
                        }
                    }
                }
                let (base_lanes, _) = base_pass.finish_lanes();
                let base = base_pass.settle_polynomial(
                    base_lanes,
                    rows_slice,
                    columns.clone(),
                    u_values,
                    v_values,
                );
                let point = finite_lanes(base.project(base, &[])?).ok()?;
                let (u_lanes, _) = u_pass.finish_lanes();
                let (v_lanes, _) = v_pass.finish_lanes();
                let u = u_pass.settle_polynomial(
                    u_lanes,
                    rows_slice,
                    columns.clone(),
                    u_slopes,
                    v_values,
                );
                let v = v_pass.settle_polynomial(v_lanes, rows_slice, columns, u_values, v_slopes);
                let du = finite_lanes(u.project(base, &[(u, point)])?).ok()?;
                let dv = finite_lanes(v.project(base, &[(v, point)])?).ok()?;
                (base, point, u, v, du, dv)
            } else if need_point {
                let mut base_pass = LanePass::default();
                for (i, row) in rows_slice.iter().enumerate() {
                    let u_val = u_values[i];
                    if u_val == 0.0 {
                        continue;
                    }
                    let row = &row[columns.clone()];
                    for (j, &point) in row.iter().enumerate() {
                        let v_val = v_values[j];
                        if v_val != 0.0 {
                            base_pass.add_polynomial(u_val, v_val, point);
                        }
                    }
                }
                let (base_lanes, _) = base_pass.finish_lanes();
                let base = base_pass
                    .settle_polynomial(base_lanes, rows_slice, columns, u_values, v_values);
                let point = finite_lanes(base.project(base, &[])?).ok()?;
                (
                    base,
                    point,
                    Homogeneous::zero(),
                    Homogeneous::zero(),
                    [FiniteReal::ZERO; 3],
                    [FiniteReal::ZERO; 3],
                )
            } else {
                (
                    Homogeneous::with_weight(base_w),
                    [FiniteReal::ZERO; 3],
                    Homogeneous::zero(),
                    Homogeneous::zero(),
                    [FiniteReal::ZERO; 3],
                    [FiniteReal::ZERO; 3],
                )
            };
            pay_at_once(scratch, needed_work)?;
            (base, point, u, v, du, dv, uu, uv, vv)
        }
        NurbsPoleGrid::Rational { rows: grid } => {
            let rows_slice = grid.get(rows)?;
            if rows_slice
                .iter()
                .any(|row| row.get(columns.clone()).is_none())
            {
                return None;
            }
            let mut base_pass = LanePass::default();
            let mut u_pass = LanePass::default();
            let mut v_pass = LanePass::default();
            for (i, row) in rows_slice.iter().enumerate() {
                let (u_val, u_slp) = (u_values[i], u_slopes[i]);
                if u_val == 0.0 && u_slp == 0.0 {
                    continue;
                }
                let row = &row[columns.clone()];
                for (j, pole) in row.iter().enumerate() {
                    let (v_val, v_slp) = (v_values[j], v_slopes[j]);
                    let weight = pole.weight.get();
                    if u_val != 0.0 && v_val != 0.0 {
                        base_pass.add([u_val, v_val], weight, pole.point);
                    }
                    if u_slp != 0.0 && v_val != 0.0 {
                        u_pass.add([u_slp, v_val], weight, pole.point);
                    }
                    if u_val != 0.0 && v_slp != 0.0 {
                        v_pass.add([u_val, v_slp], weight, pole.point);
                    }
                }
            }
            let (base_lanes, _) = base_pass.finish_lanes();
            let base = base_pass.settle_rational(
                base_lanes,
                rows_slice,
                columns.clone(),
                u_values,
                v_values,
            );
            let point = finite_lanes(base.project(base, &[])?).ok()?;
            let (u_lanes, _) = u_pass.finish_lanes();
            let (v_lanes, _) = v_pass.finish_lanes();
            let u =
                u_pass.settle_rational(u_lanes, rows_slice, columns.clone(), u_slopes, v_values);
            let v =
                v_pass.settle_rational(v_lanes, rows_slice, columns.clone(), u_values, v_slopes);
            let du = finite_lanes(u.project(base, &[(u, point)])?).ok()?;
            let dv = finite_lanes(v.project(base, &[(v, point)])?).ok()?;

            if !scratch.can_pay(bases.curvature_work()) {
                return None;
            }
            let mut uu_pass = LanePass::default();
            let mut uv_pass = LanePass::default();
            let mut vv_pass = LanePass::default();
            for (i, row) in rows_slice.iter().enumerate() {
                let (u_val, u_slp, u_crv) = (u_values[i], u_slopes[i], u_curvatures[i]);
                if u_val == 0.0 && u_slp == 0.0 && u_crv == 0.0 {
                    continue;
                }
                let row = &row[columns.clone()];
                for (j, pole) in row.iter().enumerate() {
                    let (v_val, v_slp, v_crv) = (v_values[j], v_slopes[j], v_curvatures[j]);
                    let weight = pole.weight.get();
                    if u_crv != 0.0 && v_val != 0.0 {
                        uu_pass.add([u_crv, v_val], weight, pole.point);
                    }
                    if u_slp != 0.0 && v_slp != 0.0 {
                        uv_pass.add([u_slp, v_slp], weight, pole.point);
                    }
                    if u_val != 0.0 && v_crv != 0.0 {
                        vv_pass.add([u_val, v_crv], weight, pole.point);
                    }
                }
            }
            let (uu_lanes, uu_replays) = uu_pass.finish_lanes();
            let (uv_lanes, uv_replays) = uv_pass.finish_lanes();
            let (vv_lanes, vv_replays) = vv_pass.finish_lanes();
            let sum_work = if charged {
                let n = u_values.len().checked_mul(v_values.len())?;
                (15_usize + uu_replays + uv_replays + vv_replays).checked_mul(n)?
            } else {
                0
            };
            let needed_work = bases.curvature_work().checked_add(sum_work)?;
            if !scratch.can_pay(needed_work) {
                return None;
            }
            let uu = uu_pass.settle_rational(
                uu_lanes,
                rows_slice,
                columns.clone(),
                u_curvatures,
                v_values,
            );
            let uv =
                uv_pass.settle_rational(uv_lanes, rows_slice, columns.clone(), u_slopes, v_slopes);
            let vv = vv_pass.settle_rational(vv_lanes, rows_slice, columns, u_values, v_curvatures);
            pay_at_once(scratch, needed_work)?;
            (base, point, u, v, du, dv, uu, uv, vv)
        }
    };

    let result = scratch.settle((|| {
        let non_finite = EvaluationFailure::NonFinite(());
        let lane = |sum: Homogeneous, corrections: &[(Homogeneous, [FiniteReal; 3])]| {
            finite_lanes(sum.project(base, corrections).ok_or(non_finite)?).map_err(|_| non_finite)
        };
        Ok([
            lane(uu, &[(uu, point), (u, du), (u, du)])?,
            lane(uv, &[(uv, point), (u, dv), (v, du)])?,
            lane(vv, &[(vv, point), (v, dv), (v, dv)])?,
        ])
    })());
    Some(result)
}

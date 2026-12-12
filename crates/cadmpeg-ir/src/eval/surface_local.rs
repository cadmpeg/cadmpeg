// SPDX-License-Identifier: Apache-2.0
//! NURBS surface evaluation at a parameter: the local spans, bases and base
//! sum, the point, and the first and second partials, by [`super::fast_nurbs`]
//! where it accepts them and by the exact path otherwise.

use super::admission;
use super::basis;
use super::decode;
use super::fast_nurbs;
use super::rational::{finite_lanes, Homogeneous};
use super::{
    finite_point, finite_vector, nurbs_surface_partials_evaluation_cost, pay_at_once,
    periodic_parameter, EvaluationFailure, SurfaceFirstOrder, SurfaceJet,
};
use crate::geometry::nurbs::NurbsSurface;
use crate::math::Point3;
use crate::scalar::{FiniteReal, NonZeroReal};
use crate::units::FinitePoint3;

/// A tensor-product NURBS surface at a parameter: its spans, its bases and
/// its homogeneous base sum, with its finite point.
pub(super) struct NurbsSurfaceLocal<'a> {
    pub(super) surface: &'a NurbsSurface,
    degrees: [usize; 2],
    spans: [usize; 2],
    parameters: [f64; 2],
    bases: [decode::SupportValues<f64>; 2],
    /// `None` for a point that [`fast_nurbs`] formed; the exact path forms
    /// the base sum again where it needs it.
    base: Option<Homogeneous>,
    pub(super) point: [FiniteReal; 3],
}

/// The first partials of a NURBS surface at a parameter: the base sum and
/// point they correct, the derivative bases, the homogeneous derivative sums
/// and the finite lanes.
pub(super) struct NurbsSurfaceFirstPartials {
    base: Homogeneous,
    point: [FiniteReal; 3],
    bases: [decode::SupportValues<f64>; 2],
    sums: [Homogeneous; 2],
    pub(super) lanes: [[FiniteReal; 3]; 2],
}

/// The homogeneous sum of a NURBS surface's poles local to `spans`, blended
/// by `u_values` along `u` and `v_values` along `v`. A missing pole and a
/// value that is not finite leave no sum.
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

/// The terms of [`nurbs_local_sum`] in `u`-major order: each blend pair with
/// its pole's weight and position. Its size hint is that of a row-by-row
/// traversal, so the sum charges its work at the same terms.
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
            // An empty `v` window yields no term in any row.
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
        // A row is drawn when its first term is; `at` names the next term.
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
    /// The exact path's base sum and point. A point that [`fast_nurbs`]
    /// formed has paid for that sum, so it is formed again without a charge.
    fn exact_base(&self) -> Option<(Homogeneous, [FiniteReal; 3])> {
        if let Some(base) = self.base {
            return Some((base, self.point));
        }
        let base = self.sum(&unpaid_scratch(), &self.bases[0], &self.bases[1])?;
        let point = finite_lanes(base.project(base, &[])?).ok()?;
        Some((base, point))
    }

    /// The homogeneous sum of the local poles blended by `u_values` along
    /// `u` and `v_values` along `v`.
    fn sum(
        &self,
        scratch: &decode::Scratch<'_, '_>,
        u_values: &[f64],
        v_values: &[f64],
    ) -> Option<Homogeneous> {
        nurbs_local_sum(
            scratch,
            self.surface,
            self.degrees,
            self.spans,
            u_values,
            v_values,
        )
    }

    /// The first partials, or why they have none. At the finite point over
    /// finite knots, a derivative basis that is absent, a sum that is absent
    /// and a projection that is absent or overflows each left the finite
    /// range.
    pub(super) fn first(
        &self,
        scratch: &decode::Scratch<'_, '_>,
    ) -> Result<NurbsSurfaceFirstPartials, EvaluationFailure<()>> {
        scratch.settle((|| {
            let non_finite = EvaluationFailure::NonFinite(());
            let knots = [self.surface.u_knots(), self.surface.v_knots()];

            let derivative = |axis: usize| {
                basis::bspline_basis_derivative(
                    scratch,
                    knots[axis],
                    self.degrees[axis],
                    self.spans[axis],
                    self.parameters[axis],
                )
                .ok_or_else(|| scratch.failure(non_finite))
            };
            let (base, point) = self.exact_base().ok_or(non_finite)?;
            let bases = [derivative(0)?, derivative(1)?];
            let u = self
                .sum(scratch, &bases[0], &self.bases[1])
                .ok_or(non_finite)?;
            let v = self
                .sum(scratch, &self.bases[0], &bases[1])
                .ok_or(non_finite)?;
            let lane = |sum: Homogeneous| {
                finite_lanes(sum.project(base, &[(sum, point)]).ok_or(non_finite)?)
                    .map_err(|_| non_finite)
            };
            let lanes = [lane(u)?, lane(v)?];
            Ok(NurbsSurfaceFirstPartials {
                base,
                point,
                bases,
                sums: [u, v],
                lanes,
            })
        })())
    }

    /// The second partials over `first`, or why they have none, in the terms
    /// of [`Self::first`].
    pub(super) fn second(
        &self,
        scratch: &decode::Scratch<'_, '_>,
        first: &NurbsSurfaceFirstPartials,
    ) -> Result<[[FiniteReal; 3]; 3], EvaluationFailure<()>> {
        scratch.settle((|| {
            let non_finite = EvaluationFailure::NonFinite(());
            let knots = [self.surface.u_knots(), self.surface.v_knots()];

            let second = |axis: usize| {
                basis::bspline_basis_second_derivative(
                    scratch,
                    knots[axis],
                    self.degrees[axis],
                    self.spans[axis],
                    self.parameters[axis],
                )
                .ok_or_else(|| scratch.failure(non_finite))
            };
            let (base, point) = (first.base, first.point);
            let [u_second, v_second] = [second(0)?, second(1)?];
            let [u, v] = first.sums;
            let [du, dv] = first.lanes;
            let uu = self
                .sum(scratch, &u_second, &self.bases[1])
                .ok_or(non_finite)?;
            let uv = self
                .sum(scratch, &first.bases[0], &first.bases[1])
                .ok_or(non_finite)?;
            let vv = self
                .sum(scratch, &self.bases[0], &v_second)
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
}

/// A tensor-product NURBS surface at `(u, v)`, or why it has no finite
/// point there.
///
/// A basis that leaves the finite range reaches no coordinate, and each
/// coordinate reads NaN; a projection that overflows carries each coordinate
/// it reached. A parameter that is not finite, a knot vector or pole net that
/// states no span at the parameter, and a zero weight sum have no value.
pub(super) fn nurbs_surface_local<'a>(
    scratch: &decode::Scratch<'_, '_>,
    surface: &'a NurbsSurface,
    u_at: f64,
    v_at: f64,
) -> Result<NurbsSurfaceLocal<'a>, EvaluationFailure<Point3>> {
    let result =
        nurbs_surface_parameters(surface, u_at, v_at).and_then(
            |at| match fast_nurbs_surface_local(scratch, surface, at) {
                Some(local) => Ok(local),
                None => nurbs_surface_local_exact(scratch, surface, at),
            },
        );
    scratch.settle(result)
}

/// [`nurbs_surface_local`] as the exact path forms it, at parameters that
/// [`nurbs_surface_parameters`] mapped.
fn nurbs_surface_local_exact<'a>(
    scratch: &decode::Scratch<'_, '_>,
    surface: &'a NurbsSurface,
    at: [f64; 2],
) -> Result<NurbsSurfaceLocal<'a>, EvaluationFailure<Point3>> {
    scratch.settle(nurbs_surface_local_unsettled(scratch, surface, at))
}

/// [`nurbs_surface_local`] as [`fast_nurbs`] forms it, with the exact path's
/// charges paid at once; `None` leaves the evaluation, uncharged, to the
/// exact path.
fn fast_nurbs_surface_local<'a>(
    scratch: &decode::Scratch<'_, '_>,
    surface: &'a NurbsSurface,
    at: [f64; 2],
) -> Option<NurbsSurfaceLocal<'a>> {
    if !fast_nurbs::enabled() {
        return None;
    }
    let lanes =
        fast_nurbs::surface_lanes::<0>(surface, at, scratch.admission.counted_work().is_some())?;
    pay_at_once(scratch, lanes.point_work)?;
    Some(fast_nurbs_local(surface, at, &lanes))
}

/// A scratch that charges nothing, for work that a fast evaluation has paid.
fn unpaid_scratch() -> decode::Scratch<'static, 'static> {
    decode::Scratch::new(admission::EvaluationAdmission::Standard)
}


fn fast_nurbs_local<'a>(
    surface: &'a NurbsSurface,
    at: [f64; 2],
    lanes: &fast_nurbs::SurfaceLanes,
) -> NurbsSurfaceLocal<'a> {
    let support = |basis: &fast_nurbs::AxisBasis| {
        let values = basis.values();
        let mut inline = [0.0; decode::INLINE_SUPPORT];
        inline[..values.len()].copy_from_slice(values);
        decode::SupportValues::Inline {
            values: inline,
            len: values.len(),
        }
    };
    let [u_basis, v_basis] = &lanes.bases;
    NurbsSurfaceLocal {
        surface,
        degrees: [u_basis.values().len() - 1, v_basis.values().len() - 1],
        spans: [u_basis.span, v_basis.span],
        parameters: at,
        bases: [support(u_basis), support(v_basis)],
        base: None,
        point: lanes.point,
    }
}

/// The parameters of a NURBS surface evaluation, mapped into a periodic
/// direction's domain.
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

fn nurbs_surface_local_unsettled<'a>(
    scratch: &decode::Scratch<'_, '_>,
    surface: &'a NurbsSurface,
    [u_at, v_at]: [f64; 2],
) -> Result<NurbsSurfaceLocal<'a>, EvaluationFailure<Point3>> {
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
    // At a finite parameter over finite knots, the basis is absent or not
    // finite only where one of its terms left the finite range.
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
    Ok(NurbsSurfaceLocal {
        surface,
        degrees,
        spans,
        parameters: [u_at, v_at],
        bases: [u_basis, v_basis],
        base: Some(base),
        point,
    })
}

/// A NURBS surface's point and first partials at `(u, v)`, the partials with
/// their own outcome, or why the point has none.
pub(super) fn nurbs_surface_first_order(
    scratch: &decode::Scratch<'_, '_>,
    surface: &NurbsSurface,
    u_at: f64,
    v_at: f64,
) -> Result<SurfaceFirstOrder, EvaluationFailure<Point3>> {
    scratch
        .admission
        .independent_cost(nurbs_surface_partials_evaluation_cost(surface))?;
    let result = nurbs_surface_parameters(surface, u_at, v_at).and_then(|at| {
        if fast_nurbs::enabled() {
            let charged = scratch.admission.counted_work().is_some();
            if let Some(lanes) = fast_nurbs::surface_lanes::<1>(surface, at, charged) {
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
                    return Ok(fast_nurbs_local(surface, at, &lanes).first_order_exact(scratch));
                }
            }
        }
        nurbs_surface_local_exact(scratch, surface, at).map(|local| local.first_order(scratch))
    });
    scratch.settle(result)
}

impl NurbsSurfaceLocal<'_> {
    /// The point with its first partials.
    pub(super) fn first_order(&self, scratch: &decode::Scratch<'_, '_>) -> SurfaceFirstOrder {
        match self.fast_first(scratch) {
            Some(first) => SurfaceFirstOrder {
                point: finite_point(self.point),
                first: Ok(first.map(finite_vector)),
            },
            None => self.first_order_exact(scratch),
        }
    }

    /// The first partials as [`fast_nurbs`] forms them at a point it formed,
    /// with the exact path's charges for them paid at once; `None` charges
    /// nothing.
    fn fast_first(&self, scratch: &decode::Scratch<'_, '_>) -> Option<[[FiniteReal; 3]; 2]> {
        if self.base.is_some() || !fast_nurbs::enabled() {
            return None;
        }
        let charged = scratch.admission.counted_work().is_some();
        let (first, work) =
            fast_nurbs::surface_lanes::<1>(self.surface, self.parameters, charged)?.first?;
        pay_at_once(scratch, work)?;
        Some(first)
    }

    /// [`Self::first_order`] with the partials the exact path forms.
    fn first_order_exact(&self, scratch: &decode::Scratch<'_, '_>) -> SurfaceFirstOrder {
        SurfaceFirstOrder {
            point: finite_point(self.point),
            first: self
                .first(scratch)
                .map(|first| first.lanes.map(finite_vector)),
        }
    }
}


/// A NURBS surface's point with its first and second partials at `(u, v)`,
/// each order with its own outcome, or why the point has none.
pub(super) fn nurbs_surface_jet(
    scratch: &decode::Scratch<'_, '_>,
    surface: &NurbsSurface,
    u_at: f64,
    v_at: f64,
) -> Result<SurfaceJet, EvaluationFailure<Point3>> {
    scratch
        .admission
        .independent_cost(nurbs_surface_partials_evaluation_cost(surface))?;
    let result = nurbs_surface_parameters(surface, u_at, v_at).and_then(|at| {
        if let Some(jet) = fast_nurbs_surface_jet(scratch, surface, at) {
            return Ok(jet);
        }
        nurbs_surface_local_exact(scratch, surface, at).map(|local| local.jet_exact(scratch))
    });
    scratch.settle(result)
}

/// [`nurbs_surface_jet`] as [`fast_nurbs`] forms it, each order it accepts
/// with the exact path's charges paid at once; `None` leaves the
/// evaluation, uncharged, to the exact path.
fn fast_nurbs_surface_jet(
    scratch: &decode::Scratch<'_, '_>,
    surface: &NurbsSurface,
    at: [f64; 2],
) -> Option<SurfaceJet> {
    if !fast_nurbs::enabled() {
        return None;
    }
    let charged = scratch.admission.counted_work().is_some();
    let lanes = fast_nurbs::surface_lanes::<2>(surface, at, charged)?;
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
    let local = fast_nurbs_local(surface, at, &lanes);
    if let Some((first, first_work)) = lanes.first {
        if pay_at_once(scratch, lanes.point_work + first_work).is_some() {
            // The second partials correct the exact path's first partials,
            // whose work the fast partials have paid.
            let second = local
                .first(&unpaid_scratch())
                .and_then(|exact| local.second(scratch, &exact));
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
    /// The point with its first and second partials as the exact path forms
    /// them.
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

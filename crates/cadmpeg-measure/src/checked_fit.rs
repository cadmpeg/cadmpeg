// SPDX-License-Identifier: Apache-2.0
//! A fitted carrier with an error that this crate observed.
//!
//! Measurement judges what the writers make, and the writers fit procedural
//! surfaces with the same code. The error that the fit states for itself is
//! therefore not evidence. A [`CheckedFit`] compares the fit with the surface
//! at points that the fit never saw.

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::approximation::Approximator;
use cadmpeg_ir::eval::decode::nurbs_surface_point;
use cadmpeg_ir::eval::{finite_or_refusal, model_surface_point_by_id};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::index::ModelIndex;

/// The places in each knot span at which a fit is checked. The fit itself is
/// accepted at 0, 1/8, 1/2, 7/8 and 1; these lie in the middle of the two
/// widest gaps.
const CHECKS: [f64; 2] = [0.3125, 0.6875];

pub(crate) struct CheckedFit {
    geometry: SolvedSurfaceGeometry,
    error: f64,
}

impl CheckedFit {
    /// The fit of `surface`. `None` where there is none, or where the surface
    /// has no point at a check.
    pub(crate) fn of(
        ctx: &DecodeContext<'_>,
        index: &ModelIndex<'_>,
        approximator: &mut Approximator<'_>,
        surface: &SurfaceId,
    ) -> Result<Option<Self>, ResourceLimit> {
        let free_form = approximator.free_form_blend_fits().0;
        let analytic = approximator.analytic_blend_fits().0;
        let Some(geometry) = approximator.surface(surface.as_str()) else {
            return Ok(None);
        };
        let stated = if approximator.free_form_blend_fits().0 > free_form {
            approximator.free_form_blend_fits().1
        } else if approximator.analytic_blend_fits().0 > analytic {
            approximator.analytic_blend_fits().1
        } else {
            approximator.residual_limit()
        };
        Self::checked(ctx, index, surface, geometry, stated)
    }

    fn checked(
        ctx: &DecodeContext<'_>,
        index: &ModelIndex<'_>,
        surface: &SurfaceId,
        geometry: SolvedSurfaceGeometry,
        stated: f64,
    ) -> Result<Option<Self>, ResourceLimit> {
        let SolvedSurfaceGeometry::Nurbs(fit) = &geometry else {
            return Ok(None);
        };
        let Some(observed) = largest_miss(ctx, index, surface, fit)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            geometry,
            error: stated.max(observed),
        }))
    }

    /// The same points under another parameterization.
    pub(crate) fn reparameterized(
        self,
        change: impl FnOnce(SolvedSurfaceGeometry) -> Result<SolvedSurfaceGeometry, ResourceLimit>,
    ) -> Result<Self, ResourceLimit> {
        Ok(Self {
            geometry: change(self.geometry)?,
            error: self.error,
        })
    }

    pub(crate) const fn geometry(&self) -> &SolvedSurfaceGeometry {
        &self.geometry
    }

    /// The largest distance between the fit and the surface, stated or
    /// observed, in model length units.
    pub(crate) const fn error(&self) -> f64 {
        self.error
    }

    #[cfg(test)]
    pub(crate) const fn stated(geometry: SolvedSurfaceGeometry, error: f64) -> Self {
        Self { geometry, error }
    }
}

fn largest_miss(
    ctx: &DecodeContext<'_>,
    index: &ModelIndex<'_>,
    surface: &SurfaceId,
    fit: &NurbsSurface,
) -> Result<Option<f64>, ResourceLimit> {
    let mut largest = 0.0_f64;
    for u in checks(fit.u_knots().as_slice()) {
        for v in checks(fit.v_knots().as_slice()) {
            let exact =
                model_surface_point_by_id(EvaluationAdmission::Decode(ctx), index, surface, u, v);
            let (Some(exact), Some(fitted)) = (
                finite_or_refusal(exact)?,
                finite_or_refusal(nurbs_surface_point(ctx, fit, u, v))?,
            ) else {
                return Ok(None);
            };
            largest = largest.max(fitted.get().distance(exact.get()));
        }
    }
    Ok(Some(largest))
}

fn checks(knots: &[f64]) -> impl Iterator<Item = f64> + '_ {
    knots
        .windows(2)
        .filter(|span| span[0] < span[1])
        .flat_map(|span| CHECKS.map(|along| (span[1] - span[0]).mul_add(along, span[0])))
}

#[cfg(test)]
mod tests;

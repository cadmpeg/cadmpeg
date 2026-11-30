// SPDX-License-Identifier: Apache-2.0
//! Support contexts of a curve whose solved parameter `t` is replaced by `-t`.

use super::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use super::pcurve::{LinePcurve, PcurveGeometry};
use super::procedural_curves::{DirectedParameterRange, ProceduralCurveDefinition, SupportPcurve};
use super::revision_forms::RevisionCacheForm;
use super::surface_curves::{
    CacheFirstCurveForm, CacheFirstCurveParameterization, SpringLayout, SurfaceCurveFamily,
    SurfaceCurveTail,
};
use crate::math::Point2;
use crate::scalar::FiniteReal;
use crate::topology::ParameterInterval;

impl ProceduralCurveDefinition {
    /// Restate the support context of an intersection, three-surface
    /// intersection, two-sided offset, silhouette, surface-offset,
    /// surface-curve, or cache-first spring definition on the reversed solved
    /// parameter `-t`, as its reversed solved cache is, together with the
    /// solved-curve bounds of a cache-first form. A surface offset swaps its
    /// base endpoints and keeps its base ranges, shift, and scale as stored;
    /// a three-surface intersection keeps its selector. Other definitions are unchanged.
    ///
    /// `None` when the context holds a pcurve that has no reversed form; the
    /// definition is then unchanged.
    pub fn reverse_support_contexts(&mut self) -> Option<()> {
        match self {
            Self::Intersection { context, .. } => *context = context.reversed_about_zero()?,
            Self::SurfaceCurve { family, .. } => family.reverse_about_zero()?,
            Self::ThreeSurfaceIntersection(payload) => payload.reverse_about_zero()?,
            Self::TwoSidedOffset(payload) => payload.reverse_about_zero()?,
            Self::Silhouette(payload) => payload.reverse_about_zero()?,
            Self::SurfaceOffset(payload) => payload.reverse_about_zero()?,
            Self::Spring(payload)
                if matches!(payload.layout(), SpringLayout::CacheFirst { .. }) =>
            {
                payload.reverse_cache_first_about_zero()?;
            }
            _ => {}
        }
        Some(())
    }
}

impl SurfaceCurveFamily {
    fn reverse_about_zero(&mut self) -> Option<()> {
        let context = self.context().reversed_about_zero()?;
        match self {
            Self::Blend { context: own, tail }
            | Self::SurfaceConstrained { context: own, tail }
            | Self::Skin { context: own, tail } => {
                let form = tail.as_ref().map(|tail| tail.form.reversed_about_zero());
                *own = context;
                if let (Some(tail), Some(form)) = (tail.as_mut(), form) {
                    tail.form = form;
                }
            }
            Self::Parametric { context: own, tail } => {
                let form = tail.as_ref().map(|tail| tail.form.reversed_about_zero());
                *own = context;
                if let (Some(tail), Some(form)) = (tail.as_mut(), form) {
                    tail.form = form;
                }
            }
        }
        Some(())
    }
}

/// The solved-curve bounds of a cache-first form on the reversed parameter.
pub(super) fn reverse_cache_first_form(form: &mut CacheFirstCurveForm<FiniteReal>) {
    reverse_solved_bounds(&mut form.solved_range, &mut form.cache);
}

/// The solved-curve interval endpoints and the form-2 parameter interval of
/// a cache-first layout on the reversed parameter.
fn reverse_solved_bounds(
    solved_range: &mut [Option<FiniteReal>; 2],
    cache: &mut RevisionCacheForm<CacheFirstCurveParameterization<FiniteReal>>,
) {
    *solved_range = reversed_bounds(*solved_range);
    if let RevisionCacheForm::Parameterization(CacheFirstCurveParameterization {
        interval, ..
    }) = cache
    {
        *interval = reversed_bounds(*interval);
    }
}

impl SurfaceCurveTail {
    fn reversed_about_zero(&self) -> Self {
        let mut reversed = self.clone();
        reverse_solved_bounds(&mut reversed.solved_range, &mut reversed.cache);
        reversed
    }
}

impl IntcurveSupportContext {
    /// This context on the reversed solved parameter `-t`: the interval
    /// `[t0, t1]` becomes `[-t1, -t0]`, each discontinuity array is negated
    /// in reversed order, and each pcurve is traversed as `-t`.
    ///
    /// `None` when a pcurve has no reversed form.
    #[must_use]
    pub fn reversed_about_zero(&self) -> Option<Self> {
        let [start, end] = self.parameter_range.endpoints();
        let parameter_range = ParameterInterval::new([-end, -start]).ok()?;
        let sides = [
            reversed_side(&self.sides[0])?,
            reversed_side(&self.sides[1])?,
        ];
        let discontinuities = self.discontinuities.clone().map(|lanes| {
            lanes.map(|values| values.into_iter().rev().map(FiniteReal::negated).collect())
        });
        Some(Self {
            sides,
            parameter_range,
            discontinuities,
        })
    }
}

pub(super) fn reversed_side(side: &IntcurveSupportSide) -> Option<IntcurveSupportSide> {
    let pcurve = match &side.pcurve {
        None => None,
        Some(pcurve) => Some(SupportPcurve {
            geometry: reversed_pcurve(&pcurve.geometry)?,
            parameter_range: match pcurve.parameter_range {
                None => None,
                Some(range) => {
                    let [start, end] = range.endpoints();
                    Some(DirectedParameterRange::new([-end, -start]).ok()?)
                }
            },
        }),
    };
    Some(IntcurveSupportSide {
        surface: side.surface.clone(),
        pcurve,
    })
}

/// The same parameter-space curve traversed as `-t`.
fn reversed_pcurve(geometry: &PcurveGeometry) -> Option<PcurveGeometry> {
    Some(match geometry {
        PcurveGeometry::Nurbs { nurbs } => {
            let mut nurbs = nurbs.clone();
            nurbs.reverse_parameterization();
            PcurveGeometry::Nurbs { nurbs }
        }
        PcurveGeometry::Line(line) => {
            let direction = line.direction().as_raw();
            PcurveGeometry::Line(
                LinePcurve::try_new(line.origin().get(), Point2::new(-direction.u, -direction.v))
                    .ok()?,
            )
        }
        PcurveGeometry::Circle(circle) => PcurveGeometry::Circle(circle.reversed_about_zero()),
        PcurveGeometry::Harmonic(harmonic) => {
            PcurveGeometry::Harmonic(harmonic.reversed_about_zero())
        }
        PcurveGeometry::Ellipse(ellipse) => PcurveGeometry::Ellipse(ellipse.reversed_about_zero()),
        PcurveGeometry::Parabola(parabola) => {
            PcurveGeometry::Parabola(parabola.reversed_about_zero())
        }
        PcurveGeometry::Hyperbola(hyperbola) => {
            PcurveGeometry::Hyperbola(hyperbola.reversed_about_zero())
        }
        _ => return None,
    })
}

pub(super) fn reversed_bounds(bounds: [Option<FiniteReal>; 2]) -> [Option<FiniteReal>; 2] {
    let [start, end] = bounds;
    [end.map(FiniteReal::negated), start.map(FiniteReal::negated)]
}

#[cfg(test)]
mod tests;

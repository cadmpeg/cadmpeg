// SPDX-License-Identifier: Apache-2.0
//! Support contexts of payload constructions on the reversed parameter `-t`.

use super::super::support_reversal::{reverse_cache_first_form, reversed_side};
use super::{
    DeformableCurveConstruction, ProjectionCurvePayload, SilhouetteCurveConstruction,
    SpringCurvePayload, SurfaceOffsetCurveConstruction, ThreeSurfaceIntersectionCurvePayload,
    TwoSidedOffsetCurveConstruction,
};
use crate::geometry::legacy_cache::CacheContract;
use crate::geometry::surface_curves::{SpringLayout, SpringPcurve};

impl SpringCurvePayload {
    pub(crate) fn reverse_about_zero(&mut self) -> Option<()> {
        match &mut self.layout {
            SpringLayout::CacheFirst { context, form } => {
                let reversed = context.reversed_about_zero()?;
                *context = reversed.clone();
                self.context = reversed;
                reverse_cache_first_form(form);
                Some(())
            }
            SpringLayout::ContextFirst {
                first_pcurve,
                second_pcurve,
                parameter_range,
                discontinuities,
                ..
            } => {
                let reversed = self.context.reversed_about_zero()?;
                let new_range = *reversed.parameter_range();
                let new_disc = reversed.discontinuities()?.clone();
                if let SpringPcurve::Pcurve(pcurve) = first_pcurve.as_mut() {
                    if let Some(rev) = &reversed.sides()[0].pcurve {
                        *pcurve = rev.geometry.clone();
                    }
                }
                if let Some(pcurve) = second_pcurve.as_mut() {
                    if let Some(rev) = &reversed.sides()[1].pcurve {
                        *pcurve = rev.geometry.clone();
                    }
                }
                *parameter_range = new_range;
                *discontinuities = new_disc;
                self.context = reversed;
                Some(())
            }
        }
    }
}

impl ProjectionCurvePayload {
    pub(crate) fn reverse_about_zero(&mut self) -> Option<()> {
        self.context = self.context.reversed_about_zero()?;
        Some(())
    }
}

impl DeformableCurveConstruction {
    pub(crate) fn reverse_about_zero(&mut self) -> Option<()> {
        self.context = self.context.reversed_about_zero()?;
        reverse_cache_first_form(&mut self.cache_first);
        Some(())
    }
}

impl ThreeSurfaceIntersectionCurvePayload {
    pub(crate) fn reverse_about_zero(&mut self) -> Option<()> {
        let context = self.context.reversed_about_zero()?;
        let third = reversed_side(&self.third)?;
        self.context = context;
        self.third = third;
        Some(())
    }
}

impl TwoSidedOffsetCurveConstruction {
    pub(crate) fn reverse_about_zero(&mut self) -> Option<()> {
        self.context = self.context.reversed_about_zero()?;
        Some(())
    }
}

impl SilhouetteCurveConstruction {
    pub(crate) fn reverse_about_zero(&mut self) -> Option<()> {
        self.context = self.context.reversed_about_zero()?;
        Some(())
    }
}

impl SurfaceOffsetCurveConstruction {
    pub(crate) fn reverse_about_zero(&mut self) -> Option<()> {
        self.context = self.context.reversed_about_zero()?;
        self.base_endpoints.reverse();
        if let Some(CacheContract::Revision { form }) = &mut self.cache {
            reverse_cache_first_form(form);
        }
        Some(())
    }
}

#[cfg(test)]
mod tests;

// SPDX-License-Identifier: Apache-2.0
//! Pole scaling shared by admitted NURBS curves and surfaces.

use super::{NurbsCurve, NurbsError, NurbsSurface, PoleStorage};
use crate::scalar::FinitePoint3;

fn scale_pole_storage(
    storage: &mut impl PoleStorage<FinitePoint3>,
    scale: crate::scalar::PositiveReal,
) -> Result<(), NurbsError> {
    let scaled = |point: FinitePoint3| {
        point.scaled(scale).ok_or_else(|| {
            NurbsError::Structure("control_points contains a non-finite point".to_owned())
        })
    };
    storage.for_each_point(|_, point| scaled(point).map(drop))?;
    storage.for_each_point_mut(|_, point| {
        *point = scaled(*point)?;
        Ok(())
    })
}

impl NurbsCurve {
    pub(crate) fn scale_points(
        &mut self,
        scale: crate::scalar::PositiveReal,
    ) -> Result<(), NurbsError> {
        scale_pole_storage(
            &mut std::sync::Arc::make_mut(&mut self.0.inner).poles,
            scale,
        )
    }
}

impl NurbsSurface {
    pub(crate) fn scale_points(
        &mut self,
        scale: crate::scalar::PositiveReal,
    ) -> Result<(), NurbsError> {
        scale_pole_storage(&mut std::sync::Arc::make_mut(&mut self.inner).poles, scale)
    }
}

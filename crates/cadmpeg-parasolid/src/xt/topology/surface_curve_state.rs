// SPDX-License-Identifier: Apache-2.0
//! Surface-curve references and finite source tolerance.

use crate::xmt::NonNullXmt;
use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

/// The checked references and source tolerance of one curve on a surface.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "StateWire", into = "StateWire")]
pub struct SurfaceCurveState {
    surface: NonNullXmt,
    pcurve: NonNullXmt,
    original: Option<u32>,
    tolerance: FiniteReal,
}
impl SurfaceCurveState {
    pub(super) fn new(
        surface: u32,
        pcurve: u32,
        original: u32,
        tolerance: f64,
    ) -> Result<Self, &'static str> {
        let tolerance =
            FiniteReal::new(tolerance).ok_or("tolerance_to_original: must be finite")?;
        Ok(Self {
            surface: surface
                .try_into()
                .map_err(|_| "surface_xmt: must exceed one")?,
            pcurve: pcurve
                .try_into()
                .map_err(|_| "pcurve_xmt: must exceed one")?,
            original: (original != 1).then_some(original),
            tolerance,
        })
    }
    /// The non-null surface reference.
    pub fn surface(self) -> u32 {
        self.surface.into()
    }
    /// The non-null pcurve reference.
    pub fn pcurve(self) -> u32 {
        self.pcurve.into()
    }
    /// The original 3D curve, or the null reference.
    pub fn original(self) -> Option<u32> {
        self.original
    }
    /// The finite source tolerance.
    pub fn tolerance(self) -> FiniteReal {
        self.tolerance
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct StateWire {
    surface_xmt: u32,
    pcurve_xmt: u32,
    original_curve_xmt: u32,
    tolerance_to_original: f64,
}
impl From<SurfaceCurveState> for StateWire {
    fn from(state: SurfaceCurveState) -> Self {
        Self {
            surface_xmt: state.surface(),
            pcurve_xmt: state.pcurve(),
            original_curve_xmt: state.original().unwrap_or(1),
            tolerance_to_original: state.tolerance().get(),
        }
    }
}
impl TryFrom<StateWire> for SurfaceCurveState {
    type Error = &'static str;
    fn try_from(wire: StateWire) -> Result<Self, Self::Error> {
        Self::new(
            wire.surface_xmt,
            wire.pcurve_xmt,
            wire.original_curve_xmt,
            wire.tolerance_to_original,
        )
    }
}

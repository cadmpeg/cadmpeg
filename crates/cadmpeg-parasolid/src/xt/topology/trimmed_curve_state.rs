// SPDX-License-Identifier: Apache-2.0
//! Non-null trim basis and finite endpoint payloads.

use crate::precision::MM_PER_METRE;
use crate::xmt::NonNullXmt;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq)]
struct Endpoint {
    point: FinitePoint3,
    parameter: FiniteReal,
}

/// The checked basis reference and trim range of one type-133 record.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "StateWire", into = "StateWire")]
pub struct TrimmedCurveState {
    basis: NonNullXmt,
    endpoints: [Endpoint; 2],
}
impl TrimmedCurveState {
    fn new(basis: u32, points: [[f64; 3]; 2], parameters: [f64; 2]) -> Result<Self, &'static str> {
        let [Some(first), Some(second)] =
            points.map(|point| FinitePoint3::new(Point3::from(point)))
        else {
            return Err("points: trim coordinates must be finite");
        };
        let [Some(start), Some(end)] = parameters.map(FiniteReal::new) else {
            return Err("parameters: trim parameters must be finite");
        };
        Ok(Self {
            basis: basis.try_into().map_err(|_| "basis_xmt: must exceed one")?,
            endpoints: [
                Endpoint {
                    point: first,
                    parameter: start,
                },
                Endpoint {
                    point: second,
                    parameter: end,
                },
            ],
        })
    }
    pub(super) fn from_metres(
        basis: u32,
        points: [[f64; 3]; 2],
        parameters: [f64; 2],
    ) -> Result<Self, &'static str> {
        Self::new(
            basis,
            points.map(|point| point.map(|value| value * MM_PER_METRE)),
            parameters,
        )
    }
    /// The non-null basis curve reference.
    pub fn basis(self) -> u32 {
        self.basis.into()
    }
    /// The two trim endpoints in model millimetres.
    pub fn points(self) -> [[f64; 3]; 2] {
        self.endpoints.map(|endpoint| endpoint.point.get().into())
    }
    /// The two basis-curve parameters.
    pub fn parameters(self) -> [f64; 2] {
        self.endpoints.map(|endpoint| endpoint.parameter.get())
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct StateWire {
    basis_xmt: u32,
    points: [[f64; 3]; 2],
    parameters: [f64; 2],
}
impl From<TrimmedCurveState> for StateWire {
    fn from(state: TrimmedCurveState) -> Self {
        Self {
            basis_xmt: state.basis(),
            points: state.points(),
            parameters: state.parameters(),
        }
    }
}
impl TryFrom<StateWire> for TrimmedCurveState {
    type Error = &'static str;
    fn try_from(wire: StateWire) -> Result<Self, Self::Error> {
        Self::new(wire.basis_xmt, wire.points, wire.parameters)
    }
}

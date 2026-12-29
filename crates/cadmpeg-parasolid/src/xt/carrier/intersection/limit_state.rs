// SPDX-License-Identifier: Apache-2.0
//! Count-selected physical LIMIT storage (PS-17).

use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::FiniteVector;
use serde::{Deserialize, Serialize};

use super::{ChartPointLayout, TermUseForm};

/// One or two physical rows, with no empty or oversized state.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LimitRows<T> {
    /// One stored physical row.
    One([T; 1]),
    /// Two stored physical rows.
    Two([T; 2]),
}

impl<T> LimitRows<T> {
    pub(super) fn as_slice(&self) -> &[T] {
        match self {
            Self::One(rows) => rows,
            Self::Two(rows) => rows,
        }
    }

    pub(super) fn count(&self) -> u32 {
        match self {
            Self::One(_) => 1,
            Self::Two(_) => 2,
        }
    }
}

/// A finite unit tangent without changing its serialized components.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "FiniteVector<3>", into = "FiniteVector<3>")]
pub(crate) struct LimitTangent(FiniteVector<3>);

impl TryFrom<FiniteVector<3>> for LimitTangent {
    type Error = &'static str;
    fn try_from(value: FiniteVector<3>) -> Result<Self, Self::Error> {
        let [x, y, z] = value.get();
        ((x.hypot(y).hypot(z) - 1.0).abs() < super::EPS_INTERSECTION_CHART_POINTS_E9)
            .then_some(Self(value))
            .ok_or("LIMIT tangent must have unit length")
    }
}
impl From<LimitTangent> for FiniteVector<3> {
    fn from(value: LimitTangent) -> Self {
        value.0
    }
}

/// One complete extended hvec row. Only its position is a model length.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Hvec {
    /// The model-space point in millimetres.
    pub(crate) point: FiniteVector<3>,
    /// The two first-surface parameter values.
    pub(crate) u: [FiniteReal; 2],
    /// The two second-surface parameter values.
    pub(crate) v: [FiniteReal; 2],
    /// The finite unit tangent.
    pub(crate) tangent: LimitTangent,
    /// The native curve parameter.
    pub(crate) parameter: FiniteReal,
}

impl Hvec {
    fn read(stream: &[u8], at: usize) -> Option<Self> {
        let point = super::point_m(stream, at)?;
        let mut view =
            View::over_retained(stream).child(at.checked_add(24)?, at.checked_add(88)?)?;
        let u = [
            FiniteReal::new(view.f64_be()?)?,
            FiniteReal::new(view.f64_be()?)?,
        ];
        let v = [
            FiniteReal::new(view.f64_be()?)?,
            FiniteReal::new(view.f64_be()?)?,
        ];
        let tangent = LimitTangent::try_from(FiniteVector::new([
            view.f64_be()?,
            view.f64_be()?,
            view.f64_be()?,
        ])?)
        .ok()?;
        let parameter = FiniteReal::new(view.f64_be()?)?;
        Some(Self {
            point,
            u,
            v,
            tangent,
            parameter,
        })
    }
}

/// Complete physical storage; the form separately fixes its row count.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "layout", content = "hvecs", rename_all = "snake_case")]
pub enum LimitState {
    /// Three-coordinate point rows.
    Xyz3(LimitRows<FiniteVector<3>>),
    /// Extended hvec rows.
    Ext11(LimitRows<Hvec>),
}

impl LimitState {
    /// The stored row count.
    pub fn count(&self) -> u32 {
        match self {
            Self::Xyz3(rows) => rows.count(),
            Self::Ext11(rows) => rows.count(),
        }
    }

    /// The exact hard limit or singularity, never the nearby branch selector.
    pub fn point(&self) -> FiniteVector<3> {
        match self {
            Self::Xyz3(rows) => rows.as_slice()[0],
            Self::Ext11(rows) => rows.as_slice()[0].point,
        }
    }

    pub(crate) fn branch_point(&self) -> Option<FiniteVector<3>> {
        match self {
            Self::Xyz3(LimitRows::Two([_, branch])) => Some(*branch),
            Self::Ext11(LimitRows::Two([_, branch])) => Some(branch.point),
            Self::Xyz3(LimitRows::One(_)) | Self::Ext11(LimitRows::One(_)) => None,
        }
    }

    pub(super) fn read(
        stream: &[u8],
        at: usize,
        form: TermUseForm,
        layout: ChartPointLayout,
    ) -> Option<(Self, usize)> {
        let count = form.count();
        let width = match layout {
            ChartPointLayout::Xyz3 => 24,
            ChartPointLayout::Ext11 => 88,
        };
        let end = at.checked_add(width * usize::try_from(count).ok()?)?;
        stream.get(at..end)?;
        let state = match layout {
            ChartPointLayout::Xyz3 => {
                let first = super::point_m(stream, at)?;
                Self::Xyz3(if count == 1 {
                    LimitRows::One([first])
                } else {
                    LimitRows::Two([first, super::point_m(stream, at + width)?])
                })
            }
            ChartPointLayout::Ext11 => {
                let first = Hvec::read(stream, at)?;
                Self::Ext11(if count == 1 {
                    LimitRows::One([first])
                } else {
                    LimitRows::Two([first, Hvec::read(stream, at + width)?])
                })
            }
        };
        Some((state, end))
    }
}

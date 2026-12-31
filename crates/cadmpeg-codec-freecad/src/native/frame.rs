// SPDX-License-Identifier: Apache-2.0
//! Admitted placement frames.

use cadmpeg_ir::transform::ProperRigidTransform;
use cadmpeg_ir::transform::Transform;
use serde::{Deserialize, Serialize};

/// A finite right-handed orthonormal affine frame.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "[[f64; 4]; 4]", into = "[[f64; 4]; 4]")]
pub(crate) struct FiniteFrame(Transform);

impl TryFrom<[[f64; 4]; 4]> for FiniteFrame {
    type Error = String;
    fn try_from(rows: [[f64; 4]; 4]) -> Result<Self, Self::Error> {
        Transform::from_matrix(rows)
            .and_then(ProperRigidTransform::new)
            .map(Self::from)
            .ok_or_else(|| "frame must be finite, affine, and orthonormal".to_owned())
    }
}
impl From<ProperRigidTransform> for FiniteFrame {
    fn from(value: ProperRigidTransform) -> Self {
        Self(value.into())
    }
}
impl From<FiniteFrame> for [[f64; 4]; 4] {
    fn from(value: FiniteFrame) -> Self {
        value.rows()
    }
}
impl FiniteFrame {
    pub(crate) fn rows(self) -> [[f64; 4]; 4] {
        self.0.rows()
    }
    pub(crate) fn transform(self) -> Transform {
        self.0
    }
}

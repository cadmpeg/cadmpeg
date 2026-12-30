// SPDX-License-Identifier: Apache-2.0
//! Families retained by structured type-81 value relations.

use serde::{Deserialize, Serialize};

use super::ParasolidAttributeFieldValueKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::native) enum StructuredValueKind {
    Points,
    Vectors,
    Directions,
    Axes,
    Tags,
    Unicode,
}

impl From<StructuredValueKind> for ParasolidAttributeFieldValueKind {
    fn from(kind: StructuredValueKind) -> Self {
        match kind {
            StructuredValueKind::Points => Self::Points,
            StructuredValueKind::Vectors => Self::Vectors,
            StructuredValueKind::Directions => Self::Directions,
            StructuredValueKind::Axes => Self::Axes,
            StructuredValueKind::Tags => Self::Tags,
            StructuredValueKind::Unicode => Self::Unicode,
        }
    }
}

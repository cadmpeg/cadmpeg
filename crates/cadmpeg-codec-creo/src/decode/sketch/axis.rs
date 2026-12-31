// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::stated_relation::FixedCoordinate;

use crate::feature::definitions::VariableType;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::decode) enum SectionAxis {
    U,
    V,
}

impl SectionAxis {
    pub(super) const ALL: [Self; 2] = [Self::U, Self::V];
    pub(in crate::decode) const fn index(self) -> usize {
        match self {
            Self::U => 0,
            Self::V => 1,
        }
    }
    pub(super) const fn other(self) -> Self {
        match self {
            Self::U => Self::V,
            Self::V => Self::U,
        }
    }
    pub(super) fn from_variable(variable: VariableType) -> Option<Self> {
        match variable {
            VariableType::U => Some(Self::U),
            VariableType::V => Some(Self::V),
            _ => None,
        }
    }
    /// The coordinate that a `segtab` vertical/horizontal selector fixes.
    pub(in crate::decode) fn from_selector(selector: u32) -> Option<Self> {
        match selector {
            0 => Some(Self::U),
            1 => Some(Self::V),
            _ => None,
        }
    }
    /// The coordinate that a unary solver incidence of type `kind` fixes on
    /// its line.
    pub(in crate::decode) fn from_incidence(kind: u32) -> Option<Self> {
        match kind {
            1 => Some(Self::V),
            2 => Some(Self::U),
            _ => None,
        }
    }
}

impl From<SectionAxis> for FixedCoordinate {
    fn from(axis: SectionAxis) -> Self {
        match axis {
            SectionAxis::U => Self::U,
            SectionAxis::V => Self::V,
        }
    }
}

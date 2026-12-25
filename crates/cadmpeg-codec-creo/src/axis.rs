// SPDX-License-Identifier: Apache-2.0

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub(crate) const ALL: [Self; 3] = [Self::X, Self::Y, Self::Z];
    pub(crate) const fn index(self) -> usize {
        match self {
            Self::X => 0,
            Self::Y => 1,
            Self::Z => 2,
        }
    }
    pub(crate) const fn complement(self) -> [Self; 2] {
        match self {
            Self::X => [Self::Y, Self::Z],
            Self::Y => [Self::X, Self::Z],
            Self::Z => [Self::X, Self::Y],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sign {
    Positive,
    Negative,
}

impl Sign {
    pub(crate) const fn scale(self) -> f64 {
        match self {
            Self::Positive => 1.0,
            Self::Negative => -1.0,
        }
    }
    pub(crate) const fn reversed(self) -> Self {
        match self {
            Self::Positive => Self::Negative,
            Self::Negative => Self::Positive,
        }
    }
    /// The direction of a coordinate component, taking the IEEE sign bit.
    pub(crate) fn of_component(component: f64) -> Self {
        if component.is_sign_negative() {
            Self::Negative
        } else {
            Self::Positive
        }
    }
}

impl From<crate::curve::ParameterSense> for Sign {
    fn from(sense: crate::curve::ParameterSense) -> Self {
        match sense {
            crate::curve::ParameterSense::Increasing => Self::Positive,
            crate::curve::ParameterSense::Decreasing => Self::Negative,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn model_axis_complements_follow_coordinate_order() {
        for (axis, expected) in super::Axis::ALL.into_iter().zip([[1, 2], [0, 2], [0, 1]]) {
            assert_eq!(axis.complement().map(super::Axis::index), expected);
        }
    }
}

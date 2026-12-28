// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::{
    DirectionAboveEpsilon, FinitePoint2, NondegenerateImageBounds, NonzeroPoint2, UnitVector2,
    UnitVector3,
};

rewrite_scalar!([const N: usize] super::FiniteVector<N>);
rewrite_scalar!([const N: usize] super::NonzeroVector<N>);

macro_rules! one_zero_tuple {
    ($($name:ty),* $(,)?) => {
        $(
            impl crate::one_zero::OneZero for $name {
                fn one_zero(&mut self) {
                    crate::one_zero::OneZero::one_zero(&mut self.0);
                }
            }
        )*
    };
}

one_zero_tuple!(
    FinitePoint2,
    NonzeroPoint2,
    UnitVector2,
    UnitVector3,
    DirectionAboveEpsilon,
    NondegenerateImageBounds
);

impl<const N: usize> crate::one_zero::OneZero for super::FiniteVector<N> {
    fn one_zero(&mut self) {
        crate::one_zero::OneZero::one_zero(&mut self.0);
    }
}

impl<const N: usize> crate::one_zero::OneZero for super::NonzeroVector<N> {
    fn one_zero(&mut self) {
        crate::one_zero::OneZero::one_zero(&mut self.0);
    }
}

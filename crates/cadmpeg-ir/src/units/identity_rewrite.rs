// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::{
    DirectionAboveEpsilon, FinitePoint2, NondegenerateImageBounds, NonzeroPoint2,
    OrthonormalFrame3, PerpendicularUnitPlaneFrame, RightHandedUnitCoordinateFrame, UnitVector2,
    UnitVector3,
};

rewrite_scalar!(DirectionAboveEpsilon);
rewrite_scalar!(RightHandedUnitCoordinateFrame);
rewrite_scalar!(NondegenerateImageBounds);
rewrite_scalar!(PerpendicularUnitPlaneFrame);
rewrite_scalar!(FinitePoint2);
rewrite_scalar!(NonzeroPoint2);
rewrite_scalar!(OrthonormalFrame3);
rewrite_scalar!(UnitVector2);
rewrite_scalar!(UnitVector3);

impl<const N: usize> crate::schema::rewrite::typed::RewriteIdentities for super::FiniteVector<N> {
    const HAS_IDENTITY_FIELDS: bool = false;
    fn visit_identity_references(
        &self,
        _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        _visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        Ok(())
    }
    fn rewrite_identities(
        self,
        _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        _map: &mut crate::schema::rewrite::typed::IdentityMap<'_>,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        Ok(self)
    }
}
impl<const N: usize> crate::schema::rewrite::typed::RewriteIdentities for super::NonzeroVector<N> {
    const HAS_IDENTITY_FIELDS: bool = false;
    fn visit_identity_references(
        &self,
        _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        _visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        Ok(())
    }
    fn rewrite_identities(
        self,
        _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        _map: &mut crate::schema::rewrite::typed::IdentityMap<'_>,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        Ok(self)
    }
}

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

one_zero_record!(OrthonormalFrame3; {axis, reference});
one_zero_record!(PerpendicularUnitPlaneFrame; {origin, u_axis, v_axis});
one_zero_record!(RightHandedUnitCoordinateFrame; {plane, z_axis});
one_zero_record!(super::Tolerances; {linear, angular});

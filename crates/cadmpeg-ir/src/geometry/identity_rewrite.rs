// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::helix::HelixSurfaceProfile;

impl<
        const CAPACITY: usize,
        R: crate::schema::rewrite::typed::RewriteIdentities,
        V: crate::schema::rewrite::typed::RewriteIdentities,
    > crate::schema::rewrite::typed::RewriteIdentities
    for super::lofts::CompoundLoftScales<CAPACITY, R, V>
{
    fn visit_identity_references(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        self.visit_typed_references(ctx, &mut |id, _| visitor(id))
    }
    fn visit_typed_references(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        visitor: &mut dyn FnMut(
            &str,
            crate::schema::rewrite::typed::ReferenceKind,
        ) -> Result<(), cadmpeg_core::CodecError>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        self.0.visit_typed_references(ctx, visitor)
    }
    fn rewrite_identities(
        self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        map: &mut crate::schema::rewrite::typed::IdentityMap<'_>,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        self.0.rewrite_identities(ctx, map).map(Self)
    }
}

impl crate::one_zero::OneZero for HelixSurfaceProfile {
    fn one_zero(&mut self) {
        match self {
            Self::Circle(value) => crate::one_zero::OneZero::one_zero(value),
            Self::Line(value) => crate::one_zero::OneZero::one_zero(value),
        }
    }
}

impl<const N: usize, R: crate::one_zero::OneZero, V: crate::one_zero::OneZero>
    crate::one_zero::OneZero for super::lofts::CompoundLoftScales<N, R, V>
{
    fn one_zero(&mut self) {
        crate::one_zero::OneZero::one_zero(&mut self.0);
    }
}

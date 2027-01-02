// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::helix::HelixSurfaceProfile;
use crate::nodes::Go as _;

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

walks!([] HelixSurfaceProfile, this, visit => {
    match this {
        Self::Circle(value) => value.go(visit),
        Self::Line(value) => value.go(visit),
    }
});

walks!(
    [const N: usize, R: crate::nodes::Nodes, V: crate::nodes::Nodes]
    super::lofts::CompoundLoftScales<N, R, V>,
    this,
    visit => {
        let super::lofts::CompoundLoftScales(value) = this;
        value.go(visit);
    }
);

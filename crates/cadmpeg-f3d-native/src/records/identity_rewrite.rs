// SPDX-License-Identifier: Apache-2.0
//! Identity walks of the records that the merge of archive members and the
//! read of B-rep blobs hold as typed values.
//!
//! `f3z::native_ids` renames the identities of the stored native records.

macro_rules! rewrite_scalar {
    ($type:ty) => {
        impl cadmpeg_ir::schema::rewrite::typed::RewriteIdentities for $type {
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
                _map: &mut cadmpeg_ir::schema::rewrite::typed::IdentityMap<'_>,
            ) -> Result<Self, cadmpeg_core::CodecError> {
                Ok(self)
            }
        }
    };
}

macro_rules! rewrite_record {
    ($type:ty; {$($field:ident),* $(,)?}) => {
        impl cadmpeg_ir::schema::rewrite::typed::RewriteIdentities for $type {
            fn visit_identity_references(&self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>) -> Result<(), cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("walk native typed references")?;
                $(cadmpeg_ir::schema::rewrite::typed::RewriteIdentities::visit_identity_references(&self.$field, ctx, visitor)?;)*
                Ok(())
            }
            fn rewrite_identities(mut self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, map: &mut cadmpeg_ir::schema::rewrite::typed::IdentityMap<'_>) -> Result<Self, cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("rewrite native typed fields")?;
                $(self.$field = cadmpeg_ir::schema::rewrite::typed::RewriteIdentities::rewrite_identities(self.$field, ctx, map)?;)*
                Ok(self)
            }
        }
    };
}

macro_rules! rewrite_enum {
    ($type:ty; {$($variant:ident $(($($tuple:ident),*))? $({$($field:ident),*})?),* $(,)?}) => {
        impl cadmpeg_ir::schema::rewrite::typed::RewriteIdentities for $type {
            fn visit_identity_references(&self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>) -> Result<(), cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("walk native typed references")?;
                match self {
                    $(Self::$variant $(($($tuple),*))? $({$($field),*})? => {
                        $($(cadmpeg_ir::schema::rewrite::typed::RewriteIdentities::visit_identity_references($tuple, ctx, visitor)?;)*)?
                        $($(cadmpeg_ir::schema::rewrite::typed::RewriteIdentities::visit_identity_references($field, ctx, visitor)?;)*)?
                        Ok(())
                    },)*
                }
            }
            fn rewrite_identities(self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, map: &mut cadmpeg_ir::schema::rewrite::typed::IdentityMap<'_>) -> Result<Self, cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("rewrite native typed fields")?;
                match self {
                    $(Self::$variant $(($($tuple),*))? $({$($field),*})? => Ok(Self::$variant
                        $(($(cadmpeg_ir::schema::rewrite::typed::RewriteIdentities::rewrite_identities($tuple, ctx, map)?),*))?
                        $({$($field: cadmpeg_ir::schema::rewrite::typed::RewriteIdentities::rewrite_identities($field, ctx, map)?),*})?
                    ),)*
                }
            }
        }
    };
}

/// Walks a record whose text `id` and `target` alone hold identities.
macro_rules! rewrite_attached_record {
    ($type:ty) => {
        impl cadmpeg_ir::schema::rewrite::typed::RewriteIdentities for $type {
            fn visit_identity_references(
                &self,
                ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>,
            ) -> Result<(), cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("walk F3D native identity fields")?;
                visitor(&self.id)?;
                cadmpeg_ir::schema::rewrite::typed::RewriteIdentities::visit_identity_references(
                    &self.target,
                    ctx,
                    visitor,
                )
            }
            fn rewrite_identities(
                mut self,
                ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                map: &mut cadmpeg_ir::schema::rewrite::typed::IdentityMap<'_>,
            ) -> Result<Self, cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("rewrite F3D native identity fields")?;
                self.id = map.identity(&self.id)?;
                self.target =
                    cadmpeg_ir::schema::rewrite::typed::RewriteIdentities::rewrite_identities(
                        self.target,
                        ctx,
                        map,
                    )?;
                Ok(self)
            }
        }
    };
}

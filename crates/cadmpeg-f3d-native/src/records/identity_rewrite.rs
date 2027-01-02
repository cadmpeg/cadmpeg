// SPDX-License-Identifier: Apache-2.0
//! Identity walks of the records that the merge of archive members and the
//! read of B-rep blobs hold as typed values.
//!
//! `f3z::native_ids` renames the identities of the stored native records.

/// Walks a record whose text `id` and `target` alone hold identities.
macro_rules! rewrite_attached_record {
    ($type:ty) => {
        impl cadmpeg_ir::schema::rewrite::typed::RewriteIdentities for $type {
            fn visit_typed_references(
                &self,
                ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                visitor: &mut dyn FnMut(
                    &str,
                    cadmpeg_ir::schema::rewrite::typed::ReferenceKind,
                ) -> Result<(), cadmpeg_core::CodecError>,
            ) -> Result<(), cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("walk F3D native identity fields")?;
                visitor(
                    &self.id,
                    cadmpeg_ir::schema::rewrite::typed::ReferenceKind::Any,
                )?;
                cadmpeg_ir::schema::rewrite::typed::RewriteIdentities::visit_typed_references(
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

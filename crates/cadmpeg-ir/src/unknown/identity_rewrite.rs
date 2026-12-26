// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::{NativeUnknownRecord, RawRetainedBytes, UnknownRecord};

rewrite_record!(NativeUnknownRecord, []; {id, links});

rewrite_record!(UnknownRecord, []; {id, offset, retention, links}; literal {untyped});

impl crate::one_zero::OneZero for RawRetainedBytes {
    fn one_zero(&mut self) {}
}

impl crate::schema::rewrite::typed::RewriteIdentities for RawRetainedBytes {
    fn visit_identity_references(
        &self,
        _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        _visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        Ok(())
    }

    fn visit_local_members(
        &self,
        _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        _visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        Ok(())
    }

    fn rewrite_identities(
        self,
        _rewrite_context: &cadmpeg_core::decode::DecodeContext<'_>,
        _identity_map: &mut crate::schema::rewrite::typed::IdentityMap<'_>,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        Ok(self)
    }
}

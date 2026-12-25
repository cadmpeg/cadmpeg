// SPDX-License-Identifier: Apache-2.0
//! Text fields that name a native record.

use super::IdentityMap;
use cadmpeg_core::CodecError;

/// Native link fields preserve their string wire shape while owning identity semantics.
pub(crate) trait FullFidelityReference: Sized {
    fn rewrite(self, map: &mut IdentityMap<'_>) -> Result<Self, CodecError>;

    /// Visits no typed reference: the link names a native record, which the
    /// checks of the records that hold one resolve.
    fn visit(
        &self,
        _visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        Ok(())
    }
}

impl FullFidelityReference for String {
    fn rewrite(self, map: &mut IdentityMap<'_>) -> Result<Self, CodecError> {
        map.identity(&self)
    }
}

impl FullFidelityReference for crate::ids::Identity {
    fn rewrite(self, map: &mut IdentityMap<'_>) -> Result<Self, CodecError> {
        map.identity_value(self.as_str())
    }
}

impl<T: FullFidelityReference> FullFidelityReference for Option<T> {
    fn rewrite(self, map: &mut IdentityMap<'_>) -> Result<Self, CodecError> {
        self.map(|value| value.rewrite(map)).transpose()
    }
}

impl<T: FullFidelityReference> FullFidelityReference for Vec<T> {
    fn rewrite(self, map: &mut IdentityMap<'_>) -> Result<Self, CodecError> {
        let mut references = Vec::new();
        for reference in self {
            references.push(reference.rewrite(map)?);
        }
        Ok(references)
    }
}

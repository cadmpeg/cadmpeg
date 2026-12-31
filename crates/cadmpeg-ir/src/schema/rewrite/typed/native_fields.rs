// SPDX-License-Identifier: Apache-2.0
//! Text fields that name a native record.

use super::IdentityMap;
use cadmpeg_core::CodecError;

pub(crate) trait FullFidelityReference: Sized {
    fn rewrite(self, map: &mut IdentityMap<'_>) -> Result<Self, CodecError>;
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

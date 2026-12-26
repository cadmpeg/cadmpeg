// SPDX-License-Identifier: Apache-2.0
//! Nonempty type-99 field-name references.

use crate::xmt::NonNullXmt;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "Vec<NonNullXmt>")]
/// The nonempty type-99 field-name reference list.
pub struct NameReferences(Vec<NonNullXmt>);

impl Serialize for NameReferences {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl TryFrom<Vec<NonNullXmt>> for NameReferences {
    type Error = &'static str;
    fn try_from(values: Vec<NonNullXmt>) -> Result<Self, Self::Error> {
        if values.is_empty() {
            return Err("name_xmts: must contain at least one reference");
        }
        Ok(Self(values))
    }
}

impl NameReferences {
    /// Borrow the referenced name identities.
    pub fn as_slice(&self) -> &[NonNullXmt] {
        &self.0
    }
}

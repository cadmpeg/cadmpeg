// SPDX-License-Identifier: Apache-2.0
//! `TopSolid` 7 (`.TopPrt`, `.TopAsm`) and `TopSolid` 6 (`.top`) source identity.

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{TOPSOLID_V6, TOPSOLID_V7_ASM, TOPSOLID_V7_PART};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TopSolidDialect {
    V7Part,
    V7Asm,
    V6,
}

impl TopSolidDialect {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::V7Part => "topsolid:v7-part",
            Self::V7Asm => "topsolid:v7-asm",
            Self::V6 => "topsolid:v6",
        }
    }

    pub(crate) fn layers(
        self,
        declared: impl IntoIterator<Item = (NonBlankString, String)>,
    ) -> DialectLayers {
        let id = match self {
            Self::V7Part => TOPSOLID_V7_PART,
            Self::V7Asm => TOPSOLID_V7_ASM,
            Self::V6 => TOPSOLID_V6,
        };
        let mut matched = DialectMatch::admitted(id);
        for (key, value) in declared {
            if !value.is_empty() {
                matched = matched.with_declared_entry(key, &value);
            }
        }
        DialectLayers::of(matched)
    }
}

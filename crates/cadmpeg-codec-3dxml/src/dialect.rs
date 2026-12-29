// SPDX-License-Identifier: Apache-2.0
//! `3DXML` and `3DEXPERIENCE` `.3dxc` source identity.

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{ID_3DXML_3DXC, ID_3DXML_ARCHIVE, ID_3DXML_AUTHORED, ID_3DXML_XML};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ThreeDxmlDialect {
    Archive,
    Authored,
    ThreeDxc,
    Xml,
}

impl ThreeDxmlDialect {
    pub(crate) fn layers(
        self,
        declared: impl IntoIterator<Item = (NonBlankString, String)>,
    ) -> DialectLayers {
        let id = match self {
            Self::Archive => ID_3DXML_ARCHIVE,
            Self::Authored => ID_3DXML_AUTHORED,
            Self::ThreeDxc => ID_3DXML_3DXC,
            Self::Xml => ID_3DXML_XML,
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

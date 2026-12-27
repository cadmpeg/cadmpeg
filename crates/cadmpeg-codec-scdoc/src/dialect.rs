// SPDX-License-Identifier: Apache-2.0
//! `SpaceClaim` / Discovery (`scdoc`) dialect classification.

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{SCDOC_ACIS, SCDOC_DSCO, SCDOC_GENERIC, SCDOC_PARASOLID};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScdocDialect {
    Acis,
    Parasolid,
    Discovery,
    Generic,
}

impl ScdocDialect {
    pub(crate) fn classify(
        has_discovery: bool,
        application: Option<&str>,
        has_parasolid: bool,
        has_acis: bool,
    ) -> Self {
        if has_discovery
            || application.is_some_and(|app| app.to_ascii_lowercase().contains("discovery"))
        {
            return Self::Discovery;
        }
        if has_parasolid {
            return Self::Parasolid;
        }
        if has_acis {
            return Self::Acis;
        }
        Self::Generic
    }

    pub(crate) fn layers(
        self,
        declared: impl IntoIterator<Item = (NonBlankString, String)>,
    ) -> DialectLayers {
        let id = match self {
            Self::Acis => SCDOC_ACIS,
            Self::Parasolid => SCDOC_PARASOLID,
            Self::Discovery => SCDOC_DSCO,
            Self::Generic => SCDOC_GENERIC,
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

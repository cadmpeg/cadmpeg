// SPDX-License-Identifier: Apache-2.0
//! Plasticity `.plasticity` container and manifest dialect classification.

use cadmpeg_core::dialect::{DialectId, DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{
    PLASTICITY_UNKNOWN, PLASTICITY_V1_MANIFEST_2, PLASTICITY_V1_MANIFEST_2_1,
    PLASTICITY_V1_MANIFEST_2_5, PLASTICITY_V1_MANIFEST_2_8,
};

/// Recognized Plasticity container and manifest dialect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlasticityDialect {
    V1Manifest2,
    V1Manifest2_1,
    V1Manifest2_5,
    V1Manifest2_8,
    Unknown,
}

impl PlasticityDialect {
    pub(crate) fn classify(container_version: u32, manifest_version: Option<&str>) -> Self {
        if container_version != 1 {
            return Self::Unknown;
        }
        match manifest_version {
            Some("2" | "2.0") => Self::V1Manifest2,
            Some("2.1") => Self::V1Manifest2_1,
            Some("2.5") => Self::V1Manifest2_5,
            Some("2.8") => Self::V1Manifest2_8,
            _ => Self::Unknown,
        }
    }

    pub(crate) const fn id(self) -> DialectId {
        match self {
            Self::V1Manifest2 => PLASTICITY_V1_MANIFEST_2,
            Self::V1Manifest2_1 => PLASTICITY_V1_MANIFEST_2_1,
            Self::V1Manifest2_5 => PLASTICITY_V1_MANIFEST_2_5,
            Self::V1Manifest2_8 => PLASTICITY_V1_MANIFEST_2_8,
            Self::Unknown => PLASTICITY_UNKNOWN,
        }
    }

    pub(crate) const fn is_unknown(self) -> bool {
        matches!(self, Self::Unknown)
    }
}

pub(crate) fn layers(
    dialect: PlasticityDialect,
    declared: impl IntoIterator<Item = (NonBlankString, String)>,
) -> DialectLayers {
    let mut matched = if dialect.is_unknown() {
        DialectMatch::residual(dialect.id())
    } else {
        DialectMatch::admitted(dialect.id())
    };
    for (key, value) in declared {
        matched = matched.with_declared_entry(key, &value);
    }
    DialectLayers::of(matched)
}

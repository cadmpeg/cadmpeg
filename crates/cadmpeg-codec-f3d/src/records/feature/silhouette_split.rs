// SPDX-License-Identifier: Apache-2.0

use super::direction_frame::DesignDirectionFrame;
use super::scope::DesignWorkPlaneInputSelection;
use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(deserialize_carrier, DesignSilhouetteDirection, "carrier");
cadmpeg_core::named_optional_field!(
    deserialize_direction_selection,
    DesignWorkPlaneInputSelection,
    "selection"
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignSilhouetteSplit {
    pub(crate) mode_word: u32,
    /// Whether the transition of the split divides a body and adds new faces in
    /// one plane alone, which holds the outline along the direction.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) planar_cut: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_carrier"
    )]
    pub(crate) carrier: Option<DesignSilhouetteDirection>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignSilhouetteDirection {
    pub(crate) position: [FiniteReal; 3],
    pub(crate) direction: [FiniteReal; 3],
    pub(crate) reference_type: u32,
    /// Frame of the position and vector.
    #[serde(default, skip_serializing_if = "crate::history_records::is_default")]
    pub(crate) frame: DesignDirectionFrame,
    /// Selection record of the direction, when it stores one persistent identity
    /// alone.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_direction_selection"
    )]
    pub(crate) selection: Option<DesignWorkPlaneInputSelection>,
}

rewrite_native_record!(DesignSilhouetteSplit, []; { mode_word, planar_cut, carrier });
rewrite_native_record!(DesignSilhouetteDirection, []; { position, direction, reference_type });

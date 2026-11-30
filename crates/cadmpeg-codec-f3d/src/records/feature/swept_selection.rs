// SPDX-License-Identifier: Apache-2.0
//! What an extrusion or a revolution selects, by the sketches and the states
//! of the design.

use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::design::selection::SketchRegion;
use cadmpeg_ir::sketches::{SketchEntityId, SketchId};
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(deserialize_axis, AxisValue, "axis");
cadmpeg_core::named_optional_field!(deserialize_profile, DesignSelectedProfile, "profile");

/// The profile and the axis of a scope.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignSweptSelection {
    /// The profile, where it is part of a sketch.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_profile"
    )]
    pub(crate) profile: Option<DesignSelectedProfile>,
    /// The axis of a revolution, whose direction turns the profile to its
    /// stored side.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_axis"
    )]
    pub(crate) axis: Option<AxisValue>,
}

/// The part of a sketch that a profile selects.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub(crate) enum DesignSelectedProfile {
    /// The whole sketch.
    Sketch(SketchId),
    /// Regions of the sketch.
    Regions {
        sketch: SketchId,
        regions: Vec<SketchRegion>,
    },
    /// Curves of a sketch.
    Entities(Vec<SketchEntityId>),
}

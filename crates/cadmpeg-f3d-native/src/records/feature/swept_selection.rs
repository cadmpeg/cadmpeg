// SPDX-License-Identifier: Apache-2.0
//! What an extrusion or a revolution selects, by the sketches and the states
//! of the design.

use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId};
use cadmpeg_ir::design::selection::SketchRegion;
use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(deserialize_axis, AxisValue, "axis");
cadmpeg_core::named_optional_field!(deserialize_axis_sense, DesignAxisSense, "axis_sense");
cadmpeg_core::named_optional_field!(deserialize_interval, [FiniteReal; 2], "interval");
cadmpeg_core::named_optional_field!(deserialize_profile, DesignSelectedProfile, "profile");

/// The profile and the axis of a scope.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignSweptSelection {
    /// The profile, where it is part of a sketch.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_profile"
    )]
    pub profile: Option<DesignSelectedProfile>,
    /// The axis of a revolution, whose direction turns the profile to its
    /// stored side.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_axis"
    )]
    pub axis: Option<AxisValue>,
    /// What `axis` is assumed from where its selection resolves to no line, or
    /// what its direction is assumed from where the profile shows no side of it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_axis_sense"
    )]
    pub axis_sense: Option<DesignAxisSense>,
    /// Whether `axis` is the line that the axis selection stores beside its
    /// identity and that the identified entity, if any, does not state.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub axis_stored: bool,
    /// Whether the history shows the profile under an assumption.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inferred: bool,
}

/// What the assumed axis of a full turn, or the assumed direction of the axis
/// of a partial one, follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignAxisSense {
    /// The side of the axis with most of the curves that the profile selection
    /// names.
    NamedCurves,
    /// The side of the axis with most of the curves of the profile sketch.
    SketchCurves,
    /// The direction of the selected line.
    SelectedLine,
    /// The new body of a full turn.
    NewBody,
}

/// The part of a sketch that a profile selects.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum DesignSelectedProfile {
    /// The whole sketch.
    Sketch(SketchId),
    Regions(DesignSelectedRegions),
    /// Curves of a sketch.
    Entities(Vec<SketchEntityId>),
    /// Curves of a spatial sketch.
    SpatialEntities(Vec<SpatialSketchEntityId>),
    /// The curves of a spatial sketch around the selected regions, loop by
    /// loop.
    SpatialPieces(Vec<DesignSpatialProfilePiece>),
    /// Unresolved selection within a known planar sketch.
    WithinSketch(SketchId),
    /// Unresolved selection within a known spatial sketch.
    WithinSpatialSketch(SpatialSketchId),
}

/// A curve of a spatial sketch that bounds a selected region, or one piece of
/// the curve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignSpatialProfilePiece {
    pub entity: SpatialSketchEntityId,
    /// The piece, in the parameter of the carrier of the curve. `None` is the
    /// whole curve.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_interval"
    )]
    pub interval: Option<[FiniteReal; 2]>,
}

/// Regions of a sketch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignSelectedRegions {
    pub sketch: SketchId,
    pub regions: Vec<SketchRegion>,
}

/// The regions that a sketch profile operand selects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignProfileRegions {
    /// The record of the operand.
    pub record_index: u32,
    pub selected: DesignSelectedRegions,
}

/// The profile selected by one construction operand group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignGroupProfile {
    /// The record of the operand group.
    pub group_record_index: u32,
    pub selected: DesignSelectedProfile,
}

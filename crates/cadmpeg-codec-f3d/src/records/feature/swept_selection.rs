// SPDX-License-Identifier: Apache-2.0
//! What an extrusion or a revolution selects, by the sketches and the states
//! of the design.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId};
use cadmpeg_ir::design::selection::SketchRegion;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(deserialize_axis, AxisValue, "axis");
cadmpeg_core::named_optional_field!(deserialize_axis_sense, DesignAxisSense, "axis_sense");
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
    /// What the direction of `axis` is assumed from, where the profile shows
    /// no side of the axis.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_axis_sense"
    )]
    pub(crate) axis_sense: Option<DesignAxisSense>,
    /// Whether the history shows the profile under an assumption.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) inferred: bool,
}

/// What the assumed direction of the axis of a partial revolution follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignAxisSense {
    /// The side of the axis with most of the curves that the profile selection
    /// names.
    NamedCurves,
    /// The side of the axis with most of the curves of the profile sketch.
    SketchCurves,
    /// The direction of the selected line.
    SelectedLine,
}

/// The part of a sketch that a profile selects.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub(crate) enum DesignSelectedProfile {
    /// The whole sketch.
    Sketch(SketchId),
    Regions(DesignSelectedRegions),
    /// Curves of a sketch.
    Entities(Vec<SketchEntityId>),
    /// Curves of a spatial sketch.
    SpatialEntities(Vec<SpatialSketchEntityId>),
    /// Unresolved selection within a known planar sketch.
    WithinSketch(SketchId),
    /// Unresolved selection within a known spatial sketch.
    WithinSpatialSketch(SpatialSketchId),
}

/// Regions of a sketch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignSelectedRegions {
    pub(crate) sketch: SketchId,
    pub(crate) regions: Vec<SketchRegion>,
}

/// The regions that a sketch profile operand selects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignProfileRegions {
    /// The record of the operand.
    pub(crate) record_index: u32,
    pub(crate) selected: DesignSelectedRegions,
}

/// The profile selected by one construction operand group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignGroupProfile {
    /// The record of the operand group.
    pub(crate) group_record_index: u32,
    pub(crate) selected: DesignSelectedProfile,
}

rewrite_native_record!(DesignSweptSelection, []; {profile, axis});
rewrite_native_enum!(DesignSelectedProfile, []; {
    Sketch(sketch),
    Regions(regions),
    Entities(entities),
    SpatialEntities(entities),
    WithinSketch(sketch),
    WithinSpatialSketch(sketch),
}; native selected_profile);
rewrite_native_record!(DesignSelectedRegions, []; {sketch, regions});
rewrite_native_record!(DesignProfileRegions, []; {selected});
rewrite_native_record!(DesignGroupProfile, []; {selected});

fn selected_profile(
    ctx: &DecodeContext<'_>,
    value: &mut serde_json::Value,
    map: &mut IdentityMap<'_>,
) -> Result<(), CodecError> {
    let kind = value["kind"].as_str().map(str::to_owned);
    let Some(held) = value.get_mut("value") else {
        return Ok(());
    };
    match kind.as_deref() {
        Some("sketch" | "within_sketch") => SketchId::rewrite_native_value(ctx, held, map),
        Some("regions") => DesignSelectedRegions::rewrite_native_value(ctx, held, map),
        Some("entities") => Vec::<SketchEntityId>::rewrite_native_value(ctx, held, map),
        Some("spatial_entities") => {
            Vec::<SpatialSketchEntityId>::rewrite_native_value(ctx, held, map)
        }
        Some("within_spatial_sketch") => SpatialSketchId::rewrite_native_value(ctx, held, map),
        _ => Ok(()),
    }
}

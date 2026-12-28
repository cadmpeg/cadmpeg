// SPDX-License-Identifier: Apache-2.0
//! Mirror constructions.

use super::patterns::DesignPlane;
use crate::records::identity::Located;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3, UnitVector3};
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(deserialize_count, u32, "count");
cadmpeg_core::named_optional_field!(deserialize_count_record_index, u32, "count_record_index");
cadmpeg_core::named_optional_field!(deserialize_count_offset, u64, "count_offset");
cadmpeg_core::named_optional_field!(deserialize_combine, bool, "combine");
cadmpeg_core::named_optional_field!(deserialize_combine_offset, u64, "combine_offset");
cadmpeg_core::named_optional_field!(
    deserialize_construction_plane_scope,
    DesignMirrorConstructionPlaneScope,
    "construction_plane_scope"
);
cadmpeg_core::named_optional_field!(
    deserialize_assumed_plane_scope,
    DesignMirrorAssumedPlaneScope,
    "assumed_plane_scope"
);
cadmpeg_core::named_optional_field!(
    deserialize_plane_frame,
    DesignMirrorPlaneFrame,
    "plane_frame"
);
cadmpeg_core::named_optional_field!(deserialize_plane_normal, FiniteVector3, "plane_normal");
cadmpeg_core::named_optional_field!(deserialize_plane_origin, FinitePoint3, "plane_origin");
cadmpeg_core::named_optional_field!(
    deserialize_plane_reference_offset,
    u64,
    "plane_reference_offset"
);
cadmpeg_core::named_optional_field!(
    deserialize_plane_scope_record_index,
    u32,
    "plane_scope_record_index"
);
cadmpeg_core::named_optional_field!(
    deserialize_plane_selection_record_index,
    u32,
    "plane_selection_record_index"
);
cadmpeg_core::named_optional_field!(
    deserialize_seed_feature_reference_offset,
    u64,
    "seed_feature_reference_offset"
);
cadmpeg_core::named_optional_field!(
    deserialize_seed_feature_scope_record_index,
    u32,
    "seed_feature_scope_record_index"
);
cadmpeg_core::named_optional_field!(
    deserialize_stitch_tolerance_record_index,
    u32,
    "stitch_tolerance_record_index"
);
cadmpeg_core::named_optional_field!(deserialize_stitch_tolerance, f64, "stitch_tolerance");
cadmpeg_core::named_optional_field!(
    deserialize_stitch_tolerance_offset,
    u64,
    "stitch_tolerance_offset"
);
/// Exact construction carried by a Mirror scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    try_from = "DesignMirrorConstructionWire",
    into = "DesignMirrorConstructionWire"
)]
pub struct DesignMirrorConstruction {
    /// Parameter-owner record carrying the fixed count two, at the evaluated
    /// count scalar. Absent when the scope names no such record.
    pub count_record_index: Option<Located<u32>>,
    /// Stitch tolerance, when the scope owns one.
    pub stitch_tolerance: Option<DesignMirrorStitchTolerance>,
    /// Seed group selected by the source operation.
    pub seed_group_record_index: u32,
    /// Role-`0x5` mirror-plane group.
    pub plane_group_record_index: u32,
    /// Referenced seed feature scope when the seed is a complete feature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed_feature_scope_record_index: Option<Located<u32>>,
    /// Referenced `WorkPlane` scope, when the plane operand names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plane_scope_record_index: Option<Located<u32>>,
    /// Persistent entity-selection record used as the mirror plane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plane_selection_record_index: Option<u32>,
    /// Proven selected-face mirror plane, when exact.
    pub plane: Option<DesignPlane>,
    /// Frame that the plane selection stores.
    pub plane_frame: Option<DesignMirrorPlaneFrame>,
    /// `WorkPlane` scope named by a construction-plane selection identity.
    pub construction_plane_scope: Option<DesignMirrorConstructionPlaneScope>,
    /// `WorkPlane` scope read from the plane selection identity when no face
    /// candidate gives a plane.
    pub assumed_plane_scope: Option<DesignMirrorAssumedPlaneScope>,
    /// Whether each mirrored body merges with its seed, when the settings
    /// record of the scope is read.
    pub combine: Option<Located<bool>>,
}

pub const MIRROR_SETTINGS_TYPE: (&str, u32) = ("C444E6AD-33DC-4877-B037-A3A5518856B1", 1);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DesignMirrorStitchTolerance {
    pub value: PositiveReal,
    pub offset: u64,
    pub owner_record_index: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct DesignMirrorConstructionWire {
    /// Fixed instance count, including the seed.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_count"
    )]
    count: Option<u32>,
    /// Parameter-owner record carrying `count`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_count_record_index"
    )]
    count_record_index: Option<u32>,
    /// Byte offset of the evaluated count scalar.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_count_offset"
    )]
    count_offset: Option<u64>,
    /// Positive model-space stitch tolerance in source centimetres.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_stitch_tolerance"
    )]
    stitch_tolerance: Option<f64>,
    /// Parameter-owner record carrying `stitch_tolerance`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_stitch_tolerance_record_index"
    )]
    stitch_tolerance_record_index: Option<u32>,
    /// Byte offset of the evaluated stitch-tolerance scalar.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_stitch_tolerance_offset"
    )]
    stitch_tolerance_offset: Option<u64>,
    /// Seed group selected by the source operation.
    seed_group_record_index: u32,
    /// Role-`0x5` mirror-plane group.
    plane_group_record_index: u32,
    /// Referenced seed feature scope when the seed is a complete feature.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_seed_feature_scope_record_index"
    )]
    seed_feature_scope_record_index: Option<u32>,
    /// Byte offset of the optional seed-feature reference.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_seed_feature_reference_offset"
    )]
    seed_feature_reference_offset: Option<u64>,
    /// Referenced `WorkPlane` scope, when the plane operand names one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_plane_scope_record_index"
    )]
    plane_scope_record_index: Option<u32>,
    /// Byte offset of the optional `WorkPlane` reference.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_plane_reference_offset"
    )]
    plane_reference_offset: Option<u64>,
    /// Persistent entity-selection record used as the mirror plane.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_plane_selection_record_index"
    )]
    plane_selection_record_index: Option<u32>,
    /// Proven selected-face mirror plane, when exact.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_plane_origin"
    )]
    plane_origin: Option<FinitePoint3>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_plane_normal"
    )]
    plane_normal: Option<FiniteVector3>,
    /// Frame that the plane selection stores.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_plane_frame"
    )]
    plane_frame: Option<DesignMirrorPlaneFrame>,
    /// `WorkPlane` scope named by a construction-plane selection identity.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_construction_plane_scope"
    )]
    construction_plane_scope: Option<DesignMirrorConstructionPlaneScope>,
    /// `WorkPlane` scope read from the plane selection identity.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_assumed_plane_scope"
    )]
    assumed_plane_scope: Option<DesignMirrorAssumedPlaneScope>,
    /// Combine setting.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_combine"
    )]
    combine: Option<bool>,
    /// Byte offset of the Combine setting.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_combine_offset"
    )]
    combine_offset: Option<u64>,
}

/// Type GUID and version of the frame record of a plane selection.
pub const PLANE_FRAME_TYPE: (&str, u32) = ("CC54ECAD-6DE8-4DE1-803D-BBE0E751975B", 0);

/// Frame of the selected plane in the component that holds it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DesignMirrorPlaneFrame {
    pub record_index: u32,
    /// Byte offset of the origin.
    pub origin_offset: u64,
    /// Origin in source centimetres.
    pub origin: FinitePoint3,
    pub u_axis: UnitVector3,
    pub v_axis: UnitVector3,
}

impl DesignMirrorPlaneFrame {
    /// The normal, `None` for axes that are not perpendicular.
    pub fn normal(&self) -> Option<UnitVector3> {
        UnitVector3::new(Vector3::from(self.u_axis).cross(Vector3::from(self.v_axis)))
    }
}

/// `WorkPlane` scope that the plane entity at a construction-plane selection
/// identity references, or else the scope at that identity plus one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignMirrorConstructionPlaneScope {
    pub scope_record_index: u32,
    /// Byte offset of the plane-selection primary identity.
    pub identity_offset: u64,
}

/// `WorkPlane` scope at the compact plane-selection identity plus one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignMirrorAssumedPlaneScope {
    pub scope_record_index: u32,
    /// Byte offset of the plane-selection primary identity.
    pub identity_offset: u64,
    /// Face candidates of the plane selection, each without a usable plane.
    pub unusable_faces: Vec<DesignMirrorUnusablePlaneFace>,
}

/// Historical face named by a Mirror plane selection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignMirrorUnusablePlaneFace {
    pub history_id: String,
    pub face_slot: i64,
    pub defect: DesignMirrorPlaneFaceDefect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignMirrorPlaneFaceDefect {
    AbsentFromPrecedingState,
    NotPlanar,
}

impl TryFrom<DesignMirrorConstructionWire> for DesignMirrorConstruction {
    type Error = String;
    fn try_from(wire: DesignMirrorConstructionWire) -> Result<Self, Self::Error> {
        if wire.count.is_some_and(|count| count != 2) {
            return Err("count must be 2 for Mirror".into());
        }
        if wire.count.is_some() != wire.count_record_index.is_some() {
            return Err("count and count_record_index must occur together".into());
        }
        let stitch_tolerance = match (
            crate::records::identity::Located::from_wire(
                wire.stitch_tolerance,
                wire.stitch_tolerance_offset,
                "stitch_tolerance",
            )?,
            wire.stitch_tolerance_record_index,
        ) {
            (None, None) => None,
            (Some(located), Some(owner_record_index)) => Some(DesignMirrorStitchTolerance {
                value: PositiveReal::new(located.value)
                    .ok_or("stitch_tolerance must be positive and finite")?,
                offset: located.offset,
                owner_record_index,
            }),
            _ => return Err("stitch_tolerance, stitch_tolerance_record_index and stitch_tolerance_offset must occur together".into()),
        };
        Ok(Self {
            count_record_index: Located::from_wire(wire.count_record_index, wire.count_offset, "count_record_index").map_err(|_| "count_record_index and count_offset must occur together")?,
            stitch_tolerance,
            seed_group_record_index: wire.seed_group_record_index,
            plane_group_record_index: wire.plane_group_record_index,
            seed_feature_scope_record_index: Located::from_wire(wire.seed_feature_scope_record_index, wire.seed_feature_reference_offset, "seed_feature_scope_record_index").map_err(|_| "seed_feature_scope_record_index and seed_feature_reference_offset must occur together")?,
            plane_scope_record_index: Located::from_wire(wire.plane_scope_record_index, wire.plane_reference_offset, "plane_scope_record_index").map_err(|_| "plane_scope_record_index and plane_reference_offset must occur together")?,
            plane_selection_record_index: wire.plane_selection_record_index,
            plane: match (wire.plane_origin, wire.plane_normal) {
                (None, None) => None,
                (Some(origin), Some(normal)) => Some(DesignPlane::from_parts(origin, normal).ok_or("plane_normal must be a unit vector")?),
                _ => return Err("plane_origin and plane_normal must occur together".into()),
            },
            plane_frame: match wire.plane_frame {
                Some(frame) if frame.normal().is_none() => return Err("plane_frame must have perpendicular axes".into()),
                frame => frame,
            },
            construction_plane_scope: match (wire.construction_plane_scope, &wire.assumed_plane_scope, wire.plane_scope_record_index) {
                (Some(_), Some(_), _) => return Err("construction_plane_scope and assumed_plane_scope cannot occur together".into()),
                (Some(selected), None, Some(reference)) if reference != selected.scope_record_index => return Err("construction_plane_scope must name the plane reference's scope".into()),
                (selected, _, _) => selected,
            },
            assumed_plane_scope: wire.assumed_plane_scope,
            combine: Located::from_wire(wire.combine, wire.combine_offset, "combine")?,
        })
    }
}

impl From<DesignMirrorConstruction> for DesignMirrorConstructionWire {
    fn from(record: DesignMirrorConstruction) -> Self {
        Self {
            count: record.count_record_index.map(|_| 2),
            count_record_index: record.count_record_index.map(|count| count.value),
            count_offset: record.count_record_index.map(|count| count.offset),
            stitch_tolerance: record
                .stitch_tolerance
                .map(|tolerance| tolerance.value.get()),
            stitch_tolerance_record_index: record
                .stitch_tolerance
                .map(|tolerance| tolerance.owner_record_index),
            stitch_tolerance_offset: record.stitch_tolerance.map(|tolerance| tolerance.offset),
            seed_group_record_index: record.seed_group_record_index,
            plane_group_record_index: record.plane_group_record_index,
            seed_feature_scope_record_index: record
                .seed_feature_scope_record_index
                .map(|reference| reference.value),
            seed_feature_reference_offset: record
                .seed_feature_scope_record_index
                .map(|reference| reference.offset),
            plane_scope_record_index: record
                .plane_scope_record_index
                .map(|reference| reference.value),
            plane_reference_offset: record
                .plane_scope_record_index
                .map(|reference| reference.offset),
            plane_selection_record_index: record.plane_selection_record_index,
            plane_origin: record.plane.map(DesignPlane::origin),
            plane_normal: record
                .plane
                .map(|plane| FiniteVector3::from(plane.normal())),
            plane_frame: record.plane_frame,
            construction_plane_scope: record.construction_plane_scope,
            assumed_plane_scope: record.assumed_plane_scope,
            combine: record.combine.map(|combine| combine.value),
            combine_offset: record.combine.map(|combine| combine.offset),
        }
    }
}

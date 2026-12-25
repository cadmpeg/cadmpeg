// SPDX-License-Identifier: Apache-2.0
//! Solid primitives: box, cylinder, sphere and torus.

use super::extrude::DesignExtrudeOperation;
use super::scope::DesignScopePayload;
use crate::records::identity::Located;
use crate::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_ir::scalar::{FiniteReal, NonZeroReal, PositiveReal};
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(deserialize_transform, SketchPlacementMatrix, "transform");
cadmpeg_core::named_optional_field!(deserialize_transform_offset, u64, "transform_offset");
cadmpeg_core::named_optional_field!(
    deserialize_placement_record_index,
    u32,
    "placement_record_index"
);
cadmpeg_core::named_optional_field!(
    deserialize_support_transform,
    Located<SketchPlacementMatrix>,
    "support_transform"
);
cadmpeg_core::named_optional_field!(
    deserialize_local_frame_assumption,
    DesignSphereLocalFrameAssumption,
    "local_frame_assumption"
);
cadmpeg_core::named_optional_field!(
    deserialize_cylinder_construction,
    DesignCylinderConstruction,
    "construction"
);
cadmpeg_core::named_optional_field!(
    deserialize_cylinder_local_frame,
    Located<SketchPlacementMatrix>,
    "local_frame"
);
cadmpeg_core::named_optional_field!(deserialize_cylinder_target_group, u32, "target_group");
cadmpeg_core::named_optional_field!(deserialize_cylinder_bodies, DesignCylinderBodies, "bodies");
/// Exact construction data of a solid primitive scope.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(rename_all = "snake_case", tag = "primitive")]
pub(crate) enum DesignSolidPrimitive {
    /// Axis-aligned box defined by five owned dimensions and offsets.
    Box(DesignBoxPrimitive),
    /// Circular cylinder defined by height and diameter owners.
    Cylinder(DesignCylinderPrimitive),
    /// Sphere defined by a placement frame and diameter.
    Sphere(DesignSpherePrimitive),
    /// Torus defined by a placement frame and two diameters.
    Torus(DesignTorusPrimitive),
}

/// Exact `Box` primitive construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignBoxPrimitive {
    /// Signed length along the source x-axis in source centimetres.
    pub(crate) length: NonZeroReal,
    /// Referenced length owner.
    pub(crate) length_record_index: u32,
    /// Byte offset of the evaluated length.
    pub(crate) length_offset: u64,
    /// Signed width along the source y-axis in source centimetres.
    pub(crate) width: NonZeroReal,
    /// Referenced width owner.
    pub(crate) width_record_index: u32,
    /// Byte offset of the evaluated width.
    pub(crate) width_offset: u64,
    /// Signed height along the source z-axis in source centimetres.
    pub(crate) height: NonZeroReal,
    /// Referenced height owner.
    pub(crate) height_record_index: u32,
    /// Byte offset of the evaluated height.
    pub(crate) height_offset: u64,
    /// Translation along the source x-axis in source centimetres.
    pub(crate) offset_x: FiniteReal,
    /// Referenced x-offset owner.
    pub(crate) offset_x_record_index: u32,
    /// Byte offset of the evaluated x offset.
    pub(crate) offset_x_offset: u64,
    /// Translation along the source y-axis in source centimetres.
    pub(crate) offset_y: FiniteReal,
    /// Referenced y-offset owner.
    pub(crate) offset_y_record_index: u32,
    /// Byte offset of the evaluated y offset.
    pub(crate) offset_y_offset: u64,
    /// Local-to-model frame stored by the typed-reference form, in source
    /// centimetres. The named form stores no frame.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform"
    )]
    pub(crate) transform: Option<SketchPlacementMatrix>,
    /// Byte offset of the typed-reference form frame.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform_offset"
    )]
    pub(crate) transform_offset: Option<u64>,
    /// Result Boolean operation.
    pub(crate) operation: DesignExtrudeOperation,
    /// Byte offset of the operation enum.
    pub(crate) operation_offset: u64,
}

/// Exact `Cylinder` primitive construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    try_from = "DesignCylinderPrimitiveWire",
    into = "DesignCylinderPrimitiveWire"
)]
pub(crate) struct DesignCylinderPrimitive {
    /// Signed axial extent in source centimetres.
    pub(crate) height: NonZeroReal,
    /// Referenced height owner.
    pub(crate) height_record_index: u32,
    /// Byte offset of the evaluated height.
    pub(crate) height_offset: u64,
    /// Circular diameter in source centimetres.
    pub(crate) diameter: PositiveReal,
    /// Referenced diameter owner.
    pub(crate) diameter_record_index: u32,
    /// Byte offset of the evaluated diameter.
    pub(crate) diameter_offset: u64,
    pub(crate) construction: Option<DesignCylinderConstruction>,
    /// Local-to-model cylinder placement frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) transform: Option<Located<SketchPlacementMatrix>>,
    /// Result Boolean operation.
    pub(crate) operation: DesignExtrudeOperation,
    /// Byte offset of the operation enum.
    pub(crate) operation_offset: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignCylinderConstruction {
    pub(crate) placement_record_index: u32,
    /// The bodies that the scope names after its placement; `None` when its
    /// body runs do not read.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cylinder_bodies"
    )]
    pub(crate) bodies: Option<DesignCylinderBodies>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cylinder_local_frame"
    )]
    pub(crate) local_frame: Option<Located<SketchPlacementMatrix>>,
}

/// The bodies that a `Cylinder` primitive creates, consumes and acts on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignCylinderBodies {
    /// Browser nodes of the bodies that a new-body cylinder creates.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) created: Vec<u32>,
    /// Browser nodes of the bodies that a join merges into its target.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) consumed: Vec<u32>,
    /// Construction group of the target bodies.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cylinder_target_group"
    )]
    pub(crate) target_group: Option<u32>,
}

#[derive(Serialize, Deserialize)]
struct DesignCylinderPrimitiveWire {
    /// Signed axial extent in source centimetres.
    height: NonZeroReal,
    /// Referenced height owner.
    height_record_index: u32,
    /// Byte offset of the evaluated height.
    height_offset: u64,
    /// Circular diameter in source centimetres.
    diameter: PositiveReal,
    /// Referenced diameter owner.
    diameter_record_index: u32,
    /// Byte offset of the evaluated diameter.
    diameter_offset: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_cylinder_construction"
    )]
    construction: Option<DesignCylinderConstruction>,
    /// Local-to-model cylinder placement frame.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform"
    )]
    transform: Option<SketchPlacementMatrix>,
    /// Byte offset of the cylinder placement frame.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform_offset"
    )]
    transform_offset: Option<u64>,
    /// Result Boolean operation.
    operation: DesignExtrudeOperation,
    /// Byte offset of the operation enum.
    operation_offset: u64,
}

impl From<DesignCylinderPrimitive> for DesignCylinderPrimitiveWire {
    fn from(value: DesignCylinderPrimitive) -> Self {
        Self {
            height: value.height,
            height_record_index: value.height_record_index,
            height_offset: value.height_offset,
            diameter: value.diameter,
            diameter_record_index: value.diameter_record_index,
            diameter_offset: value.diameter_offset,
            construction: value.construction,
            transform: value.transform.map(|located| located.value),
            transform_offset: value.transform.map(|located| located.offset),
            operation: value.operation,
            operation_offset: value.operation_offset,
        }
    }
}

impl TryFrom<DesignCylinderPrimitiveWire> for DesignCylinderPrimitive {
    type Error = String;
    fn try_from(value: DesignCylinderPrimitiveWire) -> Result<Self, Self::Error> {
        Ok(Self {
            height: value.height,
            height_record_index: value.height_record_index,
            height_offset: value.height_offset,
            diameter: value.diameter,
            diameter_record_index: value.diameter_record_index,
            diameter_offset: value.diameter_offset,
            construction: value.construction,
            transform: Located::from_wire(value.transform, value.transform_offset, "transform")?,
            operation: value.operation,
            operation_offset: value.operation_offset,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignSphereLocalFrameAssumption {
    Framing,
    Identity,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignSpherePrimitive {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_placement_record_index"
    )]
    pub(crate) placement_record_index: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) prefix_framing_assumed: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) diameter_owner_assumed: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) diameter_source_assumed: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_support_transform"
    )]
    pub(crate) support_transform: Option<Located<SketchPlacementMatrix>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_local_frame_assumption"
    )]
    pub(crate) local_frame_assumption: Option<DesignSphereLocalFrameAssumption>,
    pub(crate) transform: SketchPlacementMatrix,
    /// Byte offset of the placement matrix.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform_offset"
    )]
    pub(crate) transform_offset: Option<u64>,
    /// Sphere diameter in source centimetres.
    pub(crate) diameter: PositiveReal,
    /// Referenced diameter record.
    pub(crate) diameter_record_index: u32,
    /// Byte offset of the diameter scalar.
    pub(crate) diameter_offset: u64,
    /// Result Boolean operation.
    pub(crate) operation: DesignExtrudeOperation,
    /// Byte offset of the operation enum.
    pub(crate) operation_offset: u64,
}

/// The circle of a torus that its major-diameter owner measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignTorusPosition {
    /// The circle through the centres of the tube sections.
    OnCenter,
    /// The inner circle: the tube lies outside it.
    Outside,
    /// The outer circle: the tube lies inside it.
    Inside,
    /// A word with no known position.
    Unknown(u32),
}

impl DesignTorusPosition {
    pub(crate) fn from_code(code: u32) -> Self {
        match code {
            0 => Self::OnCenter,
            1 => Self::Outside,
            2 => Self::Inside,
            code => Self::Unknown(code),
        }
    }
}

/// Exact `Torus` primitive construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignTorusPrimitive {
    /// The placement construction of the support frame.
    pub(crate) placement_record_index: u32,
    /// Whether the byte before the local matrix is neither zero nor one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) local_frame_assumed: bool,
    pub(crate) position: DesignTorusPosition,
    /// Row-major frame of the torus in its support frame.
    pub(crate) transform: SketchPlacementMatrix,
    /// Byte offset of the stored matrix; `None` for an identity marker.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform_offset"
    )]
    pub(crate) transform_offset: Option<u64>,
    /// Diameter in source centimetres of the circle that `position` names.
    pub(crate) major_diameter: PositiveReal,
    /// Referenced major-diameter record.
    pub(crate) major_diameter_record_index: u32,
    /// Byte offset of the major-diameter scalar.
    pub(crate) major_diameter_offset: u64,
    /// Tube diameter in source centimetres.
    pub(crate) minor_diameter: PositiveReal,
    /// Referenced minor-diameter record.
    pub(crate) minor_diameter_record_index: u32,
    /// Byte offset of the minor-diameter scalar.
    pub(crate) minor_diameter_offset: u64,
    /// Result Boolean operation.
    pub(crate) operation: DesignExtrudeOperation,
    /// Byte offset of the operation enum.
    pub(crate) operation_offset: u64,
}

impl From<DesignSolidPrimitive> for DesignScopePayload {
    fn from(value: DesignSolidPrimitive) -> Self {
        match value {
            DesignSolidPrimitive::Box(value) => Self::BoxPrimitive(Some(value)),
            DesignSolidPrimitive::Cylinder(value) => Self::CylinderPrimitive(Some(value)),
            DesignSolidPrimitive::Sphere(value) => Self::SpherePrimitive(Some(value)),
            DesignSolidPrimitive::Torus(value) => Self::TorusPrimitive(Some(value)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DesignBoxPrimitive, DesignCylinderPrimitive, DesignSpherePrimitive, DesignTorusPrimitive,
    };
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn native_box_refuses_nonpositive_dimension() {
        let mut wire = cadmpeg_core::json!({
            "length": 1.0, "length_record_index": 1, "length_offset": 2,
            "width": 2.0, "width_record_index": 3, "width_offset": 4,
            "height": 3.0, "height_record_index": 5, "height_offset": 6,
            "offset_x": 0.0, "offset_x_record_index": 7, "offset_x_offset": 8,
            "offset_y": 0.0, "offset_y_record_index": 9, "offset_y_offset": 10,
            "operation": "join", "operation_offset": 11
        });
        assert!(json::from_value::<DesignBoxPrimitive>(wire.clone()).is_ok());
        wire["length"] = cadmpeg_core::json!(0.0);
        assert!(json::from_value::<DesignBoxPrimitive>(wire).is_err());
    }

    #[test]
    fn native_cylinder_admits_signed_nonzero_height_and_positive_diameter() {
        let mut wire = cadmpeg_core::json!({
            "height": 1.0, "height_record_index": 1, "height_offset": 2,
            "diameter": 2.0, "diameter_record_index": 3, "diameter_offset": 4,
            "operation": "join", "operation_offset": 5
        });
        assert!(json::from_value::<DesignCylinderPrimitive>(wire.clone()).is_ok());
        wire["height"] = cadmpeg_core::json!(-1.0);
        let signed = json::from_value::<DesignCylinderPrimitive>(wire.clone()).unwrap();
        assert_eq!(signed.height.get(), -1.0);
        let mut zero = wire.clone();
        zero["height"] = cadmpeg_core::json!(0.0);
        assert!(json::from_value::<DesignCylinderPrimitive>(zero).is_err());
        wire["diameter"] = cadmpeg_core::json!(-1.0);
        assert!(json::from_value::<DesignCylinderPrimitive>(wire).is_err());
    }

    #[test]
    fn native_sphere_refuses_nonpositive_diameter() {
        let mut wire = cadmpeg_core::json!({
            "transform": [[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]],
            "transform_offset": 1,
            "diameter": 2.0, "diameter_record_index": 3, "diameter_offset": 4,
            "operation": "join", "operation_offset": 5
        });
        assert!(json::from_value::<DesignSpherePrimitive>(wire.clone()).is_ok());
        wire["diameter"] = cadmpeg_core::json!(0.0);
        assert!(json::from_value::<DesignSpherePrimitive>(wire).is_err());
    }

    #[test]
    fn native_sphere_optional_locations_use_absence_and_named_values() {
        let wire = cadmpeg_core::json!({
            "transform": [[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]],
            "diameter": 2.0, "diameter_record_index": 3, "diameter_offset": 4,
            "operation": "join", "operation_offset": 5
        });
        let sphere = json::from_value::<DesignSpherePrimitive>(wire.clone()).unwrap();
        assert_eq!(sphere.placement_record_index, None);
        assert_eq!(sphere.transform_offset, None);
        let encoded = json::to_value(sphere).unwrap();
        assert!(encoded.get("placement_record_index").is_none());
        assert!(encoded.get("transform_offset").is_none());
        for (key, value) in [
            ("placement_record_index", 32u64),
            ("transform_offset", 64u64),
        ] {
            let mut stated = wire.clone();
            stated[key] = cadmpeg_core::json!(value);
            let sphere = json::from_value::<DesignSpherePrimitive>(stated.clone()).unwrap();
            assert_eq!(json::to_value(sphere).unwrap()[key], value);
            for invalid in [
                serde_json::Value::Null,
                cadmpeg_core::json!(-1),
                cadmpeg_core::json!("invalid"),
            ] {
                stated[key] = invalid;
                let error = json::from_value::<DesignSpherePrimitive>(stated.clone()).unwrap_err();
                assert!(error.to_string().contains(key));
            }
        }
        let mut overflow = wire;
        overflow["placement_record_index"] = cadmpeg_core::json!(4_294_967_296u64);
        let error = json::from_value::<DesignSpherePrimitive>(overflow).unwrap_err();
        assert!(error.to_string().contains("placement_record_index"));
    }

    #[test]
    fn native_sphere_optional_frames_use_absence_and_named_values() {
        let wire = cadmpeg_core::json!({
            "transform": [[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]],
            "diameter": 2.0, "diameter_record_index": 3, "diameter_offset": 4,
            "operation": "join", "operation_offset": 5
        });
        let sphere = json::from_value::<DesignSpherePrimitive>(wire.clone()).unwrap();
        assert_eq!(sphere.support_transform, None);
        assert_eq!(sphere.local_frame_assumption, None);
        assert!(!sphere.prefix_framing_assumed);
        let encoded = json::to_value(sphere).unwrap();
        assert!(encoded.get("support_transform").is_none());
        assert!(encoded.get("local_frame_assumption").is_none());
        assert!(encoded.get("prefix_framing_assumed").is_none());
        let mut assumed_prefix = wire.clone();
        assumed_prefix["prefix_framing_assumed"] = cadmpeg_core::json!(true);
        let sphere = json::from_value::<DesignSpherePrimitive>(assumed_prefix).unwrap();
        assert!(sphere.prefix_framing_assumed);
        assert_eq!(
            json::to_value(sphere).unwrap()["prefix_framing_assumed"],
            true
        );
        for (key, value) in [
            (
                "support_transform",
                cadmpeg_core::json!({"value": wire["transform"], "offset": 10}),
            ),
            ("local_frame_assumption", cadmpeg_core::json!("framing")),
            ("local_frame_assumption", cadmpeg_core::json!("identity")),
        ] {
            let mut stated = wire.clone();
            stated[key] = value.clone();
            let sphere = json::from_value::<DesignSpherePrimitive>(stated.clone()).unwrap();
            assert_eq!(json::to_value(sphere).unwrap()[key], value);
            for invalid in [
                serde_json::Value::Null,
                cadmpeg_core::json!(7),
                cadmpeg_core::json!("invalid"),
            ] {
                stated[key] = invalid;
                let error = json::from_value::<DesignSpherePrimitive>(stated.clone()).unwrap_err();
                assert!(error.to_string().contains(key));
            }
        }
        let mut invalid_frame = wire;
        invalid_frame["support_transform"] = cadmpeg_core::json!({"value": [[2.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]], "offset": 10});
        assert!(json::from_value::<DesignSpherePrimitive>(invalid_frame).is_err());
    }

    #[test]
    fn native_torus_refuses_nonpositive_diameter() {
        let mut wire = cadmpeg_core::json!({
            "placement_record_index": 8, "position": "on_center",
            "transform": [[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]],
            "transform_offset": 1,
            "major_diameter": 2.0, "major_diameter_record_index": 3, "major_diameter_offset": 4,
            "minor_diameter": 1.0, "minor_diameter_record_index": 5, "minor_diameter_offset": 6,
            "operation": "join", "operation_offset": 7
        });
        assert!(json::from_value::<DesignTorusPrimitive>(wire.clone()).is_ok());
        wire["minor_diameter"] = cadmpeg_core::json!(-1.0);
        assert!(json::from_value::<DesignTorusPrimitive>(wire).is_err());
    }
}

mod identity_rewrite;

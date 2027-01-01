// SPDX-License-Identifier: Apache-2.0
//! External-reference designs, their references and the placement transform they state.

use super::identity::{DesignAffineTransform, EPS_PLACEMENT_RIGID};
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(deserialize_transform, XrefPlacementTransform, "transform");
cadmpeg_core::named_optional_field!(deserialize_current_pose, XrefCurrentPose, "current_pose");
cadmpeg_core::named_optional_field!(
    deserialize_operation_pose,
    XrefOperationPose,
    "operation_pose"
);
cadmpeg_core::named_optional_field!(
    deserialize_last_operation_record_index,
    u64,
    "last_operation_record_index"
);
cadmpeg_core::named_optional_field!(deserialize_type_guid, String, "type_guid");
cadmpeg_core::named_optional_field!(deserialize_owner, XrefLocalOwner, "owner");
cadmpeg_core::named_optional_field!(
    deserialize_placement_source,
    XrefPlacementSource,
    "placement_source"
);
cadmpeg_core::named_optional_field!(
    deserialize_occurrence_guid,
    super::mesh::DesignRelaxedGuidText,
    "occurrence_guid"
);

/// A finite proper rigid transform from an F3D XREF placement record.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "[[f64; 4]; 4]", into = "[[f64; 4]; 4]")]
pub struct XrefPlacementTransform(DesignAffineTransform);

impl XrefPlacementTransform {
    pub fn rows(self) -> [[f64; 4]; 4] {
        self.0.rows()
    }
}

impl TryFrom<[[f64; 4]; 4]> for XrefPlacementTransform {
    type Error = String;
    fn try_from(rows: [[f64; 4]; 4]) -> Result<Self, Self::Error> {
        Ok(Self(
            DesignAffineTransform::try_from_checked(
                rows,
                |transform| transform.nearest_rigid(EPS_PLACEMENT_RIGID).is_some(),
                "transform must be a finite proper rigid affine matrix",
            )?
            .chained()?,
        ))
    }
}

impl From<XrefPlacementTransform> for [[f64; 4]; 4] {
    fn from(value: XrefPlacementTransform) -> Self {
        value.rows()
    }
}

/// Required XREF text. Whitespace is preserved; only an empty string is invalid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct RequiredXrefText(String);

impl RequiredXrefText {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for RequiredXrefText {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.is_empty() {
            return Err("required XREF text must be non-empty");
        }
        Ok(Self(value))
    }
}

impl std::ops::Deref for RequiredXrefText {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl std::fmt::Display for RequiredXrefText {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One design entry of the top-level `RedirectionsStream.dat` table
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
/// The first source entry describes the document itself; each further entry
/// describes one referenced document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XrefDesign {
    /// Globally unique deterministic identifier for this native record.
    pub id: String,
    /// Position of this entry in the source `designs` array; entry 0 is the
    /// document itself.
    pub ordinal: u32,
    /// Source `file-version` integer.
    pub file_version: i64,
    /// The document's `.f3d` file name.
    pub target_file_name: RequiredXrefText,
    /// The document's display name.
    pub display_name: String,
    /// `urn:adsk.wipprod:dm.lineage:<key>` lineage identity.
    pub lineage_urn: String,
    /// `urn:adsk.wipprod:fs.file:vf.<key>?version=N` version identity.
    pub version_urn: String,
}

/// A DERIVED dependency in the container reference table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DerivedReference {
    pub id: String,
    pub ordinal: u32,
    pub from: RequiredXrefText,
    pub relative_path: RequiredXrefText,
    pub neutron_role: RequiredXrefText,
    pub neutron_data: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct XrefLocalOwner {
    pub target: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_type_guid"
    )]
    pub type_guid: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct XrefPlacementSource {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frame_bytes: cadmpeg_ir::native::bytes::NativeBytes,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_occurrence_guid"
    )]
    pub occurrence_guid: Option<super::mesh::DesignRelaxedGuidText>,
    pub stream: String,
    pub carrier_record_index: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_owner"
    )]
    pub owner: Option<XrefLocalOwner>,
}

/// The component-path carrier that stores an occurrence's current world pose
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XrefCurrentPose {
    pub carrier_record_index: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frame_bytes: cadmpeg_ir::native::bytes::NativeBytes,
    /// Current pose in centimetres. `None` is the stored identity form.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform"
    )]
    pub transform: Option<XrefPlacementTransform>,
    /// The timeline item that wrote the final entry of the occurrence's
    /// operation table. Stated for an external occurrence with
    /// `nested_contained_poses`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_last_operation_record_index"
    )]
    pub last_operation_record_index: Option<u64>,
    /// Whether the occurrence chain of the carrier is superseded: a move after
    /// the carrier was written left it the present chain of no instance. The
    /// decoder does not apply a superseded pose
    /// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub superseded: bool,
}

/// A direct operation table's pose in the source component definition frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XrefOperationPose {
    pub carrier_record_index: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frame_bytes: cadmpeg_ir::native::bytes::NativeBytes,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform"
    )]
    pub transform: Option<XrefPlacementTransform>,
}

/// The world pose that a component-path carrier stores for one occurrence
/// inside an external occurrence
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XrefContainedPose {
    pub carrier_record_index: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frame_bytes: cadmpeg_ir::native::bytes::NativeBytes,
    /// The contained occurrence's placement record in the referenced design.
    pub contained_record_index: u64,
    /// The local occurrence carriers that hold the external occurrence,
    /// innermost first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub owner_record_indices: Vec<u64>,
    /// World pose in centimetres. `None` is the stored identity form.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform"
    )]
    pub transform: Option<XrefPlacementTransform>,
}

/// The world pose that a component-path carrier stores for one occurrence two
/// or more placements inside an external occurrence
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XrefNestedContainedPose {
    pub carrier_record_index: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frame_bytes: cadmpeg_ir::native::bytes::NativeBytes,
    /// The placement records from the referenced design's occurrence to the
    /// placed occurrence, outermost first, each in the design that stores it.
    pub path_record_indices: Vec<u64>,
    /// The local occurrence carriers that hold the external occurrence,
    /// innermost first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub owner_record_indices: Vec<u64>,
    /// World pose in centimetres. `None` is the stored identity form.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform"
    )]
    pub transform: Option<XrefPlacementTransform>,
    /// Whether the occurrence that the path names first moved after the pose of
    /// the carrier was current. The decoder does not apply a superseded pose
    /// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub superseded: bool,
}

/// The world pose that a component-path carrier stores for an external
/// occurrence below local owners
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XrefOwnedPose {
    pub carrier_record_index: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frame_bytes: cadmpeg_ir::native::bytes::NativeBytes,
    /// The local occurrence carriers that hold the external occurrence,
    /// innermost first.
    pub owner_record_indices: Vec<u64>,
    /// World pose in centimetres. `None` is the stored identity form.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform"
    )]
    pub transform: Option<XrefPlacementTransform>,
    /// Whether the occurrence chain of the carrier is superseded: a move after
    /// the carrier was written left it the present chain of no instance. The
    /// decoder does not apply a superseded pose
    /// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub superseded: bool,
}

/// One outgoing XREF placement of the top-level `RedirectionsStream.dat` table
/// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XrefReference {
    /// Globally unique deterministic identifier for this native record.
    pub id: String,
    /// Position of this reference in the source `references` array.
    pub ordinal: u32,
    /// Zero-based occurrence position among Design records carrying this
    /// container reference's occurrence role.
    #[serde(default)]
    pub occurrence_ordinal: u32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_placement_source"
    )]
    pub placement_source: Option<XrefPlacementSource>,
    /// The referencing document's own file name.
    pub from: RequiredXrefText,
    /// The target design entry's `target_file_name`.
    pub relative_path: RequiredXrefText,
    /// Occurrence role joining this reference to the Design-segment
    /// `DcXRefPCIFeature` record and the ACT GUID pool.
    /// A role can be a GUID, a GUID with a URN suffix, or a version URN.
    pub neutron_role: RequiredXrefText,
    /// The independent `neutronData` property value. It is retained exactly
    /// and is never inferred from or aliased to `neutron_role`.
    pub neutron_data: String,
    /// Source Design occurrence transform in centimetres. An admitted
    /// `placement_source` with `None` stores the identity-placement form.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform"
    )]
    pub transform: Option<XrefPlacementTransform>,
    /// Current world pose from the occurrence's component-path carrier.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_current_pose"
    )]
    pub current_pose: Option<XrefCurrentPose>,
    /// The pose retained from a direct operation table, in the root component frame.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_operation_pose"
    )]
    pub operation_pose: Option<XrefOperationPose>,
    /// World poses that component-path carriers store for occurrences inside
    /// this external occurrence, each through this placement.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contained_poses: Vec<XrefContainedPose>,
    /// World poses that component-path carriers store for occurrences two or
    /// more placements inside this external occurrence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nested_contained_poses: Vec<XrefNestedContainedPose>,
    /// World poses that component-path carriers store for this external
    /// occurrence below its local owners.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub owned_poses: Vec<XrefOwnedPose>,
    /// Placement records of the referenced design whose occurrences a
    /// hidden-occurrence record hides inside this external occurrence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_contained: Vec<u64>,
}

impl XrefReference {
    /// The last operation of the external occurrence, where it supersedes
    /// `pose` unless a timeline step stands between it and the carrier.
    ///
    /// The last operation that moved the external occurrence writes the poses
    /// of the occurrences inside it again. A carrier written with that
    /// operation, without one for the first placement of its path, states where
    /// the occurrence stood before that placement moved in its own design.
    pub fn superseding_operation(&self, pose: &XrefNestedContainedPose) -> Option<u64> {
        let operation = self.current_pose.as_ref()?.last_operation_record_index?;
        let [first, _, ..] = pose.path_record_indices.as_slice() else {
            return None;
        };
        let first_stated = self.contained_poses.iter().any(|stated| {
            stated.carrier_record_index > operation && stated.contained_record_index == *first
        });
        (pose.carrier_record_index > operation && !first_stated).then_some(operation)
    }
}

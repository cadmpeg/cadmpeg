// SPDX-License-Identifier: Apache-2.0
//! Direct face operations: offset faces, shell, thicken, move and draft.

use crate::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_ir::scalar::{Angle, FiniteReal};
use serde::{Deserialize, Serialize};
cadmpeg_core::named_optional_field!(deserialize_draft_flags, DesignDraftFlags, "flags");
cadmpeg_core::named_optional_field!(
    deserialize_transform_reference_offset,
    u64,
    "transform_reference_offset"
);
cadmpeg_core::named_optional_field!(deserialize_opposite_angle, Angle, "opposite_angle");
cadmpeg_core::named_optional_field!(deserialize_two_sided, DesignDraftTwoSided, "two_sided");

/// Exact fixed-form construction data of a direct-face feature scope.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(rename_all = "snake_case", tag = "operation")]
pub(crate) enum DesignDirectFaceOperation {
    /// Signed normal offset applied to selected faces.
    OffsetFaces(DesignOffsetFacesOperation),
    /// Thin-wall shell applied after removing selected faces.
    Shell(DesignShellOperation),
    /// Signed normal thickness added from selected faces.
    Thicken(DesignThickenOperation),
}

/// Exact `OffsetFaces` construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignOffsetFacesOperation {
    /// Signed distance in source centimetres.
    pub(crate) distance: FiniteReal,
    /// Referenced scalar record.
    pub(crate) distance_record_index: u32,
    /// Byte offset of the scalar.
    pub(crate) distance_offset: u64,
}

cadmpeg_core::named_optional_field!(deserialize_wall_slots, DesignShellWallSlots, "wall_slots");
cadmpeg_core::named_optional_field!(deserialize_shell_group, u32, "group_record_index");
cadmpeg_core::named_optional_field!(deserialize_outside_wall, DesignShellOutsideWall, "outside");
cadmpeg_core::named_optional_field!(
    deserialize_prefix_flag,
    DesignShellPrefixFlag,
    "prefix_flag"
);

/// Exact `Shell` construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignShellOperation {
    /// Wall thickness in source centimetres.
    pub(crate) thickness: cadmpeg_ir::scalar::PositiveReal,
    /// Referenced scalar record.
    pub(crate) thickness_record_index: u32,
    /// Byte offset of the scalar.
    pub(crate) thickness_offset: u64,
    /// Whether the wall grows outward from the original boundary.
    pub(crate) outward: bool,
    /// Byte offset of the first present wall slot.
    pub(crate) outward_offset: u64,
    /// Fields that only the wall-slot form stores.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_wall_slots"
    )]
    pub(crate) wall_slots: Option<DesignShellWallSlots>,
    /// Offset-21 Boolean of the compact, marked, and counted prefixes.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_prefix_flag"
    )]
    pub(crate) prefix_flag: Option<DesignShellPrefixFlag>,
    /// Construction group that the scope frame names.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_shell_group"
    )]
    pub(crate) group_record_index: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) auxiliary_references: Vec<u32>,
}

/// Offset-21 Boolean of a compact, marked, or counted `Shell` prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignShellPrefixFlag {
    /// Stored Boolean.
    pub(crate) value: bool,
    /// Byte offset of the Boolean.
    pub(crate) offset: u64,
}

/// Fields of a `Shell` scope that stores its walls in optional slots.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignShellWallSlots {
    /// Whether the selected faces extend along tangent faces.
    pub(crate) tangent_chain: bool,
    /// Whether offset corners are rounded instead of sharp.
    pub(crate) rounded_corners: bool,
    /// Outside wall of a scope that stores both walls.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_outside_wall"
    )]
    pub(crate) outside: Option<DesignShellOutsideWall>,
}

/// Outside wall of a `Shell` scope that stores both walls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignShellOutsideWall {
    /// Wall thickness in source centimetres.
    pub(crate) thickness: cadmpeg_ir::scalar::PositiveReal,
    /// Referenced scalar record.
    pub(crate) thickness_record_index: u32,
    /// Byte offset of the scalar.
    pub(crate) thickness_offset: u64,
}

/// Exact `Thicken` construction.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignThickenOperation {
    /// Signed thickness in source centimetres.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_thicken_signed_thickness"
    )]
    pub(crate) signed_thickness: Option<FiniteReal>,
    /// Referenced scalar record.
    pub(crate) thickness_record_index: u32,
    /// Byte offset of the scalar.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_thicken_thickness_offset"
    )]
    pub(crate) thickness_offset: Option<u64>,
    /// Whether the thickness is added on both sides of the selected faces.
    pub(crate) symmetric: bool,
    /// Whether the selection extends along tangent faces.
    pub(crate) tangent_chain: bool,
    /// The stored corner type: whether the corners between adjacent walls are
    /// rounded.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_thicken_rounded_corners"
    )]
    pub(crate) rounded_corners: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) group_record_indices: Vec<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) identity_record_indices: Vec<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_thicken_boolean"
    )]
    pub(crate) boolean: Option<DesignThickenBoolean>,
}

cadmpeg_core::named_optional_field!(
    deserialize_thicken_signed_thickness,
    FiniteReal,
    "signed_thickness"
);
cadmpeg_core::named_optional_field!(
    deserialize_thicken_thickness_offset,
    u64,
    "thickness_offset"
);
cadmpeg_core::named_optional_field!(deserialize_thicken_rounded_corners, bool, "rounded_corners");
cadmpeg_core::named_optional_field!(deserialize_thicken_boolean, DesignThickenBoolean, "boolean");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignThickenBoolean {
    pub(crate) operation: DesignThickenBooleanOperation,
    pub(crate) operation_offset: u64,
    pub(crate) target_group_record_index: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignThickenBooleanOperation {
    Join,
    Cut,
    Intersect,
}

cadmpeg_core::named_optional_field!(
    deserialize_face_group,
    crate::records::identity::Located<u32>,
    "face_group"
);
cadmpeg_core::named_optional_field!(deserialize_move_prefix, DesignMovePrefix, "prefix");
cadmpeg_core::named_optional_field!(deserialize_move_leading, DesignMoveLeading, "leading");

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignMoveLeading {
    pub(crate) scalar: FiniteReal,
    pub(crate) references: [DesignMoveReference; 2],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignMovePrefix {
    pub(crate) references: [DesignMoveReference; 4],
    pub(crate) codes: [u32; 2],
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) matrix_omitted: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_move_leading"
    )]
    pub(crate) leading: Option<DesignMoveLeading>,
}

#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub(crate) enum DesignMoveReference {
    Null,
    Local {
        record_index: u32,
    },
    Typed {
        record_index: u32,
        type_guid: String,
    },
}

impl DesignMovePrefix {
    pub(crate) fn form_offset(&self) -> Option<usize> {
        let first_reference = if self.leading.is_some() {
            crate::layout::rigid_transform_leading_prefix::LEN
        } else {
            crate::layout::move_transform_frame_293::FIRST_REFERENCE
        };
        self.leading
            .iter()
            .flat_map(|leading| leading.references.iter())
            .chain(self.references.iter())
            .try_fold(first_reference.checked_add(8)?, |offset, reference| {
                offset.checked_add(match reference {
                    DesignMoveReference::Null => 1,
                    DesignMoveReference::Local { .. } => 11,
                    DesignMoveReference::Typed { type_guid, .. } => {
                        if !cadmpeg_core::text::is_guid_hyphenated(type_guid) {
                            return None;
                        }
                        crate::bytes::TYPED_LOCAL_REFERENCE_LEN
                    }
                })
            })
    }

    pub(crate) fn full_references(&self) -> bool {
        self.references
            .iter()
            .all(|reference| !matches!(reference, DesignMoveReference::Null))
    }
}

/// Exact rigid transform carried by a Move feature scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignMoveOperation {
    /// Row-major model-space rigid transform in source centimetres.
    pub(crate) transform: SketchPlacementMatrix,
    /// Byte offset of the optional matrix payload.
    pub(crate) transform_offset: u64,
    /// Indexed record carrying `transform`.
    pub(crate) transform_record_index: u32,
    /// Source transform-form discriminator.
    pub(crate) form: DesignMoveForm,
    /// Byte offset of `form`.
    pub(crate) form_offset: u64,
    /// Byte offset of the scope's marked reference that selects the transform
    /// record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform_reference_offset"
    )]
    pub(crate) transform_reference_offset: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_move_prefix"
    )]
    pub(crate) prefix: Option<DesignMovePrefix>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_face_group"
    )]
    pub(crate) face_group: Option<crate::records::identity::Located<u32>>,
}

impl Default for DesignMoveOperation {
    fn default() -> Self {
        Self {
            transform: SketchPlacementMatrix::IDENTITY,
            transform_offset: 0,
            transform_record_index: 0,
            form: DesignMoveForm::Form5,
            form_offset: 0,
            transform_reference_offset: None,
            prefix: None,
            face_group: None,
        }
    }
}

impl DesignMoveOperation {
    pub(crate) fn relative_form_offset(&self) -> Option<usize> {
        self.prefix.as_ref().map_or_else(
            || {
                Some(if self.form == DesignMoveForm::Form2 {
                    crate::layout::move_transform_frame_293::FORM
                } else {
                    crate::layout::move_transform_frame_253::FORM
                })
            },
            DesignMovePrefix::form_offset,
        )
    }

    pub(crate) fn preserves_orientation(&self) -> bool {
        use cadmpeg_ir::math::Vector3;
        let column = |index: usize| {
            Vector3::new(
                self.transform[0][index],
                self.transform[1][index],
                self.transform[2][index],
            )
        };
        column(0).cross(column(1)).dot(column(2)) > 0.0
    }
}

/// Source Move transform-form code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub(crate) enum DesignMoveForm {
    Form0,
    /// Source form 1.
    Form1,
    Form2,
    Form4,
    /// Source form 5.
    Form5,
    Form6,
}

impl TryFrom<u32> for DesignMoveForm {
    type Error = String;
    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Form0),
            1 => Ok(Self::Form1),
            2 => Ok(Self::Form2),
            4 => Ok(Self::Form4),
            5 => Ok(Self::Form5),
            6 => Ok(Self::Form6),
            _ => Err(format!("form must be 0, 1, 2, 4, 5 or 6, not {value}")),
        }
    }
}

impl From<DesignMoveForm> for u32 {
    fn from(form: DesignMoveForm) -> Self {
        match form {
            DesignMoveForm::Form0 => 0,
            DesignMoveForm::Form1 => 1,
            DesignMoveForm::Form2 => 2,
            DesignMoveForm::Form4 => 4,
            DesignMoveForm::Form5 => 5,
            DesignMoveForm::Form6 => 6,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignModifyOperation {
    pub(crate) motion: DesignMoveOperation,
    pub(crate) body_group_record_indices: Vec<u32>,
    pub(crate) body_count_offset: u64,
}

/// Exact signed-angle lanes carried by a `Draft` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignDraftOperation {
    /// Signed draft angle in radians.
    pub(crate) angle: Angle,
    /// Referenced draft-angle scalar record.
    pub(crate) angle_record_index: u32,
    /// Byte offset of the draft-angle scalar.
    pub(crate) angle_offset: u64,
    /// Opposite-side angle scalar record.
    pub(crate) opposite_angle_record_index: u32,
    /// Byte offset of the opposite-side angle scalar.
    pub(crate) opposite_angle_offset: u64,
    /// Opposite-side angle of a two-sided draft, in radians.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_opposite_angle"
    )]
    pub(crate) opposite_angle: Option<Angle>,
    /// Flags of a scope whose prologue names both angle lanes.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_draft_flags"
    )]
    pub(crate) flags: Option<DesignDraftFlags>,
}

/// Flags that the `Draft` prologue stores.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignDraftFlags {
    /// Whether the pull direction is opposite the neutral plane normal.
    pub(crate) flipped: bool,
    /// Whether the selected faces extend along tangent faces.
    pub(crate) tangent_chain: bool,
    /// Two-sided mode; absent in the single-angle mode.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_two_sided"
    )]
    pub(crate) two_sided: Option<DesignDraftTwoSided>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_draft_parting"
    )]
    pub(crate) parting: Option<DesignDraftParting>,
}

cadmpeg_core::named_optional_field!(deserialize_draft_moving_direction, u32, "moving_direction");
cadmpeg_core::named_optional_field!(deserialize_draft_parting, DesignDraftParting, "parting");
cadmpeg_core::named_optional_field!(
    deserialize_draft_fixed_edges,
    crate::records::identity::Located<u32>,
    "fixed_edges"
);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignDraftParting {
    pub(crate) form: u32,
    /// The side of a moving parting line that takes the angle.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_draft_moving_direction"
    )]
    pub(crate) moving_direction: Option<u32>,
    pub(crate) mode: u32,
    pub(crate) prefix_scalars: [FiniteReal; 2],
    pub(crate) boundary_flag: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_draft_fixed_edges"
    )]
    pub(crate) fixed_edges: Option<crate::records::identity::Located<u32>>,
    pub(crate) pull: crate::records::identity::Located<u32>,
    pub(crate) tool: crate::records::identity::Located<u32>,
    pub(crate) faces: crate::records::identity::Located<u32>,
}

impl DesignDraftParting {
    /// Anchor kind of a parting line that stays fixed.
    const FIXED_LINE: u32 = 2;
    /// Anchor kind of a parting line that moves.
    pub(crate) const MOVING_LINE: u32 = 3;

    /// The two-sided mode of a fixed parting line. The mode of a moving
    /// parting line is not known.
    pub(crate) fn two_sided(&self) -> Option<DesignDraftTwoSided> {
        (self.form == Self::FIXED_LINE)
            .then(|| DesignDraftTwoSided::try_from(self.mode).ok())
            .flatten()
    }
}

/// Source mode code of a two-sided `Draft`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub(crate) enum DesignDraftTwoSided {
    /// Mode 2: the second side has its own angle.
    TwoAngles,
    /// Mode 3: the second side has the first angle.
    Symmetric,
}

impl TryFrom<u32> for DesignDraftTwoSided {
    type Error = String;
    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            2 => Ok(Self::TwoAngles),
            3 => Ok(Self::Symmetric),
            _ => Err(format!("two-sided Draft mode must be 2 or 3, not {value}")),
        }
    }
}

impl From<DesignDraftTwoSided> for u32 {
    fn from(mode: DesignDraftTwoSided) -> Self {
        match mode {
            DesignDraftTwoSided::TwoAngles => 2,
            DesignDraftTwoSided::Symmetric => 3,
        }
    }
}

mod identity_rewrite;

#[cfg(test)]
mod tests {
    use super::{
        DesignShellOperation, DesignShellOutsideWall, DesignShellPrefixFlag, DesignShellWallSlots,
    };
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn draft_parting_optional_keys_distinguish_absence_value_and_null() {
        let mut wire = cadmpeg_core::json!({"flipped":false,"tangent_chain":false});
        let absent: super::DesignDraftFlags = json::from_value(wire.clone()).unwrap();
        assert!(absent.parting.is_none());
        wire["parting"] = cadmpeg_core::json!({
            "form":2,"mode":3,"prefix_scalars":[1.5,0.5],"boundary_flag":false,
            "pull":{"value":93,"offset":75},"tool":{"value":92,"offset":86},"faces":{"value":91,"offset":101}
        });
        let present: super::DesignDraftFlags = json::from_value(wire.clone()).unwrap();
        assert_eq!(json::to_value(present).unwrap(), wire);
        assert!(present.parting.unwrap().fixed_edges.is_none());
        wire["parting"]["fixed_edges"] = cadmpeg_core::json!({"value":94,"offset":75});
        let with_fixed: super::DesignDraftFlags = json::from_value(wire.clone()).unwrap();
        assert_eq!(with_fixed.parting.unwrap().fixed_edges.unwrap().value, 94);
        wire["parting"]["fixed_edges"] = serde_json::Value::Null;
        assert!(json::from_value::<super::DesignDraftFlags>(wire.clone())
            .unwrap_err()
            .to_string()
            .contains("fixed_edges"));
        wire["parting"] = serde_json::Value::Null;
        assert!(json::from_value::<super::DesignDraftFlags>(wire)
            .unwrap_err()
            .to_string()
            .contains("parting"));
    }

    fn operation(outside: Option<DesignShellOutsideWall>) -> DesignShellOperation {
        DesignShellOperation {
            thickness: cadmpeg_ir::scalar::PositiveReal::new(0.1).unwrap(),
            thickness_record_index: 291,
            thickness_offset: 100,
            outward: false,
            outward_offset: 23,
            wall_slots: Some(DesignShellWallSlots {
                tangent_chain: true,
                rounded_corners: false,
                outside,
            }),
            prefix_flag: None,
            group_record_index: None,
            auxiliary_references: Vec::new(),
        }
    }

    #[test]
    fn wall_slots_are_present_or_their_keys_are_absent() {
        let both = operation(Some(DesignShellOutsideWall {
            thickness: cadmpeg_ir::scalar::PositiveReal::new(0.3).unwrap(),
            thickness_record_index: 294,
            thickness_offset: 200,
        }));
        let one = operation(None);
        let without = DesignShellOperation {
            wall_slots: None,
            ..one.clone()
        };
        let flagged = DesignShellOperation {
            prefix_flag: Some(DesignShellPrefixFlag {
                value: true,
                offset: 21,
            }),
            ..without.clone()
        };
        let grouped = DesignShellOperation {
            group_record_index: Some(290),
            ..without.clone()
        };
        for value in [both, one, without, flagged, grouped] {
            let wire = json::to_value(&value).unwrap();
            assert_eq!(
                json::from_value::<DesignShellOperation>(wire).unwrap(),
                value
            );
        }
        let mut wire = json::to_value(operation(None)).unwrap();
        assert!(wire["wall_slots"].get("outside").is_none());
        wire["wall_slots"]["outside"] = serde_json::Value::Null;
        let error = json::from_value::<DesignShellOperation>(wire)
            .unwrap_err()
            .to_string();
        assert!(error.contains("outside"), "{error}");

        let mut wire = json::to_value(operation(None)).unwrap();
        wire["wall_slots"] = serde_json::Value::Null;
        let error = json::from_value::<DesignShellOperation>(wire)
            .unwrap_err()
            .to_string();
        assert!(error.contains("wall_slots"), "{error}");
    }
}

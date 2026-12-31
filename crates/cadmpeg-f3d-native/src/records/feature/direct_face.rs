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
pub enum DesignDirectFaceOperation {
    /// Signed normal offset applied to selected faces.
    OffsetFaces(DesignOffsetFacesOperation),
    /// Thin-wall shell applied after removing selected faces.
    Shell(DesignShellOperation),
    /// Signed normal thickness added from selected faces.
    Thicken(DesignThickenOperation),
}

/// Exact `OffsetFaces` construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignOffsetFacesOperation {
    /// Signed distance in source centimetres.
    pub distance: FiniteReal,
    /// Referenced scalar record.
    pub distance_record_index: u32,
    /// Byte offset of the scalar.
    pub distance_offset: u64,
}

cadmpeg_core::named_optional_field!(deserialize_shell_group, u32, "group_record_index");
cadmpeg_core::named_optional_field!(
    deserialize_shell_thickness,
    cadmpeg_ir::scalar::PositiveReal,
    "thickness"
);
cadmpeg_core::named_optional_field!(deserialize_shell_thickness_offset, u64, "thickness_offset");
cadmpeg_core::named_optional_field!(deserialize_outside_wall, DesignShellOutsideWall, "outside");
cadmpeg_core::named_optional_field!(deserialize_rounded_corners, bool, "rounded_corners");

/// Exact `Shell` construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignShellOperation {
    /// Wall thickness in source centimetres, where the scalar record states it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_shell_thickness"
    )]
    pub thickness: Option<cadmpeg_ir::scalar::PositiveReal>,
    /// Referenced scalar record.
    pub thickness_record_index: u32,
    /// Byte offset of the scalar.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_shell_thickness_offset"
    )]
    pub thickness_offset: Option<u64>,
    /// Whether the wall grows outward from the original boundary.
    pub outward: bool,
    /// Byte offset of the first present wall slot.
    pub outward_offset: u64,
    /// Whether the selected faces extend along tangent faces.
    pub tangent_chain: bool,
    /// Whether offset corners are rounded instead of sharp, in a scope version
    /// that stores the corner type.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_rounded_corners"
    )]
    pub rounded_corners: Option<bool>,
    /// Outside wall of a scope that stores both walls.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_outside_wall"
    )]
    pub outside: Option<DesignShellOutsideWall>,
    /// Construction group that the scope frame names.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_shell_group"
    )]
    pub group_record_index: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub auxiliary_references: Vec<u32>,
}

/// Outside wall of a `Shell` scope that stores both walls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignShellOutsideWall {
    /// Wall thickness in source centimetres, where the scalar record states it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_shell_thickness"
    )]
    pub thickness: Option<cadmpeg_ir::scalar::PositiveReal>,
    /// Referenced scalar record.
    pub thickness_record_index: u32,
    /// Byte offset of the scalar.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_shell_thickness_offset"
    )]
    pub thickness_offset: Option<u64>,
}

/// Exact `Thicken` construction.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DesignThickenOperation {
    /// Signed thickness in source centimetres.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_thicken_signed_thickness"
    )]
    pub signed_thickness: Option<FiniteReal>,
    /// Referenced scalar record.
    pub thickness_record_index: u32,
    /// Byte offset of the scalar.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_thicken_thickness_offset"
    )]
    pub thickness_offset: Option<u64>,
    /// Whether the thickness is added on both sides of the selected faces.
    pub symmetric: bool,
    /// Whether the selection extends along tangent faces.
    pub tangent_chain: bool,
    /// The stored corner type: whether the corners between adjacent walls are
    /// rounded.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_thicken_rounded_corners"
    )]
    pub rounded_corners: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub group_record_indices: Vec<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub identity_record_indices: Vec<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_thicken_boolean"
    )]
    pub boolean: Option<DesignThickenBoolean>,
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
pub struct DesignThickenBoolean {
    pub operation: DesignThickenBooleanOperation,
    pub operation_offset: u64,
    pub target_group_record_index: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignThickenBooleanOperation {
    Join,
    Cut,
    Intersect,
}

cadmpeg_core::named_optional_field!(
    deserialize_face_group,
    crate::records::identity::Located<u32>,
    "face_group"
);
cadmpeg_core::named_optional_field!(
    deserialize_scope_body_group,
    crate::records::identity::Located<u32>,
    "scope_body_group"
);
cadmpeg_core::named_optional_field!(deserialize_move_prefix, DesignMovePrefix, "prefix");
cadmpeg_core::named_optional_field!(deserialize_move_leading, DesignMoveLeading, "leading");

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignMoveLeading {
    pub scalar: FiniteReal,
    pub references: [DesignMoveReference; 2],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignMovePrefix {
    pub references: [DesignMoveReference; 4],
    pub codes: [u32; 2],
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub matrix_omitted: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_move_leading"
    )]
    pub leading: Option<DesignMoveLeading>,
}

#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum DesignMoveReference {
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
    pub fn form_offset(&self) -> Option<usize> {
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

    /// Whether a move of `form` always stores the leading lane.
    pub fn requires_leading(form: DesignMoveForm) -> bool {
        form == DesignMoveForm::Form4
    }

    /// Whether a move of `form` can store these references. Form 2 names all
    /// four unless the frame is one that may leave some out.
    pub fn references_admit(&self, form: DesignMoveForm, partial: bool) -> bool {
        form != DesignMoveForm::Form2 || partial || self.full_references()
    }

    pub fn full_references(&self) -> bool {
        self.references
            .iter()
            .all(|reference| !matches!(reference, DesignMoveReference::Null))
    }

    /// Whether a move of `form` with this prefix can leave out its matrix.
    pub fn may_omit_matrix(&self, form: DesignMoveForm) -> bool {
        form == DesignMoveForm::Form4
            || form == DesignMoveForm::Form5
                && self.codes == [0; 2]
                && self.leading.is_none()
                && self
                    .references
                    .iter()
                    .all(|reference| matches!(reference, DesignMoveReference::Null))
    }
}

/// Exact rigid transform carried by a Move feature scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignMoveOperation {
    /// Row-major model-space rigid transform in source centimetres.
    pub transform: SketchPlacementMatrix,
    /// Byte offset of the optional matrix payload.
    pub transform_offset: u64,
    /// Indexed record carrying `transform`.
    pub transform_record_index: u32,
    /// Source transform-form discriminator.
    pub form: DesignMoveForm,
    /// Byte offset of `form`.
    pub form_offset: u64,
    /// Byte offset of the scope's marked reference that selects the transform
    /// record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform_reference_offset"
    )]
    pub transform_reference_offset: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_move_prefix"
    )]
    pub prefix: Option<DesignMovePrefix>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_face_group"
    )]
    pub face_group: Option<crate::records::identity::Located<u32>>,
    /// The body group that a scope names after its own matrix. Such a scope is
    /// itself the transform record and stores no form word.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scope_body_group"
    )]
    pub scope_body_group: Option<crate::records::identity::Located<u32>>,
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
            scope_body_group: None,
        }
    }
}

impl DesignMoveOperation {
    pub fn relative_form_offset(&self) -> Option<usize> {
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

    pub fn preserves_orientation(&self) -> bool {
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::WireCode)]
#[serde(try_from = "u32", into = "u32")]
#[wire(repr = u32, start = 0, error_fmt = "form must be 0, 1, 2, 4, 5 or 6, not {value}")]
pub enum DesignMoveForm {
    Form0,
    /// Source form 1.
    Form1,
    Form2,
    #[wire(code = 4)]
    Form4,
    /// Source form 5.
    Form5,
    Form6,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignModifyOperation {
    pub motion: DesignMoveOperation,
    pub body_group_record_indices: Vec<u32>,
    pub body_count_offset: u64,
}

/// Exact signed-angle lanes carried by a `Draft` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignDraftOperation {
    /// Signed draft angle in radians.
    pub angle: Angle,
    /// Referenced draft-angle scalar record.
    pub angle_record_index: u32,
    /// Byte offset of the draft-angle scalar.
    pub angle_offset: u64,
    /// Opposite-side angle scalar record.
    pub opposite_angle_record_index: u32,
    /// Byte offset of the opposite-side angle scalar.
    pub opposite_angle_offset: u64,
    /// Opposite-side angle of a two-sided draft, in radians.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_opposite_angle"
    )]
    pub opposite_angle: Option<Angle>,
    /// Flags of a scope whose prologue names both angle lanes.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_draft_flags"
    )]
    pub flags: Option<DesignDraftFlags>,
}

/// Flags that the `Draft` prologue stores.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct DesignDraftFlags {
    /// Whether the pull direction is opposite the neutral plane normal.
    pub flipped: bool,
    /// Whether the selected faces extend along tangent faces.
    pub tangent_chain: bool,
    /// Two-sided mode; absent in the single-angle mode.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_two_sided"
    )]
    pub two_sided: Option<DesignDraftTwoSided>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_draft_parting"
    )]
    pub parting: Option<DesignDraftParting>,
}

cadmpeg_core::named_optional_field!(deserialize_draft_moving_direction, u32, "moving_direction");
cadmpeg_core::named_optional_field!(deserialize_draft_parting, DesignDraftParting, "parting");
cadmpeg_core::named_optional_field!(
    deserialize_draft_fixed_edges,
    crate::records::identity::Located<u32>,
    "fixed_edges"
);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DesignDraftParting {
    pub form: u32,
    /// The side of a moving parting line that takes the angle.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_draft_moving_direction"
    )]
    pub moving_direction: Option<u32>,
    pub mode: u32,
    pub prefix_scalars: [FiniteReal; 2],
    pub boundary_flag: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_draft_fixed_edges"
    )]
    pub fixed_edges: Option<crate::records::identity::Located<u32>>,
    pub pull: crate::records::identity::Located<u32>,
    pub tool: crate::records::identity::Located<u32>,
    pub faces: crate::records::identity::Located<u32>,
}

impl DesignDraftParting {
    const FIXED_LINE: u32 = 2;
    pub const MOVING_LINE: u32 = 3;

    pub fn two_sided(&self) -> Option<DesignDraftTwoSided> {
        (self.form == Self::FIXED_LINE)
            .then(|| DesignDraftTwoSided::try_from(self.mode).ok())
            .flatten()
    }
}

/// Source mode code of a two-sided `Draft`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::WireCode)]
#[serde(try_from = "u32", into = "u32")]
#[wire(
    repr = u32,
    start = 2,
    error_fmt = "two-sided Draft mode must be 2 or 3, not {value}"
)]
pub enum DesignDraftTwoSided {
    /// Mode 2: the second side has its own angle.
    TwoAngles,
    /// Mode 3: the second side has the first angle.
    Symmetric,
}

#[cfg(test)]
mod tests {
    use super::{DesignShellOperation, DesignShellOutsideWall};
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
            thickness: cadmpeg_ir::scalar::PositiveReal::new(0.1),
            thickness_record_index: 291,
            thickness_offset: Some(100),
            outward: false,
            outward_offset: 23,
            tangent_chain: true,
            rounded_corners: Some(false),
            outside,
            group_record_index: None,
            auxiliary_references: Vec::new(),
        }
    }

    #[test]
    fn optional_shell_fields_are_present_or_their_keys_are_absent() {
        let both = operation(Some(DesignShellOutsideWall {
            thickness: cadmpeg_ir::scalar::PositiveReal::new(0.3),
            thickness_record_index: 294,
            thickness_offset: Some(200),
        }));
        let one = operation(None);
        let without_corners = DesignShellOperation {
            rounded_corners: None,
            ..one.clone()
        };
        let grouped = DesignShellOperation {
            group_record_index: Some(290),
            ..one.clone()
        };
        for value in [both, one, without_corners, grouped] {
            let wire = json::to_value(&value).unwrap();
            assert_eq!(
                json::from_value::<DesignShellOperation>(wire).unwrap(),
                value
            );
        }
        for field in ["outside", "rounded_corners"] {
            let mut wire = json::to_value(DesignShellOperation {
                rounded_corners: None,
                ..operation(None)
            })
            .unwrap();
            assert!(wire.get(field).is_none());
            wire[field] = serde_json::Value::Null;
            let error = json::from_value::<DesignShellOperation>(wire)
                .unwrap_err()
                .to_string();
            assert!(error.contains(field), "{error}");
        }
    }
}

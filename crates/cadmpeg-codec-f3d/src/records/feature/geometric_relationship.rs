// SPDX-License-Identifier: Apache-2.0
//! The constraints that a `GeometricRelationship` scope states between two
//! component operands.

use serde::{Deserialize, Serialize};

pub(crate) const SCOPE_TYPE: &str = "D0F69AAA-7BA0-4C9C-8A6D-7D01ADB39593";
pub(crate) const LINEAR_RELATION_TYPE: &str = "019B95B1-BD83-4A94-9490-F43DD0E6B624";
pub(crate) const ANGULAR_RELATION_TYPE: &str = "D24DAEB6-3BD6-4E98-9AA6-44AC73FED8E1";
pub(crate) const GROUP_TYPE: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";
pub(crate) const SELECTION_TYPE: &str = "5662F619-2281-4AD9-93DC-1FCFDA1062E7";
pub(crate) const POINT_TYPE: &str = "69EE2FA7-BCC7-449E-9CA9-976CEFDFED44";
pub(crate) const OWNER_TYPE: &str = "D91D429C-1BB5-4640-B49F-69AF14F463E9";
pub(crate) const COMPONENT_TYPE: &str = "239CEEDA-7044-4EFB-9014-D8C643BC0E9B";
pub(crate) const TIMESTAMP_TYPE: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";
pub(crate) const LOCATOR_TYPE: &str = "2E3AC990-483D-4A55-8662-C064B976A957";
pub(crate) const TABLE_TYPE: &str = "549FBB80-B890-473E-A5C0-415D3D9BF4E6";

/// The most constraints one scope stores.
pub(crate) const CONSTRAINT_COUNT_LIMIT: usize = 3;

/// Whether a relation record states a distance or an angle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignGeometricForm {
    /// A linear relation. Codes 5 and 3 store an `Offset` parameter in
    /// centimetres for planar and cylindrical faces. Code 6 assumes the same
    /// distance reading. `flipped` is the flip word of the record.
    Linear { code: u8, flipped: bool },
    /// An angular relation, whose owner stores an `Angle` parameter. `word` is
    /// the u32 at the place of the flip word of a linear relation.
    Angular { word: u32 },
}

/// One operand side of a constraint: its construction group, point-data
/// record, and the face-recipe selection that each of them names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignGeometricSide {
    pub(crate) group: u32,
    pub(crate) group_selection: u32,
    pub(crate) point: u32,
    pub(crate) point_selection: u32,
    /// The construction rule of the point-data record.
    pub(crate) point_reference_type: u32,
    /// The `point3d` of the point-data record, in centimetres.
    pub(crate) position: [f64; 3],
}

/// One constraint of the scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignGeometricConstraint {
    /// The relation record.
    pub(crate) relation: u32,
    pub(crate) form: DesignGeometricForm,
    /// The scalar-parameter owner whose parameter is the value of the
    /// constraint.
    pub(crate) owner: u32,
    pub(crate) sides: [DesignGeometricSide; 2],
}

/// One component operand of the scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignGeometricOperand {
    /// The operand locator that the relation records name.
    pub(crate) locator: u32,
    /// The operation table of the occurrence that the locator selects.
    pub(crate) table: u32,
    /// The occurrence-placement path record indices stored in `table`'s
    /// version-four operation table, from outer component to inner component. A
    /// table that stores occurrence numbers alone names them by number. Empty
    /// where the table names no known occurrence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) occurrence_path: Vec<u32>,
    /// The pose that the table stores for this scope: row-major, with the
    /// translation in centimetres. Only the moved operand stores one; neither
    /// does where the scope moves no operand.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_operand_pose"
    )]
    pub(crate) pose: Option<[[f64; 4]; 4]>,
}

// The optional key names itself in whatever it refuses.
cadmpeg_core::named_optional_field!(deserialize_operand_pose, [[f64; 4]; 4], "pose");

/// The decoded payload of a `GeometricRelationship` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignGeometricRelationship {
    pub(crate) operands: [DesignGeometricOperand; 2],
    pub(crate) constraints: Vec<DesignGeometricConstraint>,
}

impl DesignGeometricRelationship {
    /// The operand whose table stores a pose for the scope.
    pub(crate) fn moved_operand(&self) -> Option<usize> {
        let mut moved = self
            .operands
            .iter()
            .enumerate()
            .filter(|(_, operand)| operand.pose.is_some());
        let (index, _) = moved.next()?;
        moved.next().is_none().then_some(index)
    }

    pub(crate) fn is_valid(&self) -> bool {
        let [first, second] = &self.operands;
        let finite = |side: &DesignGeometricSide| side.position.iter().all(|v| v.is_finite());
        (1..=CONSTRAINT_COUNT_LIMIT).contains(&self.constraints.len())
            && first.table != 0
            && second.table != 0
            && first.table != second.table
            && first.locator != 0
            && second.locator != 0
            && !self.operands.iter().all(|operand| operand.pose.is_some())
            && self
                .operands
                .iter()
                .filter_map(|operand| operand.pose)
                .all(|pose| pose.iter().flatten().all(|v| v.is_finite()))
            && self.constraints.iter().all(|constraint| {
                constraint.relation != 0
                    && constraint.owner != 0
                    && constraint.sides.iter().all(|side| {
                        side.group != 0
                            && side.group_selection != 0
                            && side.point != 0
                            && side.point_selection != 0
                            && finite(side)
                    })
            })
    }
}

rewrite_native_record!(DesignGeometricSide, []; {
    group, group_selection, point, point_selection, point_reference_type, position
});
rewrite_native_enum!(DesignGeometricForm, []; { Linear {code, flipped}, Angular {word} });
rewrite_native_record!(DesignGeometricConstraint, []; { relation, form, owner, sides });
rewrite_native_record!(DesignGeometricOperand, []; { locator, table, occurrence_path, pose });
rewrite_native_record!(DesignGeometricRelationship, []; { operands, constraints });

// SPDX-License-Identifier: Apache-2.0
//! The constraints that a `GeometricRelationship` scope states between two
//! component operands.

use serde::{Deserialize, Serialize};

pub const SCOPE_TYPE: &str = "D0F69AAA-7BA0-4C9C-8A6D-7D01ADB39593";
pub const LINEAR_RELATION_TYPE: &str = "019B95B1-BD83-4A94-9490-F43DD0E6B624";
pub const ANGULAR_RELATION_TYPE: &str = "D24DAEB6-3BD6-4E98-9AA6-44AC73FED8E1";
pub const GROUP_TYPE: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";
pub const SELECTION_TYPE: &str = "5662F619-2281-4AD9-93DC-1FCFDA1062E7";
pub const POINT_TYPE: &str = "69EE2FA7-BCC7-449E-9CA9-976CEFDFED44";
pub const OWNER_TYPE: &str = "D91D429C-1BB5-4640-B49F-69AF14F463E9";
pub const COMPONENT_TYPE: &str = "239CEEDA-7044-4EFB-9014-D8C643BC0E9B";
pub const TIMESTAMP_TYPE: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";
pub const LOCATOR_TYPE: &str = "2E3AC990-483D-4A55-8662-C064B976A957";
pub const TABLE_TYPE: &str = "549FBB80-B890-473E-A5C0-415D3D9BF4E6";

pub const CONSTRAINT_COUNT_LIMIT: usize = 3;

/// Whether a relation record states a distance or an angle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignGeometricForm {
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
pub struct DesignGeometricSide {
    pub group: u32,
    pub group_selection: u32,
    pub point: u32,
    pub point_selection: u32,
    /// The construction rule of the point-data record.
    pub point_reference_type: u32,
    /// The `point3d` of the point-data record, in centimetres.
    pub position: [f64; 3],
}

/// One constraint of the scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignGeometricConstraint {
    /// The relation record.
    pub relation: u32,
    pub form: DesignGeometricForm,
    /// The scalar-parameter owner whose parameter is the value of the
    /// constraint.
    pub owner: u32,
    pub sides: [DesignGeometricSide; 2],
}

/// One component operand of the scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignGeometricOperand {
    /// The operand locator that the relation records name.
    pub locator: u32,
    /// The operation table of the occurrence that the locator selects.
    pub table: u32,
    /// The occurrence-placement path record indices stored in `table`'s
    /// version-four operation table, from outer component to inner component. A
    /// table that stores occurrence numbers alone names them by number. Empty
    /// where the table names no known occurrence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub occurrence_path: Vec<u32>,
    /// The pose that the scope moves the operand to: row-major, with the
    /// translation in centimetres. Only the moved operand has one; neither
    /// operand does where the scope moves none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_operand_pose"
    )]
    pub pose: Option<[[f64; 4]; 4]>,
}

cadmpeg_core::named_optional_field!(deserialize_operand_pose, [[f64; 4]; 4], "pose");

/// The decoded payload of a `GeometricRelationship` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignGeometricRelationship {
    pub operands: [DesignGeometricOperand; 2],
    pub constraints: Vec<DesignGeometricConstraint>,
}

impl DesignGeometricRelationship {
    pub fn moved_operand(&self) -> Option<usize> {
        let mut moved = self
            .operands
            .iter()
            .enumerate()
            .filter(|(_, operand)| operand.pose.is_some());
        let (index, _) = moved.next()?;
        moved.next().is_none().then_some(index)
    }

    pub fn is_valid(&self) -> bool {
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

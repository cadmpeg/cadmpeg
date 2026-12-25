// SPDX-License-Identifier: Apache-2.0
//! The constraints of a `GeometricRelationship` scope.

use std::collections::BTreeSet;

use cadmpeg_core::decode::View;

use super::shared_frames::{marked_record_reference, rigid_transform_at};
use crate::layout::{
    geometric_relationship_angular_relation as angular, geometric_relationship_group as group,
    geometric_relationship_linear_relation as linear,
    geometric_relationship_operand_locator as locator, geometric_relationship_point as point,
    geometric_relationship_selection_prefix as selection,
};
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::geometric_relationship::{
    DesignGeometricConstraint, DesignGeometricForm, DesignGeometricOperand,
    DesignGeometricRelationship, DesignGeometricSide, ANGULAR_RELATION_TYPE, COMPONENT_TYPE,
    CONSTRAINT_COUNT_LIMIT, GROUP_TYPE, LINEAR_RELATION_TYPE, LOCATOR_TYPE, OWNER_TYPE, POINT_TYPE,
    SCOPE_TYPE, SELECTION_TYPE, TABLE_TYPE, TIMESTAMP_TYPE,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

/// Records of one constraint: the relation, its owner, and per side a group,
/// a point-data record, and the selection of each.
const CONSTRAINT_RECORDS: usize = 10;
/// The relation codes of a linear relation record.
const LINEAR_CODES: [u8; 3] = [3, 5, 6];
/// The values of the flip word of a linear relation record.
const FLIP_WORDS: [u32; 2] = [1, 2];
/// The flip word of a flipped linear relation.
const FLIPPED_WORD: u32 = 1;
/// The identity flag of an operand locator.
const IDENTITY_FLAG: u8 = 1;
/// Length in bytes of a table entry: a marked scope reference, the zero
/// flag byte, and a 4×4 matrix of f64 values.
const ENTRY_LEN: usize = 11 + 1 + 16 * size_of::<f64>();
/// The `direction` value of every point-data record of a constraint.
const UNSET_DIRECTION: f64 = -1.0;

/// Byte offsets of the references of a relation record.
struct RelationOffsets {
    owner: usize,
    first_point: usize,
    first_locator: usize,
    component: usize,
    first_group: usize,
    second_group: usize,
    second_point: usize,
    second_locator: usize,
    timestamp_table: usize,
    scope_backlink: usize,
}

const LINEAR: RelationOffsets = RelationOffsets {
    owner: linear::OWNER,
    first_point: linear::FIRST_POINT,
    first_locator: linear::FIRST_LOCATOR,
    component: linear::COMPONENT,
    first_group: linear::FIRST_GROUP,
    second_group: linear::SECOND_GROUP,
    second_point: linear::SECOND_POINT,
    second_locator: linear::SECOND_LOCATOR,
    timestamp_table: linear::TIMESTAMP_TABLE,
    scope_backlink: linear::SCOPE_BACKLINK,
};

const ANGULAR: RelationOffsets = RelationOffsets {
    owner: angular::OWNER,
    first_point: angular::FIRST_POINT,
    first_locator: angular::FIRST_LOCATOR,
    component: angular::COMPONENT,
    first_group: angular::FIRST_GROUP,
    second_group: angular::SECOND_GROUP,
    second_point: angular::SECOND_POINT,
    second_locator: angular::SECOND_LOCATOR,
    timestamp_table: angular::TIMESTAMP_TABLE,
    scope_backlink: angular::SCOPE_BACKLINK,
};

struct Reader<'a, 't> {
    source: View<'a>,
    records: &'t IndexedRecordOffsets,
    types: &'t crate::design::decode::meta::StreamTypes<'t>,
}

/// A point-data record read from its frame.
struct PointRead {
    selection: u32,
    /// The construction rule of the point.
    rule: u32,
    /// The point in centimetres.
    position: [f64; 3],
    /// The operation tables of the point's two locators.
    tables: [u32; 2],
    /// The asset and context UUID bytes of the point's selection.
    identity: Vec<u8>,
}

/// One side of a constraint, with the tables its records name.
struct Side {
    record: DesignGeometricSide,
    /// The operation tables of the group's two locators and of the point's.
    group_tables: [u32; 2],
    point_tables: [u32; 2],
    /// The asset and context UUID bytes of the group's selection and the
    /// point's selection.
    group_identity: Vec<u8>,
    point_identity: Vec<u8>,
}

impl<'a> Reader<'a, '_> {
    fn has_type(&self, index: u32, guid: &str, version: u32) -> bool {
        self.types
            .get(u64::from(index))
            .is_some_and(|(saved_guid, saved_version)| {
                saved_guid.eq_ignore_ascii_case(guid) && saved_version == version
            })
    }

    /// The bytes of a record from its indexed header to its paired header.
    fn frame(&self, index: u32) -> Option<&'a [u8]> {
        let (start, paired) = self.records.frames(index).next()?;
        Some(self.source.child(start, paired)?.window())
    }

    /// The bytes of a record from its indexed header to the next indexed
    /// header.
    fn open_frame(&self, index: u32) -> Option<&'a [u8]> {
        let start = *self.records.offsets(index).first()?;
        let end = self
            .records
            .next_offset(start.checked_add(1)?)
            .unwrap_or(self.source.window().len());
        Some(self.source.child(start, end)?.window())
    }

    /// The operation table that an operand locator names. A locator ends at
    /// its first path record.
    fn locator_table(&self, index: u32) -> Option<u32> {
        let bytes = self.open_frame(index)?;
        if !self.has_type(index, LOCATOR_TYPE, 5)
            || bytes.len() != locator::LEN
            || bytes.get(locator::IDENTITY_FLAG) != Some(&IDENTITY_FLAG)
        {
            return None;
        }
        let table = marked_record_reference(bytes, locator::OPERATION_TABLE)?;
        (table != 0 && self.has_type(table, TABLE_TYPE, 4)).then_some(table)
    }

    /// The asset and context UUID bytes of a face-recipe selection.
    fn selection_identity(&self, index: u32) -> Option<Vec<u8>> {
        let bytes = self.frame(index)?;
        if !self.has_type(index, SELECTION_TYPE, 3) {
            return None;
        }
        let uuid_units = 36;
        if View::u32_le_at(bytes, selection::ASSET_LENGTH)? != uuid_units
            || View::u32_le_at(bytes, selection::CONTEXT_LENGTH)? != uuid_units
        {
            return None;
        }
        let asset = bytes.get(selection::ASSET_UUID..selection::CONTEXT_LENGTH)?;
        let context = bytes.get(selection::CONTEXT_UUID..selection::CONTEXT_UUID + asset.len())?;
        Some([asset, context].concat())
    }

    /// The selection and the two locator tables of a construction group.
    fn group(&self, index: u32) -> Option<(u32, [u32; 2], Vec<u8>)> {
        let bytes = self.frame(index)?;
        if !self.has_type(index, GROUP_TYPE, 1)
            || bytes.len() != group::LEN
            || View::u32_le_at(bytes, group::MEMBER_COUNT)? != 1
        {
            return None;
        }
        let selection = marked_record_reference(bytes, group::SELECTION)?;
        let tables = [
            self.locator_table(marked_record_reference(bytes, group::FIRST_LOCATOR)?)?,
            self.locator_table(marked_record_reference(bytes, group::SECOND_LOCATOR)?)?,
        ];
        Some((selection, tables, self.selection_identity(selection)?))
    }

    /// The position, rule, selection, and locator tables of a point-data
    /// record.
    fn point(&self, index: u32) -> Option<PointRead> {
        let bytes = self.frame(index)?;
        if !self.has_type(index, POINT_TYPE, 3)
            || bytes.len() != point::LEN
            || View::u32_le_at(bytes, point::SELECTION_COUNT)? != 1
        {
            return None;
        }
        let mut position = [0.0; 3];
        for (lane, value) in position.iter_mut().enumerate() {
            *value = View::f64_le_at(bytes, point::POSITION + lane * size_of::<f64>())?;
            if !value.is_finite()
                || View::f64_le_at(bytes, point::DIRECTION + lane * size_of::<f64>())?
                    != UNSET_DIRECTION
            {
                return None;
            }
        }
        let rule = View::u32_le_at(bytes, point::REFERENCE_TYPE)?;
        let selection = marked_record_reference(bytes, point::SELECTION)?;
        let tables = [
            self.locator_table(marked_record_reference(bytes, point::FIRST_LOCATOR)?)?,
            self.locator_table(marked_record_reference(bytes, point::SECOND_LOCATOR)?)?,
        ];
        Some(PointRead {
            selection,
            rule,
            position,
            tables,
            identity: self.selection_identity(selection)?,
        })
    }

    fn side(&self, group_index: u32, point_index: u32) -> Option<Side> {
        let (group_selection, group_tables, group_identity) = self.group(group_index)?;
        let point = self.point(point_index)?;
        Some(Side {
            record: DesignGeometricSide {
                group: group_index,
                group_selection,
                point: point_index,
                point_selection: point.selection,
                point_reference_type: point.rule,
                position: point.position,
            },
            group_tables,
            point_tables: point.tables,
            group_identity,
            point_identity: point.identity,
        })
    }

    /// One constraint, with the locators and tables of its two operands.
    fn constraint(
        &self,
        relation: u32,
        scope_index: u32,
    ) -> Option<(DesignGeometricConstraint, [u32; 2], [u32; 2])> {
        let bytes = self.frame(relation)?;
        let (form, offsets) = if self.has_type(relation, LINEAR_RELATION_TYPE, 0)
            && bytes.len() == linear::LEN
        {
            let code = *bytes.get(linear::RELATION_CODE)?;
            let word = View::u32_le_at(bytes, linear::FLIP_WORD)?;
            if !LINEAR_CODES.contains(&code) || !FLIP_WORDS.contains(&word) {
                return None;
            }
            (
                DesignGeometricForm::Linear {
                    code,
                    flipped: word == FLIPPED_WORD,
                },
                LINEAR,
            )
        } else if self.has_type(relation, ANGULAR_RELATION_TYPE, 0) && bytes.len() == angular::LEN {
            (DesignGeometricForm::Angular, ANGULAR)
        } else {
            return None;
        };
        let at = |offset: usize| marked_record_reference(bytes, offset);
        let owner = at(offsets.owner)?;
        let component = at(offsets.component)?;
        let timestamp = at(offsets.timestamp_table)?;
        if at(offsets.scope_backlink)? != scope_index
            || !self.has_type(owner, OWNER_TYPE, 0)
            || !self.has_type(component, COMPONENT_TYPE, 7)
            || !self.has_type(timestamp, TIMESTAMP_TYPE, 1)
        {
            return None;
        }
        let locators = [at(offsets.first_locator)?, at(offsets.second_locator)?];
        let tables = [
            self.locator_table(locators[0])?,
            self.locator_table(locators[1])?,
        ];
        let first = self.side(at(offsets.first_group)?, at(offsets.first_point)?)?;
        let second = self.side(at(offsets.second_group)?, at(offsets.second_point)?)?;
        let root = first.group_tables[0];
        for (side, table) in [(&first, tables[0]), (&second, tables[1])] {
            if side.group_tables != [root, table]
                || side.point_tables != [root, table]
                || side.group_identity != side.point_identity
            {
                return None;
            }
        }
        if first.group_identity == second.group_identity || root == tables[0] || root == tables[1] {
            return None;
        }
        Some((
            DesignGeometricConstraint {
                relation,
                form,
                owner,
                sides: [first.record, second.record],
            },
            locators,
            tables,
        ))
    }

    /// The pose that an operation table stores for `scope_index`.
    fn pose(&self, table: u32, scope_index: u32) -> Option<[[f64; 4]; 4]> {
        let bytes = self.open_frame(table)?;
        let mut found = None;
        for at in 0..bytes.len().checked_sub(ENTRY_LEN - 1)? {
            if marked_record_reference(bytes, at) != Some(scope_index)
                || bytes.get(at + 11) != Some(&0)
            {
                continue;
            }
            let Some(matrix) = rigid_transform_at(bytes, at + 12) else {
                continue;
            };
            if found.replace(matrix.rows()).is_some() {
                return None;
            }
        }
        found
    }
}

pub(super) fn read(
    source: View<'_>,
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<DesignGeometricRelationship> {
    let reader = Reader {
        source,
        records,
        types,
    };
    if scope.kind() != DesignFeatureKind::GeometricRelationship
        || !reader.has_type(scope.record_index, SCOPE_TYPE, 1)
    {
        return None;
    }
    let members = scope
        .reference_members()
        .values()
        .copied()
        .collect::<Vec<_>>();
    let mut constraints = Vec::new();
    let mut operands: Option<([u32; 2], [u32; 2])> = None;
    for relation in members.iter().copied().filter(|member| {
        reader.has_type(*member, LINEAR_RELATION_TYPE, 0)
            || reader.has_type(*member, ANGULAR_RELATION_TYPE, 0)
    }) {
        let (constraint, locators, tables) = reader.constraint(relation, scope.record_index)?;
        if let Some((_, saved)) = operands {
            if saved != tables {
                return None;
            }
        } else {
            operands = Some((locators, tables));
        }
        constraints.push(constraint);
    }
    let (locators, tables) = operands?;
    if constraints.is_empty()
        || constraints.len() > CONSTRAINT_COUNT_LIMIT
        || members.len() != CONSTRAINT_RECORDS * constraints.len()
    {
        return None;
    }
    // The ten records of each constraint account for every table member once.
    let claimed = constraints
        .iter()
        .flat_map(|constraint| {
            [constraint.relation, constraint.owner].into_iter().chain(
                constraint.sides.iter().flat_map(|side| {
                    [
                        side.group,
                        side.group_selection,
                        side.point,
                        side.point_selection,
                    ]
                }),
            )
        })
        .collect::<BTreeSet<_>>();
    if claimed != members.iter().copied().collect::<BTreeSet<_>>() || claimed.len() != members.len()
    {
        return None;
    }
    let operand = |lane: usize| DesignGeometricOperand {
        locator: locators[lane],
        table: tables[lane],
        occurrence_path: reader
            .open_frame(tables[lane])
            .and_then(crate::xref::operation_pose::path_record_indices)
            .unwrap_or_default(),
        pose: reader.pose(tables[lane], scope.record_index),
    };
    let relationship = DesignGeometricRelationship {
        operands: [operand(0), operand(1)],
        constraints,
    };
    relationship.is_valid().then_some(relationship)
}

pub(super) fn assumption_losses(
    relationship: &DesignGeometricRelationship,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    relationship.constraints.iter().filter_map(|constraint| {
        let DesignGeometricForm::Linear { code, .. } = constraint.form else {
            return None;
        };
        let expected = match code {
            3 | 5 => 11,
            6 => 5,
            _ => return None,
        };
        (code == 6 || constraint.sides.iter().any(|side| side.point_reference_type != expected))
            .then(|| crate::loss::F3dLossCode::AssemblyGeometricLinearAssumed.note(format!(
                "Geometric relation {} assumes a linear Offset distance for code {code} with point reference types {:?}; the expected reference type is {expected}.",
                constraint.relation,
                constraint.sides.each_ref().map(|side| side.point_reference_type),
            )))
    }).collect()
}

#[cfg(test)]
mod tests;

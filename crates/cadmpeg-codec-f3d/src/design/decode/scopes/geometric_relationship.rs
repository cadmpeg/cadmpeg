// SPDX-License-Identifier: Apache-2.0
//! The constraints of a `GeometricRelationship` scope.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use super::point_data::{point_data_places, PointDataVersion};
use super::shared_frames::{marked_record_reference, rigid_transform_at};
use crate::container::ContainerScan;
use crate::layout::{
    assembly_wide_operand_path_matrix_locator as posed_locator,
    geometric_relationship_angular_relation as angular, geometric_relationship_group as group,
    geometric_relationship_linear_relation as linear,
    geometric_relationship_operand_locator as locator, geometric_relationship_point as point,
    geometric_relationship_selection_prefix as selection,
};
use crate::metastream::IndexedRecordOffsets;
use crate::xref::operation_pose::{occurrence_numbers, parse_history, PoseHistory};
use crate::xref::IDENTITY_ROWS;
use cadmpeg_f3d_native::bytes::{f64s_at, finite_reals_at};
use cadmpeg_f3d_native::records::feature::geometric_relationship::{
    DesignGeometricConstraint, DesignGeometricForm, DesignGeometricOperand,
    DesignGeometricRelationship, DesignGeometricSide, ANGULAR_RELATION_TYPE, COMPONENT_TYPE,
    CONSTRAINT_COUNT_LIMIT, GROUP_TYPE, LINEAR_RELATION_TYPE, LOCATOR_TYPE, OWNER_TYPE, SCOPE_TYPE,
    SELECTION_TYPE, TABLE_TYPE, TIMESTAMP_TYPE,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayload, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::feature::work_geometry::POINT_DATA_TYPE_GUID;
use cadmpeg_ir::scalar::FiniteReal;

const CONSTRAINT_RECORDS: usize = 10;
const LINEAR_CODES: [u8; 3] = [3, 5, 6];
const FLIP_WORDS: [u32; 2] = [1, 2];
const FLIPPED_WORD: u32 = 1;
/// The identity flag of an operand locator that stores no matrix.
const IDENTITY_FLAG: u8 = 1;
/// The identity flag of an operand locator that stores the pose of its operand.
const POSED_FLAG: u8 = 0;
/// The type version of the operation table of an operand.
const TABLE_VERSION: u32 = 4;
/// Largest difference of two axis components of one pose.
const EPS_POSE_AXIS: f64 = 1e-9;
/// Largest difference in centimetres of two translations of one pose.
const EPS_POSE_TRANSLATION_CM: f64 = 1e-5;
const ENTRY_LEN: usize = 11 + 1 + 16 * size_of::<f64>();
const UNSET_DIRECTION: f64 = -1.0;
const POINT_VERSION: u32 = 3;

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

/// A row-major pose with the translation in centimetres.
type Pose = [[f64; 4]; 4];

struct Reader<'a, 't> {
    source: View<'a>,
    records: &'t IndexedRecordOffsets,
    types: &'t crate::design::decode::meta::StreamTypes<'t>,
}

struct PointRead {
    selection: u32,
    rule: u32,
    position: [f64; 3],
    tables: [u32; 2],
    identity: Vec<u8>,
}

struct Side {
    record: DesignGeometricSide,
    group_tables: [u32; 2],
    point_tables: [u32; 2],
    group_identity: Vec<u8>,
    point_identity: Vec<u8>,
}

impl<'a> Reader<'a, '_> {
    fn has_type(&self, index: u32, guid: &str, version: u32) -> bool {
        self.types.version_of(index, guid) == Some(version)
    }

    fn frame(&self, index: u32) -> Option<&'a [u8]> {
        let (start, paired) = self.records.sole_frame(self.source.window(), index)?;
        Some(self.source.child(start, paired)?.window())
    }

    fn open_frame(&self, index: u32) -> Option<&'a [u8]> {
        let (start, end) = self.records.open_frame(self.source.window(), index)?;
        Some(self.source.child(start, end)?.window())
    }

    /// The operation table that an operand locator names, and the pose that the
    /// locator stores. A locator has no paired header: its typed path record
    /// follows it.
    fn locator(&self, index: u32) -> Option<(u32, Option<Pose>)> {
        let bytes = self.open_frame(index)?;
        if !self.has_type(index, LOCATOR_TYPE, 5) {
            return None;
        }
        let pose = match (bytes.len(), *bytes.get(locator::IDENTITY_FLAG)?) {
            (locator::LEN, IDENTITY_FLAG) => None,
            (posed_locator::LEN, POSED_FLAG) => {
                Some(rigid_transform_at(bytes, posed_locator::TRANSFORM)?.rows())
            }
            _ => return None,
        };
        let table = marked_record_reference(bytes, locator::OPERATION_TABLE)?;
        (table != 0 && self.has_type(table, TABLE_TYPE, TABLE_VERSION)).then_some((table, pose))
    }

    /// The operation table of a locator that stores no pose.
    fn locator_table(&self, index: u32) -> Option<u32> {
        let (table, pose) = self.locator(index)?;
        pose.is_none().then_some(table)
    }

    /// The operation table of an operand, and the pose that the second locator
    /// at `offset` of a group or point-data record stores for it.
    fn operand_locator(&self, record: &[u8], offset: usize) -> Option<(u32, Option<Pose>)> {
        self.locator(marked_record_reference(record, offset)?)
    }

    /// The entries of an operation table, where its grammar is read.
    fn history(&self, table: u32) -> Option<PoseHistory> {
        parse_history(self.open_frame(table)?, TABLE_VERSION)
    }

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
        let context = bytes
            .get(selection::CONTEXT_UUID..selection::CONTEXT_UUID.checked_add(asset.len())?)?;
        Some([asset, context].concat())
    }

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
            self.operand_locator(bytes, group::SECOND_LOCATOR)?.0,
        ];
        Some((selection, tables, self.selection_identity(selection)?))
    }

    fn point(&self, index: u32) -> Option<PointRead> {
        let bytes = self.frame(index)?;
        let version = PointDataVersion::new(POINT_VERSION)?;
        let places = point_data_places(bytes, 0, bytes.len(), version)?;
        if !self.has_type(index, POINT_DATA_TYPE_GUID, POINT_VERSION)
            || bytes.len() != point::LEN
            || View::u32_le_at(bytes, places.input_count)? != 1
            || f64s_at::<3>(bytes, places.tangent?)? != [UNSET_DIRECTION; 3]
        {
            return None;
        }
        let position = finite_reals_at(bytes, places.position)?.map(FiniteReal::get);
        let rule = View::u32_le_at(bytes, places.reference_type)?;
        let selection = marked_record_reference(bytes, places.input_count.checked_add(4)?)?;
        let tables = [
            self.locator_table(marked_record_reference(bytes, point::FIRST_LOCATOR)?)?,
            self.operand_locator(bytes, point::SECOND_LOCATOR)?.0,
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
            (
                DesignGeometricForm::Angular {
                    word: View::u32_le_at(bytes, angular::SENSE_WORD)?,
                },
                ANGULAR,
            )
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

    /// The pose that `scope_index` moves the occurrence of an operation table to.
    fn pose(&self, table: u32, scope_index: u32) -> Option<Pose> {
        if let Some(history) = self.history(table) {
            let mut own = history
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.operation_record_index == u64::from(scope_index));
            let (at, entry) = own.next()?;
            return (own.next().is_none() && !entry.removed() && !repeats_pose(&history, at))
                .then_some(entry.matrix);
        }
        let bytes = self.open_frame(table)?;
        let mut found = None;
        for at in 0..bytes.len().checked_sub(const { ENTRY_LEN - 1 })? {
            if marked_record_reference(bytes, at) != Some(scope_index)
                || bytes.get(at.checked_add(11)?) != Some(&0)
            {
                continue;
            }
            let Some(matrix) = rigid_transform_at(bytes, at.checked_add(12)?) else {
                continue;
            };
            if found.replace(matrix.rows()).is_some() {
                return None;
            }
        }
        found
    }

    /// Whether the entries of `table` are read and none of them moves its
    /// occurrence for `scope_index`.
    fn keeps_pose(&self, table: u32, scope_index: u32) -> bool {
        self.history(table).is_some_and(|history| {
            !history.entries.is_empty()
                && history.entries.iter().enumerate().all(|(at, entry)| {
                    entry.operation_record_index != u64::from(scope_index)
                        || repeats_pose(&history, at)
                })
        })
    }

    /// The poses that the group and the point-data record of `side` store for
    /// their operand.
    fn stored_poses(&self, side: &DesignGeometricSide) -> Option<[Option<Pose>; 2]> {
        let group = self.operand_locator(self.frame(side.group)?, group::SECOND_LOCATOR)?;
        let point = self.operand_locator(self.frame(side.point)?, point::SECOND_LOCATOR)?;
        Some([group.1, point.1])
    }
}

/// Whether two poses are one.
fn same_pose(left: &Pose, right: &Pose) -> bool {
    left.iter().zip(right).all(|(left, right)| {
        left.iter()
            .zip(right)
            .enumerate()
            .all(|(column, (left, right))| {
                let tolerance = if column == 3 {
                    EPS_POSE_TRANSLATION_CM
                } else {
                    EPS_POSE_AXIS
                };
                (left - right).abs() <= tolerance
            })
    })
}

/// The pose that `history` gives its occurrence before the entry `at`.
fn pose_before(history: &PoseHistory, at: usize) -> Pose {
    at.checked_sub(1)
        .map_or(IDENTITY_ROWS, |before| history.entries[before].matrix)
}

/// Whether the entry `at` of `history` states the pose before it again.
fn repeats_pose(history: &PoseHistory, at: usize) -> bool {
    let entry = &history.entries[at];
    !entry.removed() && same_pose(&pose_before(history, at), &entry.matrix)
}

/// The poses that `history` gives an operand before the scope `scope_index`:
/// that of the entry before the entry of the scope, or that of every entry
/// where the scope has none.
fn poses_before(history: &PoseHistory, scope_index: u32) -> Vec<Pose> {
    let own = history
        .entries
        .iter()
        .position(|entry| entry.operation_record_index == u64::from(scope_index));
    match own {
        Some(at) => vec![pose_before(history, at)],
        None => history.entries.iter().map(|entry| entry.matrix).collect(),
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
        || Some(members.len()) != CONSTRAINT_RECORDS.checked_mul(constraints.len())
    {
        return None;
    }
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
    let entered = relationship
        .operands
        .iter()
        .any(|operand| operand.pose.is_some());
    let unmoved = || {
        tables
            .iter()
            .all(|table| reader.keeps_pose(*table, scope.record_index))
    };
    (relationship.is_valid() && (entered || unmoved())).then_some(relationship)
}

/// State the occurrence path of each operand whose operation table names the
/// path by occurrence numbers alone.
pub(super) fn bind_numbered_paths(
    source: View<'_>,
    records: &IndexedRecordOffsets,
    types: &crate::design::decode::meta::StreamTypes<'_>,
    scan: &ContainerScan<'_>,
    scopes: &mut [DesignParameterScope],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    if !scopes.iter().any(|scope| {
        matches!(
            scope.payload(),
            DesignScopePayload::GeometricRelationship(Some(relationship))
                if relationship
                    .operands
                    .iter()
                    .any(|operand| operand.occurrence_path.is_empty())
        )
    }) {
        return Ok(());
    }
    let numbers = occurrence_numbers(scan)?;
    let reader = Reader {
        source,
        records,
        types,
    };
    for scope in scopes
        .iter_mut()
        .filter(|scope| scope.kind() == DesignFeatureKind::GeometricRelationship)
    {
        let id = scope.id.clone();
        let DesignScopePayloadMut::GeometricRelationship(Some(relationship)) = scope.payload_mut()
        else {
            continue;
        };
        for operand in relationship
            .operands
            .iter_mut()
            .filter(|operand| operand.occurrence_path.is_empty())
        {
            let Some(history) = reader.history(operand.table) else {
                continue;
            };
            match numbered_path(&history, &numbers) {
                Some(path) => operand.occurrence_path = path,
                None => losses.push(crate::loss::F3dLossCode::AssemblyOperandDescentUnresolved.note(
                    format!(
                        "{id}: an occurrence number of the operation table {} of an operand names no occurrence, so the connector states no occurrence context.",
                        operand.table,
                    ),
                )),
            }
        }
    }
    Ok(())
}

/// The occurrence records along the path of `history`, outermost first, where
/// each of its occurrence numbers names one.
fn numbered_path(history: &PoseHistory, numbers: &BTreeMap<u32, u64>) -> Option<Vec<u32>> {
    history
        .path_numbers
        .iter()
        .map(|number| u32::try_from(*numbers.get(number)?).ok())
        .collect()
}

/// A loss for each operand whose locators store another pose than its
/// operation table gives it before the scope.
pub(super) fn pose_losses(
    source: View<'_>,
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &crate::design::decode::meta::StreamTypes<'_>,
    relationship: &DesignGeometricRelationship,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let reader = Reader {
        source,
        records,
        types,
    };
    let mut losses = Vec::new();
    for (lane, operand) in relationship.operands.iter().enumerate() {
        if operand.occurrence_path.is_empty()
            && !reader
                .open_frame(operand.table)
                .is_some_and(crate::xref::operation_pose::table_header_reads)
        {
            losses.push(crate::loss::F3dLossCode::AssemblyOperandDescentUnresolved.note(format!(
                "{}: the operation table {} of an operand is not read, so the connector states no occurrence context.",
                scope.id, operand.table,
            )));
        }
        let before = reader
            .history(operand.table)
            .map(|history| poses_before(&history, scope.record_index));
        // A table without a read grammar states no pose to compare.
        let agrees = |pose: Option<Pose>| match &before {
            Some(before) => {
                let pose = pose.unwrap_or(IDENTITY_ROWS);
                before.iter().any(|before| same_pose(before, &pose))
            }
            None => pose.is_none(),
        };
        if relationship.constraints.iter().any(|constraint| {
            reader
                .stored_poses(&constraint.sides[lane])
                .is_some_and(|poses| !poses.into_iter().all(agrees))
        }) {
            losses.push(crate::loss::F3dLossCode::AssemblyGeometricOperandPoseAssumed.note(
                format!(
                    "{}: the group and point locators of the operand with operation table {} store a pose that the table does not give the operand before the scope; the operand is assumed to be the occurrence of the table.",
                    scope.id, operand.table,
                ),
            ));
        }
    }
    losses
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

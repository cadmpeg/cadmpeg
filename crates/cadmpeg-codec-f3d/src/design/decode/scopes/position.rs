use super::assembly_operand_paths::{exact_position_operand_path, WIDE_PATH_LOCATOR_TYPE_GUID};
use crate::bytes::reference_fields::{read_reference_fields, ReferenceFields};
use crate::design::decode::joint_motion::JOINT_TYPE_GUID;
use crate::design::decode::meta::StreamTypes;
use crate::layout::{
    captured_position_matrix as matrix, captured_position_prefix as prefix,
    captured_position_row as row, captured_position_suffix as suffix, captured_position_v4 as v4,
};
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::position::{
    suffix_zero_counts, DesignCapturedFreedom, DesignCapturedJoint, DesignCapturedPosition,
    DesignCapturedPositions, DesignCapturedPrefix, DesignPositionVersion, FREEDOM_FIXED_LEN,
};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::identity::Located;
use cadmpeg_core::decode::{u64_from_index, DecodeArena, DecodeContext, Rollback, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use std::collections::BTreeSet;

pub(crate) const TYPE_GUID: &str = "8EE00B00-76BB-49AB-8C25-E837FEC5BDA5";
/// The operation base type of the scope classes. Its version selects the end of
/// the Position suffix.
const OPERATION_BASE_TYPE_GUID: &str = "A2052F46-21B4-4AAA-9AF1-C371F0AB6CAB";
pub(crate) const KIND: &str = "Position";
pub(super) const NULL_GUID: &str = "00000000-0000-0000-0000-000000000000";

/// Whether `scope` is a Position with an empty ordered-reference table. The
/// decoder ends no interval at its record and gives it no place without a
/// timeline (f3d-open-items.md DR-4471).
pub(crate) fn has_no_references(scope: &DesignParameterScope) -> bool {
    scope.kind().as_str() == KIND && scope.reference_members().is_empty()
}

pub(super) fn registered(
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> Option<DesignPositionVersion> {
    let (guid, version) = types.get(&u64::from(scope.record_index))?;
    guid.eq_ignore_ascii_case(TYPE_GUID)
        .then(|| DesignPositionVersion::try_from(*version).ok())
        .flatten()
}

/// The version of the operation base type, when the segment has one type row for
/// it.
pub(super) fn operation_base_version(
    rows: &std::collections::HashMap<u32, &crate::records::entity_header::SegmentType>,
) -> Option<u32> {
    let mut rows = rows.values().filter(|row| {
        row.type_guid
            .as_str()
            .eq_ignore_ascii_case(OPERATION_BASE_TYPE_GUID)
    });
    let version = rows.next()?.version;
    rows.next().is_none().then_some(version)
}

pub(super) fn admits_locator_version(position: DesignPositionVersion, locator: u32) -> bool {
    match position {
        DesignPositionVersion::V4 => matches!(locator, 2 | 3),
        DesignPositionVersion::V5 => locator == 3,
        DesignPositionVersion::V6 => locator == 5,
    }
}

/// The zero bytes that end the suffix of a Position, except with version 1 of the
/// operation base type.
const LONG_SUFFIX_ZEROS: usize = suffix::ZERO_TAIL_VALUE.len();

/// Whether the target reference of `row` stores the text of a type GUID after
/// its record index.
fn stores_inline_guid(bytes: &[u8], row: &DesignCapturedPosition) -> bool {
    usize::try_from(row.target.offset)
        .ok()
        .and_then(|at| at.checked_add(std::mem::size_of::<u64>()))
        .and_then(|at| View::u32_le_at(bytes, at))
        == Some(suffix::IDENTITY_LENGTH_VALUE)
}

/// Whether the type table registers each record that a row or a joint of
/// `positions` names as a record of the type of its slot. A row and the second
/// reference of a joint name an operand-path locator, and the first reference
/// of a joint names a joint record.
fn names_registered_records(positions: &DesignCapturedPositions, types: &StreamTypes<'_>) -> bool {
    let is = |record: u64, expected: &str| {
        types
            .get(&record)
            .is_some_and(|(guid, _)| guid.eq_ignore_ascii_case(expected))
    };
    let joints = positions.prefix.iter().flat_map(|prefix| &prefix.joints);
    positions
        .rows
        .iter()
        .all(|row| is(u64::from(row.target.value), WIDE_PATH_LOCATOR_TYPE_GUID))
        && joints
            .flat_map(|joint| {
                joint
                    .references
                    .iter()
                    .zip([JOINT_TYPE_GUID, WIDE_PATH_LOCATOR_TYPE_GUID])
            })
            .all(|(reference, expected)| {
                reference
                    .local()
                    .is_some_and(|(target, _)| is(target, expected))
            })
}

/// The loss for the assumptions that read `positions` (DR-4471).
pub(super) fn assumptions(
    bytes: &[u8],
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
    positions: &DesignCapturedPositions,
) -> Option<LossNote> {
    let registered = names_registered_records(positions, types);
    let mut assumed = Vec::new();
    match (&positions.prefix, positions.class_version) {
        (None, _) => assumed.push(
            "the one row is read at its fixed place, with its path locator, after a prefix that is not read".to_owned(),
        ),
        (Some(_), DesignPositionVersion::V4 | DesignPositionVersion::V5) => {
            if !registered {
                assumed.push(format!(
                    "a row or a joint of class version {} names a record of another type than that of its slot",
                    u32::from(positions.class_version)
                ));
            }
        }
        (Some(prefix), DesignPositionVersion::V6) => {
            if prefix.flag && !registered {
                assumed
                    .push("the set flag byte adds a zero word before the joint count".to_owned());
            }
            if !prefix.joints.is_empty() {
                assumed.push(
                    "the last word before the joints counts them, and they have the field order of version 5"
                        .to_owned(),
                );
            }
            if positions.rows.iter().any(|row| stores_inline_guid(bytes, row)) {
                assumed.push(
                    "an inline type GUID in a row reference moves the rest of the row".to_owned(),
                );
            }
        }
    }
    if positions.rows.iter().any(|row| row.flag) {
        assumed.push("the set flag byte of a row does not change the row".to_owned());
    }
    let long_suffix = usize::try_from(scope.reference_count_offset())
        .is_ok_and(|end| identity_before_zeros(bytes, end, LONG_SUFFIX_ZEROS).is_some());
    if !long_suffix {
        assumed.push(
            "one zero byte ends the suffix with version 1 of the operation base type".to_owned(),
        );
    }
    (!assumed.is_empty()).then(|| {
        crate::loss::F3dLossCode::PositionFrameAssumed.note(format!(
            "Position scope {}: {}.",
            scope.id,
            assumed.join("; ")
        ))
    })
}

/// The loss for those of `records`, the Position records of one stream, that no
/// scope of the stream reads.
pub(super) fn records_without_scope(
    records: impl Iterator<Item = u32>,
    scopes: &[DesignParameterScope],
    stream: &str,
) -> Option<LossNote> {
    let mut unread = records.collect::<BTreeSet<_>>();
    for scope in scopes {
        unread.remove(&scope.record_index);
    }
    let first = unread.first()?;
    Some(crate::loss::F3dLossCode::PositionEnvelopeUnparsed.note(format!(
        "{} Position records of {stream}, the first of them record {first}, have no admitted scope frame; their captured rows are not read.",
        unread.len()
    )))
}

/// The result of `reading`, whose charges stay only when it reads the rows. A
/// budget that refuses a charge leaves the Position unread.
fn attempt(
    ctx: &DecodeContext<'_>,
    reading: impl FnOnce(&DecodeContext<'_>) -> Result<Option<DesignCapturedPositions>, CodecError>,
) -> Result<Option<DesignCapturedPositions>, CodecError> {
    let arena = DecodeArena::new();
    let read = ctx.try_transaction(&arena, |task| match reading(task) {
        Ok(Some(positions)) => Ok(positions),
        Ok(None) => Err(None),
        Err(error) => Err(Some(error)),
    });
    match read {
        Ok(positions) => Ok(Some(positions)),
        Err(Rollback::Unfit | Rollback::Failed(None)) => Ok(None),
        Err(Rollback::Failed(Some(error))) => Err(error),
    }
}

pub(in crate::design) fn decode(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
    operation_base: Option<u32>,
) -> Result<Option<DesignCapturedPositions>, CodecError> {
    let Some(version) = registered(scope, types) else {
        return Ok(None);
    };
    let Some(end) = usize::try_from(scope.reference_count_offset()).ok() else {
        return Ok(None);
    };
    let Some(bounded) = bytes.get(..end) else {
        return Ok(None);
    };
    let Some(bounded) =
        rows_end(bounded, version, operation_base).and_then(|rows_end| bounded.get(..rows_end))
    else {
        return Ok(None);
    };
    let read = |ctx: &DecodeContext<'_>, prefix, view: View<'_>, count| {
        let Some(rows) = read_rows(ctx, bounded, view, count)? else {
            return Ok(None);
        };
        let positions = DesignCapturedPositions {
            class_version: version,
            operation_base_version: operation_base,
            prefix,
            rows,
            paths: Vec::new(),
        };
        with_paths(ctx, bytes, records, scope, types, positions)
    };
    let general = attempt(ctx, |ctx| match read_prefix(ctx, bounded, scope, version) {
        Some((prefix, view, count)) => read(ctx, Some(prefix), view, count),
        None => Ok(None),
    })?;
    if general.is_some() {
        return Ok(general);
    }
    match single_row(bounded, end, scope, version) {
        Some((view, count)) => attempt(ctx, |ctx| read(ctx, None, view, count)),
        None => Ok(None),
    }
}

/// `positions` with the operand path of each row target; `None` when the record
/// does not fill its scope.
fn with_paths(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
    mut positions: DesignCapturedPositions,
) -> Result<Option<DesignCapturedPositions>, CodecError> {
    let mut by_target = std::collections::BTreeMap::new();
    for position in &mut positions.rows {
        position.path_index = match by_target.entry(position.target.value) {
            std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let path = exact_position_operand_path(
                    ctx,
                    bytes,
                    records,
                    scope,
                    types,
                    &position.target,
                )?;
                let index = path.map(|path| {
                    let index = positions.paths.len();
                    positions.paths.push(path);
                    index
                });
                entry.insert(index);
                index
            }
        };
    }
    Ok(positions.valid_for_scope(scope).then_some(positions))
}

/// The `count` rows that fill `view`.
fn read_rows(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    mut view: View<'_>,
    count: usize,
) -> Result<Option<Vec<DesignCapturedPosition>>, CodecError> {
    let empty = DesignCapturedPosition {
        flag: false,
        target: Located {
            value: 0,
            offset: 0,
        },
        matrix: None,
        path_index: None,
        occurrence: None,
    };
    let retained_per_row = std::mem::size_of::<DesignCapturedPosition>()
        + 4 * std::mem::size_of::<(u32, Option<usize>)>();
    let retained = u64_from_index(count)
        .checked_mul(u64_from_index(retained_per_row))
        .ok_or_else(|| CodecError::malformed("F3D captured-position storage size overflows"))?;
    ctx.retain_bytes(retained, "retain F3D captured positions")?;
    let mut rows = ctx.alloc_filled(count, empty, "decode F3D captured positions")?;
    for position in &mut rows {
        let Some(parsed) = read_row(bytes, &mut view) else {
            return Ok(None);
        };
        *position = parsed;
    }
    Ok(view.is_empty().then_some(rows))
}

/// The offset of the null GUID text whose Position suffix ends at `end`.
fn suffix_identity_at(bytes: &[u8], end: usize, operation_base: Option<u32>) -> Option<usize> {
    suffix_zero_counts(operation_base)
        .iter()
        .find_map(|zeros| identity_before_zeros(bytes, end, *zeros))
}

/// The offset of the null GUID text that `zeros` zero bytes before `end` follow.
fn identity_before_zeros(bytes: &[u8], end: usize, zeros: usize) -> Option<usize> {
    let at = end.checked_sub(suffix::ZERO_TAIL - suffix::IDENTITY_LENGTH + zeros)?;
    let mut tail = View::over_retained(bytes).child(at, end)?;
    if tail.u32_le()? != suffix::IDENTITY_LENGTH_VALUE {
        return None;
    }
    for expected in NULL_GUID.encode_utf16() {
        if tail.u16_le()? != expected {
            return None;
        }
    }
    (tail.take(zeros)?.iter().all(|byte| *byte == 0) && tail.is_empty()).then_some(at)
}

/// Whether an empty reference table counted at `count_at` follows a Position
/// suffix.
pub(super) fn empty_reference_table_at(
    bytes: &[u8],
    count_at: usize,
    operation_base: Option<u32>,
) -> bool {
    View::u32_le_at(bytes, count_at) == Some(0)
        && suffix_identity_at(bytes, count_at, operation_base).is_some()
}

/// The end of the rows of a scope whose reference count is at the end of
/// `bytes`.
fn rows_end(
    bytes: &[u8],
    version: DesignPositionVersion,
    operation_base: Option<u32>,
) -> Option<usize> {
    let identity_at = suffix_identity_at(bytes, bytes.len(), operation_base)?;
    match version {
        DesignPositionVersion::V4 => Some(identity_at),
        DesignPositionVersion::V5 | DesignPositionVersion::V6 => {
            let at = identity_at.checked_sub(suffix::IDENTITY_LENGTH)?;
            (View::u32_le_at(bytes, at)? == suffix::ZERO_WORD_VALUE).then_some(at)
        }
    }
}

/// The prefix, the view that starts at the first row, and the row count.
fn read_prefix<'a>(
    ctx: &DecodeContext<'_>,
    bytes: &'a [u8],
    scope: &DesignParameterScope,
    version: DesignPositionVersion,
) -> Option<(DesignCapturedPrefix, View<'a>, usize)> {
    let (mut view, flag, joint_count) = joint_list(bytes, scope, version)?;
    let mut joints = Vec::new();
    for _ in 0..joint_count {
        joints.push(read_joint(ctx, bytes, &mut view, version)?);
    }
    let count = view.u32_le()?;
    let count = view.counted(u64::from(count), row::LEN)?.get();
    Some((DesignCapturedPrefix { flag, joints }, view, count))
}

fn joint_list<'a>(
    bytes: &'a [u8],
    scope: &DesignParameterScope,
    version: DesignPositionVersion,
) -> Option<(View<'a>, bool, usize)> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let mut view = View::over_retained(bytes).child(start, bytes.len())?;
    view.seek(start.checked_add(prefix::ZERO_RUN)?)?;
    if view.take(prefix::ZERO_RUN_VALUE.len())? != prefix::ZERO_RUN_VALUE {
        return None;
    }
    let flag = match view.u8()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let version_word = matches!(version, DesignPositionVersion::V6);
    for present in [flag, version_word] {
        if present && view.u32_le()? != prefix::ZERO_WORD_VALUE {
            return None;
        }
    }
    let count = view.u32_le()?;
    let count = view.counted(u64::from(count), JOINT_MIN_LEN)?.get();
    Some((view, flag, count))
}

/// The one row of the fixed version-4 place, whose bytes before the row count
/// are not read as a joint list. `rows` ends at the suffix, and the frame at `end`.
fn single_row<'a>(
    rows: &'a [u8],
    end: usize,
    scope: &DesignParameterScope,
    version: DesignPositionVersion,
) -> Option<(View<'a>, usize)> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let row_count = View::u32_le_at(rows, start.checked_add(v4::ROW_COUNT)?)?;
    if !matches!(version, DesignPositionVersion::V4)
        || start.checked_add(v4::LEN)? != end
        || row_count != v4::ROW_COUNT_VALUE
    {
        return None;
    }
    let view = View::over_retained(rows).child(start.checked_add(v4::ROW)?, rows.len())?;
    let count = view.counted(u64::from(row_count), row::LEN)?.get();
    Some((view, count))
}

/// Two null references, the selector, and the freedom count.
const JOINT_MIN_LEN: usize = 2 + 4 + 4;
/// A freedom with a null reference.
const FREEDOM_MIN_LEN: usize = FREEDOM_FIXED_LEN + 1;

fn read_joint(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    view: &mut View<'_>,
    version: DesignPositionVersion,
) -> Option<DesignCapturedJoint> {
    let start = view.position();
    let leading = if matches!(version, DesignPositionVersion::V4) {
        None
    } else {
        Some(read_freedoms(ctx, bytes, view)?)
    };
    let references = [read_reference(bytes, view)?, read_reference(bytes, view)?];
    let selector = view.u32_le()?;
    let freedoms = match leading {
        Some(freedoms) => freedoms,
        None => read_freedoms(ctx, bytes, view)?,
    };
    keep::<DesignCapturedJoint>(ctx, view.position() - start)?;
    Some(DesignCapturedJoint {
        references,
        selector,
        freedoms,
    })
}

/// Charge one record of a joint list and the text of its `encoded` bytes.
fn keep<T>(ctx: &DecodeContext<'_>, encoded: usize) -> Option<()> {
    ctx.retain_bytes(
        u64_from_index(std::mem::size_of::<T>() + 2 * encoded),
        "retain an F3D captured-position joint",
    )
    .ok()
}

fn read_freedoms(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    view: &mut View<'_>,
) -> Option<Vec<DesignCapturedFreedom>> {
    let count = view.u32_le()?;
    let count = view.counted(u64::from(count), FREEDOM_MIN_LEN)?.get();
    let mut freedoms = Vec::new();
    for _ in 0..count {
        let start = view.position();
        let freedom = read_freedom(bytes, view)?;
        keep::<DesignCapturedFreedom>(ctx, view.position() - start)?;
        freedoms.push(freedom);
    }
    Some(freedoms)
}

fn read_freedom(bytes: &[u8], view: &mut View<'_>) -> Option<DesignCapturedFreedom> {
    Some(DesignCapturedFreedom {
        leading_word: view.u32_le()?,
        leading_value: FiniteReal::new(view.f64_le()?)?,
        reference: read_reference(bytes, view)?,
        reference_word: view.u32_le()?,
        code: view.u32_le()?,
        value: FiniteReal::new(view.f64_le()?)?,
        trailing_byte: view.u8()?,
    })
}

fn read_reference(bytes: &[u8], view: &mut View<'_>) -> Option<ReferenceFields<String, String>> {
    let read = read_reference_fields(bytes, view.position());
    read.reference.as_ref()?;
    view.seek(read.end)?;
    Some(read.fields.into_owned())
}

fn read_row(bytes: &[u8], view: &mut View<'_>) -> Option<DesignCapturedPosition> {
    let flag = match view.u8()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let reference_at = view.position();
    let read = read_reference_fields(bytes, reference_at);
    read.reference.as_ref()?;
    let (target, _) = read.fields.local()?;
    let target = Located {
        offset: u64_from_index(reference_at.checked_add(1)?),
        value: u32::try_from(target).ok()?,
    };
    view.seek(read.end)?;
    let matrix = match view.u8()? {
        0 => {
            let offset = u64_from_index(view.position());
            let mut values = [FiniteReal::ZERO; 16];
            let mut coefficients =
                view.child(view.position(), view.position().checked_add(matrix::LEN)?)?;
            for value in &mut values {
                *value = FiniteReal::new(coefficients.f64_le()?)?;
            }
            view.seek(coefficients.position())?;
            Some(Located {
                value: values,
                offset,
            })
        }
        1 => None,
        _ => return None,
    };
    Some(DesignCapturedPosition {
        flag,
        target,
        matrix,
        path_index: None,
        occurrence: None,
    })
}

#[cfg(test)]
mod tests;

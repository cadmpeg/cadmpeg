use super::assembly_operand_paths::{exact_position_operand_path, StreamTypes};
use crate::bytes::reference_fields::{read_reference_fields, ReferenceFields};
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
use cadmpeg_core::decode::{u64_from_index, DecodeContext, ResourceLimit, View};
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

/// The loss for the assumption that reads the joints of `positions`.
pub(super) fn assumed_joints(
    scope: &DesignParameterScope,
    positions: &DesignCapturedPositions,
) -> Option<LossNote> {
    (matches!(positions.class_version, DesignPositionVersion::V6)
        && positions
            .prefix
            .as_ref()
            .is_some_and(|prefix| !prefix.joints.is_empty()))
    .then(|| {
        crate::loss::F3dLossCode::PositionPrefixAssumed.note(format!(
            "Position scope {}: the joint count of version 6 is read from the last u32 before the joints, and the joints in the field order of version 5.",
            scope.id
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

/// The retained bytes of one reading of a Position. The session is charged once,
/// when the reading is complete, so a reading that fails costs nothing.
struct Cost<'a, 'b> {
    ctx: &'a DecodeContext<'b>,
    bytes: std::cell::Cell<u64>,
}

impl<'a, 'b> Cost<'a, 'b> {
    fn new(ctx: &'a DecodeContext<'b>) -> Self {
        Self {
            ctx,
            bytes: std::cell::Cell::new(0),
        }
    }

    /// Add `bytes` before they are allocated.
    fn add(&self, bytes: u64) -> Result<(), ResourceLimit> {
        let total = self.bytes.get() + bytes;
        if total > self.ctx.retained_bytes_available() {
            return self.admit(total);
        }
        self.bytes.set(total);
        Ok(())
    }

    /// Add one record of a joint list and the text of its `encoded` bytes.
    fn record<T>(&self, encoded: usize) -> Option<()> {
        self.add(u64_from_index(std::mem::size_of::<T>() + 2 * encoded))
            .ok()
    }

    fn admit(&self, bytes: u64) -> Result<(), ResourceLimit> {
        self.ctx
            .admit_optional(bytes, 0, "retain an F3D captured Position")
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
    let read = |cost: &Cost<'_, '_>, prefix: Option<DesignCapturedPrefix>, view, count| {
        let Some(rows) = read_rows(cost, bounded, view, count)? else {
            return Ok(None);
        };
        let positions = DesignCapturedPositions {
            class_version: version,
            operation_base_version: operation_base,
            prefix,
            rows,
            paths: Vec::new(),
        };
        with_paths(cost, bytes, records, scope, types, positions)
    };
    let cost = Cost::new(ctx);
    if let Some((prefix, view, count)) = read_prefix(&cost, bounded, scope, version) {
        if let Some(positions) = read(&cost, Some(prefix), view, count)? {
            return Ok(Some(positions));
        }
    }
    match single_row(bounded, end, scope, version) {
        Some((view, count)) => read(&Cost::new(ctx), None, view, count),
        None => Ok(None),
    }
}

/// `positions` with the operand path of each row target; `None` when a budget
/// refuses a path or the record does not fill its scope.
fn with_paths(
    cost: &Cost<'_, '_>,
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
                let path = match exact_position_operand_path(
                    bytes,
                    records,
                    scope,
                    types,
                    &position.target,
                    |retained| cost.add(retained).map_err(CodecError::from),
                ) {
                    Ok(path) => path,
                    Err(CodecError::ResourceLimit(_)) => return Ok(None),
                    Err(error) => return Err(error),
                };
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
    Ok(
        (positions.valid_for_scope(scope) && cost.admit(cost.bytes.get()).is_ok())
            .then_some(positions),
    )
}

/// The `count` rows that fill `view`; `None` also when a budget refuses them.
fn read_rows(
    cost: &Cost<'_, '_>,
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
    if cost.add(retained).is_err() {
        return Ok(None);
    }
    let mut rows = cost
        .ctx
        .alloc_filled(count, empty, "decode F3D captured positions")?;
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
    cost: &Cost<'_, '_>,
    bytes: &'a [u8],
    scope: &DesignParameterScope,
    version: DesignPositionVersion,
) -> Option<(DesignCapturedPrefix, View<'a>, usize)> {
    let (mut view, flag, joint_count) = joint_list(bytes, scope, version)?;
    let mut joints = Vec::new();
    for _ in 0..joint_count {
        joints.push(read_joint(cost, bytes, &mut view, version)?);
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
    cost: &Cost<'_, '_>,
    bytes: &[u8],
    view: &mut View<'_>,
    version: DesignPositionVersion,
) -> Option<DesignCapturedJoint> {
    let start = view.position();
    let leading = if matches!(version, DesignPositionVersion::V4) {
        None
    } else {
        Some(read_freedoms(cost, bytes, view)?)
    };
    let references = [read_reference(bytes, view)?, read_reference(bytes, view)?];
    let selector = view.u32_le()?;
    let freedoms = match leading {
        Some(freedoms) => freedoms,
        None => read_freedoms(cost, bytes, view)?,
    };
    cost.record::<DesignCapturedJoint>(view.position() - start)?;
    Some(DesignCapturedJoint {
        references,
        selector,
        freedoms,
    })
}

fn read_freedoms(
    cost: &Cost<'_, '_>,
    bytes: &[u8],
    view: &mut View<'_>,
) -> Option<Vec<DesignCapturedFreedom>> {
    let count = view.u32_le()?;
    let count = view.counted(u64::from(count), FREEDOM_MIN_LEN)?.get();
    let mut freedoms = Vec::new();
    for _ in 0..count {
        let start = view.position();
        let freedom = read_freedom(bytes, view)?;
        cost.record::<DesignCapturedFreedom>(view.position() - start)?;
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

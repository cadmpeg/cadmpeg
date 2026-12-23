use super::assembly_operand_paths::{exact_position_operand_path, StreamTypes};
use crate::bytes::reference_fields::{read_reference_fields, ReferenceFields};
use crate::layout::{
    captured_position_matrix as matrix, captured_position_prefix as prefix,
    captured_position_row as row, captured_position_suffix as suffix, captured_position_v4 as v4,
};
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::position::{
    DesignCapturedFreedom, DesignCapturedJoint, DesignCapturedPosition, DesignCapturedPositions,
    DesignCapturedPrefix, FREEDOM_FIXED_LEN,
};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::identity::Located;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use std::collections::BTreeSet;

pub(crate) const TYPE_GUID: &str = "8EE00B00-76BB-49AB-8C25-E837FEC5BDA5";
pub(crate) const KIND: &str = "Position";
pub(super) const NULL_GUID: &str = "00000000-0000-0000-0000-000000000000";

#[derive(Clone, Copy)]
pub(super) enum PositionLayout {
    V4,
    V5,
    V6,
}

impl PositionLayout {
    pub(super) fn admits_locator_version(self, version: u32) -> bool {
        match self {
            Self::V4 => matches!(version, 2 | 3),
            Self::V5 => version == 3,
            Self::V6 => version == 5,
        }
    }
}

pub(super) fn registered(
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> Option<PositionLayout> {
    let (guid, version) = types.get(&u64::from(scope.record_index))?;
    if !guid.eq_ignore_ascii_case(TYPE_GUID) {
        return None;
    }
    match version {
        4 => Some(PositionLayout::V4),
        5 => Some(PositionLayout::V5),
        6 => Some(PositionLayout::V6),
        _ => None,
    }
}

/// The loss for the assumption that reads the prefix of `positions`.
pub(super) fn assumed_prefix(
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
    positions: &DesignCapturedPositions,
) -> Option<LossNote> {
    let assumption = match &positions.prefix {
        None => "the bytes before the row count are not a joint list, and the row is read at the fixed place of a one-joint prefix",
        Some(prefix)
            if !prefix.joints.is_empty()
                && matches!(registered(scope, types), Some(PositionLayout::V6)) =>
        {
            "the joints of version 6 are read in the field order of version 5"
        }
        Some(_) => return None,
    };
    Some(
        crate::loss::F3dLossCode::PositionPrefixAssumed
            .note(format!("Position scope {}: {assumption}.", scope.id)),
    )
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

pub(in crate::design) fn decode(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> Result<Option<DesignCapturedPositions>, CodecError> {
    let Some(layout) = registered(scope, types) else {
        return Ok(None);
    };
    let Some(end) = usize::try_from(scope.reference_count_offset()).ok() else {
        return Ok(None);
    };
    let Some(bounded) = bytes.get(..end) else {
        return Ok(None);
    };
    let general = match read_prefix(ctx, bounded, scope, layout)? {
        Some((prefix, view, count)) => {
            read_rows(ctx, bounded, view, count)?.map(|rows| (Some(prefix), rows))
        }
        None => None,
    };
    let (prefix, mut rows) = match general {
        Some(read) => read,
        None => match single_row(bounded, scope, layout) {
            Some((view, count)) => match read_rows(ctx, bounded, view, count)? {
                Some(rows) => (None, rows),
                None => return Ok(None),
            },
            None => return Ok(None),
        },
    };
    let mut paths = Vec::new();
    let mut by_target = std::collections::BTreeMap::new();
    for position in &mut rows {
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
                    let index = paths.len();
                    paths.push(path);
                    index
                });
                entry.insert(index);
                index
            }
        };
    }
    let positions = DesignCapturedPositions {
        prefix,
        rows,
        paths,
    };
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
fn suffix_identity_at(bytes: &[u8], end: usize) -> Option<usize> {
    let at = end.checked_sub(suffix::LEN - suffix::IDENTITY_LENGTH)?;
    let mut tail = View::over_retained(bytes).child(at, end)?;
    if tail.u32_le()? != suffix::IDENTITY_LENGTH_VALUE {
        return None;
    }
    for expected in NULL_GUID.encode_utf16() {
        if tail.u16_le()? != expected {
            return None;
        }
    }
    (tail.take(suffix::ZERO_TAIL_VALUE.len())? == suffix::ZERO_TAIL_VALUE && tail.is_empty())
        .then_some(at)
}

/// Whether an empty reference table counted at `count_at` follows a Position
/// suffix.
pub(super) fn empty_reference_table_at(bytes: &[u8], count_at: usize) -> bool {
    View::u32_le_at(bytes, count_at) == Some(0) && suffix_identity_at(bytes, count_at).is_some()
}

/// The end of the rows of a scope whose reference count is at the end of
/// `bytes`.
fn rows_end(bytes: &[u8], layout: PositionLayout) -> Option<usize> {
    let identity_at = suffix_identity_at(bytes, bytes.len())?;
    match layout {
        PositionLayout::V4 => Some(identity_at),
        PositionLayout::V5 | PositionLayout::V6 => {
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
    layout: PositionLayout,
) -> Result<Option<(DesignCapturedPrefix, View<'a>, usize)>, CodecError> {
    let Some((mut view, flag, joint_count)) = joint_list(bytes, scope, layout) else {
        return Ok(None);
    };
    let mut joints = Vec::new();
    for _ in 0..joint_count {
        let Some(joint) = read_joint(ctx, bytes, &mut view, layout)? else {
            return Ok(None);
        };
        joints.push(joint);
    }
    let count = view
        .u32_le()
        .and_then(|count| view.counted(u64::from(count), row::LEN));
    Ok(count.map(|count| (DesignCapturedPrefix { flag, joints }, view, count.get())))
}

fn joint_list<'a>(
    bytes: &'a [u8],
    scope: &DesignParameterScope,
    layout: PositionLayout,
) -> Option<(View<'a>, bool, usize)> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let mut view = View::over_retained(bytes).child(start, rows_end(bytes, layout)?)?;
    view.seek(start.checked_add(prefix::ZERO_RUN)?)?;
    if view.take(prefix::ZERO_RUN_VALUE.len())? != prefix::ZERO_RUN_VALUE {
        return None;
    }
    let flag = match view.u8()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    if (flag || matches!(layout, PositionLayout::V6)) && view.u32_le()? != prefix::ZERO_WORD_VALUE {
        return None;
    }
    let count = view.u32_le()?;
    let count = view.counted(u64::from(count), JOINT_MIN_LEN)?.get();
    Some((view, flag, count))
}

/// The one row of the fixed version-4 form, whose bytes before the row count
/// are not a joint list.
fn single_row<'a>(
    bytes: &'a [u8],
    scope: &DesignParameterScope,
    layout: PositionLayout,
) -> Option<(View<'a>, usize)> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let row_count = View::u32_le_at(bytes, start.checked_add(v4::ROW_COUNT)?)?;
    if !matches!(layout, PositionLayout::V4)
        || start.checked_add(v4::LEN)? != bytes.len()
        || row_count != v4::ROW_COUNT_VALUE
    {
        return None;
    }
    let rows =
        View::over_retained(bytes).child(start.checked_add(v4::ROW)?, rows_end(bytes, layout)?)?;
    let count = rows.counted(u64::from(row_count), row::LEN)?.get();
    Some((rows, count))
}

/// Two null references, the selector, and the freedom count.
const JOINT_MIN_LEN: usize = 2 + 4 + 4;
/// A freedom with a null reference.
const FREEDOM_MIN_LEN: usize = FREEDOM_FIXED_LEN + 1;

fn read_joint(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    view: &mut View<'_>,
    layout: PositionLayout,
) -> Result<Option<DesignCapturedJoint>, CodecError> {
    let start = view.position();
    let leading = if matches!(layout, PositionLayout::V4) {
        None
    } else {
        match read_freedoms(ctx, bytes, view)? {
            Some(freedoms) => Some(freedoms),
            None => return Ok(None),
        }
    };
    let references = (|| {
        let references = [read_reference(bytes, view)?, read_reference(bytes, view)?];
        Some((references, view.u32_le()?))
    })();
    let Some((references, selector)) = references else {
        return Ok(None);
    };
    let freedoms = match leading {
        Some(freedoms) => freedoms,
        None => match read_freedoms(ctx, bytes, view)? {
            Some(freedoms) => freedoms,
            None => return Ok(None),
        },
    };
    retain::<DesignCapturedJoint>(ctx, view.position() - start)?;
    Ok(Some(DesignCapturedJoint {
        references,
        selector,
        freedoms,
    }))
}

/// Charge one record of a joint list and the text of its `encoded` bytes.
fn retain<T>(ctx: &DecodeContext<'_>, encoded: usize) -> Result<(), CodecError> {
    ctx.retain_bytes(
        u64_from_index(std::mem::size_of::<T>() + encoded),
        "retain an F3D captured-position joint",
    )
}

fn read_freedoms(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    view: &mut View<'_>,
) -> Result<Option<Vec<DesignCapturedFreedom>>, CodecError> {
    let count = view
        .u32_le()
        .and_then(|count| view.counted(u64::from(count), FREEDOM_MIN_LEN));
    let Some(count) = count else {
        return Ok(None);
    };
    let mut freedoms = Vec::new();
    for _ in 0..count.get() {
        let start = view.position();
        let Some(freedom) = read_freedom(bytes, view) else {
            return Ok(None);
        };
        retain::<DesignCapturedFreedom>(ctx, view.position() - start)?;
        freedoms.push(freedom);
    }
    Ok(Some(freedoms))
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

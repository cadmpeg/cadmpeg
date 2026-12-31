#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::assembly_operand_paths::{
    admitted_position_path, position_operand_path, PositionLocators, PositionPath,
    WIDE_PATH_LOCATOR_TYPE_GUID,
};
use super::shared_frames::zeros;
use crate::design::decode::joint_motion::JOINT_TYPE_GUID;
use crate::design::decode::meta::StreamTypes;
use crate::layout::{
    captured_position_prefix as prefix, captured_position_row as row,
    captured_position_suffix as suffix, captured_position_v4 as v4,
    captured_position_v4_path_wrapper as v4_wrapper,
};
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::decode::{u64_from_index, DecodeArena, DecodeContext, Rollback, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::reference_fields::{read_reference_fields, ReferenceFields};
use cadmpeg_f3d_native::bytes::skip_empty_prologue;
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandPath;
use cadmpeg_f3d_native::records::feature::position::{
    suffix_zero_counts, DesignCapturedFreedom, DesignCapturedJoint, DesignCapturedPosition,
    DesignCapturedPositions, DesignCapturedPrefix, DesignPositionVersion, FREEDOM_FIXED_LEN,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

pub(crate) const TYPE_GUID: &str = "8EE00B00-76BB-49AB-8C25-E837FEC5BDA5";
pub(crate) const OPERATION_BASE_TYPE_GUID: &str = "A2052F46-21B4-4AAA-9AF1-C371F0AB6CAB";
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
    let (guid, version) = types.get(u64::from(scope.record_index))?;
    guid.eq_ignore_ascii_case(TYPE_GUID)
        .then(|| DesignPositionVersion::try_from(version).ok())
        .flatten()
}

pub(crate) fn operation_base_version<'a>(
    rows: impl IntoIterator<Item = &'a cadmpeg_f3d_native::records::entity_header::SegmentTypeData>,
) -> Option<u32> {
    crate::metastream::sole_type_version(
        rows.into_iter()
            .map(|row| (row.module.as_str(), row.type_guid.as_str(), row.version)),
        (OPERATION_BASE_TYPE_GUID, None),
    )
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

fn stores_inline_guid(bytes: &[u8], row: &DesignCapturedPosition) -> bool {
    usize::try_from(row.target.offset)
        .ok()
        .and_then(|at| at.checked_add(std::mem::size_of::<u64>()))
        .and_then(|at| View::u32_le_at(bytes, at))
        == Some(suffix::IDENTITY_LENGTH_VALUE)
}

fn names_registered_records(positions: &DesignCapturedPositions, types: &StreamTypes<'_>) -> bool {
    let is = |record: u64, expected: &str| {
        types
            .get(record)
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

/// Whether the zero-marker wrapper of `path` names several path records.
pub(super) fn joins_path_records(bytes: &[u8], path: &DesignAssemblyOperandPath) -> bool {
    let link = path.link();
    path.record_index.checked_add(1) < Some(link.wrapper_record_index)
        && usize::try_from(link.wrapper_byte_offset)
            .ok()
            .and_then(|at| at.checked_add(v4_wrapper::MARKER))
            .and_then(|at| bytes.get(at))
            == Some(&v4_wrapper::MARKER_VALUE)
}

/// The loss for the assumptions that read `positions` (DR-4471).
pub(super) fn assumptions(
    bytes: &[u8],
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
    positions: &DesignCapturedPositions,
    path_set_aside: bool,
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
    if positions
        .paths
        .iter()
        .any(|path| joins_path_records(bytes, path))
    {
        assumed.push(
            "the path records of one wrapper are read as one path in the order of the references (DR-550)"
                .to_owned(),
        );
    }
    if path_set_aside {
        assumed.push(
            "a locator path has priority over another complete path: first a path of one record or of a marker-one wrapper, then a path of several records of a zero-marker wrapper, then a path whose wrapper ends the stream (DR-550)"
                .to_owned(),
        );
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

fn attempt<T>(
    ctx: &DecodeContext<'_>,
    reading: impl FnOnce(&DecodeContext<'_>) -> Result<Option<T>, CodecError>,
) -> Result<Option<T>, CodecError> {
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

/// The locators of the paths that [`join_paths`] reads, by the row target.
#[derive(Default)]
pub(in crate::design) struct OpenPaths(Vec<(Located<u32>, PositionLocators)>);

impl OpenPaths {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// The captured positions of `scope`, and the paths that wait for
/// [`join_paths`].
pub(in crate::design) fn decode(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
    operation_base: Option<u32>,
) -> Result<Option<(DesignCapturedPositions, OpenPaths)>, CodecError> {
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

fn with_paths(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
    mut positions: DesignCapturedPositions,
) -> Result<Option<(DesignCapturedPositions, OpenPaths)>, CodecError> {
    let mut open = OpenPaths::default();
    let mut by_target = std::collections::BTreeMap::new();
    for position in &mut positions.rows {
        position.path_index = match by_target.entry(position.target.value) {
            std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let read =
                    position_operand_path(ctx, bytes, records, scope, types, &position.target)?;
                let (index, locators) = match read {
                    PositionPath::Common(path, locators) => {
                        positions.paths.push(*path);
                        (positions.paths.len().checked_sub(1), locators)
                    }
                    PositionPath::Other(locators) => (None, locators),
                };
                if !locators.is_empty() {
                    open.0.push((position.target, locators));
                }
                *entry.insert(index)
            }
        };
    }
    Ok(positions
        .valid_for_scope(scope)
        .then_some((positions, open)))
}

/// Gives the rows of `positions` the paths of `open` that the budget holds, and
/// says whether a path has priority over another complete path. Each scope of
/// the stream reads its own rows and paths before this.
pub(super) fn join_paths(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
    positions: &mut DesignCapturedPositions,
    open: OpenPaths,
) -> bool {
    let mut set_aside = false;
    let mut joined = std::collections::BTreeMap::new();
    let mut read = positions
        .paths
        .iter()
        .map(|path| path.link().locator_record_index)
        .collect::<std::collections::BTreeSet<_>>();
    for (target, locators) in open.0 {
        if !read.insert(target.value) {
            set_aside = true;
        } else if let Some((path, preferred)) =
            admitted_position_path(ctx, bytes, scope, types, &target, locators)
        {
            set_aside |= preferred;
            joined.insert(target.value, path);
        }
    }
    if joined.is_empty() {
        return set_aside;
    }
    joined.extend(
        std::mem::take(&mut positions.paths)
            .into_iter()
            .map(|path| (path.link().locator_record_index, path)),
    );
    let mut indices = std::collections::BTreeMap::new();
    for position in &mut positions.rows {
        let target = position.target.value;
        position.path_index = *indices.entry(target).or_insert_with(|| {
            positions.paths.push(joined.remove(&target)?);
            positions.paths.len().checked_sub(1)
        });
    }
    set_aside
}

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
    let retained_per_row = const {
        std::mem::size_of::<DesignCapturedPosition>()
            + 4 * std::mem::size_of::<(u32, Option<usize>)>()
    };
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

fn suffix_identity_at(bytes: &[u8], end: usize, operation_base: Option<u32>) -> Option<usize> {
    suffix_zero_counts(operation_base)
        .iter()
        .find_map(|zeros| identity_before_zeros(bytes, end, *zeros))
}

fn identity_before_zeros(bytes: &[u8], end: usize, zero_run: usize) -> Option<usize> {
    let at = end.checked_sub(
        zero_run.checked_add(const { suffix::ZERO_TAIL - suffix::IDENTITY_LENGTH })?,
    )?;
    let mut tail = View::over_retained(bytes).child(at, end)?;
    if tail.u32_le()? != suffix::IDENTITY_LENGTH_VALUE {
        return None;
    }
    for expected in NULL_GUID.encode_utf16() {
        if tail.u16_le()? != expected {
            return None;
        }
    }
    zeros(&mut tail, zero_run)?;
    tail.is_empty().then_some(at)
}

pub(super) fn empty_reference_table_at(
    bytes: &[u8],
    count_at: usize,
    operation_base: Option<u32>,
) -> bool {
    View::u32_le_at(bytes, count_at) == Some(0)
        && suffix_identity_at(bytes, count_at, operation_base).is_some()
}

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
    let presence_at = view.position().checked_add(prefix::ZERO_RUN_VALUE.len())?;
    skip_empty_prologue(&mut view)?;
    let flag = bytes.get(presence_at) == Some(&1);
    let version_word = matches!(version, DesignPositionVersion::V6);
    if version_word && view.u32_le()? != prefix::ZERO_WORD_VALUE {
        return None;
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

const JOINT_MIN_LEN: usize = 2 + 4 + 4;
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
    keep::<DesignCapturedJoint>(ctx, view.position().checked_sub(start)?)?;
    Some(DesignCapturedJoint {
        references,
        selector,
        freedoms,
    })
}

fn keep<T>(ctx: &DecodeContext<'_>, encoded: usize) -> Option<()> {
    let encoded_twice = encoded.checked_mul(2)?;
    let retained = std::mem::size_of::<T>().checked_add(encoded_twice)?;
    ctx.retain_bytes(
        u64_from_index(retained),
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
        keep::<DesignCapturedFreedom>(ctx, view.position().checked_sub(start)?)?;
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
        0 => Some(Located::read(view, |view| {
            let mut values = [FiniteReal::ZERO; 16];
            for value in &mut values {
                *value = FiniteReal::new(view.f64_le()?)?;
            }
            Some(values)
        })?),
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

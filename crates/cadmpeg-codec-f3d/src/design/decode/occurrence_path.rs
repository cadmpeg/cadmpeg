// SPDX-License-Identifier: Apache-2.0
//! Shared framing for Fusion occurrence-path wrapper (`FF415D89`) and typed
//! occurrence-path (`96CBEA21`) records.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::take_reference;
use cadmpeg_f3d_native::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::mesh::{DesignOccurrenceKey, DesignRelaxedGuidText};

use super::scopes::shared_frames::zero_run_end;
use super::text::{fixed_relaxed_guid_text, occurrence_key_text};
use crate::layout::{
    assembly_operand_path_wrapper as wrapper, assembly_root_operand_path as root,
    indexed_design_record_header as header,
};

pub(crate) const PATH_WRAPPER_TYPE_GUID: &str = "FF415D89-A1DB-44AC-B824-E9A772B86ED4";
pub(crate) const PATH_WRAPPER_VERSION: u32 = 1;
pub(crate) const TYPED_OCCURRENCE_PATH_VERSION: u32 = 4;
pub(crate) const OCCURRENCE_KEY_LIMIT: usize = 64;
pub(super) const PATH_ZEROS: usize = 10;
const LOCAL_REFERENCE_LEN: usize = 11;
const ROOT_KEY_TEXT: &str = "00000000-0000-0000-0000-000000000000";

/// Validate a single-path `FF415D89` wrapper frame and return its referenced
/// `96CBEA21` path record index (accepting plain or inline-typed local references).
pub(super) fn parse_wrapper_path(frame: &[u8]) -> Option<u32> {
    zero_run_end(
        frame,
        wrapper::ZERO_RUN_10,
        wrapper::CONSTANT_ONE_BYTE.checked_sub(wrapper::ZERO_RUN_10)?,
    )?;
    if !matches!(frame.get(wrapper::CONSTANT_ONE_BYTE), Some(0 | 1))
        || View::u32_le_at(frame, wrapper::CONSTANT_ONE_WORD)? != 1
    {
        return None;
    }
    let mut at = wrapper::PATH_REFERENCE;
    let (path, inline_type) = take_reference(frame, &mut at)?.into_local()?;
    if inline_type.is_some_and(|guid| !guid.eq_ignore_ascii_case(TYPED_OCCURRENCE_PATH_TYPE_GUID)) {
        return None;
    }
    let extra = at
        .checked_sub(wrapper::PATH_REFERENCE)?
        .checked_sub(LOCAL_REFERENCE_LEN)?;
    (at == frame.len() && frame.len() == wrapper::LEN.checked_add(extra)?)
        .then(|| u32::try_from(path).ok())?
}

/// Validate a zero-count `96CBEA21` root occurrence-path frame and return its
/// `(root_key, first_identity, second_identity)`.
pub(super) fn parse_root_path(
    frame: &[u8],
) -> Option<(
    DesignRelaxedGuidText,
    DesignRelaxedGuidText,
    DesignRelaxedGuidText,
)> {
    if frame.len() != root::LEN
        || View::u32_le_at(frame, root::EMPTY_REFERENCE)? != 0
        || View::u64_le_at(frame, root::CONSTANT_ONE)? != 1
        || View::u32_le_at(frame, root::CONSTANT_TWO)? != 2
        || frame.get(root::ZERO_TAIL..root::LEN)? != [0; 8]
    {
        return None;
    }
    let (root_key, _) = fixed_relaxed_guid_text(frame, root::ROOT_KEY)?;
    if root_key.as_str() != ROOT_KEY_TEXT {
        return None;
    }
    let (first, _) = fixed_relaxed_guid_text(frame, root::FIRST_IDENTITY)?;
    let (second, _) = fixed_relaxed_guid_text(frame, root::SECOND_IDENTITY)?;
    Some((root_key, first, second))
}

/// `count` occurrence keys that follow one another from `at`, and the offset
/// after the last key.
pub(super) fn occurrence_keys(
    path: &[u8],
    mut at: usize,
    count: usize,
) -> Option<(Vec<Located<DesignOccurrenceKey>>, usize)> {
    if !(1..=OCCURRENCE_KEY_LIMIT).contains(&count) {
        return None;
    }
    let mut keys = Vec::with_capacity(count);
    for _ in 0..count {
        let (value, after) = occurrence_key_text(path, at)?;
        let offset = u64::try_from(at.checked_add(4)?).ok()?;
        keys.push(Located { value, offset });
        at = after;
    }
    Some((keys, at))
}

/// The counted occurrence keys of a `96CBEA21` path frame, outermost first,
/// and the offset after the last key.
pub(super) fn parse_key_run(path: &[u8]) -> Option<(Vec<DesignOccurrenceKey>, usize)> {
    let count_at = zero_run_end(path, header::LEN, PATH_ZEROS)?;
    let count = usize::try_from(View::u32_le_at(path, count_at)?).ok()?;
    let (keys, at) = occurrence_keys(path, count_at.checked_add(4)?, count)?;
    Some((keys.into_iter().map(|key| key.value).collect(), at))
}

/// The keys of a `96CBEA21` path frame that continues with an identity GUID
/// pair closed by the marker `2`, and the second GUID of the pair.
pub(super) fn parse_path_keys(
    path: &[u8],
) -> Option<(Vec<DesignOccurrenceKey>, DesignRelaxedGuidText)> {
    let (keys, at) = parse_key_run(path)?;
    let (_, after_first) = fixed_relaxed_guid_text(path, at)?;
    let (context, after_second) = fixed_relaxed_guid_text(path, after_first)?;
    (View::u32_le_at(path, after_second)? == 2).then_some((keys, context))
}

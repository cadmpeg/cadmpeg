// SPDX-License-Identifier: Apache-2.0
//! Shared framing for Fusion occurrence-path wrapper (`FF415D89`) and typed
//! occurrence-path (`96CBEA21`) records.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::{take_reference, zeros_in};
use cadmpeg_f3d_native::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::mesh::{DesignOccurrenceKey, DesignRelaxedGuidText};

use super::scopes::shared_frames::zero_run_end;
use super::text::{fixed_relaxed_guid_text, occurrence_key_text};
use crate::layout::{
    assembly_operand_path_wrapper as wrapper, assembly_root_operand_path as root,
    indexed_design_record_header as header,
};
use crate::metastream::raw_indexed_record_header_at;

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
    wrapper_head(frame, 0)?;
    if View::u32_le_at(frame, wrapper::CONSTANT_ONE_WORD)? != 1 {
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

/// The head of the path wrapper record at `at`: ten zero bytes, then a byte 0
/// or 1. The counted path references follow it.
pub(super) fn wrapper_head(bytes: &[u8], at: usize) -> Option<()> {
    zero_run_end(
        bytes,
        at.checked_add(wrapper::ZERO_RUN_10)?,
        wrapper::CONSTANT_ONE_BYTE.checked_sub(wrapper::ZERO_RUN_10)?,
    )?;
    matches!(
        bytes.get(at.checked_add(wrapper::CONSTANT_ONE_BYTE)?),
        Some(0 | 1)
    )
    .then_some(())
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

/// What follows the occurrence keys of a path record that states identities.
pub(super) struct PathSuffix {
    pub(super) identity_guids: Vec<Located<DesignRelaxedGuidText>>,
    pub(super) pair_words: Vec<Located<u32>>,
    pub(super) occurrence_lists: Vec<Vec<Located<DesignOccurrenceKey>>>,
}

/// The suffix at `keys_end` of the path record `frame`: two identity GUID pairs,
/// each closed by the u32 2, and a zero tail. A `typed` path stores a pair word
/// after each u32 2, and can store occurrence identity lists in place of the
/// tail.
pub(super) fn parse_path_suffix(frame: &[u8], keys_end: usize, typed: bool) -> Option<PathSuffix> {
    let mut at = keys_end;
    let mut suffix = PathSuffix {
        identity_guids: Vec::new(),
        pair_words: Vec::new(),
        occurrence_lists: Vec::new(),
    };
    identity_pair(frame, &mut at, &mut suffix.identity_guids)?;
    if View::u32_le_at(frame, at)? != 2 {
        return None;
    }
    let word_at = at.checked_add(4)?;
    let word = View::u32_le_at(frame, word_at)?;
    if typed {
        suffix.pair_words.push(Located {
            value: word,
            offset: u64::try_from(word_at).ok()?,
        });
    } else if word != 0 {
        return None;
    }
    at = at.checked_add(8)?;
    identity_pair(frame, &mut at, &mut suffix.identity_guids)?;
    if View::u32_le_at(frame, at)? != 2 {
        return None;
    }
    at = at.checked_add(4)?;
    if typed {
        if let Some(word) = View::u32_le_at(frame, at) {
            suffix.pair_words.push(Located {
                value: word,
                offset: u64::try_from(at).ok()?,
            });
        }
    }
    if zeros_in(frame, at..frame.len()) {
        return Some(suffix);
    }
    if !typed || View::u32_le_at(frame, at)? > 1 {
        return None;
    }
    let lists = usize::try_from(View::u32_le_at(frame, at.checked_add(4)?)?).ok()?;
    if lists > 64 {
        return None;
    }
    at = at.checked_add(8)?;
    for _ in 0..lists {
        let count = usize::try_from(View::u32_le_at(frame, at)?).ok()?;
        let (list, after) = occurrence_keys(frame, at.checked_add(4)?, count)?;
        at = after;
        suffix.occurrence_lists.push(list);
    }
    zeros_in(frame, at..frame.len()).then_some(suffix)
}

/// Two identity GUIDs that follow one another from `at`.
pub(super) fn identity_pair(
    frame: &[u8],
    at: &mut usize,
    guids: &mut Vec<Located<DesignRelaxedGuidText>>,
) -> Option<()> {
    for _ in 0..2 {
        let (value, after) = fixed_relaxed_guid_text(frame, *at)?;
        guids.push(Located {
            value,
            offset: u64::try_from(at.checked_add(4)?).ok()?,
        });
        *at = after;
    }
    Some(())
}

/// The counted occurrence keys of the path record that starts at `start` and
/// ends at the end of `bytes`, outermost first, and what follows them. A record
/// of class 329 or 330 can end after its keys. A `typed` suffix is read as
/// [`parse_path_suffix`] states.
pub(super) fn parse_path_record(
    bytes: &[u8],
    start: usize,
    typed: bool,
) -> Option<(Vec<Located<DesignOccurrenceKey>>, Option<PathSuffix>)> {
    let count_at = zero_run_end(bytes, start.checked_add(header::LEN)?, PATH_ZEROS)?;
    let count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
    let (keys, at) = occurrence_keys(bytes, count_at.checked_add(4)?, count)?;
    if at == bytes.len() {
        let class_tag = raw_indexed_record_header_at(bytes, start)?.class_tag;
        return matches!(&class_tag, b"329" | b"330").then_some((keys, None));
    }
    let suffix = parse_path_suffix(bytes, at, typed)?;
    Some((keys, Some(suffix)))
}

/// The keys of a typed path record, and the second identity GUID of its first
/// pair when the record states identities.
pub(super) fn parse_path_keys(
    path: &[u8],
) -> Option<(Vec<DesignOccurrenceKey>, Option<DesignRelaxedGuidText>)> {
    let (keys, suffix) = parse_path_record(path, 0, true)?;
    let context = match suffix {
        Some(suffix) => Some(suffix.identity_guids.into_iter().nth(1)?.value),
        None => None,
    };
    Some((keys.into_iter().map(|key| key.value).collect(), context))
}

#[cfg(test)]
mod tests {
    use super::parse_path_keys;
    use crate::test_support::lp_utf16;

    /// A typed path record of class 300 with one occurrence key and both
    /// identity pairs, and the length of its frame through the first u32 2.
    fn typed_path() -> (Vec<u8>, usize) {
        let guid = "01234567-89ab-cdef-0123-456789abcdef";
        let mut path = 3u32.to_le_bytes().to_vec();
        path.extend_from_slice(b"300");
        path.extend_from_slice(&7u32.to_le_bytes());
        path.extend_from_slice(&[0; 10]);
        path.extend_from_slice(&1u32.to_le_bytes());
        lp_utf16(&mut path, "12");
        lp_utf16(&mut path, guid);
        lp_utf16(&mut path, guid);
        path.extend_from_slice(&2u32.to_le_bytes());
        let first_pair_end = path.len();
        path.extend_from_slice(&0u32.to_le_bytes());
        lp_utf16(&mut path, guid);
        lp_utf16(&mut path, guid);
        path.extend_from_slice(&2u32.to_le_bytes());
        path.extend_from_slice(&[0; 8]);
        (path, first_pair_end)
    }

    #[test]
    fn a_typed_path_cut_after_its_first_identity_pair_states_no_keys() {
        let (path, first_pair_end) = typed_path();
        assert!(parse_path_keys(&path).is_some());
        assert!(parse_path_keys(&path[..first_pair_end]).is_none());
    }
}

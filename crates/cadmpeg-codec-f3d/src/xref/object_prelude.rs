// SPDX-License-Identifier: Apache-2.0
//! The object prelude of a compact legacy external placement.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::Utf16Controls;

use super::{legacy_prefix, take_legacy_occurrence_reference, LegacyOccurrenceTarget};
use cadmpeg_f3d_native::bytes::{
    lp_ascii_strict, lp_utf16_bounded_view, take_reference, Reference,
};

const NAME_UNITS_MAX: usize = 64;

pub(super) fn end(body: &[u8], target: &LegacyOccurrenceTarget<'_>, at: usize) -> Option<usize> {
    let mut at = at;
    let flag = match take_reference(body, &mut at)? {
        Reference::Null => 0,
        Reference::CrossSegment {
            target,
            inline_type_guid: None,
            ..
        } if target != 0 => 1,
        _ => return None,
    };
    let count = View::u32_le_at(body, at)?;
    if count == 0 {
        return None;
    }
    at = at.checked_add(4)?;
    for _ in 0..count {
        let (name, next) = lp_ascii_strict(body, at, 1..=NAME_UNITS_MAX)?;
        if !name.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return None;
        }
        at = next;
    }
    if body.get(at) != Some(&flag) {
        return None;
    }
    at = at.checked_add(1)?;
    let record = View::u64_le_at(body, legacy_prefix::ENTITY)?;
    if take_reference(body, &mut at)?.local()? != (record, None) {
        return None;
    }
    match take_reference(body, &mut at)? {
        Reference::Null => {}
        Reference::Local {
            target,
            inline_type_guid: None,
        } if target != 0 => {}
        _ => return None,
    }
    if !target.names_same(&take_legacy_occurrence_reference(body, &mut at)?) {
        return None;
    }
    let (_, end) = lp_utf16_bounded_view(body, at, 1..=NAME_UNITS_MAX, Utf16Controls::Allow)?;
    Some(end)
}

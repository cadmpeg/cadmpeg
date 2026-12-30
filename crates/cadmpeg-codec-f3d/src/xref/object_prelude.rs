// SPDX-License-Identifier: Apache-2.0
//! The object prelude of a compact legacy external placement.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::Utf16Controls;

use super::{legacy_prefix, take_legacy_occurrence_reference, LegacyOccurrenceTarget};
use cadmpeg_f3d_native::bytes::{
    lp_utf16_bounded_view, take_occurrence_prelude_header, take_reference, Reference,
};

const NAME_UNITS_MAX: usize = 64;

pub(super) fn end(body: &[u8], target: &LegacyOccurrenceTarget<'_>, at: usize) -> Option<usize> {
    let mut at = at;
    let record = View::u64_le_at(body, legacy_prefix::ENTITY)?;
    take_occurrence_prelude_header(body, &mut at, record, |_| Some(()), |(), _, _| {})?;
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

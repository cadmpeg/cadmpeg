// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::delete_face::face_scope_frame;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

const IDENTITY_COUNT_OFFSETS: [usize; 3] = [
    crate::layout::unstitch_prologue_compact::IDENTITY_COUNT,
    crate::layout::unstitch_prologue_marked::IDENTITY_COUNT,
    crate::layout::unstitch_prologue_extended::IDENTITY_COUNT,
];
const RUN_COUNTS_AND_NULL_GUID_BYTES: u64 = 91;
const MARKED_REFERENCE_BYTES: u64 = 11;

pub(crate) fn known_unstitch_frame(scope: &DesignParameterScope) -> bool {
    let Some((count_offset, tail_length)) = face_scope_frame(scope) else {
        return false;
    };
    let Ok(references) = u64::try_from(scope.reference_members().len()) else {
        return false;
    };
    let label_bytes = scope
        .label
        .as_ref()
        .map_or(0, |label| label.value.encode_utf16().count());
    let fixed_tail = u64::try_from(label_bytes)
        .ok()
        .and_then(|units| units.checked_mul(2))
        .and_then(|bytes| tail_length.checked_sub(bytes));
    fixed_tail.is_some_and(|tail| matches!(tail, 76..=78))
        && IDENTITY_COUNT_OFFSETS.iter().any(|start| {
            references
                .checked_mul(MARKED_REFERENCE_BYTES)
                .and_then(|bytes| bytes.checked_add(RUN_COUNTS_AND_NULL_GUID_BYTES))
                .and_then(|bytes| bytes.checked_add(u64::try_from(*start).ok()?))
                .and_then(|minimum| count_offset.checked_sub(minimum))
                .is_some_and(|extra| extra.checked_rem(MARKED_REFERENCE_BYTES) == Some(0))
        })
}

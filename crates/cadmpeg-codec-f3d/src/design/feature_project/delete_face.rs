// SPDX-License-Identifier: Apache-2.0
//! `DeleteFace` and `SurfaceDeleteFace` scope projection.

use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

pub(super) fn face_scope_frame(scope: &DesignParameterScope) -> Option<(u64, u64)> {
    let count_offset = scope
        .reference_count_offset()
        .checked_sub(scope.byte_offset())?;
    let reference_bytes = u64::try_from(scope.reference_members().len())
        .ok()?
        .checked_mul(11)?;
    let kind_offset = scope
        .reference_count_offset()
        .checked_add(12)?
        .checked_add(reference_bytes)?;
    if scope.kind_offset() != kind_offset {
        return None;
    }
    let kind_bytes = u64::try_from(scope.source_kind_name().encode_utf16().count())
        .ok()?
        .checked_mul(2)?;
    let tail_length = scope
        .paired_byte_offset()
        .checked_sub(kind_offset.checked_add(kind_bytes)?)?;
    Some((count_offset, tail_length))
}

/// The frame of a `DeleteFace` scope whose references are typed: 51 bytes per
/// reference-table entry, with the count at offset 163 or 167 and the typed
/// scope tail. `None` for any other frame.
fn typed_delete_face_frame(scope: &DesignParameterScope) -> Option<()> {
    if scope.kind_name() != "DeleteFace"
        || !matches!(
            scope
                .reference_count_offset()
                .checked_sub(scope.byte_offset())?,
            163 | 167
        )
    {
        return None;
    }
    let reference_bytes = u64::try_from(scope.reference_members().len())
        .ok()?
        .checked_mul(u64::try_from(cadmpeg_f3d_native::bytes::TYPED_LOCAL_REFERENCE_LEN).ok()?)?;
    let kind_offset = scope
        .reference_count_offset()
        .checked_add(12)?
        .checked_add(reference_bytes)?;
    let kind_bytes = u64::try_from(scope.source_kind_name().encode_utf16().count())
        .ok()?
        .checked_mul(2)?;
    (scope.kind_offset() == kind_offset
        && scope.paired_byte_offset()
            == kind_offset.checked_add(kind_bytes)?.checked_add(
                u64::try_from(crate::layout::typed_reference_parameter_scope_tail::LEN).ok()?,
            )?)
    .then_some(())
}

pub(crate) fn known_delete_face_frame(scope: &DesignParameterScope) -> bool {
    if typed_delete_face_frame(scope).is_some() {
        return true;
    }
    let Some((count_offset, tail_length)) = face_scope_frame(scope) else {
        return false;
    };
    let known_count = match scope.kind_name() {
        "DeleteFace" => matches!(count_offset, 123 | 127 | 131),
        "SurfaceDeleteFace" => matches!(count_offset, 123 | 127 | 128 | 131 | 134 | 138 | 142),
        _ => false,
    };
    known_count
        && u64::try_from(
            scope
                .label
                .as_ref()
                .map_or(0, |label| label.value.encode_utf16().count()),
        )
        .ok()
        .and_then(|units| units.checked_mul(2))
        .and_then(|bytes| tail_length.checked_sub(bytes))
        .is_some_and(|tail| matches!(tail, 76..=78))
}

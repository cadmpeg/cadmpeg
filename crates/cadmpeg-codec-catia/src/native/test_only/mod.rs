// SPDX-License-Identifier: Apache-2.0
//! Test-only CATIA native decode/load/store helpers.

mod test_consolidated;
mod test_legacy;
mod test_links;
pub(super) mod test_load;
mod test_zero_entity;

/// Requires that each record has the id that its place in the arena gives.
pub(super) fn require_ordered_records<T, K: Ord>(
    records: &[T],
    arena: &str,
    id_and_position: impl for<'a> Fn(&'a T) -> (&'a str, K),
    defective: impl Fn(&T) -> bool,
    message: impl FnOnce(&str) -> String,
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    require_ordered_records_named(
        records,
        |index, _| format!("catia:{arena}#{index}"),
        id_and_position,
        defective,
        message,
    )
}

/// Requires that each record of a consolidated table is named by its byte offset,
/// is valid in itself, and starts after the record before it.
pub(super) fn require_consolidated_records<T>(
    records: &[T],
    kind: &str,
    id_and_offset: impl for<'a> Fn(&'a T) -> (&'a str, u64),
    defective: impl Fn(&T) -> bool,
    message: impl FnOnce(&str) -> String,
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    require_ordered_records_named(
        records,
        |_, record| super::consolidated_id(kind, id_and_offset(record).1),
        &id_and_offset,
        defective,
        message,
    )
}

/// Requires that each record has its expected id, is valid in itself, and starts
/// after the record before it.
pub(super) fn require_ordered_records_named<T, K: Ord>(
    records: &[T],
    expected_id: impl Fn(usize, &T) -> String,
    id_and_position: impl for<'a> Fn(&'a T) -> (&'a str, K),
    defective: impl Fn(&T) -> bool,
    message: impl FnOnce(&str) -> String,
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    let mut previous = None;
    for (index, record) in records.iter().enumerate() {
        let (id, position) = id_and_position(record);
        if id != expected_id(index, record)
            || defective(record)
            || previous.is_some_and(|previous| previous >= position)
        {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(message(id)));
        }
        previous = Some(position);
    }
    Ok(())
}

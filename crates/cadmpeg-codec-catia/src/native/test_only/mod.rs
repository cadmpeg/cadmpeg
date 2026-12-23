// SPDX-License-Identifier: Apache-2.0
//! Test-only CATIA native decode/load/store helpers.

mod test_consolidated;
mod test_legacy;
mod test_links;
pub(super) mod test_load;
mod test_zero_entity;

/// Refuses the first record that is not named `catia:{arena}#{index}`, does not
/// lie after the previous record, or is `defective`.
pub(super) fn require_ordered_records<T, K: Ord>(
    records: &[T],
    arena: &str,
    id_and_position: impl for<'a> Fn(&'a T) -> (&'a str, K),
    defective: impl Fn(&T) -> bool,
    message: impl FnOnce(&str) -> String,
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    let mut previous = None;
    for (index, record) in records.iter().enumerate() {
        let (id, position) = id_and_position(record);
        if id != format!("catia:{arena}#{index}")
            || defective(record)
            || previous.is_some_and(|previous| previous >= position)
        {
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(message(id)));
        }
        previous = Some(position);
    }
    Ok(())
}

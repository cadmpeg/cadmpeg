// SPDX-License-Identifier: Apache-2.0
//! Counts of the records that a projection leaves unresolved, by cause.

use std::collections::BTreeMap;
use std::num::NonZeroUsize;

use cadmpeg_core::CodecError;

pub(crate) fn count_unresolved<C: Ord>(
    counts: &mut BTreeMap<C, NonZeroUsize>,
    cause: C,
) -> Result<(), CodecError> {
    match counts.entry(cause) {
        std::collections::btree_map::Entry::Vacant(entry) => {
            entry.insert(NonZeroUsize::MIN);
        }
        std::collections::btree_map::Entry::Occupied(mut entry) => {
            let count = entry.get().checked_add(1).ok_or_else(|| {
                CodecError::malformed("Inventor unresolved projection count overflows")
            })?;
            entry.insert(count);
        }
    }
    Ok(())
}

// SPDX-License-Identifier: Apache-2.0
//! Internal native record, construction-history, and arena types for `cadmpeg-codec-f3d`.
//!
//! All modules are `#[doc(hidden)]` implementation details of the F3D codec family.

#[doc(hidden)]
pub mod bytes;
#[doc(hidden)]
pub mod history_records;
#[doc(hidden)]
pub mod ids;
/// Byte-offset constants generated from `docs/layouts/f3d.toml`.
mod layout;
#[doc(hidden)]
pub mod native;
#[doc(hidden)]
pub mod records;
#[doc(hidden)]
pub mod scoped;
mod wire_forms;

pub(crate) fn sole_position<T>(items: &[T], mut pred: impl FnMut(&T) -> bool) -> Option<usize> {
    let mut matches = items
        .iter()
        .enumerate()
        .filter(|(_, item)| pred(item))
        .map(|(index, _)| index);
    let index = matches.next()?;
    matches.next().is_none().then_some(index)
}

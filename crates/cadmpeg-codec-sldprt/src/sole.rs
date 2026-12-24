// SPDX-License-Identifier: Apache-2.0
//! The one value that a set of candidates gives.

/// The item of `items`, when there is exactly one.
pub(crate) fn sole<T>(items: impl IntoIterator<Item = T>) -> Option<T> {
    let mut items = items.into_iter();
    let first = items.next()?;
    items.next().is_none().then_some(first)
}

/// The first of `items`, when every later item equals it. Reads no item after
/// the first that differs.
pub(crate) fn unanimous<T: PartialEq>(items: impl IntoIterator<Item = T>) -> Option<T> {
    unanimous_by(items, T::eq)
}

/// The first of `items`, when every later item is the `same` as it. Reads no
/// item after the first that differs.
pub(crate) fn unanimous_by<T>(
    items: impl IntoIterator<Item = T>,
    same: impl Fn(&T, &T) -> bool,
) -> Option<T> {
    let mut items = items.into_iter();
    let first = items.next()?;
    items.all(|item| same(&item, &first)).then_some(first)
}

// SPDX-License-Identifier: Apache-2.0
//! The one value that several readings give.

/// The value that every one of `items` has, or `None` where two differ or
/// there is none.
pub fn unanimous<T: PartialEq>(items: impl IntoIterator<Item = T>) -> Option<T> {
    unanimous_by(items, T::eq)
}

/// As [`unanimous`], where `same` tells whether an item, given first, agrees
/// with the first one.
pub fn unanimous_by<T>(
    items: impl IntoIterator<Item = T>,
    same: impl Fn(&T, &T) -> bool,
) -> Option<T> {
    let mut items = items.into_iter();
    let first = items.next()?;
    items.all(|item| same(&item, &first)).then_some(first)
}

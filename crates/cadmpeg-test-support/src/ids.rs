// SPDX-License-Identifier: Apache-2.0
//! Identities that a test states as text.

/// The typed identity that `text` spells.
///
/// # Panics
///
/// Panics if `text` is not an identity of the type `T`.
pub fn mint<T>(text: &str) -> T
where
    T: TryFrom<String>,
    T::Error: std::fmt::Debug,
{
    T::try_from(text.to_owned()).expect(text)
}

/// The first element of `items` whose key equals `id`.
///
/// # Panics
///
/// Panics if no element has `id`.
#[track_caller]
pub fn find_by_id<'a, T>(items: &'a [T], id: &str, key: impl Fn(&T) -> &str) -> &'a T {
    items
        .iter()
        .find(|item| key(item) == id)
        .unwrap_or_else(|| panic!("missing {id}"))
}

/// Mutable form of [`find_by_id`].
///
/// # Panics
///
/// Panics if no element has `id`.
#[track_caller]
pub fn find_by_id_mut<'a, T>(items: &'a mut [T], id: &str, key: impl Fn(&T) -> &str) -> &'a mut T {
    items
        .iter_mut()
        .find(|item| key(item) == id)
        .unwrap_or_else(|| panic!("missing {id}"))
}

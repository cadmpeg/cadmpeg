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

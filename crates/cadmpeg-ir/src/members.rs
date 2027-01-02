// SPDX-License-Identifier: Apache-2.0
//! Ordered member sequences and their distinct-membership checks.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::hash::Hash;

const PAIRWISE_DISTINCT_MAX: usize = 16;

pub(crate) fn distinct<T: Eq + Hash>(values: &[T], include: impl Fn(&T) -> bool) -> bool {
    if values.len() <= PAIRWISE_DISTINCT_MAX {
        let mut included = [None; PAIRWISE_DISTINCT_MAX];
        for (count, value) in values.iter().filter(|value| include(value)).enumerate() {
            if included[..count].contains(&Some(value)) {
                return false;
            }
            included[count] = Some(value);
        }
        return true;
    }
    let mut seen = HashSet::with_capacity(values.len());
    values
        .iter()
        .filter(|value| include(value))
        .all(|value| seen.insert(value))
}

pub(crate) fn insert<T: PartialEq>(values: &mut Vec<T>, value: T) -> bool {
    if values.contains(&value) {
        return false;
    }
    values.push(value);
    true
}

/// A nonempty sequence of members in source order.
///
/// The members stay contiguous: the sequence is read through slice patterns
/// and slice methods. The mint refuses an empty list, `push` only grows, and
/// `DerefMut` hands out `&mut [T]`, which cannot shorten the sequence, so no
/// reader has to ask whether a member is there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "{T}NonEmptyMembers"))]
#[serde(transparent)]
#[cfg_attr(feature = "schema", schemars(extend("minItems" = 1)))]
pub struct NonEmptyMembers<T>(pub(crate) Vec<T>);

impl<T> TryFrom<Vec<T>> for NonEmptyMembers<T> {
    type Error = BodySelectionError;
    fn try_from(value: Vec<T>) -> Result<Self, Self::Error> {
        if value.is_empty() {
            return Err(BodySelectionError::Empty);
        }
        Ok(Self(value))
    }
}

impl<T> NonEmptyMembers<T> {
    /// Construct a sequence with one member.
    pub fn one(member: T) -> Self {
        Self(vec![member])
    }

    /// Append a member while retaining the nonempty witness.
    pub fn push(&mut self, member: T) {
        self.0.push(member);
    }

    /// Map the members in source order while retaining the nonempty witness.
    pub fn map<U>(self, map: impl FnMut(T) -> U) -> NonEmptyMembers<U> {
        NonEmptyMembers(self.0.into_iter().map(map).collect())
    }

    /// The members in source order.
    pub fn as_slice(&self) -> &[T] {
        &self.0
    }
}

impl<T> std::ops::Deref for NonEmptyMembers<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<T> IntoIterator for NonEmptyMembers<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a, T> IntoIterator for &'a NonEmptyMembers<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for NonEmptyMembers<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        cadmpeg_core::absent_key::deserialize_validated::<_, Vec<T>, _>(
            deserializer,
            |values| Self::try_from(values).ok(),
            "body selection set must not be empty",
        )
    }
}

impl<T> std::ops::DerefMut for NonEmptyMembers<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        &mut self.0
    }
}

impl<'a, T> IntoIterator for &'a mut NonEmptyMembers<T> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter_mut()
    }
}

/// Distinct members in source order, including an empty sequence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(transparent)]
pub struct DistinctMembers<T>(pub(crate) Vec<T>);

impl<T> Default for DistinctMembers<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T: Eq + std::hash::Hash> TryFrom<Vec<T>> for DistinctMembers<T> {
    type Error = DistinctMembersError;
    fn try_from(value: Vec<T>) -> Result<Self, Self::Error> {
        if !distinct(&value, |_| true) {
            return Err(DistinctMembersError::Invalid("members must be distinct"));
        }
        Ok(Self(value))
    }
}

impl<T: PartialEq> DistinctMembers<T> {
    /// Append a member unless it is already present, and return whether it was appended.
    pub fn insert(&mut self, value: T) -> bool {
        insert(&mut self.0, value)
    }
}

impl<T> DistinctMembers<T> {
    /// Removes all members.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Retains members that satisfy the predicate without changing their order.
    pub fn retain(&mut self, predicate: impl FnMut(&T) -> bool) {
        self.0.retain(predicate);
    }

    /// Whether the sequence contains no members.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The members in source order.
    pub fn as_slice(&self) -> &[T] {
        &self.0
    }
}

impl<T: Eq + Hash> Extend<T> for DistinctMembers<T> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, iter: I) {
        let mut iter = iter.into_iter();
        while self.0.len() < PAIRWISE_DISTINCT_MAX {
            let Some(member) = iter.next() else {
                return;
            };
            insert(&mut self.0, member);
        }
        let Some(next) = iter.next() else {
            return;
        };
        let (lower, _) = iter.size_hint();
        let capacity = if let Some(total) = self.0.len().checked_add(lower) {
            total
        } else {
            self.0.len()
        };
        let mut seen: std::collections::HashMap<T, usize, crate::identity_hash::FastBuildHasher> =
            std::collections::HashMap::with_capacity_and_hasher(
                capacity,
                crate::identity_hash::FastBuildHasher::default(),
            );
        for member in self.0.drain(..) {
            let order = seen.len();
            seen.entry(member).or_insert(order);
        }
        for member in std::iter::once(next).chain(iter) {
            let order = seen.len();
            seen.entry(member).or_insert(order);
        }
        let mut ordered = Vec::new();
        // discarded-value: fallible pre-allocation hint before filling seen.len() slots
        let _ = ordered.try_reserve_exact(seen.len());
        ordered.extend(std::iter::repeat_with(|| None).take(seen.len()));
        for (member, order) in seen {
            if let Some(slot) = ordered.get_mut(order) {
                *slot = Some(member);
            }
        }
        self.0.extend(ordered.into_iter().flatten());
    }
}

impl<T: Eq + Hash> FromIterator<T> for DistinctMembers<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        let mut members = Self::default();
        members.extend(iter);
        members
    }
}

impl<T> std::ops::Deref for DistinctMembers<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<'a, T> IntoIterator for &'a DistinctMembers<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'de, T: Deserialize<'de> + Eq + std::hash::Hash> Deserialize<'de> for DistinctMembers<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        cadmpeg_core::absent_key::deserialize_validated::<_, Vec<T>, _>(
            deserializer,
            |values| Self::try_from(values).ok(),
            "members must be distinct",
        )
    }
}

/// Failure to construct a body-selection member set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum BodySelectionError {
    /// A selection set contains no members.
    #[error("body selection set must not be empty")]
    Empty,
    /// A body occurs more than once in the set.
    #[error("body selection set repeats a body")]
    RepeatedBody,
    /// A native selection member is empty or contains only whitespace.
    #[error("body selection member must not be blank")]
    BlankNativeMember,
    /// A native member occurs more than once in the set.
    #[error("body selection set repeats a native member")]
    RepeatedNativeMember,
    /// The standard allocator refused context-free selection storage.
    #[error("selection member allocation failed")]
    Allocation,
}

/// Invalid collection membership.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DistinctMembersError {
    /// The collection violates its member constraint.
    #[error("{0}")]
    Invalid(&'static str),
}

impl From<DistinctMembersError> for cadmpeg_core::CodecError {
    fn from(error: DistinctMembersError) -> Self {
        match error {
            DistinctMembersError::Invalid(message) => Self::malformed(message),
        }
    }
}

rewrite_record!(DistinctMembers<T>, [T]; (field0));
rewrite_record!(NonEmptyMembers<T>, [T]; (field0));

#[cfg(test)]
mod tests {
    mod distinct_members;

    use super::{distinct, PAIRWISE_DISTINCT_MAX};

    #[test]
    fn distinct_matches_on_both_sides_of_the_pairwise_bound() {
        for len in [
            0,
            1,
            2,
            PAIRWISE_DISTINCT_MAX,
            PAIRWISE_DISTINCT_MAX + 1,
            200,
        ] {
            let unique: Vec<_> = (0..len)
                .map(|value| format!("test:model:point#{value}"))
                .collect();
            assert!(distinct(&unique, |_| true), "{len}");
            if len < 2 {
                continue;
            }
            let mut repeated = unique.clone();
            repeated[len - 1] = repeated[0].clone();
            assert!(!distinct(&repeated, |_| true), "{len}");
            let first = repeated[0].clone();
            assert!(distinct(&repeated, |value| *value != first), "{len}");
        }
    }
}

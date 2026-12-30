// SPDX-License-Identifier: Apache-2.0
//! Row lists that hold one row without a heap allocation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
pub(super) enum Rows<T> {
    #[default]
    Empty,
    One(T),
    Many(Vec<T>),
}

impl<T> Rows<T> {
    #[inline]
    pub(super) fn push(&mut self, value: T) {
        match self {
            Self::Empty => *self = Self::One(value),
            Self::Many(items) => items.push(value),
            Self::One(_) => {
                let Self::One(first) = std::mem::replace(self, Self::Empty) else {
                    return;
                };
                *self = Self::Many(vec![first, value]);
            }
        }
    }

    #[inline]
    pub(super) fn as_slice(&self) -> &[T] {
        match self {
            Self::Empty => &[],
            Self::One(item) => std::slice::from_ref(item),
            Self::Many(items) => items.as_slice(),
        }
    }
}

impl<T: Clone> Rows<T> {
    #[inline]
    pub(super) fn assign_slice(&mut self, rows: &[T]) {
        match rows {
            [] => *self = Self::Empty,
            [single] => *self = Self::One(single.clone()),
            _ => match self {
                Self::Many(vec) => {
                    vec.clear();
                    vec.extend_from_slice(rows);
                }
                _ => *self = Self::Many(rows.to_vec()),
            },
        }
    }

    #[inline]
    pub(super) fn extend_from_slice(&mut self, rows: &[T]) {
        match self {
            Self::Empty => self.assign_slice(rows),
            Self::Many(items) => items.extend_from_slice(rows),
            Self::One(_) => {
                let Self::One(first) = std::mem::replace(self, Self::Empty) else {
                    return;
                };
                let mut items = rows
                    .len()
                    .checked_add(1)
                    .map_or_else(Vec::new, Vec::with_capacity);
                items.push(first);
                items.extend_from_slice(rows);
                *self = Self::Many(items);
            }
        }
    }
}

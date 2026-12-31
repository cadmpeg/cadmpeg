// SPDX-License-Identifier: Apache-2.0
//! Inline list holding up to two elements without heap allocation.

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) enum SmallList<T> {
    #[default]
    Empty,
    One(T),
    Two([T; 2]),
    Many(Vec<T>),
}

impl<T: Copy> SmallList<T> {
    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    #[inline]
    pub(crate) fn as_slice(&self) -> &[T] {
        match self {
            Self::Empty => &[],
            Self::One(item) => std::slice::from_ref(item),
            Self::Two(pair) => pair.as_slice(),
            Self::Many(items) => items.as_slice(),
        }
    }

    #[inline]
    pub(crate) fn push(&mut self, value: T) {
        match self {
            Self::Empty => *self = Self::One(value),
            Self::One(first) => *self = Self::Two([*first, value]),
            Self::Two([a, b]) => *self = Self::Many(vec![*a, *b, value]),
            Self::Many(items) => items.push(value),
        }
    }

    #[inline]
    pub(crate) fn iter(&self) -> std::iter::Copied<std::slice::Iter<'_, T>> {
        self.as_slice().iter().copied()
    }
}

impl<T: Copy + PartialEq> SmallList<T> {
    #[inline]
    pub(crate) fn contains(&self, value: &T) -> bool {
        self.as_slice().contains(value)
    }

    #[inline]
    pub(crate) fn insert_unique(&mut self, value: T) -> bool {
        if self.contains(&value) {
            return false;
        }
        self.push(value);
        true
    }

    #[inline]
    pub(crate) fn swap_remove(&mut self, value: &T) -> bool {
        match self {
            Self::Empty => false,
            Self::One(a) if a == value => {
                *self = Self::Empty;
                true
            }
            Self::One(_) => false,
            Self::Two([a, b]) => {
                if a == value {
                    *self = Self::One(*b);
                    true
                } else if b == value {
                    *self = Self::One(*a);
                    true
                } else {
                    false
                }
            }
            Self::Many(items) => {
                let Some(pos) = items.iter().position(|item| item == value) else {
                    return false;
                };
                items.swap_remove(pos);
                *self = match items.as_slice() {
                    [] => Self::Empty,
                    [a] => Self::One(*a),
                    [a, b] => Self::Two([*a, *b]),
                    _ => return true,
                };
                true
            }
        }
    }
}

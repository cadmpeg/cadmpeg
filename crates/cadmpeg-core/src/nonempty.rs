// SPDX-License-Identifier: Apache-2.0
//! Nonempty sequences with allocation-free transfer.

/// A sequence that holds at least one value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NonEmpty<T> {
    initial: Vec<T>,
    last: T,
}

impl<T> NonEmpty<T> {
    /// Transfer admitted storage without allocation, copying or shifting elements.
    pub fn from_admitted_vec(mut values: Vec<T>) -> Option<Self> {
        let last = values.pop()?;
        Some(Self {
            initial: values,
            last,
        })
    }

    /// Collects an iterator into a nonempty sequence, or returns `None` when it
    /// yields no value.
    pub fn new(values: impl IntoIterator<Item = T>) -> Option<Self> {
        Self::from_admitted_vec(values.into_iter().collect())
    }

    /// Iterates over the values in order.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &T> + Clone {
        self.initial.iter().chain(std::iter::once(&self.last))
    }

    /// Returns the number of values.
    pub fn len(&self) -> usize {
        self.initial.len() + 1
    }

    /// Returns `false`; a `NonEmpty` always holds at least one value.
    pub const fn is_empty(&self) -> bool {
        false
    }

    /// Returns the first value.
    pub fn first(&self) -> &T {
        self.initial.first().unwrap_or(&self.last)
    }

    /// Returns the last value.
    pub fn last(&self) -> &T {
        &self.last
    }

    /// Returns the value at `index`.
    pub fn get(&self, index: usize) -> Option<&T> {
        if index == self.initial.len() {
            Some(&self.last)
        } else {
            self.initial.get(index)
        }
    }

    /// Maps each value, keeping the order.
    pub fn map<U>(self, mut map: impl FnMut(T) -> U) -> NonEmpty<U> {
        let initial = self.initial.into_iter().map(&mut map).collect();
        NonEmpty {
            initial,
            last: map(self.last),
        }
    }

    /// Maps each value with a fallible closure and returns `None` when one
    /// closure call returns `None`.
    pub fn try_map<U>(self, mut map: impl FnMut(T) -> Option<U>) -> Option<NonEmpty<U>> {
        let initial = self
            .initial
            .into_iter()
            .map(&mut map)
            .collect::<Option<Vec<_>>>()?;
        let last = map(self.last)?;
        Some(NonEmpty { initial, last })
    }
}

impl<T> NonEmpty<Option<T>> {
    /// Transposes a nonempty sequence of options into an optional nonempty
    /// sequence; returns `None` when any value is `None`.
    pub fn transpose(self) -> Option<NonEmpty<T>> {
        self.try_map(|value| value)
    }
}

impl<T> IntoIterator for NonEmpty<T> {
    type Item = T;
    type IntoIter = std::iter::Chain<std::vec::IntoIter<T>, std::iter::Once<T>>;

    fn into_iter(self) -> Self::IntoIter {
        self.initial.into_iter().chain(std::iter::once(self.last))
    }
}

#[cfg(test)]
mod tests {
    use super::NonEmpty;

    #[test]
    fn nonempty_admitted_transfer_preserves_storage_and_sequence() {
        let mut values = Vec::with_capacity(32);
        values.extend([10, 20, 30]);
        let storage = values.as_ptr();
        let capacity = values.capacity();
        let values = NonEmpty::from_admitted_vec(values).expect("three admitted values");
        assert_eq!(values.initial.as_ptr(), storage);
        assert_eq!(values.initial.capacity(), capacity);
        assert_eq!(values.iter().copied().collect::<Vec<_>>(), [10, 20, 30]);
        assert_eq!((*values.first(), *values.last(), values.len()), (10, 30, 3));
        assert_eq!(values.get(2), Some(&30));
        assert_eq!(values.get(3), None);
        assert_eq!(values.into_iter().collect::<Vec<_>>(), [10, 20, 30]);
        assert!(NonEmpty::<u8>::from_admitted_vec(Vec::new()).is_none());
    }

    #[test]
    fn nonempty_mapping_preserves_visitation_order_and_singletons() {
        for input in [vec![10], vec![10, 20, 30]] {
            let mut visited = Vec::new();
            let mapped = NonEmpty::from_admitted_vec(input.clone())
                .expect("input is nonempty")
                .map(|value| {
                    visited.push(value);
                    value + 1
                });
            assert_eq!(visited, input);
            assert_eq!(
                mapped.into_iter().collect::<Vec<_>>(),
                input.iter().map(|value| value + 1).collect::<Vec<_>>()
            );
            visited.clear();
            let mapped = NonEmpty::from_admitted_vec(input.clone())
                .expect("input is nonempty")
                .try_map(|value| {
                    visited.push(value);
                    Some(value + 1)
                })
                .expect("mapping admits every value");
            assert_eq!(visited, input);
            assert_eq!(
                mapped.into_iter().collect::<Vec<_>>(),
                input.iter().map(|value| value + 1).collect::<Vec<_>>()
            );
        }
    }
}

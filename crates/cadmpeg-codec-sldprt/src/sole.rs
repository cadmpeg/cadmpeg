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

/// The key of `first` and the key of `second` whose values `fits` accepts,
/// when each such pair has the same two keys. No key pairs with itself.
pub(crate) fn only_match<K: Copy + PartialEq, A: Copy, B: Copy>(
    first: &[(K, A)],
    second: &[(K, B)],
    fits: impl Fn(A, B) -> bool,
) -> Option<[K; 2]> {
    let fits = &fits;
    same_two(first.iter().flat_map(|&(a, left)| {
        second
            .iter()
            .filter(move |&&(b, right)| a != b && fits(left, right))
            .map(move |&(b, _)| [a, b])
    }))
}

/// The two keys of `items` whose values `fits` accepts, in their order, when
/// each such pair has the same two keys.
pub(crate) fn only_pair<K: Copy + PartialEq, V: Copy>(
    items: &[(K, V)],
    fits: impl Fn(V, V) -> bool,
) -> Option<[K; 2]> {
    let fits = &fits;
    same_two(items.iter().enumerate().flat_map(|(index, &(a, left))| {
        items[index + 1..]
            .iter()
            .filter(move |&&(b, right)| a != b && fits(left, right))
            .map(move |&(b, _)| [a, b])
    }))
}

/// The first of `pairs`, when every later pair has its two keys.
fn same_two<K: Copy + PartialEq>(pairs: impl IntoIterator<Item = [K; 2]>) -> Option<[K; 2]> {
    let mut pairs = pairs.into_iter();
    let [a, b] = pairs.next()?;
    pairs
        .all(|pair| pair == [a, b] || pair == [b, a])
        .then_some([a, b])
}

#[cfg(test)]
mod tests {
    use super::{only_match, only_pair};

    #[test]
    fn a_second_pair_of_other_items_leaves_no_answer() {
        let apart = |gap: i32| move |a: i32, b: i32| (a - b).abs() == gap;
        let items = [('a', 0), ('b', 5), ('c', 12)];
        assert_eq!(only_pair(&items, apart(5)), Some(['a', 'b']));
        assert_eq!(only_pair(&items, apart(6)), None);
        let items = [('a', 0), ('b', 5), ('c', 10)];
        assert_eq!(only_pair(&items, apart(5)), None);
    }

    #[test]
    fn a_pair_found_from_both_lists_is_one_pair() {
        let both = [('a', 0), ('b', 5)];
        let apart = |a: i32, b: i32| (a - b).abs() == 5;
        assert_eq!(only_match(&both, &both, apart), Some(['a', 'b']));
        assert_eq!(only_match(&both[..1], &both, apart), Some(['a', 'b']));
        assert_eq!(only_match(&both, &both, |a, b| a == b), None);
    }
}

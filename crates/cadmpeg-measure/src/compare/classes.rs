// SPDX-License-Identifier: Apache-2.0
//! Compatibility classes of the bodies of two documents.
//!
//! Compatibility over the bodies of both documents, across and within the
//! two sides, splits them into connected classes. A class is clean when
//! every two of its bodies are compatible; a clean class pairs its bodies of
//! the two documents by multiplicity in ID order and leaves the surplus
//! unmatched. A class that is not clean is ambiguous.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::disjoint_set;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Class {
    Paired(Vec<(usize, usize)>),
    Unmatched(usize),
    Unmeasured(usize),
    Ambiguous(Vec<usize>),
}

pub(super) fn classes(sides: &[bool], measurable: &[bool], edges: &[(usize, usize)]) -> Vec<Class> {
    let count = sides.len();
    let mut parent: Vec<usize> = (0..count).collect();
    let mut found = Vec::new();
    for (index, measured) in measurable.iter().enumerate() {
        if !measured {
            found.push(Class::Unmeasured(index));
        }
    }
    for &(first, second) in edges {
        if measurable[first] && measurable[second] {
            disjoint_set::union_to_least(&mut parent, first, second);
        }
    }
    let mut pairs: BTreeMap<usize, usize> = BTreeMap::new();
    for &(first, second) in edges {
        if measurable[first] && measurable[second] {
            let slot = pairs
                .entry(disjoint_set::root(&mut parent, first))
                .or_default();
            if let Some(next) = slot.checked_add(1_usize) {
                *slot = next;
            }
        }
    }
    let mut components: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut order = Vec::new();
    for (index, measured) in measurable.iter().enumerate() {
        if !measured {
            continue;
        }
        let label = disjoint_set::root(&mut parent, index);
        let members = components.entry(label).or_default();
        if members.is_empty() {
            order.push(label);
        }
        members.push(index);
    }
    for label in order {
        let Some(members) = components.remove(&label) else {
            continue;
        };
        let distinct = members
            .len()
            .checked_sub(1_usize)
            .and_then(|other| members.len().checked_mul(other));
        let compatible = pairs.get(&label).copied().unwrap_or_default();
        if distinct.and_then(|ordered| ordered.checked_div(2_usize)) != Some(compatible) {
            found.push(Class::Ambiguous(members));
            continue;
        }
        let a: Vec<usize> = members
            .iter()
            .copied()
            .filter(|member| !sides[*member])
            .collect();
        let b: Vec<usize> = members
            .iter()
            .copied()
            .filter(|member| sides[*member])
            .collect();
        let paired: Vec<(usize, usize)> = a.iter().copied().zip(b.iter().copied()).collect();
        let surplus = if a.len() > b.len() {
            &a[b.len()..]
        } else {
            &b[a.len()..]
        };
        found.extend(surplus.iter().map(|member| Class::Unmatched(*member)));
        if !paired.is_empty() {
            found.push(Class::Paired(paired));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::Class;

    fn classes(
        sides: &[bool],
        measurable: &[bool],
        compatible: &dyn Fn(usize, usize) -> bool,
    ) -> Vec<Class> {
        let count = sides.len();
        let edges: Vec<(usize, usize)> = (0..count)
            .flat_map(|first| (first + 1..count).map(move |second| (first, second)))
            .filter(|(first, second)| compatible(*first, *second))
            .collect();
        super::classes(sides, measurable, &edges)
    }

    #[test]
    fn coincident_bodies_pair_by_multiplicity() {
        let sides = [false, false, true, true];
        let found = classes(&sides, &[true; 4], &|_, _| true);
        assert_eq!(found, [Class::Paired(vec![(0, 2), (1, 3)])]);
    }

    #[test]
    fn a_surplus_body_is_unmatched() {
        let sides = [false, false, true];
        let found = classes(&sides, &[true; 3], &|_, _| true);
        assert_eq!(found, [Class::Unmatched(1), Class::Paired(vec![(0, 2)])]);
    }

    #[test]
    fn a_chain_that_is_not_transitive_is_ambiguous() {
        let sides = [false, true, true];
        let chain = |first: usize, second: usize| first.abs_diff(second) == 1;
        let found = classes(&sides, &[true; 3], &chain);
        assert_eq!(found, [Class::Ambiguous(vec![0, 1, 2])]);
    }

    #[test]
    fn unmeasurable_and_incompatible_bodies_stay_apart() {
        let sides = [false, true, true];
        let found = classes(&sides, &[false, true, true], &|_, _| false);
        assert_eq!(
            found,
            [
                Class::Unmeasured(0),
                Class::Unmatched(1),
                Class::Unmatched(2)
            ]
        );
    }
}

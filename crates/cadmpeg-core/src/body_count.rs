// SPDX-License-Identifier: Apache-2.0
//! Body-count proofs for ordered construction histories.

/// A codec's statement of the effect of one active construction step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyEffect {
    /// Creates the initial body in an empty part.
    First,
    /// Preserves the number of bodies.
    InPlace,
    /// Can increase the number of bodies, but cannot decrease it.
    MaySplit,
    /// Creates one separate body.
    Add,
    /// Creates one or more separate bodies.
    AddSome,
    /// Can decrease the number of bodies.
    MayMergeOrRemove,
    /// Has no body effect, including suppressed and rolled-back steps.
    None,
    /// The effect is not known.
    Unknown,
}

/// Whether it is certain that no body exists after `effect` runs from `empty`.
/// `BodyEffect::None` preserves emptiness; any other effect (including
/// `BodyEffect::Unknown`) clears it.
#[must_use]
pub const fn still_empty(empty: bool, effect: BodyEffect) -> bool {
    empty && matches!(effect, BodyEffect::None)
}

/// Prove that exactly one body exists immediately before each step.
///
/// `final_count` describes the state after these steps, not another saved state.
/// A final count of one bounds an earlier nonempty state only when the suffix
/// cannot decrease its count. Unknown effects in that suffix prevent the proof.
#[must_use]
pub fn single_body_before(steps: &[BodyEffect], final_count: Option<usize>) -> Vec<bool> {
    let mut backward = vec![None; steps.len()];
    let mut end = final_count;
    for (i, effect) in steps.iter().enumerate().rev() {
        end = match effect {
            BodyEffect::InPlace | BodyEffect::None => end,
            BodyEffect::Add => end.and_then(|n| n.checked_sub(1)),
            BodyEffect::First | BodyEffect::AddSome if end == Some(1) => Some(0),
            BodyEffect::MaySplit if matches!(end, Some(0 | 1)) => end,
            _ => None,
        };
        backward[i] = end;
    }
    let mut count = Some(0_usize);
    steps
        .iter()
        .enumerate()
        .map(|(i, effect)| {
            let single = count == Some(1) || (count.is_none() && backward[i] == Some(1));
            count = match effect {
                BodyEffect::First if count == Some(0) => Some(1),
                BodyEffect::Add => count.and_then(|n| n.checked_add(1)),
                BodyEffect::MaySplit if count == Some(0) => Some(0),
                BodyEffect::InPlace | BodyEffect::None => count,
                _ => None,
            };
            single
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        single_body_before, still_empty,
        BodyEffect::{self, Add, AddSome, First, InPlace, MayMergeOrRemove, MaySplit, Unknown},
    };

    #[test]
    fn join_and_cut_preserve_one_body() {
        assert_eq!(
            single_body_before(&[First, InPlace, InPlace], None),
            [false, true, true]
        );
    }

    #[test]
    fn separate_bodies_are_counted() {
        assert_eq!(
            single_body_before(&[First, Add, InPlace], Some(2)),
            [false, true, false]
        );
    }

    #[test]
    fn final_one_bounds_splits_but_not_removals() {
        assert_eq!(
            single_body_before(&[First, MaySplit, InPlace], Some(1)),
            [false, true, true]
        );
        assert_eq!(
            single_body_before(&[First, MaySplit, InPlace, MayMergeOrRemove], Some(1)),
            [false, true, false, false]
        );
    }

    #[test]
    fn bodies_of_an_unknown_number_are_one_only_by_the_final_state() {
        let steps = [AddSome, InPlace, MaySplit];
        assert_eq!(single_body_before(&steps, Some(1)), [false, true, true]);
        assert_eq!(single_body_before(&steps, Some(2)), [false; 3]);
        assert_eq!(single_body_before(&steps, None), [false; 3]);
    }

    #[test]
    fn final_state_can_bound_the_suffix_after_an_unknown() {
        assert_eq!(
            single_body_before(&[Unknown, InPlace], Some(1)),
            [false, true]
        );
        assert_eq!(
            single_body_before(&[Unknown, Add, InPlace], Some(1)),
            [false, false, true]
        );
        assert_eq!(
            single_body_before(&[First, BodyEffect::None, InPlace], None),
            [false, true, true]
        );
    }

    #[test]
    fn still_empty_preserves_empty_across_none_and_clears_otherwise() {
        assert!(still_empty(true, BodyEffect::None));
        assert!(!still_empty(true, First));
        assert!(!still_empty(true, Unknown));
        assert!(!still_empty(false, BodyEffect::None));
        assert!(!still_empty(false, First));
        assert!(!still_empty(false, Unknown));
    }
}

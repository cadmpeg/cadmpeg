// SPDX-License-Identifier: Apache-2.0
//! The stored states that the anchor of a selection names (§5.3, §5.4, §5.8).

use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hash};

use super::refs::Position;
use super::selection::Anchor;

/// Cache mapping `(position, configuration)` after rollback to its resolved
/// effective position.
pub type EffectivePositionCache<P, C, S = RandomState> = HashMap<(P, C), P, S>;

/// Resolves the effective position of `position` in `configuration` with path
/// compression through `cache`.
///
/// The effective position is the position before the stateless features that
/// `position` follows, starting from `rollback(position)`. Every position
/// visited along the post-rollback walk is recorded in `cache`, so repeated
/// lookups across a history step past each stateless position at most once per
/// configuration.
pub fn memoized_effective_position<P, C, S>(
    position: P,
    configuration: C,
    cache: &mut EffectivePositionCache<P, C, S>,
    mut rollback: impl FnMut(P) -> Option<P>,
    mut before_stateless: impl FnMut(&P, C) -> Option<P>,
) -> Option<P>
where
    P: Clone + Eq + Hash,
    C: Copy + Eq + Hash,
    S: BuildHasher,
{
    let first = rollback(position)?;
    if let Some(cached) = cache.get(&(first.clone(), configuration)) {
        return Some(cached.clone());
    }
    let mut trail = Vec::new();
    let mut current = first;
    let effective = loop {
        if let Some(cached) = cache.get(&(current.clone(), configuration)) {
            break cached.clone();
        }
        trail.push(current.clone());
        match before_stateless(&current, configuration) {
            Some(before) => current = before,
            None => break current,
        }
    };
    for visited in trail {
        cache.insert((visited, configuration), effective.clone());
    }
    Some(effective)
}

/// The states of a scope that the anchor of one selection can name.
///
/// The required methods look up what the document states. The provided methods
/// are the rule that finds the states of an anchor.
pub trait AnchoredStates<'a> {
    /// A position in its one spelling.
    type Position: Clone + PartialEq + From<&'a Position>;
    /// A configuration of the scope, or the base of a scope with none.
    type Configuration: Copy;
    /// A stored state.
    type State;

    /// The state entering the feature that holds the selection. `None` where
    /// an ordered container does not place it.
    fn entering(&self) -> Option<Self::Position>;

    /// The position whose state `position` names: the position at the rollback
    /// of the ordered container that `position` is after, `position` itself
    /// where that rollback is unstated, and any other position itself. `None`
    /// where the rollback names no member of the container.
    fn rollback_position(&self, position: Self::Position) -> Option<Self::Position>;

    /// The state entering the feature that `position` is after, where that
    /// feature is stateless in `configuration`. It is earlier in the order of
    /// the containers than `position`.
    fn before_stateless(
        &self,
        position: &Self::Position,
        configuration: Self::Configuration,
    ) -> Option<Self::Position>;

    /// Each configuration of the scope once.
    fn configurations(&self) -> impl Iterator<Item = Self::Configuration>;

    /// Whether the current states of the scope are those of `configuration`.
    fn is_active(&self, configuration: Self::Configuration) -> bool;

    /// Whether the scope states a current geometry.
    fn has_current_geometry(&self) -> bool;

    /// The current geometry of the scope as one state.
    fn current_geometry(&self) -> Option<Self::State>;

    /// The current state at `position`.
    fn current_at(&self, position: &Self::Position) -> Option<Self::State>;

    /// Each current state of the scope and its position.
    fn current_states(&self) -> impl Iterator<Item = (Self::Position, Self::State)>;

    /// The evaluations with content of the state at `position` in
    /// `configuration`.
    fn evaluations(
        &self,
        position: &Self::Position,
        configuration: Self::Configuration,
    ) -> impl Iterator<Item = Self::State>;

    /// The position whose state `anchor` names. `None` where the anchor is
    /// `Native` or `Current`, or names no position the document states.
    fn named_position(&self, anchor: &'a Anchor) -> Option<Self::Position> {
        let position = match anchor {
            Anchor::Input => self.entering()?,
            Anchor::Pinned(position) => position.into(),
            Anchor::Current | Anchor::Native(_) => return None,
        };
        self.rollback_position(position)
    }

    /// Whether `anchor` names a state of the scope that the document does not
    /// store, given that [`Self::anchored`] finds none for it (§5.8).
    fn names_unstored(&self, anchor: &'a Anchor) -> bool {
        match anchor {
            Anchor::Current => !self.has_current_geometry(),
            Anchor::Input | Anchor::Pinned(_) | Anchor::Native(_) => {
                self.named_position(anchor).is_some()
            }
        }
    }

    /// The position whose state `position` holds in `configuration`: the
    /// position before the stateless features that it follows.
    fn effective_position(
        &self,
        position: Self::Position,
        configuration: Self::Configuration,
    ) -> Option<Self::Position> {
        let mut position = self.rollback_position(position)?;
        while let Some(before) = self.before_stateless(&position, configuration) {
            position = before;
        }
        Some(position)
    }

    /// Resolves [`Self::effective_position`] with path compression through
    /// `cache`, so repeated queries step past each stateless position at most
    /// once per configuration.
    fn effective_position_cached<S: BuildHasher>(
        &self,
        position: Self::Position,
        configuration: Self::Configuration,
        cache: &mut EffectivePositionCache<Self::Position, Self::Configuration, S>,
    ) -> Option<Self::Position>
    where
        Self::Position: Eq + Hash,
        Self::Configuration: Eq + Hash,
    {
        memoized_effective_position(
            position,
            configuration,
            cache,
            |pos| self.rollback_position(pos),
            |pos, config| self.before_stateless(pos, config),
        )
    }

    /// The stored states that `anchor` names: the current geometry for
    /// `Current`; for a position, the current state there, else its state in
    /// each configuration.
    fn anchored(&self, anchor: &'a Anchor) -> Vec<Self::State> {
        if matches!(anchor, Anchor::Current) {
            return self.current_geometry().into_iter().collect();
        }
        let Some(position) = self.named_position(anchor) else {
            return Vec::new();
        };
        if let Some(state) = self.current_at(&position) {
            return vec![state];
        }
        let mut stored = Vec::new();
        for configuration in self.configurations() {
            let Some(effective) = self.effective_position(position.clone(), configuration) else {
                continue;
            };
            if self.is_active(configuration) {
                let current = self.current_at(&effective).or_else(|| {
                    self.current_states().find_map(|(at, state)| {
                        (self.effective_position(at, configuration)? == effective).then_some(state)
                    })
                });
                if let Some(state) = current {
                    stored.push(state);
                    continue;
                }
            }
            stored.extend(self.evaluations(&effective, configuration));
        }
        stored
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::HashMap;

    use super::{memoized_effective_position, AnchoredStates};
    use crate::design::refs::Position;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    enum Pos {
        Start,
        After(usize),
        AfterContainer,
        InvalidRollback,
    }

    impl From<&Position> for Pos {
        fn from(_: &Position) -> Self {
            Self::Start
        }
    }

    struct MockHistory {
        stateless: Vec<[bool; 2]>,
        rollback_target: Option<Pos>,
        steps: Cell<usize>,
    }

    impl MockHistory {
        fn all_stateless(count: usize) -> Self {
            Self {
                stateless: vec![[true, true]; count],
                rollback_target: count.checked_sub(1).map(Pos::After),
                steps: Cell::new(0),
            }
        }
    }

    impl AnchoredStates<'_> for MockHistory {
        type Position = Pos;
        type Configuration = usize;
        type State = ();

        fn entering(&self) -> Option<Pos> {
            None
        }

        fn rollback_position(&self, position: Pos) -> Option<Pos> {
            match position {
                Pos::AfterContainer => self.rollback_target,
                Pos::InvalidRollback => None,
                other => Some(other),
            }
        }

        fn before_stateless(&self, position: &Pos, configuration: usize) -> Option<Pos> {
            self.steps.set(self.steps.get() + 1);
            let Pos::After(index) = *position else {
                return None;
            };
            let flags = self.stateless.get(index)?;
            if !flags[configuration] {
                return None;
            }
            Some(index.checked_sub(1).map_or(Pos::Start, Pos::After))
        }

        fn configurations(&self) -> impl Iterator<Item = usize> {
            0..2
        }

        fn is_active(&self, _: usize) -> bool {
            false
        }

        fn has_current_geometry(&self) -> bool {
            false
        }

        fn current_geometry(&self) -> Option<()> {
            None
        }

        fn current_at(&self, _: &Pos) -> Option<()> {
            None
        }

        fn current_states(&self) -> impl Iterator<Item = (Pos, ())> {
            std::iter::empty()
        }

        fn evaluations(&self, _: &Pos, _: usize) -> impl Iterator<Item = ()> {
            std::iter::empty()
        }
    }

    #[test]
    fn memoized_effective_position_steps_linearly_in_forward_and_reverse_order() {
        let count = 500;

        let forward = MockHistory::all_stateless(count);
        let mut cache = HashMap::new();
        for index in 0..count {
            assert_eq!(
                forward.effective_position_cached(Pos::After(index), 0, &mut cache),
                Some(Pos::Start)
            );
        }
        assert_eq!(forward.steps.get(), count + 1);
        for index in 0..count {
            assert_eq!(
                forward.effective_position_cached(Pos::After(index), 0, &mut cache),
                Some(Pos::Start)
            );
        }
        assert_eq!(forward.steps.get(), count + 1);

        let reverse = MockHistory::all_stateless(count);
        let mut cache = HashMap::new();
        for index in (0..count).rev() {
            assert_eq!(
                reverse.effective_position_cached(Pos::After(index), 0, &mut cache),
                Some(Pos::Start)
            );
        }
        assert_eq!(reverse.steps.get(), count + 1);
    }

    #[test]
    fn memoized_effective_position_matches_uncached_across_configurations_and_rollbacks() {
        let count = 120;
        let stateless = (0..count)
            .map(|index| [index % 17 != 0, index % 23 != 5])
            .collect();
        let history = MockHistory {
            stateless,
            rollback_target: Some(Pos::After(count - 1)),
            steps: Cell::new(0),
        };
        let mut positions: Vec<Pos> = vec![Pos::Start, Pos::AfterContainer, Pos::InvalidRollback];
        positions.extend((0..count).map(Pos::After));

        let mut expected: Vec<(usize, Pos, Option<Pos>)> = Vec::new();
        for config in 0..2 {
            for &pos in &positions {
                expected.push((config, pos, history.effective_position(pos, config)));
            }
        }

        history.steps.set(0);
        let mut cache = HashMap::new();
        for pass in 0..2 {
            for &(config, pos, want) in &expected {
                let got = memoized_effective_position(
                    pos,
                    config,
                    &mut cache,
                    |p| history.rollback_position(p),
                    |p, c| history.before_stateless(p, c),
                );
                assert_eq!(got, want, "pass {pass}, config {config}, pos {pos:?}");
            }
        }
        assert!(
            history.steps.get() <= (count + 1) * 2,
            "expected linear steps, got {}",
            history.steps.get()
        );
    }
}

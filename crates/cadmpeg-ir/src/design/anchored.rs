// SPDX-License-Identifier: Apache-2.0
//! The stored states that the anchor of a selection names (§5.3, §5.4, §5.8).

use super::refs::Position;
use super::selection::Anchor;

/// Steps backward through `items`, returning the last item for which
/// `is_stateless` returns `Ok(false)` (or propagating the first error).
///
/// # Errors
///
/// Returns the error from `is_stateless`.
pub fn last_stateful<T, E>(
    items: impl DoubleEndedIterator<Item = T>,
    mut is_stateless: impl FnMut(&T) -> Result<bool, E>,
) -> Result<Option<T>, E> {
    for item in items.rev() {
        if !is_stateless(&item)? {
            return Ok(Some(item));
        }
    }
    Ok(None)
}

/// Steps backward through `items`, calling `visit` on each item before testing
/// whether it is stateless; returns the first non-`None` result from `visit`,
/// or `None` once a stateful item is reached.
pub fn find_entering_state<T, R>(
    items: impl DoubleEndedIterator<Item = T>,
    mut visit: impl FnMut(&T) -> Option<Option<R>>,
    mut is_stateless: impl FnMut(&T) -> bool,
) -> Option<Option<R>> {
    for item in items.rev() {
        if let Some(found) = visit(&item) {
            return Some(found);
        }
        if !is_stateless(&item) {
            return Some(None);
        }
    }
    None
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

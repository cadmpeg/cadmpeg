// SPDX-License-Identifier: Apache-2.0
//! The states between two states of a bound chain.

use crate::history_records::{AsmDeltaState, AsmHistoricalTransition, AsmHistory};

/// The states of a bound chain from one state back to, and without,
/// `previous`.
pub(crate) struct StateInterval<'a> {
    states: &'a [AsmDeltaState],
    /// State indexes, newest first.
    order: &'a [usize],
    pub(crate) previous: &'a AsmDeltaState,
}

impl<'a> StateInterval<'a> {
    /// The states of the interval, newest first.
    pub(crate) fn states(&self) -> impl DoubleEndedIterator<Item = &'a AsmDeltaState> + 'a {
        let states = self.states;
        self.order.iter().map(move |&index| &states[index])
    }

    /// The transitions that lead to the states of the interval, newest first.
    pub(crate) fn transitions(
        &self,
    ) -> impl DoubleEndedIterator<Item = &'a AsmHistoricalTransition> + 'a {
        self.states().filter_map(|state| state.transition.as_ref())
    }

    pub(crate) fn len(&self) -> usize {
        self.order.len()
    }
}

impl AsmHistory {
    /// The interval that ends at `state` and follows the state
    /// `previous_state_id`. `None` where `state` is not a state of this
    /// history, the history has no bound chain, the chain does not lead from
    /// `state` to the preceding state, or another state holds the id of a state
    /// of the interval or of the preceding state.
    pub(crate) fn interval(
        &self,
        state: &AsmDeltaState,
        previous_state_id: i64,
    ) -> Option<StateInterval<'_>> {
        let (order, positions) = self.chain_positions()?;
        let position = |id: i64| positions.get(&id).copied().flatten();
        let start = position(state.state_id)?;
        let end = position(previous_state_id)?;
        let states = self.states();
        if !std::ptr::eq(&raw const states[order[start]], state) {
            return None;
        }
        let interval = StateInterval {
            states,
            order: order.get(start..end)?,
            previous: &states[order[end]],
        };
        interval
            .states()
            .all(|state| position(state.state_id).is_some())
            .then_some(interval)
    }
}

#[cfg(test)]
mod tests;

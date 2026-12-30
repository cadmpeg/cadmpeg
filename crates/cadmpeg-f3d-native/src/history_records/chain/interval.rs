// SPDX-License-Identifier: Apache-2.0
//! The states between two states of a bound chain.

use crate::history_records::{AsmDeltaState, AsmHistoricalTransition, AsmHistory};

pub struct StateInterval<'a> {
    states: &'a [AsmDeltaState],
    order: &'a [usize],
    pub previous: &'a AsmDeltaState,
}

impl<'a> StateInterval<'a> {
    pub fn states(&self) -> impl DoubleEndedIterator<Item = &'a AsmDeltaState> + 'a {
        let states = self.states;
        self.order.iter().map(move |&index| &states[index])
    }

    pub fn transitions(&self) -> impl DoubleEndedIterator<Item = &'a AsmHistoricalTransition> + 'a {
        self.states().filter_map(|state| state.transition.as_ref())
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }
}

impl AsmHistory {
    pub fn interval(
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

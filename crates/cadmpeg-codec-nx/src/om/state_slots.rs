// SPDX-License-Identifier: Apache-2.0
//! Slot sequences whose derived ordinals fit the native u32 wire field.

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StateSlots<T>(Vec<T>);

impl<T> StateSlots<T> {
    pub(crate) fn new(slots: Vec<T>) -> Result<Self, &'static str> {
        if slots
            .len()
            .checked_sub(1)
            .is_some_and(|last| u32::try_from(last).is_err())
        {
            return Err("slots.ordinal: final slot position exceeds u32");
        }
        Ok(Self(slots))
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (u32, &T)> {
        self.0
            .iter()
            .zip(0u32..=u32::MAX)
            .map(|(slot, ordinal)| (ordinal, slot))
    }

    #[cfg(test)]
    pub(crate) fn as_slice(&self) -> &[T] {
        &self.0
    }

    pub(crate) fn try_map_slots<U, E>(
        self,
        mut map: impl FnMut(u32, T) -> Result<U, E>,
    ) -> Result<StateSlots<U>, E> {
        Ok(StateSlots(
            self.0
                .into_iter()
                .zip(0u32..=u32::MAX)
                .map(|(slot, ordinal)| map(ordinal, slot))
                .collect::<Result<_, _>>()?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::StateSlots;

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn slot_count_bounds_the_last_ordinal_without_allocating_elements() {
        let maximum_count = cadmpeg_core::decode::index_from_u32(u32::MAX) + 1;
        let maximum = StateSlots::new(vec![(); maximum_count]).unwrap();
        assert_eq!(maximum.len(), maximum_count);
        assert!(StateSlots::new(vec![(); maximum_count + 1]).is_err());
    }
}

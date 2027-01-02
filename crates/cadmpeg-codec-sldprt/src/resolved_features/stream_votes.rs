// SPDX-License-Identifier: Apache-2.0
//! One value from the feature-input streams of the configurations.

use crate::container;
use crate::records::{FeatureHistory, FeatureInputLane};
use crate::sole::{sole, unanimous_by};
use cadmpeg_core::text::NamedCount;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::BTreeSet;

/// The slot of the active configuration. A part without a manifest whose
/// history holds one configuration has that one active.
pub(crate) fn active_slot(
    scan: &container::ContainerScan<'_>,
    histories: &[FeatureHistory],
) -> Option<usize> {
    container::active_configuration_index(scan).or_else(|| {
        if container::has_manifest_configuration_rows(scan) {
            return None;
        }
        let configurations = histories.iter().flat_map(|history| &history.configurations);
        let index = sole(configurations)?.partition_index()?;
        usize::try_from(index).ok()
    })
}

/// What one stream gives for a value: none where it holds the record and the
/// record does not read.
pub(crate) type Reading<'a, T> = (&'a FeatureInputLane, Option<T>);

/// The vote of the streams: the stream of the active configuration decides,
/// else the value that all streams give, else the first stream, which the loss
/// reports.
#[derive(Debug, Default)]
pub(crate) struct StreamVotes {
    active: Option<usize>,
    assumed: BTreeSet<String>,
}

impl StreamVotes {
    pub(crate) fn new(active: Option<usize>) -> Self {
        Self {
            active,
            ..Self::default()
        }
    }

    /// The slot of the active configuration.
    pub(crate) fn active(&self) -> Option<usize> {
        self.active
    }

    pub(crate) fn is_active(&self, lane: &FeatureInputLane) -> bool {
        lane.is_of(self.active)
    }

    /// The value that needs no assumption.
    pub(crate) fn decided<'a, T: PartialEq>(
        &self,
        readings: &'a [Reading<'_, T>],
    ) -> Option<&'a T> {
        self.decided_by(readings, T::eq)
    }

    /// The value that needs no assumption, where `same` says that two readings
    /// state one value.
    pub(crate) fn decided_by<'a, T>(
        &self,
        readings: &'a [Reading<'_, T>],
        same: impl Fn(&T, &T) -> bool,
    ) -> Option<&'a T> {
        let active = readings.iter().find(|(lane, _)| self.is_active(lane));
        match active {
            Some((active, _)) => of_stream(readings, active, same),
            None => unanimous_values(readings.iter().map(|(_, value)| value.as_ref()), same),
        }
    }

    /// The value of the streams that store one, where it needs no assumption.
    pub(crate) fn stored<'a, T: Clone + PartialEq>(
        &self,
        readings: impl IntoIterator<Item = Reading<'a, T>>,
    ) -> Option<T> {
        let stored = readings.into_iter().filter(|(_, value)| value.is_some());
        self.decided(&stored.collect::<Vec<_>>()).cloned()
    }

    /// The value of `name`.
    pub(crate) fn settle<T: Clone + PartialEq>(
        &mut self,
        name: impl Into<String>,
        readings: &[Reading<'_, T>],
    ) -> Option<T> {
        if let Some(value) = self.decided(readings) {
            return Some(value.clone());
        }
        let (first, _) = readings.first()?;
        let open = |(lane, value): &Reading<'_, T>| value.is_some() && !self.is_active(lane);
        let value = of_stream(readings, first, T::eq).filter(|_| readings.iter().all(open))?;
        self.assumed.insert(name.into());
        Some(value.clone())
    }

    pub(crate) fn loss(&self) -> Option<LossNote> {
        let assumed = NamedCount::of(&self.assumed);
        (!assumed.is_empty()).then(|| {
            crate::loss::SldprtLossCode::FeatureStreamReadingAssumed.note(format!(
                "{} feature value(s) ({assumed}) differ between the feature-input streams, and \
                 none of these streams is the one of the active configuration; each takes the \
                 value of the first stream.",
                assumed.count(),
            ))
        })
    }
}

fn of_stream<'a, T>(
    readings: &'a [Reading<'_, T>],
    stream: &FeatureInputLane,
    same: impl Fn(&T, &T) -> bool,
) -> Option<&'a T> {
    let own = readings.iter().filter(|(lane, _)| lane.id == stream.id);
    unanimous_values(own.map(|(_, value)| value.as_ref()), same)
}

/// The one value that `values` all give. A stream that does not read gives no
/// value, so it differs from every value.
fn unanimous_values<'a, T>(
    values: impl Iterator<Item = Option<&'a T>>,
    same: impl Fn(&T, &T) -> bool,
) -> Option<&'a T> {
    unanimous_by(values, |left, right| match (left, right) {
        (Some(left), Some(right)) => same(left, right),
        (left, right) => left.is_none() && right.is_none(),
    })?
}

#[cfg(test)]
mod tests {
    use super::StreamVotes;
    use crate::records::FeatureInputLane;

    fn stream(slot: &str) -> FeatureInputLane {
        FeatureInputLane {
            configuration: Some(slot.to_owned()),
            ..crate::test_support::history::bare_lane(slot)
        }
    }

    #[test]
    fn the_stream_of_the_active_configuration_decides() {
        let lanes = ["0", "1"].map(stream);
        let [first, second] = &lanes;
        let differ = [(first, Some(5)), (second, Some(7))];
        for (active, value, assumed) in [(Some(0), 5, false), (Some(1), 7, false), (None, 5, true)]
        {
            let mut votes = StreamVotes::new(active);
            assert_eq!(votes.settle("value", &differ), Some(value));
            assert_eq!(votes.loss().is_some(), assumed);
        }
    }

    #[test]
    fn a_stream_that_does_not_read_leaves_no_value_to_assume() {
        let lanes = ["0", "1"].map(stream);
        let [first, second] = &lanes;
        let unread = [(first, Some(5)), (second, None)];
        for (active, value) in [(Some(0), Some(5)), (Some(1), None), (None, None)] {
            let mut votes = StreamVotes::new(active);
            assert_eq!(votes.settle("value", &unread), value);
            assert!(votes.loss().is_none());
        }
        let twice = [(first, Some(5)), (first, Some(6)), (second, Some(5))];
        for active in [None, Some(0)] {
            assert_eq!(StreamVotes::new(active).settle("value", &twice), None);
        }
    }
}

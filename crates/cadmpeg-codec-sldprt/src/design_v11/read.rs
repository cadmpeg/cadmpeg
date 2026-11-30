// SPDX-License-Identifier: Apache-2.0
//! The records the design is stated from.

use cadmpeg_ir::design::feature::Feature;

use crate::records::{self, FeatureHistory, FeatureInputLane, HistoryFeatures};

/// The history and the `ResolvedFeatures` lanes of a part.
pub(super) struct Read<'a> {
    pub(super) histories: &'a [FeatureHistory],
    pub(super) lanes: &'a [FeatureInputLane],
    records: HistoryFeatures<'a>,
}

impl<'a> Read<'a> {
    pub(super) fn new(histories: &'a [FeatureHistory], lanes: &'a [FeatureInputLane]) -> Self {
        Self {
            histories,
            lanes,
            records: HistoryFeatures::new(histories),
        }
    }

    /// The history record of `feature`.
    pub(super) fn record(&self, feature: &Feature) -> Option<&'a records::Feature> {
        self.records.get(feature.native_ref.as_deref()?)
    }
}

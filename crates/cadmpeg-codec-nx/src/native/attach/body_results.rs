// SPDX-License-Identifier: Apache-2.0
//! The features whose results the operations of a part's history combine.

use std::collections::BTreeMap;

use cadmpeg_ir::design::ids::FeatureId;

use crate::native::features::{FeatureBodies, HistoryBody};
use crate::native::operation::CombinedResults;

/// The feature that wrote each body last. `None` where the operation is no
/// feature, or its result is more than the one body.
#[derive(Debug, Default)]
pub(super) struct BodyResults(BTreeMap<HistoryBody, Option<FeatureId>>);

impl BodyResults {
    /// The bodies that the next operation in construction order combines. Then
    /// `feature`, the feature of this operation, is the writer of its bodies.
    pub(super) fn advance(
        &mut self,
        bodies: &FeatureBodies,
        feature: Option<&FeatureId>,
    ) -> CombinedResults {
        let combined = bodies
            .combined
            .as_ref()
            .map(|lists| {
                let [targets, tools] = lists.each_ref().map(|list| self.results(list));
                CombinedResults { targets, tools }
            })
            .unwrap_or_default();
        let writer = feature.filter(|_| bodies.written.len() == 1);
        for body in &bodies.written {
            self.0.insert(*body, writer.cloned());
        }
        combined
    }

    fn results(&self, bodies: &[HistoryBody]) -> Option<Vec<FeatureId>> {
        (!bodies.is_empty()).then_some(())?;
        bodies
            .iter()
            .map(|body| self.0.get(body).cloned().flatten())
            .collect()
    }
}

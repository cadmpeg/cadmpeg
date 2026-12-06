// SPDX-License-Identifier: Apache-2.0
//! The bodies that the operations of an NX history write.

use std::collections::BTreeMap;

use cadmpeg_ir::design::ids::FeatureId;

use cadmpeg_ir::ids::BodyId;

/// The bodies that the operations read so far write, by native history identity
/// and by the neutral body identity established by projection. A segment-backed
/// body image exists before feature replay and no operation writes it.
#[derive(Default)]
pub(super) struct BodyWriterHistory {
    native: BTreeMap<u32, FeatureId>,
    offset_store: BTreeMap<String, FeatureId>,
    outputs: BTreeMap<BodyId, FeatureId>,
}

impl BodyWriterHistory {
    /// Return whether an operation already writes one of the selected bodies.
    pub(super) fn has_preceding_writer(
        &self,
        native_body: Option<u32>,
        offset_store_body: Option<&str>,
        outputs: &[BodyId],
    ) -> bool {
        outputs
            .iter()
            .any(|output| self.outputs.contains_key(output))
            || native_body.is_some_and(|body| self.native.contains_key(&body))
            || offset_store_body.is_some_and(|body| self.offset_store.contains_key(body))
    }

    pub(super) fn native_writer(&self, body: u32) -> Option<&FeatureId> {
        self.native.get(&body)
    }

    pub(super) fn offset_store_writer(&self, body: &str) -> Option<&FeatureId> {
        self.offset_store.get(body)
    }

    pub(super) fn primary_writers(
        &self,
        native: Option<u32>,
        offset: Option<&str>,
        outputs: &[BodyId],
    ) -> Vec<&FeatureId> {
        let mut writers = Vec::new();
        for body in outputs {
            if let Some(writer) = self.outputs.get(body) {
                if !writers.contains(&writer) {
                    writers.push(writer);
                }
            }
        }
        if writers.is_empty() {
            writers.extend(
                native
                    .and_then(|body| self.native_writer(body))
                    .or_else(|| offset.and_then(|body| self.offset_store_writer(body))),
            );
        }
        writers
    }

    pub(super) fn record_writer(
        &mut self,
        native_body: Option<u32>,
        offset_store_body: Option<&str>,
        outputs: &[BodyId],
        feature: &FeatureId,
    ) {
        if let Some(body) = native_body {
            self.native.insert(body, feature.clone());
        }
        if let Some(body) = offset_store_body {
            self.offset_store.insert(body.to_owned(), feature.clone());
        }
        for body in outputs {
            self.outputs.insert(body.clone(), feature.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::BodyWriterHistory;
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::ids::BodyId;

    #[test]
    fn each_identity_of_a_written_body_closes_its_lineage() {
        let body = BodyId::mint("test:model:entity#body").expect("identity grammar");
        let other = BodyId::mint("test:model:entity#other").expect("identity grammar");
        let mut history = BodyWriterHistory::default();
        let writer = FeatureId::mint("nx:test:feature#writer").unwrap();
        assert!(!history.has_preceding_writer(Some(7), None, std::slice::from_ref(&body)));
        history.record_writer(Some(7), None, std::slice::from_ref(&body), &writer);

        assert!(history.has_preceding_writer(Some(8), None, &[body]));
        assert!(history.has_preceding_writer(Some(7), None, &[]));
        assert!(!history.has_preceding_writer(Some(8), None, &[other]));
    }

    #[test]
    fn an_offset_store_body_has_no_cross_store_alias() {
        let mut history = BodyWriterHistory::default();
        let writer = FeatureId::mint("nx:test:feature#writer").unwrap();
        history.record_writer(None, Some("store-a:block#7"), &[], &writer);

        assert!(history.has_preceding_writer(None, Some("store-a:block#7"), &[]));
        assert!(!history.has_preceding_writer(None, Some("store-b:block#7"), &[]));
    }
}

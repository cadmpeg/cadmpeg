// SPDX-License-Identifier: Apache-2.0
//! Neutral feature-history state derived from NX body lineage.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::ids::BodyId;

/// Source property carrying an admitted native primary-body object index.
pub(super) const NATIVE_PRIMARY_BODY_OBJECT_INDEX: &str = "primary_body_object_index";

/// Feature dependencies in first-push order, each once.
#[derive(Default)]
pub(super) struct FeatureDependencies {
    ordered: Vec<FeatureId>,
    seen: BTreeSet<FeatureId>,
}

impl FeatureDependencies {
    pub(super) fn push(&mut self, candidate: &FeatureId) {
        if self.seen.insert(candidate.clone()) {
            self.ordered.push(candidate.clone());
        }
    }

    pub(super) fn into_vec(self) -> Vec<FeatureId> {
        self.ordered
    }
}

/// Ordered feature writers indexed by both native history identity and the
/// neutral body identity established by projection.
#[derive(Default)]
pub(super) struct BodyWriterHistory {
    native: BTreeMap<u32, FeatureId>,
    offset_store: BTreeMap<String, FeatureId>,
    outputs: BTreeMap<BodyId, FeatureId>,
}

impl BodyWriterHistory {
    pub(super) fn native_writer(&self, body: u32) -> Option<&FeatureId> {
        self.native.get(&body)
    }

    pub(super) fn offset_store_writer(&self, data_block: &str) -> Option<&FeatureId> {
        self.offset_store.get(data_block)
    }

    /// Return whether a retained history feature already writes one of the
    /// selected bodies. The provisional retained-history input is excluded
    /// because segment-backed body images exist before feature replay but are
    /// not feature writers.
    pub(super) fn has_preceding_writer(
        &self,
        provisional_feature: Option<&FeatureId>,
        native_body: Option<u32>,
        offset_store_body: Option<&str>,
        outputs: &[BodyId],
    ) -> bool {
        outputs.iter().any(|output| {
            self.outputs
                .get(output)
                .is_some_and(|writer| Some(writer) != provisional_feature)
        }) || native_body.is_some_and(|body| self.native.contains_key(&body))
            || offset_store_body.is_some_and(|body| self.offset_store.contains_key(body))
    }

    pub(super) fn extend_primary_dependencies(
        &self,
        provisional_feature: Option<&FeatureId>,
        native_body: Option<u32>,
        offset_store_body: Option<&str>,
        outputs: &[BodyId],
        dependencies: &mut FeatureDependencies,
    ) {
        let mut has_output_writer = false;
        for output in outputs {
            if let Some(writer) = self.outputs.get(output) {
                if Some(writer) == provisional_feature {
                    continue;
                }
                has_output_writer = true;
                dependencies.push(writer);
            }
        }
        if !has_output_writer {
            if let Some(writer) = native_body.and_then(|body| self.native.get(&body)) {
                dependencies.push(writer);
            } else if let Some(writer) =
                offset_store_body.and_then(|body| self.offset_store.get(body))
            {
                dependencies.push(writer);
            }
        }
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
        if let Some(data_block) = offset_store_body {
            self.offset_store
                .insert(data_block.to_owned(), feature.clone());
        }
        for output in outputs {
            self.outputs.insert(output.clone(), feature.clone());
        }
    }

    /// Retract provisional output ownership when a later construction record
    /// proves that the body did not exist at the start of retained replay.
    pub(super) fn retract_outputs(&mut self, feature: &FeatureId, outputs: &[BodyId]) {
        for output in outputs {
            if self.outputs.get(output) == Some(feature) {
                self.outputs.remove(output);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BodyWriterHistory, FeatureDependencies};
    use cadmpeg_ir::features::FeatureId;
    use cadmpeg_ir::ids::BodyId;

    #[test]
    fn neutral_output_identity_closes_lineage_across_native_identities() {
        ({
            let body = BodyId::mint("test:model:entity#body").expect("identity grammar");
            let first = FeatureId::mint("synthetic:test:id#first").expect("identity grammar");
            let second = FeatureId::mint("synthetic:test:id#second").expect("identity grammar");
            let mut history = BodyWriterHistory::default();
            history.record_writer(Some(7), None, std::slice::from_ref(&body), &first);

            let mut dependencies = FeatureDependencies::default();
            history.extend_primary_dependencies(
                None,
                Some(8),
                None,
                std::slice::from_ref(&body),
                &mut dependencies,
            );

            assert_eq!(dependencies.into_vec(), [first]);
            assert!(history.native_writer(8).is_none());
            history.record_writer(Some(8), None, std::slice::from_ref(&body), &second);
            assert_eq!(history.native_writer(8), Some(&second));
            let mut dependencies = FeatureDependencies::default();
            history.extend_primary_dependencies(None, Some(7), None, &[body], &mut dependencies);
            assert_eq!(dependencies.into_vec(), [second]);

            let mut dependencies = FeatureDependencies::default();
            history.extend_primary_dependencies(None, Some(7), None, &[], &mut dependencies);
            assert_eq!(
                dependencies.into_vec(),
                [FeatureId::mint("synthetic:test:id#first").expect("identity grammar")]
            );
        });
    }

    #[test]
    fn provisional_output_writer_can_be_retracted_without_affecting_other_writers() {
        ({
            let provisional =
                FeatureId::mint("synthetic:test:id#provisional").expect("identity grammar");
            let retained = FeatureId::mint("synthetic:test:id#retained").expect("identity grammar");
            let created = BodyId::mint("test:model:entity#created").expect("identity grammar");
            let existing = BodyId::mint("test:model:entity#existing").expect("identity grammar");
            let mut history = BodyWriterHistory::default();
            history.record_writer(
                None,
                None,
                &[created.clone(), existing.clone()],
                &provisional,
            );
            history.record_writer(Some(7), None, std::slice::from_ref(&existing), &retained);

            assert!(!history.has_preceding_writer(
                Some(&provisional),
                None,
                None,
                std::slice::from_ref(&created)
            ));
            assert!(history.has_preceding_writer(
                Some(&provisional),
                Some(7),
                None,
                std::slice::from_ref(&existing)
            ));

            let mut dependencies = FeatureDependencies::default();
            history.extend_primary_dependencies(
                Some(&provisional),
                Some(7),
                None,
                std::slice::from_ref(&existing),
                &mut dependencies,
            );
            assert_eq!(dependencies.into_vec(), [retained]);

            let mut dependencies = FeatureDependencies::default();
            history.extend_primary_dependencies(
                Some(&provisional),
                Some(7),
                None,
                std::slice::from_ref(&created),
                &mut dependencies,
            );
            assert_eq!(
                dependencies.into_vec(),
                [FeatureId::mint("synthetic:test:id#retained").expect("identity grammar")]
            );

            history.retract_outputs(&provisional, &[created.clone(), existing.clone()]);

            assert!(!history.has_preceding_writer(Some(&provisional), None, None, &[created]));
            assert!(history.has_preceding_writer(Some(&provisional), Some(7), None, &[existing]));
        });
    }

    #[test]
    fn exact_offset_store_identity_orders_writers_without_cross_store_aliases() {
        ({
            let first = FeatureId::mint("synthetic:test:id#first").expect("identity grammar");
            let second = FeatureId::mint("synthetic:test:id#second").expect("identity grammar");
            let mut history = BodyWriterHistory::default();
            history.record_writer(None, Some("store-a:block#7"), &[], &first);

            let mut dependencies = FeatureDependencies::default();
            history.extend_primary_dependencies(
                None,
                None,
                Some("store-a:block#7"),
                &[],
                &mut dependencies,
            );
            assert_eq!(dependencies.into_vec(), [first]);
            let mut dependencies = FeatureDependencies::default();
            history.extend_primary_dependencies(
                None,
                None,
                Some("store-b:block#7"),
                &[],
                &mut dependencies,
            );
            assert!(dependencies.into_vec().is_empty());

            history.record_writer(None, Some("store-a:block#7"), &[], &second);
            assert_eq!(
                history.offset_store_writer("store-a:block#7"),
                Some(&second)
            );
            let mut dependencies = FeatureDependencies::default();
            history.extend_primary_dependencies(
                None,
                None,
                Some("store-a:block#7"),
                &[],
                &mut dependencies,
            );
            assert_eq!(dependencies.into_vec(), [second]);
        });
    }

    #[test]
    fn feature_dependencies_keep_first_push_order_over_many_repeats() {
        let ids = (0..4096)
            .map(|index| {
                FeatureId::mint(format!("synthetic:test:id#feature-{index}"))
                    .expect("identity grammar")
            })
            .collect::<Vec<_>>();
        let mut dependencies = FeatureDependencies::default();
        for round in 0..4 {
            for id in ids.iter().rev().skip(round) {
                dependencies.push(id);
            }
        }
        let expected = ids.iter().rev().cloned().collect::<Vec<_>>();
        assert_eq!(dependencies.into_vec(), expected);
    }
}

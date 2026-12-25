// SPDX-License-Identifier: Apache-2.0

use crate::native::attach::feature_projection::{makes_new_body, NewBodyEvidence};
use crate::native::history::BodyWriterHistory;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_test_support::ids::mint;

#[test]
fn nx_block_new_body_requires_no_preceding_operation_writer() {
    ({
        let body = mint::<BodyId>("test:model:entity#body");
        let mut history = BodyWriterHistory::default();
        let writer = mint::<cadmpeg_ir::design::ids::FeatureId>("nx:test:feature#writer");

        assert!(makes_new_body(&NewBodyEvidence {
            has_complete_projection: true,
            has_complete_primitive_construction: false,
            outputs: std::slice::from_ref(&body),
            body_reference_count: 0,
            native_primary_body: None,
            offset_store_primary_body: None,
            history: &history,
        }));

        let mut fallback_history = BodyWriterHistory::default();
        fallback_history.record_writer(None, None, std::slice::from_ref(&body), &writer);
        assert!(!makes_new_body(&NewBodyEvidence {
            has_complete_projection: true,
            has_complete_primitive_construction: false,
            outputs: std::slice::from_ref(&body),
            body_reference_count: 0,
            native_primary_body: None,
            offset_store_primary_body: None,
            history: &fallback_history,
        }));

        history.record_writer(Some(7), None, std::slice::from_ref(&body), &writer);
        assert!(!makes_new_body(&NewBodyEvidence {
            has_complete_projection: true,
            has_complete_primitive_construction: false,
            outputs: std::slice::from_ref(&body),
            body_reference_count: 1,
            native_primary_body: Some(7),
            offset_store_primary_body: None,
            history: &history,
        }));
        assert!(!makes_new_body(&NewBodyEvidence {
            has_complete_projection: false,
            has_complete_primitive_construction: false,
            outputs: std::slice::from_ref(&body),
            body_reference_count: 0,
            native_primary_body: None,
            offset_store_primary_body: None,
            history: &history,
        }));

        let mut offset_history = BodyWriterHistory::default();
        offset_history.record_writer(None, Some("store:block#7"), &[], &writer);
        assert!(!makes_new_body(&NewBodyEvidence {
            has_complete_projection: true,
            has_complete_primitive_construction: false,
            outputs: std::slice::from_ref(&body),
            body_reference_count: 1,
            native_primary_body: None,
            offset_store_primary_body: Some("store:block#7"),
            history: &offset_history,
        }));

        let offset_without_prior = BodyWriterHistory::default();
        assert!(makes_new_body(&NewBodyEvidence {
            has_complete_projection: true,
            has_complete_primitive_construction: false,
            outputs: std::slice::from_ref(&body),
            body_reference_count: 1,
            native_primary_body: None,
            offset_store_primary_body: Some("store:block#8"),
            history: &offset_without_prior,
        }));

        assert!(!makes_new_body(&NewBodyEvidence {
            has_complete_projection: true,
            has_complete_primitive_construction: false,
            outputs: std::slice::from_ref(&body),
            body_reference_count: 2,
            native_primary_body: None,
            offset_store_primary_body: None,
            history: &offset_without_prior,
        }));

        assert!(makes_new_body(&NewBodyEvidence {
            has_complete_projection: true,
            has_complete_primitive_construction: true,
            outputs: std::slice::from_ref(&body),
            body_reference_count: 2,
            native_primary_body: None,
            offset_store_primary_body: None,
            history: &offset_without_prior,
        }));
    });
}

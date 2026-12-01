// SPDX-License-Identifier: Apache-2.0

use super::body_written;
use crate::native::attach::feature_projection::body_writing_definition;
use crate::native::operation::Definition;
use std::collections::BTreeMap;

#[test]
fn nx_body_writing_thread_labels_retain_distinct_unresolved_families() {
    assert_eq!(
        body_writing_definition("THREADS", &body_written(), None),
        Some(Definition::Thread)
    );
    assert_eq!(
        body_writing_definition("DETAILED_THREAD", &body_written(), None),
        Some(Definition::DetailedThread)
    );
}

#[test]
fn nx_non_body_writing_thread_labels_remain_unresolved_for_semantic_review() {
    assert_eq!(
        body_writing_definition("THREADS", &BTreeMap::new(), None),
        None
    );
    assert_eq!(
        body_writing_definition("DETAILED_THREAD", &BTreeMap::new(), None),
        None
    );
}

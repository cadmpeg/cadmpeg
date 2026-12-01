// SPDX-License-Identifier: Apache-2.0

use super::body_written;
use crate::native::attach::feature_projection::body_writing_definition;
use crate::native::operation::Definition;
use std::collections::BTreeMap;

#[test]
fn nx_cone_retains_body_family_without_dimensions() {
    assert_eq!(
        body_writing_definition("CONE", &body_written(), None),
        Some(Definition::Cone { mode: None })
    );
}

#[test]
fn nx_non_body_writing_cone_remains_native_for_semantic_review() {
    assert_eq!(
        body_writing_definition("CONE", &BTreeMap::new(), None),
        None
    );
}

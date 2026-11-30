// SPDX-License-Identifier: Apache-2.0

use super::body_written;
use crate::native::attach::feature_projection::body_writing_definition;
use crate::native::operation::Definition;
use std::collections::BTreeMap;

#[test]
fn nx_body_writing_blend_retains_unresolved_fillet_family() {
    assert_eq!(
        body_writing_definition("BLEND", &body_written(), None),
        Some(Definition::EdgeBlend)
    );
}

#[test]
fn nx_non_body_writing_blend_remains_native_for_semantic_review() {
    assert_eq!(
        body_writing_definition("BLEND", &BTreeMap::new(), None),
        None
    );
}

#[test]
fn nx_body_writing_face_blend_retains_unresolved_face_blend_family() {
    assert_eq!(
        body_writing_definition("FACE_BLEND", &body_written(), None),
        Some(Definition::FaceBlend)
    );
}

#[test]
fn nx_non_body_writing_face_blend_remains_native_for_semantic_review() {
    assert_eq!(
        body_writing_definition("FACE_BLEND", &BTreeMap::new(), None),
        None
    );
}

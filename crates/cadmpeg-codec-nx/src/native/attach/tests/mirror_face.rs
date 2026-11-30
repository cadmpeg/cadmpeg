// SPDX-License-Identifier: Apache-2.0

use super::body_written;
use crate::native::attach::feature_projection::body_writing_definition;
use crate::native::operation::Definition;
use std::collections::BTreeMap;

#[test]
fn nx_body_writing_mirror_face_retains_unresolved_family() {
    assert_eq!(
        body_writing_definition("MIRROR_FACE", &body_written(), None),
        Some(Definition::MirrorFace)
    );
}

#[test]
fn nx_non_body_writing_mirror_face_remains_native_for_semantic_review() {
    assert_eq!(
        body_writing_definition("MIRROR_FACE", &BTreeMap::new(), None),
        None
    );
}

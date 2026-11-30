// SPDX-License-Identifier: Apache-2.0

use super::body_written;
use crate::native::attach::feature_projection::{body_writing_definition, stored_brep_definition};
use crate::native::operation::Definition;
use cadmpeg_ir::ids::BodyId;
use std::collections::BTreeMap;

#[test]
fn nx_brep_projects_to_stored_geometry_only_with_unique_result_bodies() {
    let body = BodyId::mint("test:model:entity#body%231").expect("identity grammar");
    assert_eq!(
        stored_brep_definition(std::slice::from_ref(&body)),
        Some(Definition::StoredBrep)
    );
    assert!(stored_brep_definition(&[]).is_none());
    assert!(stored_brep_definition(&[body.clone(), body]).is_none());
}

#[test]
fn nx_body_writing_brep_retains_unresolved_family() {
    assert_eq!(
        body_writing_definition("BREP", &body_written(), None),
        Some(Definition::Brep)
    );
}

#[test]
fn nx_non_body_writing_brep_remains_native_for_result_review() {
    assert_eq!(
        body_writing_definition("BREP", &BTreeMap::new(), None),
        None
    );
}

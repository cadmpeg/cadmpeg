// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion API save in which one face carries two generic-tag attributes.

use std::collections::BTreeMap;

use cadmpeg_ir::attributes::AttributeTarget;

#[test]
fn a_face_with_two_tag_attributes_is_valid() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/extrude_to_cylinder_face.f3d"
    ));
    let native = crate::test_support::native_fixture::f3d_native(result.ir());
    let mut first_groups = BTreeMap::<String, usize>::new();
    for tag in &native.persistent_subentity_tags {
        if let (AttributeTarget::Face(face), 0) = (&tag.target, tag.ordinal) {
            *first_groups.entry(face.as_str().to_owned()).or_default() += 1;
        }
    }
    assert_eq!(
        first_groups.values().filter(|count| **count == 2).count(),
        1,
        "{first_groups:?}"
    );
    let findings = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, result.ir()).expect("validate the native namespace")
    });
    assert!(findings.is_empty(), "{findings:#?}");
}

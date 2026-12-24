// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::attributes::AttributeTarget;

use crate::records::sketch_links::PersistentSubentityTag;
use crate::test_support::native_fixture::f3d_native_mut;

/// The number of group-order findings for one face whose tag groups are
/// `groups`, each the key of its attribute and its ordinal.
fn order_findings(groups: &[(&str, u32)]) -> usize {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    let face = ir.geometry.faces[0].id.clone();
    f3d_native_mut(&mut ir).persistent_subentity_tags = groups
        .iter()
        .map(|(attribute, ordinal)| PersistentSubentityTag {
            id: format!("f3d:design:persistent-subentity-tag#{attribute}:{ordinal}"),
            target: AttributeTarget::Face(face.clone()),
            selector: 1,
            token: cadmpeg_core::text::NonBlankString::new("8").expect("a nonblank token"),
            token_integer: 0,
            discriminator: 0,
            design_references: vec![301],
            ordinal: *ordinal,
        })
        .collect();
    crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, &ir).expect("validate the native namespace")
    })
    .iter()
    .filter(|finding| {
        finding.message == "Fusion persistent subentity tags have noncanonical group ordering"
    })
    .count()
}

#[test]
fn each_tag_attribute_of_a_face_numbers_its_own_groups() {
    assert_eq!(order_findings(&[("a:1", 0), ("a:1", 1)]), 0);
    assert_eq!(
        order_findings(&[("a:1", 0), ("a:2", 0), ("a:2", 1), ("a:1", 1)]),
        0
    );
}

#[test]
fn a_gap_in_the_groups_of_one_attribute_is_a_finding() {
    assert_eq!(order_findings(&[("a:1", 0), ("a:1", 2)]), 1);
    assert_eq!(order_findings(&[("a:1", 0), ("a:2", 1)]), 1);
    assert_eq!(order_findings(&[("a:1", 1), ("a:2", 2)]), 2);
}

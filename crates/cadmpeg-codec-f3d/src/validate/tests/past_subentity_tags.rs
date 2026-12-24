// SPDX-License-Identifier: Apache-2.0

use crate::test_support::native_fixture::f3d_native_mut;

/// Whether the tag group `id` on `target` has an invalid target.
fn refused(id: &str, target: Option<&str>) -> bool {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    let held = ir.geometry.faces[0].id.as_str().to_owned();
    let tag = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "id": id,
        "target": {"kind": "face", "value": target.unwrap_or(&held)},
        "selector": 1,
        "token": "8",
        "design_references": [301],
        "ordinal": 0,
    }))
    .expect("a tag group");
    f3d_native_mut(&mut ir).persistent_subentity_tags = vec![tag];
    crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, &ir).expect("validate the native namespace")
    })
    .iter()
    .any(|finding| {
        finding
            .message
            .contains("subentity tag has an invalid target")
    })
}

#[test]
fn a_tag_group_of_a_past_body_names_a_face_outside_the_geometry() {
    let past = Some("f3d:brep:entity#99999");
    assert!(!refused("f3d:design:past-subentity-tag#7:0", past));
    assert!(refused("f3d:design:persistent-subentity-tag#7:0", past));
    assert!(!refused("f3d:design:persistent-subentity-tag#7:0", None));
}

// SPDX-License-Identifier: Apache-2.0

use super::super::define_member;
use cadmpeg_ir::CadIr;

#[test]
fn defining_a_member_does_not_populate_the_legacy_sketch_list() {
    let mut ir = CadIr::empty();
    ir.source = Some(super::member_source());
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let owner = define_member(&ctx, &mut ir, "member", "member.f3d").unwrap();
    assert_eq!(
        define_member(&ctx, &mut ir, "member", "member.f3d").unwrap(),
        owner
    );
    assert_eq!(ir.model.product_definitions.len(), 1);
    assert_eq!(ir.model.product_definitions[0].id, owner);
    assert!(ir.model.product_definitions[0].sketches.is_empty());
}

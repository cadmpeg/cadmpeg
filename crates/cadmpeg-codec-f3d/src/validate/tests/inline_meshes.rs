// SPDX-License-Identifier: Apache-2.0

use crate::native::F3dNative;
use crate::test_support::inline_mesh_fixture::f3d_with_inline_mesh;
use crate::test_support::native_fixture::{decode_full, f3d_native};

/// The findings on the inline meshes of a decoded design after `change`.
fn findings(change: impl Fn(&mut F3dNative)) -> usize {
    let result = decode_full(&f3d_with_inline_mesh(1, None));
    crate::test_support::with_decode_context(|service| {
        let ir = result.ir();
        let mut native = f3d_native(ir);
        assert_eq!(native.design_inline_meshes.len(), 1);
        change(&mut native);
        let ctx = super::super::Ctx::new(
            ir,
            &native,
            service,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        let mut findings = Vec::new();
        super::super::design_records::validate_inline_meshes(&ctx, &mut findings);
        findings.len()
    })
}

#[test]
fn an_inline_mesh_has_its_own_scope_record_and_tessellation() {
    assert_eq!(findings(|_| {}), 0);
    assert_eq!(
        findings(|native| native.design_inline_meshes[0].scope_record_index += 1),
        1
    );
    assert_eq!(
        findings(|native| native.design_inline_meshes[0].tessellation_id.push('0')),
        1
    );
    assert_eq!(
        findings(|native| {
            let mut second = native.design_inline_meshes[0].clone();
            second.id.push('0');
            native.design_inline_meshes.push(second);
        }),
        1
    );
}

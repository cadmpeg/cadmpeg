// SPDX-License-Identifier: Apache-2.0

#[test]
fn derived_reference_native_shape_uses_required_text_validation() {
    use cadmpeg_core::json;
    let row = json!({
        "id": "f3d:derived:reference#0", "ordinal": 0,
        "from": "root.f3d", "relative_path": "source.f3d",
        "neutron_role": "source-role", "neutron_data": "source-data"
    });
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    crate::test_support::with_decode_context(|ctx| {
        cadmpeg_f3d_native::native::F3dNative::default()
            .store(
                ctx,
                ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
            )
            .unwrap();
        for field in [
            None,
            Some("from"),
            Some("relative_path"),
            Some("neutron_role"),
        ] {
            let mut candidate = row.clone();
            if let Some(field) = field {
                candidate[field] = json!("");
            }
            ir.native
                .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
                .set_arena(ctx, "derived_references", &[candidate])
                .unwrap();
            let findings = super::super::validate_native(ctx, &ir).unwrap();
            assert_eq!(
                findings.iter().any(|finding| finding.message.starts_with(
                    "Fusion native namespace does not match the expected arena shape: "
                )),
                field.is_some()
            );
        }
    });
}

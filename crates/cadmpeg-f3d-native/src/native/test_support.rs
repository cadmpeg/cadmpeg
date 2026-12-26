// SPDX-License-Identifier: Apache-2.0
//! Native arena round-trip helpers shared by lower-layer unit tests.

#[track_caller]
pub(crate) fn assert_native_arena_preserves<Row>(
    native: &crate::native::F3dNative,
    field: &str,
    entry: &str,
) where
    Row: serde::de::DeserializeOwned + serde::Serialize,
{
    let encoded = cadmpeg_core::serde_erase::json::to_string(native).unwrap();
    assert!(encoded.contains(&format!(r#""{field}":[{entry}]"#)));
    let decoded: crate::native::F3dNative = serde_json::from_str(&encoded).unwrap();
    assert_eq!(&decoded, native);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    native.store(&ctx, &mut namespace).unwrap();
    let arena: Vec<Row> = namespace.arena_as(field).unwrap();
    assert_eq!(
        cadmpeg_core::serde_erase::json::to_string(&arena).unwrap(),
        format!("[{entry}]")
    );
    assert_eq!(
        &crate::native::F3dNative::load_inner(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &namespace
        )
        .unwrap(),
        native
    );
}

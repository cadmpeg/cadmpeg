// SPDX-License-Identifier: Apache-2.0
use super::{f3d_with_redirections_json, redirections_json, Cursor, DecodeOptions, F3dCodec};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::Codec;

#[test]
fn unsupported_redirections_schema_preserves_error_kind() {
    let mut table: serde_json::Value =
        serde_json::from_str(&redirections_json("part.f3d", &[])).unwrap();
    table["schema-version"] = cadmpeg_core::json!(1);
    let bytes = json::to_vec(&table).unwrap();
    crate::test_support::with_decode_context(|ctx| {
        let error = super::super::parse(ctx, &bytes).unwrap_err();
        assert!(
            matches!(error, cadmpeg_core::CodecError::NotImplemented(message)
            if message.contains("unsupported schema-version 1"))
        );
    });
    for depth in [
        cadmpeg_core::decode::DecodeDepth::Design,
        cadmpeg_core::decode::DecodeDepth::Container,
    ] {
        let options = DecodeOptions {
            demand: depth.into(),
            ..DecodeOptions::default()
        };
        let error = F3dCodec
            .decode(
                &mut Cursor::new(f3d_with_redirections_json("assembly-design", &bytes)),
                &options,
            )
            .err()
            .unwrap();
        assert!(
            matches!(error, cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::NotImplemented(message))
            if message.contains("unsupported schema-version 1"))
        );
    }
}

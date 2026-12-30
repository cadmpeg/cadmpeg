// SPDX-License-Identifier: Apache-2.0
//! `DisplayJT` expansion and element-framing tests.

use crate::test_support::test_bytes::zlib_compress;

#[test]
fn display_jt_inflate_propagates_expansion_limit() {
    use cadmpeg_core::decode::ResourceDimension;

    let expanded = [7_u8; 64];
    let compressed = zlib_compress(&expanded);

    cadmpeg_core::decode::test_support::with_decode_context_over(
        &compressed,
        |_| {},
        |ctx| {
            let root = cadmpeg_core::decode::View::over_retained(&compressed);

            assert_eq!(
                super::super::inflate_display_jt(
                    &mut super::super::DisplayJtInflations::new(),
                    0,
                    ctx,
                    root
                )
                .unwrap()
                .unwrap()
                .bytes
                .as_slice(),
                expanded
            );

            cadmpeg_core::decode::test_support::with_decode_context_over(
                &compressed,
                |policy| {
                    policy.limits.max_decompressed_bytes_per_expand =
                        cadmpeg_core::decode::u64_from_index(expanded.len()) - 1;
                },
                |ctx| {
                    let root = cadmpeg_core::decode::View::over_retained(&compressed);

                    let error = super::super::inflate_display_jt(
                        &mut super::super::DisplayJtInflations::new(),
                        0,
                        ctx,
                        root,
                    )
                    .err()
                    .expect("expansion must be refused");
                    assert!(
                        matches!(error, cadmpeg_core::CodecError::ResourceLimit(limit)
        if limit.dimension == ResourceDimension::DecompressedBytes)
                    );
                },
            );
        },
    );
}

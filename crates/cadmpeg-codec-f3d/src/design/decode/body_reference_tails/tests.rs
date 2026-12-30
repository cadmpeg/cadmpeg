// SPDX-License-Identifier: Apache-2.0

#[test]
fn a_bulk_stream_that_holds_the_tail_type_as_text_is_not_a_metastream() {
    let archive =
        crate::test_support::body_reference_tail_fixture::archive(super::TYPE_GUID.as_bytes(), &[]);
    crate::test_support::with_decode_context(|ctx| {
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let decoded = super::decode(ctx, scan).unwrap();
            assert!(decoded.records.is_empty());
            assert_eq!(decoded.unparsed.count(), 0);
        });
    });
}

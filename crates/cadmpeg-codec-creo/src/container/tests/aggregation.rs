// SPDX-License-Identifier: Apache-2.0

#[test]
fn section_owner_range_refuses_end_overflow() {
    let row = crate::feature::rows::FeatureRow {
        feature_id: 1,
        root_schema_class: None,
        stream_offset: 0,
        body: vec![0xeb, 0x04]
            .try_into()
            .expect("two fixture header bytes"),
        body_offset: usize::MAX - 1,
        offset: usize::MAX - 2,
    };
    assert!(matches!(
        crate::container::section_owner_ranges(&[], &[row]),
        Err(cadmpeg_core::CodecError::Malformed(_))
    ));
}

// SPDX-License-Identifier: Apache-2.0
use super::super::{read_array_count, structural_feature_ids};
use cadmpeg_core::CodecError;

#[test]
fn geometry_census_rejects_truncated_structural_counts() {
    for bytes in [
        b"srf_array\0\xf8".as_slice(),
        b"srf_array\0\xf8\x81".as_slice(),
    ] {
        let error = read_array_count(bytes, b"srf_array").expect_err("count is incomplete");
        assert!(matches!(error, CodecError::Malformed(_)));
    }
    assert_eq!(
        read_array_count(b"srf_array\0\xf8\0", b"srf_array").expect("complete zero count"),
        Some(0)
    );
}

#[test]
fn parent_feature_arrays_reject_truncated_counts_and_entries() {
    for bytes in [
        b"parent_feats\0\xf8".as_slice(),
        b"parent_feats\0\xf8\x81".as_slice(),
        b"parent_feats\0\xf8\x01\x81".as_slice(),
    ] {
        let sections = [super::whole_section("VisibGeom", bytes)];
        let error = structural_feature_ids(&sections, &[], &[]).expect_err("array is incomplete");
        assert!(matches!(error, CodecError::Malformed(_)));
    }
}

// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::CodecError;

use crate::pmdc::PmDcReference;
use crate::record_identity::RecordTypeId;
use crate::sketch::member_curve;
use crate::sketch::projection::{
    kind_code, parse_edge_item, parse_link, parse_selector_source, EDGE_ITEM_TYPE, TYPE,
};
use crate::sketch::spline;
use crate::sketch::{CIRCLE_TYPE, ELLIPSE_TYPE, LINE_TYPE};
use crate::test_support::test_fixtures::{content_at, parse};

fn link_bytes(version: u8, curve: u32, transform: u32, edge_item: u32, kind: u16) -> Vec<u8> {
    let mut bytes = content_at(7, version, &[]);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    for reference in [curve, transform, edge_item] {
        bytes.extend_from_slice(&reference.to_le_bytes());
    }
    bytes.extend_from_slice(&kind.to_le_bytes());
    bytes
}

fn header_len(version: u8) -> usize {
    22 + if version >= 28 { 4 } else { 0 }
}

#[test]
fn projection_link_reads_curve_transform_and_edge_item() {
    for version in [15, 22, 23, 25, 27, 28, 30, 31] {
        let bytes = link_bytes(version, 0x8000_0009, 0x8000_000b, 0x8000_000d, 23);
        assert_eq!(bytes.len(), header_len(version) + 18);
        let link = parse(&bytes, |_, source| {
            parse_link(source, version).expect("link")
        });
        assert_eq!(link.curve, PmDcReference::from_packed(0x8000_0009));
        assert_eq!(link.edge_item, PmDcReference::from_packed(0x8000_000d));
        assert_eq!(link.save_version_major, version);
    }
}

#[test]
fn projection_link_refuses_a_null_reference() {
    for version in [22, 28, 30] {
        let bytes = link_bytes(version, 0, 0x8000_000b, 0x8000_000d, 23);
        assert!(matches!(
            parse(&bytes, |_, source| parse_link(source, version)),
            Err(CodecError::NotImplemented(_))
        ));
    }
}

#[test]
fn projection_link_refuses_trailing_bytes() {
    let mut bytes = link_bytes(30, 0x8000_0009, 0x8000_000b, 0x8000_000d, 23);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    assert!(parse(&bytes, |_, source| parse_link(source, 30)).is_err());
}

#[test]
fn curve_kind_codes_name_the_curve_record_types() {
    let code = |bytes: [u8; 16]| kind_code(&RecordTypeId::from_bytes(bytes));
    assert_eq!(code(LINE_TYPE), Some(23));
    assert_eq!(code(CIRCLE_TYPE), Some(11));
    assert_eq!(code(ELLIPSE_TYPE), Some(17));
    assert_eq!(code(member_curve::TYPE), Some(54));
    assert_eq!(code(spline::TYPE), None);
    assert_eq!(code(TYPE), None);
    assert_eq!(code(EDGE_ITEM_TYPE), None);
    assert_eq!(code(crate::feature::edge_selection::SELECTOR_TYPE), None);
}

fn edge_item_bytes(version: u8, indices: &[u32]) -> Vec<u8> {
    let stamps: &[i32] = if version >= 25 {
        &[-1, 2500]
    } else if version >= 23 {
        &[-1]
    } else {
        &[]
    };
    let mut bytes = content_at(11, version, stamps);
    bytes.extend_from_slice(&0x3000_0002u32.to_le_bytes());
    bytes.extend_from_slice(
        &u32::try_from(indices.len())
            .expect("fixture value fits u32")
            .to_le_bytes(),
    );
    if !indices.is_empty() {
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&16u32.to_le_bytes());
        for index in indices {
            bytes.extend_from_slice(&index.to_le_bytes());
        }
        bytes.extend_from_slice(&(-1i32).to_le_bytes());
    }
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes
}

#[test]
fn edge_item_reads_its_edge_id_source_indexes() {
    for version in [15, 22, 23, 25, 28, 30, 31] {
        let bytes = edge_item_bytes(version, &[202, 210]);
        let item = parse(&bytes, |ctx, source| {
            parse_edge_item(ctx, source, version).expect("item")
        });
        assert_eq!(item.indices.values(), &[202, 210]);
        assert_eq!(item.header.source_index, 11);
        let empty = edge_item_bytes(version, &[]);
        let item = parse(&empty, |ctx, source| {
            parse_edge_item(ctx, source, version).expect("empty item")
        });
        assert!(item.indices.values().is_empty());
    }
}

#[test]
fn selector_source_reads_the_header_source_index() {
    for version in [15, 22, 23, 25, 28, 30, 31] {
        // The selector body follows the header; the source reader stops at it.
        let mut bytes = content_at(202, version, &[]);
        bytes.extend_from_slice(&(-1i32).to_le_bytes());
        bytes.extend_from_slice(&[1, 5]);
        let id = parse(&bytes, |_, source| {
            parse_selector_source(source, version).expect("selector source")
        });
        assert_eq!(id.source_index, 202);
        assert_eq!(id.save_version_major, version);
    }
}

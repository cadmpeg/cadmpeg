//! Byte-level tests of the sheet-metal rules.

use std::sync::Arc;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use crate::test_support::carchive::{put_u32, reader_over};

#[test]
fn per_body_data_with_a_long_tag_can_list_body_identifiers() {
    let mut bytes = vec![0xff, 0x7f];
    put_u32(&mut bytes, 0x8000_8001);
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    put_u32(&mut bytes, 0xb4);
    put_u32(&mut bytes, 0xb5);
    put_u32(&mut bytes, 0x327);
    bytes.extend_from_slice(&0x8002_u16.to_le_bytes());
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &bytes);
    reader
        .known
        .insert(0x8001, Arc::from("moPerBodySheetMetalDataNew_c"));
    reader.known.insert(2, Arc::from("moSheetMetal_c"));
    assert!(super::per_body_data_at(&reader, 0));
}

#[test]
fn a_flange_edge_with_a_null_geometry_leaves_the_owner_zero_bytes() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&[0; super::FLANGE_EDGE_GEOM_GAP + 2]);
    let end = bytes.len();
    bytes.extend_from_slice(&[0; 18]);
    bytes.extend_from_slice(&[0xff; 4]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &bytes);
    reader.counter = 3;
    super::flangeperedge(&mut reader).expect("flange edge");
    assert_eq!(reader.p, end);
}

#[test]
fn a_fold_transform_property_data_ends_at_the_next_object() {
    let mut bytes = Vec::new();
    for word in [2, 4, 1, 0x0080_8080] {
        put_u32(&mut bytes, word);
    }
    bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 1, b'S', 0]);
    bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 0]);
    bytes.extend_from_slice(&[1, 0, 4, 1, 0]);
    let end = bytes.len();
    bytes.extend_from_slice(&0x8002_u16.to_le_bytes());
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &bytes);
    reader.known.insert(2, Arc::from("moCompBodyFeature_c"));
    let value = super::foldxformproperty(&mut reader).expect("property data");
    assert_eq!(
        value.get("name"),
        &super::super::super::reader::V::Str("S".to_owned())
    );
    assert_eq!(reader.p, end);
}

//! Byte-level tests of the sheet-metal rules.

use std::sync::Arc;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use crate::test_support::carchive::{put_f64s, put_u32, read_object, reader_over};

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

/// A fold's own bytes from its mark record: back references to the record, the fixed face and
/// the feature component, two u16 identities, u16 `0` and the u32 `flag`.
fn fold_own_bytes(flag: u32) -> Vec<u8> {
    let mut bytes = vec![5, 0];
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&0x895_u16.to_le_bytes());
    bytes.extend_from_slice(&0x49f_u16.to_le_bytes());
    bytes.extend_from_slice(&[6, 0]);
    bytes.extend_from_slice(&[0, 0]);
    put_u32(&mut bytes, flag);
    bytes.extend_from_slice(&[7, 0]);
    bytes
}

#[test]
fn a_fold_ends_with_u16_zero_after_its_feature_component() {
    let mut bytes = fold_own_bytes(1);
    bytes.extend_from_slice(&[0, 0]);
    let (result, end) = read_object(&bytes, None, |r| super::fold_own(r, false));
    let out = result.expect("the fold reads");
    assert_eq!(out.get("identities").as_list().map(<[_]>::len), Some(2));
    assert_eq!(end, bytes.len());
}

#[test]
fn an_unfold_ends_with_a_transform_an_edge_and_an_f64() {
    let mut bytes = fold_own_bytes(0);
    let mut transform = [0.0; 16];
    transform[0] = 1.0;
    put_f64s(&mut bytes, &transform);
    bytes.extend_from_slice(&[8, 0]);
    put_f64s(&mut bytes, &[0.18]);
    let (result, end) = read_object(&bytes, None, |r| super::fold_own(r, true));
    let out = result.expect("the unfold reads");
    assert_eq!(out.get("transform").as_list().map(<[_]>::len), Some(16));
    assert_eq!(end, bytes.len());
}

#[test]
fn a_fold_flag_above_one_is_refused() {
    let mut bytes = fold_own_bytes(2);
    bytes.extend_from_slice(&[0, 0]);
    let (result, _) = read_object(&bytes, None, |r| super::fold_own(r, false));
    assert!(result.is_err());
}

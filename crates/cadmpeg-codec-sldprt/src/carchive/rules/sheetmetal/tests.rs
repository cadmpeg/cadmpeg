//! Byte-level tests of the sheet-metal rules.

use crate::test_support::carchive::read_with;
use std::sync::Arc;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use crate::test_support::carchive::{put_f64s, put_u32, read_object};

#[test]
fn per_body_data_with_a_long_tag_can_list_body_identifiers() {
    let mut bytes = vec![0xff, 0x7f];
    put_u32(&mut bytes, 0x8000_8001);
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    put_u32(&mut bytes, 0xb4);
    put_u32(&mut bytes, 0xb5);
    put_u32(&mut bytes, 0x327);
    bytes.extend_from_slice(&0x8002_u16.to_le_bytes());
    read_with(&bytes, None, |reader| {
        reader
            .known
            .insert(0x8001, Arc::from("moPerBodySheetMetalDataNew_c"));
        reader.known.insert(2, Arc::from("moSheetMetal_c"));
        assert!(super::per_body_data_at(reader, 0));
    });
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
    read_with(&bytes, None, |reader| {
        reader.counter = 3;
        super::flangeperedge(reader).expect("flange edge");
        assert_eq!(reader.p, end);
    });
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
    read_with(&bytes, None, |reader| {
        reader.known.insert(2, Arc::from("moCompBodyFeature_c"));
        let value = super::foldxformproperty(reader).expect("property data");
        assert_eq!(
            value.get("name"),
            &super::super::super::reader::V::Str("S".to_owned())
        );
        assert_eq!(reader.p, end);
    });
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

/// A declared `moUnitComponent_c` and its 79-byte body.
fn unit_component() -> Vec<u8> {
    let mut bytes = crate::test_support::carchive::declaration("moUnitComponent_c");
    bytes.extend([2, 0, 0, 0]);
    bytes.extend([0; 39]);
    bytes.extend([0xff; 16]);
    bytes.extend([0; 20]);
    bytes
}

#[test]
fn an_unfold_value_can_follow_zero_bytes_after_its_edge() {
    let with = |zeros: usize, value: f64| {
        let mut bytes = vec![0; zeros];
        put_f64s(&mut bytes, &[value]);
        bytes.extend(crate::test_support::carchive::declaration(
            "moFlatPattern_c",
        ));
        bytes
    };
    let lead = |bytes: &[u8]| read_with(bytes, None, |reader| super::unfold_value_lead(reader));
    assert_eq!(lead(&with(62, 0.0688)), Some(62));
    assert_eq!(lead(&with(62, 0.0)), None);
    assert_eq!(lead(&with(97, 0.0688)), None);
}

#[test]
fn a_fold_sketch_transform_can_end_at_the_stream_end() {
    let mut bytes = 1_u16.to_le_bytes().to_vec();
    bytes.extend([0; 6]);
    bytes.extend(unit_component());
    put_f64s(&mut bytes, &[0.99, -0.02, 0.0, 0.11]);
    let (result, end) = read_object(&bytes, Some(18000), super::foldsketchxform);
    let value = result.expect("transform");
    assert_eq!(end, bytes.len());
    assert!(
        matches!(value.get("tail"), crate::carchive::reader::V::Bytes(tail) if tail.len() == 32)
    );
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = crate::carchive::reader::Reader::new(
        &ctx,
        &bytes,
        0,
        std::collections::HashMap::from([(1, Arc::<str>::from("moNodeName_c"))]),
        2,
        Some(18000),
    );
    super::foldsketchxform(&mut reader).expect("transform");
    assert_eq!(reader.layout_assumptions.len(), 1);
    // A unit component cut off before its last twenty bytes: an error, not a stream end.
    let mut truncated = 1_u16.to_le_bytes().to_vec();
    truncated.extend([0; 6]);
    truncated.extend(unit_component());
    truncated.truncate(truncated.len() - 20);
    assert!(read_object(&truncated, Some(18000), super::foldsketchxform)
        .0
        .is_err());
    let mut bare = 1_u16.to_le_bytes().to_vec();
    put_f64s(&mut bare, &[0.99, -0.02, 0.0, 0.11]);
    assert!(read_object(&bare, Some(18000), super::foldsketchxform)
        .0
        .is_err());
}

#[test]
fn a_flat_pattern_whose_children_reach_the_stream_end_ends_there() {
    let mut bytes = crate::test_support::carchive::named_feature_object(true, true)[..34].to_vec();
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(unit_component());
    let (result, end) = read_object(&bytes, Some(18000), super::flatpattern);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(end, bytes.len());
}

#[test]
fn a_fold_can_write_64_bytes_in_place_of_its_mark_record() {
    let with = |record: &[u8], count: u16| {
        let mut bytes = vec![0; crate::layout::fold_head::LEN];
        bytes.extend(record);
        bytes.extend(count.to_le_bytes());
        for id in 0..count {
            bytes.extend(id.to_le_bytes());
        }
        bytes.extend(crate::test_support::carchive::declaration("moCompFace_c"));
        bytes
    };
    let unmarked = |bytes: &[u8]| {
        read_with(bytes, None, |reader| {
            super::unmarked_fold_at(reader).expect("check")
        })
    };
    assert!(unmarked(&with(&[0; 64], 2)));
    assert!(!unmarked(&with(&[0; 64], 0)));
    assert!(!unmarked(&with(&[0; 60], 2)));
}

#[test]
fn a_fold_can_write_visual_properties_in_place_of_its_mark_record() {
    let with = |zeros: usize| {
        let mut bytes = vec![0; crate::layout::fold_head::LEN + zeros];
        put_u32(&mut bytes, 1);
        put_u32(&mut bytes, 0x70);
        bytes.extend(crate::test_support::carchive::declaration(
            "moVisualProperties_c",
        ));
        bytes
    };
    let visual = |bytes: &[u8]| {
        read_with(bytes, None, |reader| {
            super::fold_visual_at(reader).expect("check")
        })
    };
    let lead = crate::layout::fold_head::LEN;
    assert_eq!(visual(&with(34)), Some(lead + 34 + 8));
    assert_eq!(visual(&with(0)), Some(lead + 8));
    assert_eq!(visual(&with(42)), None);
}

/// A flat pattern with values in place of its sheet-metal component names one face with its two
/// fixed faces.
#[test]
fn a_flat_pattern_without_a_sheet_metal_component_keeps_its_fixed_face() {
    use crate::test_support::carchive::{
        declaration, named_feature_object, read_with_classes, AFTER_NAMED_OBJECT,
    };
    let face = |local: u32| {
        let mut bytes = declaration("moCompFace_c");
        bytes.extend(unit_component());
        bytes.push(0);
        bytes.extend(declaration("moSimpleSurfIdRep_c"));
        bytes.extend([0; 2]);
        bytes.extend(declaration("moFR_c"));
        bytes.extend([0; 2]);
        for word in [7, 11, local] {
            put_u32(&mut bytes, word);
        }
        bytes
    };
    let kept = |second: u32| {
        let mut bytes = named_feature_object(true, true);
        bytes.truncate(bytes.len() - AFTER_NAMED_OBJECT.len());
        bytes.extend([0; super::FLAT_PATTERN_HEAD + 2]);
        bytes.extend([7, 0]);
        bytes.extend([0; 24]);
        bytes.extend(face(2));
        bytes.extend([0; 2]);
        bytes.extend(face(second));
        put_f64s(&mut bytes, &[0.005, 0.005]);
        for word in [4, 4, 4, 4, u32::MAX, 0, 1, 9] {
            put_u32(&mut bytes, word);
        }
        bytes.extend(declaration("moPerBodySheetMetalDataNew_c"));
        bytes.extend([0; 10]);
        let known = std::collections::HashMap::from([(1, Arc::<str>::from("moNodeName_c"))]);
        read_with_classes(&bytes, known, 2, Some(16000), |reader| {
            super::flatpattern(reader).expect("the flat pattern reads");
            assert_eq!(reader.p, bytes.len());
            std::mem::take(&mut reader.flat_faces)
        })
    };
    assert!(
        matches!(&kept(2)[..], [(name, list)] if name == "A" && list.contains(&7)),
        "{:?}",
        kept(2)
    );
    assert!(kept(3).is_empty());
}

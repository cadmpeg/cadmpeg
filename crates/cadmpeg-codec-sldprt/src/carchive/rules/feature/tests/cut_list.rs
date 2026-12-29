// SPDX-License-Identifier: Apache-2.0
//! Cut-list item property probe retention test.

use crate::carchive::reader::Reader;
use crate::carchive::rules::feature::{cut_item_properties, CutItemLead};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

fn cut_string(text: &str) -> Vec<u8> {
    let mut bytes = vec![
        0xff,
        0xfe,
        0xff,
        u8::try_from(text.len()).expect("short text"),
    ];
    for unit in text.encode_utf16() {
        bytes.extend(unit.to_le_bytes());
    }
    bytes
}

fn cut_item_with_last_word_lead(zeros: usize, properties: u32) -> Vec<u8> {
    let mut bytes = 1u32.to_le_bytes().to_vec();
    bytes.resize(4 + zeros, 0);
    bytes.extend(properties.to_le_bytes());
    for index in 0..properties {
        bytes.extend(cut_string(&format!("n{index}")));
        bytes.extend(cut_string("t"));
        bytes.extend(cut_string("e"));
        bytes.extend([0; 8]);
        bytes.extend(cut_string("v"));
        for word in [1_u32, 1, 0] {
            bytes.extend(word.to_le_bytes());
        }
    }
    bytes.extend(COMPONENT);
    bytes
}

const COMPONENT: &[u8] = b"\xff\xff\x01\x00\x0f\x00moCompFeature_c";

#[test]
fn a_cut_list_item_property_probe_retains_no_property_text() {
    let bytes = cut_item_with_last_word_lead(10, 40);
    let component = bytes.len() - COMPONENT.len();
    let mut padded = bytes.clone();
    padded.extend([0; 64]);
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::desktop();
    policy.limits.max_retained_bytes = 64;
    let (ctx, _root) = DecodeContext::from_root_bytes(&padded, &arena, &policy).expect("context");
    let mut reader = Reader::new(&ctx, &padded, 0, HashMap::new(), 0, None);
    assert_eq!(cut_item_properties(&mut reader), Ok(CutItemLead::LastWord));
    assert_eq!(reader.p, component);
}

#[test]
fn a_cut_list_reads_more_than_64_items_before_its_tail() {
    use crate::carchive::rules::feature::cutlist;
    use crate::test_support::carchive::{
        named_feature_object, read_with_classes, AFTER_NAMED_OBJECT,
    };
    use cadmpeg_test_support::bytes::push_fields;
    use std::sync::Arc;

    for count in [65_usize, 66] {
        let mut bytes = named_feature_object(true, true);
        bytes.truncate(bytes.len() - AFTER_NAMED_OBJECT.len());
        bytes.extend_from_slice(&[0; 4]); // swVersion >= 10000 block tail
        bytes.extend_from_slice(&[0; 4]); // folder u32 0
        bytes.extend_from_slice(&[0; 12]); // folder_zeros
        bytes.extend_from_slice(&[0x02, 0x80]); // suObList
        bytes.extend_from_slice(&0_u32.to_le_bytes()); // empty list
        for _ in 0..count {
            bytes.extend_from_slice(&[0xff; 4]); // cut_item_lead / cut_item_lead_words
            bytes.extend_from_slice(&[0x03, 0x80]); // moCompFeature_c
            bytes.extend_from_slice(&4_u16.to_le_bytes()); // back-ref to moUnitComponent_c
            bytes.extend_from_slice(&1_u32.to_le_bytes()); // fid
            bytes.extend_from_slice(&2_u32.to_le_bytes()); // ts
        }
        // Valid cut_list_tail: u32 1, i32 -1, word 2, 23 zero bytes, flag 0, u32 1.
        push_fields(&mut bytes, "u32:1 ff*4 u32:2 00*23 u32:0 u32:1");
        let classes = HashMap::from([
            (1, "moNodeName_c".into()),
            (2, "suObList".into()),
            (3, "moCompFeature_c".into()),
            (4, "moUnitComponent_c".into()),
        ]);
        let read: crate::carchive::reader::Res<usize> =
            read_with_classes(&bytes, classes, 5, Some(17_000), |reader| {
                reader.objs.insert(4, Arc::from("moUnitComponent_c"));
                let value = cutlist(reader)?;
                Ok(value
                    .get("items")
                    .as_list()
                    .map(<[_]>::len)
                    .expect("items list"))
            });
        assert_eq!(read, Ok(count), "count={count}");
    }
}

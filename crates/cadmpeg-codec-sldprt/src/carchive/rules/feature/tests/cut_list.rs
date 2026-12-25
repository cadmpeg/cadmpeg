// SPDX-License-Identifier: Apache-2.0
//! Cut-list item property probe retention test.

use crate::carchive::reader::Reader;
use crate::carchive::rules::feature::{cut_item_properties, CutItemLead};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

/// A framed UTF-16 `CString` of `text`.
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

/// A cut-list item whose lead is u32 `1` and `zeros` zero bytes alone, then `properties`
/// properties and a component declaration.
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
    // The probe reads the list of both lead forms from one position. Each of the forty properties
    // writes five strings of at least one unit, more text than the retained-byte ceiling of this
    // session, and the probe keeps none of it.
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

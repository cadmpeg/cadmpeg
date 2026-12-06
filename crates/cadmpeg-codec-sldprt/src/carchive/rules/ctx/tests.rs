use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use crate::carchive::reader::Reader;

/// An inline class declaration: the new-class tag, the schema word and the
/// framed class name.
fn declare(name: &str) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xff, 1, 0];
    bytes.extend_from_slice(
        &u16::try_from(name.len())
            .expect("name fits u16")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(name.as_bytes());
    bytes
}

/// The empty Unicode `CString`.
const EMPTY_STRING: [u8; 4] = [0xff, 0xfe, 0xff, 0];

/// A history item of `class` whose pointer opens a `moChainComponent_c` that
/// names a `moReferenceChain_c` holding an empty `moExtFeatureList_c`,
/// followed by `number`.
fn chain_item(class: &str, number: u32) -> Vec<u8> {
    let mut bytes = declare(class);
    bytes.extend_from_slice(&[0, 0]);
    for value in [1_u32, 0x4000_0000, 0xffff_ffff, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&EMPTY_STRING);
    bytes.extend(declare("moChainComponent_c"));
    bytes.extend_from_slice(&[2, 0]);
    bytes.extend(declare("moReferenceChain_c"));
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend(declare("moExtFeatureList_c"));
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    bytes.extend_from_slice(&EMPTY_STRING);
    bytes.extend_from_slice(&0xffff_ffff_u32.to_le_bytes());
    bytes.extend_from_slice(&number.to_le_bytes());
    bytes
}

/// The reader position after the object `class` at the start of `bytes`, or
/// the reader's error.
fn read_object(bytes: &[u8], class: &str) -> Result<usize, String> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(10000));
    reader
        .ptr(Some(&[class]))
        .map_err(|stop| format!("{stop:?}"))?;
    Ok(reader.p)
}

#[test]
fn a_history_component_item_reads_through_its_chain_component() {
    let bytes = chain_item("moHistoryCompItemData_c", 203);
    assert_eq!(
        read_object(&bytes, "moHistoryCompItemData_c"),
        Ok(bytes.len())
    );
}

#[test]
fn a_history_component_item_followed_by_another_object_stops_at_its_end() {
    let mut bytes = chain_item("moHistoryCompItemData_c", 260);
    let end = bytes.len();
    bytes.extend_from_slice(&[0xaa; 6]);
    assert_eq!(read_object(&bytes, "moHistoryCompItemData_c"), Ok(end));
}

#[test]
fn a_chain_component_that_does_not_open_with_u16_two_is_refused() {
    let mut bytes = chain_item("moHistoryCompItemData_c", 203);
    let at = declare("moHistoryCompItemData_c").len()
        + 2
        + 16
        + EMPTY_STRING.len()
        + declare("moChainComponent_c").len();
    bytes[at] = 3;
    assert!(read_object(&bytes, "moHistoryCompItemData_c").is_err());
}

#[test]
fn the_component_and_feature_items_share_one_layout() {
    let component = chain_item("moHistoryCompItemData_c", 1);
    let feature = chain_item("moHistoryFeatItemData_c", 1);
    assert_eq!(component.len(), feature.len());
    assert_eq!(
        read_object(&feature, "moHistoryFeatItemData_c"),
        Ok(feature.len())
    );
}

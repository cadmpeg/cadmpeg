//! Feature records: named feature heads, mark records, pattern seeds,
//! configuration tables and end specifications.

use super::super::Status;
use super::{cstring, stream, walk_with, walk_with_known};
use crate::test_support::carchive::{
    inline_declaration, name_body, put_u32, reader_over, NODE_NAME,
};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::BTreeMap;

/// A feature's named header (its `moNodeName_c` at class index 1) and a
/// feature-object block with no children.
pub(super) fn feature_head(name: &str) -> Vec<u8> {
    let mut bytes = vec![0x01, 0x80];
    bytes.extend(cstring(name));
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&42_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend(cstring(""));
    bytes.extend_from_slice(&[0; 8 + 12 + 35]);
    bytes.extend(cstring(""));
    bytes.extend_from_slice(&[0x00, 0xff, 0xff, 0x00, 0x00]);
    bytes.extend_from_slice(&[0; 49]);
    bytes.extend_from_slice(&[0x02, 0x00]);
    bytes.extend_from_slice(&[0; 8 + 4]);
    bytes
}

#[test]
fn a_mark_record_is_noted_with_the_feature_that_holds_it() {
    const BASE_BODY: &str = "moBaseBody_c";
    let mut rest = vec![0xff, 0xff, 0x01, 0x00];
    rest.extend_from_slice(&u16::try_from(BASE_BODY.len()).unwrap().to_le_bytes());
    rest.extend_from_slice(BASE_BODY.as_bytes());
    rest.extend(feature_head("Base-Extrude1"));
    rest.extend_from_slice(&[0; 32]);
    rest.extend_from_slice(&[0x01, 0x00]);
    rest.extend_from_slice(&[0x02, 0x80]);
    let at = 6 + rest.len();
    rest.extend_from_slice(&31_u32.to_le_bytes());
    rest.extend_from_slice(&1_u32.to_le_bytes());
    rest.extend_from_slice(&0_u32.to_le_bytes());
    rest.extend_from_slice(&[0; 8]);
    for word in [20_u32, 0, 20] {
        rest.extend_from_slice(&word.to_le_bytes());
    }
    rest.extend_from_slice(&[0; 16]);
    let bytes = stream(3, &rest);
    let known = BTreeMap::from([(1, NODE_NAME.to_owned()), (2, "moPMarkRecord_c".to_owned())]);
    let walk = walk_with_known(&bytes, &known, 17000);
    assert_eq!(walk.status, Status::End);
    assert_eq!(
        walk.marks,
        [super::super::reader::MarkOwner {
            at,
            end: at + 4 + 4 + 4 + 8 + 12 + 16,
            owner: Some("Base-Extrude1".to_owned()),
        }]
    );
}

#[test]
fn a_pattern_seed_is_named_by_the_object_its_map_index_opened() {
    let lists = [super::super::reader::PatternSeedList {
        at: 100,
        seeds: vec![Some(7), Some(9), None],
        parameters: Vec::new(),
        axis: None,
        body_sources: None,
        axis_reference: None,
        body_carrier: None,
        mirror_plane: None,
        reverse: None,
        other_sources: false,
    }];
    let positions = std::collections::HashMap::from([(7, 40), (9, 60), (11, 100)]);
    let names = std::collections::HashMap::from([
        (40, "Cut-Extrude2".to_owned()),
        (100, "CirPattern1".to_owned()),
    ]);
    assert_eq!(
        super::super::pattern_seeds(&lists, &positions, &names),
        [super::super::PatternSeeds {
            at: 100,
            pattern: Some("CirPattern1".to_owned()),
            seeds: vec![Some("Cut-Extrude2".to_owned()), None, None],
            parameters: Vec::new(),
            axis: None,
            body_sources: None,
            axis_reference: None,
            body_carrier: None,
            mirror_plane: None,
            reverse: None,
            other_sources: false,
        }]
    );
}

/// Twelve zero bytes, the 35 fixed bytes and the empty +55 string with its tail, up to tail +64.
fn block_tail() -> Vec<u8> {
    let mut bytes = vec![0; 12 + 35];
    bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 0x00]);
    let mut tail = vec![0; 64];
    tail[..5].copy_from_slice(&[0x00, 0xff, 0xff, 0x00, 0x00]);
    tail[54..56].copy_from_slice(&[0x02, 0x00]);
    bytes.extend(tail);
    bytes
}

/// A named header: the name `A`, family `0x4e40`, object id `0x4e` and an empty `CString`.
fn named_header() -> Vec<u8> {
    let mut bytes = vec![0x01, 0x80];
    bytes.extend(name_body());
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&[0x40, 0x4e, 0, 0]);
    put_u32(&mut bytes, 0x4e);
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 0x00]);
    bytes
}

#[test]
fn a_configuration_table_folder_holds_a_design_table_feature() {
    let mut object = inline_declaration("moConfigTableFolder_c");
    object.extend(named_header());
    object.extend_from_slice(&[0, 0, 0, 0, 0, 0, 1, 0]);
    object.extend(inline_declaration("moDesignTableFeature_c"));
    object.extend(named_header());
    object.extend_from_slice(&[0; 8]);
    object.extend(block_tail());
    put_u32(&mut object, 1);
    object.extend(block_tail());
    put_u32(&mut object, 1);
    put_u32(&mut object, 0);
    object.extend_from_slice(&[0, 0]);
    let bytes = stream(2, &object);
    let walk = walk_with(&bytes, &DecodePolicy::desktop());
    assert_eq!(walk.status, Status::End);
    assert!(walk
        .trace
        .iter()
        .any(|trace| &*trace.class == "moDesignTableFeature_c"));
}

#[test]
fn the_walk_reads_the_suppression_flag_after_an_input_written_in_place() {
    let mut suppressed = block_tail();
    suppressed[4] = 1;
    let mut object = inline_declaration("moConfigTableFolder_c");
    object.extend(named_header());
    object.extend_from_slice(&[0, 0, 0, 0, 0, 0, 1, 0]);
    object.extend(inline_declaration("moDesignTableFeature_c"));
    object.extend(named_header());
    object.extend_from_slice(&[0; 8]);
    object.extend(block_tail());
    put_u32(&mut object, 1);
    object.extend(suppressed);
    put_u32(&mut object, 1);
    put_u32(&mut object, 0);
    object.extend_from_slice(&[0, 0]);
    let walk = walk_with(&stream(2, &object), &DecodePolicy::desktop());
    assert_eq!(walk.status, Status::End);
    assert_eq!(walk.block_flags, [(0x4e, false), (0x4e, true)]);
}

#[test]
fn a_flag_word_above_one_states_no_suppression_flag() {
    let mut other = block_tail();
    other[4] = 2;
    let mut object = inline_declaration("moConfigTableFolder_c");
    object.extend(named_header());
    object.extend_from_slice(&[0, 0, 0, 0, 0, 0, 1, 0]);
    object.extend(inline_declaration("moDesignTableFeature_c"));
    object.extend(named_header());
    object.extend_from_slice(&[0; 8]);
    object.extend(block_tail());
    put_u32(&mut object, 1);
    object.extend(other);
    put_u32(&mut object, 1);
    put_u32(&mut object, 0);
    object.extend_from_slice(&[0, 0]);
    let walk = walk_with(&stream(2, &object), &DecodePolicy::desktop());
    assert_eq!(walk.block_flags, [(0x4e, false)]);
}

/// An extrusion whose mark record and end specification are null pointers:
/// the head, its units, the two null pointers, no end block, the from-end
/// specification and its two trailing pointers.
fn null_end_spec_extrusion() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&[0xff, 0xff, 0, 0]);
    bytes.extend_from_slice(&u16::try_from(NODE_NAME.len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(NODE_NAME.as_bytes());
    bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 0x01, b'A', 0x00]);
    // Named-object header: u32, family, boolean, schema, identifier, u32 and
    // the empty string.
    bytes.extend_from_slice(&[0; 16]);
    bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 0x00]);
    // Feature-object block: u32, u16, no children, twelve zero bytes and the
    // 37 fixed bytes.
    bytes.extend_from_slice(&[0; 8 + 12 + 37]);
    // The +55 string and the block's 64-byte tail.
    bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 0x00]);
    bytes.extend_from_slice(&[0x00, 0xff, 0xff, 0x00, 0x00]);
    bytes.extend_from_slice(&[0; 49]);
    bytes.extend_from_slice(&[0x02, 0x00]);
    bytes.extend_from_slice(&[0; 8]);
    // The four bytes after the block tail.
    bytes.extend_from_slice(&[0; 4]);
    // The body head: head `1`, one child, no flag, the mask word `105`, kind
    // `3`, no groups, entry `0` and x `1`.
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&[0; 2]);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 105);
    put_u32(&mut bytes, 3);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    // Units: the u16, a back-reference, its repeat and the closing pointer.
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&[1, 0]);
    put_u32(&mut bytes, 1);
    bytes.extend_from_slice(&[0; 2]);
    // The null mark record and end specification, then no end block.
    bytes.extend_from_slice(&[0; 4]);
    // The null from-end specification and its two null pointers.
    bytes.extend_from_slice(&[0; 6]);
    // A non-object word after the extrusion ends the unit scan's zero run.
    bytes.extend_from_slice(&[0x34, 0x12]);
    bytes
}

#[test]
fn a_null_end_specification_ends_an_extrusion_without_an_end_block() {
    let bytes = null_end_spec_extrusion();
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &bytes);
    reader.open.push((std::sync::Arc::from("moExtrusion_c"), 3));
    super::super::rules::feature::extrusion(&mut reader, "moExtrusion_c").expect("extrusion");
    assert_eq!(reader.p, bytes.len() - 2);
}

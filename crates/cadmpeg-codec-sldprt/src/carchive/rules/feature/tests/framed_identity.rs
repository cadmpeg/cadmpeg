//! Byte-level tests of the counted identity lists that open a framed feature's block.

use std::collections::HashMap;

use crate::carchive::reader::{Ptr, V};
use crate::test_support::carchive::{
    declaration, named_feature_object, read_object, AFTER_NAMED_OBJECT,
};

/// The bytes by which the block tail of a file of `swVersion` 12000 and later is longer than
/// the tail of `named_feature_object`.
const LATER_TAIL_EXTRA: usize = 8;
/// The map indices of the classes that [`sculpt_with_identity_lists`] declares: the feature's
/// class and object take 2 and 3 and its name object 4; each declaration takes the class index
/// and the next index for its object.
const SCULPT_CLASS: u16 = 2;
const RIGHT_EDGE_CLASS: u16 = 5;
const FRAME_CLASS: u16 = 7;
const SKETCH_HOP_CLASS: u16 = 9;

/// The tag of a class at map index `index`.
fn tag(index: u16) -> Vec<u8> {
    (0x8000 | index).to_le_bytes().to_vec()
}

/// An identity that opens with `class` (a declaration or a tag), wraps a
/// `moFromSktEntSurfIdRep_c` hop, then writes its `tail` words. `frame` opens the identity's
/// `moFR_c` frame and `hop` opens the hop; the hop's frame is a tag of [`FRAME_CLASS`].
fn wrapping_identity(class: &[u8], frame: &[u8], hop: &[u8], tail: &[u32]) -> Vec<u8> {
    let mut bytes = class.to_vec();
    bytes.extend([0, 0]);
    bytes.extend(frame);
    bytes.extend([0, 0]);
    bytes.extend(7_u32.to_le_bytes());
    bytes.extend(11_u32.to_le_bytes());
    bytes.extend(hop);
    bytes.extend([0, 0]);
    bytes.extend(tag(FRAME_CLASS));
    bytes.extend([0, 0]);
    bytes.extend(5_u32.to_le_bytes());
    bytes.extend(13_u32.to_le_bytes());
    bytes.extend(2_u32.to_le_bytes());
    for word in tail {
        bytes.extend(word.to_le_bytes());
    }
    bytes
}

/// A declared intersect feature whose block opens with three counted identity lists: a right
/// sculpt edge; a left sculpt edge and a punch face; and a right sculpt edge that opens with
/// the tag of its class. A second intersect, a named feature, follows. Returns the bytes and the
/// offset of the second intersect.
fn sculpt_with_identity_lists() -> (Vec<u8>, usize) {
    let mut bytes = declaration("moSculpt_c");
    let mut feature = named_feature_object(false, false);
    feature.truncate(feature.len() - AFTER_NAMED_OBJECT.len());
    bytes.extend(feature);
    bytes.extend([0; LATER_TAIL_EXTRA]);
    let edge_tail = [1, 470];
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(wrapping_identity(
        &declaration("moRightSculptEdgeIdRep_c"),
        &declaration("moFR_c"),
        &declaration("moFromSktEntSurfIdRep_c"),
        &edge_tail,
    ));
    bytes.extend(2_u16.to_le_bytes());
    bytes.extend(wrapping_identity(
        &declaration("moLeftSculptEdgeIdRep_c"),
        &tag(FRAME_CLASS),
        &tag(SKETCH_HOP_CLASS),
        &edge_tail,
    ));
    bytes.extend(wrapping_identity(
        &declaration("moPunchSurfIdRep_c"),
        &tag(FRAME_CLASS),
        &tag(SKETCH_HOP_CLASS),
        &[0xffff_fffe],
    ));
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(wrapping_identity(
        &tag(RIGHT_EDGE_CLASS),
        &tag(FRAME_CLASS),
        &tag(SKETCH_HOP_CLASS),
        &edge_tail,
    ));
    let next = bytes.len();
    bytes.extend(tag(SCULPT_CLASS));
    bytes.extend(named_feature_object(false, false));
    (bytes, next)
}

#[test]
fn an_intersect_block_reads_the_identity_lists_it_opens_with() {
    let (bytes, next) = sculpt_with_identity_lists();
    let mut classes = Vec::new();
    let mut known = HashMap::new();
    let mut read = None;
    let (result, end) = read_object(&bytes, Some(16000), |reader| {
        read = Some(reader.ptr(None));
        classes = reader.trace.iter().map(|t| t.class.to_string()).collect();
        known = reader.known.clone().into_map();
        Ok(V::None)
    });
    assert!(result.is_ok());
    let Some(Ok(Ptr::Obj { value, .. })) = read else {
        panic!("the intersect reads: {read:?}");
    };
    assert_eq!(end, next);
    let V::List(parts) = value.get("parts") else {
        panic!("parts: {:?}", value.get("parts"));
    };
    assert_eq!(parts.len(), 4);
    for class in [
        "moRightSculptEdgeIdRep_c",
        "moLeftSculptEdgeIdRep_c",
        "moPunchSurfIdRep_c",
    ] {
        assert!(classes.iter().any(|c| c == class), "{class}: {classes:?}");
    }
    assert_eq!(
        known.get(&u32::from(SKETCH_HOP_CLASS)).map(AsRef::as_ref),
        Some("moFromSktEntSurfIdRep_c")
    );
}

#[test]
fn a_framed_sketch_pattern_without_the_seed_header_keeps_the_neighbor_boundary() {
    for class in ["moSketchPattern_c", "moSculpt_c"] {
        let mut bytes = declaration(class);
        let mut feature = named_feature_object(false, false);
        feature.truncate(feature.len() - AFTER_NAMED_OBJECT.len());
        bytes.extend(&feature);
        bytes.extend([0; LATER_TAIL_EXTRA]);
        let next = bytes.len();
        bytes.extend(declaration("moEmboss_c"));
        bytes.extend(feature);
        bytes.extend([0; LATER_TAIL_EXTRA]);
        let (result, end) = read_object(&bytes, Some(16000), |reader| {
            let value = reader.ptr(None)?;
            assert!(reader.pattern_seeds.is_empty());
            assert!(!reader
                .layout_assumptions
                .iter()
                .any(|note| note.starts_with("sketch-driven pattern")));
            Ok(V::from(value))
        });
        assert!(result.is_ok(), "{class}: {result:?}");
        assert_eq!(end, next, "{class}");
    }
}

//! The most bodies, faces and identifiers a record can state, which each reader of one record
//! takes alike.

use crate::carchive::reader::{Stop, V};
use crate::carchive::rules::feature::{self, bounding_box, guid_pairs, matrixhelper, mirror_faces};
use crate::carchive::rules::refs::pmark_close_refs_at;
use crate::carchive::rules::sketch;
use crate::test_support::carchive::{read_with, read_with_classes};
use crate::test_support::cstring;
use cadmpeg_test_support::bytes::push_fields;
use std::collections::HashMap;

const MORE_THAN_64: u16 = 65;

/// A body selector with one identifier.
const SELECTOR: &str = "u32:1 u32:8 ff*4 00*8";

/// The back-reference before the count of a block's inputs is a u16, or u16 `0x7fff` and a u32.
#[test]
fn a_block_head_can_open_with_a_long_back_reference() {
    let inputs = |head: &str| {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, &format!("00*4 {head} u16:1 05 00 07 00"));
        read_with_classes(&bytes, HashMap::new(), 9, None, |reader| {
            feature::block_inputs(reader, "moExtrusion_c")
                .map(|(count, kids)| (count, kids.len(), bytes.len() - reader.p))
        })
    };
    for head in ["00 00", "04 00", "ff 7f u32:8"] {
        assert_eq!(inputs(head), Ok((1, 1, 2)), "{head}");
    }
    for refused in ["ff 7f u32:0", "ff 7f u32:9", "ff 7f u32:0x80000004"] {
        assert!(matches!(inputs(refused), Err(Stop::Bad(_))), "{refused}");
    }
}

#[test]
fn a_matrix_helper_can_hold_more_than_64_bodies() {
    let mut bytes = vec![0, 0];
    bytes.extend(MORE_THAN_64.to_le_bytes());
    for index in 0..MORE_THAN_64 {
        bytes.extend([5, 0]);
        if index + 1 < MORE_THAN_64 {
            push_fields(&mut bytes, SELECTOR);
        }
    }
    let end = read_with(&bytes, None, |reader| {
        reader.objs.insert(5, "moCompSolidBody_c".into());
        matrixhelper(reader).map(|_| reader.p)
    });
    assert_eq!(end.expect("the helper"), bytes.len());
}

#[test]
fn a_bounding_box_can_list_more_than_64_bodies() {
    let mut bytes = MORE_THAN_64.to_le_bytes().to_vec();
    bytes.extend([5, 0].repeat(usize::from(MORE_THAN_64)));
    push_fields(&mut bytes, "u32:1 u32:8 00*16");
    let bodies = read_with(&bytes, None, |reader| {
        reader.objs.insert(5, "moCompSolidBody_c".into());
        feature::bbox_bodies(reader).map(|value| value.get("bodies").as_list().map(<[V]>::len))
    });
    let expected = usize::from(MORE_THAN_64);
    assert_eq!(bodies.expect("the body list"), Some(expected));
}

#[test]
fn a_body_selector_can_hold_more_than_64_identifiers() {
    let mut bytes = u32::from(MORE_THAN_64).to_le_bytes().to_vec();
    bytes.extend([7, 0, 0, 0].repeat(usize::from(MORE_THAN_64)));
    push_fields(&mut bytes, "ff*4 00*8 01 80");
    let classes = HashMap::from([(1, "moCompSolidBody_c".into())]);
    read_with_classes(&bytes, classes, 2, None, |reader| {
        assert!(sketch::body_selector_at(reader, 0));
        assert!(bounding_box::body_selector_at(reader, false));
    });
}

#[test]
fn a_body_selector_with_an_identifier_word_is_recognized() {
    let mut bytes = Vec::new();
    push_fields(&mut bytes, "00*4 u32:1 u32:7 u32:0x1234 00*8 01 80");
    let classes = HashMap::from([(1, "moCompSolidBody_c".into())]);
    read_with_classes(&bytes, classes, 2, None, |reader| {
        assert!(sketch::body_selector_at(reader, 4));
    });
}

#[test]
fn patternparam_restores_mate_flag_on_error() {
    let mut bytes = Vec::new();
    // Null count, null spacing, valid first direction (Ref 5), valid non-null second direction
    // (inline empty suObArray: 02 80 00 00) after u16 0, then a Ref_w class tag (01 80) whose read
    // stops inside the `more` loop.
    push_fields(&mut bytes, "00 00 00 00 05 00 00 00 02 80 00 00 01 80");
    let classes = HashMap::from([(1, "moLineRef_w".into()), (2, "suObArray".into())]);
    read_with_classes(&bytes, classes, 6, Some(12_000), |reader| {
        reader.objs.insert(5, "moLineRef_w".into());
        reader.st.mate = false;
        let err =
            feature::patternparam(reader).expect_err("truncated pattern `more` ref must stop");
        assert!(matches!(err, Stop::End(14)), "unexpected error: {err:?}");
        assert!(!reader.st.mate, "patternparam leaked st.mate on error");
    });
}

#[test]
fn an_identifier_list_of_a_mark_record_can_hold_more_than_64_pairs() {
    let mut bytes = vec![0; 12];
    bytes.extend(u32::from(MORE_THAN_64).to_le_bytes());
    bytes.extend([7, 0, 0, 0].repeat(2 * usize::from(MORE_THAN_64)));
    push_fields(
        &mut bytes,
        "00*4 00*4 00*4 00*4 u32:9 01 80 00*24 00 00 u32:0 00*14 01 80",
    );
    let classes = HashMap::from([(1, "moPointBackedUpData_c".into())]);
    let end = read_with_classes(&bytes, classes, 2, None, |reader| {
        feature::pmark_zero(reader, 0).map(|_| reader.p)
    });
    assert_eq!(end.expect("the mark record"), bytes.len() - 2);
}

/// The end of a mark record's GUID form whose GUID `close` follows, and the length of that record
/// with its closing bytes left out.
fn guid_form_end(version: u32, close: &str) -> (Result<usize, Stop>, usize) {
    let mut bytes = Vec::new();
    push_fields(
        &mut bytes,
        "00*12 00*4 00*4 00*4 00*4 u32:0 u32:9 01 80 00*24 00 00",
    );
    push_fields(&mut bytes, "u32:1 u32:5");
    bytes.extend(cstring("00000000-0000-0000-0000-000000000000"));
    let head = bytes.len();
    push_fields(&mut bytes, close);
    let classes = HashMap::from([(1, "moPointBackedUpData_c".into())]);
    let end = read_with_classes(&bytes, classes, 2, Some(version), |reader| {
        feature::pmark_zero(reader, 0).map(|_| reader.p)
    });
    (end, head)
}

#[test]
fn the_guid_form_of_a_mark_record_closes_with_ten_zero_bytes_below_7000() {
    for (version, close, zeros) in [
        (4_700, "00*10 01 80", 10),
        (6_000, "00*10 01 80", 10),
        (6_000, "00*10 ff fe ff 00", 10),
        (6_000, "00*14 01 80", 14),
        (7_000, "00*14 01 80", 14),
        (14_000, "00*14 01 80", 14),
    ] {
        let (end, head) = guid_form_end(version, close);
        assert_eq!(end.ok(), Some(head + zeros), "{version}: {close}");
    }
}

#[test]
fn a_mark_record_refuses_another_run_of_zero_bytes_after_its_guid() {
    for (version, close) in [(6_000, "00*9 01 00 00 01 80"), (7_000, "00*10 01 80")] {
        let (end, _) = guid_form_end(version, close);
        assert!(
            matches!(end, Err(Stop::Bad(_))),
            "{version}: {close}: {end:?}"
        );
    }
}

#[test]
fn a_mark_record_can_hold_more_than_eight_guid_pairs() {
    let mut bytes = 9_u32.to_le_bytes().to_vec();
    for _ in 0..9 {
        push_fields(&mut bytes, "u32:5");
        bytes.extend(cstring("00000000-0000-0000-0000-000000000000"));
    }
    push_fields(&mut bytes, "00*14 01 80");
    let classes = HashMap::from([(1, "suObList".into())]);
    read_with_classes(&bytes, classes, 2, None, |reader| {
        assert_eq!(guid_pairs::pairs_end(reader, 0), Some(bytes.len() - 2));
    });
}

#[test]
fn a_body_mirror_can_list_more_than_64_faces() {
    const BLOCK: [u8; 10] = [0, 0, 1, 0, 0, 0, 1, 0, 0, 0];
    let mut bytes = vec![0; 40];
    bytes.extend(u32::from(MORE_THAN_64).to_le_bytes());
    push_fields(&mut bytes, "01 80 02 80 02 00*42 00 00 00");
    bytes.extend([5, 0].repeat(usize::from(MORE_THAN_64) - 1));
    bytes.extend([0; 18]);
    bytes.extend(BLOCK);
    let classes = HashMap::from([(1, "moCompFace_c".into()), (2, "moUnitComponent_c".into())]);
    let faces = read_with_classes(&bytes, classes, 6, Some(10_000), |reader| {
        reader.objs.insert(5, "moCompFace_c".into());
        mirror_faces::face_list(reader, &BLOCK).map(|faces| faces.map(|faces| faces.len()))
    });
    let expected = usize::from(MORE_THAN_64);
    assert_eq!(faces.expect("the face list"), Some(expected));
}

/// The references that close a mark record, up to 4096, each a u16 or `ff 7f` and a u32.
#[test]
fn a_mark_record_can_close_with_long_and_many_references() {
    let long = "00*8 u16:2 05 00 ff 7f 00 80 00 00 00*4".to_owned();
    let many = format!("00*8 u16:17 {} 00*4", ["05 00"; 17].join(" "));
    for (close, references) in [(long, 2), (many, 17)] {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, &close);
        let read = read_with_classes(&bytes, HashMap::new(), 0x9000, None, |reader| {
            pmark_close_refs_at(reader, reader.p).map(|(refs, end)| (refs.len(), end))
        });
        assert_eq!(read, Some((references, bytes.len())));
    }
}

#[test]
fn the_second_hop_group_of_a_mark_record_can_hold_more_than_64_hops() {
    let hop = "01 80 00*24";
    let hops = vec![hop; usize::from(MORE_THAN_64)].join(" ");
    let mut bytes = Vec::new();
    push_fields(
        &mut bytes,
        &format!("00*16 u32:0 00*30 u32:1 {hop} u16:0 u32:{MORE_THAN_64} {hops} u16:0 01 80"),
    );
    let classes = HashMap::from([(1, "moPointBackedUpData_c".into())]);
    let end = read_with_classes(&bytes, classes, 2, None, |reader| {
        feature::pmark_range(reader, 0, 1, 0).map(|_| reader.p)
    });
    assert_eq!(end.expect("the mark record"), bytes.len() - 2);
}

#[test]
fn a_body_selector_with_zero_first_trailing_word_is_recognized() {
    let mut bytes = Vec::new();
    push_fields(&mut bytes, "00*4 u32:1 u32:7 u32:0 00*8 01 80");
    let classes = HashMap::from([(1, "moCompSolidBody_c".into())]);
    read_with_classes(&bytes, classes, 2, None, |reader| {
        assert!(sketch::body_selector_at(reader, 4));
    });
}

#[test]
fn a_body_selector_can_repeat_its_identifier_and_holds_no_zero_identifier() {
    let selector_at = |fields: &str| {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, fields);
        let classes = HashMap::from([(1, "moCompSolidBody_c".into())]);
        read_with_classes(&bytes, classes, 2, None, |reader| {
            sketch::body_selector_at(reader, 0)
        })
    };
    assert!(selector_at("u32:1 u32:7 u32:9 u32:7 u32:56 01 80"));
    assert!(selector_at("u32:2 u32:7 u32:8 u32:9 u32:7 u32:56 01 80"));
    assert!(!selector_at("u32:1 u32:7 u32:9 u32:8 u32:56 01 80"));
    assert!(!selector_at("u32:2 u32:7 u32:0 u32:9 00*8 01 80"));
    assert!(!selector_at("u32:1 u32:0 u32:9 00*8 01 80"));
}

#[test]
fn framedfeature_propagates_depth_limit_from_sketch_pattern_attempt() {
    use crate::carchive::reader::Reader;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let mut bytes = Vec::new();
    push_fields(&mut bytes, "01 80 00*8");
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::desktop();
    policy.limits.max_recursion_depth = 0;
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let classes = HashMap::from([(1, "moNodeName_c".into())]);
    let mut reader = Reader::new(&ctx, &bytes, 0, classes, 2, Some(12_000));
    reader.trace.push(crate::carchive::reader::Trace {
        class: "moSketchPattern_c".into(),
        body: 0,
        at: 0,
    });
    let err = feature::framedfeature(&mut reader).expect_err("depth limit must propagate");
    assert!(matches!(err, Stop::DepthLimit), "unexpected error: {err:?}");
    assert_eq!(reader.p, 0);
}

#[test]
fn a_cut_list_item_can_list_more_than_64_identifiers() {
    let mut bytes = u32::from(MORE_THAN_64).to_le_bytes().to_vec();
    bytes.extend([7, 0, 0, 0].repeat(usize::from(MORE_THAN_64)));
    push_fields(&mut bytes, "00*12 u32:1 u32:1 ff fe ff 00");
    let found = read_with(&bytes, None, |reader| {
        feature::cut_item_property_count(reader, false)
    });
    assert!(matches!(found, Ok(Some((_, 1)))), "{found:?}");
}

#[test]
fn a_body_list_head_can_list_more_than_64_bodies() {
    let mut bytes = vec![0; 10];
    push_fields(&mut bytes, "u32:1 u32:1");
    bytes.extend(MORE_THAN_64.to_le_bytes());
    push_fields(&mut bytes, "01 80");
    let classes = HashMap::from([(1, "moCompSolidBody_c".into())]);
    read_with_classes(&bytes, classes, 6, None, |reader| {
        assert!(feature::loft::body_list_head_at(reader, 0));
    });
}

/// The reader takes the listed bodies: the first of them takes a map index.
#[test]
fn a_hole_can_list_more_than_64_bodies_in_its_scope() {
    let mut bytes = MORE_THAN_64.to_le_bytes().to_vec();
    push_fields(&mut bytes, "01 80 00*64");
    let classes = HashMap::from([(1, "moCompSolidBody_c".into())]);
    read_with_classes(&bytes, classes, 6, None, |reader| {
        let _stopped_in_the_first_body = feature::hole_data::read_body_scope(reader);
        assert!(reader.counter > 6);
    });
}

#[test]
fn an_in_place_mark_record_can_hold_more_than_64_pairs() {
    let mut bytes = vec![0; 38];
    push_fields(&mut bytes, "u32:9");
    bytes.extend(u32::from(MORE_THAN_64).to_le_bytes());
    bytes.extend([3, 0, 0, 0].repeat(2 * usize::from(MORE_THAN_64)));
    push_fields(&mut bytes, "u32:1");
    bytes.extend(crate::test_support::carchive::declaration("moCompFace_c"));
    read_with(&bytes, None, |reader| {
        assert!(matches!(feature::inplace_pmark_at(reader, 0), Ok(true)));
    });
}

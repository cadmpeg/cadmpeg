use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use crate::carchive::reader::{Ptr, Reader, Stop, V};

/// A new-class declaration of `name` whose object follows.
fn declaration(name: &str) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xff, 0, 0];
    bytes.extend_from_slice(
        &u16::try_from(name.len())
            .expect("name fits u16")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(name.as_bytes());
    bytes
}

/// A declared side-face identity and its declared `moFR_c` frame, up to the own bytes.
fn side_face_identity_head() -> Vec<u8> {
    let mut bytes = declaration("moSideFace3IntSurfIdRep_c");
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend(declaration("moFR_c"));
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    bytes.extend_from_slice(&11_u32.to_le_bytes());
    bytes
}

#[test]
fn a_side_face_identity_cut_short_at_the_stream_end_stops_the_walk() {
    let mut bytes = side_face_identity_head();
    for value in [4_u32, 5] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    assert!(matches!(reader.ptr(None), Err(Stop::End(_))));
}

#[test]
fn a_side_face_identity_holds_three_u32_after_its_frame() {
    let mut bytes = side_face_identity_head();
    let mut own = Vec::new();
    for value in [4_u32, 5, 6] {
        own.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&own);
    let end = bytes.len();
    bytes.extend_from_slice(&[0xaa, 0xaa]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    let Ptr::Obj { value, .. } = reader.ptr(None).expect("the identity reads") else {
        panic!("an object");
    };
    assert_eq!(value.get("own"), &V::Bytes(own));
    assert_eq!(reader.p, end);
}

/// A framed UTF-16 `CString` of `text`.
fn cstring(text: &str) -> Vec<u8> {
    let mut bytes = vec![
        0xff,
        0xfe,
        0xff,
        u8::try_from(text.len()).expect("short text"),
    ];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// The gap of a `moExtObject_c` object between its document strings and its
/// configuration name: a zero byte and sixteen bytes that hold no marker.
fn extobject_gap() -> Vec<u8> {
    let mut gap = vec![0];
    gap.extend((1..=16).map(|byte| 0x10 + byte));
    gap
}

/// A `moExtObject_c` object with null path and name pointers, `strings`
/// document strings, the gap, the configuration name `cfg` and `after` bytes.
fn extobject_bytes(strings: &[&str], cfg: &str, after: usize) -> Vec<u8> {
    let mut bytes = vec![0; 4];
    bytes.extend_from_slice(&[2, 0, 0]);
    bytes.extend_from_slice(&0x1234_5678_u32.to_le_bytes());
    for text in strings {
        bytes.extend(cstring(text));
    }
    bytes.extend(extobject_gap());
    bytes.extend(cstring(cfg));
    bytes.resize(bytes.len() + after, 0);
    bytes
}

/// Reads the `moExtObject_c` object at the start of `bytes` as a file of
/// `version`; returns its configuration name and where the read ended.
fn read_extobject(bytes: &[u8], version: Option<u32>) -> Result<(String, usize), Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, version);
    let object = super::extobject(&mut reader)?;
    let cfg = object.get("cfg").as_str().expect("a name").to_owned();
    Ok((cfg, reader.p))
}

#[test]
fn an_ext_object_with_three_strings_ends_twelve_bytes_after_its_configuration_name() {
    let bytes = extobject_bytes(&["p", "q", "r"], "cfg", 12);
    assert_eq!(
        read_extobject(&bytes, Some(11000)),
        Ok(("cfg".to_owned(), bytes.len()))
    );
}

#[test]
fn an_ext_object_with_two_strings_has_the_gap_where_the_third_string_stood() {
    let bytes = extobject_bytes(&["p", "q"], "cfg", 12);
    for version in [Some(10000), Some(11000)] {
        assert_eq!(
            read_extobject(&bytes, version),
            Ok(("cfg".to_owned(), bytes.len())),
            "{version:?}"
        );
    }
}

#[test]
fn an_ext_object_below_9000_writes_no_document_string() {
    let bytes = extobject_bytes(&[], "cfg", 12);
    for version in [4700, 6000, 7000, 8000] {
        assert_eq!(
            read_extobject(&bytes, Some(version)),
            Ok(("cfg".to_owned(), bytes.len())),
            "{version}"
        );
    }
}

#[test]
fn an_ext_object_with_one_string_has_the_gap_after_it() {
    let bytes = extobject_bytes(&["p"], "cfg", 12);
    assert_eq!(
        read_extobject(&bytes, Some(11000)),
        Ok(("cfg".to_owned(), bytes.len()))
    );
}

#[test]
fn an_ext_object_with_no_string_stops() {
    let bytes = extobject_bytes(&[], "cfg", 12);
    for version in [9000, 11000] {
        assert!(
            matches!(read_extobject(&bytes, Some(version)), Err(Stop::Bad(_))),
            "{version}"
        );
    }
}

#[test]
fn an_ext_object_of_8000_reads_a_document_string_as_its_configuration_name() {
    let bytes = extobject_bytes(&["p"], "cfg", 12);
    let string_end = 11 + cstring("p").len();
    assert_eq!(
        read_extobject(&bytes, Some(8000)),
        Ok(("p".to_owned(), string_end + 12))
    );
}

#[test]
fn an_ext_object_from_17000_ends_sixteen_bytes_after_its_configuration_name() {
    let bytes = extobject_bytes(&["p", "q"], "cfg", 16);
    assert_eq!(
        read_extobject(&bytes, Some(17000)),
        Ok(("cfg".to_owned(), bytes.len()))
    );
}

#[test]
fn a_radiate_identity_holds_two_u32_after_its_frame() {
    for (kind, flag) in [(2_u32, 1_u32), (3, 0), (4, 0)] {
        let mut bytes = declaration("moRadiateSurfIdRep_c");
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend(declaration("moFR_c"));
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend_from_slice(&108_u32.to_le_bytes());
        bytes.extend_from_slice(&0x6b09_3ec4_u32.to_le_bytes());
        let mut own = Vec::new();
        for value in [kind, flag] {
            own.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&own);
        let end = bytes.len();
        bytes.extend_from_slice(&[0xaa, 0xaa]);
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
        let Ptr::Obj { value, .. } = reader.ptr(None).expect("the identity reads") else {
            panic!("an object");
        };
        assert_eq!(value.get("own"), &V::Bytes(own), "{kind}");
        assert_eq!(reader.p, end, "{kind}");
    }
}

#[test]
fn a_radiate_identity_cut_short_at_the_stream_end_stops_the_walk() {
    let mut bytes = declaration("moRadiateSurfIdRep_c");
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend(declaration("moFR_c"));
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&[3, 0, 0, 0]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    assert!(matches!(reader.ptr(None), Err(Stop::End(_))));
}

#[test]
fn a_corner_relief_identity_holds_three_u32_after_its_frame() {
    for own_words in [[0_u32, 0x41, 7], [0, 0x84, 6], [0, 3, 19]] {
        let mut bytes = declaration("moCornerRelief3IntSurfIdRep_c");
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend(declaration("moFR_c"));
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend_from_slice(&5_u32.to_le_bytes());
        bytes.extend_from_slice(&0x1234_5678_u32.to_le_bytes());
        let mut own = Vec::new();
        for value in own_words {
            own.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&own);
        let end = bytes.len();
        bytes.extend_from_slice(&[0xaa, 0xaa]);
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
        let Ptr::Obj { value, .. } = reader.ptr(None).expect("the identity reads") else {
            panic!("an object");
        };
        assert_eq!(value.get("own"), &V::Bytes(own), "{own_words:?}");
        assert_eq!(reader.p, end, "{own_words:?}");
    }
}

#[test]
fn a_corner_relief_identity_cut_short_at_the_stream_end_stops_the_walk() {
    let mut bytes = declaration("moCornerRelief3IntSurfIdRep_c");
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend(declaration("moFR_c"));
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&[0; 8]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    assert!(matches!(reader.ptr(None), Err(Stop::End(_))));
}

/// The hop that wraps another is the entry of the reference, and its list holds that of the hop
/// it wraps after its own words.
#[test]
fn a_wrapping_identity_is_the_entry_of_its_reference() {
    for (class, tail, head) in [
        ("moMirPatternSurfIdRep_c", &[][..], &[59, 7, 11, 0][..]),
        ("moLPatternSurfIdRep_c", &[2, 1], &[57, 7, 11, 0, 2, 1]),
        ("moCirPatternSurfIdRep2_c", &[3, 0], &[124, 7, 11, 0, 3, 0]),
    ] {
        let bytes = wrapping_identity(class, tail);
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
        reader.open.push(("moFaceRef_c".into(), 0));
        reader.begin_face_ref(0, 0);
        reader.ptr(None).expect("the identity reads");
        reader.end_face_ref(true);
        let [hop] = reader.face_refs[0].hops.as_slice() else {
            panic!("one hop: {:?}", reader.face_refs[0].hops);
        };
        let list = hop.list().expect("a list");
        let (own, inner) = list.split_at(head.len());
        assert_eq!(own, head, "{class}");
        assert_eq!(inner[0], 74, "{class}");
        assert_eq!(reader.lists_from(0).as_deref(), Some(&[list][..]));
    }
}

#[test]
fn a_shell_identity_wraps_the_hop_of_the_face_it_offsets() {
    let mut bytes = declaration("moShellSurfIdRep_c");
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend(declaration("moFR_c"));
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    bytes.extend_from_slice(&11_u32.to_le_bytes());
    bytes.extend(declaration("moSimpleSurfIdRep_c"));
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend(declaration("moFR_c"));
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&8_u32.to_le_bytes());
    bytes.extend_from_slice(&12_u32.to_le_bytes());
    bytes.extend_from_slice(&5_u32.to_le_bytes());
    let end = bytes.len();
    bytes.extend_from_slice(&[0xaa, 0xaa]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    let Ptr::Obj { value, .. } = reader.ptr(None).expect("the identity reads") else {
        panic!("an object");
    };
    assert!(matches!(value.get("kid"), V::Ptr(_)));
    assert_eq!(reader.p, end);
}

#[test]
fn a_circular_identity_can_end_with_a_short_zero_before_the_next_hop() {
    for class in ["moCirPatternSurfIdRep_c", "moCirPatternSurfIdRep2_c"] {
        for short in [false, true] {
            let mut bytes = declaration(class);
            bytes.extend([0; 2]);
            bytes.extend(declaration("moFR_c"));
            bytes.extend([0; 10]);
            bytes.extend([0; 2]);
            bytes.extend(5_u32.to_le_bytes());
            bytes.extend(vec![0; if short { 2 } else { 4 }]);
            let end = bytes.len();
            let mut next = declaration("moFromSktEntSurfIdRep_c");
            next[2] = 1;
            bytes.extend(next);
            let arena = DecodeArena::new();
            let (ctx, _root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
                    .expect("context");
            let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
            let Ptr::Obj { value, .. } = reader.ptr(None).expect("identity") else {
                panic!("object");
            };
            assert_eq!(value.get("tail"), &V::List(vec![V::Int(5), V::Int(0)]));
            assert_eq!(reader.p, end);
        }
    }
}

/// A declared identity `class` with its declared `moFR_c` frame, then a
/// declared side-face identity it wraps, then the wrapper's `tail` words.
fn wrapping_identity(class: &str, tail: &[u32]) -> Vec<u8> {
    let mut bytes = declaration(class);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend(declaration("moFR_c"));
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    bytes.extend_from_slice(&11_u32.to_le_bytes());
    bytes.extend(declaration("moFromSktEntSurfIdRep_c"));
    bytes.extend_from_slice(&[0, 0]);
    // The second `moFR_c` is a tag of the `moFR_c` class, map index 2.
    bytes.extend_from_slice(&0x8002_u16.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&5_u32.to_le_bytes());
    bytes.extend_from_slice(&13_u32.to_le_bytes());
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    for word in tail {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes
}

#[test]
fn punch_and_sculpt_edge_identities_wrap_a_hop_and_end_with_their_tail_words() {
    for (class, tail) in [
        ("moPunchSurfIdRep_c", vec![0xffff_fffe_u32]),
        ("moRightSculptEdgeIdRep_c", vec![1, 470]),
        ("moLeftSculptEdgeIdRep_c", vec![1, 470]),
    ] {
        let mut bytes = wrapping_identity(class, &tail);
        let end = bytes.len();
        bytes.extend_from_slice(&[0xaa, 0xaa]);
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
        let read = reader.ptr(None);
        assert!(read.is_ok(), "{class}: {read:?}");
        assert_eq!(reader.p, end, "{class}");
    }
}

#[test]
fn a_circular_identity_ends_its_tail_before_eight_zero_bytes_and_a_handle_block_version() {
    let mut bytes = declaration("moCirPatternSurfIdRep_c");
    bytes.extend([0; 2]);
    bytes.extend(declaration("moFR_c"));
    bytes.extend([0; 10]);
    bytes.extend([0; 2]);
    bytes.extend(3_u32.to_le_bytes());
    let end = bytes.len();
    bytes.extend([0; 8]);
    bytes.extend(4400_u32.to_le_bytes());
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    let Ptr::Obj { value, .. } = reader.ptr(None).expect("identity") else {
        panic!("object");
    };
    assert_eq!(value.get("tail"), &V::List(vec![V::Int(3)]));
    assert_eq!(reader.p, end);
}

/// Reads the identity at the start of `bytes`; returns its value and where it ended.
fn read_identity(bytes: &[u8]) -> (V, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(13000));
    let Ptr::Obj { value, .. } = reader.ptr(None).expect("identity") else {
        panic!("object");
    };
    (value, reader.p)
}

#[test]
fn a_copy_identity_writes_one_word_whatever_follows_it() {
    let copy = wrapping_identity("moCopySurfIdRep_c", &[1]);
    for after in [
        &[0; 16][..],
        &[2, 0, 0, 0, 0, 0, 0, 0],
        &[1, 0, 0, 0, 0x33, 0, 0, 0],
    ] {
        let bytes = [&copy, after].concat();
        let (value, end) = read_identity(&bytes);
        assert_eq!(value.get("tail"), &V::List(vec![V::Int(1)]));
        assert_eq!(end, copy.len(), "{after:?}");
    }
}

#[test]
fn a_draft_identity_writes_one_word() {
    let mut bytes = declaration("moDraftSurfIdRep_c");
    bytes.extend([0; 2]);
    bytes.extend(declaration("moFR_c"));
    bytes.extend([0; 2 + 8]);
    bytes.extend(3_u32.to_le_bytes());
    let end = bytes.len();
    bytes.extend([0xaa; 4]);
    assert_eq!(read_identity(&bytes).1, end);
}

#[test]
fn a_macro_identity_word_does_not_count_the_words_before_a_hop() {
    // The word 11 stands before two words and a hop; eleven words on, another hop stands.
    let hop = {
        let mut bytes = declaration("moMacroFeatSurfIdRep_c");
        bytes.extend([0; 2]);
        bytes.extend(declaration("moFR_c"));
        bytes.extend([0; 2 + 8]);
        bytes
    };
    let mut bytes = hop.clone();
    for word in [11_u32, 0, 1] {
        bytes.extend(word.to_le_bytes());
    }
    let end = bytes.len();
    // Tags of the two classes: a hop of 24 bytes, then 12 bytes and a second one.
    let tagged = [0x00, 0x80, 0, 0, 0x02, 0x80, 0, 0];
    for _ in 0..3 {
        bytes.extend(tagged);
        bytes.extend([0; 8]);
        bytes.extend([3, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
        bytes.extend([0; 8]);
    }
    assert_eq!(read_identity(&bytes).1, end);
}

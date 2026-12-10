use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::super::sketchextref;
use crate::carchive::reader::{Ptr, Reader, Res, V};
use crate::test_support::sketch_records::named_edge_reference;

fn try_read(bytes: &[u8], version: u32, class: &str) -> (Res<V>, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([(1, class.into()), (2, "moUnitComponent_c".into())]);
    let mut reader = Reader::new(&ctx, bytes, 0, known, 10, Some(version));
    let value = sketchextref(&mut reader);
    (value, reader.p)
}

fn read(bytes: &[u8], version: u32) -> (V, usize) {
    let (value, end) = try_read(bytes, version, "moCompEdge_c");
    (value.expect("reference"), end)
}

#[test]
fn a_zero_version_named_edge_tail_ends_after_its_name() {
    for (version, short) in [(9000, true), (11000, false)] {
        let (bytes, _) = named_edge_reference(version, short, 0);
        let (value, end) = read(&bytes, version);
        assert_eq!(end, bytes.len());
        let tail = &value.as_list().expect("reference and tail")[1];
        assert_eq!(tail, &V::List(vec![V::None, V::Str("e".into())]));
    }
}

#[test]
fn a_nonzero_version_named_edge_tail_keeps_its_name_and_boundary() {
    for (version, short) in [(9000, true), (11000, false)] {
        let (bytes, _) = named_edge_reference(version, short, 4400);
        assert_eq!(read(&bytes, version).1, bytes.len());
    }
}

#[test]
fn a_zero_version_tail_requires_the_reserved_bytes_and_name_marker() {
    for offset in [20, 24, 28, 36, 53, 54] {
        let (mut bytes, component_end) = named_edge_reference(9000, true, 0);
        let block = component_end + 54 + 8;
        bytes[block + offset] ^= 1;
        assert_eq!(read(&bytes, 9000).1, component_end, "offset {offset}");
    }
}

#[test]
fn a_short_zero_version_tail_does_not_select_the_later_prefix() {
    let (bytes, component_end) = named_edge_reference(11000, true, 0);
    assert_eq!(read(&bytes, 11000).1, component_end);
}

#[test]
fn a_truncated_name_stops_the_selected_tail() {
    let (mut bytes, _) = named_edge_reference(9000, true, 0);
    bytes.pop();
    assert!(try_read(&bytes, 9000, "moCompEdge_c").0.is_err());
}

#[test]
fn a_zero_version_tail_is_selected_only_for_an_edge_component() {
    let (bytes, component_end) = named_edge_reference(9000, true, 0);
    let (value, end) = try_read(&bytes, 9000, "moCompVertex_c");
    assert!(value.is_ok());
    assert_eq!(end, component_end);
}

#[test]
fn an_intersection_pointer_is_followed_by_the_entity_name() {
    let mut bytes = 1_u32.to_le_bytes().to_vec();
    bytes.extend([0; 4]);
    bytes.extend([0; 20]);
    bytes.extend(super::super::M12345);
    bytes.extend([0; 4]);
    bytes.extend(10000_u32.to_le_bytes());
    bytes.extend([0; 18]);
    let class = b"moSkIntersectInfo_c";
    bytes.extend([0xff, 0xff, 1, 0]);
    bytes.extend(u16::try_from(class.len()).unwrap().to_le_bytes());
    bytes.extend(class);
    bytes.extend([0; 20]);
    bytes.extend(super::cstring("e"));
    let end = bytes.len();
    bytes.extend([0x55, 0x55]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 10, Some(10000));
    let value = super::super::cseh_tail(&mut reader, false).unwrap();
    let V::List(entries) = value else {
        panic!("handle tail")
    };
    assert_eq!(entries[1], V::Str("e".into()));
    assert!(
        matches!(&entries[0], V::Ptr(pointer) if matches!(&**pointer,
        Ptr::Obj { class, value: V::Bytes(bytes) } if &**class == "moSkIntersectInfo_c" && bytes == &[0; 20]))
    );
    assert_eq!(reader.p, end);
}

#[test]
fn another_pointer_does_not_claim_a_direct_string_as_its_entity_name() {
    let bytes = super::cstring("e");
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 10, None);
    let preceding = Ptr::Obj {
        class: "moPointBackedUpData_c".into(),
        value: V::None,
    };
    assert_eq!(
        super::super::entname(&mut reader, &preceding).unwrap(),
        V::None
    );
    assert_eq!(reader.p, 0);
}

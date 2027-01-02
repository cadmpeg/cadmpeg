//! A run of zero bytes ends where the next field starts, also where that field's first bytes
//! are zero.

use super::super::extref::{face_box_at, silhouette_vertex_name};
use super::super::{
    cseh_tail, group_curve_end, line_behind, meshvertex, pgmprofile, sketchextref, support,
    synch_group_box_end, tempaxis, versioned_name_at,
};
use crate::carchive::reader::{Stop, V};
use crate::test_support::carchive::read_with_classes;
use cadmpeg_test_support::bytes::push_fields;
use std::collections::HashMap;
use std::sync::Arc;

fn field_bytes(fields: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_fields(&mut bytes, fields);
    bytes
}

const HANDLE_RUN: &str = "i32:-12345 i32:-12345 i32:-12345 00*4 u32:14000";

/// The class of the point has a map index whose low byte is zero, or not.
#[test]
fn a_mesh_vertex_holds_its_point_whatever_its_class_index() {
    for index in [0x101_u16, 0x100] {
        let mut bytes = field_bytes(&format!("01 80 02 00 00 00 00*39 00*16 {HANDLE_RUN} 00*12"));
        bytes.extend((0x8000 | index).to_le_bytes());
        push_fields(&mut bytes, "f64:1 f64:2 f64:3 00*4 ff fe ff 01 61 00");
        let classes = HashMap::from([
            (1, Arc::from("moUnitComponent_c")),
            (u32::from(index), "moPointBackedUpData_c".into()),
        ]);
        let point = read_with_classes(&bytes, classes, 0x200, Some(10_000), |reader| {
            let vertex = meshvertex(reader).expect("the vertex");
            assert_eq!(reader.p, bytes.len());
            vertex.get("name").as_str().map(str::to_owned)
        });
        assert_eq!(point.as_deref(), Some("a"));
    }
}

/// The count `256` starts with a zero byte.
#[test]
fn an_offset_profile_can_name_256_loops() {
    for count in [1_u32, 256] {
        let mut bytes = field_bytes("u16:0 u16:0x245 f64:0.25 00*8");
        bytes.extend(count.to_le_bytes());
        for loop_id in 0..count {
            bytes.extend((7 + loop_id).to_le_bytes());
        }
        push_fields(&mut bytes, "u32:1 00*4 f64:0.5");
        bytes.extend([0; 48]);
        push_fields(&mut bytes, "u16:2 05 00");
        let next = read_with_classes(&bytes, HashMap::new(), 9, None, |reader| {
            reader.objs.insert(5, "sgPGMProfileData_c".into());
            let profile = pgmprofile(reader).expect("the profile");
            assert_eq!(reader.p, bytes.len());
            !matches!(profile.get("next"), V::None)
        });
        assert!(next);
    }
}

/// The low bytes of the f64 `0.5` are zero.
#[test]
fn the_values_after_a_group_box_can_have_zero_low_bytes() {
    let head = "f64:1 00 ff*8 00*6 u32:1 ff*4 00 00 f64:0.1 f64:0.1 f64:0.1 f64:0.1";
    for value in ["0.3", "0.5"] {
        let bytes = field_bytes(&format!(
            "{HANDLE_RUN} 00*12 ff*4 00*8 {head} 00*24 f64:{value} f64:{value} 01 80 00*8"
        ));
        let classes = HashMap::from([(1, "suObList".into())]);
        read_with_classes(&bytes, classes, 2, None, |reader| {
            assert_eq!(synch_group_box_end(reader, 0), Some(bytes.len() - 10));
        });
    }
}

#[test]
fn the_end_points_of_a_group_curve_can_have_zero_low_bytes() {
    for value in ["0.3", "0.5"] {
        let points = vec![format!("f64:{value}"); 6].join(" ");
        let bytes = field_bytes(&format!(
            "00*16 f64:1 00 ff*8 ff*4 00 00 f64:0 f64:1 f64:-1 f64:-1 00*20 {points} u32:2 01 80 00*8"
        ));
        let classes = HashMap::from([(1, "suObList".into())]);
        read_with_classes(&bytes, classes, 2, None, |reader| {
            let next = group_curve_end(reader, 0).map(|end| end.next);
            assert_eq!(next, Some(bytes.len() - 10));
        });
    }
}

/// The f64 `-1` before the next object, and that object, are no end points.
#[test]
fn a_group_curve_without_end_points_takes_no_object_for_them() {
    let head = "00*16 f64:1 00 ff*8 ff*4 00 00 f64:-1 f64:-1 f64:-1 f64:-1";
    let object = "01 80 07 00 02 00 00*14 02 00*40 u32:2 00*40";
    let bytes = field_bytes(&format!("{head} 00*64 f64:-1 {object}"));
    let classes = HashMap::from([(1, "moGeneralCurveRef_w".into())]);
    read_with_classes(&bytes, classes, 9, None, |reader| {
        reader.objs.insert(7, "moCompEntGroup_c".into());
        assert!(group_curve_end(reader, 0).is_none());
    });
}

/// `docs/formats/sldprt.md` §2.3: the version of the handle block stands after the context
/// component, whose rule can take it.
#[test]
fn a_name_after_a_context_component_follows_the_version_of_its_handle() {
    let bytes = field_bytes("00*4 u32:6000 00*12 ff*4 00*10 ff fe ff 00");
    read_with_classes(&bytes, HashMap::new(), 9, None, |reader| {
        for end in [4, 8] {
            assert_eq!(versioned_name_at(reader, end), Some(bytes.len() - 4));
        }
        assert_eq!(versioned_name_at(reader, 0), None);
    });
}

/// The count of a reference's zero bytes stops where the stream ends.
#[test]
fn a_reference_whose_zero_bytes_end_the_stream_is_read() {
    let bytes = field_bytes("05 00 00*8");
    read_with_classes(&bytes, HashMap::new(), 9, None, |reader| {
        reader.objs.insert(5, "moCompEdge_c".into());
        reader.open.push(("moEndPointRef_w".into(), 0));
        let entry = sketchextref(reader).expect("the reference");
        assert!(matches!(entry, V::Ptr(_)));
        assert_eq!(reader.p, 2);
    });
}

/// The count `256` starts with a zero byte.
#[test]
fn an_offset_profile_with_bodies_can_name_256_loops() {
    for count in [1_u32, 256] {
        let mut bytes = field_bytes("u16:0 u16:0x245 f64:0.25 00*8");
        bytes.extend(count.to_le_bytes());
        for loop_id in 0..count {
            bytes.extend((7 + loop_id).to_le_bytes());
        }
        push_fields(&mut bytes, "u32:1 u32:1 01 80 00*24");
        let classes = HashMap::from([(1, "moPointBackedUpData_c".into())]);
        read_with_classes(&bytes, classes, 9, None, |reader| {
            pgmprofile(reader).expect("the profile");
            assert_eq!(reader.p, bytes.len());
        });
    }
}

/// Where the end point reference ends whose edge stands `zeros` bytes before the handle block
/// `block`, counted from the end of the bytes.
fn bytes_after_end_point(zeros: usize, block: &str) -> usize {
    let bytes = field_bytes(&format!("01 80 05 00 00*{zeros} {block}"));
    let classes = HashMap::from([(1, "moEndPointRef_w".into())]);
    read_with_classes(&bytes, classes, 9, Some(9000), |reader| {
        reader.objs.insert(5, "moCompEdge_c".into());
        reader.ptr(None).expect("the reference");
        bytes.len() - reader.p
    })
}

/// The point stands after two i32 `-12345`, u32 `0`, the version and eight zero bytes; the
/// extrusion's block follows the fraction.
#[test]
fn an_end_point_with_two_sentinels_holds_its_point() {
    let point = "f64:0 f64:0.25 f64:-0.5";
    let handle = "u32:1 00*4 u32:1193 00*12 i32:-12345 i32:-12345 00*4 u32:9000 00*8";
    let anchor = "01 00 00 01 00 00";
    for zeros in [58, 62] {
        for fraction in [0, 1] {
            let block = format!("{handle} {point} f64:{fraction} 00*4 {anchor}");
            assert_eq!(bytes_after_end_point(zeros, &block), 6);
        }
    }
    for refused in [
        format!("{handle} {point} f64:2 00*4 {anchor}"),
        format!("{handle} {point} f64:0 00*4 02 00 00 01 00 00"),
    ] {
        let len = field_bytes(&refused).len();
        assert_eq!(bytes_after_end_point(58, &refused), 58 + len, "{refused}");
    }
}

/// The point of a plane's reference stands after eight zero bytes, and its first coordinates are
/// zero.
#[test]
fn a_plane_reference_holds_its_point_after_two_sentinels() {
    let block = "00*2 00*2 00*10 u32:7 00*6 i32:-12345 i32:-12345 00*4 u32:9000 00*8";
    let left = |point: &str, by_reference: bool| {
        let bytes = field_bytes(&format!("{block} {point} 01 80 11*8"));
        let classes = HashMap::from([(1, "moLineRef_w".into())]);
        read_with_classes(&bytes, classes, 2, Some(9000), |reader| {
            reader.st.sk.set_byref(by_reference);
            let read = cseh_tail(reader, true).expect("the handle block");
            let V::List(items) = read else {
                panic!("the block and its point")
            };
            (bytes.len() - reader.p, items[1] != V::None)
        })
    };
    assert_eq!(left("f64:0 f64:0 f64:-0.25", true), (10, true));
    assert_eq!(left("f64:0 f64:0.5 f64:-0.25", true), (10, true));
    // Twelve more zero bytes, then the plane's tail.
    assert_eq!(left("00*12 00*4 u32:1 00*4", true), (22, false));
    // No plane reads its references.
    assert_eq!(left("f64:0 f64:0 f64:-0.25", false), (22, false));
}

/// The next feature opens with its tag and the tag of its name.
#[test]
fn a_face_box_has_no_third_word_where_the_next_object_stands() {
    let boxed = |tail: &str| {
        let bytes = field_bytes(&format!(
            "f64:-1 f64:1 f64:1 f64:-1 00*4 u32:9 u32:7 {tail} 11*8"
        ));
        let classes = HashMap::from([(1, "moSketch_c".into()), (2, "moNodeName_c".into())]);
        read_with_classes(&bytes, classes, 3, Some(9000), |reader| {
            face_box_at(reader, 0)
        })
    };
    assert!(boxed("01 80"));
    assert!(boxed("00*2 01 80"));
    assert!(boxed("00*2 u32:5 01 80"));
    assert!(!boxed("00*4 01 80 02 80"));
    assert!(!boxed("00*8 01 80"));
}

/// The tail of an extrusion's ends starts with the bytes that can end a sketch point.
#[test]
fn a_sketch_point_leaves_the_offset_of_an_end_to_the_end() {
    let left = |offset: &str, next: &str| {
        let bytes = field_bytes(&format!(
            "00*2 00*2 00*20 {HANDLE_RUN} 00*12 ff*4 f64:0.5 f64:0.25 f64:0.125 \
             01 00 00 {offset} 00*48 u32:1 00*8 {next} 11*8"
        ));
        let classes = HashMap::from([(1, "moFromEndSpec_c".into()), (2, "moSketch_c".into())]);
        read_with_classes(&bytes, classes, 3, Some(14_000), |reader| {
            let read = cseh_tail(reader, true).ok()?;
            let V::List(items) = read else {
                return None;
            };
            matches!(items[1], V::List(_)).then_some(bytes.len() - reader.p)
        })
    };
    assert_eq!(left("f64:0.75", "01 80"), Some(71 + 10));
    assert_eq!(left("f64:0", "01 80"), Some(68 + 10));
    assert_eq!(left("f64:0.75", "02 80"), None);
}

/// A reference to a sketch line reads four bytes of the line's range.
#[test]
fn a_line_is_read_from_the_handle_block_behind_the_reader() {
    let bytes = field_bytes(&format!(
        "{HANDLE_RUN} 00*12 ff*4 f64:0 f64:0.5 f64:1 f64:2 f64:3 f64:0 f64:1 f64:0"
    ));
    read_with_classes(&bytes, HashMap::new(), 2, Some(14_000), |reader| {
        reader.p = 40;
        assert_eq!(line_behind(reader), Some(([0.0, 1.0, 0.0], bytes.len())));
        for at in [36, 44] {
            reader.p = at;
            assert_eq!(line_behind(reader), None);
        }
    });
}

/// The face reference took the first four zero bytes of the handle block.
#[test]
fn a_face_support_starts_at_the_first_zero_byte_of_its_block() {
    let bytes = field_bytes(
        "00*10 u32:9 00*4 ff*4 00*4 i32:-12345 i32:-12345 00*4 u32:7000 \
         f64:-1 f64:1 f64:1 f64:-1 00*4 11*8",
    );
    for start in [0, 4] {
        read_with_classes(&bytes, HashMap::new(), 2, Some(7000), |reader| {
            reader.p = start;
            support(reader, 1).expect("the support");
            assert_eq!(bytes.len() - reader.p, 8);
        });
    }
    read_with_classes(&bytes, HashMap::new(), 2, Some(7000), |reader| {
        reader.p = 3;
        assert!(matches!(support(reader, 1), Err(Stop::Bad(_))));
    });
}

#[test]
fn a_silhouette_vertex_can_have_a_name_and_no_point() {
    let name = |fields: &str| {
        let bytes = field_bytes(fields);
        read_with_classes(&bytes, HashMap::new(), 2, Some(8000), |reader| {
            silhouette_vertex_name(reader, 0)
        })
    };
    assert_eq!(name("u32:8000 00*10 ff fe ff 01 61 00"), Some(14));
    // Twelve zero bytes and i32 `-1` before a point, and another count of zero bytes.
    assert_eq!(name("u32:8000 00*12 ff*4 00*2 01 80"), None);
    assert_eq!(name("u32:8000 00*8 ff fe ff 01 61 00"), None);
}

/// A word can stand among the twelve zero bytes before a run of two i32 `-12345`.
#[test]
fn a_temporary_axis_holds_a_word_before_its_handle_run() {
    let read = |lead: &str| {
        let bytes = field_bytes(&format!(
            "00*2 00 00 01 00 00*2 00*4 u32:9 {lead} i32:-12345 i32:-12345 00*4 u32:5000 00*8 \
             f64:0.5 f64:0 f64:0.25 f64:0 f64:0 f64:0 f64:1 00*7 ff fe ff 01 61 00"
        ));
        read_with_classes(&bytes, HashMap::new(), 2, Some(5000), |reader| {
            tempaxis(reader).map(|_| bytes.len() - reader.p)
        })
    };
    assert_eq!(read("00*12"), Ok(0));
    assert_eq!(read("00*4 u32:1 00*4"), Ok(0));
    assert!(matches!(read("u32:1 u32:1 00*4"), Err(Stop::Bad(_))));
}

/// The block of a named sketch point can write ten zero bytes after its version word below
/// `swVersion` 9000, in place of eighteen.
#[test]
fn an_early_named_handle_block_holds_its_name_sooner() {
    let name = |version: u32, word: u32, zeros: usize| {
        let bytes = field_bytes(&format!(
            "00*2 00*2 00*4 u32:101 00*4 u32:2400 00*4 i32:-12345 i32:-12345 00*4 u32:{word} \
             00*{zeros} ff fe ff 02 61 00 62 00 11*8"
        ));
        read_with_classes(&bytes, HashMap::new(), 2, Some(version), |reader| {
            let Ok(V::List(items)) = cseh_tail(reader, true) else {
                return None;
            };
            let V::Str(name) = &items[1] else { return None };
            Some((name.clone(), bytes.len() - reader.p))
        })
    };
    let read = Some(("ab".into(), 8));
    assert_eq!(name(2400, 0, 10), read);
    assert_eq!(name(8000, 8000, 10), read);
    assert_eq!(name(2400, 0, 18), read);
    assert_eq!(name(12_000, 12_000, 18), read);
    // Behind a version word of zero, the short block belongs to the early versions, and it has no
    // other count of zero bytes.
    assert_eq!(name(12_000, 0, 10), None);
    assert_eq!(name(2400, 0, 9), None);
    assert_eq!(name(2400, 0, 11), None);
}

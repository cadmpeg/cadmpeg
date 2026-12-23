//! The end specification: the depth display object and the second direction's block after a
//! through end, and the tails of an up-to-surface end.

use super::{end_target, endspec, held_point, keep_start};
use crate::carchive::reader::{
    ForeignEntity, Reader, Stop, Trace, WalkedEndTarget, WalkedFaceHop, WalkedFaceReference,
    WalkedStart, V,
};
use crate::carchive::rules::feature::is76;
use crate::test_support::carchive::{declaration, face_support_9000};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// Reads `bytes` as a `moEndSpec_c` body of a file of `version`, with `moDisplayDistanceDim_c` at
/// class index 1; returns whether it read and where the reader stands.
fn read_endspec(bytes: &[u8], version: u32) -> (Result<(), Stop>, usize) {
    let (result, at, _) = read_endspec_and_object(bytes, version);
    (result, at)
}

/// [`read_endspec`], then the object after the body, read inside an extrusion; also returns where
/// the reader stands after that object.
fn read_endspec_and_object(bytes: &[u8], version: u32) -> (Result<(), Stop>, usize, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([(1, Arc::<str>::from("moDisplayDistanceDim_c"))]);
    let mut reader = Reader::new(&ctx, bytes, 0, known, 2, Some(version));
    let result = endspec(&mut reader).map(|_| ());
    let at = reader.p;
    reader.depth = 1;
    let after = if reader.ptr(None).is_ok() {
        reader.p
    } else {
        at
    };
    (result, at, after)
}

/// The sixteen bytes, the end type and its value.
fn head(typ: u32) -> Vec<u8> {
    let mut bytes = vec![0, 0, 1, 0];
    bytes.extend([0; 12]);
    bytes.extend(typ.to_le_bytes());
    bytes.extend([0; 4]);
    bytes
}

#[test]
fn a_through_end_stops_at_its_depth_display_object() {
    for typ in [1, 2] {
        let mut bytes = head(typ);
        let end = bytes.len();
        bytes.extend(0x8001_u16.to_le_bytes());
        bytes.extend([0; 8]);
        assert_eq!(read_endspec(&bytes, 9000), (Ok(()), end), "type {typ}");
        let mut bytes = head(typ);
        let end = bytes.len();
        bytes.extend(declaration("moDisplayDistanceDim_c"));
        assert_eq!(read_endspec(&bytes, 15000), (Ok(()), end), "type {typ}");
    }
}

#[test]
fn a_through_end_without_a_display_object_writes_two_bytes() {
    let mut bytes = head(1);
    let end = bytes.len() + 2;
    bytes.extend([0, 0]);
    bytes.extend(0x8001_u16.to_le_bytes());
    assert_eq!(read_endspec(&bytes, 9000), (Ok(()), end));
}

/// A 76-byte extrusion block: `00 00 01 00`, `00 01 00 00`, zero bytes, u32 `1` and eight zero
/// bytes.
fn block76() -> Vec<u8> {
    let mut bytes = vec![0, 0, 1, 0, 0, 1, 0, 0];
    bytes.resize(64, 0);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0; 8]);
    bytes
}

/// A `moDisplayDistanceDim_c` object of a file of `version`, by its class index 1: its head, an
/// empty identifier list, the gap, an empty string, 132 bytes and two null pointers.
fn distance_display(version: u32) -> Vec<u8> {
    let mut bytes = 0x8001_u16.to_le_bytes().to_vec();
    bytes.extend([0; 151]);
    bytes.extend(0_u32.to_le_bytes());
    let gap = match version {
        ..11000 => 105,
        11000..14000 => 109,
        _ => 261,
    };
    bytes.resize(bytes.len() + gap, 0);
    bytes.extend([0xff, 0xfe, 0xff, 0]);
    bytes.resize(bytes.len() + 132 + 4, 0);
    bytes
}

#[test]
fn a_second_direction_through_end_writes_its_block_after_the_two_bytes() {
    for typ in [1, 2] {
        let mut bytes = head(typ);
        let end = bytes.len() + 2 + 76;
        bytes.extend([0, 0]);
        bytes.extend(block76());
        bytes.extend(block76());
        assert_eq!(read_endspec(&bytes, 9000), (Ok(()), end), "type {typ}");
        assert!(is76_at(&bytes, end));
    }
}

#[test]
fn a_through_end_leaves_its_depth_display_and_the_blocks_after_it_to_the_extrusion() {
    for (typ, version) in [(1, 9000), (2, 9000), (1, 15000)] {
        let mut bytes = head(typ);
        let display = bytes.len();
        bytes.extend(distance_display(version));
        let blocks = bytes.len();
        bytes.extend(block76());
        bytes.extend(block76());
        assert_eq!(
            read_endspec_and_object(&bytes, version),
            (Ok(()), display, blocks),
            "type {typ}, {version}"
        );
        assert!(is76_at(&bytes, blocks) && is76_at(&bytes, blocks + 76));
    }
}

/// Whether a 76-byte extrusion block stands at `at` of `bytes`.
fn is76_at(bytes: &[u8], at: usize) -> bool {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(9000));
    is76(&reader, at)
}

/// An up-to-surface end with `faces` face references (back-references with their support).
fn surface_faces(faces: u16) -> Vec<u8> {
    let mut bytes = head(4);
    bytes.extend([0, 0, 0, 0, 1]);
    bytes.extend(faces.to_le_bytes());
    for _ in 0..faces {
        bytes.extend(5_u16.to_le_bytes());
        bytes.extend(face_support_9000());
    }
    bytes
}

/// [`surface_faces`], then the short tail with `trailing` zero bytes after its flag word `flag`,
/// then a `moFromEndSpec_c` declaration; returns the bytes, the offset of the tail and the offset
/// of the declaration.
fn surface_end(faces: u16, flag: u32, trailing: usize) -> (Vec<u8>, usize, usize) {
    let mut bytes = surface_faces(faces);
    let tail = bytes.len();
    bytes.extend(0xa0_u32.to_le_bytes());
    bytes.extend(0x2b_u32.to_le_bytes());
    bytes.extend([1, 0, 0]);
    bytes.extend(0.0438_f64.to_le_bytes());
    bytes.extend([0; 48]);
    bytes.extend(flag.to_le_bytes());
    bytes.extend(vec![0; trailing]);
    let end = bytes.len();
    bytes.extend(declaration("moFromEndSpec_c"));
    bytes.extend([0; 32]);
    (bytes, tail, end)
}

/// The bytes an up-to-surface end of a later file writes before the extrusion's block.
const SURFACE_TAIL: usize = 3;

#[test]
fn a_9000_up_to_surface_end_reads_its_short_tail_to_the_from_end_specification() {
    for faces in [0, 1, 2] {
        for flag in [0, 1] {
            let (bytes, _, end) = surface_end(faces, flag, 4);
            assert_eq!(
                read_endspec(&bytes, 9000),
                (Ok(()), end),
                "{faces} faces, flag {flag}"
            );
        }
    }
}

#[test]
fn a_9000_short_tail_that_leaves_no_block_or_object_is_refused() {
    for (flag, trailing) in [(2, 4), (1, 3), (1, 5), (2, 8), (0, 8), (1, 8)] {
        let (bytes, _, _) = surface_end(1, flag, trailing);
        let (result, _) = read_endspec(&bytes, 9000);
        assert!(
            matches!(result, Err(Stop::Bad(_))),
            "{flag} {trailing}: {result:?}"
        );
    }
}

#[test]
fn a_9000_end_reads_three_bytes_before_a_76_byte_block() {
    for faces in [0, 1, 2] {
        let mut bytes = surface_faces(faces);
        let block = bytes.len() + SURFACE_TAIL;
        bytes.extend([0; SURFACE_TAIL]);
        bytes.extend(block76());
        bytes.extend(declaration("moFromEndSpec_c"));
        bytes.extend([0; 32]);
        assert_eq!(read_endspec(&bytes, 9000), (Ok(()), block), "{faces} faces");
        assert!(is76_at(&bytes, block));
    }
}

#[test]
fn a_later_up_to_surface_end_does_not_take_the_short_tail() {
    let (bytes, tail, _) = surface_end(0, 1, 4);
    assert_eq!(read_endspec(&bytes, 10000), (Ok(()), tail + SURFACE_TAIL));
}

#[test]
fn a_surface_target_ends_at_the_display_objects_or_the_from_end_specification() {
    let read = |bytes: &[u8]| {
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(13000));
        super::surface_target_end(&reader)
    };
    let words = [&[0_u8; 20][..], &[1, 0, 0, 0], &[0; 30]].concat();
    let display = declaration("moDisplayDistanceDim_c");
    let from = declaration("moFromEndSpec_c");
    let offset = [&words[..], &from, &5_u32.to_le_bytes(), &display].concat();
    assert_eq!(read(&offset), Some(words.len()));
    let direct = [&words[..], &display].concat();
    assert_eq!(read(&direct), Some(words.len()));
    let mut marked = direct;
    marked[30] = 0xff;
    assert_eq!(read(&marked), None);
}

/// The target of an up-to-surface end that holds one face reference, after the object of a
/// direction, where `component` is the component of the target's entity.
fn face_target(component: &str, faces: usize) -> Option<WalkedEndTarget> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &[], 0, HashMap::new(), 2, None);
    read_face(&mut reader, component, faces);
    let value = V::List(vec![V::from("up-to-surface"), V::from(1_u16)]);
    end_target(&reader, [0; 3], &value)
}

/// Gives `reader` the objects of [`face_target`], as read.
fn read_face(reader: &mut Reader<'_>, component: &str, faces: usize) {
    reader.p = 1000;
    for (at, class) in [
        (4, "moContextChainComponent_c"),
        (10, "moSingleFaceRef_w"),
        (12, "moCompFace_c"),
        (14, component),
    ] {
        reader.trace.push(Trace {
            class: class.into(),
            body: at + 2,
            at,
        });
    }
    for index in 0..faces {
        let start = 20 + 100 * index;
        reader.face_refs.push(WalkedFaceReference {
            start,
            end: start + 80,
            marker: start + 22,
            hops: vec![WalkedFaceHop {
                class: "moEndFace3IntSurfIdRep_c".into(),
                fid: 5,
                ts: 7,
                own: vec![0; 12],
                wraps: None,
            }],
        });
    }
}

/// A start of type 1 keeps the one face it names; another type, and a start with more than one
/// face, keep none.
#[test]
fn a_start_of_type_1_keeps_its_one_face() {
    for (kind, faces, kept) in [
        (1_u32, 1, true),
        (1, 2, false),
        (2, 1, false),
        (0, 1, false),
    ] {
        let bytes = kind.to_le_bytes();
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 2, None);
        read_face(&mut reader, "moUnitComponent_c", faces);
        keep_start(&mut reader, 0, [0; 3]).expect("a type word");
        let target = WalkedEndTarget::Face {
            marker: 42,
            list: Some(vec![81, 5, 7, 0, 0, 0, 0]),
            foreign: None,
        };
        let start = WalkedStart {
            kind_at: 0,
            end: 1000,
            target,
        };
        assert_eq!(
            reader.starts,
            kept.then_some(start).into_iter().collect::<Vec<_>>(),
            "type {kind}, {faces} faces"
        );
    }
}

#[test]
fn an_up_to_surface_end_targets_its_one_face_of_this_or_another_part() {
    let list = Some(vec![81, 5, 7, 0, 0, 0, 0]);
    for (component, foreign) in [
        ("moUnitComponent_c", None),
        ("moContextChainComponent_c", Some(ForeignEntity::default())),
    ] {
        assert_eq!(
            face_target(component, 1),
            Some(WalkedEndTarget::Face {
                marker: 42,
                list: list.clone(),
                foreign,
            })
        );
    }
    assert_eq!(face_target("moUnitComponent_c", 0), None);
    assert_eq!(face_target("moUnitComponent_c", 2), None);
}

/// The three f64 after the handle block of a point reference's sketch entity are its point. A
/// block whose tail holds another word gives none.
#[test]
fn a_point_reference_holds_its_point_after_the_handle_block() {
    let block = |closing: [u8; 4]| {
        let mut bytes = vec![7; 5];
        bytes.extend((-12_345_i32).to_le_bytes().repeat(3));
        bytes.extend([0; 4]);
        bytes.extend(10_000_u32.to_le_bytes());
        bytes.extend([0; 12]);
        bytes.extend(closing);
        for value in [0.0_f64, 0.0095, -0.0005] {
            bytes.extend(value.to_le_bytes());
        }
        bytes
    };
    for (closing, point) in [
        ([0xff; 4], Some([0.0, 0.0095, -0.0005])),
        ([0, 0, 0, 1], None),
    ] {
        let bytes = block(closing);
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 2, None);
        assert_eq!(held_point(&reader, 0..bytes.len()), point);
        assert_eq!(held_point(&reader, 0..bytes.len() - 1), None);
    }
}

use super::name_and_id;
use crate::carchive::reader::{Reader, Stop};
use crate::carchive::rules::feature::hem;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// The map index of the class of the hem's first child, a class whose rule reads three f64 values.
const CHILD_CLASS: u16 = 2;

/// The map index of the class of an object that follows the hem.
const NEXT_CLASS: u16 = 3;

/// The map index that no class holds.
const UNKNOWN_CLASS: u16 = 0x30;

/// The map count at which a read starts.
const FIRST_INDEX: u32 = 0x40;

/// The bytes of the hem's fields that follow its first child.
const FIELDS_LEN: usize = 359;

/// The bytes of three f64 values.
const CHILD_BODY_LEN: usize = 24;

/// The bytes that the object after the hem carries after its name and identifier.
const NEXT_BODY_LEN: usize = 20;

/// The bytes that lie beyond the window in which the next named object is looked for.
const BEYOND_WINDOW: usize = 600;

/// The class map: a node name, the class of the first child and the class of the next object.
fn known() -> HashMap<u32, Arc<str>> {
    HashMap::from([
        (1, Arc::from("moNodeName_c")),
        (u32::from(CHILD_CLASS), Arc::from("moAbsolutePoint_c")),
        (u32::from(NEXT_CLASS), Arc::from("Other_c")),
    ])
}

/// The named-object header of a hem and the head of its block: u32 `0`, u16 `0` and the child count `count`.
fn head(count: u16) -> Vec<u8> {
    let mut bytes = vec![0x01, 0x80, 0xff, 0xfe, 0xff, 0x01, b'A', 0x00];
    bytes.extend([0; 4]);
    bytes.extend([0; 2]);
    bytes.extend([0, 0x40]);
    bytes.extend(77_u32.to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0; 4]);
    bytes.extend([0; 2]);
    bytes.extend(count.to_le_bytes());
    bytes
}

/// A hem: the head with a child count of `count`, the first child, `fields` and a named object. Returns the bytes and
/// the start of the named object.
fn hem_bytes(count: u16, fields: &[u8]) -> (Vec<u8>, usize) {
    let mut bytes = head(count);
    bytes.extend((0x8000 | CHILD_CLASS).to_le_bytes());
    bytes.extend([0; CHILD_BODY_LEN]);
    bytes.extend(fields);
    let next = bytes.len();
    bytes.extend((0x8000 | NEXT_CLASS).to_le_bytes());
    bytes.extend([0x01, 0x80]);
    bytes.extend(name_and_id("B", 93));
    bytes.extend([0x11; NEXT_BODY_LEN]);
    (bytes, next)
}

/// Reads the hem at the start of `bytes` for a file of `version`: the result, the position and the map counter after
/// it.
fn read(bytes: &[u8], version: u32) -> (Result<(), Stop>, usize, u32) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, known(), FIRST_INDEX, Some(version));
    let result = hem(&mut reader);
    (result.map(|_| ()), reader.p, reader.counter)
}

#[test]
fn a_hem_ends_at_the_named_object_after_its_fields() {
    for version in [16000, 17000, 19000] {
        for filler in [0x00, 0x3f, 0x81, 0xff] {
            let (bytes, next) = hem_bytes(2, &[filler; FIELDS_LEN]);
            let (result, end, _) = read(&bytes, version);
            assert_eq!(result, Ok(()), "{version} {filler}");
            assert_eq!(end, next, "{version} {filler}");
        }
    }
}

#[test]
fn the_second_child_of_a_hem_is_not_read_as_a_pointer() {
    // The second child's class tag names no class, and a pointer read there would stop.
    let mut fields = vec![0; FIELDS_LEN];
    fields[..2].copy_from_slice(&(0x8000 | UNKNOWN_CLASS).to_le_bytes());
    let (bytes, next) = hem_bytes(2, &fields);
    let (result, end, _) = read(&bytes, 17000);
    assert_eq!(result, Ok(()));
    assert_eq!(end, next);
}

#[test]
fn the_objects_in_the_fields_of_a_hem_take_map_indices() {
    let (plain, _) = hem_bytes(2, &[0x5a; FIELDS_LEN]);
    let (_, _, without) = read(&plain, 17000);
    let mut fields = vec![0x5a; FIELDS_LEN];
    for at in [0, 120, 300] {
        fields[at..at + 4].copy_from_slice(&[0x03, 0x80, 0x01, 0x00]);
    }
    let (tagged, _) = hem_bytes(2, &fields);
    let (result, _, with) = read(&tagged, 17000);
    assert_eq!(result, Ok(()));
    assert_eq!(with, without + 3);
}

#[test]
fn a_hem_with_no_named_object_after_its_fields_is_refused() {
    let (mut bytes, next) = hem_bytes(2, &[0x5a; FIELDS_LEN]);
    bytes.truncate(next);
    let (result, _, _) = read(&bytes, 17000);
    assert!(matches!(result, Err(Stop::Bad(_))));
    let (far, _) = hem_bytes(2, &[0x5a; FIELDS_LEN + BEYOND_WINDOW]);
    let (result, _, _) = read(&far, 17000);
    assert!(matches!(result, Err(Stop::Bad(_))));
}

#[test]
fn a_hem_whose_first_child_is_refused_is_refused() {
    let mut bytes = head(2);
    bytes.extend((0x8000 | UNKNOWN_CLASS).to_le_bytes());
    bytes.extend([0; FIELDS_LEN + CHILD_BODY_LEN]);
    let (result, _, _) = read(&bytes, 17000);
    assert!(result.is_err());
}

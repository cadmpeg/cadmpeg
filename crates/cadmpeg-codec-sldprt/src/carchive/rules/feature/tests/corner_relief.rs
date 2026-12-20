use super::{declaration, feature_bytes, name_and_id};
use crate::carchive::reader::{Reader, Stop};
use crate::carchive::rules::feature::{corner_relief, feature};
use crate::test_support::carchive::flange_display;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// The map index of the class whose objects a corner relief's tail opens.
pub(super) const OBJECT_CLASS: u16 = 0x21;

/// The map index that no class holds.
pub(super) const UNKNOWN_CLASS: u16 = 0x30;

/// The map count at which a read starts.
pub(super) const FIRST_INDEX: u32 = 0x40;

/// The bytes of a corner relief's tail.
pub(super) const TAIL_LEN: usize = 126;

/// The ranges of the tail that hold zero bytes: offset and length.
pub(super) const ZERO_RANGES: [(usize, usize); 4] = [(0, 14), (18, 16), (38, 16), (76, 50)];

/// The offsets of the u32 `1` values of the tail.
pub(super) const ONE_OFFSETS: [usize; 3] = [34, 54, 68];

/// The class map: a node name, a display class and the class of the tail's object.
pub(super) fn known() -> HashMap<u32, Arc<str>> {
    HashMap::from([
        (1, Arc::from("moNodeName_c")),
        (6, Arc::from("moDisplayRadialDim_c")),
        (u32::from(OBJECT_CLASS), Arc::from("Other_c")),
    ])
}

/// The 126 bytes after a corner relief's feature: `word`, the class tag of an object of `class`, and the object's
/// identifiers.
pub(super) fn tail(word: u32, class: u16, ids: [u32; 3]) -> Vec<u8> {
    let mut bytes = vec![0; 14];
    bytes.extend(word.to_le_bytes());
    bytes.extend([0; 16]);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0; 16]);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend((0x8000 | class).to_le_bytes());
    bytes.extend(ids[0].to_le_bytes());
    bytes.extend(ids[1].to_le_bytes());
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(ids[2].to_le_bytes());
    bytes.extend([0; 50]);
    assert_eq!(bytes.len(), TAIL_LEN);
    bytes
}

/// A named object that opens with a class declaration and has the identifier `id`.
pub(super) fn named_object(id: u32) -> Vec<u8> {
    let mut bytes = declaration("moNextFeature_c");
    bytes.extend([0x01, 0x80]);
    bytes.extend(name_and_id("Next1", id));
    bytes.extend([0x11; 20]);
    bytes
}

/// A corner relief of a file of `version`: the feature, the u32 that ends its block, `tail`, a display object,
/// `between` filler bytes and a named object. Returns the bytes and the start of the named object.
pub(super) fn relief_with_gap(version: u32, tail: &[u8], between: usize) -> (Vec<u8>, usize) {
    let mut bytes = feature_bytes(version);
    bytes.extend([0; 4]);
    bytes.extend(tail);
    bytes.extend(flange_display());
    bytes.extend(vec![0x22; between]);
    let named = bytes.len();
    bytes.extend(named_object(93));
    (bytes, named)
}

/// A corner relief of a file of `version` whose named object follows its display object after 90 filler bytes.
fn relief(version: u32, tail: &[u8]) -> Vec<u8> {
    relief_with_gap(version, tail, 90).0
}

/// Reads the corner relief at the start of `bytes`: the result, the position and the map counter after it.
fn read(bytes: &[u8], version: u32, rule: bool) -> (bool, usize, u32) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, known(), FIRST_INDEX, Some(version));
    reader.depth = 1;
    let result = if rule {
        corner_relief(&mut reader)
    } else {
        feature(&mut reader, "moCornerRelief_c")
    };
    (result.is_ok(), reader.p, reader.counter)
}

/// The refusal that reading `bytes` as a corner relief gives.
fn refusal(bytes: &[u8], version: u32) -> Option<Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, known(), FIRST_INDEX, Some(version));
    reader.depth = 1;
    corner_relief(&mut reader).err()
}

#[test]
fn a_corner_relief_ends_at_the_named_object_after_its_display_objects() {
    for version in [16000, 17000, 19000] {
        for word in [58, 59, 0, 0xffff_ffff] {
            let ids = [583 + word % 7, 0x0024_4AF8 ^ word, 1_851_009 + word % 5];
            for between in [0, 90, 3000, 6000] {
                let (bytes, named) =
                    relief_with_gap(version, &tail(word, OBJECT_CLASS, ids), between);
                let (ok, end, _) = read(&bytes, version, true);
                assert!(ok, "{version} {word} {between}");
                assert_eq!(end, named, "{version} {word} {between}");
            }
        }
    }
}

#[test]
fn a_corner_relief_needs_a_named_object_within_its_window() {
    let tail = tail(58, OBJECT_CLASS, [51, 221_060, 221_060]);
    let (far, _) = relief_with_gap(17000, &tail, 6300);
    assert!(matches!(refusal(&far, 17000), Some(Stop::Bad(_))));
    let (near, _) = relief_with_gap(17000, &tail, 6000);
    assert!(refusal(&near, 17000).is_none());
}

#[test]
fn a_corner_relief_skips_the_named_objects_of_parameters() {
    let tail = tail(58, OBJECT_CLASS, [51, 221_060, 221_060]);
    let mut bytes = feature_bytes(17000);
    bytes.extend([0; 4]);
    bytes.extend(&tail);
    bytes.extend(flange_display());
    bytes.extend([0x22; 30]);
    bytes.extend([0x01, 0x80]);
    bytes.extend(name_and_id("D1", u32::MAX));
    bytes.extend([0x22; 30]);
    let named = bytes.len();
    bytes.extend(named_object(93));
    let (ok, end, _) = read(&bytes, 17000, true);
    assert!(ok);
    assert_eq!(end, named);
}

#[test]
fn the_declarations_between_a_corner_relief_and_its_named_object_take_map_indices() {
    let tail = tail(58, OBJECT_CLASS, [51, 221_060, 221_060]);
    let counter = |extra: &[u8]| {
        let mut bytes = feature_bytes(17000);
        bytes.extend([0; 4]);
        bytes.extend(&tail);
        bytes.extend(flange_display());
        bytes.extend(extra);
        bytes.extend(named_object(93));
        read(&bytes, 17000, true).2
    };
    let plain = counter(&[0x22; 30]);
    let mut declared = declaration("moRelievedEdge_c");
    declared.extend([0x22; 14]);
    assert_eq!(counter(&declared), plain + 2);
    declared.extend(declaration("moRelievedFace_c"));
    assert_eq!(counter(&declared), plain + 4);
}

#[test]
fn the_object_in_a_corner_relief_tail_takes_one_map_index() {
    let bytes = relief(17000, &tail(58, OBJECT_CLASS, [51, 221_060, 221_060]));
    let (_, _, feature_only) = read(&bytes, 17000, false);
    let (ok, _, with_tail) = read(&bytes, 17000, true);
    assert!(ok);
    // The tail's object and the display object read after it take one index each.
    assert_eq!(with_tail, feature_only + 2);
}

#[test]
fn the_ids_of_the_tail_object_are_not_read_as_class_tags() {
    // Identifiers whose low words look like the tags of known classes take no map index.
    let ids = [0x0041, 0x8001_8006, 0x8021_8001];
    let bytes = relief(17000, &tail(58, OBJECT_CLASS, ids));
    let (_, _, feature_only) = read(&bytes, 17000, false);
    let (ok, _, with_tail) = read(&bytes, 17000, true);
    assert!(ok);
    assert_eq!(with_tail, feature_only + 2);
}

#[test]
fn a_corner_relief_tail_with_a_broken_fixed_field_is_refused() {
    let good = tail(58, OBJECT_CLASS, [51, 221_060, 221_060]);
    for (start, length) in ZERO_RANGES {
        for at in [start, start + length - 1] {
            let mut broken = good.clone();
            broken[at] = 1;
            let bytes = relief(17000, &broken);
            assert!(
                matches!(refusal(&bytes, 17000), Some(Stop::Bad(_))),
                "zero at {at}"
            );
        }
    }
    for at in ONE_OFFSETS {
        let mut broken = good.clone();
        broken[at] = 2;
        let bytes = relief(17000, &broken);
        assert!(
            matches!(refusal(&bytes, 17000), Some(Stop::Bad(_))),
            "one at {at}"
        );
    }
}

#[test]
fn a_corner_relief_tail_needs_a_known_class_and_a_small_first_word() {
    let unknown = relief(17000, &tail(58, UNKNOWN_CLASS, [51, 1, 1]));
    assert!(matches!(refusal(&unknown, 17000), Some(Stop::Bad(_))));
    let large = relief(17000, &tail(58, OBJECT_CLASS, [0x1000, 1, 1]));
    assert!(matches!(refusal(&large, 17000), Some(Stop::Bad(_))));
    let small = relief(17000, &tail(58, OBJECT_CLASS, [0x0fff, 1, 1]));
    assert!(refusal(&small, 17000).is_none());
}

#[test]
fn a_corner_relief_tail_needs_a_display_object_after_it() {
    let mut bytes = feature_bytes(17000);
    bytes.extend([0; 4]);
    bytes.extend(tail(58, OBJECT_CLASS, [51, 1, 1]));
    bytes.extend([0x11; 40]);
    assert!(matches!(refusal(&bytes, 17000), Some(Stop::Bad(_))));
    // A display object cut short by the end of the stream.
    let mut bytes = relief(17000, &tail(58, OBJECT_CLASS, [51, 1, 1]));
    bytes.truncate(feature_bytes(17000).len() + 4 + TAIL_LEN + 10);
    assert!(matches!(refusal(&bytes, 17000), Some(Stop::Bad(_))));
}

#[test]
fn a_corner_relief_tail_cut_short_by_the_stream_end_is_refused() {
    let mut bytes = feature_bytes(17000);
    bytes.extend([0; 4]);
    bytes.extend(&tail(58, OBJECT_CLASS, [51, 1, 1])[..60]);
    assert!(refusal(&bytes, 17000).is_some());
}

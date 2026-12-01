use super::feature_bytes;
use crate::carchive::reader::{Reader, Stop};
use crate::carchive::rules::feature::{feature, hem};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// The map index of the class of the object that follows a hem's tail.
const NEXT_CLASS: u16 = 0x21;

/// The map index that no class holds.
const UNKNOWN_CLASS: u16 = 0x30;

/// The map count at which a read starts.
const FIRST_INDEX: u32 = 0x40;

/// The bytes of a hem's tail.
const TAIL_LEN: usize = 509;

/// The ranges of the tail that hold zero bytes: offset and length.
const ZERO_RANGES: [(usize, usize); 2] = [(0, 34), (38, 16)];

/// The offsets of the u32 `1` values of the tail.
const ONE_OFFSETS: [usize; 2] = [34, 54];

/// The class map: a node name and the class of the next object.
fn known() -> HashMap<u32, Arc<str>> {
    HashMap::from([
        (1, Arc::from("moNodeName_c")),
        (u32::from(NEXT_CLASS), Arc::from("Other_c")),
    ])
}

/// The 509 bytes after a hem's feature, with `filler` after the u32 `1` values. The filler can hold any bytes.
fn tail(filler: u8) -> Vec<u8> {
    let mut bytes = vec![0; 34];
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0; 16]);
    bytes.extend(1_u32.to_le_bytes());
    bytes.resize(TAIL_LEN, filler);
    bytes
}

/// A hem of a file of `version`: the feature, the u32 that ends its block, `tail` and an object of the class `next`.
fn hem_bytes(version: u32, tail: &[u8], next: u16) -> Vec<u8> {
    let mut bytes = feature_bytes(version);
    bytes.extend([0; 4]);
    bytes.extend(tail);
    bytes.extend((0x8000 | next).to_le_bytes());
    bytes.extend([0; 8]);
    bytes
}

/// Reads the hem at the start of `bytes`, or only its feature when `rule` is `false`: whether the read succeeded, the
/// position and the map counter after it.
fn read(bytes: &[u8], version: u32, rule: bool) -> (Result<(), Stop>, usize, u32) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, known(), FIRST_INDEX, Some(version));
    let result = if rule {
        hem(&mut reader)
    } else {
        feature(&mut reader, "moHem_c")
    };
    (result.map(|_| ()), reader.p, reader.counter)
}

#[test]
fn a_hem_ends_at_the_object_after_its_tail() {
    for version in [16000, 17000, 19000] {
        for filler in [0x00, 0x3f, 0x81, 0xff] {
            let bytes = hem_bytes(version, &tail(filler), NEXT_CLASS);
            let head = feature_bytes(version).len() + 4;
            let (result, end, _) = read(&bytes, version, true);
            assert_eq!(result, Ok(()), "{version} {filler}");
            assert_eq!(end, head + TAIL_LEN, "{version} {filler}");
        }
    }
}

#[test]
fn the_bytes_of_a_hem_tail_take_no_map_index() {
    // A filler that holds the tags of known classes opens no object.
    let mut filler = tail(0);
    for at in (60..TAIL_LEN - 2).step_by(6) {
        filler[at..at + 4].copy_from_slice(&[0x21, 0x80, 0x01, 0x00]);
    }
    let bytes = hem_bytes(17000, &filler, NEXT_CLASS);
    let (_, _, feature_only) = read(&bytes, 17000, false);
    let (result, _, with_tail) = read(&bytes, 17000, true);
    assert_eq!(result, Ok(()));
    assert_eq!(with_tail, feature_only);
}

#[test]
fn a_hem_tail_with_a_broken_fixed_field_is_refused() {
    let good = tail(0x5a);
    for (start, length) in ZERO_RANGES {
        for at in [start, start + length - 1] {
            let mut broken = good.clone();
            broken[at] = 1;
            let bytes = hem_bytes(17000, &broken, NEXT_CLASS);
            let (result, _, _) = read(&bytes, 17000, true);
            assert!(matches!(result, Err(Stop::Bad(_))), "zero at {at}");
        }
    }
    for at in ONE_OFFSETS {
        let mut broken = good.clone();
        broken[at] = 2;
        let bytes = hem_bytes(17000, &broken, NEXT_CLASS);
        let (result, _, _) = read(&bytes, 17000, true);
        assert!(matches!(result, Err(Stop::Bad(_))), "one at {at}");
    }
}

#[test]
fn a_hem_tail_needs_an_object_after_it() {
    let unknown = hem_bytes(17000, &tail(0x5a), UNKNOWN_CLASS);
    let (result, _, _) = read(&unknown, 17000, true);
    assert!(matches!(result, Err(Stop::Bad(_))));
    let mut data = feature_bytes(17000);
    data.extend([0; 4]);
    data.extend(tail(0x5a));
    data.extend([0x11; 12]);
    let (result, _, _) = read(&data, 17000, true);
    assert!(matches!(result, Err(Stop::Bad(_))));
}

#[test]
fn a_hem_tail_cut_short_by_the_stream_end_is_refused() {
    let mut bytes = feature_bytes(17000);
    bytes.extend([0; 4]);
    bytes.extend(&tail(0x5a)[..300]);
    let (result, _, _) = read(&bytes, 17000, true);
    assert!(result.is_err());
}

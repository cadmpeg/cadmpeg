use super::corner_relief::{
    known, named_object, relief_with_gap, tail, FIRST_INDEX, OBJECT_CLASS, ONE_OFFSETS, TAIL_LEN,
    UNKNOWN_CLASS, ZERO_RANGES,
};
use super::{declaration, feature_bytes, name_and_id};
use crate::carchive::reader::{Reader, Stop};
use crate::carchive::rules::feature::{break_corner, corner_relief, feature};
use crate::test_support::carchive::flange_display;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// The most bytes that lie between the display objects of a break corner and its named object in these inputs.
const FAR_GAP: usize = 12000;

/// A gap beyond the window in which the next named object is looked for.
const BEYOND_WINDOW: usize = 12600;

/// A gap that a corner relief's window does not cover and a break corner's window covers.
const RELIEF_BEYOND: usize = 8000;

/// Reads the corner feature at the start of `bytes` with the rule of the break corner (`relief` false) or the corner
/// relief: the result, the position and the map counter after it.
fn read(bytes: &[u8], version: u32, relief: bool) -> (Result<(), Stop>, usize, u32) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, known(), FIRST_INDEX, Some(version));
    reader.depth = 1;
    let result = if relief {
        corner_relief(&mut reader)
    } else {
        break_corner(&mut reader)
    };
    (result.map(|_| ()), reader.p, reader.counter)
}

/// The refusal that reading `bytes` as a break corner gives.
fn refusal(bytes: &[u8], version: u32) -> Option<Stop> {
    read(bytes, version, false).0.err()
}

/// A break corner of a file of `version` with the tail `tail` and a named object after `between` filler bytes.
fn corner(version: u32, tail: &[u8], between: usize) -> (Vec<u8>, usize) {
    relief_with_gap(version, tail, between)
}

#[test]
fn a_break_corner_ends_at_the_named_object_after_its_display_objects() {
    for version in [16000, 17000, 19000] {
        for word in [58, 59, 0, 0xffff_ffff] {
            let ids = [20 + word % 11, 0x001F_CFDB ^ word, 0x0023_C41B + word % 3];
            for between in [0, 90, 3000, 8000, FAR_GAP] {
                let (bytes, named) = corner(version, &tail(word, OBJECT_CLASS, ids), between);
                let (result, end, _) = read(&bytes, version, false);
                assert_eq!(result, Ok(()), "{version} {word} {between}");
                assert_eq!(end, named, "{version} {word} {between}");
            }
        }
    }
}

#[test]
fn a_break_corner_needs_a_named_object_within_its_window() {
    let tail = tail(58, OBJECT_CLASS, [20, 2_084_827, 2_084_827]);
    let (far, _) = corner(17000, &tail, BEYOND_WINDOW);
    assert!(matches!(refusal(&far, 17000), Some(Stop::Bad(_))));
    let (near, named) = corner(17000, &tail, FAR_GAP);
    let (result, end, _) = read(&near, 17000, false);
    assert_eq!(result, Ok(()));
    assert_eq!(end, named);
}

#[test]
fn the_window_of_a_break_corner_is_wider_than_the_window_of_a_corner_relief() {
    let tail = tail(58, OBJECT_CLASS, [20, 2_084_827, 2_084_827]);
    let (bytes, named) = corner(17000, &tail, RELIEF_BEYOND);
    let (relief_result, _, _) = read(&bytes, 17000, true);
    assert!(matches!(relief_result, Err(Stop::Bad(_))));
    let (result, end, _) = read(&bytes, 17000, false);
    assert_eq!(result, Ok(()));
    assert_eq!(end, named);
}

#[test]
fn a_break_corner_skips_the_named_objects_of_parameters() {
    let tail = tail(58, OBJECT_CLASS, [20, 2_084_827, 2_084_827]);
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
    let (result, end, _) = read(&bytes, 17000, false);
    assert_eq!(result, Ok(()));
    assert_eq!(end, named);
}

#[test]
fn the_declarations_between_a_break_corner_and_its_named_object_take_map_indices() {
    let tail = tail(58, OBJECT_CLASS, [20, 2_084_827, 2_084_827]);
    let counter = |extra: &[u8]| {
        let mut bytes = feature_bytes(17000);
        bytes.extend([0; 4]);
        bytes.extend(&tail);
        bytes.extend(flange_display());
        bytes.extend(extra);
        bytes.extend(named_object(93));
        let (result, _, counter) = read(&bytes, 17000, false);
        assert_eq!(result, Ok(()));
        counter
    };
    let plain = counter(&[0x22; 30]);
    let mut declared = declaration("moEdgeSample_c");
    declared.extend([0x22; 14]);
    assert_eq!(counter(&declared), plain + 2);
    declared.extend(declaration("moEdgeSampleRef_c"));
    assert_eq!(counter(&declared), plain + 4);
}

#[test]
fn the_object_in_a_break_corner_tail_takes_one_map_index() {
    let (bytes, _) = corner(17000, &tail(58, OBJECT_CLASS, [20, 1, 1]), 90);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut head = Reader::new(&ctx, &bytes, 0, known(), FIRST_INDEX, Some(17000));
    head.depth = 1;
    feature(&mut head, "moBreakCornerFeat_c").expect("feature");
    let (result, _, with_tail) = read(&bytes, 17000, false);
    assert_eq!(result, Ok(()));
    // The tail's object and the display object read after it take one index each.
    assert_eq!(with_tail, head.counter + 2);
}

#[test]
fn a_break_corner_tail_with_a_broken_fixed_field_is_refused() {
    let good = tail(58, OBJECT_CLASS, [20, 1, 1]);
    for (start, length) in ZERO_RANGES {
        for at in [start, start + length - 1] {
            let mut broken = good.clone();
            broken[at] = 1;
            let (bytes, _) = corner(17000, &broken, 90);
            assert!(
                matches!(refusal(&bytes, 17000), Some(Stop::Bad(_))),
                "zero at {at}"
            );
        }
    }
    for at in ONE_OFFSETS {
        let mut broken = good.clone();
        broken[at] = 2;
        let (bytes, _) = corner(17000, &broken, 90);
        assert!(
            matches!(refusal(&bytes, 17000), Some(Stop::Bad(_))),
            "one at {at}"
        );
    }
}

#[test]
fn a_break_corner_tail_needs_a_known_class_and_a_small_first_word() {
    let (unknown, _) = corner(17000, &tail(58, UNKNOWN_CLASS, [20, 1, 1]), 90);
    assert!(matches!(refusal(&unknown, 17000), Some(Stop::Bad(_))));
    let (large, _) = corner(17000, &tail(58, OBJECT_CLASS, [0x1000, 1, 1]), 90);
    assert!(matches!(refusal(&large, 17000), Some(Stop::Bad(_))));
    let (small, _) = corner(17000, &tail(58, OBJECT_CLASS, [0x0fff, 1, 1]), 90);
    assert_eq!(read(&small, 17000, false).0, Ok(()));
}

#[test]
fn a_break_corner_tail_needs_a_display_object_after_it() {
    let mut bytes = feature_bytes(17000);
    bytes.extend([0; 4]);
    bytes.extend(tail(58, OBJECT_CLASS, [20, 1, 1]));
    bytes.extend([0x11; 40]);
    assert!(matches!(refusal(&bytes, 17000), Some(Stop::Bad(_))));
    let (mut bytes, _) = corner(17000, &tail(58, OBJECT_CLASS, [20, 1, 1]), 90);
    bytes.truncate(feature_bytes(17000).len() + 4 + TAIL_LEN + 10);
    assert!(matches!(refusal(&bytes, 17000), Some(Stop::Bad(_))));
}

#[test]
fn a_break_corner_tail_cut_short_by_the_stream_end_is_refused() {
    let mut bytes = feature_bytes(17000);
    bytes.extend([0; 4]);
    bytes.extend(&tail(58, OBJECT_CLASS, [20, 1, 1])[..60]);
    assert!(refusal(&bytes, 17000).is_some());
}

#[test]
fn break_corner_reads_its_object_array_and_keeps_the_uninterpreted_word() {
    for word in [58_u32, 59] {
        let mut bytes = feature_bytes(17000);
        bytes.extend([0; 4]);
        bytes.extend(tail(word, OBJECT_CLASS, [20, 1, 1]));
        bytes.extend(flange_display());
        bytes.extend(declaration("suObArray"));
        bytes.extend(0_u16.to_le_bytes());
        let end = bytes.len();
        bytes.extend(named_object(93));
        let arena = DecodeArena::new();
        let (ctx, _root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
        let mut reader = Reader::new(&ctx, &bytes, 0, known(), FIRST_INDEX, Some(17000));
        reader.depth = 1;
        let value = break_corner(&mut reader).unwrap();
        assert_eq!(
            value.get("break_corner_word").as_int(),
            Some(i64::from(word))
        );
        assert_eq!(
            value.get("corner_objects_complete"),
            &crate::carchive::reader::V::Bool(true)
        );
        assert_eq!(reader.p, end);
    }
}

#[test]
fn the_mark_record_of_a_break_corner_can_open_with_an_identifier_of_any_size() {
    let mut known = known();
    let ids = [0x29ed, 0x001f_5440, 0x0055_c886];
    let (bytes, named) = corner(17000, &tail(190, OBJECT_CLASS, ids), 90);
    let read = |known| {
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let mut reader = Reader::new(&ctx, &bytes, 0, known, FIRST_INDEX, Some(17000));
        reader.depth = 1;
        break_corner(&mut reader).map(|_| reader.p)
    };
    assert!(read(known.clone()).is_err());
    known.insert(u32::from(OBJECT_CLASS), "moPMarkRecord_c".into());
    assert_eq!(read(known), Ok(named));
}

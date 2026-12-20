use super::{bend_block_and_flange_block, declaration, name_and_id};
use crate::carchive::reader::{Reader, Stop};
use crate::carchive::rules::feature::{bend_displays_at, bend_later_tail};
use crate::test_support::carchive::flange_display;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// The bytes between the end of the flange's feature-object block and the first display object in a hem's bend.
const HEM_GAP: usize = 130;

/// The bytes between the end of the flange's feature-object block and the first display object in other bends.
const BEND_GAP: usize = 142;

/// The bytes that the flange's feature-object block holds after its +55 string: the block end.
const BLOCK_END: usize = 64;

/// The class map: a node name and a display class.
fn known() -> HashMap<u32, Arc<str>> {
    HashMap::from([
        (4, Arc::from("moNodeName_c")),
        (6, Arc::from("moDisplayRadialDim_c")),
    ])
}

/// Runs `read` on a reader over `bytes` at the depth of a display object inside a bend: the result, the map counter and
/// the position after the read.
fn with_reader<T>(bytes: &[u8], read: impl FnOnce(&mut Reader<'_>) -> T) -> (T, u32, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, known(), 0x30, None);
    reader.depth = 2;
    let result = read(&mut reader);
    (result, reader.counter, reader.p)
}

/// A bend's block of `length` bytes whose head holds `word` after its first u32 `0`, the flange's feature-object block
/// and `gap` filler bytes. Returns the bytes and the start of the display objects.
fn block_with_gap(length: usize, word: u8, gap: usize) -> (Vec<u8>, usize) {
    let (mut bytes, string_end) = bend_block_and_flange_block(length, 0);
    bytes[4] = word;
    bytes.truncate(string_end + BLOCK_END);
    bytes.resize(string_end + BLOCK_END + gap, 0x44);
    let displays = bytes.len();
    (bytes, displays)
}

/// A named object that opens with a class declaration and has the identifier 93.
fn named_object() -> Vec<u8> {
    let mut bytes = declaration("moTemplateFlatPattern_c");
    bytes.extend([0x04, 0x80]);
    bytes.extend(name_and_id("Flat-Pattern", 93));
    bytes.extend([0x11; 20]);
    bytes
}

#[test]
fn the_head_of_a_bend_block_holds_eight_or_nine() {
    for length in [215, 287] {
        for word in [8, 9] {
            let (mut bytes, displays) = block_with_gap(length, word, BEND_GAP);
            bytes.extend(flange_display());
            let (at, _, _) = with_reader(&bytes, |r| bend_displays_at(r, 0));
            assert_eq!(
                at,
                Ok(Some((displays - BEND_GAP, displays))),
                "{length} {word}"
            );
        }
        for word in [0, 7, 10, 0x80] {
            let (mut bytes, _) = block_with_gap(length, word, BEND_GAP);
            bytes.extend(flange_display());
            let (at, _, _) = with_reader(&bytes, |r| bend_displays_at(r, 0));
            assert_eq!(at, Ok(None), "{length} {word}");
        }
    }
}

#[test]
fn the_first_display_object_of_a_bend_begins_130_or_142_bytes_after_the_flange_block() {
    for gap in [HEM_GAP, BEND_GAP] {
        let (mut bytes, displays) = block_with_gap(287, 9, gap);
        bytes.extend(flange_display());
        let (at, _, _) = with_reader(&bytes, |r| bend_displays_at(r, 0));
        assert_eq!(at, Ok(Some((displays - gap, displays))), "{gap}");
    }
    // No display object at either distance: the first distance stands.
    let (bytes, _) = block_with_gap(215, 8, 100);
    let (at, _, _) = with_reader(&bytes, |r| bend_displays_at(r, 0));
    let string_end = bend_block_and_flange_block(215, 0).1;
    assert_eq!(
        at,
        Ok(Some((
            string_end + BLOCK_END,
            string_end + BLOCK_END + BEND_GAP
        )))
    );
}

/// A hem's bend after its second display objects: the block, the flange's feature-object block, a display object,
/// `between` filler bytes that hold `declared`, a display object, 90 filler bytes and a named object. Returns the
/// bytes and the start of the named object.
fn hem_flange(between: usize, declared: &[u8]) -> (Vec<u8>, usize) {
    let (mut bytes, _) = block_with_gap(287, 9, HEM_GAP);
    bytes.extend(flange_display());
    bytes.extend(declared);
    bytes.resize(bytes.len() + between, 0x22);
    bytes.extend(flange_display());
    bytes.extend([0x22; 90]);
    let named = bytes.len();
    bytes.extend(named_object());
    (bytes, named)
}

#[test]
fn a_display_object_beyond_the_display_window_is_read_when_no_named_object_lies_near() {
    for between in [450, 700, 900] {
        let (bytes, named) = hem_flange(between, &[]);
        let (end, _, _) = with_reader(&bytes, |r| {
            let mut dims = Vec::new();
            let end = bend_later_tail(r, &mut dims);
            (end, dims.len())
        });
        assert_eq!(end, (Ok(named), 2), "{between}");
    }
}

#[test]
fn the_declarations_between_the_display_objects_of_a_hem_take_map_indices() {
    let counter = |declared: &[u8]| {
        let (bytes, _) = hem_flange(450, declared);
        with_reader(&bytes, |r| bend_later_tail(r, &mut Vec::new())).1
    };
    let plain = counter(&[]);
    let mut declared = declaration("moHemEdgeChainData_c");
    declared.extend(declaration("moHemEdgeChain_c"));
    assert_eq!(counter(&declared), plain + 4);
}

#[test]
fn a_named_object_before_a_far_display_object_ends_the_flange_displays() {
    let (mut bytes, _) = block_with_gap(215, 8, BEND_GAP);
    bytes.extend(flange_display());
    bytes.extend([0x22; 600]);
    let named = bytes.len();
    bytes.extend(named_object());
    bytes.extend([0x22; 500]);
    bytes.extend(flange_display());
    let (end, _, _) = with_reader(&bytes, |r| bend_later_tail(r, &mut Vec::new()));
    assert_eq!(end, Ok(named));
}

#[test]
fn flange_displays_with_no_named_object_and_no_further_display_object_are_refused() {
    let (mut bytes, _) = block_with_gap(287, 9, HEM_GAP);
    bytes.extend(flange_display());
    bytes.extend([0x22; 1500]);
    bytes.extend(flange_display());
    let (end, _, _) = with_reader(&bytes, |r| bend_later_tail(r, &mut Vec::new()));
    assert!(matches!(end, Err(Stop::Bad(_))));
}

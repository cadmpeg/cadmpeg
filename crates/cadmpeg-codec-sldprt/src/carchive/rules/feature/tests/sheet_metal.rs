use crate::carchive::reader::{Reader, Stop};
use crate::carchive::rules::feature::group_absent;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// The window in which the display object of a group lies.
const WINDOW: usize = 120;

/// The class tag of a display class in the reader's class map.
const DISPLAY_TAG: u16 = 0x8021;

/// The class tag of a class that is no display class in the reader's class map.
const OTHER_TAG: u16 = 0x8022;

/// A declaration of a class.
fn declaration() -> Vec<u8> {
    let mut bytes = vec![0xff, 0xff, 1, 0];
    bytes.extend(7_u16.to_le_bytes());
    bytes.extend(b"moThing");
    bytes
}

/// `lead` zero bytes, `object`, and zero bytes that fill the window.
fn stream(lead: usize, object: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; lead];
    bytes.extend(object);
    bytes.resize(lead + object.len() + 2 * WINDOW, 0);
    bytes
}

fn absent(bytes: &[u8]) -> Result<bool, Stop> {
    let known = HashMap::from([
        (0x21, Arc::<str>::from("moDisplayDim_c")),
        (0x22, Arc::<str>::from("moThing")),
    ]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = Reader::new(&ctx, bytes, 0, known, 0, None);
    group_absent(&reader, WINDOW)
}

#[test]
fn a_group_is_absent_when_the_next_object_follows_at_once() {
    assert_eq!(absent(&stream(0, &declaration())), Ok(true));
    assert_eq!(absent(&stream(0, &OTHER_TAG.to_le_bytes())), Ok(true));
}

#[test]
fn a_group_is_present_when_a_display_object_lies_in_the_window() {
    for lead in [0, 4, 46, WINDOW - 1] {
        assert_eq!(
            absent(&stream(lead, &DISPLAY_TAG.to_le_bytes())),
            Ok(false),
            "{lead}"
        );
    }
}

#[test]
fn a_group_is_not_absent_when_no_object_follows_at_once() {
    assert_eq!(absent(&stream(0, &[])), Ok(false));
    assert_eq!(absent(&stream(4, &declaration())), Ok(false));
    assert_eq!(
        absent(&stream(WINDOW + 8, &DISPLAY_TAG.to_le_bytes())),
        Ok(false)
    );
}

#[test]
fn an_object_after_a_display_object_does_not_hide_the_display_object() {
    let mut object = vec![0; 8];
    object.extend(DISPLAY_TAG.to_le_bytes());
    object.extend(declaration());
    assert_eq!(absent(&stream(0, &object)), Ok(false));
    let mut first = declaration();
    first.extend([0; 8]);
    first.extend(DISPLAY_TAG.to_le_bytes());
    assert_eq!(absent(&stream(0, &first)), Ok(false));
}

#[test]
fn sheet_metal_2027_strings_follow_an_additional_zero_word() {
    for (version, extra) in [(19000, false), (20000, false), (20000, true)] {
        for flag in [0_u32, 1] {
            let mut bytes = Vec::new();
            bytes.extend(flag.to_le_bytes());
            bytes.extend(0_u32.to_le_bytes());
            if extra {
                bytes.extend(0_u32.to_le_bytes());
            }
            for _ in 0..4 {
                bytes.extend([0xff, 0xfe, 0xff, 0]);
            }
            let arena = DecodeArena::new();
            let (ctx, _root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
                    .expect("context");
            let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(version));
            super::super::sheet_metal_flags(&mut reader).expect("flag words");
            assert_eq!(reader.p, if extra { 12 } else { 8 });
            for _ in 0..4 {
                assert_eq!(reader.cstring().expect("string"), "");
            }
            assert_eq!(reader.p, bytes.len());
        }
    }
}

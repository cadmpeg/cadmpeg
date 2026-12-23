//! Sketch records: plane-backed curves, dimension handles, texts, sketch
//! tails, profile bodies and spline words.

use super::super::reader::{Reader, TextSize, WalkedCharFormat, WalkedCharacter, WalkedText};
use super::put_cstring;
use crate::test_support::carchive::{
    inline_declaration, put_empty_cstring, put_f64s, put_u32, reader_over,
};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

/// A 3D plane-backed curve record of `kind`: an attribute record whose
/// `sgExtEnt_c` pointer holds a `mo3DPlaneBackedUpData_c`, then the plane
/// block, the plane name, eight zero bytes, the point flag, the point when
/// the flag is set, and u32 `0`.
fn plane3d_record(kind: u32, point: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&[
        0xff, 0xff, 0x1f, 0, 0x03, 0xff, 0xff, 0xff, 0xff, 0x02, 0, 0xff, 0xff, 0, 0, 0x80, 0xbf,
    ]);
    bytes.extend_from_slice(&kind.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&4_u16.to_le_bytes());
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&[0, 0, 0x80, 0xbf]);
    // The `sgExtEnt_c` object holds the plane's nine frame values.
    bytes.extend_from_slice(&[0xff, 0xff, 0, 0]);
    bytes.extend_from_slice(&u16::try_from("sgExtEnt_c".len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(b"sgExtEnt_c");
    bytes.extend_from_slice(&[0xff, 0xff, 0, 0]);
    bytes.extend_from_slice(
        &u16::try_from("mo3DPlaneBackedUpData_c".len())
            .unwrap()
            .to_le_bytes(),
    );
    bytes.extend_from_slice(b"mo3DPlaneBackedUpData_c");
    for _ in 0..9 {
        bytes.extend_from_slice(&0.0_f64.to_le_bytes());
    }
    // The record: u32 4, seven zero bytes, f64 1, two nine-f64 frames.
    bytes.extend_from_slice(&4_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 7]);
    bytes.extend_from_slice(&1.0_f64.to_le_bytes());
    for _ in 0..18 {
        bytes.extend_from_slice(&0.0_f64.to_le_bytes());
    }
    // The plane's selector, name and closing fields.
    bytes.extend_from_slice(&0x0100_u16.to_le_bytes());
    bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 5]);
    for c in ['P', 'l', 'a', 'n', '5'] {
        bytes.extend_from_slice(&u16::try_from(u32::from(c)).unwrap().to_le_bytes());
    }
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(u8::from(point));
    if point {
        for _ in 0..3 {
            bytes.extend_from_slice(&0.0_f64.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes
}

#[test]
fn a_spline_dimension_handle_ends_with_an_f64() {
    use std::sync::Arc;
    let mut bytes = vec![0; 206];
    for _ in 0..4 {
        put_empty_cstring(&mut bytes);
    }
    bytes.extend_from_slice(&[0; 92]);
    put_empty_cstring(&mut bytes);
    put_empty_cstring(&mut bytes);
    bytes.extend_from_slice(&[0; 12]);
    put_empty_cstring(&mut bytes);
    bytes.extend_from_slice(&[0; 40]);
    put_empty_cstring(&mut bytes);
    put_f64s(&mut bytes, &[0.630_9]);
    let end = bytes.len();
    bytes.extend_from_slice(&inline_declaration("moX_c"));
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &bytes);
    for class in ["moSkDimHandleSpline_c", "moFavoriteHandle_c"] {
        reader.trace.push(super::super::reader::Trace {
            class: Arc::from(class),
            body: 0,
            at: 0,
        });
    }
    super::super::rules::favhandle::favhandle(&mut reader).expect("spline dimension handle");
    assert_eq!(reader.p, end);
}

#[test]
fn an_edge_circle_follows_its_handle_block() {
    let mut bytes = vec![0; 20];
    bytes.extend_from_slice(&[0xff; 8]);
    bytes.extend_from_slice(&[0; 6]);
    put_f64s(&mut bytes, &[0.25, 0.03, -0.127, 1.0, 0.0, 0.0, 0.11]);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 0);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = reader_over(&ctx, &bytes);
    assert_eq!(
        super::super::rules::sketch::edge_circle_mark(&reader, 0),
        Some(20)
    );
    let mut flagged = bytes.clone();
    let flag_at = flagged.len() - 8;
    flagged[flag_at] = 2;
    let reader = reader_over(&ctx, &flagged);
    assert_eq!(
        super::super::rules::sketch::edge_circle_mark(&reader, 0),
        None
    );
}

#[test]
fn a_3d_plane_backed_curve_record_reads_to_its_closing_u32() {
    for (kind, point) in [(1, true), (2, false)] {
        let bytes = plane3d_record(kind, point);
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let mut reader = reader_over(&ctx, &bytes);
        let value = super::super::rules::sketch::line(&mut reader).expect("3D plane record");
        assert_eq!(value.get("name").as_str(), Some("Plan5"));
        assert_eq!(reader.p, bytes.len());
    }
}

/// The tail of a sketch without groups after its marker: marker `3`, a
/// flag byte, u32 `0`, no references, u32 `0`, u32 `100000`, u16 `0` and
/// two null pointers.
fn marked_sketch_tail() -> Vec<u8> {
    let mut bytes = Vec::new();
    put_u32(&mut bytes, 3);
    bytes.push(1);
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 100_000);
    bytes.extend_from_slice(&[0; 6]);
    bytes
}

/// An inline `sgBlock` object with null pointers and an empty entity-handle
/// table.
fn block_object() -> Vec<u8> {
    let mut bytes = inline_declaration("sgBlock");
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 7);
    bytes.extend_from_slice(&[0xff, 0xff, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]);
    bytes.extend_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&[0; 2 + 8]);
    bytes.extend_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    bytes.extend_from_slice(&[0; 2 + 2 + 9]);
    put_f64s(&mut bytes, &[1.0]);
    bytes.extend_from_slice(&[0; 8]);
    put_f64s(&mut bytes, &[0.0; 9]);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    put_f64s(&mut bytes, &[0.0; 4]);
    bytes.extend_from_slice(&[0; 8]);
    put_f64s(&mut bytes, &[0.0; 10]);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend(inline_declaration("sgEntHandleData_c"));
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&[0, 0]);
    put_u32(&mut bytes, 3);
    put_u32(&mut bytes, 1);
    bytes.extend_from_slice(&[0; 7 + 8]);
    bytes.extend_from_slice(&[0; 4]);
    bytes
}

#[test]
fn a_sketch_tail_follows_an_empty_slot_map() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut bytes = vec![0; 18];
    put_u32(&mut bytes, 5);
    put_u32(&mut bytes, 0);
    let tail = marked_sketch_tail();
    bytes.extend_from_slice(&tail);
    let mut reader = reader_over(&ctx, &bytes);
    super::super::rules::sketch::sktail(&mut reader).expect("sketch tail after an empty slot map");
    assert_eq!(reader.p, bytes.len());
}

#[test]
fn a_sketch_tail_after_a_block_list_starts_with_its_references() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut bytes = Vec::new();
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 2);
    bytes.extend(block_object());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&[5, 0]);
    for value in [4, 16, 1, 1, 9, 0, 100_000] {
        put_u32(&mut bytes, value);
    }
    bytes.extend_from_slice(&[0; 6]);
    let mut reader = reader_over(&ctx, &bytes);
    super::super::rules::sketch::sktail(&mut reader).expect("sketch tail after a block list");
    assert_eq!(reader.p, bytes.len());
}

#[test]
fn a_text_writes_a_baseline_normal_per_character() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    // Two characters: three f64 and a u32 each, then a unit vector at right
    // angles to each baseline (three f64), then the flags and u32 0.
    let mut bytes = text_head_of(&TEXT_AB, 2);
    put_f64s(&mut bytes, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 2);
    put_f64s(&mut bytes, &[-1.0, 0.0, 0.0, 0.0, -1.0, 0.0]);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 0);
    bytes.extend(text_after_characters());
    bytes.extend_from_slice(&TEXT_AB);
    bytes.extend_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0]);
    let mut reader = reader_over(&ctx, &bytes);
    super::super::rules::sketch::dimtext(&mut reader).expect("text with a vertical normal");
    assert_eq!(reader.p, bytes.len());
    assert_eq!(
        reader.texts,
        [WalkedText {
            outline: std::sync::Arc::default(),
            characters: vec![
                WalkedCharacter {
                    position: [1.0, 2.0, 3.0],
                    loops: 1,
                    normal: [-1.0, 0.0, 0.0],
                },
                WalkedCharacter {
                    position: [4.0, 5.0, 6.0],
                    loops: 2,
                    normal: [0.0, -1.0, 0.0],
                },
            ],
            at: 0,
            content: "AB".to_owned(),
            position: [1.0, 2.0, 0.0],
            format: None,
            on_path: false,
        }]
    );
}

#[test]
fn a_text_off_the_sketch_plane_keeps_its_third_coordinate() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut bytes = text_head_of(&TEXT_AB, 0);
    let z = TEXT_AB.len() + 16;
    bytes[z..z + 8].copy_from_slice(&3.0_f64.to_le_bytes());
    bytes.extend(text_after_characters());
    bytes.extend_from_slice(&TEXT_AB);
    bytes.extend_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0]);
    let mut reader = reader_over(&ctx, &bytes);
    super::super::rules::sketch::dimtext(&mut reader).expect("text off the plane");
    assert_eq!(reader.p, bytes.len());
    assert_eq!(reader.texts.len(), 1);
    assert_eq!(reader.texts[0].position, [1.0, 2.0, 3.0]);
}

/// A text with its own character format: the font, the size slots, four
/// further slots and empty outlines, then no characters.
fn formatted_text(slots: &[u8; 16]) -> Vec<u8> {
    let mut bytes = TEXT_AB.to_vec();
    put_f64s(&mut bytes, &[0.01, -0.02, 0.0]);
    put_u32(&mut bytes, 1);
    bytes.extend(inline_declaration("utCharFormat_c"));
    put_cstring(&mut bytes, "Font A");
    bytes.extend_from_slice(slots);
    put_f64s(&mut bytes, &[0.0, 0.001, 1.0, 0.0, 0.0, 1.0]);
    put_u32(&mut bytes, 0);
    put_f64s(&mut bytes, &[0.02, 0.005, 0.0, 1.0]);
    put_u32(&mut bytes, 0);
    for _ in 0..3 {
        put_u32(&mut bytes, 0);
    }
    bytes.extend(text_after_characters());
    bytes.extend_from_slice(&TEXT_AB);
    bytes.extend_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0]);
    bytes
}

#[test]
fn a_text_records_its_font_cap_height_and_position() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut slots = [0; 16];
    slots[..8].copy_from_slice(&0.004_f64.to_le_bytes());
    let bytes = formatted_text(&slots);
    let mut reader = reader_over(&ctx, &bytes);
    super::super::rules::sketch::dimtext(&mut reader).expect("formatted text");
    assert_eq!(reader.p, bytes.len());
    assert_eq!(
        reader.texts,
        [WalkedText {
            outline: std::sync::Arc::default(),
            characters: Vec::new(),
            at: 0,
            content: "AB".to_owned(),
            position: [0.01, -0.02, 0.0],
            format: Some(WalkedCharFormat {
                outline: std::sync::Arc::default(),
                at: 36,
                font: "Font A".to_owned(),
                size: TextSize::CapHeight(0.004),
            }),
            on_path: false,
        }]
    );
}

#[test]
fn a_text_sized_in_points_records_its_point_size() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut slots = [0; 16];
    slots[..8].copy_from_slice(&(-1.0_f64).to_le_bytes());
    slots[8..12].copy_from_slice(&12_u32.to_le_bytes());
    let bytes = formatted_text(&slots);
    let mut reader = reader_over(&ctx, &bytes);
    super::super::rules::sketch::dimtext(&mut reader).expect("text sized in points");
    assert_eq!(reader.p, bytes.len());
    let [text] = reader.texts.as_slice() else {
        panic!("one text")
    };
    assert_eq!(
        text.format.as_ref().map(|format| format.size),
        Some(TextSize::Points(12))
    );
}

#[test]
fn a_text_that_refers_back_to_a_format_records_that_format() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut slots = [0; 16];
    slots[..8].copy_from_slice(&0.004_f64.to_le_bytes());
    let mut bytes = formatted_text(&slots);
    let second = bytes.len();
    bytes.extend_from_slice(&TEXT);
    put_f64s(&mut bytes, &[0.03, 0.04, 0.0]);
    put_u32(&mut bytes, 1);
    // A back-reference to the first text's format, map index 1.
    bytes.extend_from_slice(&[1, 0]);
    for _ in 0..3 {
        put_u32(&mut bytes, 0);
    }
    bytes.extend(text_after_characters());
    bytes.extend_from_slice(&TEXT);
    bytes.extend_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0]);
    let mut reader = reader_over(&ctx, &bytes);
    super::super::rules::sketch::dimtext(&mut reader).expect("formatted text");
    assert_eq!(reader.p, second);
    assert_eq!(reader.positions.get(&1), Some(&36));
    super::super::rules::sketch::dimtext(&mut reader).expect("text referring back");
    assert_eq!(reader.p, bytes.len());
    let [first, referring] = reader.texts.as_slice() else {
        panic!("two texts")
    };
    assert_eq!(referring.content, "A");
    assert!(referring.format.is_some());
    assert_eq!(referring.format, first.format);
}

/// A compressed body (spec §2.3) of the payload `x`.
fn path_body() -> Vec<u8> {
    path_body_of(b"x", flate2::Compression::default())
}

/// A compressed body (spec §2.3) of `payload`, packed at `level`.
fn path_body_of(payload: &[u8], level: flate2::Compression) -> Vec<u8> {
    use std::io::Write;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), level);
    encoder.write_all(payload).expect("encode");
    let compressed = encoder.finish().expect("finish");
    let b = 24_usize.checked_add(compressed.len()).expect("length");
    let mut body = vec![0];
    body.extend_from_slice(&u32::try_from(b + 5).expect("a fits u32").to_le_bytes());
    body.push(0);
    body.extend_from_slice(&u32::try_from(b).expect("b fits u32").to_le_bytes());
    body.extend_from_slice(&[0; 16]);
    put_u32(
        &mut body,
        u32::try_from(payload.len()).expect("payload fits u32"),
    );
    put_u32(
        &mut body,
        u32::try_from(compressed.len()).expect("cl fits u32"),
    );
    body.extend_from_slice(&compressed);
    body
}

/// A text on a path up to its path's geometry block: the text head, a
/// back-reference to the path, then `gap`.
fn path_text_head(gap: &[u8]) -> Vec<u8> {
    let mut bytes = text_head(0);
    bytes.extend(text_after_characters());
    bytes.extend_from_slice(&[5, 0]);
    bytes.extend_from_slice(gap);
    bytes
}

/// Reads `bytes` as one `moDimText_c` and asserts that it ends on a path at
/// the end of `bytes`.
fn assert_path_text(bytes: &[u8], case: &str) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, bytes);
    super::super::rules::sketch::dimtext(&mut reader).expect(case);
    assert_eq!(reader.p, bytes.len(), "{case}");
    assert!(
        matches!(reader.texts.as_slice(), [text] if text.on_path),
        "{case}"
    );
}

#[test]
fn a_text_on_a_path_finds_its_body_after_the_path_geometry() {
    // A line reference's u32 0, and bytes the path's references hold past
    // what their reader reads.
    for gap in [0, 4, 300] {
        let fill = if gap > 4 { 7 } else { 0 };
        let mut bytes = path_text_head(&vec![fill; gap]);
        put_f64s(&mut bytes, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        bytes.extend_from_slice(&[0; 9]);
        bytes.extend(path_body());
        bytes.extend_from_slice(&TEXT);
        bytes.extend_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0]);
        assert_path_text(&bytes, &format!("gap {gap}"));
    }
}

#[test]
fn a_line_reference_frame_is_read_before_a_body_header_inside_it() {
    // The six f64 open with bytes that read as a body header; the line form
    // places the body after them.
    let mut frame = vec![0, 20, 0, 0, 0, 0, 15, 0, 0, 0];
    frame.resize(6 * 8, 0x3f);
    let mut bytes = path_text_head(&frame);
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend(path_body());
    bytes.extend_from_slice(&TEXT);
    bytes.extend_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0]);
    assert_path_text(&bytes, "a header inside the frame");
}

#[test]
fn a_searched_path_body_header_is_not_read_as_a_class_tag() {
    // A body whose size has a low byte of `0x81`: the header's first two
    // bytes read as a tag of class index 256.
    let body = (1..400)
        .map(|len| path_body_of(&vec![b'x'; len], flate2::Compression::none()))
        .find(|body| body[1] == 0x81)
        .expect("a payload length gives a size low byte of 0x81");
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut bytes = path_text_head(&[0xee; 300]);
    put_f64s(&mut bytes, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend(body);
    bytes.extend_from_slice(&TEXT);
    bytes.extend_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0]);
    let mut reader = reader_over(&ctx, &bytes);
    reader
        .known
        .insert(256, std::sync::Arc::from("utCharFormat_c"));
    super::super::rules::sketch::dimtext(&mut reader).expect("text on an arc-like path");
    assert_eq!(reader.p, bytes.len());
    assert!(matches!(reader.texts.as_slice(), [text] if text.on_path));
    let [assumption] = reader.layout_assumptions.as_slice() else {
        panic!("one layout assumption: {:?}", reader.layout_assumptions)
    };
    assert!(assumption.starts_with("text path:"), "{assumption}");
}

#[test]
fn a_path_body_search_stops_at_the_next_class_tag() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    // No body before the next object's declaration; a later object's body
    // after it is not the path's.
    let mut bytes = path_text_head(&[0xee; 100]);
    bytes.extend_from_slice(&[0xff, 0xff, 1, 0]);
    bytes.extend_from_slice(
        &u16::try_from("moDimText_c".len())
            .expect("fits")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(b"moDimText_c");
    bytes.extend_from_slice(&[0xee; 20]);
    bytes.extend(path_body());
    bytes.extend_from_slice(&TEXT);
    bytes.extend_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0]);
    let mut reader = reader_over(&ctx, &bytes);
    let stop = super::super::rules::sketch::dimtext(&mut reader)
        .expect_err("no body before the next class tag");
    assert!(
        format!("{stop:?}").contains("text path: no body"),
        "{stop:?}"
    );
    assert!(reader.texts.is_empty());
}

/// The text `A` as a Unicode `CString`.
const TEXT: [u8; 6] = [0xff, 0xfe, 0xff, 0x01, b'A', 0];

/// The text `AB` as a Unicode `CString`.
const TEXT_AB: [u8; 8] = [0xff, 0xfe, 0xff, 0x02, b'A', 0, b'B', 0];

/// A `moDimText_c` up to its character data: the text, its position, u32
/// `3`, a null format with empty outlines, two u32 and the character count.
fn text_head(characters: u32) -> Vec<u8> {
    text_head_of(&TEXT, characters)
}

/// [`text_head`] for the text `text`.
fn text_head_of(text: &[u8], characters: u32) -> Vec<u8> {
    let mut bytes = text.to_vec();
    put_f64s(&mut bytes, &[1.0, 2.0, 0.0]);
    put_u32(&mut bytes, 3);
    bytes.extend_from_slice(&[0, 0]);
    put_u32(&mut bytes, 0);
    put_f64s(&mut bytes, &[0.0; 4]);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, characters);
    bytes
}

/// A `moDimText_c` after its character data: two f64, 18 zero bytes, f64
/// `1` and u32 `0`.
fn text_after_characters() -> Vec<u8> {
    let mut bytes = Vec::new();
    put_f64s(&mut bytes, &[1e-6, 1e-6]);
    bytes.extend_from_slice(&[0; 18]);
    put_f64s(&mut bytes, &[1.0]);
    put_u32(&mut bytes, 0);
    bytes
}

/// A compressed body (spec §2.3) that inflates to `payload`.
fn compressed_body(payload: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(payload).expect("encode");
    let compressed = encoder.finish().expect("finish");
    let b = 24 + compressed.len() + 8;
    let mut bytes = vec![0];
    bytes.extend_from_slice(&u32::try_from(b + 5).expect("a fits u32").to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&u32::try_from(b).expect("b fits u32").to_le_bytes());
    bytes.extend_from_slice(&[
        0x23, 0x1d, 0xd5, 0x71, 0xda, 0x81, 0x48, 0xa2, 0xa8, 0x58, 0x98, 0xb2, 0x1b, 0x89, 0xef,
        0x99,
    ]);
    bytes.extend_from_slice(
        &u32::try_from(payload.len())
            .expect("ul fits u32")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(
        &u32::try_from(compressed.len())
            .expect("cl fits u32")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(&compressed);
    bytes.extend_from_slice(&[0; 8]);
    bytes
}

/// An `sgSketch` tail: u32 `3`, a compressed body, then the fields after it
/// with no references, groups or plane.
fn sketch_tail() -> (Vec<u8>, usize) {
    let mut bytes = 3_u32.to_le_bytes().to_vec();
    let stream = bytes.len() + 6;
    bytes.extend(compressed_body(b"profile"));
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&100_000_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    (bytes, stream)
}

#[test]
fn a_sketch_tail_body_is_the_profile_body_of_the_innermost_profile_feature() {
    let (bytes, stream) = sketch_tail();
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    reader
        .open
        .push((std::sync::Arc::from("moProfileFeature_c"), 1));
    reader.open.push((std::sync::Arc::from("moExtrusion_c"), 3));
    reader
        .open
        .push((std::sync::Arc::from("moProfileFeature_c"), 7));
    reader.open.push((std::sync::Arc::from("sgSketch"), 9));
    super::super::rules::sketch::sktail(&mut reader).expect("sketch tail");
    assert_eq!(reader.p, bytes.len());
    assert_eq!(
        reader.profile_bodies,
        [super::super::reader::ProfileBody { stream, owner: 7 }]
    );

    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    reader.open.push((std::sync::Arc::from("sgSketch"), 9));
    super::super::rules::sketch::sktail(&mut reader).expect("sketch tail");
    assert!(reader.profile_bodies.is_empty());
}

#[test]
fn a_profile_body_takes_the_extent_of_its_holding_object() {
    use super::super::reader::ProfileBody;
    let bodies = [
        ProfileBody {
            stream: 40,
            owner: 10,
        },
        ProfileBody {
            stream: 90,
            owner: 80,
        },
    ];
    let ends = HashMap::from([(10, 60)]);
    assert_eq!(
        super::super::sketch_profiles(&bodies, &ends),
        [super::super::SketchProfile {
            stream: 40,
            owner_start: 10,
            owner_end: 60,
        }]
    );
}

/// Runs `check` on a reader over `bytes`.
fn with_reader(bytes: &[u8], check: impl FnOnce(&mut Reader<'_>)) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    check(&mut reader_over(&ctx, bytes));
}

#[test]
fn a_named_vertex_handle_block_can_write_a_zero_version() {
    for (version, named) in [(0, true), (16000, true), (16000, false)] {
        let mut bytes = vec![0; 10];
        put_u32(&mut bytes, 3268);
        bytes.extend_from_slice(&[0; 12]);
        bytes.extend_from_slice(&[0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff, 0, 0, 0, 0]);
        put_u32(&mut bytes, version);
        bytes.extend_from_slice(&[0; 18]);
        let end = if named { bytes.len() } else { bytes.len() + 4 };
        if named {
            put_cstring(&mut bytes, "Vertex");
        } else {
            bytes.extend_from_slice(&[0; 4]);
        }
        with_reader(&bytes, |r| {
            assert_eq!(
                super::super::rules::sketch::vertex_handle_len(r, 0),
                Some(end)
            );
        });
    }
}

#[test]
fn a_plain_spline_record_list_ends_after_twenty_zero_bytes() {
    let mut bytes = vec![0; 20];
    bytes.extend_from_slice(&[2, 0]);
    bytes.extend_from_slice(&[0; 8]);
    put_u32(&mut bytes, u32::MAX);
    bytes.extend_from_slice(&[0; 20]);
    let plain = super::super::reader::V::map([(
        "spline",
        super::super::reader::V::List(vec![super::super::reader::V::from("plain")]),
    )]);
    with_reader(&bytes, |r| {
        assert_eq!(
            super::super::rules::sketch::list_trailer(r, &[plain]),
            Ok(20)
        );
    });
}

#[test]
fn a_3d_plane_record_list_ends_at_its_dimension_count() {
    for zeros in [12, 14, 20, 24] {
        let mut bytes = vec![0; zeros];
        bytes.extend_from_slice(&[0x0b, 0, 0x73, 0x9d]);
        bytes.extend_from_slice(&[0; 8]);
        let plane =
            super::super::reader::V::map([("plane3d", super::super::reader::V::Bool(true))]);
        with_reader(&bytes, |r| {
            assert_eq!(
                super::super::rules::sketch::list_trailer(r, &[plane]),
                Ok(zeros)
            );
        });
    }
}

#[test]
fn spline_words_are_two_u16_flags_and_a_small_u32() {
    let accepted: [[u8; 8]; 4] = [
        [0, 0, 0, 0, 0, 0, 0, 0],
        [1, 0, 0, 0, 0, 0, 0, 0],
        [1, 0, 1, 0, 1, 0, 0, 0],
        [0, 0, 1, 0, 0, 0, 0, 0],
    ];
    for bytes in accepted {
        with_reader(&bytes, |r| {
            assert!(super::super::rules::sketch::spline_flags(r, 0));
        });
    }
    with_reader(&[2, 0, 0, 0, 0, 0, 0, 0], |r| {
        assert!(!super::super::rules::sketch::spline_flags(r, 0));
    });
}

#[test]
fn a_spline_relation_helper_word_holds_two_small_u16() {
    for (bytes, expected) in [
        ([1, 0, 3, 0], true),
        ([2, 0, 2, 0], true),
        ([0, 0, 2, 0], false),
    ] {
        with_reader(&bytes, |r| {
            assert_eq!(super::super::rules::sketch::helper_word(r, 0), expected);
        });
    }
}

#[test]
fn a_3d_plane_handle_reads_a_handle_slot() {
    let rule = super::super::rules::rule("sg3DPlaneHandle").expect("3D plane handle rule");
    let mut body = 5_u16.to_le_bytes().to_vec();
    put_u32(&mut body, u32::MAX);
    put_u32(&mut body, 0);
    with_reader(&body, |r| {
        assert_eq!(rule(r), Ok(super::super::reader::V::Int(5)));
        assert_eq!(r.p, body.len());
    });
}

#[test]
fn a_dimension_handle_list_tail_can_write_flag_words() {
    let words = [0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0xff, 0xfe, 0xff, 0];
    let mut zeros = vec![0; 10];
    zeros.extend_from_slice(&[0xff, 0xfe, 0xff, 0]);
    for bytes in [words.to_vec(), zeros] {
        with_reader(&bytes, |r| {
            super::super::rules::feature::dimension::unit_list_tail(r).expect("unit list tail");
            assert_eq!(r.p, 10);
        });
    }
}

#[test]
fn a_reference_display_dimension_reads_a_second_handle() {
    for (first, handles) in [("moRefDimHandle_c", 3), ("moSkDimHandleValG2_c", 2)] {
        let mut bytes = vec![0; 151];
        put_u32(&mut bytes, 0);
        bytes.extend_from_slice(&[0; 261]);
        put_cstring(&mut bytes, "");
        bytes.extend_from_slice(&[0; 132]);
        let start = bytes.len();
        for index in 1..=3_u16 {
            bytes.extend_from_slice(&index.to_le_bytes());
        }
        with_reader(&bytes, |r| {
            for (index, class) in [
                (1, first),
                (2, "moSkDimHandleValG2_c"),
                (3, "moFavoriteHandle_c"),
            ] {
                r.objs.insert(index, class.into());
            }
            super::super::rules::feature::dimension::displaydim(r).expect("display dimension");
            assert_eq!(r.p, start + 2 * handles);
        });
    }
}

#[test]
fn a_reference_dimension_body_follows_its_frame_and_direction_flags() {
    for (frame, direction, len) in [(0_u8, 1_u8, 86), (1, 1, 158), (1, 0, 134)] {
        let mut bytes = Vec::new();
        for word in [2, 0x172, 0x6f] {
            put_u32(&mut bytes, word);
        }
        bytes.extend_from_slice(&[0; 16]);
        bytes.push(frame);
        put_f64s(&mut bytes, &vec![0.0; if frame == 1 { 12 } else { 3 }]);
        put_f64s(&mut bytes, &[1.0]);
        bytes.extend_from_slice(&[0, direction]);
        if direction == 1 {
            put_f64s(&mut bytes, &[0.0, 0.0, 1.0]);
        }
        bytes.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        with_reader(&bytes, |r| {
            super::super::rules::refdim::refdim(r).expect("reference dimension");
            assert_eq!(r.p, 12 + len);
        });
    }
}

/// The zero bytes of a slot's 72-byte record block and its six null handles.
const SLOT_OBJECT_BODY: usize = 72 + 12;

/// An inline `sgSlot_c` object with a zero record block and six null handles.
fn slot_object() -> Vec<u8> {
    let mut bytes = inline_declaration("sgSlot_c");
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 2);
    bytes.extend_from_slice(&[0; SLOT_OBJECT_BODY]);
    bytes
}

#[test]
fn a_sketch_tail_reads_a_slot_map_with_no_zero_bytes_before_it() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut bytes = Vec::new();
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 0);
    bytes.extend(slot_object());
    bytes.extend(marked_sketch_tail());
    let mut reader = reader_over(&ctx, &bytes);
    super::super::rules::sketch::sktail(&mut reader).expect("sketch tail at its slot map");
    assert_eq!(reader.p, bytes.len());
}

#[test]
fn a_sketch_tail_refuses_a_slot_map_whose_count_exceeds_its_key() {
    for (key, count) in [(1_u32, 2_u32), (4096, 1), (0, 1)] {
        let arena = DecodeArena::new();
        let (ctx, _root) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
        let mut bytes = Vec::new();
        put_u32(&mut bytes, key);
        put_u32(&mut bytes, count);
        put_u32(&mut bytes, 0);
        bytes.extend(slot_object());
        bytes.extend(marked_sketch_tail());
        let mut reader = reader_over(&ctx, &bytes);
        super::super::rules::sketch::sktail(&mut reader).expect_err("no slot map at the reader");
    }
}

#[test]
fn a_sketch_tail_refuses_a_slot_map_that_names_no_slot_object() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut bytes = Vec::new();
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend(marked_sketch_tail());
    let mut reader = reader_over(&ctx, &bytes);
    super::super::rules::sketch::sktail(&mut reader).expect_err("no slot object");
}

/// An inline `sgPointHandle` object with the placeholder slot `0x777f` and entry index `-2`.
fn placeholder_handle() -> Vec<u8> {
    let mut bytes = inline_declaration("sgPointHandle");
    bytes.extend_from_slice(&0x777f_u16.to_le_bytes());
    bytes.extend_from_slice(&(-2_i32).to_le_bytes());
    bytes
}

/// A polygon entry whose four handles are placeholders. `word` is the u32 that follows each
/// handle's i32 in a file below `swVersion` 7000; `from_7000` writes a handle's ten bytes and the
/// u32 `0` that follows a placeholder in that form.
fn polygon_entry(word: u32, from_7000: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    put_u32(&mut bytes, 3);
    put_u32(&mut bytes, 4);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&4_u16.to_le_bytes());
    bytes.extend_from_slice(&4_u16.to_le_bytes());
    put_f64s(&mut bytes, &[0.0; 3]);
    for index in 0..4 {
        bytes.extend(placeholder_handle());
        if from_7000 {
            put_u32(&mut bytes, u32::MAX);
            bytes.extend_from_slice(&[0; 4]);
        } else {
            put_u32(&mut bytes, word);
        }
        if index == 1 {
            bytes.extend_from_slice(&0_u16.to_le_bytes());
        }
        if index == 2 {
            put_u32(&mut bytes, 0);
        }
    }
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes
}

#[test]
fn a_polygon_reads_a_placeholder_handle_below_7000_without_zero_bytes() {
    let bytes = polygon_entry(u32::MAX, false);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(5000));
    super::super::rules::sketch::polygon(&mut reader, 7).expect("polygon entry");
    assert_eq!(reader.p, bytes.len());
}

#[test]
fn a_polygon_refuses_a_placeholder_handle_below_7000_with_another_word() {
    let bytes = polygon_entry(1, false);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(5000));
    super::super::rules::sketch::polygon(&mut reader, 7)
        .expect_err("no zero bytes after the handle");
}

#[test]
fn a_polygon_reads_a_placeholder_handle_from_7000_with_its_zero_bytes() {
    let bytes = polygon_entry(u32::MAX, true);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(7000));
    super::super::rules::sketch::polygon(&mut reader, 7).expect("polygon entry");
    assert_eq!(reader.p, bytes.len());
}

#[test]
fn a_character_format_keeps_counted_outline_segments_and_points() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut bytes = Vec::new();
    put_cstring(&mut bytes, "Font A");
    put_f64s(&mut bytes, &[0.004, 0.0, 0.0, 0.001, 1.0, 0.0, 0.0, 1.0]);
    put_u32(&mut bytes, 0);
    put_f64s(&mut bytes, &[0.02, 0.005, 0.0, 1.0]);
    for value in [1, 2, 1, 2, 2, 4] {
        put_u32(&mut bytes, value);
    }
    let points = [
        [0.0, 0.0, 0.0],
        [0.001, 0.0, 0.0],
        [0.001, 0.0, 0.0],
        [0.001, 0.001, 0.0],
        [0.0, 0.001, 0.0],
        [0.0, 0.0, 0.0],
    ];
    for point in points {
        put_f64s(&mut bytes, &point);
    }
    let mut reader = reader_over(&ctx, &bytes);
    super::super::rules::sketch::charformat(&mut reader).expect("counted outline");
    assert_eq!(reader.p, bytes.len());
    assert_eq!(
        reader.char_formats[0].outline.as_ref(),
        &crate::carchive::reader::GlyphOutline {
            loop_segment_counts: vec![2],
            segment_kinds: vec![1, 2],
            segment_point_counts: vec![2, 4],
            points: points.to_vec(),
        }
    );
    let mut truncated = reader_over(&ctx, &bytes[..bytes.len() - 8]);
    assert!(super::super::rules::sketch::charformat(&mut truncated).is_err());
}

#[test]
fn a_text_reuses_the_outline_of_a_shared_character_format() {
    use crate::carchive::reader::GlyphOutline;
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let outline = std::sync::Arc::new(GlyphOutline {
        loop_segment_counts: vec![2],
        segment_kinds: vec![1, 2],
        segment_point_counts: vec![2, 3],
        points: vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.5, 1.0, 0.0],
            [0.0, 0.0, 0.0],
        ],
    });
    let mut bytes = Vec::new();
    for _ in 0..2 {
        bytes.extend_from_slice(&TEXT_AB);
        put_f64s(&mut bytes, &[0.0; 3]);
        put_u32(&mut bytes, 1);
        bytes.extend_from_slice(&7_u16.to_le_bytes());
        for _ in 0..3 {
            put_u32(&mut bytes, 0);
        }
        bytes.extend(text_after_characters());
        bytes.extend_from_slice(&TEXT_AB);
        bytes.extend_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0]);
    }
    let mut reader = reader_over(&ctx, &bytes);
    reader.positions.insert(7, 123);
    reader.char_formats.push(WalkedCharFormat {
        at: 123,
        font: "Font A".to_owned(),
        size: TextSize::CapHeight(1.0),
        outline: outline.clone(),
    });
    for _ in 0..2 {
        super::super::rules::sketch::dimtext(&mut reader).expect("shared format reference");
    }
    assert_eq!(reader.p, bytes.len());
    assert_eq!(reader.texts.len(), 2);
    for text in &reader.texts {
        assert!(std::sync::Arc::ptr_eq(&text.outline, &outline));
        assert_eq!(text.outline.closed_loop_count(), Some(1));
    }
}

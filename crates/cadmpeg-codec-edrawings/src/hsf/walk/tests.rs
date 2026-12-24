// SPDX-License-Identifier: Apache-2.0
//! Walker contracts over synthetic streams.

use cadmpeg_core::decode::View;
use cadmpeg_ir::unknown::part::Cause;

use crate::dialect::Grammar;

use super::{
    Faces, MaterialValue, NamedStyle, Points, Record, UserDataKind, WalkError, Walker,
    MAX_SEGMENT_DEPTH,
};
use crate::test_support::hsf::{face_tag, range_block, translation, Stream};

/// Walks `bytes` to the end record and returns the record count.
fn walk(bytes: &[u8]) -> Result<usize, WalkError> {
    walk_as(Grammar::new(19, 10), bytes)
}

/// Walks `bytes` under the rules of `grammar`.
fn walk_as(grammar: Grammar, bytes: &[u8]) -> Result<usize, WalkError> {
    let mut walker = Walker::new(View::over_retained(bytes), grammar);
    let mut count = 0;
    loop {
        count += 1;
        if matches!(walker.next()?, Record::End) {
            return Ok(count);
        }
    }
}

/// Every record kind once, balanced, ending with the trailer and `z`.
fn every_record_of(grammar: Grammar) -> Vec<u8> {
    let mut s = Stream::of(grammar);
    s.header(3).camera("default").user_option("length=`3`");
    s.line_styles()
        .open("a")
        .style("/style")
        .conditional_style("/s", "isvisible");
    s.condition("disp0")
        .tag0()
        .eq_record()
        .h_attribute()
        .r_attribute();
    s.modelling_matrix(&translation([1.0, 2.0, 3.0]))
        .texture_matrix();
    s.colour([1, 2, 3])
        .line_pattern("edw-dashed")
        .edge_pattern("edw-dashed")
        .marker(9)
        .wide_user_option("name=`\u{e9}`")
        .material("diffuse")
        .include("/include library/x");
    s.v_text().slot().v_texture("t").slot();
    s.shell_placeholder()
        .slot()
        .shell(0, &[[0.0; 3]; 3], &[vec![0, 1, 2]]);
    if grammar.solidworks_layout() {
        s.solidworks_material_extra([1, 2, 3, 0, 4, 5, 6])
            .solidworks_h_name()
            .solidworks_r_run(36);
    }
    s.shell_with_tail(
        2,
        &[[0.0; 3]; 3],
        &[vec![0, 1, 2]],
        &[range_block(3, [0.0, 0.5]), face_tag("swfaceid=7", false)].concat(),
    );
    s.instance(0, 1, &translation([0.0; 3]));
    s.close().separator();
    s.side_text(0, "ab").close();
    s.side_empty(1).close();
    s.side_geometry(3, &geometry_items()).close();
    s.side_image(2, b"jpeg").close();
    s.separator().trailer_and_end();
    s.into_bytes()
}

/// One of each geometry item: point, line, arc, circle, and a polyline set of
/// two polylines.
fn geometry_items() -> Vec<u8> {
    let mut items = Vec::new();
    let floats = |count: usize| vec![0x3f_u8; 4 * count];
    items.push(b'X');
    items.extend(floats(3));
    items.push(b'l');
    items.extend(floats(6));
    for code in *b"Cc" {
        items.push(code);
        items.extend(floats(9));
        items.push(0);
    }
    items.extend([0x10, 0x00, 0x0c]);
    items.extend(4_u32.to_le_bytes());
    items.extend(2_u32.to_le_bytes());
    items.extend(2_u32.to_le_bytes());
    items.extend(floats(4 * 2 + 2));
    items
}

fn bitmap_trailer(revision: u32, width: i32, height: i32) -> Vec<u8> {
    let stride = (width.unsigned_abs() * 24).div_ceil(32) * 4;
    let pixel_len = stride * height.unsigned_abs();
    let mut out = vec![b'['];
    out.extend_from_slice(&9_u32.to_le_bytes());
    out.push(0xbe);
    out.extend_from_slice(&revision.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes()); // reserved
    out.extend_from_slice(&1_u32.to_le_bytes()); // count
    out.extend_from_slice(&96_u32.to_le_bytes());
    let mut carrier = [0_u8; 96];
    carrier[32..36].copy_from_slice(&40_u32.to_le_bytes());
    carrier[36..40].copy_from_slice(&width.to_le_bytes());
    carrier[40..44].copy_from_slice(&height.to_le_bytes());
    carrier[44..46].copy_from_slice(&1_u16.to_le_bytes());
    carrier[46..48].copy_from_slice(&24_u16.to_le_bytes());
    carrier[52..56].copy_from_slice(&pixel_len.to_le_bytes());
    out.extend_from_slice(&carrier);
    out.extend_from_slice(&pixel_len.to_le_bytes());
    out.extend(std::iter::repeat_n(
        0xaa,
        usize::try_from(pixel_len).unwrap(),
    ));
    out.extend_from_slice(&0_u32.to_le_bytes()); // trailing zero
    out.extend_from_slice(b"]z");
    out
}

#[test]
fn every_opcode_walks_to_the_end_record() {
    for grammar in [
        Grammar::new(18, 0),
        Grammar::new(19, 0),
        Grammar::new(19, 10),
    ] {
        assert!(
            walk_as(grammar, &every_record_of(grammar)).is_ok(),
            "{grammar:?}"
        );
    }
}

#[test]
fn every_proper_prefix_is_an_error_and_never_a_panic() {
    for grammar in [Grammar::new(18, 0), Grammar::new(19, 10)] {
        let bytes = every_record_of(grammar);
        for len in 0..bytes.len() {
            let cut = bytes.get(..len).unwrap();
            assert!(
                walk_as(grammar, cut).is_err(),
                "prefix of {len} bytes walked for {grammar:?}"
            );
        }
    }
}

#[test]
fn errors_report_offset_opcode_and_flag() {
    let mut s = Stream::new();
    s.open("a").close().raw(&[0x99]);
    let error = walk(s.bytes()).unwrap_err();
    assert_eq!((error.offset, error.opcode, error.flag), (4, 0x99, None));
    assert!(error.to_string().contains("0x99"));
    assert!(error.to_string().contains("byte 4"));

    let bad_vis = [b'V', 0x80, 0x00, 0x00, 0x80, 0x00, 0x80, 0x08, 0x00, b'z'];
    let error = walk(&bad_vis).unwrap_err();
    assert_eq!(error.offset, 0);
    assert_eq!(error.opcode, b'V');
    assert_eq!(error.flag, Some(0x0880_0080));
    let message = error.to_string();
    assert!(
        message.contains("0x56") && message.contains("0x8800080") && message.contains("byte 0")
    );
}

#[test]
fn segments_and_geometry_attributes_must_balance() {
    let mut s = Stream::new();
    s.close().raw(b"z");
    assert_eq!(
        walk(s.bytes()).unwrap_err().reason,
        "unbalanced segment close"
    );
    let mut s = Stream::new();
    s.open("a").raw(b"z");
    assert_eq!(
        walk(s.bytes()).unwrap_err().reason,
        "end record inside an open segment"
    );
    assert!(walk(b":\0z").is_ok());
    assert!(walk(b"::z").is_err());
    assert!(walk(b":z").is_err());
    assert!(walk(b"z\0").is_err());
    assert!(walk(b"z").is_ok());
}

#[test]
fn segment_depth_is_capped() {
    let mut s = Stream::new();
    for _ in 0..=MAX_SEGMENT_DEPTH {
        s.open("a");
    }
    assert_eq!(
        walk(s.bytes()).unwrap_err().reason,
        "segment nesting exceeds the cap"
    );
    let mut s = Stream::new();
    for _ in 0..MAX_SEGMENT_DEPTH {
        s.open("a");
    }
    for _ in 0..MAX_SEGMENT_DEPTH {
        s.close();
    }
    s.raw(b"z");
    assert!(walk(s.bytes()).is_ok());
}

#[test]
fn header_and_bitmap_trailer_follow_user_data_rules() {
    // Test header with both empty (deficit 2) and non-empty (deficit 1) include paths.
    for include_len in [0, 32] {
        let mut hdr = Stream::new();
        hdr.header(include_len).raw(b"z");
        let bytes = hdr.into_bytes();
        let mut walker = Walker::new(View::over_retained(&bytes), Grammar::new(19, 10));
        match walker.next().unwrap() {
            Record::UserData(data) => assert_eq!(
                data.kind,
                UserDataKind::Header {
                    revision: 51,
                    include_path: &vec![b'a'; include_len][..],
                }
            ),
            other => panic!("{other:?}"),
        }
        assert!(matches!(walker.next().unwrap(), Record::End));
    }
    let mut trailer = vec![1];
    trailer.extend(bitmap_trailer(50, 4, 2));
    let mut walker = Walker::new(View::over_retained(&trailer), Grammar::new(20, 90));
    assert!(matches!(walker.next().unwrap(), Record::Pause));
    match walker.next().unwrap() {
        Record::UserData(data) => assert_eq!(
            data.kind,
            UserDataKind::Trailer {
                revision: 50,
                bitmap_count: 1,
            }
        ),
        other => panic!("{other:?}"),
    }
    assert!(matches!(walker.next().unwrap(), Record::End));
    let mut bad = trailer.clone();
    bad[55] = 1; // corrupt header_len inside carrier (1 + 22 + 32)
    let mut walker = Walker::new(View::over_retained(&bad), Grammar::new(20, 90));
    assert!(matches!(walker.next().unwrap(), Record::Pause));
    assert!(matches!(
        walker.next().unwrap(),
        Record::UnparsedTrailer { offset: 1, .. }
    ));
}

#[test]
fn v20_90_requires_zero_precision_byte_on_selected_records() {
    let mut bytes = vec![b'B', 0, 1];
    bytes.extend([0_u8; 16]);
    bytes.extend([b'%', 0]);
    bytes.extend([0_u8; 48]);
    bytes.extend([b'X', 0]);
    bytes.extend([0_u8; 12]);
    bytes.extend([b'S', 0, 0x90, 0x02, 0x00, 0x00]);
    bytes.extend([b'<', 0, 2, b'a', b'b']);
    bytes.extend([b'{', 0, 2, b'c', b'd']);
    bytes.extend([b'O', 0, 5]);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0_u8; 12]);
    bytes.push(b'z');
    assert!(walk_as(Grammar::new(20, 90), &bytes).is_ok());

    let mut bad = vec![b'S', 1, 0x90, 0x02, 0x00, 0x00, b'z'];
    let err = walk_as(Grammar::new(20, 90), &bad).unwrap_err();
    assert_eq!((err.offset, err.opcode, err.flag), (0, b'S', Some(1)));
    bad = vec![b'<', 1, 0, b'z'];
    let err = walk_as(Grammar::new(20, 90), &bad).unwrap_err();
    assert_eq!((err.offset, err.opcode, err.flag), (0, b'<', Some(1)));
}

#[test]
fn shell_variants_quantized_connectivity_and_attributes_walk() {
    // Raw shell with 32-bit face list, f32 normals (scheme 0), and attr 28.
    let mut raw = vec![b'S', 0x0a, 5, 0, 0, 0, 0];
    raw.extend(3_u32.to_le_bytes());
    raw.extend([0_u8; 36]);
    raw.push(1);
    raw.extend(17_u32.to_le_bytes());
    raw.push(32);
    for v in [3_u32, 0, 1, 2] {
        raw.extend(v.to_le_bytes());
    }
    raw.push(17);
    raw.extend([0_u8; 36]);
    raw.extend([28, 2]);
    raw.extend([0_u8; 24]);
    raw.extend([0, b'z']);
    let mut walker = Walker::new(View::over_retained(&raw), Grammar::new(19, 10));
    match walker.next().unwrap() {
        Record::Shell {
            refinement_index: Some(5),
            shell,
            ..
        } => {
            assert_eq!(shell.vertex_count, 3);
            assert!(matches!(shell.points, Points::Raw(b) if b.len() == 36));
            assert!(matches!(
                shell.faces,
                Faces::List { width: 32, values } if values.len() == 16
            ));
            let n = shell.normals.unwrap();
            assert_eq!((n.scheme, n.bits, n.values.len()), (0, 32, 36));
        }
        other => panic!("{other:?}"),
    }

    // Quantized points (flag 0x11 -> no refinement index, quantized points).
    let mut q = vec![b'S', 0x11, 0, 1];
    q.extend(2_u32.to_le_bytes());
    for f in [0.0_f32, 0.0, 0.0, 1.0, 1.0, 1.0] {
        q.extend(f.to_le_bytes());
    }
    q.push(10); // bits -> 2 * 3 * 10 = 60 bits -> 8 bytes
    q.extend(8_u32.to_le_bytes());
    q.extend([0_u8; 8]);
    q.push(1);
    q.extend(1_u32.to_le_bytes());
    q.push(8);
    q.push(b'z');
    let mut walker = Walker::new(View::over_retained(&q), Grammar::new(19, 10));
    match walker.next().unwrap() {
        Record::Shell {
            refinement_index: None,
            shell,
            ..
        } => match shell.points {
            Points::Quantized {
                bits,
                bounds,
                codes,
            } => {
                assert_eq!((bits, bounds[3], codes.len()), (10, 1.0, 8));
            }
            other @ Points::Raw(_) => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }

    // Connectivity shell (flag 0x50 -> no refinement index, connectivity stream, raw points).
    let mut conn = vec![b'S', 0x50, 0, 5];
    let mut stream = [0_u8; 24];
    stream[0] = 2; // layout 2
    stream[16..20].copy_from_slice(&1_u32.to_le_bytes()); // 1 point
    conn.extend(24_u32.to_le_bytes());
    conn.extend(stream);
    conn.extend([0_u8; 12]);
    conn.push(b'z');
    let mut walker = Walker::new(View::over_retained(&conn), Grammar::new(19, 10));
    match walker.next().unwrap() {
        Record::Shell { shell, .. } => {
            assert_eq!(shell.vertex_count, 1);
            assert!(matches!(shell.faces, Faces::Connectivity { stream } if stream.len() == 24));
        }
        other => panic!("{other:?}"),
    }

    // Vertex count exceeding cap returns Undecoded.
    let mut capped = vec![b'S', 0x10, 0];
    capped.extend(i32::MAX.to_le_bytes());
    assert_eq!(walk(&capped).unwrap_err().cause, Cause::Undecoded);
}

#[test]
fn shell_attributes_order_is_free_but_duplicates_fail() {
    let points = [[0.0; 3]; 3];
    let strips = [vec![0, 1, 2]];
    let shell = |tail: &[u8]| {
        let mut s = Stream::new();
        s.shell_with_tail(0, &points, &strips, tail).raw(b"z");
        s.into_bytes()
    };
    let range = range_block(3, [0.25, 0.75]);
    let tag = face_tag("swfaceid=12", false);
    assert!(walk(&shell(&[range.clone(), tag.clone()].concat())).is_ok());
    assert!(walk(&shell(&[tag.clone(), range.clone()].concat())).is_ok());
    assert!(walk(&shell(&[range.clone(), range].concat())).is_err());
    assert!(walk(&shell(&[0x7f])).is_err());
}

#[test]
fn material_channels_colour_index_and_map_walk() {
    let mut mat = vec![b'"', 0x01, 0x09, 0, 1, 2, 3, 0, 4, 5, 6];
    mat.extend([8, 0x04, 7]);
    mat.extend([9, 0x04, 9, 1]);
    mat.extend([0x0c, 0]);
    mat.extend(2_u32.to_le_bytes());
    mat.extend([10, 20, 30, 40, 50, 60]);
    mat.push(b'z');
    let mut walker = Walker::new(View::over_retained(&mat), Grammar::new(19, 10));
    match walker.next().unwrap() {
        Record::Material(m) => {
            assert_eq!(m.diffuse, Some(MaterialValue::Rgb([1, 2, 3])));
            assert_eq!(m.transmission, Some(MaterialValue::Rgb([4, 5, 6])));
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        walker.next().unwrap(),
        Record::ColourByIndex { mask: 4, index: 7 }
    ));
    assert!(matches!(
        walker.next().unwrap(),
        Record::ColourByIndex {
            mask: 4,
            index: 0x0109
        }
    ));
    assert!(matches!(
        walker.next().unwrap(),
        Record::ColourMap {
            format: 0,
            count: 2,
            colours
        } if colours.len() == 6
    ));
    assert!(matches!(walker.next().unwrap(), Record::End));
}

#[test]
fn rendering_options_three_words_and_misc_opcodes_walk() {
    let mut bytes = vec![b'R'];
    for word in [0x8001_0000_u32, 0x8000_0000, 0x0000_0002, 0x0001_0000, 0, 0] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.push(0); // display_list_level
                   // Marker size with negative value -> unit byte follows.
    bytes.push(b'+');
    bytes.extend((-2.0_f32).to_le_bytes());
    bytes.push(2);
    // Indexed marker symbol and named line pattern.
    bytes.extend([b'@', 9, b'-', 0xff, 3, b'a', b'b', b'c']);
    // User index and user index data.
    bytes.push(b'n');
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(7_i32.to_le_bytes());
    bytes.extend(9_i32.to_le_bytes());
    bytes.push(b'm');
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(42_i32.to_le_bytes());
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend([0xde, 0xad]);
    // Grid mesh (2x2 raw).
    bytes.push(b'M');
    bytes.push(0);
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend([0_u8; 4 * 12]);
    // Text with encoding and text region.
    bytes.push(b'x');
    bytes.extend([0_u8; 12]);
    bytes.extend([10, 2, b'h', b'i', 1, 0, 2]);
    bytes.extend([0_u8; 24]);
    // Elliptical arc, distant light, NURBS curve, selectability, callback, handedness.
    bytes.push(b'e');
    bytes.extend([0_u8; 44]);
    bytes.push(b'd');
    bytes.extend([0_u8; 13]);
    bytes.extend([b'N', 3, 2]);
    bytes.extend(3_u32.to_le_bytes());
    bytes.extend([0_u8; 3 * 12 + 3 * 4 + 6 * 4]);
    bytes.extend([b'!', 0x80, 0x01]);
    bytes.extend([0_u8; 10]);
    bytes.extend([0x07, 2, 0, b'o', b'k']);
    bytes.extend([b'h', 1]);
    bytes.push(b'z');

    let mut walker = Walker::new(View::over_retained(&bytes), Grammar::new(19, 10));
    assert!(matches!(
        walker.next().unwrap(),
        Record::RenderingOptions(r) if r.extended2_mask == 2 && r.operands.len() == 1
    ));
    assert!(matches!(
        walker.next().unwrap(),
        Record::MarkerSize { value, units: Some(2) } if value == -2.0
    ));
    assert!(matches!(
        walker.next().unwrap(),
        Record::MarkerSymbol(NamedStyle::Index(9))
    ));
    assert!(matches!(
        walker.next().unwrap(),
        Record::LinePattern(NamedStyle::Name(b"abc"))
    ));
    assert!(matches!(
        walker.next().unwrap(),
        Record::UserIndex { count: 1, .. }
    ));
    assert!(matches!(
        walker.next().unwrap(),
        Record::UserIndexData { count: 1, entries } if entries.len() == 10
    ));
    assert!(matches!(
        walker.next().unwrap(),
        Record::Grid { grid, .. } if grid.rows == 2 && grid.columns == 2
    ));
    assert!(matches!(
        walker.next().unwrap(),
        Record::Text {
            encoding: Some(10),
            text: b"hi",
            region: Some(_),
            ..
        }
    ));
    assert!(matches!(
        walker.next().unwrap(),
        Record::EllipticalArc { .. }
    ));
    assert!(matches!(
        walker.next().unwrap(),
        Record::DistantLight {
            options: Some(0),
            ..
        }
    ));
    assert!(matches!(
        walker.next().unwrap(),
        Record::NurbsCurve {
            degree: 2,
            count: 3,
            ..
        }
    ));
    assert!(matches!(
        walker.next().unwrap(),
        Record::Selectability { mask: 0x0180, .. }
    ));
    assert!(matches!(walker.next().unwrap(), Record::Callback(b"ok")));
    assert!(matches!(walker.next().unwrap(), Record::Handedness(1)));
    assert!(matches!(walker.next().unwrap(), Record::End));
}

#[test]
fn wide_and_long_user_options_walk() {
    let mut s = Stream::new();
    s.wide_user_option("name=`\u{e9}\u{65e5}`").raw(b"z");
    let bytes = s.into_bytes();
    let mut walker = Walker::new(View::over_retained(&bytes), Grammar::new(19, 10));
    match walker.next().unwrap() {
        Record::UserOptionWide(utf16) => assert_eq!(utf16.len(), 18),
        other => panic!("{other:?}"),
    }
    // Long form (0xffff followed by u32 count).
    let mut long = vec![b'U', 0xff, 0xff];
    long.extend(3_u32.to_le_bytes());
    long.extend(b"xyz");
    long.push(b'z');
    let mut walker = Walker::new(View::over_retained(&long), Grammar::new(19, 10));
    assert!(matches!(walker.next().unwrap(), Record::UserOption(b"xyz")));
}

#[test]
fn image_format_width_follows_stream_version() {
    let mut old = Stream::of(Grammar::new(18, 0));
    old.side_image(1, b"jpeg").close().raw(b"z");
    assert!(walk_as(Grammar::new(18, 0), old.bytes()).is_ok());
    assert!(walk_as(Grammar::new(19, 10), old.bytes()).is_err());

    let mut modern = Stream::of(Grammar::new(19, 10));
    modern.side_image(1, b"jpeg").close().raw(b"z");
    assert!(walk_as(Grammar::new(19, 10), modern.bytes()).is_ok());
    assert!(walk_as(Grammar::new(18, 0), modern.bytes()).is_err());
}

#[test]
fn poly_polyline_checks_lengths() {
    let mut bad = vec![0x10, 0x00, 0x0c];
    bad.extend(3_u32.to_le_bytes());
    bad.extend(1_u32.to_le_bytes());
    assert_eq!(
        walk(&bad).unwrap_err().reason,
        "poly-polyline lengths do not sum to point count"
    );
    let mut bad_flag = vec![0x10, 0x40, 0x00];
    bad_flag.push(b'z');
    let err = walk(&bad_flag).unwrap_err();
    assert_eq!((err.opcode, err.flag), (0x10, Some(0x40)));
}

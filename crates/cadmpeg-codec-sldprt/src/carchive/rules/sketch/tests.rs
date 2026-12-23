//! Byte-level tests of the sketch rules.

use super::super::super::reader::{Reader, V};
use super::{
    core, cseh_tail, line, listed_point_follows, planetrailer, settings_zeros_behind, sketchextref,
    tempaxis, tempaxis_tail, Rel,
};
use crate::carchive::reader::Stop;
use crate::carchive::rules::feature::M12345;
use crate::test_support::carchive::{inline_declaration, put_f64s, put_u32, reader_over};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// A chain that carries offset profile data up to its profile object: one
/// identifier, u32 `12`, u32 `0`, seven f64, u16 `2` and an
/// `sgPGMProfileData_c` declaration.
fn offset_chain() -> Vec<u8> {
    let mut bytes = Vec::new();
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 0x71);
    put_u32(&mut bytes, 12);
    put_u32(&mut bytes, 0);
    put_f64s(
        &mut bytes,
        &[-0.00635, -0.248, 0.102, 0.0, -0.248, 0.096, 0.0],
    );
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&inline_declaration("sgPGMProfileData_c"));
    bytes
}

#[test]
fn empty_fourteen_byte_entries_precede_an_offset_chain() {
    for (zeros, expected) in [(14, Some(14)), (84, Some(84)), (154, Some(154)), (16, None)] {
        let mut bytes = vec![0; zeros];
        bytes.extend_from_slice(&offset_chain());
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let reader = reader_over(&ctx, &bytes);
        assert_eq!(
            super::empty_chain_entries(&reader),
            expected,
            "{zeros} zero bytes"
        );
    }
}

/// Runs `check` on a reader over `bytes`.
fn with_reader(bytes: &[u8], check: impl FnOnce(&mut Reader<'_>)) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    check(&mut reader_over(&ctx, bytes));
}

/// An inline class declaration of schema 1.
fn declaration(name: &str) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xff, 1, 0];
    bytes.extend_from_slice(&u16::try_from(name.len()).expect("short name").to_le_bytes());
    bytes.extend_from_slice(name.as_bytes());
    bytes
}

/// The bytes of a plane record up to its name, with `mark` before the name.
fn plane_record_head(mark: u16) -> Vec<u8> {
    let mut bytes = Vec::new();
    put_u32(&mut bytes, 4);
    bytes.extend_from_slice(&[0; 7]);
    put_f64s(&mut bytes, &[1.0]);
    put_f64s(&mut bytes, &[0.0; 18]);
    bytes.extend_from_slice(&mark.to_le_bytes());
    bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 1, b'P', 0]);
    bytes
}

#[test]
fn a_named_plane_record_follows_a_reference_plane() {
    for (mark, ref_plane, expected) in
        [(0x100, true, true), (0x100, false, false), (0, true, false)]
    {
        let bytes = plane_record_head(mark);
        with_reader(&bytes, |r| {
            r.st.sk.set_ref_plane(ref_plane);
            assert_eq!(super::plane_record_at(r, 0, false), expected);
        });
    }
}

/// The bytes after an unnamed temporary axis's values: `lead` zero bytes, two f64 `0.5`, zero
/// bytes up to 93 and the next object's declaration.
fn temp_axis_halves(lead: usize, half: f64) -> Vec<u8> {
    let mut bytes = vec![0; lead];
    put_f64s(&mut bytes, &[half, half]);
    bytes.resize(super::TEMP_AXIS_HALVES_BLOCK, 0);
    bytes.extend(declaration("moRefPlaneParallelGeom_c"));
    bytes
}

#[test]
fn an_unnamed_temporary_axis_can_end_with_two_halves_among_93_zero_bytes() {
    for lead in [52, 53] {
        let bytes = temp_axis_halves(lead, 0.5);
        with_reader(&bytes, |r| {
            assert_eq!(super::temp_axis_halves_at(r, 0), Some(lead), "{lead}");
        });
    }
    for bytes in [temp_axis_halves(51, 0.5), temp_axis_halves(52, 0.25)] {
        with_reader(&bytes, |r| {
            assert_eq!(super::temp_axis_halves_at(r, 0), None);
        });
    }
    let mut bytes = temp_axis_halves(52, 0.5);
    bytes.truncate(super::TEMP_AXIS_HALVES_BLOCK);
    bytes.extend([1, 2, 3, 4]);
    with_reader(&bytes, |r| {
        assert_eq!(super::temp_axis_halves_at(r, 0), None);
    });
}

#[test]
fn a_named_plane_record_can_follow_a_null_pointer_or_a_converted_entity() {
    use crate::carchive::reader::Ptr;
    let object = |class: &str| Ptr::Obj {
        class: class.into(),
        value: V::None,
    };
    assert!(super::bare_plane_owner(&Ptr::Null));
    assert!(super::bare_plane_owner(&object("sgExtEnt_c")));
    assert!(!super::bare_plane_owner(&object("moCompRefPlane_c")));
}

/// A converted face's handle tail: twelve zero bytes, sixteen further bytes and the three i32
/// `-12345`.
fn extent_face_tail() -> Vec<u8> {
    let mut bytes = vec![0; 12];
    bytes.push(0x6f);
    bytes.resize(28, 0);
    bytes.extend_from_slice(&M12345);
    bytes
}

#[test]
fn a_converted_face_tail_starts_two_bytes_before_the_face_end() {
    let bytes = extent_face_tail();
    with_reader(&bytes, |r| {
        assert!(super::extent_face_tail_at(r, 2));
        assert!(!super::extent_face_tail_at(r, 0));
        assert!(!super::extent_face_tail_at(r, 3));
    });
    let mut bytes = extent_face_tail();
    bytes[4] = 1;
    with_reader(&bytes, |r| assert!(!super::extent_face_tail_at(r, 2)));
}

#[test]
fn a_chooser_can_write_u32_one_before_the_next_object_for_its_hop_lists() {
    let with = |word: u32, next: &[u8]| [&word.to_le_bytes()[..], next].concat();
    let next = declaration("moGeneralCurveRef_w");
    with_reader(&with(1, &next), |r| assert!(super::chooser_word_one_at(r)));
    with_reader(&with(0, &next), |r| assert!(!super::chooser_word_one_at(r)));
    with_reader(&with(1, &[0; 8]), |r| {
        assert!(!super::chooser_word_one_at(r));
    });
    with_reader(&with(5, &next), |r| assert!(super::chooser_word_one_at(r)));
    with_reader(&with(65, &next), |r| {
        assert!(!super::chooser_word_one_at(r));
    });
}

#[test]
fn a_chooser_can_write_a_small_u32_before_a_handle_block_for_its_hop_lists() {
    let handle = [&[0_u8; 12][..], &super::M12345].concat();
    let with = |word: u32, between: &[u8]| [&word.to_le_bytes()[..], between, &handle].concat();
    with_reader(&with(3, &[]), |r| {
        assert!(super::chooser_word_before_handle_block_at(r));
    });
    with_reader(&with(1, &[]), |r| {
        assert!(!super::chooser_word_before_handle_block_at(r));
    });
    with_reader(&with(65, &[]), |r| {
        assert!(!super::chooser_word_before_handle_block_at(r));
    });
    with_reader(&with(3, &declaration("moGeneralCurveRef_w")), |r| {
        assert!(!super::chooser_word_before_handle_block_at(r));
    });
}

#[test]
fn an_in_context_plane_can_end_with_u32_one_before_the_next_object() {
    let ending = |zeros: usize, after: usize| {
        let mut bytes = vec![0; zeros];
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(vec![0; after]);
        bytes.extend(declaration("moRefAxis_c"));
        bytes
    };
    with_reader(&ending(29, 0), |r| {
        assert_eq!(super::context_plane_word_end(r), Some(29));
    });
    with_reader(&ending(31, 15), |r| {
        assert_eq!(super::context_plane_word_end(r), None);
    });
}

/// The tail of an in-context box plane: a second frame of `values` f64 after its flag byte, the
/// trailer words with `kind`, `end`, and a declared object.
fn context_frame_tail(values: usize, kind: u32, end: &[u8]) -> (Vec<u8>, usize) {
    let mut bytes = vec![0; 31];
    bytes.push(1);
    bytes.extend([0; 15]);
    bytes.push(u8::from(values == 12));
    for _ in 0..values {
        bytes.extend(0.25_f64.to_le_bytes());
    }
    bytes.extend(1.0_f64.to_le_bytes());
    bytes.extend([0; 3]);
    bytes.extend(kind.to_le_bytes());
    bytes.extend((-1_i32).to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend(77_u32.to_le_bytes());
    bytes.extend(end);
    let next = bytes.len();
    bytes.extend(declaration("moCompFace_c"));
    (bytes, next)
}

#[test]
fn an_in_context_box_plane_tail_ends_after_its_second_frame_and_trailer() {
    for (values, end) in [
        (12, &[1, 0][..]),
        (3, &[1, 0][..]),
        (12, &[0; 4][..]),
        (12, &[1, 0, 0, 0, 0, 0, 0, 0][..]),
    ] {
        let (bytes, next) = context_frame_tail(values, 2, end);
        with_reader(&bytes, |r| {
            assert_eq!(super::context_frame_tail_end(r, 0), Some(next));
        });
    }
    let (sound, _) = context_frame_tail(12, 2, &[1, 0]);
    let mut no_lead = sound.clone();
    no_lead[31] = 0;
    let mut scaled = sound;
    scaled[48 + 12 * 8..48 + 13 * 8].copy_from_slice(&2.0_f64.to_le_bytes());
    let (kind, _) = context_frame_tail(12, 9, &[1, 0]);
    for bytes in [no_lead, scaled, kind] {
        with_reader(&bytes, |r| {
            assert_eq!(super::context_frame_tail_end(r, 0), None);
        });
    }
}

#[test]
fn a_plane_flag_value_tail_can_hold_u32_one_among_its_zero_bytes() {
    let mut bytes = vec![1, 0, 0];
    bytes.extend(0.0454_f64.to_le_bytes());
    bytes.extend([0; 48]);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0; 8]);
    let end = bytes.len();
    bytes.extend(declaration("moFromEndSpec_c"));
    with_reader(&bytes, |r| {
        assert_eq!(super::plane_flag_value_tail(r, 0), Some(end));
    });
    let mut other = bytes.clone();
    other[3 + 8 + 48] = 2;
    with_reader(&other, |r| {
        assert_eq!(super::plane_flag_value_tail(r, 0), None);
    });
}

#[test]
fn a_named_plane_record_follows_a_null_pointer() {
    let mut bytes = plane_record_head(0x100);
    bytes[0] = 5;
    with_reader(&bytes, |r| {
        assert!(super::plane_record_at(r, 0, true));
        assert!(!super::plane_record_at(r, 0, false));
    });
}

#[test]
fn a_wire_contact_can_write_a_flag_or_a_contact_list() {
    let mut flagged = Vec::new();
    put_f64s(&mut flagged, &[0.0, 0.0, 1.0]);
    flagged.extend_from_slice(&[0, 0, 0, 0, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
    put_u32(&mut flagged, 1);
    let end = flagged.len();
    flagged.extend(declaration("moX_c"));
    with_reader(&flagged, |r| {
        super::wirecontact(r).expect("flagged wire contact");
        assert_eq!(r.p, end);
    });
    let mut list = 1_u16.to_le_bytes().to_vec();
    list.extend(declaration("moNodeName_c"));
    list.extend_from_slice(&[0xff, 0xfe, 0xff, 1, b'A', 0]);
    with_reader(&list, |r| {
        let value = super::wirecontact(r).expect("wire contact list");
        assert!(matches!(value, V::List(ref items) if items.len() == 1));
        assert_eq!(r.p, list.len());
    });
}

#[test]
fn a_reference_curve_tail_ends_after_its_zero_bytes() {
    let mut bytes = vec![0; 16];
    put_f64s(&mut bytes, &[1.0]);
    bytes.push(0);
    bytes.extend_from_slice(&[0xff; 8]);
    bytes.extend_from_slice(&[0; 10]);
    let end = bytes.len();
    bytes.extend_from_slice(&[1, 0, 0, 0]);
    with_reader(&bytes, |r| {
        assert_eq!(super::ref_curve_tail_end(r, 0), Some(end));
    });
}

#[test]
fn a_reference_curve_group_reads_its_chains() {
    let mut bytes = 1_u16.to_le_bytes().to_vec();
    put_u32(&mut bytes, 1);
    bytes.extend_from_slice(&[0, 0]);
    put_f64s(&mut bytes, &[0.0]);
    bytes.extend_from_slice(&[0, 0]);
    put_u32(&mut bytes, 6);
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    for word in [1, 1, 0] {
        put_u32(&mut bytes, word);
    }
    put_f64s(&mut bytes, &[0.1, 0.2, 0.3, 0.1, 0.2, 0.3]);
    bytes.extend_from_slice(&[0; 2]);
    let end = bytes.len();
    bytes.extend_from_slice(&[0, 0, 0, 0, 2, 0, 1, 0]);
    with_reader(&bytes, |r| {
        assert_eq!(super::ingroup(r, 1), Ok(0));
        assert_eq!(r.p, end);
    });
}

#[test]
fn a_profile_point_form_ends_after_its_scale() {
    let mut bytes = vec![0; 8];
    put_f64s(&mut bytes, &[-0.59, 0.715, -2.075]);
    bytes.extend_from_slice(&[0; 8]);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, 0x41);
    bytes.extend_from_slice(&[0; 8]);
    put_f64s(&mut bytes, &[1.0]);
    let end = bytes.len();
    bytes.extend(declaration("moX_c"));
    with_reader(&bytes, |r| {
        assert_eq!(super::point_profile_end(r), Some(end));
        let (_, words) = super::point_profile(r, end).expect("point form");
        assert_eq!(words, V::List(vec![V::Int(1), V::Int(0x41)]));
        assert_eq!(r.p, end);
    });
}

#[test]
fn a_sketch_arc_circle_follows_its_parameter_range() {
    let mut bytes = vec![0];
    bytes.extend_from_slice(&[0xff; 8]);
    bytes.extend_from_slice(&[0; 6]);
    put_f64s(&mut bytes, &[0.0, -0.0273, -0.0746, 1.0, 0.0, 0.0, 0.103]);
    put_u32(&mut bytes, 0);
    bytes.extend_from_slice(&[0; 2]);
    let end = bytes.len();
    bytes.extend(declaration("moX_c"));
    with_reader(&bytes, |r| {
        assert!(super::arc_circle_at(r, 0));
        assert!(!super::arc_circle_at(r, 1));
        let (circle, flag) = super::arc_circle(r).expect("circle");
        assert_eq!(flag, 0);
        let V::List(values) = circle else {
            panic!("circle values");
        };
        assert_eq!(values.len(), 7);
        assert_eq!(r.p, end);
    });
}

#[test]
fn a_loft_synchronization_edge_handle_ends_before_the_next_object() {
    let mut bytes = Vec::new();
    for _ in 0..2 {
        put_u32(&mut bytes, 0xffff_cfc7);
    }
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 11000);
    bytes.extend_from_slice(&[0; 8]);
    put_f64s(&mut bytes, &[-0.0597, -0.0327, -0.0357, 22.5]);
    put_u32(&mut bytes, 1);
    bytes.extend_from_slice(&[0; 12]);
    put_f64s(&mut bytes, &[1.0]);
    bytes.extend_from_slice(&[0, 0, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0]);
    put_f64s(
        &mut bytes,
        &[
            -1.0, -1.0, 3.108, -1.0, -0.0597, -0.0551, 0.0, 5000.0, 5000.0, 5000.0,
        ],
    );
    put_u32(&mut bytes, 0);
    let end = bytes.len();
    bytes.extend(declaration("moX_c"));
    with_reader(&bytes, |r| {
        assert_eq!(end, super::SYNCH_EDGE_HANDLE);
        assert!(super::synch_edge_handle_at(r, 0));
        assert!(!super::synch_edge_handle_at(r, 4));
    });
}

#[test]
fn a_profile_valued_handle_form_ends_after_ten_values() {
    let mut bytes = vec![0; 8];
    put_u32(&mut bytes, 0x65);
    put_u32(&mut bytes, 1);
    put_u32(&mut bytes, u32::MAX);
    bytes.extend_from_slice(&[0; 2]);
    put_f64s(
        &mut bytes,
        &[
            -1.0, 0.0, -1.0, -1.0, 5000.0, 5000.0, 5000.0, 5000.0, 5000.0, 5000.0,
        ],
    );
    put_u32(&mut bytes, 0);
    let end = bytes.len();
    bytes.extend(declaration("moX_c"));
    with_reader(&bytes, |r| {
        assert_eq!(super::valued_handle_profile_end(r, 0), Some(end));
        assert_eq!(super::valued_handle_profile_end(r, 2), None);
    });
}

/// A framed UTF-16 `CString` of `text`.
fn cstring(text: &str) -> Vec<u8> {
    let mut bytes = vec![
        0xff,
        0xfe,
        0xff,
        u8::try_from(text.len()).expect("short text"),
    ];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// The tail of a handle with a string: the u32, u16 `0`, a null pointer, the
/// 20 bytes before the two i32 `-12345`, a zero u32, the version, 18 zero
/// bytes and the entity name.
fn named_handle_tail(version: u32) -> Vec<u8> {
    let mut bytes = vec![0; 4];
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&[0; 20]);
    bytes.extend_from_slice(&M12345[..8]);
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&version.to_le_bytes());
    bytes.extend_from_slice(&[0; 18]);
    bytes.extend(cstring("e"));
    bytes
}

/// Reads the tail at the start of `bytes`; returns its entity name and where
/// the read ended.
fn read_tail(bytes: &[u8]) -> Result<(Option<String>, usize), Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(11000));
    let tail = cseh_tail(&mut reader, false)?;
    let V::List(items) = tail else {
        panic!("a list");
    };
    let name = items.get(1).and_then(V::as_str).map(str::to_owned);
    Ok((name, reader.p))
}

/// A handle tail whose named block holds two u32 in place of its two i32 `-12345`, `version` and
/// `zeros` zero bytes before the name `e`.
fn worded_handle_tail(version: u32, zeros: usize) -> Vec<u8> {
    let mut bytes = vec![0; 28];
    bytes.extend_from_slice(&[1, 0, 0, 0, 2, 0, 0, 0]);
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&version.to_le_bytes());
    bytes.resize(bytes.len() + zeros, 0);
    bytes.extend(cstring("e"));
    bytes
}

/// [`read_tail`] in a file of `swVersion` `file_version`.
fn read_tail_at(bytes: &[u8], file_version: u32) -> Result<(Option<String>, usize), Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(file_version));
    let tail = cseh_tail(&mut reader, false)?;
    let V::List(items) = tail else {
        panic!("a list");
    };
    let name = items.get(1).and_then(V::as_str).map(str::to_owned);
    Ok((name, reader.p))
}

#[test]
fn a_worded_handle_tail_below_9000_reads_ten_zero_bytes_before_its_name() {
    for file_version in [5000, 7000, 8000] {
        let bytes = worded_handle_tail(4400, 10);
        assert_eq!(
            read_tail_at(&bytes, file_version),
            Ok((Some("e".to_owned()), bytes.len())),
            "{file_version}"
        );
    }
    let bytes = worded_handle_tail(9000, 18);
    assert_eq!(
        read_tail_at(&bytes, 9000),
        Ok((Some("e".to_owned()), bytes.len()))
    );
}

#[test]
fn a_handle_tail_with_a_string_holds_a_version_from_4400() {
    for version in [4400, 5000, 6000, 7000, 9000, 17000] {
        let bytes = named_handle_tail(version);
        assert_eq!(
            read_tail(&bytes),
            Ok((Some("e".to_owned()), bytes.len())),
            "{version}"
        );
    }
}

#[test]
fn a_handle_tail_with_a_string_and_a_zero_version_reads() {
    let bytes = named_handle_tail(0);
    assert_eq!(read_tail(&bytes), Ok((Some("e".to_owned()), bytes.len())));
}

#[test]
fn a_handle_tail_with_a_string_holds_a_version_from_3000_below_9000() {
    for version in [3000, 4300, 7050, 8999] {
        let bytes = named_handle_tail(version);
        assert_eq!(
            read_tail(&bytes),
            Ok((Some("e".to_owned()), bytes.len())),
            "{version}"
        );
    }
}

/// The tail of a handle with no string: the u32, u16 `0`, a null pointer, the 20 bytes before the two
/// i32 `-12345`, a zero u32, the version, `zeros` zero bytes and an f64 that is not zero.
fn handle_tail_before_data(version: u32, zeros: usize) -> Vec<u8> {
    let mut bytes = vec![0; 4];
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&[0; 20]);
    bytes.extend_from_slice(&M12345[..8]);
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&version.to_le_bytes());
    bytes.resize(bytes.len() + zeros, 0);
    bytes.extend_from_slice(&0.1_f64.to_le_bytes());
    bytes
}

#[test]
fn a_handle_tail_before_data_reads_for_a_zero_version_and_for_a_version_from_4400() {
    for (version, zeros, taken) in [(0, 16, 52), (4400, 20, 56), (7000, 20, 56), (0, 20, 56)] {
        let bytes = handle_tail_before_data(version, zeros);
        let (name, end) = read_tail(&bytes).expect("a tail");
        assert_eq!(name, None, "{version} {zeros}");
        assert_eq!(end, 4 + 2 + 2 + taken, "{version} {zeros}");
    }
}

#[test]
fn a_handle_tail_before_data_reads_a_version_from_3000_below_4400() {
    let bytes = handle_tail_before_data(4300, 20);
    let (name, end) = read_tail(&bytes).expect("a tail");
    assert_eq!(name, None);
    assert_eq!(end, 4 + 2 + 2 + 56);
}

#[test]
fn a_handle_tail_with_a_string_and_a_version_below_3000_stops() {
    let bytes = named_handle_tail(2900);
    assert!(matches!(read_tail(&bytes), Err(Stop::Bad(_))));
}

/// The bytes of a relation with no operands in a file from 10000: eight zero bytes, i32 `-1`,
/// `zeros` zero bytes, `flag`, the relation type, a u32, a u16 and u32 `0xfffe`.
fn relation_bytes(zeros: usize, flag: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; 8];
    bytes.extend_from_slice(&[0xff; 4]);
    bytes.extend(std::iter::repeat_n(0, zeros));
    bytes.extend_from_slice(flag);
    bytes.extend_from_slice(&17_u32.to_le_bytes());
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&0xfffe_u32.to_le_bytes());
    bytes
}

/// The bytes of a relation with no operands in a file before 10000: eight zero bytes, i32 `-1`,
/// fourteen zero bytes, the relation type, a u32, a u32 and u32 `0xfffe`.
fn relation_bytes_before_10000(third: u32) -> Vec<u8> {
    let mut bytes = vec![0; 8];
    bytes.extend_from_slice(&[0xff; 4]);
    bytes.extend_from_slice(&[0; 14]);
    bytes.extend_from_slice(&17_u32.to_le_bytes());
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend_from_slice(&third.to_le_bytes());
    bytes.extend_from_slice(&0xfffe_u32.to_le_bytes());
    bytes
}

/// Reads one relation from `bytes` followed by `tail` and padding, in a file of `version`;
/// returns where the read ended.
fn read_relation_then(bytes: &[u8], tail: &[u8], version: u32) -> Result<usize, Stop> {
    let mut padded = bytes.to_vec();
    padded.extend_from_slice(tail);
    padded.extend_from_slice(&[0; 64]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&padded, &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([(1, Arc::<str>::from("sgPointHandle"))]);
    let mut reader = Reader::new(&ctx, &padded, 0, known, 2, Some(version));
    let (group, kind) = core(&mut reader, 3)?;
    assert_eq!((group, kind), (3, Rel::Core));
    Ok(reader.p)
}

/// Reads one relation from `bytes` followed by padding, in a file of `version`.
fn read_relation(bytes: &[u8], version: u32) -> Result<usize, Stop> {
    read_relation_then(bytes, &[], version)
}

/// A handle of slot `slot` by its class tag (index 1).
fn point_handle(slot: u16) -> Vec<u8> {
    let mut bytes = vec![0x01, 0x80];
    bytes.extend_from_slice(&slot.to_le_bytes());
    bytes.extend_from_slice(&[0xff; 4]);
    bytes.extend_from_slice(&[0; 4]);
    bytes
}

#[test]
fn a_relation_before_10000_has_no_flag_word_and_a_u32_before_its_last_word() {
    for version in [6000, 9000] {
        for third in [0, 2] {
            let bytes = relation_bytes_before_10000(third);
            assert_eq!(read_relation(&bytes, version), Ok(bytes.len()), "{version}");
        }
    }
}

#[test]
fn a_relation_before_10000_reads_its_operand_handles_after_the_last_word() {
    let bytes = relation_bytes_before_10000(0);
    let mut tail = point_handle(5);
    tail.extend(point_handle(6));
    assert_eq!(
        read_relation_then(&bytes, &tail, 9000),
        Ok(bytes.len() + tail.len())
    );
}

#[test]
fn a_relation_from_10000_writes_a_flag_word_after_fourteen_zero_bytes() {
    for flag in [[0, 0], [1, 0]] {
        let bytes = relation_bytes(14, &flag);
        assert_eq!(read_relation(&bytes, 10000), Ok(bytes.len()), "{flag:?}");
        assert_eq!(read_relation(&bytes, 11000), Ok(bytes.len()), "{flag:?}");
    }
}

#[test]
fn a_relation_from_10000_in_the_form_before_10000_stops() {
    let bytes = relation_bytes_before_10000(0);
    for version in [10000, 11000] {
        assert!(
            matches!(read_relation(&bytes, version), Err(Stop::Bad(_))),
            "{version}"
        );
    }
}

#[test]
fn a_relation_from_18000_writes_a_seventeen_byte_run() {
    let bytes = relation_bytes(15, &[0, 0]);
    assert_eq!(read_relation(&bytes, 18000), Ok(bytes.len()));
}

/// The 17-byte attribute record every sketch record starts with.
fn attribute_record() -> Vec<u8> {
    let mut bytes = vec![0xff, 0xff, 0x1f, 0x00, 0x03];
    bytes.extend_from_slice(&[0xff; 8]);
    bytes.extend_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    bytes
}

/// A line record: the head, a null object pointer, `zeros` zero bytes, the endpoint indices,
/// a u32, f64 `-1`, curve type `0` and the ending.
fn line_bytes(zeros: usize, indices: [u16; 2]) -> Vec<u8> {
    let mut bytes = attribute_record();
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&[0xff, 0xff, 0xff, 0xff]);
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&4_u16.to_le_bytes());
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend_from_slice(&1.0_f64.to_le_bytes());
    bytes.extend(std::iter::repeat_n(0, zeros));
    for index in indices {
        bytes.extend_from_slice(&index.to_le_bytes());
    }
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&(-1.0_f64).to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&9_u32.to_le_bytes());
    bytes
}

/// Reads one line record from `bytes` followed by padding; returns where the read ended.
fn read_line(bytes: &[u8], version: u32) -> Result<usize, Stop> {
    let mut padded = bytes.to_vec();
    padded.extend_from_slice(&[0; 64]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&padded, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &padded, 0, HashMap::new(), 0, Some(version));
    line(&mut reader)?;
    Ok(reader.p)
}

#[test]
fn a_line_before_11000_holds_its_endpoint_indices_at_once_for_any_first_index() {
    for indices in [[0, 1], [0, 0x40], [2, 3], [0x120, 4]] {
        let bytes = line_bytes(0, indices);
        assert_eq!(read_line(&bytes, 10000), Ok(bytes.len()), "{indices:?}");
    }
}

#[test]
fn a_line_from_11000_holds_eight_zero_bytes_before_its_endpoint_indices() {
    for indices in [[0, 1], [0, 0], [3, 4]] {
        let bytes = line_bytes(8, indices);
        assert_eq!(read_line(&bytes, 11000), Ok(bytes.len()), "{indices:?}");
    }
}

#[test]
fn a_line_with_a_short_zero_run_before_its_endpoint_indices_stops() {
    let bytes = line_bytes(4, [0, 1]);
    assert!(matches!(read_line(&bytes, 11000), Err(Stop::Bad(_))));
}

#[test]
fn an_open_selector_line_preserves_endpoint_cells_without_resolving_them() {
    for (zeros, version) in [(0, 10000), (8, 11000)] {
        for indices in [[0_u16, 1], [3, 4], [u16::MAX, 2]] {
            let mut bytes = line_bytes(zeros, indices);
            let end = bytes.len();
            let selector = crate::layout::sketch_record_head::SELECTOR;
            bytes[selector..selector + 2].copy_from_slice(&5_u16.to_le_bytes());
            bytes.extend_from_slice(&[0; 64]);
            let arena = DecodeArena::new();
            let (ctx, _root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
                    .expect("context");
            let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(version));
            let value = line(&mut reader).expect("line record");
            assert_eq!(reader.p, end);
            assert_eq!(value.get("sel"), &V::from(5_u16));
            assert_eq!(value.get("i0"), &V::from(indices[0]));
            assert_eq!(value.get("i1"), &V::from(indices[1]));
        }
    }
}

/// A record head up to the f64 `1` at +48 whose object pointer is an `sgExtEnt_c` holding a
/// null pointer.
fn projected_head() -> Vec<u8> {
    let mut bytes = attribute_record();
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&[0xff; 4]);
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    bytes.extend_from_slice(b"\xff\xff\x01\x00\x0a\x00sgExtEnt_c");
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&4_u16.to_le_bytes());
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend_from_slice(&1.0_f64.to_le_bytes());
    bytes
}

/// Runs the probe on `bytes` and returns its answer and the read position after it.
fn probe_listed_point(bytes: &[u8]) -> (Result<bool, Stop>, usize) {
    let mut padded = bytes.to_vec();
    padded.extend_from_slice(&[0; 64]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&padded, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &padded, 0, HashMap::new(), 0, Some(11000));
    let found = listed_point_follows(&mut reader);
    (found, reader.p)
}

#[test]
fn a_projected_record_with_a_coordinate_mask_is_a_point_among_the_curves() {
    for mask in [0x001e_u16, 0x001f, 0x000e] {
        let mut bytes = projected_head();
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&mask.to_le_bytes());
        bytes.extend_from_slice(&0.25_f64.to_le_bytes());
        bytes.extend_from_slice(&0.5_f64.to_le_bytes());
        assert_eq!(probe_listed_point(&bytes), (Ok(true), 0), "{mask:#x}");
    }
}

#[test]
fn a_projected_record_with_endpoint_indices_and_f64_minus_one_is_a_curve() {
    let mut bytes = projected_head();
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&0x001e_u16.to_le_bytes());
    bytes.extend_from_slice(&3_u16.to_le_bytes());
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&(-1.0_f64).to_le_bytes());
    assert_eq!(probe_listed_point(&bytes), (Ok(false), 0));
}

#[test]
fn a_record_with_a_null_object_pointer_is_not_probed() {
    let bytes = line_bytes(8, [0x1e, 3]);
    assert_eq!(probe_listed_point(&bytes), (Ok(false), 0));
}

/// The declaration of a class that follows a plane trailer.
const NEXT_DECLARATION: &[u8] = b"\xff\xff\x01\x00\x08\x00sgSketch";

/// A plane trailer for a block definition: the zero bytes, the kind byte, 12 more bytes, the u32,
/// the two counts, a 16-byte GUID, a u32, `zeros` zero bytes and a class declaration.
fn block_definition_trailer(zeros: usize) -> Vec<u8> {
    let mut bytes = vec![0, 0, 0, 4, 0, 0, 0];
    bytes.extend_from_slice(&[0; 12]);
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend((1_u8..=16).map(|byte| byte.wrapping_mul(7)));
    bytes.extend_from_slice(&0x0012_0034_u32.to_le_bytes());
    bytes.resize(bytes.len() + zeros, 0);
    bytes.extend_from_slice(NEXT_DECLARATION);
    bytes
}

/// Reads the plane trailer at the start of `bytes`; returns the result and the read position.
fn read_plane_trailer(bytes: &[u8]) -> (Result<(), Stop>, usize) {
    let mut padded = bytes.to_vec();
    padded.extend_from_slice(&[0; 64]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&padded, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &padded, 0, HashMap::new(), 0, Some(11000));
    (planetrailer(&mut reader, false), reader.p)
}

/// A short plane trailer: the zero bytes, the kind byte, i32 `-5`, u32 `0`, the identifier, the
/// u32 after it and `rest`.
fn short_plane_trailer(word: u32, rest: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0, 0, 0, 4, 0, 0, 0];
    bytes.extend_from_slice(&(-5_i32).to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&0x7b_u32.to_le_bytes());
    bytes.extend_from_slice(&word.to_le_bytes());
    bytes.extend_from_slice(rest);
    bytes
}

/// Reads the short plane trailer at the start of `bytes`; returns the result and the read
/// position.
fn read_short_plane_trailer(bytes: &[u8]) -> (Result<(), Stop>, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(11000));
    (planetrailer(&mut reader, true), reader.p)
}

#[test]
fn a_short_plane_trailer_ends_with_u32_zero_and_u32_one() {
    for word in [0, 1, 6] {
        let mut rest = 0_u32.to_le_bytes().to_vec();
        rest.extend_from_slice(&1_u32.to_le_bytes());
        let end = short_plane_trailer(word, &rest).len();
        rest.extend_from_slice(NEXT_DECLARATION);
        let bytes = short_plane_trailer(word, &rest);
        assert_eq!(read_short_plane_trailer(&bytes), (Ok(()), end), "{word}");
    }
}

#[test]
fn a_short_plane_trailer_can_end_with_u32_zero_before_the_next_object() {
    let mut rest = 0_u32.to_le_bytes().to_vec();
    rest.extend_from_slice(NEXT_DECLARATION);
    let bytes = short_plane_trailer(0, &rest);
    assert_eq!(
        read_short_plane_trailer(&bytes),
        (Ok(()), bytes.len() - NEXT_DECLARATION.len())
    );
}

#[test]
fn a_short_plane_trailer_with_u32_zero_and_no_object_after_it_stops() {
    let mut rest = 0_u32.to_le_bytes().to_vec();
    rest.extend_from_slice(&[0x12, 0x34, 0, 0]);
    rest.extend_from_slice(NEXT_DECLARATION);
    let bytes = short_plane_trailer(0, &rest);
    assert!(matches!(
        read_short_plane_trailer(&bytes).0,
        Err(Stop::Bad(_))
    ));
}

#[test]
fn a_plane_trailer_holds_a_block_definition_identity_before_six_or_eight_zero_bytes() {
    for zeros in [6, 8] {
        let bytes = block_definition_trailer(zeros);
        assert_eq!(
            read_plane_trailer(&bytes),
            (Ok(()), bytes.len() - NEXT_DECLARATION.len()),
            "{zeros}"
        );
    }
}

/// A long plane trailer with `hops` first-list hops, then `end`.
fn long_trailer_ending(hops: &[u16], end: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0, 0, 0];
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(&(-1_i32).to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&101_u32.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&u16::try_from(hops.len()).expect("hop count").to_le_bytes());
    for hop in hops {
        bytes.extend_from_slice(&hop.to_le_bytes());
    }
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(end);
    bytes
}

/// Reads an unpadded long plane trailer: the result, the read position and the layout assumptions
/// the read recorded. The padded helper cannot see the end of the stream.
fn read_unpadded_plane_trailer(bytes: &[u8]) -> (Result<(), Stop>, usize, Vec<String>) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(11000));
    let read = planetrailer(&mut reader, false);
    let at = reader.p;
    (read, at, reader.layout_assumptions)
}

#[test]
fn a_plane_trailer_closing_back_reference_can_be_the_last_bytes_of_the_stream() {
    let pointer = 0x0231_u16.to_le_bytes();
    let mut followed_by_zeros = pointer.to_vec();
    followed_by_zeros.extend_from_slice(&[0; 4]);
    for end in [&pointer[..], &followed_by_zeros[..]] {
        let bytes = long_trailer_ending(&[], end);
        let (read, at, assumptions) = read_unpadded_plane_trailer(&bytes);
        assert_eq!((read, at), (Ok(()), bytes.len()), "{end:?}");
        assert_eq!(
            assumptions,
            ["plane trailer: assume the closing back-reference ends the stream"],
            "{end:?}"
        );
    }
}

#[test]
fn a_plane_trailer_closing_back_reference_before_the_next_object_takes_the_earlier_reading() {
    let mut end = 0x0231_u16.to_le_bytes().to_vec();
    end.extend_from_slice(NEXT_DECLARATION);
    let bytes = long_trailer_ending(&[], &end);
    let (read, at, assumptions) = read_unpadded_plane_trailer(&bytes);
    assert_eq!((read, at), (Ok(()), bytes.len() - NEXT_DECLARATION.len()));
    assert!(assumptions.is_empty());
}

#[test]
fn a_plane_trailer_closing_back_reference_stops_when_the_stream_does_not_end_there() {
    let bytes = long_trailer_ending(&[], &[0x31, 0x02, 0x11, 0x22, 0x33, 0x44]);
    assert!(matches!(
        read_unpadded_plane_trailer(&bytes).0,
        Err(Stop::Bad(_))
    ));
    let mut end = 0x0231_u16.to_le_bytes().to_vec();
    end.extend_from_slice(&[0; 4]);
    end.extend_from_slice(NEXT_DECLARATION);
    let bytes = long_trailer_ending(&[], &end);
    assert!(matches!(
        read_unpadded_plane_trailer(&bytes).0,
        Err(Stop::Bad(_))
    ));
}

#[test]
fn a_plane_trailer_with_a_hop_does_not_close_at_the_stream_end() {
    let mut end = 0x0231_u16.to_le_bytes().to_vec();
    end.extend_from_slice(&[0; 4]);
    let bytes = long_trailer_ending(&[0x0231], &end);
    assert!(matches!(
        read_unpadded_plane_trailer(&bytes).0,
        Err(Stop::Bad(_))
    ));
}

#[test]
fn a_plane_trailer_with_a_block_definition_identity_and_another_zero_run_stops() {
    for zeros in [4, 7] {
        let bytes = block_definition_trailer(zeros);
        assert!(matches!(read_plane_trailer(&bytes).0, Err(Stop::Bad(_))));
    }
}

/// A `moUnitComponent_c` declaration and body as a file of `file_version` writes it, then the
/// owner component's zero byte and a null entity pointer.
fn unit_component(file_version: u32) -> Vec<u8> {
    let mut bytes = b"\xff\xff\x01\x00\x11\x00moUnitComponent_c".to_vec();
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&[0; 41]);
    if file_version >= 11000 {
        bytes.extend_from_slice(&[0xff; 16]);
        bytes.extend_from_slice(&[0; 8]);
    }
    bytes.extend_from_slice(&[0; 3]);
    bytes
}

/// An external reference to an edge in a file of `swVersion` `file_version`: a `moCompEdge_c` holding a
/// `moUnitComponent_c` and a null pointer, then `zeros` zero bytes, the two i32 `-12345`, four zero bytes,
/// `version`, eighteen zero bytes and the name `e`.
fn external_edge(file_version: u32, zeros: usize, version: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"\xff\xff\x01\x00\x0c\x00moCompEdge_c");
    bytes.extend(unit_component(file_version));
    bytes.resize(bytes.len() + zeros, 0);
    bytes.extend_from_slice(&M12345[..8]);
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&version.to_le_bytes());
    bytes.extend_from_slice(&[0; 18]);
    bytes.extend(cstring("e"));
    bytes
}

/// Reads the reference at the start of `bytes` in a file of `swVersion` `version`; returns the name of
/// the external entity and where the read ended.
fn read_external_edge(bytes: &[u8], version: u32) -> Result<(Option<String>, usize), Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(version));
    let value = sketchextref(&mut reader)?;
    let name = value
        .as_list()
        .and_then(|items| items.get(1))
        .and_then(V::as_list)
        .and_then(|items| items.get(1))
        .and_then(V::as_str)
        .map(str::to_owned);
    Ok((name, reader.p))
}

#[test]
fn an_external_edge_before_10000_holds_its_handle_block_82_bytes_after_the_component() {
    for version in [4400, 7000] {
        let bytes = external_edge(9000, 82, version);
        assert_eq!(
            read_external_edge(&bytes, 9000),
            Ok((Some("e".to_owned()), bytes.len())),
            "{version}"
        );
    }
}

#[test]
fn an_external_edge_from_11000_holds_its_handle_block_86_bytes_after_the_component() {
    for version in [4400, 6000, 9000] {
        let bytes = external_edge(11000, 86, version);
        assert_eq!(
            read_external_edge(&bytes, 11000),
            Ok((Some("e".to_owned()), bytes.len())),
            "{version}"
        );
    }
}

#[test]
fn an_external_edge_from_10000_with_the_handle_block_82_bytes_after_the_component_is_not_read() {
    let bytes = external_edge(10000, 82, 7000);
    let (name, end) = read_external_edge(&bytes, 10000).expect("an entry");
    assert_eq!(name, None);
    assert!(end < bytes.len());
}

/// An external reference to a vertex: a `moCompVertex_c` holding a `moUnitComponent_c` and a null pointer,
/// then six zero bytes, the handle block of a vertex with a name (`near` bytes shorter before 10000) and
/// the name `v`.
fn external_vertex(file_version: u32, near: usize, version: u32, tail_zeros: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"\xff\xff\x01\x00\x0e\x00moCompVertex_c");
    bytes.extend(unit_component(file_version));
    bytes.extend_from_slice(&[0; 6]);
    bytes.resize(bytes.len() + 20 - near, 0);
    bytes.extend_from_slice(&M12345[..8]);
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&version.to_le_bytes());
    bytes.resize(bytes.len() + tail_zeros, 0);
    bytes.extend(cstring("v"));
    bytes
}

/// The name of the vertex that `sketchextref` reads at the start of `bytes` and where the read ended.
fn read_external_vertex(bytes: &[u8], version: u32) -> Result<(Option<String>, usize), Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(version));
    let value = sketchextref(&mut reader)?;
    let name = value
        .as_list()
        .and_then(|items| items.get(2))
        .and_then(V::as_str)
        .map(str::to_owned);
    Ok((name, reader.p))
}

#[test]
fn a_vertex_with_a_name_ends_its_handle_block_at_the_name() {
    for version in [0, 4400, 7000, 9000, 17000] {
        let bytes = external_vertex(11000, 0, version, 18);
        assert_eq!(
            read_external_vertex(&bytes, 11000),
            Ok((Some("v".to_owned()), bytes.len())),
            "{version}"
        );
    }
}

#[test]
fn a_vertex_with_a_name_before_9000_writes_ten_zero_bytes_after_the_version() {
    for (file_version, version) in [
        (4700, 4400),
        (5000, 5000),
        (6000, 4400),
        (7000, 7000),
        (8000, 8000),
    ] {
        let bytes = external_vertex(file_version, 4, version, 10);
        assert_eq!(
            read_external_vertex(&bytes, file_version),
            Ok((Some("v".to_owned()), bytes.len())),
            "{file_version}"
        );
    }
}

#[test]
fn a_vertex_with_a_name_reads_ten_zero_bytes_after_the_version_only_before_9000() {
    let named = |bytes: &[u8], version| {
        read_external_vertex(bytes, version) == Ok((Some("v".to_owned()), bytes.len()))
    };
    assert!(!named(&external_vertex(9000, 4, 9000, 10), 9000));
    assert!(!named(&external_vertex(7000, 4, 7000, 9), 7000));
}

/// [`external_vertex`] with two other u32 in place of its two i32 `-12345`.
fn external_vertex_with_words(file_version: u32, version: u32, tail_zeros: usize) -> Vec<u8> {
    let mut bytes = external_vertex(file_version, 4, version, tail_zeros);
    let at = bytes
        .windows(8)
        .position(|window| window == &M12345[..8])
        .expect("sentinels");
    bytes[at..at + 8].copy_from_slice(&[1, 0, 0, 0, 2, 0, 0, 0]);
    bytes
}

#[test]
fn a_named_vertex_block_with_two_words_below_9000_writes_ten_zero_bytes_after_the_version() {
    let named = |bytes: &[u8], version| {
        read_external_vertex(bytes, version) == Ok((Some("v".to_owned()), bytes.len()))
    };
    for version in [5000, 7000, 8000] {
        assert!(
            named(&external_vertex_with_words(version, 4400, 10), version),
            "{version}"
        );
    }
    assert!(named(&external_vertex_with_words(9000, 9000, 18), 9000));
    assert!(!named(&external_vertex_with_words(9000, 9000, 10), 9000));
}

#[test]
fn a_vertex_with_a_name_before_10000_holds_its_handle_block_four_bytes_nearer() {
    for version in [0, 4400, 9000] {
        let bytes = external_vertex(9000, 4, version, 18);
        assert_eq!(
            read_external_vertex(&bytes, 9000),
            Ok((Some("v".to_owned()), bytes.len())),
            "{version}"
        );
    }
}

#[test]
fn a_vertex_block_of_the_later_layout_before_10000_reads_its_name_and_the_earlier_layout_from_10000_does_not(
) {
    let bytes = external_vertex(9000, 0, 7000, 18);
    assert_eq!(
        read_external_vertex(&bytes, 9000),
        Ok((Some("v".to_owned()), bytes.len()))
    );
    let bytes = external_vertex(11000, 4, 7000, 18);
    let (name, end) = read_external_vertex(&bytes, 11000).expect("an entry");
    assert_eq!(name, None);
    assert!(end < bytes.len());
}

#[test]
fn a_vertex_handle_block_with_a_version_below_4400_or_a_short_zero_run_is_not_read_as_named() {
    for (version, tail_zeros) in [(4300, 18), (7000, 17)] {
        let bytes = external_vertex(11000, 0, version, tail_zeros);
        let (name, end) = read_external_vertex(&bytes, 11000).expect("an entry");
        assert_eq!(name, None, "{version} {tail_zeros}");
        assert!(end < bytes.len());
    }
}

/// Four zero bytes, `lead` zero bytes, the 76 bytes of a settings block (its head `01 00 01 00`)
/// and an empty `CString`.
fn zero_word_then_settings_block(lead: usize) -> Vec<u8> {
    let mut bytes = vec![0; 4 + lead];
    bytes.extend([1, 0, 1, 0]);
    bytes.resize(4 + lead + 76, 9);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes
}

/// Whether the zero word of the settings block lies behind position `at` of `bytes`.
fn zeros_behind_at(bytes: &[u8], at: usize) -> bool {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(11000));
    reader.p = at;
    settings_zeros_behind(&reader)
}

#[test]
fn the_zero_word_of_a_settings_block_can_lie_behind_the_reader() {
    for lead in [0, 2] {
        let bytes = zero_word_then_settings_block(lead);
        assert!(zeros_behind_at(&bytes, 4), "{lead}");
    }
}

#[test]
fn a_zero_word_ahead_of_the_reader_is_not_one_behind_it() {
    let bytes = zero_word_then_settings_block(0);
    assert!(!zeros_behind_at(&bytes, 0));
}

#[test]
fn a_settings_block_whose_string_stands_elsewhere_has_no_zero_word_behind() {
    for lead in [0, 2] {
        let mut bytes = zero_word_then_settings_block(lead);
        let at = bytes.len() - 4;
        bytes[at] = 0;
        assert!(!zeros_behind_at(&bytes, 4), "{lead}");
    }
    let mut padded = zero_word_then_settings_block(0);
    padded.insert(4, 0);
    padded.insert(4, 0);
    padded.insert(4, 0);
    assert!(!zeros_behind_at(&padded, 4));
}

#[test]
fn a_zero_word_behind_the_reader_needs_four_zero_bytes_there() {
    let mut bytes = zero_word_then_settings_block(0);
    bytes[3] = 7;
    assert!(!zeros_behind_at(&bytes, 4));
    let short = [0, 0, 0xff, 0xfe, 0xff, 0];
    assert!(!zeros_behind_at(&short, 2));
}

/// A temporary axis whose context pointer is null: the entry, `00 00 01 00`, the null pointer, a zero
/// u32, an identifier, twelve zero bytes, `block`, seven f64, `scalar_zeros` zero bytes and a name.
fn temp_axis(block: &[u8], scalar_zeros: usize) -> Vec<u8> {
    let mut bytes = vec![0, 0];
    bytes.extend_from_slice(&[0, 0, 1, 0]);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&0x2a_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 12]);
    bytes.extend_from_slice(block);
    for value in [0.25_f64, 0.5, 0.75, 1.5, 0.0, 0.0, 1.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.resize(bytes.len() + scalar_zeros, 0);
    bytes.extend(cstring("n"));
    bytes
}

/// The block of a temporary axis that holds two handle words: the words, a zero u32, a stream address
/// and `zeros` zero bytes.
fn handle_pair_block(address: u32, zeros: usize) -> Vec<u8> {
    let mut bytes = M12345[..8].to_vec();
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&address.to_le_bytes());
    bytes.resize(bytes.len() + zeros, 0);
    bytes
}

/// The block of a temporary axis that holds three handle words: the words, a zero u32 and twenty zero
/// bytes.
fn handle_triple_block() -> Vec<u8> {
    let mut bytes = M12345.to_vec();
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&[0; 20]);
    bytes
}

/// Reads the temporary axis at the start of `bytes` in a file of `swVersion` `version`; returns where the
/// read ended.
fn read_temp_axis(bytes: &[u8], version: u32) -> Result<usize, Stop> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(version));
    tempaxis(&mut reader)?;
    Ok(reader.p)
}

#[test]
fn a_temporary_axis_with_two_handle_words_holds_an_address_and_sixteen_zero_bytes() {
    for (version, scalar_zeros) in [(9000, 7), (11000, 7), (15000, 59)] {
        for address in [0, 0x1130, 0x2328] {
            let bytes = temp_axis(&handle_pair_block(address, 16), scalar_zeros);
            assert_eq!(
                read_temp_axis(&bytes, version),
                Ok(bytes.len()),
                "{version} {address}"
            );
        }
    }
}

#[test]
fn a_temporary_axis_with_two_handle_words_before_9000_holds_eight_zero_bytes() {
    for version in [7000, 8000] {
        for address in [0x1130, 0x1b58, 0x1f40] {
            let bytes = temp_axis(&handle_pair_block(address, 8), 7);
            assert_eq!(
                read_temp_axis(&bytes, version),
                Ok(bytes.len()),
                "{version} {address}"
            );
        }
    }
    let wide = temp_axis(&handle_pair_block(0x1f40, 16), 7);
    assert_ne!(read_temp_axis(&wide, 8000), Ok(wide.len()));
    let narrow = temp_axis(&handle_pair_block(0x1f40, 8), 7);
    assert!(matches!(read_temp_axis(&narrow, 9000), Err(Stop::Bad(_))));
}

#[test]
fn a_temporary_axis_tail_below_9000_can_be_eight_zero_bytes() {
    for point_x in [0.25, 0.0] {
        a_temporary_axis_tail_of_eight_zero_bytes_reads_with(point_x);
    }
}

/// Eight zero bytes, an axis through (`point_x`, 0.5, 0) with a scalar and the unit direction
/// (0, 0, 1), seven zero bytes and the name `n`, read by [`tempaxis_tail`] at 7000, 8000 and 9000.
fn a_temporary_axis_tail_of_eight_zero_bytes_reads_with(point_x: f64) {
    let mut bytes = vec![0; 8];
    put_f64s(&mut bytes, &[point_x, 0.5, 0.0, 1.5, 0.0, 0.0, 1.0]);
    bytes.extend([0; 7]);
    bytes.extend(cstring("n"));
    let read = |version| {
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(version));
        tempaxis_tail(&mut reader, "tail").map(|()| reader.p)
    };
    assert_eq!(read(7000), Ok(8), "{point_x}");
    assert_eq!(read(8000), Ok(8), "{point_x}");
    assert_ne!(read(9000), Ok(8), "{point_x}");
}

#[test]
fn a_temporary_axis_tail_below_9000_needs_a_unit_direction_and_a_name() {
    let mut bytes = vec![0; 8];
    put_f64s(&mut bytes, &[0.25, 0.5, 0.0, 1.5, 0.0, 0.5, 0.5]);
    bytes.extend([0; 7]);
    bytes.extend(cstring("n"));
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(7000));
    assert!(tempaxis_tail(&mut reader, "tail").is_err());
}

#[test]
fn a_temporary_axis_with_no_name_ends_at_the_next_object() {
    let mut bytes = temp_axis(&handle_pair_block(0x1130, 16), 0);
    bytes.truncate(bytes.len() - cstring("n").len());
    let values_end = bytes.len();
    bytes.resize(values_end + 54, 0);
    let next = bytes.len();
    bytes.extend_from_slice(&[0xff, 0xff, 1, 0, 14, 0]);
    bytes.extend_from_slice(b"moDisplayDim_c");
    assert_eq!(read_temp_axis(&bytes, 20000), Ok(next));
    // Without an object after the zero bytes, the name is required.
    bytes.truncate(next);
    bytes.resize(next + 16, 0);
    assert!(read_temp_axis(&bytes, 20000).is_err());
}

#[test]
fn a_line_axis_whose_temporary_axis_holds_the_axis_ends_at_the_next_object() {
    let mut bytes = Vec::new();
    put_f64s(&mut bytes, &[0.0; 14]);
    bytes.extend(inline_declaration("moTempAxisRef_w"));
    let mut axis = temp_axis(&handle_pair_block(0x1130, 16), 0);
    axis.truncate(axis.len() - cstring("n").len());
    bytes.extend(axis);
    bytes.resize(bytes.len() + 52, 0);
    let next = bytes.len();
    bytes.extend(inline_declaration("moDisplayDim_c"));
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(20000));
    crate::carchive::rules::feature::lineaxis(&mut reader).expect("the line axis reads");
    assert_eq!(reader.p, next);
}

#[test]
fn a_line_axis_whose_temporary_axis_ends_with_two_halves_ends_at_the_next_object() {
    let mut bytes = Vec::new();
    put_f64s(&mut bytes, &[0.0; 14]);
    bytes.extend(inline_declaration("moTempAxisRef_w"));
    let mut axis = temp_axis(&handle_pair_block(0x1130, 16), 0);
    axis.truncate(axis.len() - cstring("n").len());
    bytes.extend(axis);
    bytes.resize(bytes.len() + 52, 0);
    put_f64s(&mut bytes, &[0.5, 0.5]);
    bytes.resize(bytes.len() + super::TEMP_AXIS_HALVES_BLOCK - 52 - 16, 0);
    let next = bytes.len();
    bytes.extend(inline_declaration("moDisplayDim_c"));
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(20000));
    crate::carchive::rules::feature::lineaxis(&mut reader).expect("the line axis reads");
    assert_eq!(reader.p, next);
}

#[test]
fn a_temporary_axis_with_three_handle_words_still_reads() {
    let bytes = temp_axis(&handle_triple_block(), 7);
    assert_eq!(read_temp_axis(&bytes, 9000), Ok(bytes.len()));
}

#[test]
fn a_temporary_axis_with_two_handle_words_and_another_zero_run_stops() {
    for zeros in [12, 15, 20] {
        let bytes = temp_axis(&handle_pair_block(0x1130, zeros), 7);
        assert!(
            matches!(read_temp_axis(&bytes, 9000), Err(Stop::Bad(_))),
            "{zeros}"
        );
    }
}

#[test]
fn a_temporary_axis_with_two_handle_words_and_no_zero_u32_stops() {
    let mut block = handle_pair_block(0x1130, 16);
    block[8] = 1;
    let bytes = temp_axis(&block, 7);
    assert!(matches!(read_temp_axis(&bytes, 9000), Err(Stop::Bad(_))));
}

/// A plane trailer that a `moContourChooser_c` follows: the zero bytes, the kind byte, 12 more bytes, the u16 `1` and
/// the chooser (a declaration, u16 `0` and a box count of `0`), then `after`.
fn chooser_trailer(after: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0, 0, 0, 4, 0, 0, 0];
    bytes.extend_from_slice(&[0; 12]);
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(b"\xff\xff\x01\x00\x12\x00moContourChooser_c");
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(after);
    bytes
}

/// A class declaration that opens the next object.
const NEXT_OBJECT: &[u8] = b"\xff\xff\x01\x00\x0d\x00moExtrusion_c";

#[test]
fn a_plane_trailer_with_a_chooser_ends_where_an_object_follows_the_chooser_at_once() {
    let bytes = chooser_trailer(NEXT_OBJECT);
    assert_eq!(
        read_plane_trailer(&bytes),
        (Ok(()), bytes.len() - NEXT_OBJECT.len())
    );
}

#[test]
fn a_plane_trailer_with_a_chooser_ends_where_an_object_follows_an_empty_hop_list_at_once() {
    let mut after = vec![0, 0];
    after.extend_from_slice(NEXT_OBJECT);
    let bytes = chooser_trailer(&after);
    assert_eq!(
        read_plane_trailer(&bytes),
        (Ok(()), bytes.len() - NEXT_OBJECT.len())
    );
}

#[test]
fn a_plane_trailer_with_a_chooser_holds_an_empty_hop_list_and_two_zero_bytes() {
    let mut after = vec![0; 4];
    after.extend_from_slice(NEXT_OBJECT);
    let bytes = chooser_trailer(&after);
    assert_eq!(
        read_plane_trailer(&bytes),
        (Ok(()), bytes.len() - NEXT_OBJECT.len())
    );
}

#[test]
fn a_plane_trailer_with_a_chooser_and_no_object_or_zero_bytes_after_its_hops_stops() {
    let mut after = vec![0, 0, 1, 0];
    after.extend_from_slice(&[0x11; 4]);
    let bytes = chooser_trailer(&after);
    assert!(matches!(read_plane_trailer(&bytes).0, Err(Stop::Bad(_))));
}

/// A point handle's tail can end, after the point, with u32 `0` before the next object.
#[test]
fn a_point_handle_tail_can_end_with_a_zero_word() {
    let mut bytes = vec![0; 4];
    bytes.extend_from_slice(&[1, 0]);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&[0; 20]);
    bytes.extend_from_slice(&M12345);
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&18000_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 12]);
    bytes.extend_from_slice(&[0xff; 4]);
    put_f64s(&mut bytes, &[0.015, 0.015, -0.022]);
    bytes.extend_from_slice(&[0; 4]);
    let end = bytes.len();
    bytes.extend(crate::test_support::carchive::declaration("moCompFace_c"));
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(18000));
    let tail = cseh_tail(&mut reader, false).expect("the tail reads");
    let V::List(items) = tail else {
        panic!("a list");
    };
    assert_eq!(items.get(1).and_then(V::as_list).map(<[V]>::len), Some(3));
    assert_eq!(reader.p, end);
}

/// Reads the end of a dimension tail at the start of `bytes` under the class map `known`.
fn tail_handle_end_of(bytes: &[u8], known: &[(u32, &str)]) -> Option<usize> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let known = known
        .iter()
        .map(|&(index, name)| (index, Arc::<str>::from(name)))
        .collect();
    let reader = Reader::new(&ctx, bytes, 0, known, 8, Some(18000));
    super::tail_handle_end(&reader).expect("the tail reads")
}

/// A dimension tail's three u16 and u16 `0`, then `handle`, the handle's ten bytes and `zeros`
/// zero bytes.
fn tail_with_handle(handle: &[u8], zeros: usize) -> Vec<u8> {
    let mut bytes = vec![1, 0, 1, 0, 1, 0, 0, 0];
    bytes.extend_from_slice(handle);
    bytes.extend_from_slice(&[0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]);
    bytes.extend(vec![0; zeros]);
    bytes
}

#[test]
fn a_dimension_tail_can_end_with_a_declared_plane_handle_and_zero_bytes() {
    let mut bytes = tail_with_handle(
        &crate::test_support::carchive::declaration("sg3DPlaneHandle"),
        26,
    );
    let end = bytes.len();
    bytes.extend(crate::test_support::carchive::declaration(
        "sgPntPntVertDist",
    ));
    assert_eq!(tail_handle_end_of(&bytes, &[]), Some(end));
}

#[test]
fn a_dimension_tail_can_end_with_a_tagged_plane_handle_and_zero_bytes() {
    let mut bytes = tail_with_handle(&0x8003_u16.to_le_bytes(), 24);
    let end = bytes.len();
    bytes.extend(0x8005_u16.to_le_bytes());
    let known = [(3, "sg3DPlaneHandle"), (5, "sgPntPntDist")];
    assert_eq!(tail_handle_end_of(&bytes, &known), Some(end));
}

#[test]
fn a_dimension_tail_with_another_object_after_its_words_has_no_handle_end() {
    let mut bytes = tail_with_handle(&0x8003_u16.to_le_bytes(), 24);
    bytes.extend(0x8005_u16.to_le_bytes());
    let known = [(3, "moCompFace_c"), (5, "sgPntPntDist")];
    assert_eq!(tail_handle_end_of(&bytes, &known), None);
}

/// A point handle's tail can end, after the point, with zero bytes up to the stream's end.
#[test]
fn a_point_handle_tail_can_end_with_zero_bytes_at_the_stream_end() {
    let mut bytes = vec![0; 4];
    bytes.extend_from_slice(&[1, 0]);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&[0; 20]);
    bytes.extend_from_slice(&M12345);
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&18000_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 12]);
    bytes.extend_from_slice(&[0xff; 4]);
    put_f64s(&mut bytes, &[0.015, 0.015, -0.022]);
    bytes.extend_from_slice(&[0; 6]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(18000));
    let tail = cseh_tail(&mut reader, false).expect("the tail reads");
    let V::List(items) = tail else {
        panic!("a list");
    };
    assert_eq!(items.get(1).and_then(V::as_list).map(<[V]>::len), Some(3));
    assert_eq!(reader.p, bytes.len());
}

mod face_support;
mod in_context_axis;
mod in_context_forms;
mod reference_curve;

mod spatial_sketch;

mod block_map;

mod region_tail;

mod named_edge_tail;

mod external_names;

mod linear_pattern_tail;

mod compact_mirror_plane;

mod record_list;

mod axis_tail_after_reference;

mod before_8000;

mod handle_ends;
mod plane_value_tail;

/// A handle tail whose context component is followed by twelve zero bytes,
/// i32 `-1` and a point (three f64) ends at the next object.
#[test]
fn a_handle_tail_context_component_can_end_with_a_point() {
    let mut bytes = vec![0; 4];
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend(crate::test_support::carchive::declaration(
        "moGlobalVarRefWrapper_c",
    ));
    bytes.extend_from_slice(&[0; 12]);
    bytes.extend_from_slice(&[0xff; 4]);
    for value in [-0.23_f64, -0.12, -1.25] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    let end = bytes.len();
    bytes.extend(crate::test_support::carchive::declaration("moCompFace_c"));
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(16000));
    let tail = cseh_tail(&mut reader, false).expect("the tail reads");
    assert!(tail.get("point").truthy());
    assert_eq!(reader.p, end);
}

/// The standard tail after a context component (twelve zero bytes, i32 `-1`,
/// u16 `0`, a null or back-reference pointer and the entity name) is not a
/// point: the walk keeps the pointer and the name.
#[test]
fn a_handle_tail_context_component_with_a_named_pointer_is_not_a_point() {
    for pointer in [[0, 0], [1, 0]] {
        let mut bytes = vec![0; 4];
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend(crate::test_support::carchive::declaration(
            "moGlobalVarRefWrapper_c",
        ));
        bytes.extend_from_slice(&[0; 12]);
        bytes.extend_from_slice(&[0xff; 4]);
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend_from_slice(&pointer);
        bytes.extend_from_slice(&[0; 6]);
        bytes.extend_from_slice(&[0xff, 0xfe, 0xff, 5]);
        for unit in "Line1".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let end = bytes.len();
        bytes.extend(crate::test_support::carchive::declaration("moCompFace_c"));
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(16000));
        let tail = cseh_tail(&mut reader, false).expect("the tail reads");
        let V::List(items) = &tail else {
            panic!("the standard tail is a pointer and a name: {tail:?}");
        };
        assert_eq!(items.len(), 2);
        assert_eq!(items[1].as_str(), Some("Line1"));
        assert_eq!(reader.p, end);
    }
}

#[test]
fn backed_up_geometry_can_end_with_six_zero_bytes_before_the_next_object() {
    let with = |zeros: usize| [vec![0; zeros], declaration("moSketchExtRef_w")].concat();
    with_reader(&with(6), |r| assert!(super::zeros_before_object_at(r)));
    with_reader(&with(4), |r| assert!(!super::zeros_before_object_at(r)));
    with_reader(&with(8), |r| assert!(!super::zeros_before_object_at(r)));
}

#[test]
fn a_component_profile_can_end_with_an_identifier_before_the_next_object() {
    let ending = |zeros: usize, next: &[u8]| {
        let mut bytes = vec![0; zeros];
        bytes.extend_from_slice(&[0xff; 4]);
        put_u32(&mut bytes, 0x12c5);
        bytes.extend_from_slice(next);
        bytes
    };
    let next = declaration("moUnitComponent_c");
    with_reader(&ending(12, &next), |r| {
        assert_eq!(super::comp_profile_id_end(r, 0), Some(20));
    });
    with_reader(&ending(8, &next), |r| {
        assert_eq!(super::comp_profile_id_end(r, 0), None);
    });
    with_reader(&ending(12, &[0; 8]), |r| {
        assert_eq!(super::comp_profile_id_end(r, 0), None);
    });
    let mut values = Vec::new();
    put_f64s(&mut values, &[0.00025, 0.5, 0.0015, 0.0015]);
    for word in [1, 0, 1, 1, 2, 2] {
        put_u32(&mut values, word);
    }
    let at = 20 + values.len();
    values.extend_from_slice(&next);
    with_reader(&ending(12, &values), |r| {
        assert_eq!(super::comp_profile_id_end(r, 0), Some(at));
    });
    values[..8].copy_from_slice(&0.0_f64.to_le_bytes());
    with_reader(&ending(12, &values), |r| {
        assert_eq!(super::comp_profile_id_end(r, 0), None);
    });
    // i32 `-7` and u32 `0` read as a denormal f64: words, not values.
    values[..4].copy_from_slice(&(-7_i32).to_le_bytes());
    with_reader(&ending(12, &values), |r| {
        assert_eq!(super::comp_profile_id_end(r, 0), None);
    });
}

#[test]
fn an_arc_range_that_does_not_increase_can_precede_the_arc_circle() {
    let ending = |range: [f64; 2], mark: &[u8]| {
        let mut bytes = Vec::new();
        put_f64s(&mut bytes, &range);
        bytes.push(0);
        bytes.extend_from_slice(mark);
        put_f64s(&mut bytes, &[0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.01]);
        put_u32(&mut bytes, 0);
        bytes.extend_from_slice(&[0, 0]);
        bytes
    };
    with_reader(&ending([4.95, 0.0], &super::EDGE_CIRCLE_MARK), |r| {
        assert!(super::arc_range_before_circle_at(r, 0));
    });
    with_reader(&ending([f64::NAN, 0.0], &super::EDGE_CIRCLE_MARK), |r| {
        assert!(!super::arc_range_before_circle_at(r, 0));
    });
    with_reader(&ending([4.95, 0.0], &[0; 14]), |r| {
        assert!(!super::arc_range_before_circle_at(r, 0));
    });
}

#[test]
fn a_point_handle_in_a_framed_block_ends_at_its_point() {
    let mut bytes = Vec::new();
    put_f64s(&mut bytes, &[0.1, 0.2, -0.3]);
    bytes.extend_from_slice(&[0, 0, 1, 0, 0, 0]);
    bytes.extend_from_slice(&[0; 20]);
    bytes.extend_from_slice(&declaration("moWeldmentContours_c"));
    with_reader(&bytes, |r| {
        assert!(!super::framed_values_after_point(r, 0));
        r.st.core.framed = true;
        assert!(super::framed_values_after_point(r, 0));
    });
    bytes[..8].copy_from_slice(&f64::INFINITY.to_le_bytes());
    with_reader(&bytes, |r| {
        r.st.core.framed = true;
        assert!(!super::framed_values_after_point(r, 0));
    });
}

/// A `moCompProfile_c` body up to its handle block's version: a declared unit component, the
/// feature number, a time stamp, three i32 `-12345`, u32 `0` and the version; then `ending`.
fn comp_profile(ending: &[u8]) -> Vec<u8> {
    let mut bytes = declaration("moUnitComponent_c");
    bytes.extend_from_slice(&[2, 0, 0, 0]);
    bytes.extend_from_slice(&[0; 39]);
    bytes.extend_from_slice(&[0xff; 16]);
    bytes.extend_from_slice(&[0; 20]);
    put_u32(&mut bytes, 0x12c5);
    put_u32(&mut bytes, 0x8d25_8fe3);
    bytes.extend_from_slice(&M12345);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 0x4a38);
    bytes.extend_from_slice(ending);
    bytes
}

/// Reads a component profile from `bytes`; returns its value and where the read ended.
fn read_comp_profile(bytes: &[u8]) -> (V, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(19000));
    let value = super::compprofile(&mut reader).expect("component profile");
    (value, reader.p)
}

/// Twelve zero bytes, i32 `-1` and the identifier `0x12c5`.
fn id_lead() -> Vec<u8> {
    let mut bytes = vec![0; 12];
    bytes.extend_from_slice(&[0xff; 4]);
    put_u32(&mut bytes, 0x12c5);
    bytes
}

#[test]
fn a_component_profile_handle_point_keeps_its_point_before_the_identifier_form() {
    let mut ending = id_lead();
    ending.extend_from_slice(&[0, 0]);
    put_f64s(&mut ending, &[0.1]);
    ending.extend_from_slice(&[0xff, 0xff, 0x01, 0x00, 0x02, 0x00, 0x6d, 0x6f]);
    put_f64s(&mut ending, &[0.0]);
    let bytes = comp_profile(&ending);
    let end = bytes.len();
    let bytes = [bytes, declaration("moCompEdge_c")].concat();
    let (value, at) = read_comp_profile(&bytes);
    assert!(value.get("point").as_list().is_some(), "{value:?}");
    assert_eq!(at, end);
}

#[test]
fn a_component_profile_can_end_with_its_identifier_and_values() {
    let mut values = Vec::new();
    put_f64s(&mut values, &[0.00025, 0.5, 0.0015, 0.0015]);
    for word in [1, 0, 1, 1, 2, 2] {
        put_u32(&mut values, word);
    }
    for tail in [Vec::new(), values] {
        let bytes = comp_profile(&[id_lead(), tail].concat());
        let end = bytes.len();
        let bytes = [bytes, declaration("moCompEdge_c")].concat();
        let (value, at) = read_comp_profile(&bytes);
        assert_eq!(value.get("id"), &V::Int(0x12c5));
        assert_eq!(at, end);
    }
}

#[test]
fn a_cylinder_record_follows_a_backed_up_cylinder() {
    let mut bytes = Vec::new();
    put_f64s(&mut bytes, &[-0.0, -0.0, -1.0, 0.0, 0.0, 0.02, 0.01]);
    put_u32(&mut bytes, 0);
    with_reader(&bytes, |r| {
        assert!(!super::cylinder_record_at(r, 0));
        r.st.sk.set_cylinder_3d(true);
        assert!(super::cylinder_record_at(r, 0));
        r.st.sk.set_cylinder_3d(false);
        assert!(super::cylinderbackup(r).is_ok());
        assert_eq!(r.p, 56);
        assert!(r.st.sk.cylinder_3d());
    });
    bytes[56] = 1;
    with_reader(&bytes, |r| {
        r.st.sk.set_cylinder_3d(true);
        assert!(!super::cylinder_record_at(r, 0));
    });
}

/// A cylinder face's line record: the head with a `mo3DCylinderBackedUpData_c` as its pointer, u32
/// `4`, seven zero bytes, f64 `1`, eight zero bytes, the seven f64 `cylinder` and u32 `0`.
fn cylinder_record(cylinder: [f64; 7]) -> Vec<u8> {
    let mut bytes = attribute_record();
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&[0xff, 0xff, 0xff, 0xff]);
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    bytes.extend(declaration("mo3DCylinderBackedUpData_c"));
    put_f64s(&mut bytes, &cylinder);
    bytes.extend_from_slice(&4_u16.to_le_bytes());
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend_from_slice(&1.0_f64.to_le_bytes());
    bytes.extend_from_slice(&[0; 8]);
    put_f64s(&mut bytes, &cylinder);
    put_u32(&mut bytes, 0);
    bytes
}

#[test]
fn a_cylinder_record_reads_its_seven_f64_whatever_the_first_value() {
    for first in [-0.0, -1.0, 1.0] {
        let bytes = cylinder_record([first, -0.0, -0.0, 0.0, 0.0, 0.02, 0.01]);
        assert_eq!(read_line(&bytes, 18000), Ok(bytes.len()), "{first}");
    }
}

#[test]
fn a_linear_pattern_can_write_u16_zero_before_the_u32_one_of_its_directions() {
    let with = |lead: &[u8]| [lead, &declaration("moLineRef_w")[..]].concat();
    with_reader(&with(&[1, 0, 0, 0]), |r| {
        assert_eq!(super::pattern_directions_lead(r), Some(4));
    });
    with_reader(&with(&[0, 0, 1, 0, 0, 0]), |r| {
        assert_eq!(super::pattern_directions_lead(r), Some(6));
    });
    with_reader(&with(&[0, 0, 2, 0, 0, 0]), |r| {
        assert_eq!(super::pattern_directions_lead(r), None);
    });
}

#[test]
fn a_plane_trailer_can_write_three_zero_bytes_before_its_kind_byte() {
    for lead in [1, 3] {
        let mut bytes = vec![0; lead];
        bytes.extend([3, 0]);
        bytes.extend(declaration("moCompProfile_c"));
        with_reader(&bytes, |r| {
            assert!(planetrailer(r, false).is_ok());
            assert_eq!(r.p, lead + 2);
        });
    }
}

#[test]
fn a_component_profile_identifier_form_can_end_at_an_owner_head() {
    with_reader(&[1, 0, 0, 0, 0, 0, 0, 0, 9], |r| {
        assert!(super::owner_head_at(r, 0).expect("check"));
    });
    with_reader(&[1, 0, 0, 0, 0, 0, 0, 9, 9], |r| {
        assert!(!super::owner_head_at(r, 0).expect("check"));
    });
}

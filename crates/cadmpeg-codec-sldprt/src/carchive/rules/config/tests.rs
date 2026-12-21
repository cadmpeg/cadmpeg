//! Byte-level tests of the configuration object stream rules.

use std::collections::HashMap;
use std::sync::Arc;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::super::super::reader::{Reader, Res, V};
use crate::test_support::carchive::{inline_declaration, parameter_prefix, real_parameter_body};

const LENGTH_UNITS: &str = "moLengthUserUnits_c";

/// Runs `rule` over `bytes` with `known` at map counter 20 and returns the
/// result, the end position and the counter.
fn run(
    bytes: &[u8],
    ver: u32,
    known: HashMap<u32, Arc<str>>,
    rule: impl FnOnce(&mut Reader<'_>) -> Res<V>,
) -> (bool, usize, u32) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut r = Reader::new(&ctx, bytes, 0, known, 20, Some(ver));
    let ok = rule(&mut r).is_ok();
    (ok, r.p, r.counter)
}

fn u32s(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

#[test]
fn version_records_count_the_low_half_and_read_both_record_forms() {
    let mut bytes = u32s(&[17_000, 10_002, 0x2000_0002]);
    bytes.extend(u32s(&[0x2711, 0x14, 0, u32::MAX, 1]));
    bytes.extend([0xff; 4]);
    bytes.extend([0; 8]);
    bytes.extend(u32s(&[0x2712, 0x14, 0, u32::MAX, 0, 0, 7]));
    let len = bytes.len();
    bytes.extend([0xaa; 4]);
    let (ok, end, _) = run(&bytes, 17_000, HashMap::new(), |r| {
        super::version_records(r).map(|()| V::None)
    });
    assert!(ok);
    assert_eq!(end, len);
}

#[test]
fn a_mark_record_kind_above_three_writes_the_further_word() {
    let mut bytes = u32s(&[0x38, 1, 1]);
    bytes.extend([0x3d, 0, 0, 0, 0, 0]);
    bytes.extend(u32s(&[0]));
    bytes.extend([0; 2]);
    bytes.extend([0; 30]);
    let len = bytes.len();
    let (ok, end, _) = run(&bytes, 17_000, HashMap::new(), super::pmarkrecord);
    assert!(ok);
    assert_eq!(end, len);
    let (ok, _, _) = run(
        &u32s(&[0, 0, 0]),
        17_000,
        HashMap::new(),
        super::pmarkrecord,
    );
    assert!(!ok);
}

#[test]
fn a_view_writes_119_bytes_from_15000_and_115_before() {
    let mut bytes = vec![0xff, 0xfe, 0xff, 0x01, b'A', 0, 0];
    bytes.extend([0; 119]);
    bytes.extend([0; 2]);
    let (ok, end, _) = run(&bytes, 17_000, HashMap::new(), |r| {
        super::view(r, "moView_c")
    });
    assert!(ok);
    assert_eq!(end, bytes.len());
    let (ok, end, _) = run(&bytes, 14_000, HashMap::new(), |r| {
        super::view(r, "moView_c")
    });
    assert!(ok);
    assert_eq!(end, bytes.len() - 4);
}

#[test]
fn the_relation_manager_reads_length_units_written_in_its_settings() {
    let known = HashMap::from([(10, Arc::<str>::from(LENGTH_UNITS))]);
    let mut bytes = vec![0, 0, 0, 0];
    bytes.extend([0x11; 9]);
    bytes.extend([0x0a, 0x80]);
    bytes.extend(u32s(&[3]));
    bytes.extend([0; 58]);
    bytes.extend([0; 4]);
    bytes.extend([0x22; 5]);
    bytes.extend([0, 0]);
    let env = bytes.len();
    bytes.extend(b"\xff\xff\x01\x00\x0d\x00moEnvFolder_c");
    let (ok, end, counter) = run(&bytes, 17_000, known, super::relmgr);
    assert!(ok);
    assert_eq!(end, env);
    assert_eq!(counter, 21);
}

#[test]
fn a_directional_light_adds_three_f64_and_eight_bytes_to_the_light_body() {
    let body = |directional: bool| {
        let mut bytes = vec![0; 24 + 20];
        bytes.extend([0xff, 0xfe, 0xff, 0x01, b'A', 0]);
        bytes.extend([0; 12 + 8 + 4 + 8 + 4]);
        if directional {
            bytes.extend([0; 24 + 8]);
        }
        bytes
    };
    for directional in [false, true] {
        let bytes = body(directional);
        let (ok, end, _) = run(&bytes, 17_000, HashMap::new(), |r| {
            super::light_body(r, directional).map(|()| V::None)
        });
        assert!(ok);
        assert_eq!(end, bytes.len());
    }
}

fn counted(text: &str) -> Vec<u8> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut bytes = vec![
        0xff,
        0xfe,
        0xff,
        u8::try_from(units.len()).expect("short text"),
    ];
    bytes.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
    bytes
}

#[test]
fn an_operator_token_object_holds_its_string_and_words() {
    let known = HashMap::from([(30, Arc::<str>::from("moRelOperator_c"))]);
    let mut bytes = vec![0x1e, 0x80];
    bytes.extend(counted("="));
    bytes.extend(u32s(&[8, 0, 1, 3]));
    let len = bytes.len();
    bytes.extend([0xaa; 4]);
    let (ok, end, counter) = run(&bytes, 15_000, known, |r| super::token(r).map(|()| V::None));
    assert!(ok);
    assert_eq!(end, len);
    assert_eq!(counter, 21);
}

#[test]
fn the_name_token_is_the_quoted_string_with_lead_word_one() {
    let mut bytes = counted("D1");
    bytes.extend(u32s(&[1]));
    bytes.extend(counted("\"D1@Sketch1\" = 3"));
    bytes.extend(u32s(&[0]));
    let name = bytes.len();
    bytes.extend(counted("\"D1@Sketch1\""));
    bytes.extend(u32s(&[1, 0, 12, 1]));
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let r = Reader::new(&ctx, &bytes, 0, HashMap::new(), 20, Some(15_000));
    assert_eq!(super::quoted_name(&r, 0), Some(name));
}

#[test]
fn an_extended_visual_block_can_end_after_its_five_strings_and_four_bytes() {
    let mut bytes = Vec::new();
    for _ in 0..4 {
        bytes.extend([0xff, 0xfe, 0xff, 0]);
    }
    bytes.extend([0xff, 0xfe, 0xff, 5]);
    bytes.extend("metal".encode_utf16().flat_map(u16::to_le_bytes));
    bytes.extend(1.0_f32.to_le_bytes());
    let end = bytes.len();
    bytes.extend([0xff, 0xff, 1, 0, 14, 0]);
    bytes.extend(b"moUnitsTable_c");
    let short = |bytes: &[u8]| {
        run(bytes, 18_000, HashMap::new(), |r| {
            let end = super::short_visual_tail_end(r, 0)?;
            r.p = end.unwrap_or(0);
            Ok(V::None)
        })
        .1
    };
    assert_eq!(short(&bytes), end);
    // Without an object after the four bytes the longer block continues.
    let mut longer = bytes[..end].to_vec();
    longer.extend([0xff, 0xfe, 0xff, 0]);
    assert_eq!(short(&longer), 0);
}

#[test]
fn a_parameter_object_in_the_settings_opens_with_its_scalar_header() {
    let header = [
        &[0_u8; 6][..],
        &[0, 0x40],
        &[0xff; 4],
        &[0; 4],
        &[0xff, 0xfe, 0xff, 0],
    ]
    .concat();
    let held = |body: &[u8]| {
        let mut bytes = vec![0x34, 0x80];
        bytes.extend_from_slice(body);
        run(&bytes, 18_000, HashMap::new(), |r| {
            r.p = usize::from(super::parameter_header_at(r, 2));
            Ok(V::None)
        })
        .1
    };
    assert_eq!(held(&header), 1);
    assert_eq!(held(&[&[0, 0][..], &header].concat()), 1);
    // A run of f32 values whose bytes hold the class tag.
    let floats = [
        0xb7, 0x39, 0x6f, 0x12, 0x03, 0x3a, 0x34, 0x80, 0x37, 0x3a, 0x6f, 0x12, 0x83, 0x3a,
    ];
    assert_eq!(held(&floats), 0);
}

#[test]
fn a_parameter_object_in_the_settings_can_write_its_name_object_in_place() {
    let known = HashMap::from([(4, Arc::<str>::from("moNodeName_c"))]);
    let held = |body: &[u8]| {
        let mut bytes = vec![0x34, 0x80];
        bytes.extend_from_slice(body);
        run(&bytes, 18_000, known.clone(), |r| {
            r.p = usize::from(super::parameter_header_at(r, 2));
            Ok(V::None)
        })
        .1
    };
    assert_eq!(held(&parameter_prefix()), 1);
    let declared = [
        inline_declaration("moNodeName_c"),
        parameter_prefix()[2..].to_vec(),
    ]
    .concat();
    assert_eq!(held(&declared), 1);
    let mut broken = parameter_prefix();
    broken[13] = 0x41;
    assert_eq!(held(&broken), 0);
}

#[test]
fn the_relation_manager_reads_a_parameter_with_its_name_object_in_place() {
    let known = HashMap::from([
        (4, Arc::<str>::from("moNodeName_c")),
        (7, Arc::<str>::from("moLengthParameter_c")),
    ]);
    let mut bytes = vec![0, 0, 0, 0, 0x07, 0x80];
    bytes.extend(real_parameter_body(0.025_f64.to_le_bytes()));
    let env = bytes.len();
    bytes.extend(b"\xff\xff\x01\x00\x0d\x00moEnvFolder_c");
    let (ok, end, counter) = run(&bytes, 17_000, known, super::relmgr);
    assert!(ok);
    assert_eq!(end, env);
    assert_eq!(counter, 22);
}

#[test]
fn visual_properties_in_a_fold_can_end_before_the_fold_identities() {
    let mut bytes = vec![0; 26];
    bytes.extend(2_u16.to_le_bytes());
    bytes.extend([3, 0, 4, 0]);
    bytes.extend(crate::test_support::carchive::declaration("moCompFace_c"));
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(18000));
    assert_eq!(super::fold_identities_after(&reader, 0), None);
    reader.open.push((Arc::from("moUnFold_c"), 0));
    assert_eq!(super::fold_identities_after(&reader, 0), Some(26));
}

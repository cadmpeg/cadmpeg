use crate::carchive::reader::{Reader, Stop};
use crate::carchive::rules::feature::revolve_axis_tail;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// The map index of the class of the revolve's end specification.
const END_SPEC_CLASS: u16 = 5;

/// The bytes of the declaration of a `moRevEndSpec_c` class.
fn end_spec_declaration() -> Vec<u8> {
    let name = b"moRevEndSpec_c";
    let mut bytes = vec![0xff, 0xff, 0x01, 0x00];
    bytes.extend(
        u16::try_from(name.len())
            .expect("name length")
            .to_le_bytes(),
    );
    bytes.extend(name);
    bytes
}

/// The u32 `0` that files of `swVersion` 16000 and above write, seven f64 and a zero byte.
fn tail_bytes(with_u32: bool, values: [f64; 7]) -> Vec<u8> {
    let mut bytes = Vec::new();
    if with_u32 {
        bytes.extend([0; 4]);
    }
    for value in values {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(0);
    bytes
}

/// Reads the axis tail at the start of `bytes` for a file of `version`: the result and the position after it.
fn read(bytes: &[u8], version: u32) -> (Result<(), Stop>, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([(u32::from(END_SPEC_CLASS), Arc::from("moRevEndSpec_c"))]);
    let mut reader = Reader::new(&ctx, bytes, 0, known, 0x40, Some(version));
    let result = revolve_axis_tail(&mut reader);
    (result, reader.p)
}

#[test]
fn the_tail_of_a_sketch_line_axis_is_read_before_the_end_specification() {
    let values = [0.0175, 0.031, 0.0, 0.0125, 0.0, 0.0, -1.0];
    for (version, with_u32) in [(15000, false), (16000, true), (19000, true)] {
        let mut bytes = tail_bytes(with_u32, values);
        let tail = bytes.len();
        bytes.extend(end_spec_declaration());
        let (result, end) = read(&bytes, version);
        assert_eq!(result, Ok(()), "{version}");
        assert_eq!(end, tail, "{version}");
    }
}

#[test]
fn a_reader_at_the_end_specification_has_no_tail_left_to_read() {
    let mut declared = end_spec_declaration();
    declared.extend([0x11; 64]);
    let mut tagged = (0x8000 | END_SPEC_CLASS).to_le_bytes().to_vec();
    tagged.extend([0x11; 64]);
    for version in [15000, 16000, 19000] {
        for bytes in [&declared, &tagged] {
            let (result, end) = read(bytes, version);
            assert_eq!(result, Ok(()), "{version}");
            assert_eq!(end, 0, "{version}");
        }
    }
}

#[test]
fn a_tail_that_lacks_its_zero_words_is_refused_where_no_end_specification_stands() {
    let mut bytes = tail_bytes(true, [0.5; 7]);
    bytes[0] = 1;
    bytes.extend(end_spec_declaration());
    let (result, _) = read(&bytes, 16000);
    assert!(matches!(result, Err(Stop::Bad(_))));
    let mut bytes = tail_bytes(false, [0.5; 7]);
    let last = bytes.len() - 1;
    bytes[last] = 1;
    bytes.extend(end_spec_declaration());
    let (result, _) = read(&bytes, 15000);
    assert!(matches!(result, Err(Stop::Bad(_))));
}

use crate::carchive::reader::Stop;
use crate::carchive::rules::feature::{revendspec, revolve_axis_tail, revolvsurfdata};
use crate::layout::revolution_end_spec as rev_end;
use crate::test_support::carchive::declaration;
use crate::test_support::carchive::{read_whole, read_with_classes};
use std::collections::HashMap;
use std::sync::Arc;

/// The map index of the class of the revolve's end specification.
const END_SPEC_CLASS: u16 = 5;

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
    let known = HashMap::from([(u32::from(END_SPEC_CLASS), Arc::from("moRevEndSpec_c"))]);
    read_with_classes(bytes, known, 0x40, Some(version), |reader| {
        let result = revolve_axis_tail(reader);
        (result, reader.p)
    })
}

#[test]
fn the_tail_of_a_sketch_line_axis_is_read_before_the_end_specification() {
    let values = [0.0175, 0.031, 0.0, 0.0125, 0.0, 0.0, -1.0];
    for (version, with_u32) in [(15000, false), (16000, true), (19000, true)] {
        let mut bytes = tail_bytes(with_u32, values);
        let tail = bytes.len();
        bytes.extend(declaration("moRevEndSpec_c"));
        let (result, end) = read(&bytes, version);
        assert_eq!(result, Ok(()), "{version}");
        assert_eq!(end, tail, "{version}");
    }
}

#[test]
fn a_reader_at_the_end_specification_has_no_tail_left_to_read() {
    let mut declared = declaration("moRevEndSpec_c");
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
    bytes.extend(declaration("moRevEndSpec_c"));
    let (result, _) = read(&bytes, 16000);
    assert!(matches!(result, Err(Stop::Bad(_))));
    let mut bytes = tail_bytes(false, [0.5; 7]);
    let last = bytes.len() - 1;
    bytes[last] = 1;
    bytes.extend(declaration("moRevEndSpec_c"));
    let (result, _) = read(&bytes, 15000);
    assert!(matches!(result, Err(Stop::Bad(_))));
}

#[test]
fn the_end_condition_of_an_end_specification_is_kept() {
    for condition in [0, 6] {
        let mut body = vec![0; rev_end::LEN];
        body[rev_end::LEAD..][..4].copy_from_slice(&1_u32.to_le_bytes());
        body[rev_end::CONDITION..][..4].copy_from_slice(&u32::to_le_bytes(condition));
        for value in body[rev_end::VALUES..][..16].chunks_exact_mut(8) {
            value.copy_from_slice(&0.01_f64.to_le_bytes());
        }
        let ends = read_whole(&body, |reader| {
            revendspec(reader).expect("the end specification");
            std::mem::take(&mut reader.turn_ends)
        });
        assert_eq!(ends, [(0, condition)]);
    }
}

#[test]
fn the_data_of_a_revolved_surface_hold_the_reverse_byte_of_a_turn_block() {
    for reverse in [0, 1] {
        let body = [0, 0, reverse, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let turns = read_whole(&body, |reader| {
            revolvsurfdata(reader).expect("the surface data");
            std::mem::take(&mut reader.surface_turns)
        });
        assert_eq!(turns, [(0, u32::from(reverse))]);
    }
}

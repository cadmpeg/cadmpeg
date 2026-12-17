// SPDX-License-Identifier: Apache-2.0
//! Tests for the `conversions` module.

use super::super::selections::{selection_vector_tail, COMPACT_EDGE_VECTOR_MARKER};
use super::head;
use super::{
    stated, BendRadius, BEND_DECLARATION, FACE_DECLARATION, FRAME, LINE_DECLARATION,
    PARAMETERS_DECLARATION,
};

/// The lead bytes of each line reference record.
const LEAD: [u8; 2] = [0x64, 0x81];
/// The class tokens of the later bend elements.
const BEND_TOKEN: [u8; 2] = [0xb7, 0x84];
const LINE_TOKEN: [u8; 2] = [0xb9, 0x84];
/// The bytes of a line reference record after its lead, which the reader
/// does not read.
const LINE_RECORD: usize = 280;

/// How the synthetic stream writes the classes of its fixed face and first
/// bend element.
#[derive(Clone, Copy)]
enum Classes {
    Declared,
    Tokens,
}

/// A stream of one conversion's parameters: thickness 5 mm, default radius
/// 3 mm, relief ratio 0.5, gap 2 mm, a fixed face whose path names the local
/// ids 8, 5 and 4, and one bend element per entry of `bends`, each a radius
/// and a flag. `count` is the stored bend count.
fn stream(classes: Classes, bends: &[(f64, u32)], count: u32) -> Vec<u8> {
    let mut payload = vec![0; 16];
    payload.extend_from_slice(PARAMETERS_DECLARATION);
    payload.resize(payload.len() + head::THICKNESS, 0);
    payload.extend_from_slice(&0.005f64.to_le_bytes());
    match classes {
        Classes::Declared => payload.extend_from_slice(FACE_DECLARATION),
        Classes::Tokens => payload.extend_from_slice(&[0xed, 0x86]),
    }
    payload.resize(payload.len() + 248, 0);
    selection_vector_tail(&mut payload, &[8, 5, 4]);
    payload.resize(payload.len() + 40, 0);
    for value in FRAME {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&[0; 8]);
    payload.extend_from_slice(&0x54u32.to_le_bytes());
    for value in [0.5f64, 0.003, 0.002] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&0u32.to_le_bytes());
    payload.extend_from_slice(&count.to_le_bytes());
    for (index, (radius, flag)) in bends.iter().enumerate() {
        match (index, classes) {
            (0, Classes::Declared) => payload.extend_from_slice(BEND_DECLARATION),
            (0, Classes::Tokens) => payload.extend_from_slice(&[0x12, 0x80]),
            _ => payload.extend_from_slice(&BEND_TOKEN),
        }
        payload.extend_from_slice(&radius.to_le_bytes());
        payload.extend_from_slice(&flag.to_le_bytes());
        match (index, classes) {
            (0, Classes::Declared) => payload.extend_from_slice(LINE_DECLARATION),
            (0, Classes::Tokens) => payload.extend_from_slice(&[0x6e, 0x81]),
            _ => payload.extend_from_slice(&LINE_TOKEN),
        }
        payload.extend_from_slice(&LEAD);
        payload.resize(payload.len() + LINE_RECORD, 0);
    }
    payload
}

fn read(payload: &[u8]) -> Option<super::Stated> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("decode context");
    stated(&ctx, payload, (0, payload.len()))
        .expect("read the conversion")
        .map(|(stated, _)| stated)
}

#[test]
fn a_conversion_reads_its_thickness_radius_fixed_face_and_bends() {
    for classes in [Classes::Declared, Classes::Tokens] {
        let payload = stream(classes, &[(-1.0, 1), (-1.0, 1)], 2);
        let stated = read(&payload).expect("the conversion is read");
        assert!((stated.thickness - 0.005).abs() <= f64::EPSILON);
        assert!((stated.radius - 0.003).abs() <= f64::EPSILON);
        assert!((stated.relief_ratio - 0.5).abs() <= f64::EPSILON);
        let ids = stated
            .fixed
            .iter()
            .map(|entry| entry.local_id)
            .collect::<Vec<_>>();
        assert_eq!(ids, [Some(8), Some(5), Some(4)]);
        assert_eq!(stated.bends, [BendRadius::Default, BendRadius::Default]);
    }
}

#[test]
fn a_bend_with_flag_zero_takes_its_own_radius() {
    let payload = stream(Classes::Declared, &[(-1.0, 1), (0.004, 0)], 2);
    let stated = read(&payload).expect("the conversion is read");
    assert_eq!(stated.bends, [BendRadius::Default, BendRadius::Own(0.004)]);
}

#[test]
fn a_conversion_whose_bends_do_not_match_their_count_is_not_read() {
    let payload = stream(Classes::Declared, &[(-1.0, 1), (-1.0, 1)], 3);
    assert!(read(&payload).is_none());
    let payload = stream(Classes::Declared, &[(-1.0, 1), (-1.0, 1)], 1);
    assert!(read(&payload).is_none());
}

#[test]
fn a_bend_whose_flag_and_radius_disagree_is_not_read() {
    let payload = stream(Classes::Declared, &[(-1.0, 1), (0.004, 1)], 2);
    assert!(read(&payload).is_none());
    let payload = stream(Classes::Declared, &[(-1.0, 0), (-1.0, 1)], 2);
    assert!(read(&payload).is_none());
}

#[test]
fn a_conversion_without_its_fixed_face_path_is_not_read() {
    let mut payload = stream(Classes::Declared, &[(-1.0, 1)], 1);
    let marker = payload
        .windows(COMPACT_EDGE_VECTOR_MARKER.len())
        .position(|bytes| bytes == COMPACT_EDGE_VECTOR_MARKER.as_slice())
        .expect("the stream holds the path marker");
    payload[marker..marker + COMPACT_EDGE_VECTOR_MARKER.len()].fill(0);
    assert!(read(&payload).is_none());
}

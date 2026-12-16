// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

fn header_bytes(end_condition: u32, depth: f64) -> Vec<u8> {
    let mut bytes = end_condition.to_le_bytes().to_vec();
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&depth.to_le_bytes());
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes
}

fn header_from(bytes: &[u8]) -> Res<()> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    read_header(&mut reader)?;
    assert_eq!(reader.p, 18);
    Ok(())
}

fn tail_from(words: [u32; 3], native: [u8; 8]) -> Res<[u8; 8]> {
    let mut bytes = words
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    bytes.extend_from_slice(&native);
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    let value = read_catalog_tail(&mut reader)?;
    assert_eq!(reader.p, 20);
    Ok(value)
}

#[test]
fn header_steps_over_any_end_condition_and_depth() {
    for (end_condition, depth) in [(0, 0.005), (1, 0.0), (2, 0.007)] {
        header_from(&header_bytes(end_condition, depth)).unwrap();
    }
}

#[test]
fn header_checks_guard_and_truncation() {
    let bytes = header_bytes(1, 0.0);
    for end in 0..bytes.len() {
        assert!(header_from(&bytes[..end]).is_err());
    }
    let mut bad = bytes;
    bad[14] = 2;
    assert!(header_from(&bad).is_err());
}

#[test]
fn catalogue_tail_keeps_every_native_cell_byte() {
    for native in [[0; 8], [1; 8], [255; 8], [1, 2, 3, 4, 5, 6, 7, 8]] {
        assert_eq!(tail_from([1, 1, u32::MAX], native).unwrap(), native);
    }
}

#[test]
fn catalogue_tail_checks_its_fixed_words() {
    for index in 0..3 {
        let mut words = [1, 1, u32::MAX];
        words[index] = 2;
        assert!(tail_from(words, [1; 8]).is_err());
    }
}

#[test]
fn suffix_padding_ends_at_the_next_archive_object_or_stream_end() {
    for count in [0, 12, 24, 40, 128] {
        let declaration = [&[255, 255, 1, 0, 12, 0][..], b"moNodeName_c"].concat();
        for next in [&[][..], &[1, 128][..], &[0, 129][..], &declaration[..]] {
            let mut bytes = vec![0; count];
            bytes.extend_from_slice(next);
            let arena = DecodeArena::new();
            let (ctx, _) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
            let known = HashMap::from([
                (1, std::sync::Arc::from("moNodeName_c")),
                (256, std::sync::Arc::from("moNodeName_c")),
            ]);
            let mut reader = Reader::new(&ctx, &bytes, 0, known, 1000, None);
            finish(&mut reader).unwrap();
            assert_eq!(reader.p, count);
        }
    }
}

#[test]
fn suffix_preserves_nonzero_unframed_data_as_a_stopped_record() {
    let bytes = [0, 0, 2, 0];
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 1000, None);
    assert!(finish(&mut reader).is_err());
    assert_eq!(reader.p, 2);
}

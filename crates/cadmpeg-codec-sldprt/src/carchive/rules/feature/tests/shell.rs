use super::solid_body_folder_feature;
use crate::carchive::reader::Reader;
use crate::carchive::rules::feature::{placement, shell};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

/// The classes a synthetic shell stream refers to by tag: `0x8001` to `0x8004`.
fn shell_classes() -> HashMap<u32, std::sync::Arc<str>> {
    [
        (1, "moNodeName_c"),
        (2, "moPMarkRecord_c"),
        (3, "suObList"),
        (4, "moLengthParameter_c"),
    ]
    .into_iter()
    .map(|(index, class)| (index, class.into()))
    .collect()
}

/// A `moShell_c` of a part of `swVersion` 10000: the feature, 58 bytes, a mark record in its id-range form
/// whose empty `suObList` follows the 30 zero bytes at once, `selection` bytes, the thickness with its placement
/// block, a second short placement block, a second empty `suObList` and u16 `0`.
fn shell_stream(selection: &[u8], thickness: bool) -> Vec<u8> {
    shell_stream_led(
        selection,
        &[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 1, 0],
        thickness,
    )
}

/// As `shell_stream`, with `lead` between the second placement block and the second list.
fn shell_stream_led(selection: &[u8], lead: &[u8], thickness: bool) -> Vec<u8> {
    let mut bytes = solid_body_folder_feature();
    bytes.truncate(bytes.len() - 8);
    bytes.extend([0; 58]);
    bytes.extend([2, 0x80]);
    for word in [1_u32, 7, 1, 7] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend([0; 16 + 4 + 30]);
    bytes.extend([3, 0x80, 0, 0]);
    bytes.extend(selection);
    if !thickness {
        return bytes;
    }
    bytes.extend([4, 0x80, 1, 0x80, 0xff, 0xfe, 0xff, 0x02, b'D', 0, b'1', 0]);
    bytes.extend([0; 4 + 2 + 2]);
    bytes.extend(35_u32.to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0, 0]);
    bytes.extend(0.005_f64.to_le_bytes());
    bytes.extend([0; 23 + 30]);
    for _ in 0..4 {
        bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    }
    bytes.extend([0; 262]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0; 40]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([4, 0x80, 0, 0, 0, 0, 0, 0]);
    for _ in 0..4 {
        bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    }
    bytes.extend([0; 20]);
    for _ in 0..2 {
        bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    }
    bytes.extend([0; 12]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend(lead);
    bytes.extend([3, 0x80, 0, 0, 0, 0]);
    bytes
}

fn read_shell(bytes: &[u8]) -> Result<usize, String> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, shell_classes(), 20, Some(10000));
    shell(&mut reader)
        .map(|_| reader.p)
        .map_err(|error| format!("{error:?}"))
}

#[test]
fn a_shell_reads_its_face_list_thickness_and_second_list() {
    let bytes = shell_stream(&[0; 10], true);
    assert_eq!(read_shell(&bytes), Ok(bytes.len()));
}

#[test]
fn a_short_placement_is_selected_by_its_strings() {
    for version in [10000, 15000, 20000] {
        let mut bytes = Vec::new();
        for _ in 0..4 {
            bytes.extend([0xff, 0xfe, 0xff, 0]);
        }
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend([0; 20]);
        for _ in 0..2 {
            bytes.extend([0xff, 0xfe, 0xff, 0]);
        }
        bytes.extend([0; 12]);
        bytes.extend([0xff, 0xfe, 0xff, 0]);
        let end = bytes.len();
        bytes.extend([0x55; 2]);
        let arena = DecodeArena::new();
        let (ctx, _root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(version));
        placement(&mut reader).unwrap();
        assert_eq!(reader.p, end);
    }
}

#[test]
fn a_short_placement_requires_its_final_string() {
    let mut bytes = Vec::new();
    for _ in 0..6 {
        bytes.extend([0xff, 0xfe, 0xff, 0]);
    }
    bytes.extend([0; 12]);
    bytes.extend([0x55; 4]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(20000));
    assert!(placement(&mut reader).is_err());
}

#[test]
fn a_shell_selection_block_of_any_length_ends_at_the_thickness() {
    for selection in [0, 1, 300] {
        let bytes = shell_stream(&vec![0; selection], true);
        assert_eq!(read_shell(&bytes), Ok(bytes.len()), "{selection} bytes");
    }
}

#[test]
fn a_shell_second_list_stands_behind_a_few_non_zero_bytes() {
    let mut lead = vec![0, 0, 0, 0, 0, 0xf3, 0x02];
    lead.extend([0; 85]);
    let bytes = shell_stream_led(&[0; 10], &lead, true);
    assert_eq!(read_shell(&bytes), Ok(bytes.len()));
    let busy = vec![1; 20];
    let bytes = shell_stream_led(&[0; 10], &busy, true);
    assert!(read_shell(&bytes).is_err());
}

#[test]
fn a_shell_with_no_thickness_is_refused() {
    let bytes = shell_stream(&[0; 10], false);
    assert!(read_shell(&bytes).is_err());
}

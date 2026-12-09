use super::{solid_body_folder_feature, LIST};
use crate::carchive::reader::Reader;
use crate::carchive::rules::feature::livesectionfolder;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

#[test]
fn a_mate_group_is_a_feature_object_with_no_bytes_of_its_own() {
    let mut bytes = b"\xff\xff\x01\x00\x0d\x00moMateGroup_c".to_vec();
    bytes.extend(solid_body_folder_feature());
    bytes.truncate(bytes.len() - 4);
    let end = bytes.len();
    bytes.extend(LIST);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    let group = reader.ptr(None).expect("mate group");
    assert_eq!(group.obj_class(), Some("moMateGroup_c"));
    assert_eq!(reader.p, end);
}

/// A `moLiveSectionFolder_c` feature with an empty block, the block u32, and
/// `own` as the folder's own bytes.
fn live_section_folder(own: &[u8]) -> Vec<u8> {
    let mut bytes = solid_body_folder_feature();
    bytes.truncate(bytes.len() - 4);
    bytes.extend(own);
    bytes
}

fn read_live_section_folder(bytes: &[u8]) -> Result<usize, String> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    livesectionfolder(&mut reader)
        .map(|_| reader.p)
        .map_err(|error| format!("{error:?}"))
}

#[test]
fn a_live_section_folder_reads_u32_one_of_its_own() {
    let mut bytes = live_section_folder(&1u32.to_le_bytes());
    let end = bytes.len();
    bytes.extend(LIST);
    assert_eq!(read_live_section_folder(&bytes), Ok(end));
    let mut bytes = b"\xff\xff\x01\x00\x15\x00moLiveSectionFolder_c".to_vec();
    bytes.extend(live_section_folder(&1u32.to_le_bytes()));
    let end = bytes.len();
    bytes.extend(LIST);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    let folder = reader.ptr(None).expect("live section folder");
    assert_eq!(folder.obj_class(), Some("moLiveSectionFolder_c"));
    assert_eq!(reader.p, end);
}

#[test]
fn a_live_section_folder_with_another_own_word_is_refused() {
    for word in [0u32, 2, 0x0100_0000] {
        let mut bytes = live_section_folder(&word.to_le_bytes());
        bytes.extend(LIST);
        assert!(read_live_section_folder(&bytes).is_err(), "{word}");
    }
}

#[test]
fn a_live_section_folder_cut_short_by_the_stream_end_is_refused() {
    let mut bytes = live_section_folder(&1u32.to_le_bytes());
    bytes.truncate(bytes.len() - 3);
    assert!(read_live_section_folder(&bytes).is_err());
}

// SPDX-License-Identifier: Apache-2.0
//! Nested store selection and the outer body start.

#![allow(clippy::doc_markdown)]

use super::{scan_bytes, OUTER_MAGIC};
use crate::test_support::test_container::outer_body_catpart;
use crate::variant::Variant;

fn append_e5_test_record(bytes: &mut Vec<u8>, id: u32) {
    bytes.extend_from_slice(super::E5_MARKER);
    bytes.extend_from_slice(&[0xfe, 0x00]);
    bytes.extend_from_slice(&0u16.to_le_bytes());
    bytes.extend_from_slice(&[0x00, 0x00]);
    bytes.extend_from_slice(&id.to_le_bytes());
}

fn outer_with_preamble(body: &[u8]) -> Vec<u8> {
    let directory_length = 32usize;
    let directory_offset = 512usize;
    let mut bytes = vec![0u8; directory_length];
    bytes[..super::OUTER_MAGIC.len()].copy_from_slice(super::OUTER_MAGIC);
    bytes[8..12].copy_from_slice(
        &(u32::try_from(directory_offset).expect("fixture value fits u32")).to_be_bytes(),
    );
    bytes[12..16].copy_from_slice(
        &(u32::try_from(directory_length).expect("fixture value fits u32")).to_be_bytes(),
    );
    bytes.extend_from_slice(body);
    bytes.resize(directory_offset + directory_length, 0);
    bytes
}

const fn be_u32(value: u32) -> [u8; 4] {
    value.to_be_bytes()
}

fn one_descriptor(name: &str, phys_off: u32, phys_len: u32) -> Vec<u8> {
    let mut bytes = vec![0u8; 0x54];
    bytes[0x0c..0x10].copy_from_slice(&be_u32(phys_len));
    let mut at = 0x10;
    for byte in name.bytes() {
        bytes[at] = byte;
        bytes[at + 1] = 0;
        at += 2;
    }
    bytes[0x50..0x54].copy_from_slice(&be_u32(1));
    bytes.extend_from_slice(&be_u32(phys_off));
    bytes.extend_from_slice(&be_u32(phys_len));
    bytes.extend_from_slice(&be_u32(phys_len));
    bytes.extend_from_slice(&be_u32(0));
    bytes.extend_from_slice(&be_u32(0));
    bytes
}

fn storage_block(name: &str, payload: &[u8]) -> Vec<u8> {
    let mut block = Vec::new();
    block.extend_from_slice(&[0x34, 0x12]);
    block.extend_from_slice(b"CATStorageProperty");
    block.extend_from_slice(b"CATUnicodeString");
    block.extend_from_slice(&[0xa0, 0x02, 0, 0, 0, 0, 0x34]);
    block.push(u8::try_from(name.len()).expect("fixture name fits u8"));
    block.extend_from_slice(name.as_bytes());
    block.extend_from_slice(payload);
    block
}

fn wrap_blocks(blocks: &[u8]) -> Vec<u8> {
    let directory_offset = 16 + blocks.len();
    let mut file = OUTER_MAGIC.to_vec();
    file.extend_from_slice(&be_u32(
        u32::try_from(directory_offset).expect("fixture offset fits u32"),
    ));
    file.extend_from_slice(&be_u32(
        u32::try_from(super::DIR_MAGIC.len()).expect("magic"),
    ));
    file.extend_from_slice(blocks);
    file.extend_from_slice(super::DIR_MAGIC);
    file
}

/// Header store: 32-byte header, one stream, then a catalog. `overshoot` places
/// the catalog magic that many bytes before the declared catalog offset.
fn header_store(stream: &[u8], overshoot: usize, entry0: Option<u32>) -> Vec<u8> {
    let stream_off = 32u32;
    let catalog_off = stream_off + u32::try_from(stream.len()).expect("fixture stream fits u32");
    let mut directory = super::DIR_MAGIC.to_vec();
    directory.extend_from_slice(&one_descriptor(
        "MainDataStream",
        stream_off,
        u32::try_from(stream.len()).expect("fixture stream fits u32"),
    ));
    if let Some(kind) = entry0 {
        if directory.len() < 174 {
            directory.extend(std::iter::repeat_n(0, 174 - directory.len()));
        }
        directory[165] = 0x01;
        directory[166..170].copy_from_slice(&be_u32(kind));
        directory[170..174].copy_from_slice(&be_u32(0));
    }
    let mut store = OUTER_MAGIC.to_vec();
    store.extend_from_slice(&be_u32(
        catalog_off + u32::try_from(overshoot).expect("gap"),
    ));
    store.extend_from_slice(&be_u32(
        u32::try_from(directory.len()).expect("fixture directory fits u32"),
    ));
    store.extend_from_slice(&[0xff; 8]);
    store.extend_from_slice(&[0; 8]);
    store.extend_from_slice(stream);
    store.extend_from_slice(&directory);
    store
}

fn main_stream_bytes(data: &[u8]) -> Vec<u8> {
    let directory = super::parse_stream_directory(data).expect("nested store");
    let descriptor = directory
        .descriptors
        .iter()
        .find(|descriptor| descriptor.name == "MainDataStream")
        .expect("MainDataStream");
    let extent = descriptor.extents.first().expect("extent");
    let start = directory.inner + usize::try_from(extent.phys_off).expect("offset");
    let end = start + usize::try_from(extent.phys_len).expect("length");
    data[start..end].to_vec()
}

#[test]
fn overshoot_catalog_magic_still_yields_the_stream() {
    let stream = b"overshoot-stream";
    let file = wrap_blocks(&storage_block("CATStdCont", &header_store(stream, 9, None)));
    let origin = file[8..]
        .windows(8)
        .position(|window| window == OUTER_MAGIC.as_slice())
        .expect("nested magic")
        + 8;
    let declared = origin
        + usize::try_from(u32::from_be_bytes(
            file[origin + 8..origin + 12].try_into().expect("A"),
        ))
        .expect("declared catalog");
    assert_ne!(
        file.get(declared..declared + super::DIR_MAGIC.len()),
        Some(super::DIR_MAGIC.as_slice())
    );
    assert_eq!(main_stream_bytes(&file), stream);
}

#[test]
fn headerless_block_reads_the_stream_from_the_block_start() {
    let stream = b"headerless-stream";
    let prefix = storage_block("CATStdCont", &[]);
    let mut payload = vec![0u8; 64 - prefix.len() + stream.len()];
    let stream_at = 64 - prefix.len();
    payload[stream_at..stream_at + stream.len()].copy_from_slice(stream);
    let mut directory = super::DIR_MAGIC.to_vec();
    directory.extend_from_slice(&one_descriptor(
        "MainDataStream",
        64,
        u32::try_from(stream.len()).expect("fixture stream fits u32"),
    ));
    directory.extend(std::iter::repeat_n(
        0,
        174usize.saturating_sub(directory.len()),
    ));
    directory[165] = 0x01;
    directory[166..170].copy_from_slice(&be_u32(132));
    directory[170..174].copy_from_slice(&be_u32(0));
    payload.extend_from_slice(&directory);
    payload.extend(std::iter::repeat_n(0, 126));
    let file = wrap_blocks(&storage_block("CATStdCont", &payload));
    let directory = super::parse_stream_directory(&file).expect("header-less store");
    assert_eq!(&file[directory.inner..directory.inner + 2], &[0x34, 0x12]);
    assert_eq!(main_stream_bytes(&file), stream);
}

#[test]
fn seebody_store_does_not_replace_an_owned_store() {
    let mut blocks = storage_block("CATSeeBodyCont", &header_store(b"see-body", 0, None));
    blocks.extend_from_slice(&storage_block(
        "CATStdCont",
        &header_store(b"std-body", 0, Some(132)),
    ));
    assert_eq!(main_stream_bytes(&wrap_blocks(&blocks)), b"std-body");
}

#[test]
fn embedded_document_catalog_does_not_replace_a_later_store() {
    let mut blocks = storage_block("CATStdCont", &header_store(b"embedded", 0, Some(94)));
    blocks.extend_from_slice(&storage_block(
        "CATBRepModeContainer",
        &header_store(b"real-body", 0, Some(132)),
    ));
    assert_eq!(main_stream_bytes(&wrap_blocks(&blocks)), b"real-body");
}

#[test]
fn xdoc_store_precedes_a_brep_mode_store() {
    let mut blocks = storage_block("CATBRepModeContainer", &header_store(b"brep-mode", 0, None));
    blocks.extend_from_slice(&storage_block(
        "CATXDocLinkCont",
        &header_store(b"xdoc-body", 0, None),
    ));
    assert_eq!(main_stream_bytes(&wrap_blocks(&blocks)), b"xdoc-body");
}

#[test]
fn headerless_embedded_catalog_is_not_a_stream_store() {
    let prefix = storage_block("CATStdCont", &[]);
    let mut payload = vec![0u8; 64 - prefix.len()];
    let mut directory = super::DIR_MAGIC.to_vec();
    directory.extend_from_slice(&one_descriptor("MainDataStream", 64, 4));
    directory.extend(std::iter::repeat_n(
        0,
        174usize.saturating_sub(directory.len()),
    ));
    directory[165] = 0x01;
    directory[166..170].copy_from_slice(&be_u32(94));
    directory[170..174].copy_from_slice(&be_u32(0));
    payload.extend_from_slice(b"nope");
    payload.extend_from_slice(&directory);
    assert!(
        super::parse_stream_directory(&wrap_blocks(&storage_block("CATStdCont", &payload)))
            .is_none()
    );
}

#[test]
fn overshoot_descriptor_may_end_at_the_declared_catalog_offset() {
    let stream = b"overshoot-stream";
    let overshoot = 9u32;
    let stream_off = 32u32;
    let catalog_off = stream_off + u32::try_from(stream.len()).expect("fixture stream fits u32");
    let mut directory = super::DIR_MAGIC.to_vec();
    directory.extend_from_slice(&one_descriptor(
        "MainDataStream",
        stream_off,
        u32::try_from(stream.len()).expect("fixture stream fits u32"),
    ));
    directory.extend_from_slice(&one_descriptor("SceneGraph", catalog_off, overshoot));
    let mut store = OUTER_MAGIC.to_vec();
    store.extend_from_slice(&be_u32(catalog_off + overshoot));
    store.extend_from_slice(&be_u32(
        u32::try_from(directory.len()).expect("fixture directory fits u32"),
    ));
    store.extend_from_slice(&[0xff; 8]);
    store.extend_from_slice(&[0; 8]);
    store.extend_from_slice(stream);
    store.extend_from_slice(&directory);
    let file = wrap_blocks(&storage_block("CATStdCont", &store));
    assert_eq!(main_stream_bytes(&file), stream);
}

#[test]
fn unadmitted_owned_store_leaves_the_outer_e5_route() {
    let mut body = Vec::new();
    for id in 0..10 {
        append_e5_test_record(&mut body, id);
    }
    body.extend_from_slice(b"FINJPL  \x00\x00\x00\x01");
    let prefix = storage_block("CATStdCont", &[]);
    let stream = [0x30, 0x04, 0x04, 0xff, 0, 0, 0, 0];
    let mut payload = vec![0u8; 64 - prefix.len() + stream.len()];
    let stream_at = 64 - prefix.len();
    payload[stream_at..stream_at + stream.len()].copy_from_slice(&stream);
    let mut directory = super::DIR_MAGIC.to_vec();
    directory.extend_from_slice(&one_descriptor(
        "MainDataStream",
        64,
        u32::try_from(stream.len()).expect("fixture stream fits u32"),
    ));
    directory.extend(std::iter::repeat_n(
        0,
        174usize.saturating_sub(directory.len()),
    ));
    directory[165] = 0x01;
    directory[166..170].copy_from_slice(&be_u32(132));
    directory[170..174].copy_from_slice(&be_u32(0));
    payload.extend_from_slice(&directory);
    body.extend_from_slice(&storage_block("CATStdCont", &payload));
    let file = outer_with_preamble(&body);
    assert!(super::parse_stream_directory(&file).is_some());
    let scan = crate::test_support::with_service_context(|ctx| scan_bytes(ctx, file))
        .expect("scan the container");
    assert!(scan.inner.is_none());
    assert_eq!(scan.variant, Variant::E5Stream);
}

fn filled_outer(fill_ff: bool, directory_length: usize, directory_offset: usize) -> Vec<u8> {
    let mut file = vec![0u8; directory_offset + directory_length];
    file[..8].copy_from_slice(OUTER_MAGIC);
    file[8..12].copy_from_slice(&be_u32(
        u32::try_from(directory_offset).expect("fixture offset fits u32"),
    ));
    file[12..16].copy_from_slice(&be_u32(
        u32::try_from(directory_length).expect("fixture length fits u32"),
    ));
    if fill_ff {
        file[16..24].fill(0xff);
    }
    file
}

#[test]
fn full_header_body_starts_at_byte_64_and_keeps_the_declared_preamble_end() {
    let mut file = filled_outer(true, 400, 900);
    file[80..88].copy_from_slice(b"FINJPL  ");
    file[500..508].copy_from_slice(b"FINJPL  ");
    let body = super::outer_body_range(&file).expect("body");
    assert_eq!(body.range(), 64..900);
    assert_eq!(super::outer_preamble_range(&file), Some(400..500));
    let segments = super::finjpl_segments(&body);
    assert!(segments.iter().any(|segment| segment.range.start == 80));
}

#[test]
fn zero_prefix_with_an_early_segment_starts_the_body_at_byte_64() {
    let mut file = filled_outer(false, 200, 500);
    file[80..88].copy_from_slice(b"FINJPL  ");
    assert_eq!(
        super::outer_body_range(&file).expect("body").range().start,
        64
    );
}

#[test]
fn short_declared_header_keeps_the_body_at_the_declared_length() {
    let file = outer_body_catpart(b"FINJPL  \x00\x00\x00\x01tail");
    assert_eq!(
        super::outer_preamble_range(&file).expect("preamble").start,
        16
    );
}

#[test]
fn dual_region_header_starts_the_body_at_byte_64() {
    let mut file = filled_outer(false, 100, 400);
    file[16..20].copy_from_slice(&be_u32(80));
    file[24] = 1;
    file[80..96].copy_from_slice(super::DIR_MAGIC);
    assert_eq!(
        super::outer_body_range(&file).expect("body").range().start,
        64
    );
}

#[test]
fn an_unmatched_early_word_does_not_move_the_body_start() {
    let mut file = filled_outer(false, 100, 400);
    file[16..20].copy_from_slice(&be_u32(80));
    file[24] = 1;
    assert_eq!(
        super::outer_body_range(&file).expect("body").range().start,
        100
    );
}

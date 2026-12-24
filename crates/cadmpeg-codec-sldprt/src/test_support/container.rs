// SPDX-License-Identifier: Apache-2.0
//! Synthetic outer-container byte builders for crate tests.

use std::io::Write;

use crate::container::MARKER;

use super::parasolid::{
    owned_triangle_with_kind, parasolid_payload, parasolid_with_body, triangle_sheet,
};

/// Whether `image` is a compound-file part rather than a block container.
pub(crate) fn is_compound_file(image: &[u8]) -> bool {
    image.starts_with(&crate::container::COMPOUND_FILE_MAGIC)
}

/// Nibble-swap a section name into its stored form (the swap is its own inverse,
/// so the decoder recovers the original).
fn swap_name(name: &str) -> Vec<u8> {
    name.bytes().map(|b| b.rotate_left(4)).collect()
}

fn raw_deflate(data: &[u8]) -> Vec<u8> {
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

pub(super) fn zlib(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

/// Assemble one CRC-validated block frame carrying `payload`, named `section`.
pub(crate) fn make_block(type_id: u32, section: &str, payload: &[u8]) -> Vec<u8> {
    let comp = raw_deflate(payload);
    let preamble = swap_name(section);
    let mut b = Vec::new();
    b.extend_from_slice(&MARKER);
    b.extend_from_slice(&type_id.to_le_bytes());
    b.extend_from_slice(&crc32fast::hash(payload).to_le_bytes());
    b.extend_from_slice(&(u32::try_from(comp.len()).expect("length fits u32")).to_le_bytes());
    b.extend_from_slice(&(u32::try_from(payload.len()).expect("length fits u32")).to_le_bytes());
    b.extend_from_slice(&(u32::try_from(preamble.len()).expect("length fits u32")).to_le_bytes());
    b.extend_from_slice(&preamble);
    b.extend_from_slice(&comp);
    b
}

/// A cache-cell grid entry: the marker, the `2L / L/2 / L` size triple, a name
/// length, and the nibble-swapped name.
pub(crate) fn make_cache_cell(logical_len: u32, name: &str) -> Vec<u8> {
    let swapped = swap_name(name);
    let mut b = Vec::new();
    b.extend_from_slice(&MARKER);
    b.extend_from_slice(&0u32.to_le_bytes()); // +6 type_id
    b.extend_from_slice(&(logical_len * 2).to_le_bytes()); // +10 2L
    b.extend_from_slice(&(logical_len / 2).to_le_bytes()); // +14 L/2
    b.extend_from_slice(&logical_len.to_le_bytes()); // +18 L
    b.extend_from_slice(&(u32::try_from(swapped.len()).expect("length fits u32")).to_le_bytes()); // +22 name_len
    b.extend_from_slice(&swapped);
    b
}

pub(crate) fn anchored_cache_cell(
    stride: usize,
    displacement: u32,
    name: &str,
    fill: u8,
) -> Vec<u8> {
    assert!((5..=14).contains(&displacement));
    let logical = u32::try_from(stride)
        .unwrap()
        .checked_mul(displacement)
        .unwrap();
    let mut bytes = vec![fill; usize::try_from(displacement).unwrap()];
    bytes.extend(make_cache_cell(logical, name));
    assert!(bytes.len() <= stride);
    bytes.resize(stride, fill);
    bytes
}

/// A tail section-directory entry naming an OPC part.
pub(crate) fn make_directory_entry(type_id: u32, size: u32, name: &str) -> Vec<u8> {
    let swapped = swap_name(name);
    let mut b = Vec::new();
    b.extend_from_slice(&MARKER);
    b.extend_from_slice(&type_id.to_le_bytes()); // +6
    b.extend_from_slice(&0u32.to_le_bytes()); // +10 zero
    b.extend_from_slice(&size.to_le_bytes()); // +14 size
    b.extend_from_slice(&0u32.to_le_bytes()); // +18 zero
    b.extend_from_slice(&(u32::try_from(swapped.len()).expect("length fits u32")).to_le_bytes()); // +22 name_len
    b.extend_from_slice(&[0u8; 14]); // +26 descriptor
    b.extend_from_slice(&swapped); // +40 name
    b.extend_from_slice(&[0xe5, 0x4b, 0x57, 0x5b, 0x00, 0x00]); // trailer
    b
}

/// A `.sldprt` whose partition block carries `triangle_body`.
pub(crate) fn sldprt_with_body(body: &[u8]) -> Vec<u8> {
    let mut f = outer_header();
    f.extend_from_slice(&make_block(
        0x20,
        "Contents/Config-0-Partition",
        &parasolid_with_body(
            super::parasolid::PARTITION_DESCRIPTION,
            super::parasolid::BODY_SCHEMA,
            body,
        ),
    ));
    f
}

pub(crate) fn add_solidworks_version(source: &mut Vec<u8>, version: u32) {
    source.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        format!(r#"<?xml version="1.0"?><swSolidWorks swVersion="{version}"/>"#).as_bytes(),
    ));
}

pub(crate) fn sldprt_with_body_and_envelope(body: &[u8]) -> Vec<u8> {
    let mut f = sldprt_with_body(body);
    let mut payload = b"moBBoxCenterData_c".to_vec();
    payload.extend_from_slice(&1u32.to_le_bytes());
    for value in [0.01f64, 0.02, -0.03, 0.04] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(b"moDefaultRefPlnData_c");
    for value in [0.001f64, 0.002, 0.003, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&[0xff, 0xff, 1, 0, 21, 0]);
    payload.extend_from_slice(b"moTransRefPlaneData_c");
    payload.extend_from_slice(&[
        1, 0, 0, 0, 1, 0, 0, 0, 0xff, 0x80, 0, 0, 0x80, 0x40, 0, 0, 95, 0, 0, 0, 0, 0, 0, 0, 1,
    ]);
    for value in [0.01f64, 0.02, 0.03, 0.1, 0.2, 0.3, -0.1, -0.2, -0.3, 0.5] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(b"moConfigurationMgr_c");
    let mut configuration = [0u8; 125];
    configuration[66..70].copy_from_slice(&17u32.to_le_bytes());
    configuration[107] = 3;
    configuration[117..125].copy_from_slice(&132_537_600_000_000_000u64.to_le_bytes());
    payload.extend_from_slice(&configuration);
    payload.extend_from_slice(b"moLengthUserUnits_c");
    payload.extend_from_slice(&[0xff, 0xfe, 0xff, 4, b'I', 0, b'N', 0]);
    f.extend(make_block(0x43, "SWObjects", &payload));
    let mut part = vec![255, 255, 1, 0, 8, 0];
    part.extend_from_slice(b"moPart_c");
    part.extend_from_slice(&42u32.to_le_bytes());
    part.extend_from_slice(&0u32.to_le_bytes());
    part.extend_from_slice(&2026u32.to_le_bytes());
    part.extend_from_slice(&[255, 255, 1, 0, 12, 0]);
    part.extend_from_slice(b"moNodeName_c");
    f.extend(make_block(0x43, "SWObjects/PartRoot", &part));
    f.extend(make_block(
        0x44,
        "Units",
        br#"<Metadata><Property Name="SW_UnitsLinear" Value="0"/></Metadata>"#,
    ));
    native_envelope_fixture(&f)
}

pub(crate) fn sldprt_with_partition_and_deltas(partition: &[u8], deltas: &[u8]) -> Vec<u8> {
    let mut f = outer_header();
    let mut payload = parasolid_with_body(
        super::parasolid::PARTITION_DESCRIPTION,
        super::parasolid::BODY_SCHEMA,
        partition,
    );
    payload.extend(parasolid_with_body(
        super::parasolid::DELTAS_DESCRIPTION,
        super::parasolid::BODY_SCHEMA,
        deltas,
    ));
    f.extend_from_slice(&make_block(0x20, "Contents/Config-0-Partition", &payload));
    f
}

/// Two configuration sites whose partitions each hold one open triangle, a
/// sheet body (`body_type` 3, `parasolid.md` BODY).
pub(crate) fn sldprt_with_colliding_sites() -> Vec<u8> {
    let mut f = outer_header();
    f.extend(make_block(
        0x20,
        "Contents/Config-0-Partition",
        &parasolid_with_body(
            super::parasolid::PARTITION_DESCRIPTION,
            super::parasolid::BODY_SCHEMA,
            &triangle_sheet(&[owned_triangle_with_kind(0, 700, 0.0, 3)]).stream_body(),
        ),
    ));
    f.extend(make_block(
        0x21,
        "Contents/Config-1-Partition",
        &parasolid_with_body(
            super::parasolid::PARTITION_DESCRIPTION,
            super::parasolid::BODY_SCHEMA,
            &triangle_sheet(&[owned_triangle_with_kind(0, 701, 10.0, 3)]).stream_body(),
        ),
    ));
    f
}

/// The 8-byte outer header (`file_id`, then big-endian `version == 4`).
pub(crate) fn outer_header() -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&0x0000_0001u32.to_le_bytes());
    b.extend_from_slice(&0x0000_0004u32.to_be_bytes());
    b
}

/// A synthetic `.sldprt`: header, a PNG-preview block, a Parasolid block, a
/// cache cell, and a tail-directory entry.
pub(crate) fn synthetic_sldprt() -> Vec<u8> {
    let mut f = outer_header();
    f.extend_from_slice(&make_block(
        0x10,
        "PreviewPNG",
        &[0x89, b'P', b'N', b'G', 1, 2, 3, 4],
    ));
    f.extend_from_slice(&make_block(
        0x20,
        "Contents/Config-0-Partition",
        &parasolid_payload(
            super::parasolid::PARTITION_DESCRIPTION,
            super::parasolid::BODY_SCHEMA,
        ),
    ));
    f.extend_from_slice(&anchored_cache_cell(100, 9, "Contents/DisplayLists", 0));
    f.extend_from_slice(&make_directory_entry(0x30, 2, "[Content_Types].xml"));
    f
}

/// Scan a synthetic input with the service test context.
pub(crate) fn scan(bytes: &[u8]) -> crate::container::ContainerScan<'_> {
    crate::container::scan(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_core::decode::View::over_retained(bytes),
    )
    .expect("synthetic container fits service policy")
}

/// The local, central and end-of-directory signature tokens
/// [`native_envelope_fixture`] writes. They are made up: nonzero and
/// pairwise distinct, as §1.1 states.
pub(crate) const FIXTURE_LOCAL_TOKEN: [u8; 4] = [0x66, 0x5a, 0x7e, 0x56];
pub(crate) const FIXTURE_CENTRAL_TOKEN: [u8; 4] = [0x93, 0xff, 0xad, 0x47];
pub(crate) const FIXTURE_ROOT_TOKEN: [u8; 4] = [0x2c, 0x35, 0x07, 0x31];

pub(crate) fn native_envelope_fixture(source: &[u8]) -> Vec<u8> {
    use cadmpeg_core::decode::View;
    let indexed = scan(source);
    let mut output = source[..8].to_vec();
    let mut central = Vec::new();
    for block in &indexed.blocks {
        let pre = usize::try_from(View::u32_le_at(source, block.offset + 22).unwrap()).unwrap();
        let end = block.offset + 26 + pre + usize::try_from(block.comp_sz).unwrap();
        let relative = u32::try_from(output.len() - 8).unwrap();
        output.extend(FIXTURE_LOCAL_TOKEN);
        output.extend(&source[block.offset..end]);
        central.extend(FIXTURE_CENTRAL_TOKEN);
        central.extend([0u8; 2]);
        central.extend(&source[block.offset..block.offset + 26]);
        central.extend([0u8; 4]);
        central.extend(1u16.to_le_bytes());
        central.extend([0u8; 4]);
        central.extend(relative.to_le_bytes());
        central.extend(&source[block.offset + 26..block.offset + 26 + pre]);
    }
    for cell in &indexed.cache_cells {
        output.extend(source.get(cell.physical_range.clone().unwrap()).unwrap());
    }
    let central_start = output.len();
    let central_size = u32::try_from(central.len()).unwrap();
    output.extend(central);
    output.extend(FIXTURE_ROOT_TOKEN);
    output.extend([0u8; 4]);
    let count = u16::try_from(indexed.blocks.len()).unwrap();
    output.extend(count.to_le_bytes());
    output.extend(count.to_le_bytes());
    output.extend(central_size.to_le_bytes());
    output.extend(u32::try_from(central_start - 8).unwrap().to_le_bytes());
    output.extend(0u16.to_le_bytes());
    output
}

pub(crate) fn native_padding_fixture(root_only: &[u8], fill: u8) -> Vec<u8> {
    use cadmpeg_core::decode::View;
    let root = root_only.len() - 22;
    let count = View::u16_le_at(root_only, root + 8).unwrap();
    let mut output = root_only[..root].to_vec();
    output.extend([fill; 2]);
    let base = output.len();
    output.extend([fill; 9]);
    output.extend(MARKER);
    output.extend(0u32.to_le_bytes());
    for value in [1890u32, 472, 945] {
        output.extend(value.to_le_bytes());
    }
    output.extend(1u16.to_le_bytes());
    output.extend(0u16.to_le_bytes());
    output.extend([0u8; 14]);
    output.push(b'X'.rotate_left(4));
    output.resize(base + 105, fill);
    output.truncate(output.len() - 2);
    let new_root = output.len();
    output.extend(&root_only[root..]);
    let size = View::u32_le_at(&output, new_root + 12).unwrap();
    output[new_root + 12..new_root + 16].copy_from_slice(&(size + 105).to_le_bytes());
    let footer = output.len();
    output.extend([fill; 5]);
    output.extend([0u8; 4]);
    output.extend(count.to_le_bytes());
    output.extend(count.to_le_bytes());
    output.extend(105u32.to_le_bytes());
    output.extend(1050u32.to_le_bytes());
    output.extend(0u16.to_le_bytes());
    output.resize(footer + 42, fill);
    output
}

/// The sector size of the shared CFB fixture.
pub(crate) const CFB_SECTOR: usize = 512;

/// Regular sector `sector` of a CFB file with 512-byte sectors.
pub(crate) fn cfb_sector_mut(file: &mut [u8], sector: usize) -> &mut [u8] {
    let start = (sector + 1) * CFB_SECTOR;
    &mut file[start..start + CFB_SECTOR]
}

/// The shared CFB fixture with a second regular stream `name` in sectors 10
/// to 17: `stream`, padded with zero bytes to the 4096 bytes it declares.
pub(crate) fn compound_with_stream(name: &str, stream: &[u8]) -> Vec<u8> {
    use cadmpeg_test_support::bytes::{put_u16, put_u32};
    let mut file = cadmpeg_test_support::compound::compound_fixture();
    assert!(stream.len() <= 8 * CFB_SECTOR);
    file.extend_from_slice(stream);
    file.extend_from_slice(&[0; 8 * CFB_SECTOR][stream.len()..]);
    let fat = cfb_sector_mut(&mut file, 9);
    for sector in 10..17 {
        put_u32(fat, sector * 4, u32::try_from(sector + 1).unwrap());
    }
    put_u32(fat, 17 * 4, 0xffff_fffe);
    let directory = cfb_sector_mut(&mut file, 0);
    put_u32(directory, 128 + 72, 2);
    let entry = &mut directory[2 * 128..3 * 128];
    let units = name.encode_utf16().collect::<Vec<_>>();
    for (index, unit) in units.iter().enumerate() {
        put_u16(entry, index * 2, *unit);
    }
    put_u16(entry, 64, u16::try_from((units.len() + 1) * 2).unwrap());
    entry[66] = 2;
    entry[67] = 0;
    entry[68..80].fill(0xff);
    put_u32(entry, 116, 10);
    entry[120..128].copy_from_slice(&4096_u64.to_le_bytes());
    file
}

/// `bytes` as one implode member (spec §1): literal mode `0`, dictionary
/// code `4`, each byte an uncoded literal, then the end marker.
pub(crate) fn imploded_literals(bytes: &[u8]) -> Vec<u8> {
    let mut member = vec![0, 4];
    let mut written = 0_usize;
    let mut put = |value: u32, count: usize| {
        for index in 0..count {
            if written.is_multiple_of(8) {
                member.push(0);
            }
            if (value >> index) & 1 == 1 {
                *member.last_mut().unwrap() |= 1 << (written % 8);
            }
            written += 1;
        }
    };
    for &byte in bytes {
        put(0, 1);
        put(u32::from(byte), 8);
    }
    // A copy flag, length symbol 15 (canonical code 1111111, stored
    // inverted) and the extra bits 255: the end length 519.
    put(1, 1);
    put(0, 7);
    put(255, 8);
    member
}

pub(crate) fn scrub_property_fixture(codepage: u16, text: &[u8]) -> Vec<u8> {
    let mut source = cadmpeg_test_support::compound::compound_fixture();
    let name = "\u{5}SummaryInformation";
    let entry = &mut source[640..768];
    entry[..64].fill(0);
    for (index, unit) in name.encode_utf16().chain(std::iter::once(0)).enumerate() {
        entry[index * 2..index * 2 + 2].copy_from_slice(&unit.to_le_bytes());
    }
    entry[64..66].copy_from_slice(
        &((u16::try_from(name.encode_utf16().count()).unwrap() + 1) * 2).to_le_bytes(),
    );
    let stream = &mut source[1024..5120];
    stream.fill(0);
    stream[..2].copy_from_slice(&0xfffe_u16.to_le_bytes());
    stream[24..28].copy_from_slice(&1_u32.to_le_bytes());
    stream[28..44].copy_from_slice(&[
        0xe0, 0x85, 0x9f, 0xf2, 0xf9, 0x4f, 0x68, 0x10, 0xab, 0x91, 0x08, 0x00, 0x2b, 0x27, 0xb3,
        0xd9,
    ]);
    stream[44..48].copy_from_slice(&48_u32.to_le_bytes());
    stream[48..52].copy_from_slice(&(40_u32 + u32::try_from(text.len()).unwrap()).to_le_bytes());
    stream[52..56].copy_from_slice(&2_u32.to_le_bytes());
    stream[56..60].copy_from_slice(&1_u32.to_le_bytes());
    stream[60..64].copy_from_slice(&24_u32.to_le_bytes());
    stream[64..68].copy_from_slice(&2_u32.to_le_bytes());
    stream[68..72].copy_from_slice(&32_u32.to_le_bytes());
    stream[72..76].copy_from_slice(&2_u32.to_le_bytes());
    stream[76..78].copy_from_slice(&codepage.to_le_bytes());
    stream[80..84].copy_from_slice(&30_u32.to_le_bytes());
    stream[84..88].copy_from_slice(&u32::try_from(text.len()).unwrap().to_le_bytes());
    stream[88..88 + text.len()].copy_from_slice(text);
    source
}

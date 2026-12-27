// SPDX-License-Identifier: Apache-2.0

use std::fmt::Write as _;
use std::io::Cursor;

use cadmpeg_core::decode::View;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};

use super::{
    decompress, decrypt, directory, document_path, host_items, project_id, switches, Directory,
    DIRECTORY, DOCUMENT_BASE_CLASS, HOST_CLASS, HOST_DATA, HOST_ITEMS, MODULE, MODULE_NAMES,
    MODULE_SOURCE, PRESENCE, PROJECT, SWITCHES, VERSION_HEADER,
};
use crate::loss::IronCadLossCode;
use crate::test_support::{framed, scene_cfb};
use crate::IronCadCodec;

const ID: &str = "{00000000-0000-0000-0000-000000000001}";
const LIBRARY: &str = "*\\G{00020430-0000-0000-C000-000000000046}#2.0#0#stdole2.tlb#Automation";
const CACHE: &[u8] = b"compiler cache";

fn view(bytes: &[u8]) -> View<'_> {
    View::over_retained(bytes)
}

/// Stores `plain` as one compressed chunk of literal tokens.
fn compress(plain: &[u8]) -> Vec<u8> {
    let tokens: Vec<u8> = plain
        .chunks(8)
        .flat_map(|run| std::iter::once(0).chain(run.iter().copied()))
        .collect();
    let header = 0xb000 | u16::try_from(tokens.len() - 1).unwrap();
    [&[1][..], &header.to_le_bytes(), &tokens].concat()
}

fn record(id: u16, value: &[u8]) -> Vec<u8> {
    let length = u32::try_from(value.len()).unwrap();
    [&id.to_le_bytes()[..], &length.to_le_bytes(), value].concat()
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn directory_records() -> Vec<(u16, Vec<u8>)> {
    let library = [
        &u32::try_from(LIBRARY.len()).unwrap().to_le_bytes()[..],
        LIBRARY.as_bytes(),
        &[0; 6],
    ]
    .concat();
    vec![
        (0x01, vec![1, 0, 0, 0]),
        (0x02, vec![9, 4, 0, 0]),
        (0x14, vec![9, 4, 0, 0]),
        (0x03, vec![0xe4, 4]),
        (0x04, b"Macros".to_vec()),
        (0x05, vec![]),
        (0x40, vec![]),
        (0x06, vec![]),
        (0x3d, vec![]),
        (0x07, vec![0; 4]),
        (0x08, vec![0; 4]),
        (0x09, vec![7, 0, 0, 0]),
        (0x0c, vec![]),
        (0x3c, vec![]),
        (0x16, b"stdole".to_vec()),
        (0x3e, utf16("stdole")),
        (0x0d, library),
        (0x0f, vec![1, 0]),
        (0x13, vec![0x12, 0x34]),
        (0x19, b"ThisDocument".to_vec()),
        (0x47, utf16("ThisDocument")),
        (0x1a, b"ThisDocument".to_vec()),
        (0x32, utf16("ThisDocument")),
        (0x1c, vec![]),
        (0x48, vec![]),
        (
            0x31,
            u32::try_from(CACHE.len()).unwrap().to_le_bytes().to_vec(),
        ),
        (0x1e, vec![0; 4]),
        (0x2c, vec![0x56, 0x78]),
        (0x22, vec![]),
        (0x2b, vec![]),
        (0x10, vec![]),
    ]
}

fn directory_stream(records: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let plain: Vec<u8> = records
        .iter()
        .flat_map(|(id, value)| {
            let mut stored = record(*id, value);
            if *id == 0x09 {
                stored.extend_from_slice(&3_u16.to_le_bytes());
            }
            stored
        })
        .collect();
    compress(&plain)
}

fn module_stream(source: &str) -> Vec<u8> {
    [CACHE, &compress(source.as_bytes())].concat()
}

/// Encrypts a protection setting as MS-OVBA §2.4.3.2 gives, with seed `2`,
/// which puts one ignored byte before the data.
fn encrypt(data: &[u8]) -> String {
    let key = ID.bytes().fold(0, u8::wrapping_add);
    let length = u32::try_from(data.len()).unwrap().to_le_bytes();
    let mut stored = vec![2, 0, 2 ^ key];
    let mut before = key;
    for &byte in &[&[0x5a][..], &length, data].concat() {
        stored.push(byte ^ stored[stored.len() - 2].wrapping_add(before));
        before = byte;
    }
    stored.iter().fold(String::new(), |mut text, byte| {
        write!(text, "{byte:02X}").unwrap();
        text
    })
}

fn project_text(cmg: &[u8], dpb: &[u8], gc: &[u8], tail: &str) -> String {
    format!(
        "ID=\"{ID}\"\r\nDocument=ThisDocument/&H00000000\r\nName=\"Macros\"\r\n\
         HelpContextID=\"0\"\r\nVersionCompatible32=\"393222000\"\r\nCMG=\"{}\"\r\n\
         DPB=\"{}\"\r\nGC=\"{}\"\r\n\r\n[Host Extender Info]\r\n\
         &H00000001={{3832D640-CF90-11CF-8E43-00A0C911005A}};VBE;&H00000000\r\n{tail}",
        encrypt(cmg),
        encrypt(dpb),
        encrypt(gc),
    )
}

fn open_project() -> String {
    project_text(&[0; 4], &[0], &[0xff], "")
}

fn host_data(class: &str, path: &str, stated: usize) -> Vec<u8> {
    let word = |value: usize| u32::try_from(value).unwrap().to_le_bytes();
    [
        record(0x0190, &word(1)),
        record(0x019a, &word(1)),
        record(0x01a4, &word(class.len())),
        record(0x01ae, &utf16(class)),
        record(0x01b8, &word(stated)),
        record(0x01c2, &utf16(path)),
        record(0x01cc, &word(77)),
    ]
    .concat()
}

fn switch_stream(values: &[(u16, u32)]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|(id, value)| record(*id, &value.to_le_bytes()))
        .collect()
}

/// The name map that MS-OVBA §2.3.3 gives for the document module.
fn name_map() -> Vec<u8> {
    [&b"ThisDocument\0"[..], &utf16("ThisDocument"), &[0; 4]].concat()
}

fn host_items_stream(cookie_base: u32) -> Vec<u8> {
    let prefix = |tag: u16, step: u32| {
        [
            &tag.to_le_bytes()[..],
            &1_u32.to_le_bytes(),
            &(cookie_base + step * 16).to_le_bytes(),
        ]
        .concat()
    };
    let entries: [(u16, u16, Vec<u8>); 7] = [
        (0x7b16, 0x0208, utf16("ThisDocument")),
        (0x7b2a, 0x021c, 1_u32.to_le_bytes().to_vec()),
        (0x7b35, 0x021e, utf16(DOCUMENT_BASE_CLASS)),
        (0x7b37, 0x0220, utf16(HOST_CLASS)),
        (0x7b39, 0x0222, 3_u16.to_le_bytes().to_vec()),
        (0x7b3b, 0x0224, 0_u16.to_le_bytes().to_vec()),
        (0x7b3d, 0x0226, 0_u32.to_le_bytes().to_vec()),
    ];
    let mut out = record(0x01f4, &1_u32.to_le_bytes());
    for (i, (tag, id, value)) in entries.into_iter().enumerate() {
        out.extend(prefix(tag, u32::try_from(i).unwrap()));
        out.extend(record(id, &value));
    }
    out
}

fn scene_streams() -> Vec<(&'static str, Vec<u8>)> {
    let mut streams = vec![
        (crate::container::SHAPE_DATA, framed(&[0; 16])),
        (crate::container::SHAPE_CONTENTS, framed(&[0; 16])),
        (crate::container::DOCUMENT_DATA, vec![0; 16]),
        (PRESENCE, vec![1, 0, 0, 0]),
        (DIRECTORY, directory_stream(&directory_records())),
        (MODULE, module_stream(MODULE_SOURCE)),
        (VERSION_HEADER, vec![0xcc, 0x61, 0x6d, 0, 0, 1, 0, 0xff]),
        (PROJECT, open_project().into_bytes()),
        (MODULE_NAMES, name_map()),
        (HOST_DATA, host_data(HOST_CLASS, "C:\\part.ics", 11)),
        (HOST_ITEMS, host_items_stream(0x01e4_1000)),
    ];
    streams.extend(SWITCHES.map(|(name, values)| (name, switch_stream(values))));
    streams
}

fn decode(streams: &[(&'static str, Vec<u8>)]) -> DecodeResult {
    let streams: Vec<(&str, &[u8])> = streams
        .iter()
        .map(|(name, data)| (*name, data.as_slice()))
        .collect();
    IronCadCodec
        .decode(
            &mut Cursor::new(scene_cfb(&streams)),
            &DecodeOptions::default(),
        )
        .unwrap()
}

/// Decodes the scene whose stream `name` holds `data` instead.
fn decode_with(name: &str, data: &[u8]) -> DecodeResult {
    let mut streams = scene_streams();
    for (stored, bytes) in &mut streams {
        if *stored == name {
            *bytes = data.to_vec();
        }
    }
    decode(&streams)
}

/// The streams of the VBA project that `result` charges as undecoded.
fn pending(result: &DecodeResult) -> Vec<&'static str> {
    let code = IronCadLossCode::SceneStreamsPending.note("").code;
    scene_streams()
        .into_iter()
        .map(|(name, _)| name)
        .filter(|name| super::reads(name))
        .filter(|name| {
            result.report().losses.iter().any(|loss| {
                loss.code == code && loss.message.starts_with(&format!("stream `{name}` "))
            })
        })
        .collect()
}

fn attribute<'a>(result: &'a DecodeResult, key: &str) -> Option<&'a str> {
    result
        .ir()
        .source
        .as_ref()?
        .attributes
        .iter()
        .find(|(name, _)| name.as_str() == key)
        .map(|(_, value)| value.as_str())
}

#[test]
fn a_project_without_macros_states_its_identity() {
    let result = decode(&scene_streams());
    assert_eq!(pending(&result), Vec::<&str>::new());
    for (key, value) in [
        ("vba_project_name", "Macros"),
        ("vba_project_version", "7.3"),
        ("vba_project_id", ID),
        ("vba_reference", LIBRARY),
        ("vba_document_path", "C:\\part.ics"),
    ] {
        assert_eq!(attribute(&result, key), Some(value), "{key}");
    }
    let unread = IronCadLossCode::PropertyUnread.note("").code;
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == unread && loss.message.contains(HOST_DATA))
            .count(),
        1
    );
}

#[test]
fn a_second_module_stream_is_charged() {
    let other = "apc/The VBA Project/_VBA_Project/VBA/Module1";
    let mut streams = scene_streams();
    streams.push((other, module_stream("Sub Run()\r\nEnd Sub\r\n")));
    let result = decode(&streams);
    let code = IronCadLossCode::SceneStreamsPending.note("").code;
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code && loss.message.contains(other)));
}

#[test]
fn compressed_chunks_match_the_published_examples() {
    let normal = [
        0x01, 0x2f, 0xb0, 0x00, 0x23, 0x61, 0x61, 0x61, 0x62, 0x63, 0x64, 0x65, 0x82, 0x66, 0x00,
        0x70, 0x61, 0x67, 0x68, 0x69, 0x6a, 0x01, 0x38, 0x08, 0x61, 0x6b, 0x6c, 0x00, 0x30, 0x6d,
        0x6e, 0x6f, 0x70, 0x06, 0x71, 0x02, 0x70, 0x04, 0x10, 0x72, 0x73, 0x74, 0x75, 0x76, 0x10,
        0x77, 0x78, 0x79, 0x7a, 0x00, 0x3c,
    ];
    assert_eq!(
        decompress(&normal).unwrap(),
        b"#aaabcdefaaaaghijaaaaaklaaamnopqaaaaaaaaaaaarstuvwxyzaaa"
    );
    let longest = [0x01, 0x03, 0xb0, 0x02, 0x61, 0x45, 0x00];
    assert_eq!(decompress(&longest).unwrap(), [b'a'; 73]);
}

#[test]
fn copy_offsets_widen_after_each_power_of_two() {
    let mut plain: Vec<u8> = (0..17).collect();
    let mut stored = compress(&plain);
    // Seventeen bytes precede the token, so its offset still takes five bits.
    stored[1..3].copy_from_slice(&0xb015_u16.to_le_bytes());
    let flags = stored.len() - 2;
    stored[flags] = 0b10;
    stored.extend_from_slice(&(16_u16 << 11).to_le_bytes());
    plain.extend_from_slice(&[0, 1, 2]);
    assert_eq!(decompress(&stored).unwrap(), plain);
}

#[test]
fn malformed_chunks_are_refused() {
    let valid = compress(b"text");
    assert_eq!(decompress(&valid).unwrap(), b"text");
    let mut signature = valid.clone();
    signature[0] = 2;
    let mut uncompressed = valid.clone();
    uncompressed[2] &= 0x7f;
    let mut second_chunk = valid.clone();
    second_chunk.extend_from_slice(&valid[1..]);
    let before_start = [1, 2, 0xb0, 1, 0, 0];
    let past_start = [1, 3, 0xb0, 2, b'a', 0, 0x10];
    let past_chunk = [1, 5, 0xb0, 6, b'a', 0xff, 0x0f, 0xff, 0x0f];
    for stored in [
        &[][..],
        &signature,
        &uncompressed,
        &second_chunk,
        &valid[..valid.len() - 1],
        &before_start,
        &past_start,
        &past_chunk,
    ] {
        assert!(decompress(stored).is_err(), "{stored:02x?}");
    }
}

#[test]
fn each_directory_record_is_required() {
    let records = directory_records();
    assert_eq!(
        directory(view(&directory_stream(&records))),
        Ok(Directory {
            name: "Macros".to_owned(),
            version: (7, 3),
            reference: LIBRARY.to_owned(),
            source_offset: CACHE.len(),
        })
    );
    for at in 0..records.len() {
        let mut without = records.clone();
        let (id, _) = without.remove(at);
        assert!(
            directory(view(&directory_stream(&without))).is_err(),
            "record {id:#x} is absent"
        );
        let mut longer = records.clone();
        longer[at].1.push(1);
        if ![0x04, 0x05].contains(&id) {
            assert!(
                directory(view(&directory_stream(&longer))).is_err(),
                "record {id:#x} is longer"
            );
        }
    }
}

#[test]
fn other_directory_values_are_refused() {
    for (id, value) in [
        (0x02_u16, vec![7, 4, 0, 0]),
        (0x03, vec![0xe9, 0xfd]),
        (0x04, vec![0xe9]),
        (0x07, vec![1, 0, 0, 0]),
        (0x0c, b"DEBUG = 1".to_vec()),
        (0x16, b"office".to_vec()),
        (0x3e, utf16("office")),
        (0x0f, vec![2, 0]),
        (0x19, b"Module1".to_vec()),
    ] {
        let mut records = directory_records();
        records
            .iter_mut()
            .find(|(stored, _)| *stored == id)
            .unwrap()
            .1 = value;
        assert!(
            directory(view(&directory_stream(&records))).is_err(),
            "record {id:#x}"
        );
    }
}

#[test]
fn a_protected_or_extended_project_is_refused() {
    let id = |text: &str, name: &str| {
        project_id(view(text.as_bytes()), name)
            .map(str::to_owned)
            .ok()
    };
    assert_eq!(id(&open_project(), "Macros").as_deref(), Some(ID));
    assert_eq!(id(&open_project(), "Other"), None);
    for text in [
        project_text(&[1, 0, 0, 0], &[0], &[0xff], ""),
        project_text(&[0; 4], &[1; 29], &[0xff], ""),
        project_text(&[0; 4], &[0], &[0], ""),
        project_text(&[0; 4], &[0], &[0xff], "\r\n[Workspace]\r\n"),
        open_project().replace("HelpContextID", "Module=Module1\r\nHelpContextID"),
        // The project key is the byte sum of the identifier.
        open_project().replace("000000000001}", "000000000002}"),
    ] {
        assert_eq!(id(&text, "Macros"), None, "{text}");
    }
}

#[test]
fn a_protection_setting_that_is_not_hexadecimal_is_refused() {
    for stored in ["", "02", "0202", "0200+1", "020", "0200é"] {
        assert_eq!(decrypt(stored, 0), None, "{stored}");
    }
}

#[test]
fn a_switch_with_another_value_is_refused() {
    for (name, values) in SWITCHES {
        assert_eq!(switches(view(&switch_stream(values)), values), Ok(()));
        for at in 0..values.len() {
            let mut other = values.to_vec();
            other[at].1 += 1;
            assert!(
                switches(view(&switch_stream(&other)), values).is_err(),
                "{name}"
            );
        }
        let trailing = [switch_stream(values), vec![0]].concat();
        assert!(switches(view(&trailing), values).is_err(), "{name}");
    }
}

#[test]
fn a_host_path_outside_ascii_is_read() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    assert_eq!(
        document_path(&ctx, view(&host_data(HOST_CLASS, "C:\\é.ics", 8))).as_deref(),
        Ok("C:\\é.ics")
    );
}

#[test]
fn a_stream_of_another_form_stays_undecoded_alone() {
    let exposed = MODULE_SOURCE.replace("VB_Exposed = True", "VB_Exposed = False");
    for (name, data) in [
        (PRESENCE, vec![0; 4]),
        (PRESENCE, vec![1, 0, 0, 0, 0]),
        (VERSION_HEADER, vec![0xcc, 0x61, 1, 0]),
        (VERSION_HEADER, vec![0xcd, 0x61, 1, 0, 0]),
        (VERSION_HEADER, vec![0xcc, 0x61, 1, 0, 1]),
        (MODULE_NAMES, name_map().repeat(2)),
        (
            MODULE,
            module_stream(&format!("{MODULE_SOURCE}Sub Run()\r\nEnd Sub\r\n")),
        ),
        (MODULE, module_stream(&exposed)),
        (MODULE, compress(MODULE_SOURCE.as_bytes())),
        (MODULE, CACHE[1..].to_vec()),
        (
            PROJECT,
            open_project().replace("Macros", "Other").into_bytes(),
        ),
        (HOST_DATA, host_data(HOST_CLASS, "a", 2)),
        (HOST_DATA, host_data(ID, "a", 1)),
        (HOST_DATA, host_data(HOST_CLASS, "", 0)),
        (HOST_DATA, [host_data(HOST_CLASS, "a", 1), vec![0]].concat()),
    ] {
        let result = decode_with(name, &data);
        assert_eq!(pending(&result), [name], "{data:02x?}");
        assert_eq!(attribute(&result, "vba_project_name"), Some("Macros"));
        assert_eq!(
            attribute(&result, "vba_project_id").is_some(),
            name != PROJECT
        );
        assert_eq!(
            attribute(&result, "vba_document_path").is_some(),
            name != HOST_DATA
        );
    }
}

#[test]
fn streams_that_need_an_undecoded_directory_stay_undecoded() {
    let result = decode_with(DIRECTORY, &directory_stream(&directory_records()[1..]));
    assert_eq!(pending(&result), [DIRECTORY, MODULE, PROJECT]);
    assert_eq!(attribute(&result, "vba_project_name"), None);
    assert_eq!(attribute(&result, "vba_project_id"), None);
}

#[test]
fn host_project_items_accepts_document_module_and_refuses_variants() {
    let valid = host_items_stream(0x01e5_2000);
    assert_eq!(host_items(view(&valid)), Ok(()));

    let mut bad_tag = valid.clone();
    bad_tag[10] ^= 1;
    assert!(host_items(view(&bad_tag)).is_err());

    let mut bad_count = valid.clone();
    bad_count[12] = 2;
    assert!(host_items(view(&bad_count)).is_err());

    let mut unaligned_cookie = valid.clone();
    unaligned_cookie[16] = 4;
    assert!(host_items(view(&unaligned_cookie)).is_err());

    let mut bad_record_value = valid.clone();
    *bad_record_value.last_mut().unwrap() = 1;
    assert!(host_items(view(&bad_record_value)).is_err());

    let trailing = [valid, vec![0]].concat();
    assert!(host_items(view(&trailing)).is_err());
}

// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::default_trait_access)]

use crate::test_support::decode_prt;
use crate::test_support::test_prt::append_rmfastload_table;
use crate::test_support::test_prt::prt_with_named_payloads;
use crate::test_support::test_prt::single_part_prt;
use crate::test_support::test_prt::without_footer;
use crate::test_support::test_streams::external_reference_stream_with_strings;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::report::loss::LossKind;

use cadmpeg_core::decode::InspectOptions;

use crate::container;
use crate::container::{Container, ContainerLayout, DirEntry, Region};
use crate::loss::NxLossCode;
use crate::NxCodec;

#[test]
fn container_bounded_entry_tail_stops_at_the_next_stream() {
    let payload = [1, 2, 3, 4, 5, 6];
    let container = Container {
        data: payload.as_slice().into(),
        layout: ContainerLayout::LegacyCfb {
            version: 0,
            deviations: Vec::new(),
        },
        entries: vec![
            DirEntry {
                name: "/Root/first".into(),
                region: Region::Header,
                body: crate::container::DirEntryBody::File { offset: 0, len: 3 },
            },
            DirEntry {
                name: "/Root/second".into(),
                region: Region::Header,
                body: crate::container::DirEntryBody::File { offset: 3, len: 3 },
            },
        ],
        fastload_table: None,
        indexed_section_layouts: std::sync::OnceLock::new(),
        om_section_cache: std::sync::OnceLock::new(),
    };
    assert_eq!(container.bounded_entry_bytes(1, 2), Some(&payload[1..3]));
    assert_eq!(container.bounded_entry_bytes(1, 3), None);
    assert_eq!(container.bounded_entry_bytes(3, 3), Some(&payload[3..6]));
    assert_eq!(container.bounded_entry_tail(1), Some(&payload[1..3]));
    assert_eq!(container.bounded_entry_tail(4), Some(&payload[4..6]));
    assert_eq!(container.bounded_entry_tail(6), None);
}

#[test]
fn container_rejects_footer_offset_beyond_the_file_image() {
    let mut bytes = single_part_prt();
    let beyond = cadmpeg_core::decode::u64_from_index(bytes.len() + 1);
    bytes[0x11..0x19].copy_from_slice(&beyond.to_le_bytes());
    let error = container::scan_bytes(bytes).expect_err("required invariant");
    assert_eq!(
        error.to_string(),
        "malformed container: FOOTER offset exceeds the file image"
    );
}

/// The stated part offset, and the span of the entry that holds the part.
fn part_offset_and_entry(bytes: &[u8]) -> (u64, Option<(u64, u64)>) {
    let container = container::scan_bytes(bytes).unwrap();
    let ContainerLayout::Modern { part_offset, .. } = container.layout else {
        panic!("SPLMSSTR input must have modern layout facts");
    };
    let entry = container
        .entries
        .iter()
        .find(|entry| entry.name == "/Root/UG_PART/UG_PART")
        .and_then(DirEntry::file_span);
    (part_offset, entry)
}

#[test]
fn container_reads_the_stated_offset_of_the_part_content() {
    let file = prt_with_named_payloads(&[
        ("/Root/part/other", vec![1; 7]),
        ("/Root/UG_PART/UG_PART", vec![2; 5]),
    ]);
    let (part_offset, entry) = part_offset_and_entry(&file);
    assert_eq!(entry, Some((part_offset, 5)));
}

fn losses(bytes: &[u8]) -> Vec<LossKind> {
    container::scan_bytes(bytes)
        .unwrap()
        .deviation_losses()
        .into_iter()
        .map(|loss| loss.code)
        .collect()
}

/// The stated and the computed checksum of the HEADER and the FOOTER directory.
fn checksums(bytes: &[u8]) -> [Option<(u32, u32)>; 2] {
    let ContainerLayout::Modern {
        header_checksum,
        footer,
        ..
    } = container::scan_bytes(bytes).unwrap().layout
    else {
        panic!("SPLMSSTR input must have modern layout facts");
    };
    [header_checksum, footer.map(|footer| footer.checksum)]
        .map(|checksum| checksum.map(|checksum| (checksum.stated, checksum.computed)))
}

/// A part with a record of one word and a checksum after its HEADER directory.
fn part_with_header_record() -> Vec<u8> {
    const RECORD: [u8; 8] = [0x01, 0x00, 0x07, 0x00, 0xc0, 0xde, 0xc0, 0xde];
    let mut bytes = single_part_prt();
    let (entry, _) = part_offset_and_entry(&bytes)
        .1
        .expect("the part has an entry");
    let at = usize::try_from(entry).unwrap();
    for word in [0x09, 0x11, at - 16] {
        let moved = u64::from_le_bytes(bytes[word..word + 8].try_into().unwrap()) + 8;
        bytes[word..word + 8].copy_from_slice(&moved.to_le_bytes());
    }
    bytes.splice(at..at, RECORD);
    let (_, computed) = checksums(&bytes)[0].expect("the record leaves room for a checksum");
    bytes[at + 4..at + 8].copy_from_slice(&computed.to_le_bytes());
    bytes
}

#[test]
fn corpus_parts_state_the_checksums_of_their_directories() {
    for (bytes, header, footer) in [
        (
            &include_bytes!("../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt")[..],
            0x72b9_dde7,
            0xd137_e616,
        ),
        (
            &include_bytes!("../../../../corpus/nist-pmi/nx/NIST mtc crada assembly.prt")[..],
            0x955f_e7d1,
            0xe7b9_2fff,
        ),
    ] {
        assert_eq!(
            checksums(bytes),
            [Some((header, header)), Some((footer, footer))]
        );
        assert_eq!(losses(bytes), []);
    }
}

#[test]
fn a_directory_that_differs_from_its_checksum_is_reported() {
    let part = part_with_header_record();
    assert_eq!(losses(&part), []);
    let record = usize::try_from(part_offset_and_entry(&part).0).unwrap() - 8;
    // A word of the HEADER record, the HEADER checksum, the FOOTER checksum.
    for at in [record + 2, record + 4, part.len() - 1] {
        let mut damaged = part.clone();
        damaged[at] ^= 1;
        assert_eq!(
            losses(&damaged),
            [NxLossCode::ContainerNoncanonical.kind()],
            "byte {at}"
        );
    }
}

#[test]
fn a_header_directory_that_the_content_follows_has_no_checksum() {
    let [header, footer] = checksums(&single_part_prt());
    assert_eq!(header, None);
    assert!(footer.is_some_and(|(stated, computed)| stated == computed));
    assert_eq!(checksums(&without_footer(single_part_prt())), [None, None]);
}

#[test]
fn a_part_offset_that_differs_from_the_directory_entry_is_reported() {
    let mut bytes = single_part_prt();
    assert_eq!(losses(&bytes), []);
    let (entry, _) = part_offset_and_entry(&bytes)
        .1
        .expect("the part has an entry");
    bytes[0x09..0x11].copy_from_slice(&(entry + 1).to_le_bytes());
    assert_eq!(losses(&bytes), [NxLossCode::ContainerNoncanonical.kind()]);
    assert_eq!(
        part_offset_and_entry(&bytes).1.map(|(offset, _)| offset),
        Some(entry)
    );
}

#[test]
fn corpus_parts_state_the_offset_of_their_part_content() {
    for (bytes, expected) in [
        (
            &include_bytes!("../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt")[..],
            (72_364, 932_412),
        ),
        (
            &include_bytes!("../../../../corpus/nist-pmi/nx/NIST mtc crada assembly.prt")[..],
            (20_463, 510_989),
        ),
    ] {
        assert_eq!(part_offset_and_entry(bytes), (expected.0, Some(expected)));
    }
}

#[test]
fn container_rejects_a_footer_offset_whose_high_bytes_are_set() {
    let mut bytes = single_part_prt();
    bytes[0x18] = 1;
    let error = container::scan_bytes(bytes).expect_err("the offset is a 64-bit word");
    assert!(matches!(error, cadmpeg_core::CodecError::Malformed(_)));
}

#[test]
fn container_reads_the_header_directory_alone_without_a_footer_region() {
    let footed = container::scan_bytes(single_part_prt()).unwrap();
    let footerless = container::scan_bytes(without_footer(single_part_prt())).unwrap();
    let ContainerLayout::Modern { footer, .. } = footerless.layout else {
        panic!("SPLMSSTR input must have modern layout facts");
    };
    assert_eq!(footer, None);
    assert_eq!(footerless.entry_count(Region::Footer), 0);
    let span = |c: &Container<'_>| {
        c.entries
            .iter()
            .find(|e| e.name == "/Root/UG_PART/UG_PART")
            .and_then(DirEntry::file_span)
    };
    assert!(span(&footerless).is_some());
    assert_eq!(span(&footerless), span(&footed));
}

#[test]
fn container_reads_rmfastload_table_from_product_boundary_without_range_floor() {
    let mut payload = b"UGS::Solid::Topol".to_vec();
    append_rmfastload_table(&mut payload, [0, u32::MAX, 7]);
    let file = prt_with_named_payloads(&[("/Root/FastLoad/RMFastLoad", payload)]);
    let container = container::scan_bytes(file).unwrap();
    let (_, table) = container
        .rmfastload_object_id_table()
        .expect("product-bounded RMFastLoad table");
    assert_eq!(table.object_ids.as_slice().len(), 3);
    assert_eq!(table.object_ids.as_slice().to_vec(), [0, u32::MAX, 7]);
}

#[test]
fn fuzz_oom_splmsstr_header_is_rejected_without_count_allocation() {
    let bytes: &[u8] = &[
        0x53, 0x50, 0x4c, 0x4d, 0x53, 0x53, 0x54, 0x52, 0x26, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff,
        0xff, 0xff, 0x0a, 0x00, 0x06, 0x00, 0xff, 0xff, 0x90, 0xff, 0x48, 0x45, 0x41, 0x44, 0x45,
        0x52, 0x20, 0x00, 0x00, 0x6f, 0x2f, 0xf9, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x04, 0x00, 0x04,
    ];
    assert!(container::scan_bytes(bytes.to_vec()).is_err());
    let _ = cadmpeg_test_support::detection::confidence(&NxCodec, bytes);
    let _probe = NxCodec.inspect(&mut Cursor::new(bytes), &InspectOptions::default());
    let _probe = NxCodec.decode(&mut Cursor::new(bytes), &DecodeOptions::default());
}

#[test]
fn container_bounds_rmfastload_table_at_its_first_product_record() {
    let mut payload = b"UGS::Solid::Topol".to_vec();
    append_rmfastload_table(&mut payload, [1, 2, 3]);
    append_rmfastload_table(&mut payload, [4, 5]);
    let file = prt_with_named_payloads(&[("/Root/FastLoad/RMFastLoad", payload)]);
    let container = container::scan_bytes(file).unwrap();
    let (_, table) = container
        .rmfastload_object_id_table()
        .expect("first product-bounded table");
    assert_eq!(table.object_ids.as_slice().to_vec(), [1, 2, 3]);
}

#[test]
fn overlapping_extref_candidates_resolve_in_one_pass() {
    let mut bytes = vec![b'A'; 65_543];
    let mut last_marker = 0;
    for marker in (8..bytes.len() - 8).step_by(8) {
        bytes[marker] = 1;
        bytes[marker + 1..marker + 5].copy_from_slice(&1_u32.to_le_bytes());
        let length = u16::try_from(bytes.len() - marker - 7).unwrap();
        bytes[marker + 5..marker + 7].copy_from_slice(&length.to_le_bytes());
        last_marker = marker;
    }
    assert_eq!(
        super::locate_extref_string_table(&bytes),
        Some((last_marker, 1, last_marker + 5))
    );
    *bytes.last_mut().unwrap() = 0;
    assert_eq!(super::locate_extref_string_table(&bytes), None);

    let file = prt_with_named_payloads(&[("/Root/ExternalReferences", bytes)]);
    let result = decode_prt(file);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::NxLossCode::SourceScanBounded.kind()));
}

fn per_marker_extref_string_table(payload: &[u8]) -> Option<(usize, usize, usize)> {
    use cadmpeg_core::decode::{bounded_len, View};

    let last_marker = payload.len().checked_sub(4)?;
    for marker in (0..last_marker).rev() {
        if payload[marker] != 1 {
            continue;
        }
        let Some(count) = View::u32_le_at(payload, marker + 1) else {
            continue;
        };
        let start = marker + 5;
        let Some(count) = bounded_len(u64::from(count), 2, payload.len() - start) else {
            continue;
        };
        let mut pos = start;
        let valid = (0..count).all(|_| {
            let end = (|| {
                let length = usize::from(View::u16_le_at(payload, pos)?);
                let end = (pos + 2).checked_add(length)?;
                let value = std::str::from_utf8(payload.get(pos + 2..end)?).ok()?;
                (!value.chars().any(char::is_control)).then_some(end)
            })();
            end.map(|end| pos = end).is_some()
        });
        if valid && pos == payload.len() {
            return Some((marker, count, start));
        }
    }
    None
}

#[test]
fn extref_string_table_search_matches_the_per_marker_walk() {
    let valid: [&[u8]; 6] = [
        b"",
        b"A",
        b"child.prt",
        b"\xc2\xb5",
        b"\xe2\x82\xac",
        b"\xf0\x9f\x98\x80",
    ];
    let invalid: [&[u8]; 9] = [
        b"\x00",
        b"\x01",
        b"\x1f",
        b"\x7f",
        b"\xc2\x85",
        b"\xff",
        b"\x80",
        b"\xed\xa0\x80",
        b"\xc0\x80",
    ];
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = move |bound: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % u64::try_from(bound).unwrap()).unwrap()
    };
    let piece = move |next: &mut dyn FnMut(usize) -> usize| {
        if next(4) == 0 {
            invalid[next(invalid.len())]
        } else {
            valid[next(valid.len())]
        }
    };
    let table = |payload: &mut Vec<u8>, next: &mut dyn FnMut(usize) -> usize, long: bool| {
        let entries = next(4);
        payload.push(1);
        let declared = entries + usize::from(next(6) == 0);
        payload.extend_from_slice(&u32::try_from(declared).unwrap().to_le_bytes());
        for _ in 0..entries {
            let mut text = Vec::new();
            for _ in 0..next(4) {
                text.extend_from_slice(piece(next));
            }
            if long {
                text.resize(text.len() + 60_000 + next(5_000), b'A');
            }
            payload.extend_from_slice(&u16::try_from(text.len()).unwrap().to_le_bytes());
            payload.extend_from_slice(&text);
        }
    };

    let mut payloads = Vec::new();
    for case in 0..2_000 {
        let long = case % 250 == 0;
        let mut payload = Vec::new();
        if long {
            payload.resize(70_000, b'A');
        }
        for _ in 0..next(3) {
            for _ in 0..next(6) {
                payload.extend_from_slice(piece(&mut next));
            }
            table(&mut payload, &mut next, long);
        }
        if next(4) == 0 {
            payload.extend_from_slice(piece(&mut next));
        }
        payloads.push(payload);
    }
    let mut found = 0;
    for payload in &payloads {
        let expected = per_marker_extref_string_table(payload);
        found += usize::from(expected.is_some());
        assert_eq!(super::locate_extref_string_table(payload), expected);
    }
    assert!(found > 200 && found < payloads.len() - 200);
    assert!(payloads
        .iter()
        .any(|payload| payload.len() > super::EXTREF_ENTRY_REACH
            && per_marker_extref_string_table(payload).is_some()));
}

#[test]
fn container_rejects_truncated_and_out_of_bounds_file_payloads() {
    // Footerless SPLMSSTR truncated partway through a file entry payload.
    let mut footerless = without_footer(prt_with_named_payloads(&[
        (
            "/Root/UG_PART/UG_PART",
            crate::test_support::test_bytes::zlib_compress(
                &crate::test_support::test_streams::partition_stream(),
            ),
        ),
        ("/Root/vendor/private", vec![1, 2, 3, 4, 5, 6, 7, 8]),
    ]));
    footerless.truncate(footerless.len() - 3);
    assert!(
        container::scan_bytes(footerless).is_err(),
        "truncated payload in footerless SPLMSSTR must not become a Directory silently"
    );

    // Footed SPLMSSTR whose directory entry extends beyond data.len().
    let mut footed = single_part_prt();
    let entry_name = b"/Root/UG_PART/UG_PART";
    let pos = footed
        .windows(entry_name.len())
        .position(|w| w == entry_name)
        .unwrap()
        + entry_name.len();
    let huge_len = cadmpeg_core::decode::u64_from_index(footed.len() + 100);
    footed[pos + 8..pos + 16].copy_from_slice(&huge_len.to_le_bytes());
    assert!(
        container::scan_bytes(footed).is_err(),
        "out-of-bounds payload in footed SPLMSSTR must not become a Directory silently"
    );
}

#[test]
fn container_ignores_non_canonical_external_references_entries() {
    let file = prt_with_named_payloads(&[("/Root/UG_PART/ExternalReferencesBackup", vec![1u8])]);
    let container = container::scan_bytes(file.as_slice()).unwrap();
    assert!(!container.has_external_references());
    assert!(container.external_reference_payloads().is_empty());

    let result = decode_prt(file);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::NxLossCode::AssemblyComponentsExternal.kind()));
}

#[test]
fn external_references_name_another_part_by_a_child_slot_or_a_later_part_name() {
    let own = external_reference_stream_with_strings(&["own.prt", "code", "dir", "load"]);
    let mut child_slot = own.clone();
    // Slot zero of the record at offset 51 follows its count and marker.
    child_slot[58] = 1;
    let changed = |offset: usize, value: u8| {
        let mut payload = own.clone();
        payload[offset] = value;
        payload
    };
    // The record at offset 51 does not start as a handle set, or states an
    // entry that it does not hold.
    let unreadable_record = changed(52, 1);
    let missing_entry = changed(56, 3);
    // The record region starts with another byte than zero.
    let unreadable_directory = changed(24, 1);
    let later_name =
        external_reference_stream_with_strings(&["own.prt", "code", "dir", "Child.PRT"]);
    let other_own_name = external_reference_stream_with_strings(&["item-7", "code", "dir", "load"]);
    for (payloads, names_another) in [
        (vec![own.clone()], Some(false)),
        (vec![child_slot], Some(true)),
        (vec![own.clone(), later_name], Some(true)),
        (vec![own.clone(), other_own_name], None),
        (vec![unreadable_record], None),
        (vec![missing_entry], None),
        (vec![unreadable_directory], None),
        (vec![own.clone(), b"no string table".to_vec()], None),
        (vec![], None),
    ] {
        let entries: Vec<_> = [
            "/Root/UG_PART/ExternalReferences",
            "/Root/FastLoad/ExternalReferences",
        ]
        .into_iter()
        .zip(payloads)
        .collect();
        let container = container::scan_bytes(prt_with_named_payloads(&entries)).unwrap();
        assert_eq!(container.names_another_part(), names_another);
    }
}

#[test]
fn corpus_parts_state_whether_they_name_another_part() {
    for (bytes, names_another, entries) in [
        (
            &include_bytes!("../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt")[..],
            false,
            6,
        ),
        (
            &include_bytes!("../../../../corpus/nist-pmi/nx/NIST mtc crada assembly.prt")[..],
            true,
            49,
        ),
    ] {
        let container = container::scan_bytes(bytes).unwrap();
        assert_eq!(container.names_another_part(), Some(names_another));
        assert_eq!(container.external_reference_records().len(), entries);
    }
}

#[test]
fn an_extref_entry_states_its_handles_in_the_shortest_token() {
    let record = |stated: &[u8], handles: usize, closing: &[u8]| {
        let mut bytes = vec![1, 0, 0, 0, 0, 2, 1];
        bytes.extend_from_slice(&[0; 16]);
        bytes.push(1);
        bytes.extend_from_slice(stated);
        bytes.extend([0xe0, 0, 0, 0, 7].repeat(handles));
        bytes.extend_from_slice(closing);
        bytes
    };
    for (stated, handles, closing, complete) in [
        (&[0x01][..], 0, &[0x01][..], true),
        (&[0x7f], 126, &[0x7f], true),
        (&[0x80, 0x7f], 127, &[0x80, 0x7f], true),
        (&[0x81, 0x2c], 300, &[0x81, 0x2c], true),
        (&[0x8f, 0xff], 4095, &[0x8f, 0xff], true),
        // A count beyond the two-byte form.
        (&[0x90, 0x10, 0x00], 4096, &[0x90, 0x10, 0x00], false),
        // One byte holds this count.
        (&[0x80, 0x7e], 126, &[0x80, 0x7e], false),
        (&[0x80, 0x7f], 127, &[0x80, 0x80], false),
        (&[0x01], 0, &[0x02], false),
    ] {
        let bytes = record(stated, handles, closing);
        let parsed = super::extref_entries::parse_record(&bytes).expect("a handle-set record");
        assert_eq!(parsed.complete, complete, "{stated:02x?}");
        let read = parsed.entries.first().map(|entry| entry.handle_bytes.len());
        assert_eq!(read, complete.then_some(handles * 5));
    }
}

#[test]
fn an_extref_entry_without_handles_does_not_end_its_record() {
    let mut record = vec![1, 0, 0, 0, 0, 4];
    for (name, handles) in [(1, 1), (2, 0), (3, 2)] {
        record.extend([1, name, 0, 0, 0]);
        record.extend([0; 12]);
        let count = u8::try_from(handles + 1).unwrap();
        record.extend([1, count]);
        record.extend([0xe0, 0, 0, 0, 7].repeat(handles));
        record.push(count);
    }
    let names = super::extref_entries::record_entries(&record)
        .expect("a complete record")
        .iter()
        .map(|slots| slots[0])
        .collect::<Vec<_>>();
    assert_eq!(names, [1, 2, 3]);
}

#[test]
fn a_reference_without_handles_is_noted_and_hides_no_later_one() {
    use crate::test_support::test_sections::external_references;

    const HANDLE: [u8; 8] = [1, 2, 0xe0, 0, 0, 0, 9, 2];
    let complete = external_references(6, &[1, 2], &["own.prt", "first.prt", "second.prt"]);
    let mut without = complete.clone();
    let at = cadmpeg_core::bytes::find(&without, &HANDLE).unwrap();
    without.splice(at..at + HANDLE.len(), [1, 1, 1]);
    for (stream, entries_without) in [(complete, 0), (without, 1)] {
        let file = prt_with_named_payloads(&[
            ("/Root/UG_PART/UG_PART", vec![0; 16]),
            ("/Root/UG_PART/ExternalReferences", stream),
        ]);
        let container = container::scan_bytes(&file).unwrap();
        let name = |section| container.linked_part(6, section);
        assert_eq!(name(1).as_deref(), Some("first.prt"));
        assert_eq!(name(2).as_deref(), Some("second.prt"));
        let records = container.external_reference_records();
        assert_eq!(records.len(), 2);
        let empty = records
            .iter()
            .filter(|(_, entry)| entry.handles.serialized().is_empty());
        assert_eq!(empty.count(), entries_without);

        let result = decode_prt(file.clone());
        let noted = |note: &String| note.contains("1 of 2 entries have no persistent handle");
        assert_eq!(
            result
                .report()
                .notes
                .iter()
                .filter(|note| noted(note))
                .count(),
            entries_without
        );
    }
}

#[test]
fn an_extref_record_keeps_its_readable_entries_before_bytes_of_another_form() {
    let stream = crate::test_support::test_streams::external_reference_stream();
    // Record 6 has bytes 51..97: a marker, the count, one entry and the closing marker.
    let first = super::parse_extref_records(&stream).remove(0);
    let read = |change: &dyn Fn(&mut Vec<u8>)| {
        let mut record = stream[51..97].to_vec();
        change(&mut record);
        let parsed = super::extref_entries::parse_record(&record).expect("a handle-set record");
        let entries = super::extref_entries::record_entries(&record);
        let tails = parsed
            .entries
            .iter()
            .map(|entry| (entry.entry_offset, entry.id_slots, entry.tail_byte_len))
            .collect::<Vec<_>>();
        (parsed.declared_count, tails, entries)
    };
    let tail = first.tail_byte_len;
    assert_eq!(
        read(&|_| {}),
        (
            2,
            vec![(0, first.id_slots, tail)],
            Some(vec![first.id_slots])
        )
    );
    // The five-byte tail token `ff`, whose value can hold the entry marker.
    assert_eq!(
        read(&|record| {
            record.splice(45..45, [0xff, 0xd3, 0x01, 0x43, 0xf8]);
        }),
        (
            2,
            vec![(0, first.id_slots, tail + 5)],
            Some(vec![first.id_slots])
        )
    );
    // A count that names another number of entries.
    for count in [0_u16, 1, 3] {
        assert_eq!(
            read(&|record| record[4..6].copy_from_slice(&count.to_be_bytes())),
            (count, vec![(0, first.id_slots, tail + 1)], None)
        );
    }
    // A tail byte that starts no token.
    assert_eq!(
        read(&|record| record.extend([0x05, 0x80, 0x01])),
        (2, vec![(0, first.id_slots, tail + 4)], None)
    );
}

#[test]
fn extref_record_parses_all_entries_when_declared_count_exceeds_two() {
    let mut p = crate::test_support::test_streams::external_reference_stream();
    // Build a second entry right after record 6's first entry (bytes 57..96).
    let entry_1 = p[57..96].to_vec();
    let mut entry_2 = entry_1.clone();
    // Change entry 2's four id_slots to [1, 2, 3, 0].
    for (slot_idx, slot) in [1_u32, 2, 3, 0].into_iter().enumerate() {
        let start = 1 + slot_idx * 4;
        entry_2[start..start + 4].copy_from_slice(&slot.to_le_bytes());
    }
    // Insert entry_2 before the closing marker byte at index 96 and bump declared_count 2 -> 3.
    p[55..57].copy_from_slice(&3_u16.to_be_bytes());
    p.splice(96..96, entry_2);
    let records = super::parse_extref_records(&p);
    assert_eq!(
        records.len(),
        2,
        "must parse both entries of declared_count=3"
    );
    assert_eq!(records[0].entry_ordinal, 0);
    assert_eq!(records[0].id_slots, [4, 1, 2, 3]);
    assert_eq!(records[0].offset, 51);
    assert_eq!(records[1].entry_ordinal, 1);
    assert_eq!(records[1].id_slots, [1, 2, 3, 0]);
    assert_eq!(records[1].offset, 90);
}

#[test]
fn a_directory_path_holds_the_stream_names_of_an_embedded_ole_document() {
    let names = [
        "/Root/UG_PART/UG_PART",
        "/Root/Spreadsheets/SHEET/\u{1}Ole",
        "/Root/Spreadsheets/SHEET/\u{1}CompObj",
        "/Root/Spreadsheets/SHEET/Workbook",
        "/Root/Spreadsheets/SHEET/\u{5}SummaryInformation",
    ];
    let bytes = prt_with_named_payloads(&names.map(|name| (name, name.as_bytes().to_vec())));
    let container = container::scan_bytes(bytes.clone()).expect("every path is admitted");
    assert_eq!(
        container
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        names
    );
    for entry in &container.entries {
        let (offset, size) = entry.file_span().expect("every entry names a file");
        assert_eq!(
            container.bounded_entry_bytes(offset, size),
            Some(entry.name.as_bytes())
        );
    }

    let summary = NxCodec
        .inspect(&mut Cursor::new(bytes), &InspectOptions::default())
        .expect("the part is inspected");
    assert!(summary
        .entries
        .iter()
        .any(|entry| entry.name == "/Root/Spreadsheets/SHEET/\u{5}SummaryInformation"));
}

#[test]
fn a_directory_path_holds_no_byte_outside_ascii_text() {
    for byte in [0x00, 0x7f, 0x80, 0xff] {
        let mut bytes = prt_with_named_payloads(&[("/Root/part/stream", vec![1])]);
        let at = bytes
            .windows(6)
            .position(|window| window == b"stream")
            .expect("the path is written");
        bytes[at] = byte;
        assert!(
            matches!(
                container::scan_bytes(bytes),
                Err(cadmpeg_core::CodecError::Malformed(_))
            ),
            "byte {byte:02x}"
        );
    }
}

// SPDX-License-Identifier: Apache-2.0
use super::super::*;
use crate::wire::records::{consolidated_records_in_sources, parse_consolidated_record};

pub(super) fn group(reference: u8) -> Vec<u8> {
    let mut payload = vec![0x81, reference, 5, 1];
    for value in [-1.0_f32, 1.0, -1.0, 1.0, -1.0, 1.0] {
        payload.extend(value.to_le_bytes());
    }
    payload.push(3);
    let mut bytes = vec![
        0xb2,
        0x13,
        0x5b,
        u8::try_from(payload.len()).expect("short root"),
        5,
    ];
    bytes.extend(payload);
    bytes
}
fn run(data: &[u8], sources: &[Vec<SourceExtent>], end: usize) -> Sheets {
    let records = consolidated_records_in_sources(data, sources).expect("records");
    let selection = crate::container::body_selection::BodySelection {
        source: 0,
        allocation_ends: vec![end],
    };
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        data,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::desktop(),
    )
    .expect("context");
    patches(
        &ctx,
        &CadIr::empty(),
        &Stream {
            data,
            sources,
            records: &records,
            selection: Some(&selection),
        },
        &BTreeMap::new(),
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .expect("sheet membership")
}
#[test]
fn backward_sheet_roster_accepts_compact_family() {
    let mut bytes = vec![0xb2, 3, 0x5f, 0, 5];
    bytes.extend([0xb2, 3, 0x61, 5, 5, 0x81, 5, 0, 0x13, 3]);
    let start = bytes.len();
    bytes.extend(group(5));
    let allocations = Allocations::read(&bytes, 0, Some(bytes.len()));
    let root = parse_consolidated_record(&bytes, start, bytes.len()).expect("root");
    assert_eq!(
        allocations.backward_faces(&bytes, &root),
        Some(vec![(1, 0, true)])
    );
}
#[test]
fn governing_group_names_the_last_slot_of_a_distant_sheet() {
    let first = 0;
    let mut data = vec![0xb2, 3, 0x5f, 0, 5];
    data.extend(group(0x0b));
    let second = data.len();
    data.extend([0xb2, 3, 0x5f, 0, 5]);
    let shell = data.len();
    data.extend([0xb2, 3, 0x61, 6, 9, 0x82, 9, 0x11, 0, 0x13, 3]);
    let sources = vec![vec![
        SourceExtent::within(&data, 0, data.len()).expect("source")
    ]];
    let sheets = run(&data, &sources, 2);
    assert_eq!(sheets.selected_face_count, 2);
    for (face, forward) in [(second, false), (first, true)] {
        assert_eq!(
            sheets.members.get(&(0, face)),
            Some(&vec![Member {
                body: (0, shell),
                forward
            }])
        );
    }
}
#[test]
fn governing_sheet_root_accepts_four_byte_allocation_header() {
    let ordinary = group(3);
    let mut data = vec![0xb2, 3, 0x25, 0, 5];
    data.extend([0xb5, 0x13, 0x5b, ordinary[3], 0x0c, 0, 0, 1]);
    data.extend_from_slice(&ordinary[5..]);
    let shell = data.len();
    data.extend([0xb2, 3, 0x61, 5, 5, 0x81, 3, 0, 0x13, 3]);
    let face = data.len();
    data.extend([0xb2, 3, 0x5f, 0, 5]);
    let sources = vec![vec![
        SourceExtent::within(&data, 0, data.len()).expect("source")
    ]];
    let records = consolidated_records_in_sources(&data, &sources).expect("records");
    assert!(!records.iter().any(|frame| frame.class() == 0x5b));
    let sheets = run(&data, &sources, 65_537);
    assert_eq!(
        sheets.members.get(&(0, face)),
        Some(&vec![Member {
            body: (0, shell),
            forward: false
        }])
    );
    assert!(sheets.roots[&(0, shell)].contains(&5));
}
#[test]
fn governing_sheet_root_survives_extent_split_with_physical_identity() {
    let mut logical = vec![0xb2, 3, 0x25, 0, 5];
    logical.extend(group(3));
    let shell = logical.len();
    logical.extend([0xb2, 3, 0x61, 5, 5, 0x81, 3, 0, 0x13, 3]);
    let face = logical.len();
    logical.extend([0xb2, 3, 0x5f, 0, 5]);
    for split in [3, 5, 6, 9, 17, 30] {
        let gap = [0xff; 11];
        let mut data = logical[..split].to_vec();
        data.extend(gap);
        data.extend_from_slice(&logical[split..]);
        let sources = vec![vec![
            SourceExtent::within(&data, 0, split).expect("first extent"),
            SourceExtent::within(&data, split + gap.len(), data.len()).expect("second extent"),
        ]];
        let sheets = run(&data, &sources, 2);
        assert_eq!(
            sheets.members.get(&(0, face)),
            Some(&vec![Member {
                body: (0, shell + gap.len()),
                forward: false
            }])
        );
        let physical_root = 5 + if split <= 5 { gap.len() } else { 0 };
        assert!(sheets.roots[&(0, shell + gap.len())].contains(&physical_root));
    }
}
#[test]
fn governing_sheet_roots_require_complete_rosters_and_exact_allocation_ends() {
    let mut data = vec![0xb2, 3, 0x25, 0, 5];
    data.extend(group(3));
    data.extend([0xb2, 3, 0x61, 5, 5, 0x81, 3, 0, 0x13, 3]);
    data.extend([0xb2, 3, 0x5f, 0, 5]);
    let sources = vec![vec![
        SourceExtent::within(&data, 0, data.len()).expect("source")
    ]];
    let invalid_end = run(&data, &sources, 99);
    assert!(invalid_end.selection.is_none());
    data[10] = 0x82;
    assert!(run(&data, &sources, 2).members.is_empty());
}

#[test]
fn an_empty_list_hides_the_groups_of_every_allocation_window() {
    let mut data = group(3);
    data.push(0);
    let second = data.len();
    data.extend(group(3));
    let sources = vec![vec![
        SourceExtent::within(&data, 0, data.len()).expect("source")
    ]];
    let records = consolidated_records_in_sources(&data, &sources).expect("records");
    let selected = crate::test_support::with_service_context(|ctx| {
        selected_groups(
            ctx,
            &data,
            &sources,
            &records,
            &crate::container::body_selection::BodySelection {
                source: 0,
                allocation_ends: Vec::new(),
            },
        )
    })
    .expect("visible bodies")
    .expect("an empty list is a complete list");
    assert!(selected.all_hidden);
    assert_eq!(selected.groups, BTreeSet::from([0, second]));
}

#[test]
fn has_distant_sheet_root_rejects_wire_and_axis_groups_and_accepts_face_sheet() {
    let mut wire = group(0x13);
    for _ in 0..4 {
        wire.extend([0xb2, 3, 0x18, 0, 5]);
    }
    wire.extend([0xb2, 3, 0x61, 5, 5, 0x81, 3, 0, 0x13, 3]);
    wire.extend([0xb2, 3, 0x18, 0, 5]);
    let wire_records = crate::wire::records::consolidated_records(&wire);
    assert!(!has_distant_sheet_root(&wire, &wire_records));

    let mut face_sheet = vec![0xb2, 3, 0x5f, 0, 5];
    face_sheet.extend(group(0x0b));
    face_sheet.extend([0xb2, 3, 0x5f, 0, 5]);
    face_sheet.extend([0xb2, 3, 0x61, 6, 9, 0x82, 9, 0x11, 0, 0x13, 3]);
    let face_records = crate::wire::records::consolidated_records(&face_sheet);
    assert!(has_distant_sheet_root(&face_sheet, &face_records));

    let mut axis = Vec::new();
    for class in crate::families::b5::graph::AXIS_SYSTEM_CARRIERS {
        axis.extend([0xb2, 3, class, 0, 5]);
    }
    axis.extend_from_slice(&face_sheet);
    let axis_records = crate::wire::records::consolidated_records(&axis);
    assert!(has_distant_sheet_root(&axis, &axis_records));

    let mut axis_root = Vec::new();
    for class in crate::families::b5::graph::AXIS_SYSTEM_CARRIERS {
        axis_root.extend([0xb2, 3, class, 0, 5]);
    }
    axis_root.extend(group(0x07));
    axis_root.extend([0xb2, 3, 0x5f, 0, 5]);
    axis_root.extend([0xb2, 3, 0x61, 5, 5, 0x81, 5, 0, 0x13, 3]);
    let axis_root_records = crate::wire::records::consolidated_records(&axis_root);
    assert!(!has_distant_sheet_root(&axis_root, &axis_root_records));

    let mut split_chain = vec![0xb2, 3, 0x5f, 0, 5];
    split_chain.extend(group(0x0b));
    split_chain.extend([0xb2, 3, 0x5f, 0, 5]);
    split_chain.extend([0xb2, 3, 0x65, 4, 5, 0x81, 0x03, 0x05, 0x0d]);
    split_chain.extend([0xb2, 3, 0x60, 2, 5, 0x81, 0x03]);
    split_chain.extend([0xb2, 3, 0x61, 5, 5, 0x81, 0x09, 0x01, 0x11]);
    let split_records = crate::wire::records::consolidated_records(&split_chain);
    let end = split_records.len();
    let last_offset = split_records[end - 1].byte_offset();
    // Break contiguity between the 0x60 lump and 0x61 shell in distant_faces.
    let mut gapped = split_chain[..last_offset].to_vec();
    gapped.push(0xaa);
    gapped.extend_from_slice(&split_chain[last_offset..]);
    let alloc = Allocations::read(&gapped, 0, Some(gapped.len()));
    let group_record = alloc.records[1].clone();
    assert!(alloc.distant_faces(&gapped, &group_record).is_none());
}

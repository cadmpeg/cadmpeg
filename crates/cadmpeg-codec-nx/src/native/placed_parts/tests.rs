// SPDX-License-Identifier: Apache-2.0

use super::{Links, PlacedParts};
use crate::container;
use crate::native::assembly_placement::assembly_placements;
use crate::test_support::test_prt::prt_with_named_payloads;
use crate::test_support::test_sections::{
    external_reference_records, segmented_payload, SectionFixture,
};

/// A placement at the origin whose link is the row `row`.
fn placement(row: u8) -> Vec<u8> {
    let mut frame = crate::layout::assembly_placement_prefix::MAGIC_VALUE.to_vec();
    frame.extend([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]);
    frame.extend([0x3f, 0xf0, row, 0x41, 0xff]);
    frame.extend(b"\x03\x03A\0\x03\x0chost.1.0.2\0");
    frame
}

/// A section with a placement for each of `links`.
fn section(links: &[u8], rows: &[(u8, u8)]) -> Vec<u8> {
    let objects = [
        vec![vec![0x01]],
        links.iter().map(|row| placement(*row)).collect(),
    ]
    .concat();
    SectionFixture {
        classes: &["UGS::OM::RootObject", "UGS::A"],
        objects: &objects,
        rows,
        class_data: None,
        without_id: 0,
    }
    .bytes()
}

fn file(segments: &[(u32, u32, Vec<u8>)], references: Vec<u8>) -> Vec<u8> {
    prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", segmented_payload(segments)),
        ("/Root/UG_PART/ExternalReferences", references),
    ])
}

#[test]
fn a_part_is_a_name_in_a_directory() {
    let strings = [
        "asm.prt",
        "bracket.prt",
        "left",
        "right",
        "bracket.prt",
        "left",
    ];
    // The third entry states the first part again, by other strings.
    let references = external_reference_records(&[(6, &[(1, 2), (1, 3), (4, 5)])], &strings);
    let links = section(&[0, 1, 2, 3], &[(1, 6), (2, 6), (3, 6), (1, 9)]);
    let file = file(&[(6, 6, links)], references);
    let container = container::scan_bytes(&file).unwrap();
    let (placements, _) = assembly_placements(&container).unwrap();
    let parts = PlacedParts::read(&container, &placements);
    assert_eq!(parts.placed, [Some(0), Some(1), Some(0), Some(0)]);
    assert_eq!(parts.name(0), Some("bracket.prt"));
    assert_eq!(parts.name(1), Some("bracket.prt"));
    assert_eq!(parts.name(2), None);
}

#[test]
fn one_row_number_in_two_sections_leads_to_two_parts() {
    let strings = ["asm.prt", "first.prt", "second.prt"];
    let references = external_reference_records(&[(6, &[(1, 0)]), (8, &[(2, 0)])], &strings);
    let file = file(
        &[
            (6, 6, section(&[0], &[(1, 6)])),
            (8, 8, section(&[0], &[(1, 6)])),
        ],
        references,
    );
    let container = container::scan_bytes(&file).unwrap();
    let (placements, _) = assembly_placements(&container).unwrap();
    let parts = PlacedParts::read(&container, &placements);
    assert_eq!(parts.placed, [Some(0), Some(1)]);
    assert_eq!(parts.names, ["first.prt", "second.prt"]);
}

#[test]
fn many_placements_share_one_name_and_one_reading_of_the_references() {
    const PLACEMENTS: usize = 400;
    let name = format!("{}.prt", "n".repeat(60_000));
    let references = external_reference_records(&[(6, &[(1, 0)])], &["asm.prt", &name]);
    let stream = references.clone();
    let links = section(&[0; PLACEMENTS], &[(1, 6)]);
    let file = file(&[(6, 6, links)], references);
    let container = container::scan_bytes(&file).unwrap();
    let (placements, _) = assembly_placements(&container).unwrap();
    assert_eq!(placements.len(), PLACEMENTS);

    let parts = PlacedParts::read(&container, &placements);
    assert_eq!(parts.placed, [Some(0); PLACEMENTS]);
    let [shared] = parts.names.as_slice() else {
        panic!("{} names", parts.names.len());
    };
    assert_eq!(*shared, name);
    // The name is that of the file, and no copy.
    let image: &[u8] = &container.data;
    assert!(image.as_ptr_range().contains(&shared.as_ptr()));

    let mut links = Links::read(&container).unwrap();
    for placement in &placements {
        assert!(links.part_of(placement).is_some());
    }
    assert_eq!((links.rows.len(), links.parts.records_read()), (1, 1));

    // A name for each placement would need 400 times 60,000 bytes.
    let mut options = cadmpeg_ir::codec::DecodeOptions::default();
    options.policy.limits.max_retained_bytes =
        cadmpeg_core::decode::u64_from_index(20 * stream.len() + 2 * file.len());
    let result = cadmpeg_test_support::decode::full(&crate::NxCodec, &file, &options.policy)
        .expect("one copy of the name fits");
    assert_eq!(result.ir().model.occurrences.len(), PLACEMENTS);
}

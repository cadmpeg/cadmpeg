// SPDX-License-Identifier: Apache-2.0

use super::PayloadSections;
use crate::om::model_objects::ExtLink;
use crate::test_support::test_sections::{legacy_payload, segmented_payload, SectionFixture};

const CLASSES: [&str; 2] = ["UGS::OM::RootObject", "UGS::A"];
const OBJECT: &[u8] = b"an object of the section";

/// The object 9 of the section 2, and the object 30 of the section 1.
fn fixture(objects: &[Vec<u8>]) -> SectionFixture<'_> {
    SectionFixture {
        classes: &CLASSES,
        objects,
        rows: &[(2, 9), (1, 30)],
        class_data: None,
        without_id: 0,
    }
}

/// Two segments in the newer and in the legacy form, of which the second one
/// has the object and the rows.
fn payloads() -> [Vec<u8>; 2] {
    let first = [vec![0x01]];
    let second = [vec![0x01], OBJECT.to_vec()];
    let empty = SectionFixture {
        rows: &[],
        ..fixture(&first)
    };
    let filled = fixture(&second);
    [
        segmented_payload(&[(1, 1, empty.bytes()), (6, 6, filled.bytes())]),
        legacy_payload(&[
            (1, 1, empty.bytes_before_10()),
            (6, 6, filled.bytes_before_10()),
        ]),
    ]
}

fn place_of_object(payload: &[u8]) -> usize {
    cadmpeg_core::bytes::find(payload, OBJECT).unwrap()
}

#[test]
fn the_segment_table_of_each_form_leads_to_the_link_rows() {
    for payload in payloads() {
        let sections = PayloadSections::read(&payload).unwrap();
        let at = place_of_object(&payload);
        let rows = sections
            .link_rows(sections.segment_at(at).unwrap())
            .unwrap();
        assert_eq!(rows.segment, 6);
        let link = |section_kind, object_id| {
            Some(ExtLink {
                section_kind,
                object_id,
            })
        };
        assert_eq!(rows.row(0), link(2, 9));
        assert_eq!(rows.row(1), link(1, 30));
        assert_eq!(rows.row(2), None);
        assert_eq!(rows.row(u32::MAX), None);
        assert!(rows.holds(&(at..at + OBJECT.len())));
        assert!(!rows.holds(&(at..payload.len() + 1)));
        assert!(!rows.holds(&(0..at)));

        let other = sections.link_rows(0).unwrap();
        assert_eq!((other.segment, other.row(0)), (1, None));
        assert_eq!(sections.segment_at(0), None);
        assert_eq!(sections.link_rows(2), None);
    }
}

#[test]
fn a_payload_that_is_cut_or_changed_gives_no_other_rows() {
    for payload in payloads() {
        let at = place_of_object(&payload);
        let rows = |payload: &[u8]| {
            let sections = PayloadSections::read(payload)?;
            sections.link_rows(sections.segment_at(at)?)
        };
        let whole = rows(&payload).unwrap();
        for len in 0..payload.len() {
            assert!(rows(&payload[..len]).is_none_or(|read| read == whole));
        }
        // No value of a byte makes the reader fail.
        for place in 0..payload.len() {
            for value in [0x00, 0x01, 0x7f, 0x80, 0xff] {
                let mut payload = payload.clone();
                payload[place] = value;
                let _ = rows(&payload);
            }
        }
    }
}

#[test]
fn two_segments_at_one_place_give_no_rows() {
    let objects = [vec![0x01], OBJECT.to_vec()];
    let filled = fixture(&objects);
    for payload in [
        segmented_payload(&[(1, 1, Vec::new()), (6, 6, filled.bytes())]),
        legacy_payload(&[(1, 1, vec![0; 8]), (6, 6, filled.bytes_before_10())]),
    ] {
        let sections = PayloadSections::read(&payload).unwrap();
        let number = sections.segment_at(place_of_object(&payload)).unwrap();
        assert_eq!(sections.link_rows(number), None);
    }
}

#[test]
fn a_section_that_reaches_into_the_next_segment_gives_no_rows() {
    let objects = [vec![0x01], OBJECT.to_vec()];
    let section = fixture(&objects).bytes();
    let whole = segmented_payload(&[(6, 6, section.clone()), (7, 7, vec![0; 4])]);
    let mut cut = whole.clone();
    // The place of the second segment, one byte inside the first section.
    let (row, width) = (12 + 20 + 8, 8);
    let place = u64::from_le_bytes(whole[row..row + width].try_into().unwrap());
    let inside = place - 5;
    cut[row..row + width].copy_from_slice(&inside.to_le_bytes());
    for (payload, reads) in [(whole, true), (cut, false)] {
        let sections = PayloadSections::read(&payload).unwrap();
        assert_eq!(sections.link_rows(0).is_some(), reads);
    }
}

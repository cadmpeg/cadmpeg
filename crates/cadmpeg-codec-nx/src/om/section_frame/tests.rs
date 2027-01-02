// SPDX-License-Identifier: Apache-2.0

use super::FramedSection;
use crate::om::model_objects::{ExtLink, OmSectionSpan};
use crate::test_support::test_sections::SectionFixture;

const CLASSES: [&str; 3] = ["UGS::OM::RootObject", "UGS::A", "UGS::B"];
const START: u64 = 5000;

fn fixture(objects: &[Vec<u8>]) -> SectionFixture<'_> {
    SectionFixture {
        classes: &CLASSES,
        objects,
        rows: &[(1, 7), (3, 0x20)],
        class_data: Some((2, b"shared".to_vec())),
        without_id: 0,
    }
}

fn parse(bytes: &[u8]) -> Option<FramedSection<'_>> {
    FramedSection::parse(OmSectionSpan {
        file_offset: START,
        bytes,
    })
}

#[test]
fn the_header_numbers_give_the_objects_and_the_rows() {
    let objects = [b"root".to_vec(), b"first".to_vec(), b"last".to_vec()];
    let bytes = fixture(&objects).bytes();
    let section = parse(&bytes).unwrap();
    for (index, object) in objects.iter().enumerate() {
        let (read, offset) = section.object(index).unwrap();
        // The data of a class is part of no object.
        assert_eq!(read, object.as_slice());
        let at = usize::try_from(offset - START).unwrap();
        assert_eq!(&bytes[at..at + object.len()], object.as_slice());
    }
    assert_eq!(section.object(3), None);
    let row = |section_kind, object_id| {
        Some(ExtLink {
            section_kind,
            object_id,
        })
    };
    assert_eq!(section.row(0), row(1, 7));
    assert_eq!(section.row(1), row(3, 0x20));
    assert_eq!(section.row(2), None);
}

#[test]
fn a_header_that_does_not_fit_its_section_gives_no_objects() {
    let objects = [b"root".to_vec(), b"first".to_vec()];
    let bytes = SectionFixture {
        class_data: None,
        ..fixture(&objects)
    }
    .bytes();
    assert!(parse(&bytes).is_some());
    let words = 31 + 4 + "platform".len() + 4 + "file".len();
    // The lengths of the texts, the numbers of the objects, of the classes, and
    // of the rows, and the place of the rows.
    for at in [31, words, words + 12, words + 16, words + 32] {
        for value in [0, 1, 0x7fff_ffff, u32::MAX] {
            let mut bytes = bytes.clone();
            if bytes[at..at + 4] == u32::to_le_bytes(value) {
                continue;
            }
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            // Fewer rows than the section holds is no contradiction.
            let fewer_rows = at == words + 16 && value < 2;
            assert_eq!(parse(&bytes).is_some(), fewer_rows, "{at} {value}");
        }
    }
    let end_of_rows = bytes.len() - 16;
    for len in 0..end_of_rows {
        assert!(parse(&bytes[..len]).is_none(), "{len}");
    }
}

#[test]
fn a_header_before_the_version_10_has_eight_words() {
    let objects = [b"root".to_vec(), b"first".to_vec(), b"last".to_vec()];
    let older = fixture(&objects).bytes_before_10();
    let section = parse(&older).unwrap();
    for (index, object) in objects.iter().enumerate() {
        assert_eq!(section.object(index).unwrap().0, object.as_slice());
    }
    assert_eq!(section.row(1).map(|row| row.object_id), Some(0x20));
    // The same words in a frame of the version 10 name no row table.
    let mut newer = older;
    newer[19] = 10;
    assert!(parse(&newer).is_none());
}

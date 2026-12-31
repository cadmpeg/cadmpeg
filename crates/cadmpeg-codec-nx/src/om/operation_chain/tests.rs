// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the chain of operations in a feature-history section.

use super::{operation_places, operation_saves, ObjectSaves};

/// A section of `objects`, and the start of each object in it.
fn section(objects: &[Vec<u8>]) -> (Vec<u8>, Vec<usize>) {
    let mut bytes = vec![0xee; super::OBJECT_BASE + 2];
    let mut starts = Vec::new();
    for object in objects {
        starts.push(bytes.len());
        bytes.extend_from_slice(object);
    }
    starts.push(bytes.len());
    bytes.resize(bytes.len().next_multiple_of(4), 0xee);
    bytes.extend_from_slice(&[0; 4]);
    for start in &starts {
        let offset = u32::try_from(start - super::OBJECT_BASE).expect("a small section");
        bytes.extend_from_slice(&offset.to_le_bytes());
    }
    let count = u32::try_from(objects.len()).expect("few objects");
    bytes.extend_from_slice(&count.to_le_bytes());
    for id in 0..count {
        bytes.extend_from_slice(&(900 - id).to_le_bytes());
    }
    (bytes, starts)
}

/// An operation object with the two numbers `numbers` before its link.
fn numbered(numbers: &[u8], link: &[u8]) -> Vec<u8> {
    [numbers, link, &[0x00], &super::HEADER_MARKER, &[0x11; 24]].concat()
}

fn operation(link: &[u8]) -> Vec<u8> {
    numbered(&[0x05, 0x07], link)
}

#[test]
fn the_links_of_the_operations_give_their_order() {
    // Objects 0, 2, 3 and 4 are operations: 3, 0, 4, 2. Object 1 is none.
    let objects = [
        operation(&[0x44]),
        vec![0x41; 12],
        operation(&[0xff]),
        operation(&[0x80, 0x00]),
        operation(&[0x3e]),
    ];
    let (bytes, starts) = section(&objects);
    let headers = [0, 2, 3, 4].map(|index| starts[index] + 9);
    assert_eq!(
        operation_places(&bytes, &headers, &[]),
        Some(vec![Some(1), Some(3), Some(0), Some(2)])
    );
}

#[test]
fn the_link_follows_two_numbers_of_any_width() {
    for numbers in [
        &[0x05, 0x07][..],
        &[0x05, 0x80, 0xc8],
        &[0x80, 0x90, 0x80, 0xc8],
        &[0x05, 0xc0, 0x12, 0x03],
    ] {
        let objects = [numbered(numbers, &[0x41]), operation(&[0xff])];
        let (bytes, starts) = section(&objects);
        let headers = [starts[0] + 9, starts[1] + 9];
        assert_eq!(
            operation_places(&bytes, &headers, &[]),
            Some(vec![Some(0), Some(1)]),
            "{numbers:02x?}"
        );
    }
    // `00` is the number -1, which is no save.
    let objects = [numbered(&[0x05, 0x00], &[0x41]), operation(&[0xff])];
    let (bytes, starts) = section(&objects);
    assert_eq!(operation_places(&bytes, &[starts[0], starts[1]], &[]), None);
}

#[test]
fn an_operation_apart_has_no_place() {
    let objects = [operation(&[0x41]), operation(&[0xff]), operation(&[0xff])];
    let (bytes, starts) = section(&objects);
    let headers = [0, 1, 2].map(|index| starts[index] + 7);
    assert_eq!(
        operation_places(&bytes, &headers, &headers[2..]),
        Some(vec![Some(0), Some(1), None])
    );
    assert_eq!(operation_places(&bytes, &headers, &[]), None);
}

#[test]
fn links_that_make_a_ring_or_two_chains_give_no_order() {
    for links in [[0x41, 0x3f, 0xff], [0x42, 0x41, 0xff], [0x41, 0x41, 0x05]] {
        let objects = links.map(|link| operation(&[link]));
        let (bytes, starts) = section(&objects);
        let headers = [0, 1, 2].map(|index| starts[index] + 7);
        assert_eq!(
            operation_places(&bytes, &headers, &[]),
            None,
            "{links:02x?}"
        );
    }
}

#[test]
fn a_section_without_an_object_table_gives_no_order() {
    let (bytes, starts) = section(&[operation(&[0x41]), operation(&[0xff])]);
    let table = starts[2] + 4;
    assert_eq!(
        operation_places(&bytes[..table], &[starts[0] + 7], &[]),
        None
    );
}

#[test]
fn the_save_numbers_of_an_operation_are_those_of_its_own_object() {
    let objects = [
        numbered(&[0x05, 0x80, 0x7f], &[0x41]),
        numbered(&[0x7f, 0x80, 0xc8], &[0xff]),
    ];
    let (bytes, starts) = section(&objects);
    let headers = [starts[0] + 10, starts[1] + 10];
    let saves = |introduced, modified| {
        Some(ObjectSaves {
            before_header: 10,
            introduced,
            modified,
        })
    };
    assert_eq!(
        operation_saves(&bytes, &headers),
        [saves(4, 127), saves(126, 200)]
    );
    // Without an end of its own, the last object still has its save numbers.
    let (mut bytes, starts) = section(&objects);
    let table = starts[2].next_multiple_of(4) + 4;
    bytes.drain(table + 8..table + 12);
    assert_eq!(
        operation_saves(&bytes, &headers),
        [saves(4, 127), saves(126, 200)]
    );
    // Two headers in one object, and a section without a table of objects.
    assert_eq!(
        operation_saves(&bytes, &[headers[0], headers[0] + 1]),
        [None, None]
    );
    assert_eq!(operation_saves(&[0xee; 64], &headers), [None, None]);
}

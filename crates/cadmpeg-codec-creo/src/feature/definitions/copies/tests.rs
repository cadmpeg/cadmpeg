// SPDX-License-Identifier: Apache-2.0

use super::*;

const IDENTITY: &[u8] = b"\x0f\x18\xe5\x0f\x18\xe5\x0f\x18\xe5";

/// A reflection of x.
const MIRROR: &[u8] = b"\x10\x18\xe5\x0f\x18\xe5\x0f\x18\xe5";

/// The instruction that names geometry 4 as the mirror plane.
const PLANE: &[u8] = b"\xe3\x62\x18\xf6\xf6\x04\xf6\0\0\x01\0";

/// The reference to source feature 7.
const SOURCE: &[u8] = b"\xe3\xc0\xab\xcd\xe3\x07\xe1\0\0\xe1";

/// The record of `feature` with an identity row, a last row of type `kind`,
/// and `tail`.
fn record(feature: u8, kind: u8, instructions: &[u8], tail: &[u8]) -> Vec<u8> {
    [
        b"\xe3".as_slice(),
        &[feature],
        b"\xf6\x02\xe1\xe3",
        MIRROR,
        b"\xf6\0",
        instructions,
        b"\xf8\x02\xf7\x0b\xfb\xe3\xf7\x0c\x01\xf6\0",
        IDENTITY,
        b"\xf1\xf7\x0b\xe3",
        &[kind],
        b"\xf6\0",
        MIRROR,
        b"\xf2",
        tail,
    ]
    .concat()
}

fn read(payload: &[u8]) -> Vec<(u32, Option<u32>, Option<u32>, bool)> {
    copies(payload, &scalar::ScalarCache::default())
        .into_iter()
        .map(|copy| {
            (
                copy.feature_id,
                copy.source,
                copy.plane,
                copy.transform.is_some(),
            )
        })
        .collect()
}

#[test]
fn a_copy_record_names_its_source_and_its_mirror_plane() {
    for source in [
        SOURCE,
        b"\xe3\xc0\xab\xcd\xe3\xf7\x80\xfd\x07\xe1\0\0\xe1",
        b"\xe3\xc0\xab\xcd\xe3\xe0\x01feat_id\0\x07\xe0\x00ref_model_info\0\xe1",
    ] {
        for plane in [
            PLANE,
            b"\xe3\xf7\x0c\x62\x18\xf6\xf6\x04\xf6\0\0\x01\0",
            b"\xe3\x62\x18\xf6\xf6\x04\x82\x0e\0\0\x01\0",
        ] {
            assert_eq!(
                read(&record(9, 0x14, plane, source)),
                [(9, Some(7), Some(4), true)]
            );
        }
    }
    assert!(read(&record(9, 0x0c, PLANE, SOURCE)).is_empty());
}

#[test]
fn an_empty_repeated_or_cut_operand_names_nothing() {
    let null = b"\xe3\xc0\xab\xcd\xe1\xe1";
    assert_eq!(
        read(&record(9, 0x14, PLANE, null)),
        [(9, None, Some(4), true)]
    );
    assert_eq!(
        read(&record(
            9,
            0x14,
            &[PLANE, PLANE].concat(),
            &[SOURCE, SOURCE].concat()
        )),
        [(9, None, None, true)]
    );
    let cut = SOURCE.split_last_chunk::<2>().expect("a long reference").0;
    assert_eq!(read(&record(9, 0x14, b"", cut)), [(9, None, None, true)]);
}

#[test]
fn a_record_does_not_take_the_operands_of_the_next_one() {
    let payload = [
        record(9, 0x14, b"", b""),
        record(8, 0x0c, PLANE, SOURCE),
        record(6, 0x14, PLANE, SOURCE),
    ]
    .concat();
    assert_eq!(
        read(&payload),
        [(9, None, None, true), (6, Some(7), Some(4), true)]
    );
}

#[test]
fn a_second_copy_row_leaves_the_transform_unread() {
    let row = [b"\x01\xf6\0".as_slice(), IDENTITY, b"\xf1"].concat();
    let copied = [b"\x14\xf6\0".as_slice(), IDENTITY, b"\xf1"].concat();
    let bytes = record(9, 0x14, PLANE, SOURCE);
    let at = bytes
        .windows(row.len())
        .position(|window| window == row)
        .expect("first row");
    let (head, rest) = bytes.split_at(at);
    let tail = rest.get(row.len()..).expect("last row");
    assert_eq!(
        read(&[head, &copied, tail].concat()),
        [(9, Some(7), Some(4), false)]
    );
}

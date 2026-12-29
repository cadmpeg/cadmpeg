// SPDX-License-Identifier: Apache-2.0
use super::hole_places;

const FRAME: [f64; 12] = [1., 0., 0., 0., 1., 0., 0., 0., 1., 10., 20., 30.];

fn integer(bytes: &mut Vec<u8>, value: u16) {
    if value < 128 {
        bytes.push(u8::try_from(value).expect("one-byte integer"));
    } else {
        let [high, low] = value.to_be_bytes();
        bytes.extend([high | 0x80, low]);
    }
}

fn entry(key: u16, frame: [f64; 12], rows: &[(u16, f64)], count: u8) -> Vec<u8> {
    let mut bytes = Vec::new();
    integer(&mut bytes, key);
    bytes.extend([0xf6, 2, 0xe1, 0xe3]);
    for scalar in frame {
        bytes.push(0xed);
        bytes.extend(scalar.to_be_bytes());
    }
    bytes.extend([0xf6, 0, 0xf8, count, 0xf7, 4, 0xfb, 0xe3, 0xf7, 5]);
    for (ordinal, (kind, value)) in rows.iter().enumerate() {
        if ordinal > 0 {
            bytes.push(0xe3);
        }
        integer(&mut bytes, *kind);
        bytes.push(0xed);
        bytes.extend(value.to_be_bytes());
        bytes.extend([0xf6, 0xf6, 0xf6, 0xf6, 0, 0, 0, 0xe6]);
        bytes.extend([0xf8, 1, 0xf7, 6, 0xfb, 0xe3, 0xf7, 7, 0x5d, 0xe1]);
    }
    bytes.extend([0xf2, 0xf7, 8, 0xf8, 1, 0xf7, 8, 0xfb, 0xe3]);
    bytes
}

fn feat_defs(entries: &[Vec<u8>], count: u8) -> Vec<u8> {
    let mut bytes = b"#FeatDefs\n\xe0\x00feat_defs_911\0\xf2".to_vec();
    bytes.extend([0xf8, count, 0xf7, 2, 0xfb, 0xe3, 0xf7, 3]);
    for (ordinal, entry) in entries.iter().enumerate() {
        if ordinal > 0 {
            bytes.push(0xe3);
        }
        bytes.extend(entry);
    }
    bytes.extend(b"\xe0\x00feat_defs_912\0");
    bytes
}

fn one(frame: [f64; 12], rows: &[(u16, f64)]) -> Vec<u8> {
    feat_defs(
        &[entry(333, frame, rows, u8::try_from(rows.len()).unwrap())],
        1,
    )
}

fn place(bytes: &[u8]) -> ([f64; 3], [f64; 3]) {
    let places = hole_places(bytes);
    let [place] = places.as_slice() else {
        panic!("one readable entry required");
    };
    assert_eq!(place.feature_id, 333);
    (
        place.position.get().into(),
        cadmpeg_ir::math::Vector3::from(place.direction).into(),
    )
}

#[test]
fn feat_defs_plain_hole_starts_at_the_origin_along_positive_z() {
    assert_eq!(
        place(&one(FRAME, &[(5104, 4.)])),
        ([10., 20., 30.], [0., 0., 1.])
    );
    assert!(hole_places(&one(FRAME, &[(5104, 4.), (5528, 118.)])).is_empty());
    let mut bytes = one(FRAME, &[(5104, 4.)]);
    let scalar = bytes.iter().position(|byte| *byte == 0xed).unwrap();
    *bytes.get_mut(scalar).unwrap() = 0xe1;
    assert!(hole_places(&bytes).is_empty());
}

#[test]
fn feat_defs_profile_with_point_moves_from_wall_to_axis_then_to_start() {
    assert_eq!(
        place(&one(FRAME, &[(5104, 4.), (5528, 118.), (5538, 7.)])),
        ([8., 27., 30.], [0., -1., 0.])
    );
    assert!(hole_places(&one(FRAME, &[(5104, 0.), (5528, 118.), (5538, 7.)])).is_empty());
    assert!(hole_places(&one(FRAME, &[(5528, 118.), (5538, 7.)])).is_empty());
}

#[test]
fn feat_defs_profile_without_point_already_has_an_origin_on_axis() {
    assert_eq!(
        place(&one(FRAME, &[(5104, 0.), (5538, 7.)])),
        ([10., 27., 30.], [0., -1., 0.])
    );
    assert!(hole_places(&one(FRAME, &[(5538, 0.)])).is_empty());
    assert!(hole_places(&one(FRAME, &[(5538, -7.)])).is_empty());
}

#[test]
fn feat_defs_frame_axes_are_columns_not_rows() {
    let rotated = [0., 0., 1., 1., 0., 0., 0., 1., 0., 10., 20., 30.];
    assert_eq!(
        place(&one(rotated, &[(5104, 4.), (5528, 118.), (5538, 7.)])),
        ([10., 18., 37.], [0., 0., -1.])
    );
    let nonorthogonal = [1., 1., 0., 0., 0., 0., 0., 0., 1., 10., 20., 30.];
    assert!(hole_places(&one(nonorthogonal, &[(5104, 4.)])).is_empty());
}

#[test]
fn feat_defs_walks_unknown_instructions_and_requires_the_declared_count() {
    let rows = [(5536, 0.25), (5104, 4.), (6, 99.)];
    assert_eq!(place(&one(FRAME, &rows)), ([10., 20., 30.], [0., 0., 1.]));
    for count in [2, 4] {
        assert!(hole_places(&feat_defs(&[entry(333, FRAME, &rows, count)], 1)).is_empty());
    }
    let mut malformed = entry(333, FRAME, &rows, 3);
    let last = malformed.iter().rposition(|byte| *byte == 0xed).unwrap();
    *malformed.get_mut(last).unwrap() = 0xe1;
    assert!(hole_places(&feat_defs(&[malformed], 1)).is_empty());
}

#[test]
fn feat_defs_requires_unique_keys_and_exact_array_count() {
    let a = entry(333, FRAME, &[(5104, 4.)], 1);
    let b = entry(406, FRAME, &[(5104, 4.)], 1);
    assert_eq!(hole_places(&feat_defs(&[a.clone(), b.clone()], 2)).len(), 2);
    assert!(hole_places(&feat_defs(&[a.clone(), a.clone()], 2)).is_empty());
    assert!(hole_places(&feat_defs(&[a.clone(), b], 1)).is_empty());
    assert!(hole_places(&feat_defs(&[a], 2)).is_empty());
    let partial = feat_defs(
        &[
            entry(333, FRAME, &[(5104, 4.)], 2),
            entry(406, FRAME, &[(5104, 4.)], 1),
        ],
        2,
    );
    let places = hole_places(&partial);
    assert_eq!(
        places
            .iter()
            .map(|place| place.feature_id)
            .collect::<Vec<_>>(),
        vec![406]
    );
}

#[test]
fn feat_defs_repeated_placement_values_leave_the_entry_unread() {
    assert!(hole_places(&one(FRAME, &[(5538, 7.), (5538, 7.)])).is_empty());
    assert_eq!(
        place(&one(FRAME, &[(5538, 7.)])),
        ([10., 27., 30.], [0., -1., 0.])
    );
}

#[test]
fn feat_defs_frame_repeats_use_the_main_scalar_lane() {
    let mut bytes = b"#FeatDefs\n\xe0\x00feat_defs_911\0\xf4\x06\xf8\x01\xf7\x02\xfb\xe3\xf7\x03\x81\x4d\xf6\x02\xe1\xe3".to_vec();
    bytes.extend([
        0x10, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x10, 0x48, 0x64, 0, 0x2f, 0x46, 0x80, 0x18,
    ]);
    let full = entry(333, FRAME, &[(5104, 25.)], 1);
    let tail = full
        .windows(4)
        .position(|bytes| bytes == [0xf6, 0, 0xf8, 1])
        .unwrap();
    bytes.extend(full.get(tail..).unwrap());
    assert_eq!(place(&bytes), ([-160., 45., 0.], [0., 0., -1.]));
    let mut bad = bytes;
    let at = bad.iter().position(|byte| *byte == 0xe5).unwrap();
    *bad.get_mut(at).unwrap() = 0xe6;
    assert!(hole_places(&bad).is_empty());
}

#[test]
fn feat_defs_accepts_three_attributes_and_no_instructions() {
    let mut three = entry(333, FRAME, &[(5104, 4.)], 1);
    let at = three.iter().position(|byte| *byte == 0xe6).unwrap();
    *three.get_mut(at).unwrap() = 0xe5;
    assert_eq!(
        place(&feat_defs(&[three], 1)),
        ([10., 20., 30.], [0., 0., 1.])
    );
    assert_eq!(place(&one(FRAME, &[])), ([10., 20., 30.], [0., 0., 1.]));
    assert!(hole_places(&feat_defs(&[entry(333, FRAME, &[], 1)], 1)).is_empty());
}

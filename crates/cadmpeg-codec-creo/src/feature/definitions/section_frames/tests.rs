// SPDX-License-Identifier: Apache-2.0

use super::*;

const ROTATION: &[u8] = b"\x0f\x18\xe6\x10\x18\x0f\x18\xe6";

#[test]
fn named_and_nameless_section_frames_require_complete_successors() {
    for name in [b"\x07S2D0001\0".as_slice(), b"\x07NONAME\0"] {
        for close in [
            b"\xe1\xe3\xe1\xe3".as_slice(),
            b"\xe1\xe1\xe1\xe1",
            b"\xf7\x05\x01\x02\xe1\xe1\xe1\xe1",
        ] {
            let payload = [name, b"\xf7\x01", ROTATION, close].concat();
            let frames = unlabelled(&payload, 0, payload.len(), &scalar::ScalarCache::default());
            let [frame] = frames.as_slice() else {
                panic!("one owned frame")
            };
            assert_eq!(frame.owner, FeatureParameterFrameOwner::SectionLocation);
            assert_eq!(
                frame.decoded_values.expect("finite frame").get(),
                [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0]
            );
            let truncated = payload
                .get(..payload.len().checked_sub(1).expect("close"))
                .expect("prefix");
            assert!(unlabelled(
                truncated,
                0,
                truncated.len(),
                &scalar::ScalarCache::default()
            )
            .is_empty());
        }
    }
}

#[test]
fn competing_section_frames_remain_visible_to_reconciliation() {
    let payload = [
        b"\x07NONAME\0\xf7\x01".as_slice(),
        ROTATION,
        b"\xe1\xe1\xe1\xe1\xf7\x01",
        ROTATION,
        b"\xe1\xe1\xe1\xe1",
    ]
    .concat();
    assert_eq!(
        unlabelled(&payload, 0, payload.len(), &scalar::ScalarCache::default()).len(),
        2
    );
}

#[test]
fn a_section_frame_can_follow_a_compound_byte_and_then_competes_with_a_referenced_one() {
    let cache = scalar::ScalarCache::default();
    let frame = [b"\xe2".as_slice(), ROTATION, b"\xe1\xe1\xe1\xe1"].concat();
    let payload = [b"\x07NONAME\0".as_slice(), &frame].concat();
    let read = unlabelled(&payload, 0, payload.len(), &cache);
    let [only] = read.as_slice() else {
        panic!("one owned frame")
    };
    assert_eq!(only.body, ROTATION);
    assert_eq!(only.owner, FeatureParameterFrameOwner::SectionLocation);
    let truncated = payload.len().checked_sub(1).expect("close");
    assert!(unlabelled(&payload, 0, truncated, &cache).is_empty());
    let both = [
        payload.as_slice(),
        b"\xf7\x01",
        ROTATION,
        b"\xe1\xe1\xe1\xe1",
    ]
    .concat();
    assert_eq!(unlabelled(&both, 0, both.len(), &cache).len(), 2);
}

#[test]
fn a_class_reference_that_ends_in_the_compound_byte_opens_one_section_frame() {
    let payload = [
        b"\x07NONAME\0\xf7\x80\xe2".as_slice(),
        ROTATION,
        b"\xe1\xe1\xe1\xe1",
    ]
    .concat();
    let cache = scalar::ScalarCache::default();
    let read = unlabelled(&payload, 0, payload.len(), &cache);
    let [only] = read.as_slice() else {
        panic!("one owned frame")
    };
    assert_eq!(only.offset, b"\x07NONAME\0".len());
    assert_eq!(only.body, ROTATION);
}

/// `-sqrt(1/2)` and `sqrt(1/2)` as dictionary-headed direction literals.
const NEGATIVE_DIAGONAL: &[u8] = b"\xb9\xa0\x9e\x66\x7f\x3b\xcd";
const POSITIVE_DIAGONAL: &[u8] = b"\x71\xa0\x9e\x66\x7f\x3b\xcd";

#[test]
fn a_sub_unit_section_frame_is_read_only_as_a_right_handed_rotation() {
    let cache = scalar::ScalarCache::default();
    let read = |x: &[u8], z: &[u8]| {
        let body = [
            b"\x18".as_slice(),
            NEGATIVE_DIAGONAL,
            x,
            b"\x0f\x18\xe5",
            NEGATIVE_DIAGONAL,
            z,
            b"\x18\xe5",
        ]
        .concat();
        let payload = [
            b"\x07NONAME\0\xf7\x01".as_slice(),
            &body,
            b"\xe1\xe1\xe1\xe1",
        ]
        .concat();
        unlabelled(&payload, 0, payload.len(), &cache)
    };
    let frames = read(NEGATIVE_DIAGONAL, POSITIVE_DIAGONAL);
    let [frame] = frames.as_slice() else {
        panic!("one owned frame")
    };
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let expected = [
        0.0, 1.0, 0.0, -half, 0.0, -half, -half, 0.0, half, 0.0, 0.0, 0.0,
    ];
    let values = frame.decoded_values.expect("rotation").get();
    assert!(values
        .into_iter()
        .zip(expected)
        .all(|(value, expected)| (value - expected).abs() <= 1.0e-15));
    // The opposite normal is a reflection, and a unit slot breaks the row.
    assert!(read(POSITIVE_DIAGONAL, NEGATIVE_DIAGONAL).is_empty());
    assert!(read(NEGATIVE_DIAGONAL, b"\x0f").is_empty());
}

#[test]
fn two_complete_readings_of_one_section_location_must_agree() {
    let lanes = |values| FiniteVector::new(values).expect("finite frame");
    let turned = lanes([0.6, 0.8, 0.0, -0.8, 0.6, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 3.0]);
    let transposed = lanes([0.6, -0.8, 0.0, 0.8, 0.6, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 3.0]);
    let rank_two = lanes([1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
    let read = super::super::one_location_frame;
    assert_eq!(read(Some(turned), Some(turned)), Some(turned));
    assert_eq!(read(Some(transposed), Some(turned)), None);
    // A complete rotation replaces a reading that states only two axes.
    assert_eq!(read(Some(rank_two), Some(turned)), Some(turned));
    assert_eq!(read(Some(rank_two), None), Some(rank_two));
    assert_eq!(read(None, Some(turned)), Some(turned));
    assert_eq!(read(None, None), None);
}

#[test]
fn section_plane_ids_admit_only_complete_canonical_wide_images() {
    assert_eq!(plane_id(&[0xc0, 0x40, 0], 0), (Some(0x4000), 3));
    for bytes in [&[0xc0, 0x40][..], &[0xc0, 0x3f, 0xff]] {
        assert_eq!(plane_id(bytes, 0), (None, 0));
    }
}

#[test]
fn enclosing_feature_records_keep_their_placement_out_of_section_coordinates() {
    let identity = b"\x0f\x18\xe5\x0f\x18\xe5\x0f\x18\xe5";
    for group in [
        b"\xe1".as_slice(),
        b"\xe3\x01\x49\x02\xe1",
        b"\xe3\xe0\x01id\0\x01\xe0\x01type\0\x49\xe0\x01head_feat_id\0\x02\xe0\x00more_info\0\xe1",
    ] {
        for copied in [false, true] {
            let mut bytes = [
                b"\xe3\x01\xf6\x02".as_slice(),
                group,
                b"\xe3",
                identity,
                b"\xf6\0",
            ]
            .concat();
            bytes.extend_from_slice(&array_with(if copied { 0x14 } else { 0x0c }, MIRROR));
            let EnclosingFeature::Placed(placement) =
                enclosing_placement(&bytes, 0, bytes.len(), &scalar::ScalarCache::default())
            else {
                panic!("complete placement record")
            };
            let FeaturePlacement { frame, copy } = *placement;
            assert_eq!(frame.owner, FeatureParameterFrameOwner::PlacementRecord);
            assert_eq!(
                frame.decoded_values.expect("placement values").get(),
                [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]
            );
            assert_eq!(copy.is_some(), copied);
            if let Some(copy) = copy {
                assert_eq!(copy.owner, FeatureParameterFrameOwner::CopyTransform);
                assert_eq!(copy.body, MIRROR);
                assert_eq!(
                    copy.decoded_values.expect("copy values").get(),
                    [-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]
                );
            }
            let truncated = [b"\xe3\x01\xf6\x02".as_slice(), group, b"\xe3", identity].concat();
            assert_eq!(
                enclosing_placement(
                    &truncated,
                    0,
                    truncated.len(),
                    &scalar::ScalarCache::default()
                ),
                EnclosingFeature::Unplaced
            );
        }
    }
}

const IDENTITY: &[u8] = b"\x0f\x18\xe5\x0f\x18\xe5\x0f\x18\xe5";

/// A reflection of x.
const MIRROR: &[u8] = b"\x10\x18\xe5\x0f\x18\xe5\x0f\x18\xe5";

/// A positional transform array with an identity row of type `first` and then
/// a row of type `kind` that holds `body`.
fn array_of(first: u8, kind: u8, body: &[u8]) -> Vec<u8> {
    [
        b"\xf8\x02\xf7\x0b\xfb\xe3\xf7\x0c".as_slice(),
        &[first],
        b"\xf6\x00",
        IDENTITY,
        b"\xf1\xf7\x0b\xe3",
        &[kind],
        b"\xf6\x00",
        body,
        b"\xf2",
    ]
    .concat()
}

fn array_with(kind: u8, body: &[u8]) -> Vec<u8> {
    array_of(1, kind, body)
}

#[test]
fn only_a_row_of_the_transform_array_marks_a_copied_feature() {
    let cache = scalar::ScalarCache::default();
    let copied = |bytes: &[u8]| {
        matches!(
            positional_array(bytes, &cache),
            TransformArray::Copy(_) | TransformArray::Unread
        )
    };
    assert!(copied(&array_with(0x14, IDENTITY)));
    assert!(!copied(&array_with(0x0c, IDENTITY)));
    // The same bytes behind the array belong to another record.
    let behind = [array_with(0x0c, IDENTITY).as_slice(), b"\xe3\x14\xf6\x00"].concat();
    assert!(!copied(&behind));
    assert!(!copied(b"\xe3\x14\xf6\x00"));
    // A named array in front of it has a type field, but holds no transform.
    let instructions = b"\xf8\x03\xf7\x80\xef\xfb\xe3\xe0\x01type\0\x87\x3d\xe0\x02offset\0\x18";
    for (kind, expected) in [(0x0c, false), (0x14, true)] {
        let bytes = [instructions.as_slice(), &array_with(kind, IDENTITY)].concat();
        assert_eq!(copied(&bytes), expected);
    }
    assert!(!copied(instructions));
    // An array that opens but cannot be read to its end may hold a copy.
    let array = array_with(0x0c, IDENTITY);
    let last_row = [0x0c, 0xf6, 0x00].len() + IDENTITY.len() + 1;
    let cut = array.len().checked_sub(last_row).expect("array bytes");
    assert!(copied(array.get(..cut).expect("prefix")));
}

#[test]
fn a_copy_transform_is_the_one_readable_copy_row() {
    let cache = scalar::ScalarCache::default();
    let mirror = [-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
    let bytes = array_with(0x14, MIRROR);
    let TransformArray::Copy(row) = positional_array(&bytes, &cache) else {
        panic!("one copy row")
    };
    assert_eq!(row.lanes.get(), mirror);
    assert_eq!(row.body, MIRROR);
    // Two copy rows state no single transform, and a singular row states none.
    assert_eq!(
        positional_array(&array_of(0x14, 0x14, MIRROR), &cache),
        TransformArray::Unread
    );
    let singular = b"\x0f\x18\xe5\x18\x18\xe5\x0f\x18\xe5";
    assert_eq!(
        positional_array(&array_with(0x14, singular), &cache),
        TransformArray::Unread
    );
}

fn frames_of(payload: &[u8]) -> Vec<Vec<(FeatureParameterFrameKind, FeatureParameterFrameOwner)>> {
    super::super::definitions(payload)
        .expect("definitions")
        .into_iter()
        .map(|definition| {
            definition
                .parameter_frames
                .iter()
                .map(|frame| (frame.kind, frame.owner))
                .collect()
        })
        .collect()
}

#[test]
fn a_labelled_feature_does_not_inherit_the_placement_of_the_one_before_it() {
    let first = b"\xe0\x01feat_id\0\x01\xe0\x00ref_model_info\0\xe1";
    let second = b"\xe0\x01feat_id\0\x02\xe0\x00ref_model_info\0\xe1";
    let location =
        b"\xe0\x02local_sys\0\xf9\x04\x03\x0f\x18\xe5\x0f\x18\xe5\x0f\x18\xe5\xe0\x00rigid_data\0";
    let record = [
        b"\xe3\x05\xf6\x02\xe1\xe3".as_slice(),
        IDENTITY,
        b"\xf6\x00",
        &array_with(0x14, IDENTITY),
    ]
    .concat();
    let placement = (
        FeatureParameterFrameKind::Transform,
        FeatureParameterFrameOwner::PlacementRecord,
    );
    let payload = [
        b"feat_defs_917\0".as_slice(),
        &record,
        first,
        b"\xe0\x00gsec3d_ptr\0",
        second,
        location,
    ]
    .concat();
    let frames = frames_of(&payload);
    let [.., copied, own] = frames.as_slice() else {
        panic!("two labelled features")
    };
    assert!(copied.contains(&placement));
    assert!(copied.contains(&(
        FeatureParameterFrameKind::Transform,
        FeatureParameterFrameOwner::CopyTransform,
    )));
    assert_eq!(
        own.as_slice(),
        [(
            FeatureParameterFrameKind::LocalSystem,
            FeatureParameterFrameOwner::SectionLocation
        )]
    );
}

#[test]
fn an_unlabelled_copy_array_leaves_its_refusal_on_the_definition() {
    let placement = (
        FeatureParameterFrameKind::Transform,
        FeatureParameterFrameOwner::PlacementRecord,
    );
    let empty = b"\xe0\x00trf_arr\0\xe1".as_slice();
    let copy = b"\xe0\x00trf_arr\0\xf2\xf8\x01\xf7\x0b\xfb\xe3\xe0\x01type\0\x14".as_slice();
    let truncated = b"\xe0\x00trf_arr\0\xf2\xf8\x01\xf7\x0b\xfb\xe3".as_slice();
    for (arrays, refused) in [
        (vec![empty], false),
        (vec![copy], true),
        (vec![truncated], true),
        (vec![empty, copy], true),
    ] {
        let payload = [b"feat_defs_917\0".as_slice(), &arrays.concat()].concat();
        let frames = frames_of(&payload);
        let [frames] = frames.as_slice() else {
            panic!("one definition")
        };
        assert_eq!(frames.contains(&placement), refused);
    }
}

#[test]
fn named_placement_array_types_exclude_copies_only_when_all_row_types_are_read() {
    let identity = b"\x0f\x18\xe5\x0f\x18\xe5\x0f\x18\xe5";
    let head = b"trf_arr\0\xf2\xf8\x02\xf7\x0b\xfb\xe3\xe0\x01type\0\x01\xe0\x01key\0\xf6\xe0\x01idx\0\x00\xe0\x02transf\0\xf9\x04\x03";
    for (kind, copied) in [(12, false), (20, true)] {
        let mut bytes = [head.as_slice(), identity, b"\xf1\xf7\x20\xe3"].concat();
        bytes.push(kind);
        assert_eq!(
            named_copy(&bytes, 0, bytes.len(), &scalar::ScalarCache::default()).is_some(),
            copied
        );
        bytes.pop();
        assert!(named_copy(&bytes, 0, bytes.len(), &scalar::ScalarCache::default()).is_some());
    }
}

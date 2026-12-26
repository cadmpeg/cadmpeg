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
            bytes.extend_from_slice(&positional_array(if copied { 0x14 } else { 0x0c }));
            let EnclosingFeature::Placed((frame, has_copy)) =
                enclosing_placement(&bytes, 0, bytes.len(), &scalar::ScalarCache::default())
            else {
                panic!("complete placement record")
            };
            assert_eq!(frame.owner, FeatureParameterFrameOwner::PlacementRecord);
            assert_eq!(frame.decoded_values, None);
            assert_eq!(has_copy, copied);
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

/// A positional transform array with a base row of type 1 and a row of `kind`.
fn positional_array(kind: u8) -> Vec<u8> {
    [
        b"\xf8\x02\xf7\x0b\xfb\xe3\xf7\x0c\x01\xf6\x00".as_slice(),
        IDENTITY,
        b"\xf1\xf7\x0b\xe3",
        &[kind],
        b"\xf6\x00",
        IDENTITY,
        b"\xf2",
    ]
    .concat()
}

#[test]
fn only_a_row_of_the_transform_array_marks_a_copied_feature() {
    let cache = scalar::ScalarCache::default();
    assert!(positional_copy(&positional_array(0x14), &cache));
    assert!(!positional_copy(&positional_array(0x0c), &cache));
    // The same bytes behind the array belong to another record.
    let behind = [positional_array(0x0c).as_slice(), b"\xe3\x14\xf6\x00"].concat();
    assert!(!positional_copy(&behind, &cache));
    assert!(!positional_copy(b"\xe3\x14\xf6\x00", &cache));
    // A named array in front of it has a type field, but holds no transform.
    let instructions = b"\xf8\x03\xf7\x80\xef\xfb\xe3\xe0\x01type\0\x87\x3d\xe0\x02offset\0\x18";
    for (kind, copied) in [(0x0c, false), (0x14, true)] {
        let bytes = [instructions.as_slice(), &positional_array(kind)].concat();
        assert_eq!(positional_copy(&bytes, &cache), copied);
    }
    assert!(!positional_copy(instructions, &cache));
    // An array that opens but cannot be read to its end may hold a copy.
    let array = positional_array(0x0c);
    let last_row = [0x0c, 0xf6, 0x00].len() + IDENTITY.len() + 1;
    let cut = array.len().checked_sub(last_row).expect("array bytes");
    assert!(positional_copy(array.get(..cut).expect("prefix"), &cache));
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
        &positional_array(0x14),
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

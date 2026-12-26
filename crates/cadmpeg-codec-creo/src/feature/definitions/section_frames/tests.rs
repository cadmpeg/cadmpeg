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
            if copied {
                bytes.extend_from_slice(b"\xe3\x14\xf6\0");
            }
            let (frame, has_copy) =
                enclosing_placement(&bytes, 0, bytes.len(), &scalar::ScalarCache::default())
                    .expect("complete placement record");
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
                None
            );
        }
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
            named_copy(&bytes, 0, bytes.len(), &scalar::ScalarCache::default()),
            copied
        );
        bytes.pop();
        assert!(named_copy(
            &bytes,
            0,
            bytes.len(),
            &scalar::ScalarCache::default()
        ));
    }
}

// SPDX-License-Identifier: Apache-2.0
//! Mirror record readers and the placement rule of a mirror copy.

use cadmpeg_ir::design::ops::assembly::{MirrorOrientation, MirrorReversal};
use cadmpeg_ir::transform::Transform;

use super::{is_mirror_copy, only_plane, pattern_component, plane_at, record};
use crate::test_support::mirror::{
    configuration, plane_bytes, resolved_features, x_plane, StoredPlane,
};

fn copied(reversed: MirrorReversal) -> MirrorOrientation {
    MirrorOrientation::SeedAxes {
        reversed,
        about: None,
    }
}

fn affine(rows: [[f64; 4]; 3]) -> Transform {
    Transform::affine(rows).expect("an affine transform")
}

fn seed() -> Transform {
    affine([
        [1.0, 0.0, 0.0, 60.0],
        [0.0, 1.0, 0.0, 30.0],
        [0.0, 0.0, 1.0, 15.0],
    ])
}

fn copies() -> [(MirrorReversal, Transform); 4] {
    let copy = |signs: [f64; 3], origin: [f64; 3]| {
        affine([
            [signs[0], 0.0, 0.0, origin[0]],
            [0.0, signs[1], 0.0, origin[1]],
            [0.0, 0.0, signs[2], origin[2]],
        ])
    };
    [
        (
            MirrorReversal::Z,
            copy([-1.0, 1.0, -1.0], [-60.0, 30.0, 40.0]),
        ),
        (
            MirrorReversal::X,
            copy([1.0, 1.0, 1.0], [-100.0, 30.0, 15.0]),
        ),
        (
            MirrorReversal::Y,
            copy([-1.0, -1.0, 1.0], [-60.0, 55.0, 15.0]),
        ),
        (
            MirrorReversal::All,
            copy([1.0, -1.0, -1.0], [-100.0, 55.0, 40.0]),
        ),
    ]
}

#[test]
fn the_plane_reads_its_normal_origin_and_first_axis_in_millimetres() {
    let plane = plane_at(&plane_bytes(x_plane(0.002)), 0).expect("a plane");
    let origin = plane.origin.get();
    assert_eq!([origin.x, origin.y, origin.z], [2.0, 0.0, 0.0]);
    assert_eq!(
        cadmpeg_ir::math::Vector3::from(plane.normal),
        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
    );
    assert_eq!(
        cadmpeg_ir::math::Vector3::from(plane.x_axis),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, -1.0)
    );
}

#[test]
fn a_plane_whose_frame_disagrees_with_its_point_or_normal_is_not_read() {
    let stored = x_plane(0.002);
    for plane in [
        StoredPlane {
            normal: [0.0, 1.0, 0.0],
            ..stored
        },
        StoredPlane {
            translation: [0.003, 0.0, 0.0],
            ..stored
        },
        StoredPlane {
            rows: [[0.0, 0.0, 2.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]],
            ..stored
        },
    ] {
        assert_eq!(plane_at(&plane_bytes(plane), 0), None, "{plane:?}");
    }
}

#[test]
fn two_planes_in_one_reference_are_not_read() {
    let mut bytes = plane_bytes(x_plane(0.0));
    assert!(only_plane(&bytes).is_some());
    bytes.extend(plane_bytes(x_plane(0.002)));
    assert_eq!(only_plane(&bytes), None);
}

#[test]
fn the_feature_record_reads_its_identity_code_and_seed_stamps() {
    let bytes = resolved_features(25, x_plane(0.0), 3, &[578, 104]);
    let record = record(&bytes).expect("a record");
    assert_eq!(record.feature, 25);
    assert_eq!(record.code, 3);
    assert_eq!(super::reversal_of(0x0001_0000), None);
    assert_eq!(record.seed_stamps, [578, 104]);
    assert!(record.plane.is_some());
}

#[test]
fn a_truncated_feature_record_is_not_read() {
    let bytes = resolved_features(25, x_plane(0.0), 0, &[578]);
    assert_eq!(record(&bytes[..bytes.len() - 5]), None);
}

#[test]
fn a_pattern_component_names_its_feature_in_both_records() {
    assert_eq!(
        pattern_component(&configuration(26, 25, 25)),
        Some((25, 26))
    );
    assert_eq!(pattern_component(&configuration(26, 24, 25)), None);
}

#[test]
fn each_orientation_places_a_copy_and_no_other_one() {
    let plane = plane_at(&plane_bytes(x_plane(0.0)), 0).expect("a plane");
    for (reversed, result) in copies() {
        for (other, _) in copies() {
            assert_eq!(
                is_mirror_copy(&plane, &copied(other), seed(), result),
                other == reversed,
                "{reversed:?} read as {other:?}"
            );
        }
    }
}

#[test]
fn the_reversed_axis_belongs_to_the_seed_frame() {
    let seed = affine([
        [0.0, -1.0, 0.0, 60.0],
        [1.0, 0.0, 0.0, 30.0],
        [0.0, 0.0, 1.0, 15.0],
    ]);
    let result = affine([
        [0.0, 1.0, 0.0, -60.0],
        [-1.0, 0.0, 0.0, 30.0],
        [0.0, 0.0, 1.0, 15.0],
    ]);
    let plane = plane_at(&plane_bytes(x_plane(0.0)), 0).expect("a plane");
    assert!(is_mirror_copy(
        &plane,
        &copied(MirrorReversal::X),
        seed,
        result
    ));
    assert!(!is_mirror_copy(
        &plane,
        &copied(MirrorReversal::Y),
        seed,
        result
    ));
}

#[test]
fn a_translation_across_the_reversed_axis_is_not_a_copy() {
    let plane = plane_at(&plane_bytes(x_plane(0.0)), 0).expect("a plane");
    let moved = affine([
        [-1.0, 0.0, 0.0, -60.0],
        [0.0, 1.0, 0.0, 31.0],
        [0.0, 0.0, -1.0, 40.0],
    ]);
    assert!(!is_mirror_copy(
        &plane,
        &copied(MirrorReversal::Z),
        seed(),
        moved
    ));
    let shifted = plane_at(&plane_bytes(x_plane(0.002)), 0).expect("a plane");
    let (_, copy) = copies()[0];
    assert!(!is_mirror_copy(
        &shifted,
        &copied(MirrorReversal::Z),
        seed(),
        copy
    ));
}

#[test]
fn declaration_rejects_ffff_schema_inside_padding() {
    let mut bytes = vec![0xff, 0xff, 0xff, 0xff];
    bytes.extend(
        u16::try_from(super::FEATURE_CLASS.len())
            .unwrap()
            .to_le_bytes(),
    );
    bytes.extend_from_slice(super::FEATURE_CLASS.as_bytes());
    assert_eq!(super::declaration(&bytes, super::FEATURE_CLASS, 0), None);
}

#[test]
fn named_object_rejects_unpaired_surrogates_and_encoded_string_handles_wide() {
    let mut unpaired = vec![0x01, 0x80, 0xff, 0xfe, 0xff, 0x01, 0x00, 0xd8];
    unpaired.extend_from_slice(&0_u32.to_le_bytes());
    unpaired.extend_from_slice(&0_u32.to_le_bytes());
    unpaired.extend_from_slice(&42_u32.to_le_bytes());
    assert_eq!(super::named_object(&unpaired, 0), None);
    let wide: Vec<u16> = vec![u16::from(b'A'); 255];
    assert!(cadmpeg_core::mfc_string::encode_units(&wide).is_some());
}

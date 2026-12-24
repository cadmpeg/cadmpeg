// SPDX-License-Identifier: Apache-2.0
//! Mirror record readers and the placement rule of a mirror copy.

use cadmpeg_ir::design::ops::assembly::{MirrorOrientation, MirrorReversal};
use cadmpeg_ir::transform::Transform;

use super::{is_mirror_copy, only_plane, pattern_component, plane_at, record};
use crate::test_support::mirror::{
    configuration, plane_bytes, resolved_features, x_plane, StoredPlane,
};

/// The copy of a seed reversed along `reversed` through an unstated point.
fn copied(reversed: MirrorReversal) -> MirrorOrientation {
    MirrorOrientation::SeedAxes {
        reversed,
        about: None,
    }
}

fn affine(rows: [[f64; 4]; 3]) -> Transform {
    Transform::affine(rows).expect("an affine transform")
}

/// A seed at (60, 30, 15) mm with the identity rotation.
fn seed() -> Transform {
    affine([
        [1.0, 0.0, 0.0, 60.0],
        [0.0, 1.0, 0.0, 30.0],
        [0.0, 0.0, 1.0, 15.0],
    ])
}

/// The copies of [`seed`] across the plane x = 0, each reversed through the
/// seed-frame point (20, 12.5, 12.5). That point is at (80, 42.5, 27.5) and
/// its reflection at (-80, 42.5, 27.5); a copy with rotation R has the origin
/// (-80, 42.5, 27.5) - R (20, 12.5, 12.5).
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
    assert_eq!(record.seed_stamps, [578, 104]);
    assert!(record.plane.is_some());
}

#[test]
fn a_truncated_feature_record_is_not_read() {
    let bytes = resolved_features(25, x_plane(0.0), 0, &[578]);
    // The stream ends with the stamp and four zero bytes.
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
    // The seed turns its X axis to global Y. Reversal along the seed's X
    // axis, through the seed origin, keeps the reflected origin.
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
    // The copy reversed along Z, moved by 1 mm along global Y.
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
    // The same copy read against a plane 2 mm away, whose normal is not the
    // reversed axis.
    let shifted = plane_at(&plane_bytes(x_plane(0.002)), 0).expect("a plane");
    let (_, copy) = copies()[0];
    assert!(!is_mirror_copy(
        &shifted,
        &copied(MirrorReversal::Z),
        seed(),
        copy
    ));
}

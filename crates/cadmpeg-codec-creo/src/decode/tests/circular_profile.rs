// SPDX-License-Identifier: Apache-2.0

use crate::decode::holes::placement::axis_aligned_with;
use crate::decode::holes::placement::cap_square_center_radius;
use crate::decode::holes::placement::cylinder_from_cap_circles;
use crate::decode::holes::placement::hole_extent_and_direction;
use crate::decode::holes::placement::hole_placement;
use crate::decode::sweep::circular::circular_section_profile_from_cylinder;
use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::NonZeroLength;

#[test]
fn circular_sweep_cylinder_recovers_its_section_profile() {
    let transform = crate::placement::FeatureSectionTransform::new(
        917,
        Some(40),
        [1.0, 2.0, 3.0],
        [0.0, 0.0, -1.0],
        [1.0, 0.0, 0.0],
        20,
    )
    .expect("valid section frame");
    let cylinder = CylinderSurface::try_new(
        Point3::new(5.0, -14.0, 1.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        4.5,
    )
    .expect("valid cylinder fixture");

    assert_eq!(
        circular_section_profile_from_cylinder(&transform, &cylinder),
        Some(([2.0, 4.0], 4.5))
    );
    let off_axis = CylinderSurface::try_new(
        Point3::new(5.0, -14.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        4.5,
    )
    .expect("valid cylinder fixture");
    assert_eq!(
        circular_section_profile_from_cylinder(&transform, &off_axis),
        None
    );
}

#[test]
fn ordered_hole_cap_planes_define_blind_direction_and_depth() {
    assert_eq!(
        hole_extent_and_direction([
            ([2.0, -21.0, -0.75], [1.0, 0.0, 0.0]),
            ([5.0, -22.5, 0.75], [-1.0, 0.0, 0.0]),
        ]),
        Some((
            [1.0, 0.0, 0.0],
            NonZeroLength::new(3.0).expect("nonzero length fixture"),
        ))
    );
    assert_eq!(
        hole_extent_and_direction([
            ([0.0, 0.5, 0.0], [0.0, 1.0, 0.0]),
            ([0.0, -0.5, 0.0], [0.0, 1.0, 0.0]),
        ]),
        Some((
            [-0.0, -1.0, -0.0],
            NonZeroLength::new(1.0).expect("nonzero length fixture"),
        ))
    );
    assert_eq!(
        hole_extent_and_direction([
            ([0.0; 3], [1.0, 0.0, 0.0]),
            ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ]),
        None
    );

    assert_eq!(
        hole_placement([
            (902, [0.0, 0.0, 0.85], [0.0, 0.0, 1.0]),
            (905, [0.0, 0.0, 7.35], [0.0, 0.0, -1.0]),
        ]),
        Some((
            902,
            [0.0, 0.0, 1.0],
            NonZeroLength::new(6.5).expect("nonzero length fixture"),
        ))
    );
    assert_eq!(
        hole_placement([
            (902, [0.0; 3], [0.0, 0.0, 1.0]),
            (905, [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]),
            (908, [0.0, 0.0, 2.0], [0.0, 0.0, -1.0]),
        ]),
        None
    );
    let cylinder = |axis: [f64; 3], outlines: &[[[f64; 3]; 2]]| {
        let aligned = axis_aligned_with(axis)?;
        let squares = outlines
            .iter()
            .map(|corners| cap_square_center_radius(*corners, aligned))
            .collect::<Option<Vec<_>>>()?;
        cylinder_from_cap_circles(axis, aligned, squares)
    };
    assert!(matches!(
        cylinder(
            [0.0, 0.0, 1.0],
            &[
                [[-1.5, 17.5, 0.85], [1.5, 20.5, 0.85]],
                [[-1.5, 17.5, 7.35], [1.5, 20.5, 7.35]],
            ],
        ),
        Some(cylinder)
            if *cylinder.origin() == Point3::new(0.0, 19.0, 0.85)
                && *cylinder.frame().axis().as_raw() == Vector3::new(0.0, 0.0, 1.0)
                && cylinder.radius().get() == 1.5
    ));
    assert!(cylinder(
        [0.0, 0.0, 1.0],
        &[
            [[-1.0, -2.0, 0.0], [1.0, 2.0, 0.0]],
            [[-1.0, -2.0, 1.0], [1.0, 2.0, 1.0]],
        ],
    )
    .is_none());
    // Two square caps on different center lines, then with different radii.
    for other in [
        [[-1.0, 0.0, 1.0], [1.0, 2.0, 1.0]],
        [[-2.0, -2.0, 1.0], [2.0, 2.0, 1.0]],
    ] {
        assert!(cylinder(
            [0.0, 0.0, 1.0],
            &[[[-1.0, -1.0, 0.0], [1.0, 1.0, 0.0]], other],
        )
        .is_none());
    }
    assert!(matches!(
        cylinder([0.0, -1.0, 0.0], &[[[-13.25, 4.0, -0.75], [-11.75, 4.0, 0.75]]]),
        Some(cylinder)
            if *cylinder.origin() == Point3::new(-12.5, 4.0, 0.0)
                && *cylinder.frame().axis().as_raw() == Vector3::new(0.0, -1.0, 0.0)
                && cylinder.radius().get() == 0.75
    ));
    assert!(matches!(
        cylinder([0.0, 1.0, 0.0], &[[[-4.45, 16.0, -4.45], [4.45, 16.0, 4.45]]]),
        Some(cylinder)
            if *cylinder.origin() == Point3::new(0.0, 16.0, 0.0)
                && *cylinder.frame().axis().as_raw() == Vector3::new(0.0, 1.0, 0.0)
                && cylinder.radius().get() == 4.45
    ));
}

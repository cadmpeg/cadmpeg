use super::*;
use crate::scalar::{
    decode_compact_plane_rotation, decode_pcurve_scalar_frame, decode_stateful_scalar_run,
    rotation_plane_axes, StatefulScalarKind,
};

#[test]
fn plane_support_layout_keeps_an_invalid_generic_frame_unresolved() {
    let cache = ScalarCache::from_section(&[0x46, 0x08, 0, 0, 0, 0, 0, 0]);
    let mut body = vec![0x46, 0x08, 0, 0, 0, 0, 0, 0];
    body.extend([0x10; 10]);
    body.push(0x18);

    assert_eq!(
        crate::decode::with_service_context(|ctx| decode_plane_support_local_system(
            ctx,
            &body,
            &cache,
            &mut Vec::new(),
        ))
        .expect("decode the plane support local system")
        .map(|(_, layout)| layout),
        Some(PlaneSupportFrameLayout::SupportTriples)
    );
    assert_eq!(
        crate::decode::with_service_context(|ctx| decode_plane_support_local_system(
            ctx,
            &[0x10; 12],
            &ScalarCache::default(),
            &mut Vec::new(),
        ))
        .expect("decode the plane support local system")
        .map(|(_, layout)| layout),
        Some(PlaneSupportFrameLayout::SupportTriples)
    );
    assert_eq!(
        plane_support_layout(
            &[
                1.0, 0.0, 0.0, // first matrix row
                0.0, 0.0, 1.0, // second matrix row
                0.0, 0.0, 0.0, // third matrix row
                0.0, 0.0, 0.0,
            ],
            true,
        ),
        PlaneSupportFrameLayout::MatrixColumns
    );
    assert_eq!(
        plane_support_layout(
            &[
                0.6, 0.0, 0.8, // direct parameter direction
                0.0, 0.0, 0.0, // direct zero rank
                0.8, 0.0, -0.6, // direct plane normal
                0.0, 0.0, 0.0,
            ],
            true,
        ),
        PlaneSupportFrameLayout::DirectNormalTriples
    );
}

#[test]
fn complete_local_system_rejects_a_nonfinite_slot() {
    let cache = ScalarCache {
        entries: vec![1.0, f64::NAN],
        paired_byte_1_by_tail: BTreeMap::new(),
    };
    let mut body = Vec::new();
    for _ in 0..9 {
        body.extend_from_slice(&[0x18, 0x00]);
    }
    for _ in 0..3 {
        body.extend_from_slice(&[0x18, 0x01]);
    }

    assert!(decode_feature_local_system_slots(&body, &cache).is_none());
}

#[test]
fn positional_torus_prefix_holds_the_admitted_finite_frame() {
    let mut body = Vec::new();
    for _ in 0..12 {
        body.extend_from_slice(&[0x18, 0x00]);
    }
    let finite = ScalarCache {
        entries: vec![1.0],
        paired_byte_1_by_tail: BTreeMap::new(),
    };
    let (frame, cursor) = decode_positional_torus_local_system_prefix(&body, &finite)
        .expect("the twelve finite coordinates are admitted");
    assert_eq!(frame.get(), [1.0; 12]);
    assert_eq!(cursor, body.len());

    let nonfinite = ScalarCache {
        entries: vec![f64::NAN],
        paired_byte_1_by_tail: BTreeMap::new(),
    };
    assert!(decode_positional_torus_local_system_prefix(&body, &nonfinite).is_none());
}

#[test]
fn saved_conic_local_system_expands_its_planar_normal() {
    let body = [
        0xf9, 4, 3, 0xe4, 0x0f, 0x0f, 0x0f, 0xe4, 0x18, 0xe5, 0x0f, 0x0f, 0x0f, 0x0f,
    ];

    assert_eq!(
        decode_saved_conic_local_system_prefix(&body, &ScalarCache::default()),
        Some((
            cadmpeg_ir::units::FiniteVector::new([
                1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0
            ])
            .expect("finite local system"),
            body.len()
        ))
    );
}

#[test]
fn positional_plane_origin_yz_fall_back_to_the_second_coordinate_lane() {
    let body = [
        0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x0f, 0x9f, 0x77, 0xa7, 0x70, 0x76, 0xc8, 0xb8, 0x2d,
        0x1e, 0, 0, 0, 0, 0, 0x65, 0xad, 0x53, 0xd5, 0xa1, 0x38, 0xce, 0xd8,
    ];

    assert_eq!(
        decode_positional_plane_local_system_slots(&body, &ScalarCache::default()).map(|slots| {
            let slots = slots.get();
            [slots[9], slots[10], slots[11]]
        }),
        Some([
            f64::from_be_bytes([0x40, 0x14, 0x77, 0xa7, 0x70, 0x76, 0xc8, 0xb8]),
            f64::from_be_bytes([0xc0, 0x1e, 0, 0, 0, 0, 0, 0x65]),
            f64::from_be_bytes([0xbf, 0xd9, 0x53, 0xd5, 0xa1, 0x38, 0xce, 0xd8]),
        ])
    );
}

#[test]
fn plane_support_origin_uses_positive_compact_half() {
    let body = [
        0x18, 0xe4, 0x0f, 0x18, 0x0f, 0x18, 0x10, 0x18, 0xe4, 0x0e, 0x18, 0xe4,
    ];
    let cache = ScalarCache::default();

    assert_eq!(
        decode_plane_support_local_system_slots(&body, &cache),
        Some([0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.5, 0.0, 0.0])
    );
    assert_eq!(
        decode_positional_plane_local_system_slots(&body, &cache).map(|slots| slots.get()[9]),
        Some(-0.5)
    );
}

#[test]
fn compact_plane_origins_repeat_the_preceding_scalar_and_keep_signed_units() {
    let prefix = [0x0f, 0x18, 0xe6, 0x0f, 0x18, 0x10, 0x18];
    for (origin, expected) in [
        (vec![0xe6], [0.0, 0.0, 0.0]),
        (vec![0xe5, 0x0f], [0.0, 0.0, 1.0]),
        (vec![0x0f, 0xe5], [1.0, 1.0, 1.0]),
        (vec![0xe4, 0x10, 0x0e], [0.0, -1.0, 0.5]),
    ] {
        let body = [prefix.as_slice(), &origin].concat();
        let slots = decode_plane_support_local_system_slots(&body, &ScalarCache::default())
            .expect("complete compact frame");
        assert_eq!(&slots[9..], &expected);
    }
    for (unit, expected) in [(0x0f, 1.0), (0x10, -1.0)] {
        let body = [0x0f, 0x18, 0xe5, unit, 0x18, 0xe5, unit, 0xe4, 0x18, 0x18];
        let slots = decode_plane_support_local_system_slots(&body, &ScalarCache::default())
            .expect("complete repeated origin");
        assert_eq!(&slots[9..], &[expected, 0.0, 0.0]);
        let compact = decode_compact_plane_rotation(&body, &ScalarCache::default())
            .expect("compact signed basis")
            .expect("complete repeated compact origin");
        assert_eq!(&compact.as_raw()[9..], &[expected, 0.0, 0.0]);
    }
    assert!(decode_stateful_scalar_run(
        &[0x12],
        0,
        None,
        &ScalarCache::default(),
        StatefulScalarKind::Plane,
    )
    .is_none());
    let literal_matrix = [
        0x0f, 0x18, 0x18, 0x18, 0x0f, 0x18, 0x18, 0x18, 0x0f, 0x18, 0x18, 0x18,
    ];
    assert!(decode_compact_plane_rotation(&literal_matrix, &ScalarCache::default(),).is_none());
    assert_eq!(
        crate::decode::with_service_context(|ctx| {
            crate::surface::complete_plane_local_system(
                ctx,
                &literal_matrix,
                &ScalarCache::default(),
                &mut Vec::new(),
            )
        })
        .expect("bounded literal support body")
        .map(|(_, layout)| layout),
        Some(PlaneSupportFrameLayout::SupportTriples)
    );
    for origin in [vec![0xe5], vec![0x18, 0xe6], vec![0xe6, 0x18]] {
        let body = [prefix.as_slice(), &origin].concat();
        assert!(decode_plane_support_local_system_slots(&body, &ScalarCache::default()).is_none());
    }
}

#[test]
fn diagonal_compact_plane_support_names_the_z_normal() {
    let body = [0x0f, 0x18, 0xe5, 0x10, 0x18, 0xe5, 0x10, 0x18, 0x18, 0x18];

    let (slots, layout) = crate::decode::with_service_context(|ctx| {
        decode_plane_support_local_system(ctx, &body, &ScalarCache::default(), &mut Vec::new())
    })
    .expect("decode the plane support local system")
    .expect("complete diagonal support image");
    assert_eq!(layout, PlaneSupportFrameLayout::DirectNormalTriples);
    assert_eq!(
        slots,
        [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0]
    );
}

#[test]
fn plane_support_directions_use_component_coordinate_lanes() {
    let body = [
        0x4e, 0xf0, 0, 0, 0, 0, 0,    // first direction x = 1
        0x18, // first direction y = 0
        0x4c, 0xf0, 0, 0, 0, 0, 0, // first direction z = 1
        0x10, 0x10, 0x10, // zero rank marker
        0x10, 0x10, 0x4c, 0xf0, 0, 0, 0, 0, 0, // second direction
        0x10, 0x10, 0x18, // origin
    ];

    assert_eq!(
        decode_plane_support_local_system_slots(&body, &ScalarCache::default()),
        Some([1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0])
    );
    assert!(decode_positional_plane_local_system_slots(&body, &ScalarCache::default()).is_none());
}

#[test]
fn positional_pcurve_frame_has_bounded_repeats_and_signed_coordinates() {
    let body = [
        0x2d, 0x10, 0, 0, 0, 0, 0, 0, 0xe4, 0x18, 0x0f, 0x46, 0x20, 0, 0, 0, 0, 0, 0, 0x10, 0xe5,
    ];
    let frame =
        decode_pcurve_scalar_frame(&body, &ScalarCache::default()).expect("complete pcurve");
    assert_eq!(frame.values, [4.0, 4.0, 0.0, 1.0, -8.0, -1.0, -1.0, -1.0]);
    assert_eq!(frame.token_count, 7);
    for invalid in [
        &body[..body.len() - 1],
        &[body.as_slice(), &[0x18]].concat(),
    ] {
        assert!(decode_pcurve_scalar_frame(invalid, &ScalarCache::default()).is_none());
    }
}

#[test]
fn rotation_plane_origins_use_signed_coordinate_forms() {
    const EPS_ROTATION_TEST: f64 = 1e-12;
    let mut body = Vec::new();
    body.extend_from_slice(&positive_subunit_coordinate(0.6));
    body.push(0x18);
    body.extend_from_slice(&positive_subunit_coordinate(0.8));
    let middle = body.len() + 1;
    body.extend_from_slice(&[0x18, 0x0f, 0x18]);
    let mut negative = positive_subunit_coordinate(0.8);
    negative[0] = 0x45;
    body.extend_from_slice(&negative[..7]);
    body.push(0x18);
    body.extend_from_slice(&positive_subunit_coordinate(0.6));
    body.extend_from_slice(&[0x2d, 0x10, 0, 0, 0, 0, 0, 0]);
    body.extend_from_slice(&[0x8b, 0, 0, 0, 0, 0, 0]);
    body.extend_from_slice(&[0x46, 0x20, 0, 0, 0, 0, 0, 0]);
    let decoded = crate::decode::with_service_context(|ctx| {
        decode_plane_support_local_system(ctx, &body, &ScalarCache::default(), &mut Vec::new())
    })
    .expect("bounded frame")
    .expect("complete rotation frame");
    assert_eq!(decoded.1, PlaneSupportFrameLayout::RotationColumns);
    assert_eq!(&decoded.0.get()[9..], &[4.0, 2.0, -8.0]);
    let (u, n) = rotation_plane_axes(decoded.0.as_raw()).expect("rotation axes");
    for (actual, expected) in u.into_iter().chain(n).zip([0.6, 0.0, -0.8, 0.8, 0.0, 0.6]) {
        assert!((actual - expected).abs() <= EPS_ROTATION_TEST);
    }
    let mut reflected = body.clone();
    reflected[middle] = 0x10;
    for invalid in [reflected, [body.as_slice(), &[0x0f]].concat()] {
        assert!(crate::decode::with_service_context(|ctx| {
            decode_plane_support_local_system(
                ctx,
                &invalid,
                &ScalarCache::default(),
                &mut Vec::new(),
            )
        })
        .expect("bounded frame")
        .is_none());
    }
}

#[test]
fn plane_support_frame_selects_an_alternate_coordinate_lane_by_orthogonality() {
    const EPS_PLANE_SUPPORT_LANE_TEST: f64 = 1e-12;

    let cache = ScalarCache::default();
    let alternate = f64::from_be_bytes([0xbf, 0xdd, 0, 0, 0, 0, 0, 0]);
    let first_z = (1.0 - alternate * alternate).sqrt();
    let mut body = Vec::new();
    body.extend_from_slice(&positive_subunit_coordinate(first_z));
    body.push(0x18);
    body.extend_from_slice(&positive_subunit_coordinate(-alternate));
    body.extend_from_slice(&[0x18, 0x0f, 0x18]);
    body.extend_from_slice(&[
        0xb1, 0, 0, 0, 0, 0, 0, // second-coordinate lane supplies `alternate`
    ]);
    body.push(0x18);
    body.extend_from_slice(&positive_subunit_coordinate(first_z));
    body.extend_from_slice(&[0x18, 0x18, 0x18]);

    let (slots, layout) = crate::decode::with_service_context(|ctx| {
        decode_plane_support_local_system(ctx, &body, &cache, &mut Vec::new())
    })
    .expect("decode the plane support local system")
    .expect("lane-ambiguous frame has one valid orthogonal interpretation");
    let slots = slots.get();
    assert_eq!(layout, PlaneSupportFrameLayout::DirectNormalTriples);
    assert!((slots[6] - alternate).abs() <= EPS_PLANE_SUPPORT_LANE_TEST);
    assert!(valid_equal_scale_orthogonal_directions(
        [slots[0], slots[1], slots[2]],
        [slots[6], slots[7], slots[8]],
    ));
}

#[test]
fn plane_support_frame_does_not_reinterpret_a_missing_primary_parse() {
    let cache = ScalarCache::default();
    let alternate =
        decode_tabulated_cylinder_second_coordinate(&[0xa4, 0, 0, 0, 0, 0, 0], 0, &cache)
            .expect("synthetic alternate-lane scalar")
            .0;
    let first = (1.0 - alternate * alternate).sqrt();
    let mut body = Vec::new();
    body.extend_from_slice(&positive_subunit_coordinate(first));
    body.push(0x18);
    body.extend_from_slice(&positive_subunit_coordinate(-alternate));
    body.extend_from_slice(&[0x18, 0x0f, 0x18]);
    body.extend_from_slice(&[0xa4, 0, 0, 0, 0, 0, 0]);
    body.push(0x18);
    body.extend_from_slice(&positive_subunit_coordinate(first));
    body.extend_from_slice(&[0x18, 0x18, 0x18]);

    assert_eq!(
        crate::decode::with_service_context(|ctx| decode_plane_support_lane_variants(
            ctx, &body, &cache,
        ))
        .expect("decode the plane support lane variants")
        .0
        .len(),
        1
    );
    assert!(
        crate::decode::with_service_context(|ctx| decode_plane_support_local_system(
            ctx,
            &body,
            &cache,
            &mut Vec::new(),
        ))
        .expect("decode the plane support local system")
        .is_none()
    );
}

#[test]
fn plane_support_prefix_constructs_orthogonal_directions() {
    let body = [
        0x18, 0x0f, 0x18, 0x18, 0x18, 0xe4, 0xe4, 0x18, 0x18, 0x18, 0x18, 0x18,
    ];

    assert_eq!(
        decode_plane_support_local_system_slots(&body, &ScalarCache::default()),
        Some([0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, -0.0, 0.0, 0.0, 0.0])
    );

    let other_axis = [
        0x18, 0x0f, 0x18, 0xe4, 0x18, 0x18, 0xe4, 0x18, 0xe4, 0x18, 0x18, 0x18,
    ];
    let slots = decode_plane_support_local_system_slots(&other_axis, &ScalarCache::default())
        .expect("complete orthogonal-copy frame");
    assert_eq!(slots[0..3], [1.0, 0.0, 0.0]);
    assert_eq!(slots[3..6], [0.0, 0.0, 0.0]);
    assert_eq!(slots[6..9], [0.0, 0.0, -1.0]);
}

#[test]
fn compact_axis_plane_support_decodes_rank_and_origin() {
    let body = [
        0x18, 0x0f, 0x18, 0xe5, 0x0f, 0xe4, 0x18, 0xe4, 0x18, 0x18, 0x18,
    ];

    assert_eq!(
        decode_plane_support_local_system_slots(&body, &ScalarCache::default()),
        Some([1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0])
    );
}

#[test]
fn normal_y_plane_support_has_a_signed_direct_parameter_normal_frame() {
    for (a, b, c, parameter, normal) in [
        (0x0f, 0x0f, 0x10, 1.0, 1.0),
        (0x10, 0x0f, 0x0f, -1.0, 1.0),
        (0x0f, 0x10, 0x0f, 1.0, -1.0),
        (0x10, 0x10, 0x10, -1.0, -1.0),
    ] {
        let prefix = [a, 0x18, 0xe6, b, 0x18, c, 0x18];
        let origin = [0x2f, 0x02, 0x00, 0x2a, 0xe8, 0x00, 0x2f, 0x26, 0x00];
        let body = [prefix.as_slice(), &origin].concat();
        crate::decode::with_service_context(|ctx| {
            let (slots, layout) = decode_plane_support_local_system(
                ctx,
                &body,
                &ScalarCache::default(),
                &mut Vec::new(),
            )?
            .expect("complete frame");
            assert_eq!(layout, PlaneSupportFrameLayout::DirectNormalTriples);
            assert_eq!(
                slots.get(),
                [parameter, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, normal, 0.0, 2.25, 0.75, 11.0,]
            );
            for invalid in [
                &body[..body.len() - 1],
                &[body.as_slice(), &[0x18]].concat(),
            ] {
                assert!(decode_plane_support_local_system(
                    ctx,
                    invalid,
                    &ScalarCache::default(),
                    &mut Vec::new(),
                )?
                .is_none());
            }
            Ok::<(), cadmpeg_core::CodecError>(())
        })
        .expect("bounded frame decode");
    }
}

#[test]
fn compact_x_plane_support_preserves_both_support_signs() {
    let origin = [0x2f, 0x02, 0x00, 0x2a, 0xe8, 0x00, 0x2f, 0x26, 0x00];
    for (prefix, (first_y, second_z)) in NORMAL_X_PLANE_SUPPORT_PREFIXES.into_iter().zip([
        (1.0, 1.0),
        (-1.0, 1.0),
        (1.0, -1.0),
        (-1.0, -1.0),
    ]) {
        let body = [prefix.as_slice(), &origin].concat();
        assert_eq!(
            decode_plane_support_local_system_slots(&body, &ScalarCache::default()),
            Some([0.0, first_y, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, second_z, 2.25, 0.75, 11.0])
        );
    }
}

#[test]
fn normal_x_plane_support_requires_a_complete_bounded_origin() {
    for prefix in NORMAL_X_PLANE_SUPPORT_PREFIXES {
        let mut truncated = prefix.to_vec();
        truncated.extend([0x18, 0x18]);
        assert!(
            decode_plane_support_local_system_slots(&truncated, &ScalarCache::default()).is_none()
        );

        let mut trailing = prefix.to_vec();
        trailing.extend([0x18, 0x18, 0x18, 0x18]);
        assert!(
            decode_plane_support_local_system_slots(&trailing, &ScalarCache::default()).is_none()
        );
    }
}

#[test]
fn trailing_rank_plane_support_constructs_orthogonal_directions() {
    let body = [
        0xe4, 0x18, 0x18, 0xe4, 0x18, 0xe4, 0x18, 0x0f, 0x18, 0x18, 0x18, 0x18,
    ];

    assert_eq!(
        decode_plane_support_local_system_slots(&body, &ScalarCache::default()),
        Some([1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0])
    );
}

#[test]
fn orthogonal_rank_images_with_a_signed_unit_row_read_as_rotations() {
    // `71` and `b9` are the DICT forms of +/-1/sqrt(2) in both lanes.
    const EPS_ROTATION_AXIS_TEST: f64 = 1e-12;
    const POSITIVE: [u8; 7] = [0x71, 0xa0, 0x9e, 0x66, 0x7f, 0x3b, 0xcd];
    const NEGATIVE: [u8; 7] = [0xb9, 0xa0, 0x9e, 0x66, 0x7f, 0x3b, 0xcd];
    const ORIGIN: [u8; 9] = [0x2f, 0x02, 0x00, 0x2a, 0xe8, 0x00, 0x2f, 0x26, 0x00];
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let read = |body: &[u8]| {
        crate::decode::with_service_context(|ctx| {
            decode_plane_support_local_system(ctx, body, &ScalarCache::default(), &mut Vec::new())
        })
        .expect("decode the plane support local system")
        .expect("complete frame")
    };
    // Rows [0, 1, 0], [-s, 0, s], [s, 0, s] and rows [s, 0, s], [s, 0, -s],
    // [0, 1, 0]: each prefix is a right-handed rotation about a model axis.
    let prefixed = [
        &[0x18, 0x0f, 0x18][..],
        &NEGATIVE,
        &[0x18],
        &POSITIVE,
        &[0xe4, 0x18],
        &POSITIVE,
        &ORIGIN,
    ]
    .concat();
    let trailing = [
        &POSITIVE[..],
        &[0x18],
        &POSITIVE,
        &[0xe4, 0x18],
        &NEGATIVE,
        &[0x18, 0x0f, 0x18],
        &ORIGIN,
    ]
    .concat();
    for (body, u_axis, normal) in [
        (&prefixed, [0.0, -s, s], [0.0, s, s]),
        (&trailing, [s, s, 0.0], [s, -s, 0.0]),
    ] {
        let (slots, layout) = read(body);
        assert_eq!(layout, PlaneSupportFrameLayout::RotationColumns);
        let (u, n) = rotation_plane_axes(&slots.get()).expect("rotation axes");
        for (actual, expected) in u.into_iter().chain(n).zip(u_axis.into_iter().chain(normal)) {
            assert!((actual - expected).abs() <= EPS_ROTATION_AXIS_TEST);
        }
        assert_eq!(&slots.get()[9..], &[2.25, 0.75, 11.0]);
    }

    // With `m = a` the rows are not orthogonal, so the support image stands.
    let mut support = prefixed.clone();
    support[20..27].copy_from_slice(&NEGATIVE);
    let (slots, layout) = read(&support);
    assert_eq!(layout, PlaneSupportFrameLayout::SupportTriples);
    assert_eq!(slots.get()[3..6], [0.0, 0.0, 0.0]);
}

#[test]
fn reflected_plane_support_component_constructs_orthogonal_directions() {
    let mut body = Vec::new();
    body.extend_from_slice(&positive_subunit_coordinate(0.6));
    body.push(0x18);
    body.extend_from_slice(&positive_subunit_coordinate(0.8));
    body.extend_from_slice(&[0x18, 0x0f, 0x18]);
    body.extend_from_slice(&positive_subunit_coordinate(0.8));
    body.push(0x18);
    body.extend_from_slice(&positive_subunit_coordinate(0.6));
    body.extend_from_slice(&[0x18, 0x18, 0x18]);

    assert_eq!(
        decode_plane_support_local_system_slots(&body, &ScalarCache::default()),
        Some([0.6, 0.0, 0.8, 0.0, 0.0, 0.0, 0.8, 0.0, -0.6, 0.0, 0.0, 0.0])
    );
}

#[test]
fn trailing_rank_reflected_plane_support_constructs_orthogonal_directions() {
    let mut body = vec![0x18];
    body.extend_from_slice(&positive_subunit_coordinate(0.6));
    body.extend_from_slice(&positive_subunit_coordinate(0.8));
    body.push(0x18);
    body.extend_from_slice(&positive_subunit_coordinate(0.8));
    body.extend_from_slice(&positive_subunit_coordinate(0.6));
    body.extend_from_slice(&[0x18, 0x18, 0xe4, 0x18, 0x18, 0x18]);

    assert_eq!(
        decode_plane_support_local_system_slots(&body, &ScalarCache::default()),
        Some([0.0, 0.6, 0.8, 0.0, 0.0, 0.0, 0.0, 0.8, -0.6, 0.0, 0.0, 0.0])
    );
}

#[test]
fn plane_support_slot_eight_decodes_compact_negated_component() {
    let first_x = f64::from_be_bytes([0x3f, 0xc2, 0, 0, 0, 0, 0, 0]);
    let first_z = (1.0 - first_x * first_x).sqrt();
    let first_x_bytes = positive_subunit_coordinate(first_x);
    let mut body = Vec::new();
    body.extend_from_slice(&first_x_bytes);
    body.push(0x18);
    body.extend_from_slice(&positive_subunit_coordinate(first_z));
    body.extend_from_slice(&[0x18, 0x0f, 0x18]);
    body.extend_from_slice(&positive_subunit_coordinate(first_z));
    body.push(0x18);
    body.push(0x50);
    body.extend_from_slice(&first_x_bytes[2..]);
    body.extend_from_slice(&[0x18, 0x18, 0x18]);

    assert_eq!(
        decode_plane_support_local_system_slots(&body, &ScalarCache::default()),
        Some([first_x, 0.0, first_z, 0.0, 0.0, 0.0, first_z, 0.0, -first_x, 0.0, 0.0, 0.0])
    );
}

#[test]
fn plane_support_slot_six_decodes_paired_positive_component() {
    let first_x = 0.75;
    let first_z = f64::from_be_bytes([0xbf, 0xcf, 0, 0, 0, 0, 0, 0]);
    let second_x = -first_z;
    let mut body = Vec::new();
    body.extend_from_slice(&positive_subunit_coordinate(first_x));
    body.push(0x18);
    body.extend_from_slice(&[0xa4, 0, 0, 0, 0, 0, 0]);
    body.extend_from_slice(&[0x18, 0x0f, 0x18]);
    body.extend_from_slice(&[0x4e, 0, 0, 0, 0, 0, 0]);
    body.push(0x18);
    body.extend_from_slice(&positive_subunit_coordinate(first_x));
    body.extend_from_slice(&[0x18, 0x18, 0x18]);

    assert_eq!(
        decode_plane_support_local_system_slots(&body, &ScalarCache::default()),
        Some([first_x, 0.0, first_z, 0.0, 0.0, 0.0, second_x, 0.0, first_x, 0.0, 0.0, 0.0])
    );
}

#[test]
fn plane_statelane_reads_constant_replacements_at_each_width() {
    use crate::scalar::{decode_stateful_scalar_run, ScalarCache, StatefulScalarKind};

    let cache = ScalarCache::default();
    for (body, bits) in [
        (&[0x00, 0x0c, 0x80][..], 0x3fb9_9999_9999_9980_u64),
        (&[0x01, 0x0c, 0x02, 0x00][..], 0x3fb9_9999_9999_0200),
        (&[0x02, 0x0f, 0x00, 0x00, 0x01][..], 0x3ff0_0000_0000_0001),
        (&[0x00, 0x10, 0x00][..], 0xbff0_0000_0000_0000),
    ] {
        let (value, repeat, end) =
            decode_stateful_scalar_run(body, 0, None, &cache, StatefulScalarKind::Plane)
                .expect("complete constant replacement");
        assert_eq!((value.to_bits(), repeat, end), (bits, 1, body.len()));
    }
    for structural in [&[0x00, 0x0c, 0x98][..], &[0x00, 0x0c, 0x9a][..]] {
        assert!(
            decode_stateful_scalar_run(structural, 0, None, &cache, StatefulScalarKind::Plane)
                .is_none()
        );
    }
    for incomplete in [
        &[0x00, 0x0c][..],
        &[0x01, 0x0c, 0x02][..],
        &[0x03, 0x0c, 0x02, 0x00, 0x00][..],
    ] {
        assert!(
            decode_stateful_scalar_run(incomplete, 0, None, &cache, StatefulScalarKind::Plane)
                .is_none()
        );
    }
}

#[test]
fn subunit_rotation_keeps_literal_components_and_rejects_incomplete_origins() {
    let mut body = vec![0x0f, 0x18, 0x19, 0x80, 0, 0, 0, 0, 0, 0, 0x18, 0x10, 0x18];
    body.extend([0x19, 0x80, 0, 0, 0, 0, 0, 0, 0x18, 0x10]);
    body.extend([0x32, 0x90, 0, 0, 0, 0, 0, 0, 0x2f, 0x14, 0, 0x48, 0x18, 0]);
    let cache = ScalarCache::default();
    let values = decode_compact_plane_rotation(&body, &cache)
        .expect("subunit matrix production")
        .expect("complete right-handed frame")
        .get();
    let epsilon = f64::from_bits(0x3c80_0000_0000_0000);
    assert_eq!(
        values,
        [
            1.0,
            0.0,
            epsilon,
            0.0,
            0.0,
            0.0,
            0.0,
            -1.0,
            0.0,
            -2.0 * epsilon,
            5.0,
            -6.0
        ]
    );
    let mut losses = Vec::new();
    for malformed in [
        body[..body.len() - 1].to_vec(),
        [body.as_slice(), &[0x18]].concat(),
    ] {
        assert!(crate::decode::with_service_context(|ctx| {
            crate::surface::complete_plane_local_system(ctx, &malformed, &cache, &mut losses)
        })
        .expect("bounded frame")
        .is_none());
    }
    assert!(losses
        .iter()
        .all(|loss| loss.code == crate::loss::CreoLossCode::PlaneCompactFrameUnresolved.kind()));
    assert_eq!(losses.len(), 2);
    let angular = decode_pcurve_scalar_frame(
        &[0x15, 0x18, 0x11, 0x18, 0x00, 0x15, 0x20, 0x18, 0x11, 0x18],
        &cache,
    )
    .expect("complete signed angular frame");
    assert_eq!(angular.values[0], -std::f64::consts::PI);
    assert_eq!(angular.values[2], std::f64::consts::PI);
    assert_eq!(
        angular.values[4].to_bits(),
        (-std::f64::consts::PI).to_bits() & !0xff | 0x20
    );
    let tiny_endpoints = decode_pcurve_scalar_frame(
        &[
            0x18, 0xe4, 0x13, 0x18, 0x19, 0x80, 0, 0, 0, 0, 0, 0, 0x2f, 0x14, 0, 0x13, 0x2f, 0x14,
            0,
        ],
        &cache,
    )
    .expect("complete endpoint frame with a tiny literal");
    assert_eq!(
        tiny_endpoints.values,
        [
            0.0,
            0.0,
            std::f64::consts::TAU,
            0.0,
            epsilon,
            5.0,
            std::f64::consts::TAU,
            5.0
        ]
    );
    body[11] = 0x0f;
    assert!(decode_compact_plane_rotation(&body, &cache)
        .expect("subunit matrix production")
        .is_err());
}

#[test]
fn plane_support_compact_matrix_columns_read_constant_replacement_origin() {
    let body = [
        0x18, 0x10, 0x18, 0xb9, 0xa0, 0x9e, 0x66, 0x7f, 0x3b, 0xcc, 0x18, 0xb9, 0xa0, 0x9e, 0x66,
        0x7f, 0x3b, 0xcc, 0x71, 0xa0, 0x9e, 0x66, 0x7f, 0x3b, 0xcc, 0x18, 0xb9, 0xa0, 0x9e, 0x66,
        0x7f, 0x3b, 0xcc, 0x2e, 0x31, 0xff, 0x2e, 0x00, 0xcc, 0x00, 0x0c, 0xa0,
    ];
    let (slots, layout) = crate::decode::with_service_context(|ctx| {
        decode_plane_support_local_system(ctx, &body, &ScalarCache::default(), &mut Vec::new())
    })
    .expect("decode the compact matrix-column plane support")
    .expect("complete frame");
    assert_eq!(layout, PlaneSupportFrameLayout::MatrixColumns);
    let values = slots.get();
    assert!((values[9] - 18.0).abs() < 1.0e-12);
    assert!((values[10] - 2.1).abs() < 1.0e-12);
    assert_eq!(
        values[11].to_bits(),
        f64::from_bits(0x3fb9_9999_9999_99a0).to_bits()
    );

    let mut zero_origin_body = body[..39].to_vec();
    zero_origin_body.push(0x18);
    let (zero_slots, zero_layout) = crate::decode::with_service_context(|ctx| {
        decode_plane_support_local_system(
            ctx,
            &zero_origin_body,
            &ScalarCache::default(),
            &mut Vec::new(),
        )
    })
    .expect("decode the compact matrix-column plane support with a zero origin")
    .expect("complete zero-origin frame");
    assert_eq!(zero_layout, PlaneSupportFrameLayout::MatrixColumns);
    assert_eq!(&zero_slots.get()[..9], &values[..9]);
    assert_eq!(zero_slots.get()[11], 0.0);
}

#[test]
fn compact_rotation_frame_prefix_transposes_a_right_handed_basis() {
    let body = [0x18, 0x0f, 0x18, 0xe5, 0x10, 0xe4, 0x18, 0xe4, 0x2f, 0, 0];
    let (slots, consumed) =
        crate::scalar::decode_compact_rotation_frame_prefix(&body).expect("compact frame prefix");
    assert_eq!(consumed, 8);
    assert_eq!(
        slots.get()[..9],
        [0.0, 0.0, -1.0, 1.0, 0.0, 0.0, 0.0, -1.0, 0.0]
    );

    let mirrored = [0x0f, 0x18, 0xe5, 0x0f, 0x18, 0x18, 0x18, 0x10];
    assert!(crate::scalar::decode_compact_rotation_frame_prefix(&mirrored).is_none());
    let without_repeat = [0x18, 0x0f, 0x10, 0x0f, 0x0f, 0x0f, 0x0f, 0x10, 0x10];
    assert!(crate::scalar::decode_compact_rotation_frame_prefix(&without_repeat).is_none());
}

#[test]
fn cylinder_rotation_text_scalars_read_section_full_width_scalar() {
    let bytes = [0xed, 0xba, 0xa9, 0x68, 0xbb, 0xb8, 0xc6, 0x2c, 0x0b];
    let cache = ScalarCache::default();
    let (value, repeat, end) = decode_stateful_scalar_run(
        &bytes,
        0,
        None,
        &cache,
        StatefulScalarKind::CylinderRotation,
    )
    .expect("cylinder-rotation full-width scalar");
    assert_eq!((repeat, end), (1, 9));
    assert_eq!(value.to_bits(), 0xbaa9_68bb_b8c6_2c0b);
}

use super::{
    admitted_scalar_body, compact_inline_frame, decode_in_lane, decode_in_pcurve_lane,
    decode_in_row_lane, decode_in_surface_row_lane, decode_in_torus_row_lane,
    decode_plane_support_lane_variants, decode_plane_support_local_system, CompactFrameAxes,
    PlaneSupportFrameLayout, ScalarCache, POSITIONAL_SLOT_TABLE_WIDTH,
};

fn with_depth_limit<T>(
    bytes: &[u8],
    depth: u64,
    f: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> Result<T, cadmpeg_core::CodecError>,
) -> Result<T, cadmpeg_core::CodecError> {
    cadmpeg_core::decode::test_support::with_decode_context_over(
        bytes,
        |policy| policy.limits.max_recursion_depth = depth,
        f,
    )
}

#[track_caller]
fn assert_depth_refusal(
    bytes: &[u8],
    operation: &str,
    decode: impl Fn(&cadmpeg_core::decode::DecodeContext<'_>) -> Result<usize, cadmpeg_core::CodecError>,
) {
    assert_eq!(
        with_depth_limit(bytes, 2, &decode).expect("two recursive steps admitted"),
        0
    );
    assert_eq!(with_context(bytes, &decode).expect("decode admitted"), 0);
    let error = with_depth_limit(bytes, 1, &decode).expect_err("need minus one refuses");
    let cadmpeg_core::CodecError::ResourceLimit(limit) = error else {
        panic!("recursive resource refusal expected");
    };
    assert_eq!(
        limit.dimension,
        cadmpeg_core::decode::ResourceDimension::RecursionDepth
    );
    assert_eq!(limit.operation, operation);
    assert_eq!((limit.limit, limit.used, limit.additional), (1, 1, 1));
}

#[test]
fn inline_explicit_frame_refuses_recursive_depth_before_absent_candidate() {
    let bytes = [0xe4];
    let decode = |ctx: &cadmpeg_core::decode::DecodeContext<'_>| {
        super::decode_inline_non_plane_local_system_prefix(ctx, &bytes, &ScalarCache::default())
            .map(|found| found.explicit.len())
    };
    assert_depth_refusal(&bytes, "creo inline explicit frame depth", decode);
}

#[test]
fn inline_origin_refuses_recursive_depth_before_absent_candidate() {
    let bytes = [0x18];
    let decode = |ctx: &cadmpeg_core::decode::DecodeContext<'_>| {
        super::decode_inline_non_plane_origin_prefix(ctx, &bytes, 0, 0.0, &ScalarCache::default())
            .map(|origins| origins.readings.len())
    };
    assert_depth_refusal(&bytes, "creo inline origin depth", decode);
}

#[test]
fn plane_support_variants_refuses_recursive_depth_before_absent_candidate() {
    let bytes = [0xe4];
    let decode = |ctx: &cadmpeg_core::decode::DecodeContext<'_>| {
        super::decode_plane_support_lane_variants(ctx, &bytes, &ScalarCache::default())
            .map(|(frames, _)| frames.len())
    };
    assert_depth_refusal(&bytes, "creo plane support variants depth", decode);
}

#[test]
fn plane_support_lane_visit_cap_skips_the_frame_with_one_loss() {
    use super::PlaneSupportLaneCap;

    let mut body = vec![0x46, 0xe0, 0, 0, 0, 0, 0, 0];
    body.extend([0x18; 11]);
    let cache = ScalarCache::default();
    let (variants, capped) = crate::decode::with_service_context(|ctx| {
        decode_plane_support_lane_variants(ctx, &body, &cache)
    })
    .expect("the visit cap is not a decode failure");
    assert!(variants.is_empty());
    assert_eq!(capped, Some(PlaneSupportLaneCap::Visits));
    let mut losses = Vec::new();
    for _ in 0..2 {
        let decoded = crate::decode::with_service_context(|ctx| {
            decode_plane_support_local_system(ctx, &body, &cache, &mut losses)
        })
        .expect("the visit cap is not a decode failure");
        assert!(decoded.is_none());
    }
    assert_eq!(
        losses,
        [super::plane_support_variants_capped_loss(
            PlaneSupportLaneCap::Visits
        )]
    );
}

fn with_context<T>(
    bytes: &[u8],
    f: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy)
        .expect("the scalar fixture fits the root limit");
    f(&ctx)
}

#[test]
fn scalar_cache_keeps_first_image_order_and_refuses_a_tail_with_two_heads() {
    let bytes = [
        0x46, 0x08, 1, 2, 3, 4, 5, 6, 0x46, 0x09, 1, 2, 3, 4, 5, 6, 0x46, 0x08, 1, 2, 3, 4, 5, 6,
    ];
    let cache = ScalarCache::from_section(&bytes);
    assert_eq!(
        cache.entries,
        [
            f64::from_bits(0x4008_0102_0304_0506),
            f64::from_bits(0x4009_0102_0304_0506),
        ]
    );
    assert_eq!(cache.paired_byte_1(&[1, 2, 3, 4, 5, 6]), None);
}
#[test]
fn a_surface_row_lane_decode_advances_inside_the_body() {
    const SECOND: [u8; 12] = [
        0x00, 0x01, 0x0e, 0x73, 0x92, 0xa0, 0xbb, 0xda, 0xe0, 0xe3, 0xf1, 0xf8,
    ];
    let cache = ScalarCache::from_section(&[
        0x46, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x46, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16,
        0x17,
    ]);
    for opener in 0..=u8::MAX {
        for second in SECOND {
            for length in 1..12usize {
                let mut body = vec![opener];
                if length > 1 {
                    body.push(second);
                }
                body.extend(
                    (2..length).map(|index| u8::try_from(index).expect("fixture value fits u8")),
                );
                for offset in 0..body.len() {
                    for decode in [
                        decode_in_surface_row_lane,
                        decode_in_row_lane,
                        decode_in_lane,
                        decode_in_pcurve_lane,
                        decode_in_torus_row_lane,
                    ] {
                        if let Some((_, next)) = decode(&body, offset, &cache) {
                            assert!(
                                next > offset && next <= body.len(),
                                "opener {opener:#04x} second {second:#04x} \
                                 offset {offset} states {next} over {body:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn compact_plane_rotation_expands_repeats_and_preserves_all_axis_signs() {
    for u_axis in 0..3 {
        for v_axis in 0..3 {
            if u_axis == v_axis {
                continue;
            }
            for u_sign in [-1.0, 1.0] {
                for v_sign in [-1.0, 1.0] {
                    let mut u = [0.0; 3];
                    let mut v = [0.0; 3];
                    u[u_axis] = u_sign;
                    v[v_axis] = v_sign;
                    let n = <[f64; 3]>::from(
                        cadmpeg_ir::math::Vector3::from(u)
                            .cross(cadmpeg_ir::math::Vector3::from(v)),
                    );
                    let matrix: [f64; 9] = std::array::from_fn(|i| [u, v, n][i % 3][i / 3]);
                    let mut body = Vec::new();
                    let mut cursor = 0;
                    while cursor < matrix.len() {
                        let value = matrix[cursor];
                        body.push(if value == 1.0 {
                            0x0f
                        } else if value == -1.0 {
                            0x10
                        } else {
                            0x18
                        });
                        let repeats = matrix[cursor + 1..]
                            .iter()
                            .take(3)
                            .take_while(|next| **next == value)
                            .count();
                        if repeats > 0 {
                            body.push(0xe3 + u8::try_from(repeats).expect("at most three repeats"));
                        }
                        cursor += repeats + 1;
                    }
                    body.extend([0x2f, 0x00, 0x00, 0x2f, 0x10, 0x00, 0x2f, 0x20, 0x00]);
                    let expected = [
                        u[0], u[1], u[2], 0.0, 0.0, 0.0, v[0], v[1], v[2], 2.0, 4.0, 8.0,
                    ];
                    let decoded =
                        super::decode_compact_plane_rotation(&body, &ScalarCache::default())
                            .expect("compact rotation")
                            .expect("complete finite origin");
                    assert_eq!(decoded.get(), expected);
                    body.pop();
                    assert!(
                        super::decode_compact_plane_rotation(&body, &ScalarCache::default())
                            .expect("compact rotation")
                            .is_err()
                    );
                }
            }
        }
    }
}

#[test]
fn compact_frames_carry_a_right_handed_orthonormal_basis() {
    for axes in [
        CompactFrameAxes::XY,
        CompactFrameAxes::XZ,
        CompactFrameAxes::YX,
        CompactFrameAxes::YZ,
        CompactFrameAxes::ZX,
        CompactFrameAxes::ZY,
    ] {
        for reference_sign in [1.0, -1.0] {
            for axis_sign in [1.0, -1.0] {
                let values = compact_inline_frame(axes, reference_sign, axis_sign);
                let (axis, reference) = axes.axes();
                let axis = axis.index();
                let reference = reference.index();
                assert_eq!(values[reference], reference_sign);
                assert_eq!(values[6 + axis], axis_sign);
                let second: [f64; 3] = match values[3..6].try_into() {
                    Ok(second) => second,
                    Err(error) => panic!("compact frame has no second direction: {error}"),
                };
                assert_eq!(
                    second.iter().map(|value| value * value).sum::<f64>(),
                    1.0,
                    "{axes:?} second direction is not a unit vector"
                );
                assert_eq!(second[axis], 0.0);
                assert_eq!(second[reference], 0.0);
                assert_eq!(values[9..12], [0.0; 3]);
            }
        }
    }
}

#[test]
fn a_scalar_body_whose_values_start_past_the_payload_is_refused() {
    let payload = [0x8au8, 0x02, 0x03, 0x10, 0x11, 0x12];

    assert_eq!(admitted_scalar_body(&payload, payload.len() + 1, 1), None);
    assert_eq!(admitted_scalar_body(&payload, usize::MAX, 1), None);

    assert_eq!(
        admitted_scalar_body(&payload, payload.len(), 0),
        Some(&payload[payload.len()..])
    );
    assert_eq!(
        admitted_scalar_body(&payload, payload.len(), POSITIONAL_SLOT_TABLE_WIDTH),
        Some(&payload[payload.len()..])
    );
    assert_eq!(
        admitted_scalar_body(&payload, payload.len(), POSITIONAL_SLOT_TABLE_WIDTH + 1),
        None
    );
}

#[test]
fn curve_streams_read_one_quarter_with_replaced_low_bytes() {
    use super::{
        decode_stateful_scalar_run, sweep, two_chart_constant_literal, StatefulScalarKind,
    };
    let cache = ScalarCache::default();
    let one = [0x00, 0x0d, 0x0e];
    let expected = f64::from_bits(0x3fd0_0000_0000_000e);
    for kind in [
        StatefulScalarKind::CylinderRotation,
        StatefulScalarKind::Pcurve,
        StatefulScalarKind::LegacyTwoChart,
    ] {
        assert_eq!(
            decode_stateful_scalar_run(&one, 0, None, &cache, kind),
            Some((expected, 1, 3))
        );
        assert_eq!(
            decode_stateful_scalar_run(&one[..2], 0, None, &cache, kind),
            None
        );
    }
    assert_eq!(sweep::run(&one, 0, None, &cache), Some((expected, 1, 3)));
    assert_eq!(two_chart_constant_literal(&one, 0), Some((expected, 3)));

    let two = [0x01, 0x0d, 0x12, 0x34];
    let expected = f64::from_bits(0x3fd0_0000_0000_1234);
    assert_eq!(
        decode_stateful_scalar_run(&two, 0, None, &cache, StatefulScalarKind::Pcurve),
        Some((expected, 1, 4))
    );
    assert_eq!(two_chart_constant_literal(&two, 0), Some((expected, 4)));

    let tenth = [0x00, 0x0c, 0x9a];
    let expected_tenth = 0.1_f64;
    for kind in [
        StatefulScalarKind::CylinderRotation,
        StatefulScalarKind::Pcurve,
        StatefulScalarKind::LegacyTwoChart,
    ] {
        assert_eq!(
            decode_stateful_scalar_run(&tenth, 0, None, &cache, kind),
            Some((expected_tenth, 1, 3))
        );
        assert_eq!(
            decode_stateful_scalar_run(&tenth[..2], 0, None, &cache, kind),
            None
        );
    }
    assert_eq!(
        sweep::run(&tenth, 0, None, &cache),
        Some((expected_tenth, 1, 3))
    );
    assert_eq!(
        two_chart_constant_literal(&tenth, 0),
        Some((expected_tenth, 3))
    );
    let tenth_tweaked = [0x01, 0x0c, 0x95, 0xf0];
    let expected_tweaked = f64::from_bits(0x3fb9_9999_9999_95f0);
    assert_eq!(
        two_chart_constant_literal(&tenth_tweaked, 0),
        Some((expected_tweaked, 4))
    );
    assert_eq!(
        decode_stateful_scalar_run(&tenth_tweaked, 0, None, &cache, StatefulScalarKind::Pcurve),
        Some((expected_tweaked, 1, 4))
    );

    let four_byte = [0xeb, 0x3f, 0xf0, 0x00, 0x00];
    for kind in [
        StatefulScalarKind::Pcurve,
        StatefulScalarKind::LegacyTwoChart,
    ] {
        assert_eq!(
            decode_stateful_scalar_run(&four_byte, 0, None, &cache, kind),
            Some((1.0, 1, 5))
        );
        assert_eq!(
            decode_stateful_scalar_run(&four_byte[..4], 0, None, &cache, kind),
            None
        );
    }
    assert_eq!(
        decode_stateful_scalar_run(
            &[0xeb, 0x7f, 0xf0, 0x00, 0x00],
            0,
            None,
            &cache,
            StatefulScalarKind::LegacyTwoChart
        ),
        None
    );
    assert_eq!(sweep::run(&four_byte, 0, None, &cache), Some((1.0, 1, 5)));
    assert_eq!(sweep::run(&four_byte[..4], 0, None, &cache), None);
    assert_eq!(
        sweep::run(&[0xeb, 0x7f, 0xf0, 0x00, 0x00], 0, None, &cache),
        None
    );

    let eighth = [0x00, 0x03, 0xb0];
    let expected_eighth = f64::from_bits(0x3fc0_0000_0000_00b0);
    for kind in [
        StatefulScalarKind::CylinderRotation,
        StatefulScalarKind::Pcurve,
        StatefulScalarKind::LegacyTwoChart,
    ] {
        assert_eq!(
            decode_stateful_scalar_run(&eighth, 0, None, &cache, kind),
            Some((expected_eighth, 1, 3))
        );
        assert_eq!(
            decode_stateful_scalar_run(&eighth[..2], 0, None, &cache, kind),
            None
        );
    }
    assert_eq!(
        sweep::run(&eighth, 0, None, &cache),
        Some((expected_eighth, 1, 3))
    );
    assert_eq!(
        two_chart_constant_literal(&eighth, 0),
        Some((expected_eighth, 3))
    );
}

#[test]
fn a_high_cache_index_stays_a_section_scalar() {
    // `0x46` only as each image's opener, so the scan index is the loop index.
    let mut section = Vec::new();
    let tag = |index: u8| if index < 0x46 { index } else { index + 1 };
    for index in 0u8..=0xe5 {
        section.extend([0x46, tag(index), 0x10, 0x20, 0x30, 0x40, 0x50, 0x60]);
    }
    let cache = ScalarCache::from_section(&section);
    let at = |index: u8| f64::from_be_bytes([0x40, tag(index), 0x10, 0x20, 0x30, 0x40, 0x50, 0x60]);
    assert_eq!(cache.value(0xe5), Some(at(0xe5)));
    assert_eq!(cache.value(0xc0), Some(at(0xc0)));
    let body = [0x18, 0xe5, 0x0f];
    for decode in [
        decode_in_lane,
        decode_in_row_lane,
        decode_in_surface_row_lane,
    ] {
        assert_eq!(decode(&body, 0, &cache), Some((at(0xe5), 2)));
        assert_eq!(decode(&[0x18, 0xc0], 0, &cache), Some((at(0xc0), 2)));
        assert_eq!(decode(&[0x18, 0xe4], 0, &cache), Some((0.0, 1)));
        assert_eq!(decode(&[0x18, 0xe6], 0, &cache), Some((0.0, 1)));
        assert_eq!(decode(&[0x18, 0x80], 0, &cache), None);
    }
    assert_eq!(crate::psb::compact_int(&[0xe5, 0x0f], 0), None);
}

#[test]
fn pcurve_stream_reads_a4_ec_and_signed_angular_constants() {
    use super::{
        decode_stateful_scalar_run, revolution_frames, two_chart_constant_literal,
        StatefulScalarKind,
    };
    let cache = ScalarCache::default();

    let a4 = [0xa4, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00];
    let expected_a4 = f64::from_bits(0xbfc0_8000_0000_0000);
    assert_eq!(
        decode_stateful_scalar_run(&a4, 0, None, &cache, StatefulScalarKind::Pcurve),
        Some((expected_a4, 1, 7))
    );
    // Second-coordinate lane maps 0xa4 to 0xbf2b + 0xa4 = 0xbfcf per docs/formats/creo_prt.md:2230.
    assert_eq!(
        super::decode_tabulated_cylinder_second_coordinate(&a4, 0, &cache),
        Some((f64::from_bits(0xbfcf_8000_0000_0000), 7))
    );
    assert_eq!(
        decode_stateful_scalar_run(&a4[..6], 0, None, &cache, StatefulScalarKind::Pcurve),
        None
    );

    let ec = [0xec, 0xbf, 0xc0, 0x12, 0x34, 0x56, 0x00, 0x00];
    let expected_ec = f64::from_bits(0xbfc0_1234_5600_0000);
    assert_eq!(
        decode_stateful_scalar_run(&ec, 0, None, &cache, StatefulScalarKind::Pcurve),
        Some((expected_ec, 1, 8))
    );
    assert_eq!(
        decode_stateful_scalar_run(&ec[..7], 0, None, &cache, StatefulScalarKind::Pcurve),
        None
    );
    assert_eq!(
        decode_stateful_scalar_run(
            &[0xec, 0x7f, 0xf0, 0x00, 0x00, 0x00, 0x00, 0x00],
            0,
            None,
            &cache,
            StatefulScalarKind::Pcurve
        ),
        None
    );

    for (tag, expected) in [
        (0x11, std::f64::consts::PI),
        (0x12, std::f64::consts::FRAC_PI_2),
        (0x13, std::f64::consts::TAU),
        (0x14, 3.0 * std::f64::consts::FRAC_PI_2),
        (0x15, -std::f64::consts::PI),
        (0x16, -std::f64::consts::FRAC_PI_2),
        (0x17, -std::f64::consts::TAU),
    ] {
        assert_eq!(
            decode_stateful_scalar_run(&[tag], 0, None, &cache, StatefulScalarKind::Pcurve),
            Some((expected, 1, 1))
        );
    }

    let neg_pi_tweaked = [0x00, 0x15, 0x19];
    let expected_neg_pi = f64::from_bits(((-std::f64::consts::PI).to_bits() & !0xff) | 0x19);
    assert_eq!(
        decode_stateful_scalar_run(&neg_pi_tweaked, 0, None, &cache, StatefulScalarKind::Pcurve),
        Some((expected_neg_pi, 1, 3))
    );
    assert_eq!(
        decode_stateful_scalar_run(&[0x00, 0x15], 0, None, &cache, StatefulScalarKind::Pcurve),
        None
    );
    assert_eq!(
        two_chart_constant_literal(&[0x00, 0x17, 0x19], 0),
        Some((
            f64::from_bits(((-std::f64::consts::TAU).to_bits() & !0xff) | 0x19),
            3
        ))
    );
    assert_eq!(
        revolution_frames::parameter_literal(&[0x17], 0),
        Some((-std::f64::consts::TAU, 1))
    );
}

#[test]
fn rotation_plane_prefix_reads_dict_direction_columns_including_59_and_a4() {
    use super::rotation_plane_prefix;
    let cache = ScalarCache::default();
    let dict_bytes = |tag: u8, val: f64| -> Vec<u8> {
        let mut out = vec![tag];
        out.extend_from_slice(&val.to_be_bytes()[2..]);
        out
    };

    // Construct an exact unit vector with components in 0x3fcd (0x59) and 0xbfef (0xc2).
    let b = f64::from_be_bytes([0x3f, 0xcd, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    let a = -(1.0 - b * b).sqrt();
    assert_eq!(&a.to_be_bytes()[..2], &[0xbf, 0xef]);
    let mut body = Vec::new();
    body.extend(dict_bytes(0xc2, a));
    body.push(0x18);
    body.extend(dict_bytes(0x59, b));
    body.extend([0x18, 0x10, 0x18]);
    body.extend(dict_bytes(0x59, b));
    body.push(0x18);
    body.extend(dict_bytes(0x7a, -a));
    let (dirs, end) = rotation_plane_prefix(&body, &cache).expect("0x59/0xc2/0x7a rotation");
    assert_eq!(end, body.len());
    assert!((dirs[0] - a).abs() < 1e-12);
    assert!((dirs[2] - b).abs() < 1e-12);
    assert_eq!(dirs[4], -1.0);
    assert!((dirs[6] - b).abs() < 1e-12);
    assert!((dirs[8] + a).abs() < 1e-12);

    // Also verify 0xa4 maps to 0xbfc0 in rotation_plane_prefix.
    let neg_small = f64::from_be_bytes([0xbf, 0xc0, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00]);
    let a_small = -(1.0 - neg_small * neg_small).sqrt();
    assert_eq!(&a_small.to_be_bytes()[..2], &[0xbf, 0xef]);
    let mut body_a4 = Vec::new();
    body_a4.extend(dict_bytes(0xc2, a_small));
    body_a4.push(0x18);
    body_a4.extend(dict_bytes(0xa4, neg_small));
    body_a4.extend([0x18, 0x10, 0x18]);
    body_a4.extend(dict_bytes(0xa4, neg_small));
    body_a4.push(0x18);
    body_a4.extend(dict_bytes(0x7a, -a_small));
    let (dirs_a4, end_a4) = rotation_plane_prefix(&body_a4, &cache).expect("0xa4 rotation");
    assert_eq!(end_a4, body_a4.len());
    assert!((dirs_a4[2] - neg_small).abs() < 1e-12);

    // Non-orthonormal DICT frame must be rejected.
    let mut bad = body_a4;
    bad[1] ^= 0xff;
    assert!(rotation_plane_prefix(&bad, &cache).is_none());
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
    assert_eq!(values[11].to_bits(), 0x3fb9_9999_9999_99a0);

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
fn trailing_rank_reflected_plane_support_accepts_sub_tolerance_rounding() {
    let push_28 = |out: &mut Vec<u8>, value: f64| {
        let raw = value.to_be_bytes();
        assert_eq!(raw[0], 0x3f);
        out.push(0x28);
        out.extend_from_slice(&raw[1..]);
    };
    let y = 0.6_f64;
    let z = 0.8_f64;
    let mut body = vec![0x18];
    push_28(&mut body, y);
    push_28(&mut body, z);
    body.push(0x18);
    push_28(&mut body, z + 1.0e-12);
    push_28(&mut body, y - 1.0e-12);
    body.extend_from_slice(&[0x18, 0x18, 0xe4, 0x18, 0x18, 0x18]);
    let (slots, layout) = crate::decode::with_service_context(|ctx| {
        decode_plane_support_local_system(ctx, &body, &ScalarCache::default(), &mut Vec::new())
    })
    .expect("decode trailing-rank reflected plane support")
    .expect("sub-tolerance rounding must be admitted");
    assert_eq!(layout, PlaneSupportFrameLayout::SupportTriples);
    assert!((slots.get()[1] - y).abs() < 1.0e-12);
    assert!((slots.get()[2] - z).abs() < 1.0e-12);
    assert_eq!(slots.get()[6], 0.0);
    assert!((slots.get()[7] - z).abs() < 1.0e-12);
    assert!((slots.get()[8] + y).abs() < 1.0e-12);

    // A discrepancy beyond EPS_SUPPORT_FRAME_AGREEMENT must still be rejected.
    let mut bad = vec![0x18];
    push_28(&mut bad, y);
    push_28(&mut bad, z);
    bad.push(0x18);
    push_28(&mut bad, z + 1.0e-6);
    push_28(&mut bad, y - 1.0e-6);
    bad.extend_from_slice(&[0x18, 0x18, 0xe4, 0x18, 0x18, 0x18]);
    assert!(crate::decode::with_service_context(|ctx| {
        decode_plane_support_local_system(ctx, &bad, &ScalarCache::default(), &mut Vec::new())
    })
    .expect("decode out-of-tolerance trailing-rank reflected plane")
    .is_none());
}

#[test]
fn plane_support_rejects_non_orthogonal_primary_frame() {
    let push_28 = |out: &mut Vec<u8>, value: f64| {
        let raw = value.to_be_bytes();
        assert_eq!(raw[0], 0x3f);
        out.push(0x28);
        out.extend_from_slice(&raw[1..]);
    };
    // Compact 0x0f prefix with parallel (non-orthogonal) support triples.
    let mut compact_body = vec![0x0f];
    push_28(&mut compact_body, 0.8);
    push_28(&mut compact_body, 0.6);
    compact_body.push(0x18);
    push_28(&mut compact_body, 0.8);
    push_28(&mut compact_body, 0.6);
    compact_body.extend_from_slice(&[0x18, 0x18, 0x18, 0x18, 0x18, 0x18]);
    let compact = crate::decode::with_service_context(|ctx| {
        decode_plane_support_local_system(
            ctx,
            &compact_body,
            &ScalarCache::default(),
            &mut Vec::new(),
        )
    })
    .expect("compact non-orthogonal decode");
    assert!(
        compact.is_none(),
        "compact prefix must not return an invalid frame: {:?}",
        compact.map(|(_, l)| l)
    );

    // Non-compact prefix with zero valid lane variants.
    let mut non_compact = Vec::new();
    push_28(&mut non_compact, 0.8);
    push_28(&mut non_compact, 0.6);
    non_compact.push(0x18);
    push_28(&mut non_compact, 0.8);
    push_28(&mut non_compact, 0.6);
    non_compact.extend_from_slice(&[0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18]);
    let fallback = crate::decode::with_service_context(|ctx| {
        decode_plane_support_local_system(
            ctx,
            &non_compact,
            &ScalarCache::default(),
            &mut Vec::new(),
        )
    })
    .expect("non-compact non-orthogonal decode");
    assert!(
        fallback.is_none(),
        "zero-variant fallback must not return an invalid frame: {:?}",
        fallback.map(|(_, l)| l)
    );
}

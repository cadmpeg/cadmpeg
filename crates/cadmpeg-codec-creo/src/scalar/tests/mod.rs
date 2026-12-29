use super::{
    admitted_scalar_body, compact_inline_frame, decode_in_lane, decode_in_pcurve_lane,
    decode_in_row_lane, decode_in_surface_row_lane, decode_in_torus_row_lane,
    decode_plane_support_lane_variants, decode_plane_support_local_system, CompactFrameAxes,
    ScalarCache, POSITIONAL_SLOT_TABLE_WIDTH,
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
                let axis = axes.axis().index();
                let reference = axes.reference().index();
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

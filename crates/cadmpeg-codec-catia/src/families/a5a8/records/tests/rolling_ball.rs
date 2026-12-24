// SPDX-License-Identifier: Apache-2.0
//! Tails, gauges, and limit curves of rolling-ball records.

use super::*;

#[test]
fn rolling_ball_radius_reports_only_actual_rail_movement() {
    let mut jet = super::super::a5_freeform_curves(&a5_freeform_curve_stream())
        .pop()
        .expect("rolling-ball fixture");
    jet.sites[1].site = jet.sites[0].site.clone();
    let (_, unchanged) = jet
        .clone()
        .definition_at_radius(1.0)
        .expect("matching radius");
    assert_eq!(unchanged, 0.0);

    let radius = 1.000_000_2;
    let (definition, moved) = jet
        .clone()
        .definition_at_radius(radius)
        .expect("nearby radius");
    assert_eq!(moved, radius - 1.0);
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::RollingBallJet(
        stations,
    ) = definition
    else {
        panic!("rolling-ball definition");
    };
    let site = &stations.stations()[0].site;
    assert_eq!(site.first_limit.distance(site.center.get()), radius);
    assert_eq!(site.second_limit.distance(site.center.get()), radius);
    assert!(jet.definition_at_radius(1.001).is_none());
}

#[test]
fn a5_curve_parser_rejects_untyped_continuation() {
    let mut bytes = a5_freeform_curve_stream();
    bytes.extend(std::iter::repeat_n(0, 4097));
    let payload_len = u32::try_from(bytes.len() - 8).expect("test frame fits u32");
    bytes[3..7].copy_from_slice(&payload_len.to_le_bytes());

    assert!(crate::families::a5a8::records::a5_freeform_curves(&bytes).is_empty());
}

#[test]
fn a5_rolling_ball_tails_close_all_three_productions() {
    let original = a5_freeform_curve_stream();
    let tail_start = original.len() - 79;
    let mut no_map = original[tail_start..].to_vec();
    no_map[..8].copy_from_slice(&le_f64(0.25));
    no_map[8..16].copy_from_slice(&le_f64(0.75));
    let mut repeated = no_map.clone();
    repeated.extend_from_slice(&le_f64(2.0));
    let mut mapped = no_map[..57].to_vec();
    mapped.extend_from_slice(&[0x01, 0x01]);
    for value in [0.0, 1.0, 1.0, 1.0, 0.0, 0.0] {
        mapped.extend_from_slice(&le_f64(value));
    }
    mapped.extend_from_slice(&1u32.to_le_bytes());
    mapped.extend_from_slice(&no_map[63..]);
    mapped.extend_from_slice(&le_f64(2.0));
    assert_eq!(mapped.len(), 135);
    let mut mapped_zero_terminal = mapped.clone();
    mapped_zero_terminal[107..111].copy_from_slice(&0u32.to_le_bytes());
    let expected = crate::families::a5a8::records::a5_freeform_curves(&original).remove(0);
    for tail in [no_map, repeated, mapped, mapped_zero_terminal] {
        for width in 1..=3 {
            for marker in [vec![0x0c], vec![0x08, 0x05]] {
                let mut payload = original[8..11].to_vec();
                payload.extend_from_slice(&marker);
                payload.extend_from_slice(&original[12..tail_start]);
                payload.extend_from_slice(&tail);
                let mut bytes = vec![0xa4 + width, 0x03, 0x32];
                bytes.extend_from_slice(
                    &u32::try_from(payload.len())
                        .expect("test length")
                        .to_le_bytes(),
                );
                bytes.extend(std::iter::repeat_n(0x05, usize::from(width)));
                bytes.extend_from_slice(&payload);
                let [jet] = crate::families::a5a8::records::a5_freeform_curves(&bytes)
                    .try_into()
                    .expect("complete rolling-ball tail");
                assert_eq!(jet.sites, expected.sites);
            }
        }
    }
}

#[test]
fn a5_rolling_ball_extended_tail_admits_state_and_terminal() {
    let original = a5_freeform_curve_stream();
    let tail_start = original.len() - 79;
    for state in [0, 1] {
        let mut bytes = original.clone();
        bytes[tail_start + 60] = state;
        if state == 1 {
            bytes[tail_start + 71..tail_start + 79].copy_from_slice(&0.75f64.to_le_bytes());
        }
        bytes.extend_from_slice(&original[tail_start + 32..tail_start + 40]);
        bytes.extend_from_slice(&[0, 0]);
        let payload_len = u32::try_from(bytes.len() - 8).expect("test length");
        bytes[3..7].copy_from_slice(&payload_len.to_le_bytes());
        assert_eq!(
            crate::families::a5a8::records::a5_freeform_curves(&bytes).len(),
            1
        );
        let terminal = bytes.len() - 1;
        bytes[terminal] = 1;
        assert!(crate::families::a5a8::records::a5_freeform_curves(&bytes).is_empty());
    }
    let mut bytes = original.clone();
    bytes[tail_start + 59] = 1;
    bytes[tail_start + 60] = 1;
    bytes[tail_start + 63..tail_start + 71].copy_from_slice(&0.25f64.to_le_bytes());
    bytes[tail_start + 71..tail_start + 79].copy_from_slice(&0.75f64.to_le_bytes());
    bytes.extend_from_slice(&original[tail_start + 32..tail_start + 40]);
    bytes.extend_from_slice(&[0, 0]);
    let payload_len = u32::try_from(bytes.len() - 8).expect("test length");
    bytes[3..7].copy_from_slice(&payload_len.to_le_bytes());
    assert_eq!(
        crate::families::a5a8::records::a5_freeform_curves(&bytes).len(),
        1
    );
    bytes[tail_start + 60] = 0;
    let [inferred] = crate::families::a5a8::records::a5_freeform_curves(&bytes)
        .try_into()
        .expect("consistent non-owned tail kept");
    assert!(inferred.tail_flag_inferred);
    // A disagreeing inner-limit flag on an 89-byte form-5 tail keeps the
    // consistent tail on the owned path and marks flag_inferred.
    let mut owned_flag_mismatch = original.clone();
    owned_flag_mismatch[tail_start + 59] = 0;
    owned_flag_mismatch[tail_start + 60] = 1;
    owned_flag_mismatch[tail_start + 63..tail_start + 71].copy_from_slice(&0.25f64.to_le_bytes());
    owned_flag_mismatch[tail_start + 71..tail_start + 79].copy_from_slice(&0.75f64.to_le_bytes());
    owned_flag_mismatch.extend_from_slice(&original[tail_start + 32..tail_start + 40]);
    owned_flag_mismatch.extend_from_slice(&[0, 0]);
    let payload_len = u32::try_from(owned_flag_mismatch.len() - 8).expect("test length");
    owned_flag_mismatch[3..7].copy_from_slice(&payload_len.to_le_bytes());
    let records = crate::wire::records::consolidated_records(&owned_flag_mismatch);
    let jet =
        crate::families::a5a8::records::a5_owned_rolling_curves(&owned_flag_mismatch, &records)
            .next()
            .expect("consistent tail kept");
    assert!(jet.tail_flag_inferred);
    let mut refusal = crate::nurbs::LaneRefusals::new();
    refusal.push_rolling_tail_flag_inferred(jet.pos);
    assert!(refusal.take_notes().iter().any(
        |note| note.code == crate::loss::CatiaLossCode::GeometryRollingTailFlagInferred.kind()
    ));
    bytes[tail_start + 60] = 1;
    // A repeat scalar differing from current[4] on the 89-byte form-5 tail is rejected.
    let repeat_at = bytes.len() - 10;
    bytes[repeat_at..repeat_at + 8].copy_from_slice(&3.0f64.to_le_bytes());
    assert!(crate::families::a5a8::records::a5_freeform_curves(&bytes).is_empty());
}

#[test]
fn a5_rolling_ball_tail_flags_a_u_limit_inside_the_knots() {
    let original = a5_freeform_curve_stream();
    let tail_start = original.len() - 79;
    let mut bytes = original.clone();
    for (offset, value) in [(0, 0.25), (8, 0.75), (63, 0.25), (71, 0.75)] {
        bytes[tail_start + offset..tail_start + offset + 8].copy_from_slice(&le_f64(value));
    }
    bytes[tail_start + 59] = 1;
    bytes[tail_start + 60] = 1;
    let expected = crate::families::a5a8::records::a5_freeform_curves(&original).remove(0);
    let [jet] = crate::families::a5a8::records::a5_freeform_curves(&bytes)
        .try_into()
        .expect("one jet with an inner U range");
    assert_eq!(jet.sites, expected.sites);
    // A maximal range below the current range is no form of this tail.
    bytes[tail_start + 71..tail_start + 79].copy_from_slice(&le_f64(0.5));
    assert!(crate::families::a5a8::records::a5_freeform_curves(&bytes).is_empty());
}

#[test]
fn a5_rolling_ball_tail_refuses_truncation_and_invalid_lanes() {
    let original = a5_freeform_curve_stream();
    let tail_start = original.len() - 79;
    for length in 0..79 {
        let mut bytes = original[..tail_start + length].to_vec();
        let payload_len = u32::try_from(bytes.len() - 8).expect("test length");
        bytes[3..7].copy_from_slice(&payload_len.to_le_bytes());
        assert!(crate::families::a5a8::records::a5_freeform_curves(&bytes).is_empty());
    }
    for (offset, value) in [
        (0, -1.0),
        (8, 2.0),
        (16, 2.0),
        (24, 3.0),
        (32, 0.0),
        (41, 1.0),
        (49, 1.0),
        (63, 0.5),
        (71, 0.5),
    ] {
        let mut bytes = original.clone();
        bytes[tail_start + offset..tail_start + offset + 8].copy_from_slice(&le_f64(value));
        assert!(crate::families::a5a8::records::a5_freeform_curves(&bytes).is_empty());
    }
    for offset in [0, 8, 16, 24, 32, 41, 49, 63, 71] {
        let mut bytes = original.clone();
        bytes[tail_start + offset..tail_start + offset + 8].copy_from_slice(&le_f64(f64::NAN));
        assert!(crate::families::a5a8::records::a5_freeform_curves(&bytes).is_empty());
    }
    for offset in [40, 57, 58, 59, 60, 61, 62] {
        let mut bytes = original.clone();
        bytes[tail_start + offset] = 0x02;
        assert!(crate::families::a5a8::records::a5_freeform_curves(&bytes).is_empty());
    }
}

#[test]
fn owned_rolling_ball_uses_the_terminal_transverse_gauge() {
    let bytes = a5_freeform_curve_stream();
    let mut tail = bytes[bytes.len() - 79..].to_vec();
    tail[24..32].copy_from_slice(&le_f64(1.0));
    tail[49..57].copy_from_slice(&le_f64(1.0));
    tail.extend(le_f64(2.0));
    tail.extend([0, 0]);
    assert_eq!(
        super::super::a5_rolling_ball_tail(&tail, 2, [0.0, 1.0], true),
        Some(((2.0, None), false))
    );
    assert_eq!(
        super::super::a5_rolling_ball_tail(&tail, 2, [0.0, 1.0], false),
        None
    );
    tail[63..71].copy_from_slice(&le_f64(0.25));
    assert_eq!(
        super::super::a5_rolling_ball_tail(&tail, 2, [0.0, 1.0], true),
        Some(((2.0, None), true))
    );
    tail[59] = 1;
    assert_eq!(
        super::super::a5_rolling_ball_tail(&tail, 2, [0.0, 1.0], true),
        Some(((2.0, None), false))
    );
    tail[63..71].copy_from_slice(&le_f64(0.0));
    assert_eq!(
        super::super::a5_rolling_ball_tail(&tail, 2, [0.0, 1.0], true),
        Some(((2.0, None), true))
    );
    tail[63..71].copy_from_slice(&le_f64(0.25));
    tail[79..87].copy_from_slice(&le_f64(3.0));
    assert_eq!(
        super::super::a5_rolling_ball_tail(&tail, 2, [0.0, 1.0], true),
        Some(((3.0, None), false))
    );
    tail[79..87].copy_from_slice(&le_f64(0.0));
    assert_eq!(
        super::super::a5_rolling_ball_tail(&tail, 2, [0.0, 1.0], true),
        None
    );
}

#[test]
fn owned_rolling_ball_doubled_span_retains_the_reference_gauge_decodes_sites() {
    let bytes = a5_freeform_curve_stream();
    let mut tail = bytes[bytes.len() - 79..].to_vec();
    tail[24..32].copy_from_slice(&le_f64(4.0));
    tail[49..57].copy_from_slice(&le_f64(4.0));
    tail[57] = 0x01;
    tail.extend(le_f64(2.0));
    tail.extend([0, 0]);
    assert_eq!(
        super::super::a5_rolling_ball_tail(&tail, 2, [0.0, 1.0], true),
        Some(((2.0, Some(4.0)), false))
    );
    assert_eq!(
        super::super::a5_rolling_ball_tail(&tail, 2, [0.0, 1.0], false),
        None
    );
    tail[79..87].copy_from_slice(&le_f64(4.0));
    assert_eq!(
        super::super::a5_rolling_ball_tail(&tail, 2, [0.0, 1.0], true),
        None
    );
}

#[test]
fn rolling_ball_construction_radius_admits_small_rail_correction() {
    let positions = |second_radius| {
        [
            1.0,
            0.0,
            0.0,
            0.0,
            second_radius,
            0.0,
            0.0,
            0.0,
            0.0,
            std::f64::consts::FRAC_PI_2,
        ]
        .map(|value| super::super::FiniteReal::new(value).expect("finite station"))
    };
    let (site, shift) = super::super::project_rolling_ball_rails(positions(1.000_001), 1.0)
        .expect("rail correction");
    assert!((site.limit2.distance(site.center.get()) - 1.0).abs() < 1e-12);
    assert!((shift - 0.000_001).abs() < 1e-12);
    assert!(super::super::project_rolling_ball_rails(positions(1.00001), 1.0).is_none());
}

#[test]
fn owned_rolling_ball_scalar_map_uses_the_terminal_span_decodes_sites() {
    let bytes = a5_freeform_curve_stream();
    let original_tail = &bytes[bytes.len() - 79..];
    let mut tail = original_tail[..57].to_vec();
    tail[24..32].copy_from_slice(&le_f64(1.0));
    tail[49..57].copy_from_slice(&le_f64(1.0));
    tail.extend([0x01, 0x01]);
    for value in [0.0, 1.0, 1.0, 1.0, 0.0, 0.0] {
        tail.extend(le_f64(value));
    }
    tail.extend(0u32.to_le_bytes());
    tail.extend_from_slice(&original_tail[63..]);
    tail.extend(le_f64(1.0));
    tail.extend([0, 0]);
    assert_eq!(
        super::super::a5_rolling_ball_tail(&tail, 2, [0.0, 1.0], true),
        Some(((1.0, Some(1.0)), false))
    );
    assert_eq!(
        super::super::a5_rolling_ball_tail(&tail, 2, [0.0, 1.0], false),
        None
    );
    *tail.last_mut().expect("terminal") = 1;
    assert_eq!(
        super::super::a5_rolling_ball_tail(&tail, 2, [0.0, 1.0], true),
        None
    );
}

#[test]
fn a5_rolling_ball_scalar_tail_refuses_invalid_jet_and_terminal() {
    let original = a5_freeform_curve_stream();
    let tail_start = original.len() - 79;
    let mut bytes = original[..tail_start + 57].to_vec();
    bytes.extend_from_slice(&[0x01, 0x01]);
    for value in [0.0, 1.0, 1.0, 1.0, 0.0, 0.0] {
        bytes.extend_from_slice(&le_f64(value));
    }
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&original[tail_start + 63..]);
    bytes.extend_from_slice(&le_f64(2.0));
    let payload_len = u32::try_from(bytes.len() - 8).expect("test length");
    bytes[3..7].copy_from_slice(&payload_len.to_le_bytes());
    assert_eq!(
        crate::families::a5a8::records::a5_freeform_curves(&bytes).len(),
        1
    );
    for offset in (59..107).step_by(8).chain(std::iter::once(127)) {
        let mut invalid = bytes.clone();
        invalid[tail_start + offset..tail_start + offset + 8].copy_from_slice(&le_f64(f64::NAN));
        assert!(crate::families::a5a8::records::a5_freeform_curves(&invalid).is_empty());
    }
    bytes[tail_start + 107..tail_start + 111].copy_from_slice(&2u32.to_le_bytes());
    assert!(crate::families::a5a8::records::a5_freeform_curves(&bytes).is_empty());
}

#[test]
fn a5_curve_parser_accepts_frame_bounded_site_count() {
    let curves = crate::families::a5a8::records::a5_freeform_curves(
        &a5_freeform_curve_stream_with_count(4097),
    );
    assert_eq!(curves.len(), 1);
    assert_eq!(curves[0].knots().len(), 4097);
    assert_eq!(curves[0].sites.len(), 4097);
}

#[test]
fn rolling_ball_limit_curves_reproduce_stored_endpoint_sites() {
    let [jet] = crate::families::a5a8::records::a5_freeform_curves(&a5_freeform_curve_stream())
        .try_into()
        .expect("one rolling-ball jet");
    for second_limit in [false, true] {
        let curve = crate::families::a5a8::records::rolling_ball_limit_curve(
            &jet,
            second_limit,
            &mut crate::nurbs::LaneRefusals::new(),
        )
        .expect("exact limiting curve");
        let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
        let expected = [jet.sites.first().unwrap(), jet.sites.last().unwrap()].map(|sample| {
            let point = if second_limit {
                sample.site.limit2
            } else {
                sample.site.limit1
            };
            point.get()
        });
        let knots = jet.knots();
        assert_eq!(
            cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &geometry,
                knots[0]
            )
            .map(cadmpeg_ir::units::FinitePoint3::get),
            Ok(expected[0])
        );
        assert_eq!(
            cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &geometry,
                knots[1]
            )
            .map(cadmpeg_ir::units::FinitePoint3::get),
            Ok(expected[1])
        );
    }
}

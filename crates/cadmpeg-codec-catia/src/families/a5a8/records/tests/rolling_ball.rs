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

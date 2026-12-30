// SPDX-License-Identifier: Apache-2.0
use super::super::*;
use cadmpeg_ir::eval::admission::EvaluationAdmission;

#[test]
fn a_range_trims_a_plane_curve_exactly() {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let quarter = |scale: f64| {
        NurbsCurve::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point3::new(scale, 0.0, 0.0),
                Point3::new(scale, scale, 0.0),
                Point3::new(0.0, scale, 0.0),
            ],
            Some(vec![1.0, half, 1.0]),
            false,
        )
        .expect("quarter circle")
    };
    let point = |curve: &NurbsCurve, parameter: f64| {
        eval::decode::curve_point(
            EvaluationAdmission::Standard,
            &CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve.clone())),
            parameter,
        )
        .expect("evaluate")
        .get()
    };
    let curve = quarter(1.0e4);
    let trimmed = apply_explicit_range_to_3d_curve(curve.clone(), Some([0.2, 0.7])).expect("trim");
    assert_eq!(trimmed.degree(), 2);
    assert_eq!(trimmed.knots().as_slice(), [0.2, 0.2, 0.2, 0.7, 0.7, 0.7]);
    for step in 0..=10 {
        let parameter = 0.2 + 0.05 * f64::from(step);
        let parameter = parameter.min(0.7);
        assert!(point(&trimmed, parameter).distance(point(&curve, parameter)) < 1.0e-10);
    }
    assert!(apply_explicit_range_to_3d_curve(curve, Some([0.2, 1.7])).is_none());
}

#[test]
fn b2_30_skips_05_result_lead_and_avoids_double_offset_via_0x31_cache() {
    let mut stream_no_cache = vec![0xb2, 0x03, 0x27, 3, 0x05, 0x08, 0xef, 0x1d];
    let mut p30 = vec![0x05, 0x05];
    p30.extend_from_slice(&5.0_f64.to_le_bytes());
    p30.push(0x01);
    for v in [0.0_f64, 1.0, 0.0, 1.0] {
        p30.extend_from_slice(&v.to_le_bytes());
    }
    stream_no_cache.extend([0xb2, 0x03, 0x30, u8::try_from(p30.len()).unwrap(), 0x05]);
    stream_no_cache.extend_from_slice(&p30);
    let recs1 = crate::wire::records::consolidated_records(&stream_no_cache);
    let journal1 = AllocationJournal::new(&recs1);
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let plane1 = resolve_b2_plane(&stream_no_cache, &[], &journal1, &recs1[1], 0, &mut refusal)
        .expect("b2 03 30 resolves plane skipping 0x05");
    assert!((plane1.origin().get().z - 5.0).abs() < 1.0e-9);

    let mut stream_with_cache = vec![0xb2, 0x03, 0x27, 3, 0x05, 0x08, 0xef, 0x1d];
    let mut p30_with_cache = vec![0x03, 0x05];
    p30_with_cache.extend_from_slice(&5.0_f64.to_le_bytes());
    p30_with_cache.push(0x01);
    for v in [0.0_f64, 1.0, 0.0, 1.0] {
        p30_with_cache.extend_from_slice(&v.to_le_bytes());
    }
    stream_with_cache.extend([
        0xb2,
        0x03,
        0x30,
        u8::try_from(p30_with_cache.len()).unwrap(),
        0x05,
    ]);
    stream_with_cache.extend_from_slice(&p30_with_cache);
    let mut p31 = vec![0x09];
    p31.extend_from_slice(&5.0_f64.to_le_bytes());
    for v in [0.0_f64, 0.0, 1.0, 1.0] {
        p31.extend_from_slice(&v.to_le_bytes());
    }
    stream_with_cache.extend([0xb2, 0x03, 0x31, u8::try_from(p31.len()).unwrap(), 0x05]);
    stream_with_cache.extend_from_slice(&p31);
    let recs2 = crate::wire::records::consolidated_records(&stream_with_cache);
    let journal2 = AllocationJournal::new(&recs2);
    let plane2 = resolve_b2_plane(
        &stream_with_cache,
        &[],
        &journal2,
        &recs2[1],
        0,
        &mut refusal,
    )
    .expect("b2 03 30 with 0x31 cache");
    assert!((plane2.origin().get().z - 5.0).abs() < 1.0e-9);
}

#[test]
fn u32_a34_refuses_a_knot_count_beyond_the_payload() {
    let mut bytes = Vec::new();
    bytes.extend(3_u32.to_le_bytes());
    bytes.extend(0x4000_0000_u32.to_le_bytes());
    bytes.push(0x04);
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let surface = crate::test_support::with_service_context(|ctx| {
        super::super::u32_nurbs_surface(ctx, &bytes, 0, &mut refusal)
    });
    assert!(surface.expect("no resource error").is_none());
}

#[test]
fn u32_a34_implied_interiors_above_degree3_charge_a_loss_except_degree5() {
    fn frame(v_degree: u32, v_knots: &[f64], v_poles: usize, explicit: Option<&[u32]>) -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend_from_slice(&5_u32.to_le_bytes());
        payload.extend_from_slice(&2_u32.to_le_bytes());
        payload.push(0x04);
        for knot in [0.0_f64, 10.0] {
            payload.extend_from_slice(&knot.to_le_bytes());
        }
        payload.push(0x01);
        payload.extend_from_slice(&v_degree.to_le_bytes());
        payload.extend_from_slice(
            &u32::try_from(v_knots.len())
                .expect("knot count")
                .to_le_bytes(),
        );
        payload.push(0x04);
        for knot in v_knots {
            payload.extend_from_slice(&knot.to_le_bytes());
        }
        if let Some(multiplicities) = explicit {
            payload.push(0x00);
            for multiplicity in multiplicities {
                payload.extend_from_slice(&multiplicity.to_le_bytes());
            }
        } else {
            payload.push(0x01);
        }
        payload.extend_from_slice(&[0x00, 0x00]);
        for index in 0..6 * v_poles {
            let u = f64::from(u32::try_from(index / v_poles).expect("u index"));
            let v = f64::from(u32::try_from(index % v_poles).expect("v index"));
            for value in [u, v, 0.0] {
                payload.extend_from_slice(&value.to_le_bytes());
            }
        }
        let last_span = u16::try_from(v_knots.len() - 1).expect("span count");
        for ordinal in [1, 1, 1, last_span] {
            payload.extend_from_slice(&ordinal.to_le_bytes());
        }
        let v_end = v_knots[v_knots.len() - 1] - v_knots[v_knots.len() - 2];
        for value in [0.0_f64, 10.0, 0.0, v_end, 1.0, 0.0, 1.0, 0.0] {
            payload.extend_from_slice(&value.to_le_bytes());
        }
        payload.extend_from_slice(&[0x00; 76]);
        payload.extend_from_slice(&[0xfe, 0xff, 0xfe, 0xff]);
        let mut record = vec![0xa5, 0x03, 0x34];
        record.extend_from_slice(
            &u32::try_from(payload.len())
                .expect("payload length fits in u32")
                .to_le_bytes(),
        );
        record.push(0x05);
        record.extend_from_slice(&payload);
        record
    }

    fn decode(bytes: &[u8]) -> (Option<NurbsSurface>, crate::nurbs::LaneRefusals) {
        let records = crate::wire::records::consolidated_records(bytes);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(bytes, &arena, &policy)
            .expect("test context");
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let surface =
            super::super::decode_u32_nurbs_surface(&ctx, bytes, &[], &records[0], &mut refusal)
                .expect("no resource error");
        (surface, refusal)
    }

    let (surface, mut refusal) = decode(&frame(4, &[0.0, 1.0, 3.0], 7, None));
    let surface = surface.expect("degree-4 multi-span surface");
    assert_eq!(surface.u_degree(), 5);
    assert_eq!(surface.v_degree(), 4);
    assert_eq!((surface.u_count(), surface.v_count()), (6, 7));
    assert_eq!(
        surface.v_knots().as_slice(),
        &[0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 3.0, 3.0, 3.0, 3.0, 3.0]
    );
    let code = crate::loss::CatiaLossCode::GeometryNurbsDegree4InteriorInferred
        .note("")
        .code;
    let notes = refusal.take_notes();
    assert!(notes.iter().any(|note| note.code == code));
    assert_eq!(notes.len(), 1);

    let (single, mut single_refusal) = decode(&frame(4, &[0.0, 3.0], 5, None));
    let single = single.expect("single-span degree-4 surface");
    assert_eq!(single.v_count(), 5);
    assert!(single_refusal.take_notes().is_empty());

    let (clamped, mut clamped_refusal) = decode(&frame(4, &[0.0, 1.0, 3.0], 6, None));
    assert!(clamped.is_none());
    assert!(clamped_refusal.take_notes().is_empty());

    let (explicit, mut explicit_refusal) = decode(&frame(4, &[0.0, 1.0, 3.0], 7, Some(&[5, 2, 5])));
    let explicit = explicit.expect("explicit degree-4 multiplicities");
    assert_eq!(explicit.v_count(), 7);
    assert!(explicit_refusal.take_notes().is_empty());

    let (high, mut high_refusal) = decode(&frame(7, &[0.0, 1.0, 3.0], 13, None));
    let high = high.expect("degree-7 multi-span surface");
    assert_eq!((high.v_degree(), high.v_count()), (7, 13));
    let codes = high_refusal
        .take_notes()
        .into_iter()
        .map(|note| note.code)
        .collect::<Vec<_>>();
    assert_eq!(
        codes,
        [crate::loss::CatiaLossCode::GeometryNurbsInteriorMultiplicityInferred.kind()]
    );
}

#[test]
fn exact_isocurve_matches_a_bicubic_rational_patch() {
    use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
    use cadmpeg_ir::geometry::nurbs::{
        NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis, WeightedPole3,
    };
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::scalar::NonZeroReal;

    const TOL: f64 = 1.0e-11;
    let u_knots = vec![0.0, 0.0, 0.0, 0.0, 10.0, 10.0, 10.0, 10.0];
    let v_knots = vec![-6.0, -6.0, -6.0, -6.0, 6.0, 6.0, 6.0, 6.0];
    let mut rows = Vec::new();
    for i in 0..4 {
        let mut row = Vec::new();
        let u_val = f64::from(i) * (10.0 / 3.0);
        for j in 0..4 {
            let v_val = -6.0 + f64::from(j) * 4.0;
            let z = 0.05 * u_val * u_val - 0.1 * v_val * v_val + 0.02 * u_val * v_val;
            let w = 1.0 + 0.15 * f64::from((i + j) % 3);
            row.push(WeightedPole3 {
                point: Point3::new(u_val, v_val, z),
                weight: NonZeroReal::new(w).expect("positive weight"),
            });
        }
        rows.push(row);
    }
    let surface = NurbsSurface::new(
        NurbsSurfaceAxis::new(3, u_knots, false),
        NurbsSurfaceAxis::new(3, v_knots, false),
        NurbsPoleGrid::Rational { rows },
        false,
    )
    .expect("bicubic rational patch");

    let iso_u = crate::nurbs::exact_isocurve(&surface, [[2.0, -2.5], [8.5, -2.5]], [2.0, 8.5])
        .expect("trimmed u iso-curve");
    assert_eq!(iso_u.degree(), 3);
    let iso_u_geom = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(iso_u));
    for step in 0..=8 {
        let u = 2.0 + (8.5 - 2.0) * (f64::from(step) / 8.0);
        let p_curve = eval::decode::curve_point(EvaluationAdmission::Standard, &iso_u_geom, u)
            .expect("iso u point")
            .get();
        let p_surf =
            eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, &surface, u, -2.5)
                .expect("surface point")
                .get();
        assert!(
            p_curve.distance(p_surf) < TOL,
            "constant-v iso mismatch at u={u}: {}",
            p_curve.distance(p_surf)
        );
    }

    let iso_v = crate::nurbs::exact_isocurve(&surface, [[6.0, -4.0], [6.0, 3.0]], [-4.0, 3.0])
        .expect("trimmed v iso-curve");
    assert_eq!(iso_v.degree(), 3);
    let iso_v_geom = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(iso_v));
    for step in 0..=8 {
        let v = -4.0 + 7.0 * (f64::from(step) / 8.0);
        let p_curve = eval::decode::curve_point(EvaluationAdmission::Standard, &iso_v_geom, v)
            .expect("iso v point")
            .get();
        let p_surf =
            eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, &surface, 6.0, v)
                .expect("surface point")
                .get();
        assert!(
            p_curve.distance(p_surf) < TOL,
            "constant-u iso mismatch at v={v}: {}",
            p_curve.distance(p_surf)
        );
    }

    let turned = crate::nurbs::exact_isocurve(&surface, [[6.0, 3.0], [6.0, -4.0]], [10.0, 24.0])
        .expect("a line that runs against the surface parameter");
    let turned = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(turned));
    for step in 0..=8 {
        let fraction = f64::from(step) / 8.0;
        let at = |geometry, t| {
            eval::decode::curve_point(EvaluationAdmission::Standard, geometry, t)
                .expect("iso v point")
                .get()
        };
        let forward = at(&iso_v_geom, 3.0 - 7.0 * fraction);
        assert!(at(&turned, 10.0 + 14.0 * fraction).distance(forward) < TOL);
    }
}

#[test]
fn decode_b2_spatial_circle_arc_and_revolve_into_hemisphere() {
    use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    const TOL: f64 = 1.0e-11;
    let radius = 6.0_f64;
    let center = Point3::new(10.0, -4.0, 2.0);
    let mut payload = Vec::with_capacity(112);
    for v in [
        center.x,
        center.y,
        center.z,
        0.0,
        0.0,
        1.0,
        1.0,
        0.0,
        0.0,
        radius,
        0.0,
        std::f64::consts::PI * radius,
        1.0,
        -std::f64::consts::FRAC_PI_2 * radius,
    ] {
        payload.extend_from_slice(&v.to_le_bytes());
    }
    let arc = super::super::decode_b2_spatial_circle_arc(&payload, None).expect("decoded B_0f arc");
    assert_eq!(arc.degree(), 2);
    assert_eq!(arc.control_points().len(), 5);

    let arc_geom = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(arc.clone()));
    let mid_arc = eval::decode::curve_point(
        EvaluationAdmission::Standard,
        &arc_geom,
        std::f64::consts::FRAC_PI_2 * radius,
    )
    .expect("arc midpoint")
    .get();
    assert!(mid_arc.distance(Point3::new(center.x + radius, center.y, center.z)) < TOL);

    let half_turn = [std::f64::consts::PI, std::f64::consts::TAU];
    let turn = RationalArc::circular(half_turn, half_turn).expect("half a turn");
    let hemi = NurbsSurface::revolved(&arc, center, UnitVector3::Z_AXIS, turn, false)
        .expect("revolved hemisphere");
    let apex = eval::decode::nurbs_surface_point(
        EvaluationAdmission::Standard,
        &hemi,
        std::f64::consts::FRAC_PI_2 * radius,
        1.5 * std::f64::consts::PI,
    )
    .expect("hemisphere apex")
    .get();
    assert!(apex.distance(Point3::new(center.x, center.y - radius, center.z)) < TOL);
}

fn winding_ball(
    count: u16,
    growth: f64,
) -> cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition {
    use cadmpeg_ir::geometry::blends::{
        RollingBallJetDerivative, RollingBallJetSite, RollingBallJetStation, RollingBallJetStations,
    };
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::scalar::FiniteReal;
    use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

    const FREQUENCY: f64 = 0.02;
    const OPENING: f64 = 1.6;
    let (side, depth) = (0.5 * OPENING).sin_cos();
    let point = |x, y, z| FinitePoint3::new(Point3::new(x, y, z)).expect("finite point");
    let vector = |x, y, z| {
        let [x, y, z] = [x, y, z].map(|value| FiniteReal::new(value).expect("finite value"));
        FiniteVector3::from_components(x, y, z)
    };
    let stations = (0..count)
        .map(|index| {
            let u = f64::from(index) * 2.5;
            let (sin, cos) = (FREQUENCY * u).sin_cos();
            let (y, dy, ddy) = (
                10.0 * sin,
                10.0 * FREQUENCY * cos,
                -10.0 * FREQUENCY * FREQUENCY * sin,
            );
            let radius = 5.0 + growth * u;
            let bend = vector(0.0, ddy, 0.0);
            RollingBallJetStation {
                knot: FiniteReal::new(u).expect("knot"),
                multiplicity: 6,
                site: RollingBallJetSite {
                    first_limit: point(u, y - radius * side, radius * (1.0 - depth)),
                    second_limit: point(u, y + radius * side, radius * (1.0 - depth)),
                    center: point(u, y, radius),
                    angle: FiniteReal::new(OPENING).expect("angle"),
                    first_derivative: RollingBallJetDerivative {
                        first_limit: vector(1.0, dy - growth * side, growth * (1.0 - depth)),
                        second_limit: vector(1.0, dy + growth * side, growth * (1.0 - depth)),
                        center: vector(1.0, dy, growth),
                        angle: FiniteReal::ZERO,
                    },
                    second_derivative: RollingBallJetDerivative {
                        first_limit: bend,
                        second_limit: bend,
                        center: bend,
                        angle: FiniteReal::ZERO,
                    },
                },
            }
        })
        .collect();
    ProceduralSurfaceDefinition::RollingBallJet(
        RollingBallJetStations::from_parts(5, stations).expect("valid rolling-ball stations"),
    )
}

#[test]
fn rolling_balls_with_few_and_many_stations_have_a_fitted_surface() {
    for (count, growth) in [(120_u16, 0.0), (1200, 0.0), (1200, 0.001)] {
        let ball = winding_ball(count, growth);
        let variable_radius = growth != 0.0;
        let fitted = super::super::rolling_ball_form(&ball, variable_radius)
            .unwrap_or_else(|| panic!("{count} stations and growth {growth} have no fit"));
        let end = f64::from(count - 1) * 2.5;
        for step in 0..=37 {
            let u = end * (f64::from(step) / 37.0);
            let section = eval::jet_section::rolling_ball_jet_section(&ball, u, variable_radius)
                .expect("section of the rolling ball");
            for v in [0.0, 0.1, 0.35, 0.5, 0.77, 1.0] {
                let exact = section.point(v).expect("exact point").get();
                let approximate =
                    eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, &fitted, u, v)
                        .expect("fitted point")
                        .get();
                let error = exact.distance(approximate);
                assert!(error <= 0.0005, "{count} {growth} at {u} {v}: {error}");
            }
        }
    }
}

#[test]
fn u32_a34_non_positive_weight_and_closed_axis_are_reported() {
    let build = |rational_weight: Option<f64>, tail_end: [u8; 4]| {
        let mut payload = Vec::new();
        for word in [1_u32, 2] {
            payload.extend_from_slice(&word.to_le_bytes());
        }
        payload.push(0x04);
        for k in [0.0_f64, 1.0] {
            payload.extend_from_slice(&k.to_le_bytes());
        }
        payload.push(0x01);
        for word in [1_u32, 2] {
            payload.extend_from_slice(&word.to_le_bytes());
        }
        payload.push(0x04);
        for k in [0.0_f64, 1.0] {
            payload.extend_from_slice(&k.to_le_bytes());
        }
        payload.push(0x01);
        payload.extend_from_slice(if rational_weight.is_some() {
            &[0x01, 0x00]
        } else {
            &[0x00, 0x00]
        });
        for i in 0..4 {
            for v in [f64::from(i / 2), f64::from(i % 2), 0.0] {
                payload.extend_from_slice(&v.to_le_bytes());
            }
        }
        if let Some(weight) = rational_weight {
            for w in [1.0_f64, weight, 1.0, 1.0] {
                payload.extend_from_slice(&w.to_le_bytes());
            }
        }
        for o in [1_u16, 1, 1, 1] {
            payload.extend_from_slice(&o.to_le_bytes());
        }
        for v in [0.0_f64, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0] {
            payload.extend_from_slice(&v.to_le_bytes());
        }
        payload.extend_from_slice(&[0x00; 76]);
        payload.extend_from_slice(&tail_end);
        let mut record = vec![0xa5, 0x03, 0x34];
        record.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
        record.push(0x05);
        record.extend_from_slice(&payload);
        record
    };
    for bad in [0.0, f64::NAN] {
        let bytes = build(Some(bad), [0xfe, 0xff, 0xfe, 0xff]);
        let records = crate::wire::records::consolidated_records(&bytes);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &policy)
                .expect("ctx");
        let mut refusal = crate::nurbs::LaneRefusals::new();
        let surface =
            super::super::decode_u32_nurbs_surface(&ctx, &bytes, &[], &records[0], &mut refusal)
                .expect("ok");
        assert!(surface.is_none());
        assert!(
            refusal.note_count() > 0,
            "zero or non-finite weight {bad} must record a refusal"
        );
    }
    let neg_bytes = build(Some(-1.0), [0xfe, 0xff, 0xfe, 0xff]);
    let neg_records = crate::wire::records::consolidated_records(&neg_bytes);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&neg_bytes, &arena, &policy)
            .expect("ctx");
    let mut neg_refusal = crate::nurbs::LaneRefusals::new();
    let neg_surface = super::super::decode_u32_nurbs_surface(
        &ctx,
        &neg_bytes,
        &[],
        &neg_records[0],
        &mut neg_refusal,
    )
    .expect("ok")
    .expect("marked u32le A_34 surface accepts negative finite weight");
    assert_eq!(
        neg_surface.weights().map(|rows| rows[0][1].get()),
        Some(-1.0)
    );
    assert_eq!(neg_refusal.note_count(), 0);
    let closed_bytes = build(None, [0x00, 0x00, 0xfe, 0xff]);
    let records = crate::wire::records::consolidated_records(&closed_bytes);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&closed_bytes, &arena, &policy)
            .expect("ctx");
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let surface =
        super::super::decode_u32_nurbs_surface(&ctx, &closed_bytes, &[], &records[0], &mut refusal)
            .expect("ok")
            .expect("surface");
    assert!(
        surface.u_periodic() || refusal.note_count() > 0,
        "closed-axis marker [0x00, 0x00] must be kept or reported"
    );
}

#[test]
fn u32_a34_refuses_a_non_finite_pole_with_a_loss() {
    let mut payload = Vec::new();
    for (degree, knots) in [(1_u32, [0.0_f64, 1.0]), (1_u32, [0.0_f64, 1.0])] {
        payload.extend_from_slice(&degree.to_le_bytes());
        payload.extend_from_slice(&2_u32.to_le_bytes());
        payload.push(0x04);
        for knot in knots {
            payload.extend_from_slice(&knot.to_le_bytes());
        }
        payload.push(0x01);
    }
    payload.extend_from_slice(&[0x00, 0x00]);
    for index in 0..4 {
        let x = if index == 0 { f64::NAN } else { 1.0 };
        for value in [x, 0.0_f64, 0.0_f64] {
            payload.extend_from_slice(&value.to_le_bytes());
        }
    }
    for ordinal in [1_u16, 1, 1, 1] {
        payload.extend_from_slice(&ordinal.to_le_bytes());
    }
    for value in [0.0_f64, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&[0x00; 76]);
    payload.extend_from_slice(&[0xfe, 0xff, 0xfe, 0xff]);
    let mut record = vec![0xa5, 0x03, 0x34];
    record.extend_from_slice(&u32::try_from(payload.len()).expect("len").to_le_bytes());
    record.push(0x05);
    record.extend_from_slice(&payload);
    let records = crate::wire::records::consolidated_records(&record);
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let surface = crate::test_support::with_service_context(|ctx| {
        super::super::decode_u32_nurbs_surface(ctx, &record, &[], &records[0], &mut refusal)
    })
    .expect("ok");
    assert!(surface.is_none());
    assert!(refusal.note_count() > 0);
}

#[test]
fn lift_pcurve_on_cylinder_constant_v_is_exact_circle() {
    use cadmpeg_ir::geometry::analytic::CylinderSurface;
    use cadmpeg_ir::geometry::pcurve::LinePcurve;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::scalar::PositiveLength;
    let cylinder = CylinderSurface::new(
        FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("origin"),
        OrthonormalFrame3::completing(
            UnitVector3::new(Vector3::new(1.0, 0.0, 0.0)).expect("x"),
            UnitVector3::new(Vector3::new(0.0, 1.0, 0.0)).expect("y"),
        )
        .expect("frame"),
        PositiveLength::new(10.0).expect("radius"),
    );
    let surface = SolvedSurfaceGeometry::Cylinder(cylinder);
    let line = LinePcurve::try_new(Point2::new(0.0, 3.0), Point2::new(1.0, 0.0)).expect("line");
    let pcurve = PcurveGeometry::Line(line);
    let range = [0.0, std::f64::consts::FRAC_PI_2];
    let interior = 0.127 * std::f64::consts::FRAC_PI_2;
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let (curve, fit_tolerance) = crate::test_support::with_service_context(|ctx| {
        super::super::lift_pcurve_to_3d(
            ctx,
            &pcurve,
            &surface,
            &ConsolidatedCarrierChart::Identity,
            range,
            &mut refusal,
        )
    })
    .expect("ok")
    .expect("lifted");
    assert!(
        fit_tolerance.is_some(),
        "conic NURBS lift must report fit tolerance rather than claiming exact angle preservation"
    );
    let lifted_at = eval::decode::curve_point(
        EvaluationAdmission::Standard,
        &CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
        interior,
    )
    .expect("lifted interior")
    .get();
    let expected_at =
        eval::decode::surface_point(EvaluationAdmission::Standard, &surface, interior, 3.0)
            .expect("surface interior")
            .get();
    assert!(
        lifted_at.distance(expected_at) < 1.0e-3,
        "fitted NURBS lift diverged at interior parameter: {}",
        lifted_at.distance(expected_at)
    );

    for reversed in [false, true] {
        let spec = super::super::exact_analytic_conic_isoline(
            &pcurve,
            &surface,
            &ConsolidatedCarrierChart::Identity,
            range,
        )
        .expect("conic isoline");
        let (geom, iso_range, iso_pcurve) = spec
            .into_curve_and_pcurve(reversed)
            .expect("exact circle and pcurve");
        assert!(matches!(geom, SolvedCurveGeometry::Circle(_)));
        let s = iso_range[0] + 0.127 * (iso_range[1] - iso_range[0]);
        let curve_pt = eval::decode::curve_point(
            EvaluationAdmission::Standard,
            &CurveGeometry::Solved(geom),
            s,
        )
        .expect("circle interior")
        .get();
        let uv = eval::decode::pcurve_uv(EvaluationAdmission::Standard, &iso_pcurve, s)
            .expect("pcurve interior")
            .get();
        let surf_pt =
            eval::decode::surface_point(EvaluationAdmission::Standard, &surface, uv.u, uv.v)
                .expect("surface at pcurve interior")
                .get();
        assert!(
            curve_pt.distance(surf_pt) < 1.0e-10,
            "exact conic isoline and pcurve disagreed at interior s={s} (reversed={reversed}): {}",
            curve_pt.distance(surf_pt)
        );
    }
}

#[test]
fn lift_chart_curve_to_3d_falls_back_to_one_micron_tolerance() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    let plane = PlaneSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("plane");
    let surface = SolvedSurfaceGeometry::Plane(plane);
    let (curve, fit_tolerance) = crate::test_support::with_service_context(|ctx| {
        super::super::lift_chart_curve_to_3d(
            ctx,
            [0.0, 1.0],
            &[],
            |t| {
                // High-frequency 0.00075 mm ripple fails 0.0005 mm within span cap, passes 0.001 mm.
                let y = 0.00075 * (std::f64::consts::TAU * 600.0 * t).sin();
                Ok(Some([t, y]))
            },
            &surface,
            &ConsolidatedCarrierChart::Identity,
        )
    })
    .expect("ok")
    .expect("fallback fit succeeded");
    let err = fit_tolerance.expect("reported fit tolerance");
    assert!(
        err > super::super::DIRECTRIX_FIT_TOLERANCE_MM && err <= 0.001,
        "expected fallback fit error in (0.0005, 0.001], got {err}"
    );
    assert!(curve.degree() >= 1);
}

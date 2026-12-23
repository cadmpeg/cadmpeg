// SPDX-License-Identifier: Apache-2.0
use super::super::*;
use super::b2_frame;
use cadmpeg_ir::geometry::analytic::CylinderSurface;

#[test]
fn bitmask_plane_decodes_canonical_and_omitted_origin_layouts() {
    const TEST_TOLERANCE: f64 = 1.0e-12;
    let xy = decode_bitmask_plane(&[0x08, 0xef, 0x1d]).expect("canonical XY plane");
    assert!((xy.origin().get().distance(Point3::new(0.0, 0.0, 0.0))) < TEST_TOLERANCE);
    assert!((xy.frame().axis().as_raw().z - 1.0).abs() < TEST_TOLERANCE);

    let yz = decode_bitmask_plane(&[0x08, 0xdf, 0x1b]).expect("canonical YZ plane");
    assert!((yz.frame().axis().as_raw().x - 1.0).abs() < TEST_TOLERANCE);

    let mut bounded = vec![0xe4, 0x31];
    for value in [10.0_f64, 20.0, 1.0, 1.0, -5.0, 5.0, -10.0, 10.0] {
        bounded.extend_from_slice(&value.to_le_bytes());
    }
    let plane = decode_bitmask_plane(&bounded).expect("bounded omitted-x plane");
    assert!((plane.origin().get().x).abs() < TEST_TOLERANCE);
    assert!((plane.origin().get().y - 10.0).abs() < TEST_TOLERANCE);
    assert!((plane.origin().get().z - 20.0).abs() < TEST_TOLERANCE);
    assert!((plane.frame().axis().as_raw().y - 1.0).abs() < TEST_TOLERANCE);
}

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
    // A refit of a circle this large leaves an error that the test can see.
    let curve = quarter(1.0e4);
    let (trimmed, tolerance) =
        apply_explicit_range_to_3d_curve(curve.clone(), Some([0.2, 0.7])).expect("trim");
    assert_eq!(tolerance, None);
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
fn extrude_nurbs_curve_produces_exact_tensor_surface() {
    let curve = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0)],
        None,
        false,
    )
    .expect("line nurbs");
    let surface =
        extrude_nurbs_curve(&curve, UnitVector3::Z_AXIS, [0.0, 5.0]).expect("extruded surface");
    assert_eq!(surface.u_degree(), 1);
    assert_eq!(surface.v_degree(), 1);
    assert_eq!(surface.u_count(), 2);
    assert_eq!(surface.v_count(), 2);
}

#[test]
fn decode_u32_bspline_pcurve_reads_quintic_two_knot_segment() {
    const TEST_TOLERANCE: f64 = 1.0e-12;
    let mut payload = vec![0x05, 0x00, 0x00];
    payload.extend_from_slice(&5_u32.to_le_bytes());
    payload.extend_from_slice(&2_u32.to_le_bytes());
    payload.push(0x04);
    for knot in [0.0_f64, 2.0_f64] {
        payload.extend_from_slice(&knot.to_le_bytes());
    }
    payload.push(0x01);
    for i in 0..6 {
        payload.extend_from_slice(&(f64::from(i)).to_le_bytes());
        payload.extend_from_slice(&(f64::from(i) * 2.0).to_le_bytes());
    }
    let mut frame = vec![
        0xb2,
        0x03,
        0x21,
        u8::try_from(payload.len()).expect("payload length fits in u8"),
        0x05,
    ];
    frame.extend_from_slice(&payload);
    let records = crate::wire::records::consolidated_records(&frame);
    assert_eq!(records.len(), 1);
    let (support_ref, nurbs, range) =
        super::super::decode_u32_bspline_pcurve_in_sources(&frame, &[], &records[0])
            .expect("decoded 0x21 pcurve");
    assert_eq!(support_ref.value, 1);
    assert_eq!(nurbs.degree(), 5);
    assert_eq!(nurbs.control_points().len(), 6);
    assert!((range[0] - 0.0).abs() < TEST_TOLERANCE);
    assert!((range[1] - 2.0).abs() < TEST_TOLERANCE);
}

#[test]
fn b2_30_skips_05_result_lead_and_avoids_double_offset_via_0x31_cache() {
    // Build contiguous journal:
    // [0] addr 1: b2 03 27 unbounded XY plane (08 ef 1d)
    // [1] addr 2: b2 03 31 offset cache of addr 1 (backward dist 1 -> 0x05) with d=5.0
    // [2] addr 3: b2 03 30 offset wrapper: result=0x05 (unresolved or addr+1), support=backward 2 (0x09)
    // Test 1: result=0x05 is unresolved -> falls back to support=0x09 (addr 1), applies d=5.0 ONCE (z=5.0).
    let mut stream_no_cache = vec![0xb2, 0x03, 0x27, 3, 0x05, 0x08, 0xef, 0x1d];
    let mut p30 = vec![0x05, 0x05]; // result=0x05 (unresolved), support=0x05 (backward 1 -> addr 1)
    p30.extend_from_slice(&5.0_f64.to_le_bytes());
    p30.push(0x01);
    for v in [0.0_f64, 1.0, 0.0, 1.0] {
        p30.extend_from_slice(&v.to_le_bytes());
    }
    stream_no_cache.extend([0xb2, 0x03, 0x30, u8::try_from(p30.len()).unwrap(), 0x05]);
    stream_no_cache.extend_from_slice(&p30);
    let recs1 = crate::wire::records::consolidated_records(&stream_no_cache);
    let journal1 = AllocationJournal::new(&recs1);
    let b2_planes1: HashMap<_, _> = b2_plane_carriers_from_records(&stream_no_cache, &recs1)
        .into_iter()
        .map(|c| (c.pos, c))
        .collect();
    let b2_offsets1: HashMap<_, _> = b2_offset_supports_from_records(&stream_no_cache, &recs1)
        .into_iter()
        .map(|o| (o.pos, o))
        .collect();
    let plane1 = resolve_b2_plane(
        &stream_no_cache,
        &[],
        &journal1,
        &recs1[1],
        &b2_planes1,
        &b2_offsets1,
        0,
    )
    .expect("b2 03 30 resolves plane skipping 0x05");
    assert!((plane1.origin().get().z - 5.0).abs() < 1.0e-9);

    // Test 2: b2 03 30 followed by b2 03 31 cache (result=0x03 -> addr 3) must NOT double-offset to 10.0.
    let mut stream_with_cache = vec![0xb2, 0x03, 0x27, 3, 0x05, 0x08, 0xef, 0x1d];
    let mut p30_with_cache = vec![0x03, 0x05]; // result=0x03 (owned child 0 -> addr 3), support=0x05 (addr 1)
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
    let mut p31 = vec![0x09]; // base=backward 2 (addr 1)
    p31.extend_from_slice(&5.0_f64.to_le_bytes());
    for v in [0.0_f64, 0.0, 1.0, 1.0] {
        p31.extend_from_slice(&v.to_le_bytes());
    }
    stream_with_cache.extend([0xb2, 0x03, 0x31, u8::try_from(p31.len()).unwrap(), 0x05]);
    stream_with_cache.extend_from_slice(&p31);
    let recs2 = crate::wire::records::consolidated_records(&stream_with_cache);
    let journal2 = AllocationJournal::new(&recs2);
    let b2_planes2: HashMap<_, _> = b2_plane_carriers_from_records(&stream_with_cache, &recs2)
        .into_iter()
        .map(|c| (c.pos, c))
        .collect();
    let b2_offsets2: HashMap<_, _> = b2_offset_supports_from_records(&stream_with_cache, &recs2)
        .into_iter()
        .map(|o| (o.pos, o))
        .collect();
    let plane2 = resolve_b2_plane(
        &stream_with_cache,
        &[],
        &journal2,
        &recs2[1],
        &b2_planes2,
        &b2_offsets2,
        0,
    )
    .expect("b2 03 30 with 0x31 cache");
    assert!((plane2.origin().get().z - 5.0).abs() < 1.0e-9);
}

#[test]
fn analytic_cylinder_directrix_recharts_arc_length_u_by_radius() {
    let radius = 10.0;
    let cyl = CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        radius,
    )
    .expect("cylinder");
    // Native arc-length U goes from 0 to 10 (= 1.0 radian on R=10) at V=0.
    let pcurve = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)],
            None,
            false,
        )
        .expect("line pcurve"),
    };
    let mut refusal = crate::nurbs::LaneRefusals::default();
    let (lifted, tol) = lift_pcurve_with_chart_to_3d(
        &pcurve,
        &SolvedSurfaceGeometry::Cylinder(cyl),
        &ConsolidatedCarrierChart::Cylinder { radius },
        [0.0, 1.0],
        &mut refusal,
    )
    .expect("lifted cylinder directrix");
    assert!(tol.is_some());
    let p_end = eval::decode::curve_point(
        EvaluationAdmission::Standard,
        &CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(lifted)),
        1.0,
    )
    .expect("end point")
    .get();
    // 1.0 radian on R=10 is (10*cos(1), 10*sin(1), 0)
    assert!((p_end.x - 10.0 * 1.0_f64.cos()).abs() < 1.0e-3);
    assert!((p_end.y - 10.0 * 1.0_f64.sin()).abs() < 1.0e-3);
}

#[test]
fn recover_missing_plane_normals_marks_zero_thickness_fallback_inferred() {
    let mut brep = Vec::new();
    // One 00 33 32 plane record with target=7 at +14, 10 f32 bounds, sign=+1:
    // tag=7 (3B), 0x00, 0x00, len=0x0002 (2B BE), 00 33 32 (3B) -> marker_pos=5, +3 = 8: 10 f32s + 1B sign
    let mut rec = vec![7, 0, 0, 0, 2, 0x00, 0x33, 0x32];
    // Wait: standard_face_bounds reads marker + 3 for plane; let's verify with StandardSurfaceRecord::Analytic directly
    // by crafting bounds for a pocket floor at z=5 (part center z=5 -> sign +1):
    for v in [0.0_f32, 0.0, 5.0, 2.0, 2.0, 0.0, 0.0, 0.0, 5.0, 3.0] {
        rec.extend_from_slice(&v.to_le_bytes());
    }
    rec.push(0x01);
    brep.extend_from_slice(&rec);
    let surface_records = [StandardSurfaceRecord::Analytic(
        crate::families::standard::records::SurfacePrefix {
            pos: 5,
            target: 7,
            kind: AnalyticSurfaceKind::Plane,
        },
    )];
    let mut normals = HashMap::new();
    let mut inferred = HashSet::new();
    let empty_journal = AllocationJournal::with_sources(&[], &[], &[]);
    recover_missing_plane_normals(
        &[],
        &[],
        &[],
        &empty_journal,
        &unique_5f_carriers(&[], &[], &[], &empty_journal),
        (&brep, &surface_records),
        (&mut normals, &mut inferred),
    );
    assert!(normals.contains_key(&7));
    assert!(inferred.contains(&7));
}

#[test]
fn offset_analytic_surface_shifts_along_exact_unit_normal() {
    use cadmpeg_ir::geometry::analytic::{
        ConeSurface, CylinderSurface, PlaneSurface, SphereSurface, TorusSurface,
    };
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
    use cadmpeg_ir::math::Vector3;

    const TOL: f64 = 1.0e-9;
    let dist = 2.5;
    let origin = Point3::new(1.0, -2.0, 3.0);
    let z = Vector3::new(0.0, 0.0, 1.0);
    let x = Vector3::new(1.0, 0.0, 0.0);

    let plane = SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(origin, z, x).expect("plane"));
    let Some(SolvedSurfaceGeometry::Plane(off_plane)) =
        super::super::offset_analytic_surface(&plane, dist)
    else {
        panic!("plane offset");
    };
    assert!((off_plane.origin().get().z - (origin.z + dist)).abs() < TOL);

    let cyl = SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(origin, z, x, 10.0).expect("cylinder"),
    );
    let Some(SolvedSurfaceGeometry::Cylinder(off_cyl)) =
        super::super::offset_analytic_surface(&cyl, dist)
    else {
        panic!("cylinder offset");
    };
    assert!((off_cyl.radius().get() - 12.5).abs() < TOL);

    let sph =
        SolvedSurfaceGeometry::Sphere(SphereSurface::try_new(origin, z, x, 10.0).expect("sphere"));
    let Some(SolvedSurfaceGeometry::Sphere(off_sph)) =
        super::super::offset_analytic_surface(&sph, -dist)
    else {
        panic!("sphere offset");
    };
    assert!((off_sph.radius().get() - 7.5).abs() < TOL);

    let tor = SolvedSurfaceGeometry::Torus(
        TorusSurface::try_new(origin, z, x, 20.0, 5.0).expect("torus"),
    );
    let Some(SolvedSurfaceGeometry::Torus(off_tor)) =
        super::super::offset_analytic_surface(&tor, dist)
    else {
        panic!("torus offset");
    };
    assert!((off_tor.major_radius().get() - 20.0).abs() < TOL);
    assert!((off_tor.minor_radius().get() - 7.5).abs() < TOL);

    let half = std::f64::consts::FRAC_PI_6;
    let cone = SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(origin, z, x, 4.0, 1.0, half).expect("cone"),
    );
    let Some(SolvedSurfaceGeometry::Cone(off_cone)) =
        super::super::offset_analytic_surface(&cone, dist)
    else {
        panic!("cone offset");
    };
    assert!((off_cone.origin().get().z - (origin.z - dist / half.sin())).abs() < TOL);

    let ell_cone = SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(origin, z, x, 4.0, 1.5, half).expect("elliptical cone"),
    );
    assert!(super::super::offset_analytic_surface(&ell_cone, dist).is_none());
}

#[test]
fn compact_0x16_decodes_shifted_single_span_and_multispan_polynomial_curves() {
    // Single-span degree-5 B_16 curve with shifted knots [10.0, 25.0] and terminal-span tail [0.0, 15.0].
    let mut payload = vec![0x15, 0x09, 0x0c];
    for k in [10.0_f64, 25.0] {
        payload.extend_from_slice(&k.to_le_bytes());
    }
    payload.push(0x01);
    for i in 0..6 {
        payload.extend_from_slice(&(f64::from(i) * 3.0).to_le_bytes());
        payload.extend_from_slice(&0.0_f64.to_le_bytes());
        payload.extend_from_slice(&5.0_f64.to_le_bytes());
    }
    payload.extend_from_slice(&[0x05, 0x05]);
    for v in [0.0_f64, 15.0, 1.0, 0.0] {
        payload.extend_from_slice(&v.to_le_bytes());
    }
    payload.extend_from_slice(&[0x00, 0x07]);
    let mut frame = vec![
        0xb2,
        0x03,
        0x16,
        u8::try_from(payload.len()).expect("payload length fits in u8"),
        0x05,
    ];
    frame.extend_from_slice(&payload);
    let records = crate::wire::records::consolidated_records(&frame);
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let curve = super::super::decode_compact_nurbs_curve(&frame, &[], &records[0], &mut refusal)
        .expect("decoded shifted B_16 curve");
    assert_eq!(curve.degree(), 5);
    assert_eq!(curve.control_points().len(), 6);
    assert!(refusal.take_notes().is_empty());

    // Multi-span degree-5 A_16 curve with 4 knots [0, 10, 20, 22] and terminal-span tail [0.0, 2.0].
    let mut a_payload = vec![0x15, 0x11, 0x0c];
    for k in [0.0_f64, 10.0, 20.0, 22.0] {
        a_payload.extend_from_slice(&k.to_le_bytes());
    }
    a_payload.push(0x01);
    for i in 0..12 {
        a_payload.extend_from_slice(&(f64::from(i)).to_le_bytes());
        a_payload.extend_from_slice(&(f64::from(i) * 0.5).to_le_bytes());
        a_payload.extend_from_slice(&0.0_f64.to_le_bytes());
    }
    a_payload.extend_from_slice(&[0x05, 0x0d]);
    for v in [0.0_f64, 2.0, 1.0, 0.0] {
        a_payload.extend_from_slice(&v.to_le_bytes());
    }
    a_payload.extend_from_slice(&[0x00, 0x07]);
    let mut a_frame = vec![0xa5, 0x03, 0x16];
    a_frame.extend_from_slice(
        &u32::try_from(a_payload.len())
            .expect("payload length fits in u32")
            .to_le_bytes(),
    );
    a_frame.push(0x05);
    a_frame.extend_from_slice(&a_payload);
    let a_records = crate::wire::records::consolidated_records(&a_frame);
    let a_curve =
        super::super::decode_compact_nurbs_curve(&a_frame, &[], &a_records[0], &mut refusal)
            .expect("decoded multi-span A_16 curve");
    assert_eq!(a_curve.degree(), 5);
    assert_eq!(a_curve.control_points().len(), 12);
    assert!(refusal.take_notes().is_empty());
}

#[test]
fn uncompressed_axis_mask_plane_decodes_full_and_elided_zero_axes() {
    const TOL: f64 = 1.0e-12;
    // Full 73-byte plane (mask 0xc0): u=(1,0,0), v=(0,1,0) -> normal +Z.
    let mut full = Vec::new();
    for v in [10.0_f64, 20.0, 30.0] {
        full.extend_from_slice(&v.to_le_bytes());
    }
    full.push(0xc0);
    for v in [1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0] {
        full.extend_from_slice(&v.to_le_bytes());
    }
    let plane = super::super::decode_uncompressed_axis_mask_plane(&full).expect("73-byte plane");
    assert!(plane.origin().get().distance(Point3::new(10.0, 20.0, 30.0)) < TOL);
    assert!((plane.frame().axis().as_raw().z - 1.0).abs() < TOL);

    // Elided 49-byte plane (mask 0xf1: ux, vy, vz omitted): u=(0, 0.6, -0.8), v=(-1, 0, 0).
    let mut elided = Vec::new();
    for v in [1.0_f64, 2.0, 3.0] {
        elided.extend_from_slice(&v.to_le_bytes());
    }
    elided.push(0xf1);
    for v in [0.6_f64, -0.8, -1.0] {
        elided.extend_from_slice(&v.to_le_bytes());
    }
    let plane2 = super::super::decode_uncompressed_axis_mask_plane(&elided).expect("49-byte plane");
    let n = plane2.frame().axis().as_raw();
    assert!(n.x.abs() < TOL);
    assert!((n.y - 0.8).abs() < TOL);
    assert!((n.z - 0.6).abs() < TOL);

    // Bounded 105-byte plane (mask 0x40: all 6 axis components + 4 UV bounds).
    let mut bounded = full.clone();
    bounded[24] = 0x40;
    for b in [0.0_f64, 100.0, 0.0, 50.0] {
        bounded.extend_from_slice(&b.to_le_bytes());
    }
    assert_eq!(bounded.len(), 105);
    let plane3 =
        super::super::decode_uncompressed_axis_mask_plane(&bounded).expect("105-byte plane");
    assert!(
        plane3
            .origin()
            .get()
            .distance(Point3::new(10.0, 20.0, 30.0))
            < TOL
    );
    assert!((plane3.frame().axis().as_raw().z - 1.0).abs() < TOL);
}

#[test]
fn u32_a34_decodes_polynomial_rational_and_explicit_multiplicity_surfaces() {
    // Build a degree (1, 1) rational 2x2 u32le A_34 surface with explicit V multiplicities.
    let mut payload = Vec::new();
    // U axis: deg=1, distinct=2, marker=0x04, knots=[0.0, 10.0], mult_mode=0x01
    payload.extend_from_slice(&1_u32.to_le_bytes());
    payload.extend_from_slice(&2_u32.to_le_bytes());
    payload.push(0x04);
    for k in [0.0_f64, 10.0] {
        payload.extend_from_slice(&k.to_le_bytes());
    }
    payload.push(0x01);
    // V axis: deg=1, distinct=2, marker=0x00 + first active knot 0, knots=[0.0, 5.0], mult_mode=0x00, mults=[2, 2]
    payload.extend_from_slice(&1_u32.to_le_bytes());
    payload.extend_from_slice(&2_u32.to_le_bytes());
    payload.push(0x00);
    payload.extend_from_slice(&0_u32.to_le_bytes());
    for k in [0.0_f64, 5.0] {
        payload.extend_from_slice(&k.to_le_bytes());
    }
    payload.push(0x00);
    payload.extend_from_slice(&2_u32.to_le_bytes());
    payload.extend_from_slice(&2_u32.to_le_bytes());
    // Mode: rational [1, 0]
    payload.extend_from_slice(&[0x01, 0x00]);
    for p in [
        [0.0_f64, 0.0, 0.0],
        [0.0, 5.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 5.0, 1.0],
    ] {
        for c in p {
            payload.extend_from_slice(&c.to_le_bytes());
        }
    }
    for w in [1.0_f64, 1.0, 1.0, 1.0] {
        payload.extend_from_slice(&w.to_le_bytes());
    }
    // 152-byte tail: [1,1,1,1] u16 + [0,10,0,5,1,0,1,0] f64 + 76 zero bytes + fe ff fe ff
    for h in [1_u16, 1, 1, 1] {
        payload.extend_from_slice(&h.to_le_bytes());
    }
    for v in [0.0_f64, 10.0, 0.0, 5.0, 1.0, 0.0, 1.0, 0.0] {
        payload.extend_from_slice(&v.to_le_bytes());
    }
    payload.extend_from_slice(&[0x00; 76]);
    payload.extend_from_slice(&[0xfe, 0xff, 0xfe, 0xff]);

    let mut frame = vec![0xa5, 0x03, 0x34];
    frame.extend_from_slice(
        &u32::try_from(payload.len())
            .expect("payload length fits in u32")
            .to_le_bytes(),
    );
    frame.push(0x05);
    frame.extend_from_slice(&payload);
    let records = crate::wire::records::consolidated_records(&frame);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&frame, &arena, &policy)
        .expect("test context");
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let surf = super::super::decode_u32_nurbs_surface(&ctx, &frame, &[], &records[0], &mut refusal)
        .expect("no resource error")
        .expect("decoded u32le A_34 surface");
    assert_eq!(surf.u_degree(), 1);
    assert_eq!(surf.v_degree(), 1);
    assert_eq!(surf.u_count(), 2);
    assert_eq!(surf.v_count(), 2);
    assert!(refusal.take_notes().is_empty());

    // Sub-domain parameters [2, 8, 0, 5] on [0, 10] x [0, 5] knots keep the surface and emit loss.
    let sub_start = payload.len() - 152 + 8;
    let mut sub_payload = payload.clone();
    for (idx, val) in [2.0_f64, 8.0, 0.0, 5.0].into_iter().enumerate() {
        sub_payload[sub_start + idx * 8..sub_start + (idx + 1) * 8]
            .copy_from_slice(&val.to_le_bytes());
    }
    let mut sub_frame = vec![0xa5, 0x03, 0x34];
    sub_frame.extend_from_slice(
        &u32::try_from(sub_payload.len())
            .expect("payload length fits in u32")
            .to_le_bytes(),
    );
    sub_frame.push(0x05);
    sub_frame.extend_from_slice(&sub_payload);
    let sub_records = crate::wire::records::consolidated_records(&sub_frame);
    let mut sub_refusal = crate::nurbs::LaneRefusals::new();
    let sub_surf = super::super::decode_u32_nurbs_surface(
        &ctx,
        &sub_frame,
        &[],
        &sub_records[0],
        &mut sub_refusal,
    )
    .expect("no resource error")
    .expect("sub-domain u32le A_34 surface is retained");
    assert_eq!(sub_surf.u_degree(), 1);
    let expected_code = crate::loss::CatiaLossCode::GeometrySurfaceParametersNotTransferred
        .note("")
        .code;
    assert!(
        sub_refusal
            .take_notes()
            .iter()
            .any(|note| note.code == expected_code),
        "sub-domain parameters [2, 8, 0, 5] must charge surface-parameters-not-transferred"
    );
}

#[test]
fn u32_a34_degree4_multispan_uses_interior_two_and_charges_a_loss() {
    fn frame(v_knots: &[f64], v_poles: usize, explicit: Option<&[u32]>) -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend_from_slice(&5_u32.to_le_bytes());
        payload.extend_from_slice(&2_u32.to_le_bytes());
        payload.push(0x04);
        for knot in [0.0_f64, 10.0] {
            payload.extend_from_slice(&knot.to_le_bytes());
        }
        payload.push(0x01);
        payload.extend_from_slice(&4_u32.to_le_bytes());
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

    let (surface, mut refusal) = decode(&frame(&[0.0, 1.0, 3.0], 7, None));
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

    let (single, mut single_refusal) = decode(&frame(&[0.0, 3.0], 5, None));
    let single = single.expect("single-span degree-4 surface");
    assert_eq!(single.v_count(), 5);
    assert!(single_refusal.take_notes().is_empty());

    let (clamped, mut clamped_refusal) = decode(&frame(&[0.0, 1.0, 3.0], 6, None));
    assert!(clamped.is_none());
    assert!(clamped_refusal.take_notes().is_empty());

    let (explicit, mut explicit_refusal) = decode(&frame(&[0.0, 1.0, 3.0], 7, Some(&[5, 2, 5])));
    let explicit = explicit.expect("explicit degree-4 multiplicities");
    assert_eq!(explicit.v_count(), 7);
    assert!(explicit_refusal.take_notes().is_empty());
}

#[test]
fn u32_jet_pcurve_decodes_quintic_lanes_with_second_derivative_marker() {
    const TOL: f64 = 1.0e-12;
    let mut payload = vec![0x05]; // support_ref = BackwardDistance(1)
    payload.extend_from_slice(&5_u32.to_le_bytes());
    payload.extend_from_slice(&2_u32.to_le_bytes());
    payload.push(0x04);
    for k in [0.0_f64, 10.0] {
        payload.extend_from_slice(&k.to_le_bytes());
    }
    payload.push(0x01);
    payload.extend_from_slice(&2_u32.to_le_bytes());
    // 4 lanes: u, v, du, dv
    for v in [0.0_f64, 10.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0] {
        payload.extend_from_slice(&v.to_le_bytes());
    }
    // Second-derivative flag [0x01, 0x00] + 2 lanes: d2u, d2v
    payload.extend_from_slice(&[0x01, 0x00]);
    for v in [0.0_f64, 0.0, 0.0, 0.0] {
        payload.extend_from_slice(&v.to_le_bytes());
    }
    // Active range [0.0, 10.0] + fe ff
    for v in [0.0_f64, 10.0] {
        payload.extend_from_slice(&v.to_le_bytes());
    }
    payload.extend_from_slice(&[0xfe, 0xff]);
    let mut frame = vec![
        0xb2,
        0x03,
        0x20,
        u8::try_from(payload.len()).expect("payload length fits in u8"),
        0x05,
    ];
    frame.extend_from_slice(&payload);
    let records = crate::wire::records::consolidated_records(&frame);
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let (support_ref, _pcurve, range) =
        super::super::decode_u32_jet_pcurve_in_sources(&frame, &[], &records[0], &mut refusal)
            .expect("decoded u32le 0x20 quintic jet pcurve");
    assert_eq!(support_ref.value, 1);
    assert!((range[0] - 0.0).abs() < TOL);
    assert!((range[1] - 10.0).abs() < TOL);
    assert!(refusal.take_notes().is_empty());
}

#[test]
fn u32_bspline_pcurve_supports_0x00_knot_marker_and_explicit_multiplicities() {
    const TOL: f64 = 1.0e-12;
    let mut payload = vec![0x05, 0x00, 0x00];
    payload.extend_from_slice(&3_u32.to_le_bytes()); // degree 3
    payload.extend_from_slice(&3_u32.to_le_bytes()); // 3 distinct knots
    payload.push(0x00);
    payload.extend_from_slice(&3_u32.to_le_bytes()); // flag/count u32le
    for knot in [0.0_f64, 1.0, 2.0] {
        payload.extend_from_slice(&knot.to_le_bytes());
    }
    payload.push(0x00); // explicit multiplicities [4, 2, 4] -> 10 - 4 = 6 poles
    for mult in [4_u32, 2, 4] {
        payload.extend_from_slice(&mult.to_le_bytes());
    }
    for i in 0..6 {
        payload.extend_from_slice(&(f64::from(i)).to_le_bytes());
        payload.extend_from_slice(&(f64::from(i) * 0.5).to_le_bytes());
    }
    let mut frame = vec![
        0xb2,
        0x03,
        0x21,
        u8::try_from(payload.len()).expect("payload length fits in u8"),
        0x05,
    ];
    frame.extend_from_slice(&payload);
    let records = crate::wire::records::consolidated_records(&frame);
    let (support_ref, nurbs, range) =
        super::super::decode_u32_bspline_pcurve_payload(&payload).expect("0x21 explicit mults");
    assert_eq!(records.len(), 1);
    assert_eq!(support_ref.value, 1);
    assert_eq!(nurbs.degree(), 3);
    assert_eq!(nurbs.control_points().len(), 6);
    assert!((range[0] - 0.0).abs() < TOL);
    assert!((range[1] - 2.0).abs() < TOL);
}

#[test]
fn unproven_0x25_dual_carrier_0x82_is_refused() {
    let mut dpl = vec![0x82, 0x05, 0x05, 0x0a, 0x05, 0x00];
    for v in [0.0_f64, 1.0, 0.01, 0.0, 1.0] {
        dpl.extend_from_slice(&v.to_le_bytes());
    }
    let mut stream = vec![0xb2, 0x03, 0x25, u8::try_from(dpl.len()).unwrap(), 0x05];
    stream.extend_from_slice(&dpl);
    let records = crate::wire::records::consolidated_records(&stream);
    let journal = AllocationJournal::new(&records);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&stream, &arena, &policy)
        .expect("test context");
    let empty_a5 = HashMap::new();
    let empty_planes = HashMap::new();
    let empty_cyl = HashMap::new();
    let empty_cone = HashMap::new();
    let empty_sph = HashMap::new();
    let empty_tor = HashMap::new();
    let empty_curves = HashMap::new();
    let empty_offsets = HashMap::new();
    let empty_jets = HashMap::new();
    let resolver = CarrierResolver {
        ctx: &ctx,
        data: &stream,
        sources: &[],
        journal: &journal,
        a5_by_pos: &empty_a5,
        a5_multi_extent_cache: std::cell::RefCell::new(HashMap::new()),
        b2_planes: &empty_planes,
        b2_cylinders: &empty_cyl,
        b2_cones: &empty_cone,
        b2_spheres: &empty_sph,
        b2_tori: &empty_tor,
        b2_nurbs_curves: &empty_curves,
        b2_offsets: &empty_offsets,
        compact_jets: &empty_jets,
    };
    let mut refusal = crate::nurbs::LaneRefusals::new();
    assert!(resolver
        .decode_3d_curve(0, &records[0], None, &mut refusal, 0)
        .expect("no resource error")
        .is_none());
}

#[test]
fn revolve_nurbs_curve_produces_exact_rational_quarter_and_full_turns() {
    use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
    const TOL: f64 = 1.0e-9;
    let line = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(5.0, 0.0, 0.0), Point3::new(5.0, 0.0, 10.0)],
        None,
        false,
    )
    .expect("line profile");
    let quarter = super::super::revolve_nurbs_curve(
        &line,
        Point3::new(0.0, 0.0, 0.0),
        UnitVector3::Z_AXIS,
        [0.0, std::f64::consts::FRAC_PI_2],
        [0.0, std::f64::consts::FRAC_PI_2],
    )
    .expect("quarter revolution");
    assert_eq!(quarter.v_degree(), 2);
    assert_eq!(quarter.v_count(), 3);
    let mid = eval::decode::nurbs_surface_point(
        EvaluationAdmission::Standard,
        &quarter,
        0.5,
        std::f64::consts::FRAC_PI_4,
    )
    .expect("midpoint")
    .get();
    let expected_xy = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    assert!((mid.x - expected_xy).abs() < TOL);
    assert!((mid.y - expected_xy).abs() < TOL);
    assert!((mid.z - 5.0).abs() < TOL);

    // Preserve non-zero stored angular lower bound and scale in V knots while revolving [0, span].
    let shifted = super::super::revolve_nurbs_curve(
        &line,
        Point3::new(0.0, 0.0, 0.0),
        UnitVector3::Z_AXIS,
        [0.0, std::f64::consts::FRAC_PI_2],
        [1.0, 1.0 + std::f64::consts::PI],
    )
    .expect("shifted revolution");
    assert_eq!(shifted.v_knots().first().copied(), Some(1.0));
    assert_eq!(
        shifted.v_knots().last().copied(),
        Some(1.0 + std::f64::consts::PI)
    );
    let at_start =
        eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, &shifted, 0.5, 1.0)
            .expect("start point")
            .get();
    assert!((at_start.x - 5.0).abs() < TOL && at_start.y.abs() < TOL);
}

#[test]
fn decode_axis_mask_cylinder_and_offset_tails() {
    const TOL: f64 = 1.0e-12;
    // Axis-mask cylinder: mask 0x2e (stored bits 0, 4 => u=(1,0,0), v=(0,1,0), axis=+Z)
    let mut cyl = Vec::new();
    for v in [10.0_f64, 20.0, 30.0] {
        cyl.extend_from_slice(&v.to_le_bytes());
    }
    cyl.push(0x2e);
    for v in [
        1.0_f64,
        1.0,
        5.0,
        0.0,
        std::f64::consts::TAU * 5.0,
        -2.0,
        2.0,
    ] {
        cyl.extend_from_slice(&v.to_le_bytes());
    }
    cyl.push(0x07);
    let decoded = super::super::decode_axis_mask_cylinder(&cyl).expect("axis-mask cylinder");
    assert!((decoded.radius().get() - 5.0).abs() < TOL);
    assert!((decoded.frame().axis().as_raw().z - 1.0).abs() < TOL);

    // B_30 offset tail after two references: dist=-2.5, tag=0x15, u=[0,10], v=[-5,5]
    let mut off = vec![0x09, 0x05];
    off.extend_from_slice(&(-2.5_f64).to_le_bytes());
    off.push(0x15);
    for v in [0.0_f64, 10.0, -5.0, 5.0] {
        off.extend_from_slice(&v.to_le_bytes());
    }
    let (dist, u, v) = super::super::parse_offset_tail(&off, 2).expect("offset tail");
    assert!((dist + 2.5).abs() < TOL);
    assert!((u[0] - 0.0).abs() < TOL && (u[1] - 10.0).abs() < TOL);
    assert!((v[0] + 5.0).abs() < TOL && (v[1] - 5.0).abs() < TOL);

    let with_kind = |kind: &[u8]| {
        let mut bytes = off[..10].to_vec();
        bytes.extend_from_slice(kind);
        bytes.extend_from_slice(&off[11..]);
        super::super::parse_offset_tail(&bytes, 2).is_some()
    };
    for kind in 0_u8..=8 {
        assert!(with_kind(&[4 * kind + 1]) && with_kind(&[kind, 0]));
    }
    assert!(!with_kind(&[0x25]) && !with_kind(&[9, 0]) && !with_kind(&[0x02]));
}

#[test]
fn decode_compact_bspline_pcurve_handles_1a_and_3a_explicit_multiplicities() {
    // 0x1a form: 1 span, degree 1, 2 knots, 2 poles
    let mut p1a = vec![0x05, 0x1a, 0x05];
    p1a.extend_from_slice(&1.0_f64.to_le_bytes());
    p1a.extend_from_slice(&[0x05, 0x09, 0x0c]);
    for v in [0.0_f64, 1.0, 0.0, 0.0, 1.0, 2.0] {
        p1a.extend_from_slice(&v.to_le_bytes());
    }
    let (sref, nurbs, range) =
        super::super::decode_compact_bspline_pcurve_payload(&p1a).expect("0x1a pcurve");
    assert_eq!(sref.value, 1);
    assert_eq!(nurbs.degree(), 1);
    assert_eq!(nurbs.control_points().len(), 2);
    assert!((range[1] - 1.0).abs() < 1.0e-12);

    // 0x3a form with explicit multiplicities (0x04): 3 knots, mults [2, 1, 2] -> 3 poles
    let mut p3a = vec![0x05, 0x3a, 0x05];
    p3a.extend_from_slice(&2.0_f64.to_le_bytes());
    p3a.extend_from_slice(&[0x05, 0x0d, 0x04]);
    for k in [0.0_f64, 1.0, 2.0] {
        p3a.extend_from_slice(&k.to_le_bytes());
    }
    // Explicit compact-int multiplicities: 2 (0x09), 1 (0x05), 2 (0x09)
    p3a.extend_from_slice(&[0x09, 0x05, 0x09]);
    for v in [0.0_f64, 0.0, 1.0, 1.0, 2.0, 0.0] {
        p3a.extend_from_slice(&v.to_le_bytes());
    }
    p3a.push(0x01); // trailing flag
    let (_, nurbs3a, range3a) =
        super::super::decode_compact_bspline_pcurve_payload(&p3a).expect("0x3a explicit pcurve");
    assert_eq!(nurbs3a.degree(), 1);
    assert_eq!(nurbs3a.control_points().len(), 3);
    assert!((range3a[1] - 2.0).abs() < 1.0e-12);

    // 0x1a form with explicit multiplicities (0x04): degree 5, 4 knots, mults [6, 2, 3, 6] -> 11 poles
    let mut p1a_explicit = vec![0x05, 0x1a, 0x0d];
    p1a_explicit.extend_from_slice(&3.0_f64.to_le_bytes());
    p1a_explicit.extend_from_slice(&[0x15, 0x11, 0x04]);
    for k in [0.0_f64, 1.0, 2.0, 3.0] {
        p1a_explicit.extend_from_slice(&k.to_le_bytes());
    }
    // Multiplicities [6, 2, 3, 6] encoded as compact_uint (4n+1): 0x19, 0x09, 0x0d, 0x19
    p1a_explicit.extend_from_slice(&[0x19, 0x09, 0x0d, 0x19]);
    for i in 0..11 {
        p1a_explicit.extend_from_slice(&(f64::from(i)).to_le_bytes());
        p1a_explicit.extend_from_slice(&(f64::from(i) * 0.25).to_le_bytes());
    }
    let (_, nurbs1a_exp, range1a_exp) =
        super::super::decode_compact_bspline_pcurve_payload(&p1a_explicit)
            .expect("0x1a explicit pcurve");
    assert_eq!(nurbs1a_exp.degree(), 5);
    assert_eq!(nurbs1a_exp.control_points().len(), 11);
    assert_eq!(nurbs1a_exp.knots().len(), 17);
    assert!((range1a_exp[1] - 3.0).abs() < 1.0e-12);

    // 0x1e single-span cubic pcurve (no explicit span_count byte)
    let mut p1e = vec![0x05, 0x1e];
    p1e.extend_from_slice(&2.0_f64.to_le_bytes());
    p1e.extend_from_slice(&[0x0d, 0x09, 0x0c]);
    for k in [0.0_f64, 2.0] {
        p1e.extend_from_slice(&k.to_le_bytes());
    }
    for i in 0..4 {
        p1e.extend_from_slice(&(f64::from(i)).to_le_bytes());
        p1e.extend_from_slice(&(f64::from(i) * 0.5).to_le_bytes());
    }
    let (_, nurbs1e, range1e) =
        super::super::decode_compact_bspline_pcurve_payload(&p1e).expect("0x1e cubic pcurve");
    assert_eq!(nurbs1e.degree(), 3);
    assert_eq!(nurbs1e.control_points().len(), 4);
    assert!((range1e[1] - 2.0).abs() < 1.0e-12);

    // 0x1e single-span degree-2 and degree-4 pcurves decode; non-extended 0x1e rejects >2 knots.
    for deg in [2u32, 4u32] {
        let mut p1e_deg = vec![0x05, 0x1e];
        p1e_deg.extend_from_slice(&1.0_f64.to_le_bytes());
        p1e_deg.extend_from_slice(&[u8::try_from(deg * 4 + 1).expect("deg"), 0x09, 0x0c]);
        for k in [0.0_f64, 1.0] {
            p1e_deg.extend_from_slice(&k.to_le_bytes());
        }
        for i in 0..=deg {
            p1e_deg.extend_from_slice(&f64::from(i).to_le_bytes());
            p1e_deg.extend_from_slice(&0.5_f64.to_le_bytes());
        }
        let (_, nurbs_deg, _) = super::super::decode_compact_bspline_pcurve_payload(&p1e_deg)
            .expect("0x1e single-span degree 2/4");
        assert_eq!(nurbs_deg.degree(), deg);
        assert_eq!(
            nurbs_deg.control_points().len(),
            usize::try_from(deg + 1).expect("poles")
        );
    }
    let mut p1e_three_knots = vec![0x05, 0x1e];
    p1e_three_knots.extend_from_slice(&2.0_f64.to_le_bytes());
    p1e_three_knots.extend_from_slice(&[0x0d, 0x0d, 0x0c]);
    for k in [0.0_f64, 1.0, 2.0] {
        p1e_three_knots.extend_from_slice(&k.to_le_bytes());
    }
    for i in 0..5 {
        p1e_three_knots.extend_from_slice(&f64::from(i).to_le_bytes());
        p1e_three_knots.extend_from_slice(&0.0_f64.to_le_bytes());
    }
    assert!(super::super::decode_compact_bspline_pcurve_payload(&p1e_three_knots).is_none());
}

#[test]
fn compact_0x16_explicit_multiplicities_and_owned_0x20_jets() {
    // Degree-5 A_16 with marker 0x04, 4 knots [10, 20, 35, 43], mults [6, 2, 3, 6] -> 11 poles
    let mut payload = vec![0x15, 0x11, 0x04];
    for k in [10.0_f64, 20.0, 35.0, 43.0] {
        payload.extend_from_slice(&k.to_le_bytes());
    }
    payload.extend_from_slice(&[0x19, 0x09, 0x0d, 0x19]);
    payload.push(0x01);
    for i in 0..11 {
        payload.extend_from_slice(&(f64::from(i) * 2.0).to_le_bytes());
        payload.extend_from_slice(&(f64::from(i)).to_le_bytes());
        payload.extend_from_slice(&0.0_f64.to_le_bytes());
    }
    payload.extend_from_slice(&[0x05, 0x0d]);
    for v in [0.0_f64, 8.0, 1.0, 0.0] {
        payload.extend_from_slice(&v.to_le_bytes());
    }
    payload.extend_from_slice(&[0x00, 0x07]);
    let mut frame = vec![0xa5, 0x03, 0x16];
    frame.extend_from_slice(
        &u32::try_from(payload.len())
            .expect("payload fits u32")
            .to_le_bytes(),
    );
    frame.push(0x05);
    frame.extend_from_slice(&payload);
    let records = crate::wire::records::consolidated_records(&frame);
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let curve = super::super::decode_compact_nurbs_curve(&frame, &[], &records[0], &mut refusal)
        .expect("decoded explicit-multiplicity A_16 curve");
    assert_eq!(curve.degree(), 5);
    assert_eq!(curve.control_points().len(), 11);
    assert_eq!(curve.knots().len(), 17);
    assert!(refusal.take_notes().is_empty());

    // Owned A_20 jet with 4-byte [0x07, 0x01, 0x01, 0x00] trailer
    let mut owned_jet = crate::test_support::test_a5a8::a5_pcurve_stream();
    owned_jet.extend([0x01, 0x01, 0x00]);
    let length = u32::try_from(owned_jet.len() - 8).expect("small frame");
    owned_jet[3..7].copy_from_slice(&length.to_le_bytes());
    let jet_records = crate::wire::records::consolidated_records(&owned_jet);
    let collected = super::super::collect_compact_jets(&owned_jet, &jet_records);
    assert_eq!(collected.len(), 1);
    let jet = collected.get(&0).expect("owned A_20 jet collected");
    assert_eq!(jet.tail, vec![0x07, 0x01, 0x01, 0x00]);

    // Wide owned A_20 jet with 260 sites (0x0104), extrap 0x08 0x11, and recorded
    // `owned_pcurve_wide_channel_header` (`14 <K:u16le>` = `[0x14, 0x04, 0x01]`).
    let count = 260usize;
    let mut wide_pl = vec![0x05, 0x15, 0x08, 0x04, 0x01, 0x08, 0x11];
    for i in 0..count {
        let knot = f64::from(u32::try_from(i).expect("index fits u32"));
        wide_pl.extend_from_slice(&knot.to_le_bytes());
    }
    let header_offset = wide_pl.len();
    wide_pl.extend_from_slice(&[0x14, 0x04, 0x01]);
    // u, v, du, dv lanes
    for lane in 0..4 {
        for i in 0..count {
            let val = if lane == 0 {
                f64::from(u32::try_from(i).expect("index fits u32"))
            } else if lane == 2 {
                1.0
            } else {
                0.0
            };
            wide_pl.extend_from_slice(&val.to_le_bytes());
        }
    }
    wide_pl.push(0x05);
    // ddu, ddv lanes
    for _ in 0..(2 * count) {
        wide_pl.extend_from_slice(&0.0_f64.to_le_bytes());
    }
    wide_pl.extend_from_slice(&0.0_f64.to_le_bytes());
    wide_pl.extend_from_slice(&259.0_f64.to_le_bytes());
    wide_pl.extend_from_slice(&[0x07, 0x01, 0x01, 0x00]);
    let mut wide_frame = vec![0xa5, 0x03, 0x20];
    wide_frame.extend_from_slice(
        &u32::try_from(wide_pl.len())
            .expect("payload fits u32")
            .to_le_bytes(),
    );
    wide_frame.push(0x05);
    wide_frame.extend_from_slice(&wide_pl);
    let wide_records = crate::wire::records::consolidated_records(&wide_frame);
    let wide_collected = super::super::collect_compact_jets(&wide_frame, &wide_records);
    let wide_jet = wide_collected.get(&0).expect("wide extrap A_20 collected");
    assert_eq!(wide_jet.sites.len(), count);
    assert_eq!(wide_jet.extrapolation_sites, 4);
    assert_eq!(wide_jet.tail, vec![0x07, 0x01, 0x01, 0x00]);

    // Mismatched wide channel header `[0x14, 0x04, 0x11]` (`K = 0x1104 != 260`) is refused.
    let mut mismatched_frame = wide_frame.clone();
    mismatched_frame[8 + header_offset + 2] = 0x11;
    let mismatched_records = crate::wire::records::consolidated_records(&mismatched_frame);
    assert!(super::super::collect_compact_jets(&mismatched_frame, &mismatched_records).is_empty());
}

#[test]
fn a5_03_39_guide_record_without_increasing_limits_stays_unbound() {
    let mut payload = Vec::new();
    // K=2, degree=5, K=2, marker 0x0c, knots [0, 1], 3*(2*6) f64s, 48-byte tail
    payload.extend_from_slice(&[0x09, 0x15, 0x09, 0x0c]);
    for k in [0.0_f64, 1.0] {
        payload.extend_from_slice(&k.to_le_bytes());
    }
    payload.push(0x01);
    for _ in 0..18 {
        payload.extend_from_slice(&0.0_f64.to_le_bytes());
        payload.extend_from_slice(&0.0_f64.to_le_bytes());
    }
    payload.extend_from_slice(&[0u8; 48]);
    let mut frame = vec![0xa5, 0x03, 0x39];
    frame.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
    frame.push(0x05);
    frame.extend_from_slice(&payload);
    let records = crate::wire::records::consolidated_records(&frame);
    let journal = AllocationJournal::new(&records);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&frame, &arena, &policy).expect("ctx");
    let empty_a5 = HashMap::new();
    let empty_planes = HashMap::new();
    let empty_cyl = HashMap::new();
    let empty_cone = HashMap::new();
    let empty_sph = HashMap::new();
    let empty_tor = HashMap::new();
    let empty_curves = HashMap::new();
    let empty_offsets = HashMap::new();
    let empty_jets = HashMap::new();
    let resolver = CarrierResolver {
        ctx: &ctx,
        data: &frame,
        sources: &[],
        journal: &journal,
        a5_by_pos: &empty_a5,
        a5_multi_extent_cache: std::cell::RefCell::new(HashMap::new()),
        b2_planes: &empty_planes,
        b2_cylinders: &empty_cyl,
        b2_cones: &empty_cone,
        b2_spheres: &empty_sph,
        b2_tori: &empty_tor,
        b2_nurbs_curves: &empty_curves,
        b2_offsets: &empty_offsets,
        compact_jets: &empty_jets,
    };
    let mut refusal = crate::nurbs::LaneRefusals::new();
    assert!(resolver
        .resolve_surface_and_chart(&records[0], None, &mut refusal, 0)
        .expect("no error")
        .is_none());
}

#[test]
fn guide_spans_share_the_poles_at_their_joints() {
    use crate::families::a5a8::records::{a5_guide_curves_from_records, GuideLimits};

    let bytes = crate::test_support::test_a5a8::a5_guide_curve_stream_with_count(3);
    let records = crate::wire::records::consolidated_records(&bytes);
    let guide = a5_guide_curves_from_records(&bytes, &[], &records)
        .pop()
        .expect("synthetic guide");
    let surface = guide_surface(
        &guide,
        GuideLimits {
            v: [0.0, 1.0],
            guides: [0.0, 1.0],
        },
    )
    .expect("ruled surface");
    assert_eq!([surface.u_count(), surface.v_count()], [11, 2]);
    for (u, expected) in [
        (0.0, Point3::new(0.0, 0.0, 0.0)),
        (0.5, Point3::new(1.0, 1.5, 2.0)),
        (1.0, Point3::new(2.0, 3.0, 4.0)),
        (1.5, Point3::new(2.0, 3.0, 4.0)),
        (2.0, Point3::new(2.0, 3.0, 4.0)),
    ] {
        let point = cadmpeg_ir::eval::decode::nurbs_surface_point(
            EvaluationAdmission::Standard,
            &surface,
            u,
            0.0,
        )
        .expect("evaluate the ruled surface")
        .get();
        assert!(point.distance(expected) <= 1e-9);
    }
}

#[test]
fn b2_03_2c_extrusion_skips_0x81_lead_applies_v_bounds_and_rejects_unstated_controls() {
    use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};

    // [0] addr 1: b2 03 16 degree-1 line from (0,0,0) to (10,0,0) over [0, 10]
    let mut curve_pl = vec![0x05, 0x09, 0x0c];
    for k in [0.0_f64, 10.0] {
        curve_pl.extend_from_slice(&k.to_le_bytes());
    }
    curve_pl.push(0x01);
    for v in [0.0_f64, 0.0, 0.0, 10.0, 0.0, 0.0] {
        curve_pl.extend_from_slice(&v.to_le_bytes());
    }
    curve_pl.extend_from_slice(&[0x05, 0x05]);
    for v in [0.0_f64, 10.0, 1.0, 0.0] {
        curve_pl.extend_from_slice(&v.to_le_bytes());
    }
    curve_pl.extend_from_slice(&[0x00, 0x07]);

    let make_extrusion = |lead_81: bool, v0: f64, v1: f64, tail: &[u8]| -> Vec<u8> {
        let mut pl = Vec::new();
        if lead_81 {
            pl.push(0x81);
        }
        pl.push(0x05); // backward 1 -> curve
        for v in [0.0_f64, 0.0, 1.0, 0.0, 5.0, 1.0, 0.0, v0, v1] {
            pl.extend_from_slice(&v.to_le_bytes());
        }
        pl.extend_from_slice(tail);
        [b2_frame(0x16, 0x05, &curve_pl), b2_frame(0x2c, 0x05, &pl)].concat()
    };

    let stream = make_extrusion(true, 2.0, 6.0, &[0x05, 0x05]);
    let records = crate::wire::records::consolidated_records(&stream);
    let journal = AllocationJournal::new(&records);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&stream, &arena, &policy)
        .expect("ctx");
    let empty_a5 = HashMap::new();
    let empty_planes = HashMap::new();
    let empty_cyl = HashMap::new();
    let empty_cone = HashMap::new();
    let empty_sph = HashMap::new();
    let empty_tor = HashMap::new();
    let empty_curves = HashMap::new();
    let empty_offsets = HashMap::new();
    let empty_jets = HashMap::new();
    let resolver = CarrierResolver {
        ctx: &ctx,
        data: &stream,
        sources: &[],
        journal: &journal,
        a5_by_pos: &empty_a5,
        a5_multi_extent_cache: std::cell::RefCell::new(HashMap::new()),
        b2_planes: &empty_planes,
        b2_cylinders: &empty_cyl,
        b2_cones: &empty_cone,
        b2_spheres: &empty_sph,
        b2_tori: &empty_tor,
        b2_nurbs_curves: &empty_curves,
        b2_offsets: &empty_offsets,
        compact_jets: &empty_jets,
    };
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let Some(ResolvedJournalSurface::Extrusion {
        directrix_range,
        solved,
        ..
    }) = resolver
        .decode_extrusion(1, &records[1], None, &mut refusal, 0)
        .expect("no error")
    else {
        panic!("expected extrusion");
    };
    assert_eq!(directrix_range, Some([2.0, 6.0]));
    let p_start =
        eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, &solved, 2.0, 0.0)
            .expect("start point")
            .get();
    let p_end = eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, &solved, 6.0, 5.0)
        .expect("end point")
        .get();
    assert!((p_start.x - 2.0).abs() < 1.0e-3);
    assert!((p_end.x - 6.0).abs() < 1.0e-3 && (p_end.z - 5.0).abs() < 1.0e-3);

    let eight = make_extrusion(true, 2.0, 6.0, &[1, 0, 0, 0, 1, 0, 0, 0]);
    let eight_records = crate::wire::records::consolidated_records(&eight);
    let eight_journal = AllocationJournal::new(&eight_records);
    let (eight_ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&eight, &arena, &policy).expect("ctx");
    let eight_resolver = CarrierResolver {
        ctx: &eight_ctx,
        data: &eight,
        sources: &[],
        journal: &eight_journal,
        a5_by_pos: &empty_a5,
        a5_multi_extent_cache: std::cell::RefCell::new(HashMap::new()),
        b2_planes: &empty_planes,
        b2_cylinders: &empty_cyl,
        b2_cones: &empty_cone,
        b2_spheres: &empty_sph,
        b2_tori: &empty_tor,
        b2_nurbs_curves: &empty_curves,
        b2_offsets: &empty_offsets,
        compact_jets: &empty_jets,
    };
    let Some(ResolvedJournalSurface::Extrusion {
        directrix_range, ..
    }) = eight_resolver
        .decode_extrusion(1, &eight_records[1], None, &mut refusal, 0)
        .expect("no error")
    else {
        panic!("expected 8-byte-tail extrusion");
    };
    assert_eq!(directrix_range, Some([2.0, 6.0]));

    // Knot four does not exist, and `[6.0, 2.0]` descends.
    for bad_stream in [
        make_extrusion(true, 2.0, 6.0, &[0x05, 0x11]),
        make_extrusion(true, 6.0, 2.0, &[0x05, 0x05]),
    ] {
        let bad_records = crate::wire::records::consolidated_records(&bad_stream);
        let bad_journal = AllocationJournal::new(&bad_records);
        let (bad_ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&bad_stream, &arena, &policy)
                .expect("ctx");
        let bad_resolver = CarrierResolver {
            ctx: &bad_ctx,
            data: &bad_stream,
            sources: &[],
            journal: &bad_journal,
            a5_by_pos: &empty_a5,
            a5_multi_extent_cache: std::cell::RefCell::new(HashMap::new()),
            b2_planes: &empty_planes,
            b2_cylinders: &empty_cyl,
            b2_cones: &empty_cone,
            b2_spheres: &empty_sph,
            b2_tori: &empty_tor,
            b2_nurbs_curves: &empty_curves,
            b2_offsets: &empty_offsets,
            compact_jets: &empty_jets,
        };
        assert!(bad_resolver
            .decode_extrusion(1, &bad_records[1], None, &mut refusal, 0)
            .expect("no error")
            .is_none());
    }
}

#[test]
fn axis_mask_cylinder_directrix_carries_radius_chart_and_u32_curve_bounds_knots() {
    use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};

    // [0] addr 1: axis-mask cylinder radius=10.0
    let mut cyl = Vec::new();
    for v in [0.0_f64, 0.0, 0.0] {
        cyl.extend_from_slice(&v.to_le_bytes());
    }
    cyl.push(0x2e);
    for v in [
        1.0_f64,
        1.0,
        10.0,
        0.0,
        std::f64::consts::TAU * 10.0,
        -5.0,
        5.0,
    ] {
        cyl.extend_from_slice(&v.to_le_bytes());
    }
    cyl.push(0x07);

    // [1] addr 2: b2 03 21 pcurve on cylinder (support_ref=0x05 -> backward 1) from (0,0) to (10,0)
    let mut pcurve = vec![0x05, 0x00, 0x00];
    pcurve.extend_from_slice(&1_u32.to_le_bytes());
    pcurve.extend_from_slice(&2_u32.to_le_bytes());
    pcurve.push(0x04);
    for k in [0.0_f64, 1.0] {
        pcurve.extend_from_slice(&k.to_le_bytes());
    }
    pcurve.push(0x01);
    for v in [0.0_f64, 0.0, 10.0, 0.0] {
        pcurve.extend_from_slice(&v.to_le_bytes());
    }

    let stream = [b2_frame(0x28, 0x05, &cyl), b2_frame(0x21, 0x05, &pcurve)].concat();
    let records = crate::wire::records::consolidated_records(&stream);
    let journal = AllocationJournal::new(&records);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&stream, &arena, &policy)
        .expect("ctx");
    let empty_a5 = HashMap::new();
    let empty_planes = HashMap::new();
    let empty_cyl = HashMap::new();
    let empty_cone = HashMap::new();
    let empty_sph = HashMap::new();
    let empty_tor = HashMap::new();
    let empty_curves = HashMap::new();
    let empty_offsets = HashMap::new();
    let empty_jets = HashMap::new();
    let resolver = CarrierResolver {
        ctx: &ctx,
        data: &stream,
        sources: &[],
        journal: &journal,
        a5_by_pos: &empty_a5,
        a5_multi_extent_cache: std::cell::RefCell::new(HashMap::new()),
        b2_planes: &empty_planes,
        b2_cylinders: &empty_cyl,
        b2_cones: &empty_cone,
        b2_spheres: &empty_sph,
        b2_tori: &empty_tor,
        b2_nurbs_curves: &empty_curves,
        b2_offsets: &empty_offsets,
        compact_jets: &empty_jets,
    };
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let (lifted, _) = resolver
        .decode_3d_curve(1, &records[1], None, &mut refusal, 0)
        .expect("no error")
        .expect("lifted axis-mask cylinder directrix");
    let p_end = eval::decode::curve_point(
        EvaluationAdmission::Standard,
        &CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(lifted)),
        1.0,
    )
    .expect("endpoint")
    .get();
    assert!((p_end.x - 10.0 * 1.0_f64.cos()).abs() < 1.0e-3);
    assert!((p_end.y - 10.0 * 1.0_f64.sin()).abs() < 1.0e-3);

    // Oversized distinct knot count on u32le 0x16 returns Ok(None) without allocating.
    let mut oversized = Vec::new();
    oversized.extend_from_slice(&64_u32.to_le_bytes());
    oversized.extend_from_slice(&2_000_000_u32.to_le_bytes());
    let mut bad_frame = vec![0xa5, 0x03, 0x16];
    bad_frame.extend_from_slice(&u32::try_from(oversized.len()).unwrap().to_le_bytes());
    bad_frame.push(0x05);
    bad_frame.extend_from_slice(&oversized);
    let bad_records = crate::wire::records::consolidated_records(&bad_frame);
    assert!(super::super::decode_u32_nurbs_curve(
        &ctx,
        &bad_frame,
        &[],
        &bad_records[0],
        &mut refusal
    )
    .expect("no resource error")
    .is_none());
}

#[test]
fn extract_isoparametric_nurbs_curve_matches_bicubic_rational_patch_exactly() {
    use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
    use cadmpeg_ir::geometry::nurbs::{
        NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis, WeightedPole3,
    };
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::scalar::NonZeroReal;

    const TOL: f64 = 1.0e-11;
    // 4x4 bicubic rational Bezier patch on [0, 10] x [-6, 6]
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

    // Constant-v trimmed isoparametric curve: v = -2.5, u in [2.0, 8.5]
    let iso_u = super::super::extract_isoparametric_nurbs_curve(&surface, [2.0, -2.5], [8.5, -2.5])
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

    // Constant-u trimmed isoparametric curve: u = 6.0, v in [-4.0, 3.0]
    let iso_v = super::super::extract_isoparametric_nurbs_curve(&surface, [6.0, -4.0], [6.0, 3.0])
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
}

#[test]
fn decode_b2_spatial_circle_arc_and_revolve_into_hemisphere() {
    use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    const TOL: f64 = 1.0e-11;
    let radius = 6.0_f64;
    let center = Point3::new(10.0, -4.0, 2.0);
    // Semicircle in XZ plane from +Z through +X to -Z (arc-length [0, pi*R])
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

    let hemi = super::super::revolve_nurbs_curve(
        &arc,
        center,
        UnitVector3::Z_AXIS,
        [std::f64::consts::PI, std::f64::consts::TAU],
        [std::f64::consts::PI, std::f64::consts::TAU],
    )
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

#[test]
fn fit_adaptive_rolling_ball_surface_handles_high_station_count() {
    use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
    use cadmpeg_ir::geometry::blends::{
        RollingBallJetDerivative, RollingBallJetSite, RollingBallJetStation, RollingBallJetStations,
    };
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::scalar::FiniteReal;
    use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};

    // 120 stations (> MAX_NATIVE_FIT_STATIONS=64) along a winding spine with R=5, theta=1.6 rad
    let count = 120usize;
    let radius = 5.0_f64;
    let theta = 1.6_f64;
    let half = 0.5 * theta;
    let mut stations = Vec::with_capacity(count);
    for idx in 0..count {
        let u_param = f64::from(u32::try_from(idx).expect("idx")) * 2.5;
        let freq = 0.02_f64;
        let sin_val = (freq * u_param).sin();
        let cos_val = (freq * u_param).cos();
        let y_pos = 10.0 * sin_val;
        let dy = 10.0 * freq * cos_val;
        let ddy = -10.0 * freq * freq * sin_val;
        let center = Point3::new(u_param, y_pos, radius);
        let l1 = Point3::new(
            u_param,
            y_pos - radius * half.sin(),
            radius * (1.0 - half.cos()),
        );
        let l2 = Point3::new(
            u_param,
            y_pos + radius * half.sin(),
            radius * (1.0 - half.cos()),
        );
        let d1 = FiniteVector3::from_components(
            FiniteReal::new(1.0).expect("1"),
            FiniteReal::new(dy).expect("dy"),
            FiniteReal::ZERO,
        );
        let d2 = FiniteVector3::from_components(
            FiniteReal::ZERO,
            FiniteReal::new(ddy).expect("ddy"),
            FiniteReal::ZERO,
        );
        stations.push(RollingBallJetStation {
            knot: FiniteReal::new(u_param).expect("knot"),
            multiplicity: 6,
            site: RollingBallJetSite {
                first_limit: FinitePoint3::new(l1).expect("l1"),
                second_limit: FinitePoint3::new(l2).expect("l2"),
                center: FinitePoint3::new(center).expect("center"),
                angle: FiniteReal::new(theta).expect("theta"),
                first_derivative: RollingBallJetDerivative {
                    first_limit: d1,
                    second_limit: d1,
                    center: d1,
                    angle: FiniteReal::ZERO,
                },
                second_derivative: RollingBallJetDerivative {
                    first_limit: d2,
                    second_limit: d2,
                    center: d2,
                    angle: FiniteReal::ZERO,
                },
            },
        });
    }
    let u_hi = stations.last().expect("last").knot.get();
    let def = ProceduralSurfaceDefinition::RollingBallJet(
        RollingBallJetStations::from_parts(5, stations).expect("valid rolling-ball stations"),
    );
    let fitted = super::super::fit_adaptive_rolling_ball_surface(&def, [0.0, u_hi])
        .expect("adaptive rolling-ball surface");
    assert_eq!(fitted.u_degree(), 3);
    assert_eq!(fitted.v_degree(), 5);
    for ui in 0..=20 {
        let u = u_hi * (f64::from(ui) / 20.0);
        for vi in 0..=10 {
            let v = f64::from(vi) / 10.0;
            let exact = eval::rolling_ball_jet_point(&def, u, v)
                .expect("exact point")
                .get();
            let approx =
                eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, &fitted, u, v)
                    .expect("fitted point")
                    .get();
            assert!(
                exact.distance(approx) <= 0.0005,
                "fit error at u={u}, v={v}: {}",
                exact.distance(approx)
            );
        }
    }
}

#[test]
fn trim_homog_bspline_keeps_exact_poles_at_full_multiplicity_lower_knot() {
    let degree = 5;
    let mut knots = Vec::new();
    for knot in [0.0, 1.0, 2.0, 3.0] {
        knots.extend(std::iter::repeat_n(knot, degree + 1));
    }
    let poles = (0..18)
        .map(|index| [f64::from(index), f64::from(index) * 2.0, 0.0, 1.0])
        .collect::<Vec<_>>();
    let (trimmed_knots, trimmed_poles) =
        super::super::trim_homog_bspline(degree, knots, poles.clone(), 1.0, 3.0)
            .expect("trim at full-multiplicity interior knot");
    assert_eq!(trimmed_poles.len(), 12);
    assert_eq!(trimmed_knots.len(), trimmed_poles.len() + degree + 1);
    assert_eq!(trimmed_poles[0], poles[6]);
    assert_eq!(trimmed_poles[11], poles[17]);
    assert_eq!(&trimmed_knots[..=degree], &[1.0; 6]);
    assert_eq!(&trimmed_knots[12..], &[3.0; 6]);
}

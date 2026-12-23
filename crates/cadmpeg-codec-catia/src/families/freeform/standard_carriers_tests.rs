// SPDX-License-Identifier: Apache-2.0
use super::standard_carriers::*;
use super::*;
use crate::families::consolidated::allocation::AllocationJournal;

fn a5_or_b2_frame(family: u8, class: u8, token: u8, payload: &[u8]) -> Vec<u8> {
    if let Ok(len) = u8::try_from(payload.len()) {
        let mut out = vec![family, 0x03, class, len, token];
        out.extend_from_slice(payload);
        out
    } else {
        let mut out = vec![family, 0x03, class];
        out.extend_from_slice(
            &u32::try_from(payload.len())
                .expect("payload fits u32")
                .to_le_bytes(),
        );
        out.push(token);
        out.extend_from_slice(payload);
        out
    }
}

fn uv_line_payload(support_ref: u8) -> Vec<u8> {
    let mut out = vec![support_ref, 0x00, 0x00];
    for v in [0.0_f64, 0.0, 1.0, 0.0, 0.0, 1.0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn compact_0x20_line_payload(
    support_back_ref: u8,
    u0: f64,
    v0: f64,
    du: f64,
    dv: f64,
    tail: &[u8],
) -> Vec<u8> {
    let mut pl = vec![support_back_ref, 21, 9, 0x0c];
    for k in [0.0_f64, 1.0] {
        pl.extend_from_slice(&k.to_le_bytes());
    }
    pl.extend_from_slice(&[9, 2]);
    for vals in [[u0, u0 + du], [v0, v0 + dv], [du, du], [dv, dv]] {
        for val in vals {
            pl.extend_from_slice(&val.to_le_bytes());
        }
    }
    pl.push(0x05);
    for _ in 0..4 {
        pl.extend_from_slice(&0.0_f64.to_le_bytes());
    }
    for k in [0.0_f64, 1.0] {
        pl.extend_from_slice(&k.to_le_bytes());
    }
    pl.extend_from_slice(tail);
    pl
}

#[test]
fn compact_jets_and_b21_lift_using_scaled_analytic_support_charts() {
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::SurfaceId;

    let tol = 1.0e-3;
    let cyl_radius = 5.0_f64;
    let mut cyl_pl = Vec::new();
    for val in [0.0_f64, 0.0, 0.0] {
        cyl_pl.extend_from_slice(&val.to_le_bytes());
    }
    cyl_pl.push(0x19);
    for val in [
        1.0_f64,
        0.0,
        1.0,
        cyl_radius,
        0.0,
        std::f64::consts::TAU * cyl_radius,
        0.0,
        20.0,
    ] {
        cyl_pl.extend_from_slice(&val.to_le_bytes());
    }
    cyl_pl.push(0x07);

    let sph_radius = 4.0_f64;
    let mut sph_pl = Vec::new();
    for val in [
        0.0_f64,
        0.0,
        0.0,
        sph_radius,
        0.0,
        0.0,
        0.0,
        sph_radius,
        0.0,
        0.0,
        0.0,
        sph_radius,
        sph_radius,
        0.0,
        std::f64::consts::TAU,
        -std::f64::consts::FRAC_PI_2,
        std::f64::consts::FRAC_PI_2,
        sph_radius,
        0.0,
    ] {
        sph_pl.extend_from_slice(&val.to_le_bytes());
    }

    let cone_scale = 3.0_f64;
    let half_angle = 0.4_f64;
    let mut cone_pl = Vec::new();
    for val in [
        0.0_f64,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        0.0,
        1.0,
        half_angle,
        0.0,
        0.0,
        std::f64::consts::TAU,
        2.0,
        10.0,
        cone_scale,
        1.0,
        0.0,
        0.0,
        std::f64::consts::TAU,
    ] {
        cone_pl.extend_from_slice(&val.to_le_bytes());
    }

    let maj_scale = 6.0_f64;
    let min_scale = 2.0_f64;
    let mut torus_pl = Vec::new();
    for val in [
        0.0_f64,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        0.0,
        1.0,
        10.0,
        3.0,
        0.0,
        std::f64::consts::TAU,
        0.0,
        std::f64::consts::TAU,
        0.0,
        std::f64::consts::TAU,
        0.0,
        std::f64::consts::TAU,
        maj_scale,
        min_scale,
        0.0,
    ] {
        torus_pl.extend_from_slice(&val.to_le_bytes());
    }

    // Rec 0 (addr 1): B_28 cylinder
    // Rec 1 (addr 2): B_2a sphere
    // Rec 2 (addr 3): B_29 cone
    // Rec 3 (addr 4): B_2b torus
    // Rec 4 (addr 5): owned B_20 (0x07 tail) on cylinder (back 4 -> 0x11)
    let jet_cyl_pl = compact_0x20_line_payload(
        0x11,
        0.0,
        2.0,
        std::f64::consts::FRAC_PI_2 * cyl_radius,
        6.0,
        &[0x07, 0x01, 0x01, 0x00],
    );

    // Rec 5 (addr 6): B_2c extrusion along Z using Rec 4 (back 1 -> 0x05)
    let mut ext_pl = vec![0x05];
    for val in [0.0_f64, 0.0, 1.0, 0.0, 4.0, 1.0, 0.0, 0.0, 1.0] {
        ext_pl.extend_from_slice(&val.to_le_bytes());
    }
    ext_pl.extend_from_slice(&[0x05, 0x05]);

    // Rec 6 (addr 7): B_18 rep on B_2c (back 1 -> 0x05)
    let r18_pl = uv_line_payload(0x05);

    // Rec 7 (addr 8): B_5e edge placeholder
    let e5_pl = [0x03, 0x03, 0x03, 0x03, 0x03, 0x21];

    // Rec 8 (addr 9): B_5f face carrier pointing to Rec 5 (back 3 -> 0x0d), owners Rec 9/10 (0x03, 0x07)
    let f5_pl = vec![0x83, 0x0d, 0x03, 0x07, 0x05];

    // Rec 9 (addr 10): B_62 owner0 (rep Rec 6 back 3 -> 0x0d, edge Rec 7 back 2 -> 0x09, carrier Rec 5 back 4 -> 0x11)
    let o62_0_pl = vec![0x85, 0x0d, 0x09, 0x0d, 0x09, 0x11, 0x01];

    // Rec 10 (addr 11): B_62 owner1 (rep Rec 6 back 4 -> 0x11, edge Rec 7 back 3 -> 0x0d, carrier Rec 5 back 5 -> 0x15)
    let o62_1_pl = vec![0x85, 0x11, 0x0d, 0x11, 0x0d, 0x15, 0x01];

    // Rec 11 (addr 12): wide-extrap A_20 (260 sites) on sphere Rec 1 (back 10 -> 0x29)
    let count = 260usize;
    let sph_du = std::f64::consts::FRAC_PI_2 * sph_radius / 259.0;
    let mut wide_pl = vec![0x29, 0x15, 0x08, 0x04, 0x01, 0x08, 0x11];
    for i in 0..count {
        wide_pl.extend_from_slice(&f64::from(u32::try_from(i).expect("i")).to_le_bytes());
    }
    wide_pl.extend_from_slice(&[0x14, 0x04, 0x01]);
    for lane in 0..4 {
        for i in 0..count {
            let fi = f64::from(u32::try_from(i).expect("i"));
            let val = match lane {
                0 => fi * sph_du,
                1 => 0.25 * sph_radius,
                2 => sph_du,
                _ => 0.0,
            };
            wide_pl.extend_from_slice(&val.to_le_bytes());
        }
    }
    wide_pl.push(0x05);
    for _ in 0..(2 * count) {
        wide_pl.extend_from_slice(&0.0_f64.to_le_bytes());
    }
    for k in [0.0_f64, 259.0] {
        wide_pl.extend_from_slice(&k.to_le_bytes());
    }
    wide_pl.extend_from_slice(&[0x07, 0x01, 0x01, 0x00]);

    // Rec 12 (addr 13): B_21 (0x1e) cubic on cone Rec 2 (back 10 -> 0x29)
    let mut p1e_cone = vec![0x29, 0x1e];
    p1e_cone.extend_from_slice(&1.0_f64.to_le_bytes());
    p1e_cone.extend_from_slice(&[0x0d, 0x09, 0x0c]);
    for k in [0.0_f64, 1.0] {
        p1e_cone.extend_from_slice(&k.to_le_bytes());
    }
    let cone_u_end = std::f64::consts::FRAC_PI_2 * cone_scale;
    for i in 0..4 {
        let frac = f64::from(i) / 3.0;
        p1e_cone.extend_from_slice(&(frac * cone_u_end).to_le_bytes());
        p1e_cone.extend_from_slice(&(2.0 + frac * 6.0).to_le_bytes());
    }

    // Rec 13 (addr 14): B_21 (0x3e with explicit mults 0x04) on torus Rec 3 (back 10 -> 0x29)
    let mut p3e_torus = vec![0x29, 0x3e];
    p3e_torus.extend_from_slice(&1.0_f64.to_le_bytes());
    p3e_torus.extend_from_slice(&[0x05, 0x09, 0x04]);
    for k in [0.0_f64, 1.0] {
        p3e_torus.extend_from_slice(&k.to_le_bytes());
    }
    p3e_torus.extend_from_slice(&[0x09, 0x09]);
    let tor_u_end = std::f64::consts::FRAC_PI_2 * maj_scale;
    let tor_v_end = std::f64::consts::FRAC_PI_3 * min_scale;
    p3e_torus.extend_from_slice(&0.0_f64.to_le_bytes());
    p3e_torus.extend_from_slice(&0.0_f64.to_le_bytes());
    p3e_torus.extend_from_slice(&tor_u_end.to_le_bytes());
    p3e_torus.extend_from_slice(&tor_v_end.to_le_bytes());
    p3e_torus.push(0x01);

    let stream = [
        a5_or_b2_frame(0xb2, 0x28, 0x05, &cyl_pl),
        a5_or_b2_frame(0xb2, 0x2a, 0x05, &sph_pl),
        a5_or_b2_frame(0xb2, 0x29, 0x05, &cone_pl),
        a5_or_b2_frame(0xb2, 0x2b, 0x05, &torus_pl),
        a5_or_b2_frame(0xb2, 0x20, 0x05, &jet_cyl_pl),
        a5_or_b2_frame(0xb2, 0x2c, 0x05, &ext_pl),
        a5_or_b2_frame(0xb2, 0x18, 0x05, &r18_pl),
        a5_or_b2_frame(0xb2, 0x5e, 0x05, &e5_pl),
        a5_or_b2_frame(0xb2, 0x5f, 0x05, &f5_pl),
        a5_or_b2_frame(0xb2, 0x62, 0x05, &o62_0_pl),
        a5_or_b2_frame(0xb2, 0x62, 0x05, &o62_1_pl),
        a5_or_b2_frame(0xa5, 0x20, 0x05, &wide_pl),
        a5_or_b2_frame(0xb2, 0x21, 0x05, &p1e_cone),
        a5_or_b2_frame(0xb2, 0x21, 0x05, &p3e_torus),
    ]
    .concat();
    let records = crate::wire::records::consolidated_records(&stream);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&stream, &arena, &policy)
        .expect("context");
    let journal = AllocationJournal::with_sources(&stream, &[], &records);
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface {
        id: SurfaceId::mint("catia:test:cyl-ext#0").expect("id"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        source_object: Some(
            crate::assemble::cgm_source_key("carrier", format_args!("{:06x}", 9)).expect("key"),
        ),
    });
    let mut annotations = AnnotationBuilder::new();
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let face_carriers = unique_5f_carriers(&stream, &[], &records, &journal);
    let bound = bind_journal_standard_surfaces(
        &ctx,
        &mut ir,
        &mut annotations,
        JournalCarrierSource {
            data: &stream,
            sources: &[],
            records: &records,
            journal: &journal,
            face_carriers: &face_carriers,
            a5_carriers: &[],
            tables: &FileCarrierTables::default(),
        },
        &mut refusal,
    )
    .expect("bind");
    assert_eq!(bound, 1);

    let tables = CarrierTables::build(&stream, &records, &mut refusal);
    let a5_by_pos = HashMap::new();
    let resolver = tables.resolver(&ctx, &stream, &[], &journal, &a5_by_pos);
    let (cyl_geom, cyl_chart) = resolver
        .resolve_surface_and_chart(&records[0], None, &mut refusal, 0)
        .expect("no err")
        .expect("cyl");
    let (sph_geom, sph_chart) = resolver
        .resolve_surface_and_chart(&records[1], None, &mut refusal, 0)
        .expect("no err")
        .expect("sph");
    let (cone_geom, cone_chart) = resolver
        .resolve_surface_and_chart(&records[2], None, &mut refusal, 0)
        .expect("no err")
        .expect("cone");
    let (tor_geom, tor_chart) = resolver
        .resolve_surface_and_chart(&records[3], None, &mut refusal, 0)
        .expect("no err")
        .expect("torus");

    // Verify swept extrusion surface directrix at t=0.5 uses scaled cylinder chart
    let SurfaceGeometry::Procedural {
        cache: Some(ext_surf),
        ..
    } = &ir.geometry.surfaces[0].geometry
    else {
        panic!("expected bound procedural extrusion surface");
    };
    let [cu_cyl, cv_cyl] = cyl_chart.point([0.25 * std::f64::consts::PI * cyl_radius, 5.0]);
    let expected_cyl = eval::decode::surface_point_solved(
        EvaluationAdmission::Standard,
        &cyl_geom,
        cu_cyl,
        cv_cyl,
    )
    .expect("cyl pt")
    .get();
    let got_ext =
        eval::decode::surface_point_solved(EvaluationAdmission::Standard, ext_surf, 0.5, 0.0)
            .expect("ext pt")
            .get();
    assert!(
        got_ext.distance(expected_cyl) < tol,
        "extrusion directrix did not apply cylinder chart: dist={}",
        got_ext.distance(expected_cyl)
    );

    // Wide-extrap A_20 on sphere (t = 129.5 -> u = (PI/4)*R, v = 0.25*R)
    let (sph_curve, _) = resolver
        .decode_3d_curve(11, &records[11], None, &mut refusal, 0)
        .expect("no err")
        .expect("wide sphere curve");
    let sph_cg = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(sph_curve));
    let got_sph = eval::decode::curve_point(EvaluationAdmission::Standard, &sph_cg, 129.5)
        .expect("sph curve pt")
        .get();
    let [cu_sph, cv_sph] =
        sph_chart.point([0.25 * std::f64::consts::PI * sph_radius, 0.25 * sph_radius]);
    let expected_sph = eval::decode::surface_point_solved(
        EvaluationAdmission::Standard,
        &sph_geom,
        cu_sph,
        cv_sph,
    )
    .expect("sph pt")
    .get();
    assert!(got_sph.distance(expected_sph) < tol);

    // 0x21 (0x1e) on cone (t = 0.5 -> u = (PI/4)*cone_scale, v = 5.0)
    let (cone_curve, _) = resolver
        .decode_3d_curve(12, &records[12], None, &mut refusal, 0)
        .expect("no err")
        .expect("cone curve");
    let cone_cg = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(cone_curve));
    let got_cone = eval::decode::curve_point(EvaluationAdmission::Standard, &cone_cg, 0.5)
        .expect("cone curve pt")
        .get();
    let [cu_cone, cv_cone] = cone_chart.point([0.5 * cone_u_end, 5.0]);
    let expected_cone = eval::decode::surface_point_solved(
        EvaluationAdmission::Standard,
        &cone_geom,
        cu_cone,
        cv_cone,
    )
    .expect("cone pt")
    .get();
    assert!(got_cone.distance(expected_cone) < tol);

    // 0x21 (0x3e/0x04) on torus (t = 0.5 -> u = 0.5*tor_u_end, v = 0.5*tor_v_end)
    let (tor_curve, _) = resolver
        .decode_3d_curve(13, &records[13], None, &mut refusal, 0)
        .expect("no err")
        .expect("torus curve");
    let tor_cg = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(tor_curve));
    let got_tor = eval::decode::curve_point(EvaluationAdmission::Standard, &tor_cg, 0.5)
        .expect("torus curve pt")
        .get();
    let [cu_tor, cv_tor] = tor_chart.point([0.5 * tor_u_end, 0.5 * tor_v_end]);
    let expected_tor = eval::decode::surface_point_solved(
        EvaluationAdmission::Standard,
        &tor_geom,
        cu_tor,
        cv_tor,
    )
    .expect("tor pt")
    .get();
    assert!(got_tor.distance(expected_tor) < tol);
}

#[test]
fn b2d_revolution_preserves_angular_chart_when_lifting_pcurves() {
    use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    // Rec 0 (addr 1): compact B_16 linear axial profile at x=10, y=0, z in [0, 5]
    let mut prof_pl = vec![0x05, 0x09, 0x0c];
    for k in [0.0_f64, 5.0] {
        prof_pl.extend_from_slice(&k.to_le_bytes());
    }
    prof_pl.push(0x01);
    for p in [[10.0_f64, 0.0, 0.0], [10.0, 0.0, 5.0]] {
        for c in p {
            prof_pl.extend_from_slice(&c.to_le_bytes());
        }
    }
    prof_pl.extend_from_slice(&[0x05, 0x05]);
    for v in [0.0_f64, 5.0, 1.0, 0.0] {
        prof_pl.extend_from_slice(&v.to_le_bytes());
    }
    prof_pl.extend_from_slice(&[0x00, 0x07]);

    // Rec 1 (addr 2): B_2d quarter-turn revolution [0, FRAC_PI_2] around Z
    let mut rev_pl = vec![0x05];
    for val in [
        0.0_f64,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        std::f64::consts::FRAC_PI_2,
        0.0,
        5.0,
    ] {
        rev_pl.extend_from_slice(&val.to_le_bytes());
    }
    rev_pl.extend_from_slice(&[0x05, 0x05]);
    for val in [1.0_f64, 1.0, 1.0, 0.0] {
        rev_pl.extend_from_slice(&val.to_le_bytes());
    }
    rev_pl.push(0x01);
    rev_pl.extend_from_slice(&std::f64::consts::FRAC_PI_4.to_le_bytes());

    // Rec 2 (addr 3): B_21 (0x1e) linear pcurve at u=2.5, v_ang(t) = FRAC_PI_2 * t, t in [0, 1]
    let mut pc_pl = vec![0x05, 0x1e];
    pc_pl.extend_from_slice(&1.0_f64.to_le_bytes());
    pc_pl.extend_from_slice(&[0x05, 0x09, 0x0c]);
    for k in [0.0_f64, 1.0] {
        pc_pl.extend_from_slice(&k.to_le_bytes());
    }
    for uv in [[2.5_f64, 0.0], [2.5, std::f64::consts::FRAC_PI_2]] {
        for val in uv {
            pc_pl.extend_from_slice(&val.to_le_bytes());
        }
    }

    let stream = [
        a5_or_b2_frame(0xb2, 0x16, 0x05, &prof_pl),
        a5_or_b2_frame(0xb2, 0x2d, 0x05, &rev_pl),
        a5_or_b2_frame(0xb2, 0x21, 0x05, &pc_pl),
    ]
    .concat();
    let records = crate::wire::records::consolidated_records(&stream);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&stream, &arena, &policy)
        .expect("context");
    let journal = AllocationJournal::with_sources(&stream, &[], &records);
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let tables = CarrierTables::build(&stream, &records, &mut refusal);
    let a5_by_pos = HashMap::new();
    let resolver = tables.resolver(&ctx, &stream, &[], &journal, &a5_by_pos);

    let (SolvedSurfaceGeometry::Nurbs(rev_surf), _) = resolver
        .resolve_surface_and_chart(&records[1], None, &mut refusal, 0)
        .expect("no err")
        .expect("rev surf")
    else {
        panic!("expected NURBS revolution");
    };
    let (lifted, _) = resolver
        .decode_3d_curve(2, &records[2], None, &mut refusal, 0)
        .expect("no err")
        .expect("lifted arc");
    let curve_geom = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(lifted));

    let angle = std::f64::consts::FRAC_PI_8;
    let got = eval::decode::curve_point(EvaluationAdmission::Standard, &curve_geom, 0.25)
        .expect("22.5 deg point")
        .get();
    let exact = Point3::new(10.0 * angle.cos(), 10.0 * angle.sin(), 2.5);
    assert!(
        got.distance(exact) < 1.0e-4,
        "revolution chart mismatch: got={got:?}, exact={exact:?}, dist={}",
        got.distance(exact)
    );
    let unwarped =
        eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, &rev_surf, 2.5, angle)
            .expect("unwarped pt")
            .get();
    assert!(unwarped.distance(exact) > 0.1);
}

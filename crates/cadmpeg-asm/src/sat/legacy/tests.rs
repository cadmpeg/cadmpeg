// SPDX-License-Identifier: Apache-2.0
//! Legacy field positions and coordinate conversion.

use crate::brep::{decode_with_header, AsmBrep, DecodePurpose};
use crate::sat::TextStream;
use cadmpeg_core::decode::DecodeContext;

fn decode_parsed(ctx: &DecodeContext<'_>, parsed: &TextStream, source: &[u8]) -> AsmBrep {
    let header = parsed.header.as_kernel_header();
    decode_with_header(
        ctx,
        &parsed.records,
        source,
        Some(&header),
        "stream",
        crate::asm_format!("sat"),
        DecodePurpose::Model,
    )
    .unwrap()
}

fn legacy_cone_band_stream(version: u32) -> String {
    use std::fmt::Write as _;
    let header = if version < 200 {
        ""
    } else {
        "1 T 4 ACIS 1 D\n2 0.01 0.001\n"
    };
    let shell_wire = if version < 107 { "" } else { "$-1 " };
    let u_scale = if version < 400 { "" } else { " 2" };
    let quarter = std::f64::consts::FRAC_PI_2;
    let mut source = format!(
        "{version} 0 1 0\n{header}\
body $-1 $1 $-1 $-1 #\n\
lump $-1 $-1 $2 $0 #\n\
shell $-1 $-1 $-1 $3 {shell_wire}$1 #\n\
face $-1 $-1 $4 $2 $-1 $5 forward single #\n\
loop $-1 $-1 $6 $3 #\n\
cone-surface $-1 0 0 0 0 0 1 2 0 0 1 I I 0.6 0.8{u_scale} forward I I I I #\n\
coedge $-1 $7 $9 $-1 $10 forward $4 $18 #\n\
coedge $-1 $8 $6 $-1 $11 forward $4 $19 #\n\
coedge $-1 $9 $7 $-1 $12 forward $4 $20 #\n\
coedge $-1 $6 $8 $-1 $13 reversed $4 $21 #\n\
edge $-1 $14 $15 $6 $22 forward #\n\
edge $-1 $15 $16 $7 $23 forward #\n\
edge $-1 $16 $17 $8 $24 forward #\n\
edge $-1 $14 $17 $9 $25 forward #\n\
vertex $-1 $10 $26 #\n\
vertex $-1 $11 $27 #\n\
vertex $-1 $12 $28 #\n\
vertex $-1 $13 $29 #\n"
    );
    for [u0, v0, u1, v1] in [
        [0.0, 0.0, 1.0, 0.0],
        [1.0, 0.0, 1.0, quarter],
        [1.0, quarter, 0.0, quarter],
        [0.0, quarter, 0.0, 0.0],
    ] {
        writeln!(
            source,
            "pcurve $-1 0 forward {{ exp_par_cur nubs 1 open 2 0 1 1 1 {u0} {v0} {u1} {v1} 0 \
             spline forward {{ ref 5 }} I I I I }} 0 0 #"
        )
        .unwrap();
    }
    source.push_str(
        "straight-curve $-1 2 0 0 0.6 0 0.8 I I #\n\
ellipse-curve $-1 0 0 1.6 0 0 1 3.2 0 0 1 I I #\n\
straight-curve $-1 0 3.2 1.6 0 -0.6 -0.8 I I #\n\
ellipse-curve $-1 0 0 0 0 0 1 2 0 0 1 I I #\n\
point $-1 2 0 0 #\npoint $-1 3.2 0 1.6 #\npoint $-1 0 3.2 1.6 #\npoint $-1 0 2 0 #\n\
End-of-ACIS-data\n",
    );
    source
}

#[test]
fn legacy_cone_pcurves_use_the_major_radius_as_u_scale() {
    let eval_ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for version in [106, 300, 400] {
        let source = legacy_cone_band_stream(version);
        crate::test_support::with_service_context(source.as_bytes(), |ctx| {
            let parsed = crate::sat::parse(ctx, source.as_bytes()).unwrap();
            let brep = decode_parsed(ctx, &parsed, source.as_bytes());
            assert_eq!(brep.pcurves.len(), 4, "save format {version}");
            let cone = brep.surfaces[0].geometry.solved().unwrap();
            let vertices: Vec<_> = brep
                .points
                .iter()
                .map(|point| point.position().get())
                .collect();
            assert_eq!(vertices.len(), 4);
            for pcurve in &brep.pcurves {
                let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs } =
                    &pcurve.geometry
                else {
                    panic!("NURBS pcurve expected");
                };
                for uv in nurbs.control_points() {
                    let uv = uv.get();
                    let point =
                        cadmpeg_ir::eval::decode::surface_point(&eval_ctx, cone, uv.u, uv.v)
                            .unwrap()
                            .get();
                    let miss = vertices
                        .iter()
                        .map(|vertex| point.distance(*vertex))
                        .fold(f64::INFINITY, f64::min);
                    assert!(
                        miss <= 1.0e-9,
                        "save format {version}: {point:?} misses every vertex by {miss}"
                    );
                }
            }
        })
        .unwrap();
    }
}

#[test]
fn exppc_decodes_on_plane_cone_sphere_and_torus_supports_with_plane_scaling() {
    let source = "600 0 1 0\n\
1 T 4 ACIS 1 D\n\
25.4 1e-6 1e-10\n\
body $-1 $1 $-1 $-1 #\n\
lump $-1 $-1 $2 $0 #\n\
shell $-1 $-1 $-1 $3 $-1 $1 #\n\
face $-1 $-1 $4 $2 $-1 $5 forward single #\n\
loop $-1 $-1 $6 $3 #\n\
plane-surface $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #\n\
coedge $-1 $6 $6 $-1 $7 forward $4 $8 #\n\
edge $-1 $9 $10 0 1 $6 $11 forward 7 unknown #\n\
pcurve $-1 0 forward { exppc nubs 1 open 2 0 1 1 1 0 0 2 3 0 \
plane 0 0 0 0 0 1 1 0 0 forward_v I I I I } 0 0 #\n\
vertex $-1 $7 $12 #\n\
vertex $-1 $7 $13 #\n\
straight-curve $-1 0 0 0 2 3 0 I I #\n\
point $-1 0 0 0 #\n\
point $-1 2 3 0 #\n\
pcurve $-1 0 forward { exppc nubs 1 open 2 0 1 1 1 0 0 1 1.5 0 \
cone 0 0 0 0 0 1 2 0 0 1 I I 0 1 2 forward I I I I } 0 0 #\n\
pcurve $-1 0 forward { exppc nubs 1 open 2 0 1 1 1 0 0 0.5 0.5 0 \
sphere 0 0 0 5 1 0 0 0 0 1 forward_v I I I I } 0 0 #\n\
pcurve $-1 0 forward { exppc nubs 1 open 2 0 1 1 1 0 0 0.5 0.5 0 \
torus 0 0 0 0 0 1 5 1 1 0 0 forward_v I I I I } 0 0 #\n\
End-of-ACIS-data\n";
    crate::test_support::with_service_context(source.as_bytes(), |ctx| {
        let parsed = crate::sat::parse(ctx, source.as_bytes()).unwrap();
        assert_eq!(parsed.legacy_cache_tail_records, 0);
        for (rec_idx, is_plane) in [(8, true), (14, false), (15, false), (16, false)] {
            let scope =
                crate::nurbs::toks::payload_subtype_toks(&parsed.records[rec_idx], 5, "exppc")
                    .unwrap_or_else(|| panic!("record {rec_idx} should type as exppc"));
            let pcurve = crate::nurbs::pcurve::explicit_pcurve_cache(scope)
                .unwrap_or_else(|| panic!("record {rec_idx} should decode BS2 pcurve"));
            let end = pcurve.control_points().last().unwrap().get();
            if is_plane {
                // Plane pcurve coordinates are lengths and scale by 25.4 mm / 10 (cm convention in tokens).
                assert!((end.u - 5.08).abs() < 1.0e-12, "scaled plane u: {}", end.u);
                assert!((end.v - 7.62).abs() < 1.0e-12, "scaled plane v: {}", end.v);
            } else {
                assert!(end.u > 0.0 && end.v > 0.0);
            }
        }
    })
    .unwrap();
}

#[test]
fn unstamped_exactsur_singularity_words_and_legacy_fallback_flag() {
    let typed = "600 0 1 0\n\
1 T 4 ACIS 1 D\n\
1 1e-6 1e-10\n\
spline-surface $-1 forward { exactsur full nurbs 1 1 both open open low high 2 2 \
0 1 1 1 0 1 1 1 0 0 0 1 10 0 0 1 0 10 0 1 10 10 0 1 0 0 0 0 0 0 0 F 1 F 0 F 1 F 0 } I I I I #\n\
End-of-ACIS-data\n";
    crate::test_support::with_service_context(typed.as_bytes(), |ctx| {
        let parsed = crate::sat::parse(ctx, typed.as_bytes()).unwrap();
        assert_eq!(parsed.legacy_cache_tail_records, 0);
        let table = crate::nurbs::toks::SubtypeTable::from_records(&parsed.records);
        let decoded = crate::nurbs::proc_surface::procedural_surface_resolving_refs(
            ctx,
            &parsed.records[0].tokens,
            &table,
        )
        .expect("exactsur should decode")
        .unwrap();
        assert!(matches!(
            decoded.definition(),
            crate::nurbs::proc_surface::DecodedProceduralSurfaceDefinition::Exact { .. }
        ));
    })
    .unwrap();

    let fallback = "500 0 1 0\n\
1 T 4 ACIS 1 D\n\
1 1e-6 1e-10\n\
spline-surface $-1 forward { exactsur full nubs 1 1 open open none none 2 2 \
0 1 1 1 0 1 1 1 0 0 0 10 0 0 0 10 0 10 10 0 0 unmodeled_token } I I I I #\n\
End-of-ACIS-data\n";
    crate::test_support::with_service_context(fallback.as_bytes(), |ctx| {
        let parsed = crate::sat::parse(ctx, fallback.as_bytes()).unwrap();
        assert_eq!(
            parsed.legacy_cache_tail_records, 1,
            "unmodeled tail must activate legacy cache-tail fallback"
        );
        let table = crate::nurbs::toks::SubtypeTable::from_records(&parsed.records);
        assert!(
            crate::nurbs::core::surface_cache_resolving_refs(
                ctx,
                &parsed.records[0].tokens,
                &table,
                crate::nurbs::core::SurfaceCacheFit::OnConstruction
            )
            .is_some(),
            "fallback must still recover solved NURBS cache"
        );
    })
    .unwrap();
}

#[test]
fn unstamped_sumsur_and_cacheless_rotsur_evaluate_geometrically() {
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::math::Point3;

    let eval_surface = |brep: AsmBrep, u: f64, v: f64| -> Point3 {
        let surface_id = brep.surfaces[0].id.clone();
        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.geometry.points = brep.points;
        ir.geometry.curves = brep.curves;
        ir.geometry.procedural_curves = brep
            .procedural_curves
            .into_iter()
            .map(|(_, curve)| curve)
            .collect();
        ir.geometry.pcurves = brep.pcurves;
        ir.geometry.surfaces = brep.surfaces;
        ir.geometry.procedural_surfaces = brep
            .procedural_surfaces
            .into_iter()
            .map(|(_, surface)| surface)
            .collect();
        let index = cadmpeg_ir::index::ModelIndex::build(&ir);
        cadmpeg_ir::eval::model_surface_point_by_id(
            EvaluationAdmission::Standard,
            &index,
            &surface_id,
            u,
            v,
        )
        .expect("procedural surface point")
        .get()
    };

    // sumsur: straight (u in [0, 5] along +X) + reversed intcurve (v in [-2, 0] along +Y) - origin (0,0,0)
    // Reversing intcurve maps t in [-2, 0] to (0, -t * 10 / 2, 0): at v=-2 -> (0, 10, 0), at v=0 -> (0, 0, 0).
    let sum_source = "600 0 1 0\n\
1 T 4 ACIS 1 D\n\
1 1e-6 1e-10\n\
body $-1 $1 $-1 $-1 #\n\
lump $-1 $-1 $2 $0 #\n\
shell $-1 $-1 $-1 $3 $-1 $1 #\n\
face $-1 $-1 $-1 $2 $-1 $4 forward single #\n\
spline-surface $-1 forward { sumsur \
straight 0 0 0 1 0 0 I I \
intcurve reversed { exactcur full nubs 1 open 2 0 1 2 1 0 0 0 0 10 0 0 null_surface null_surface nullbs nullbs I I 0 0 0 I I } I I \
0 0 0 none F 0 F 5 F -2 F 0 OPEN OPEN NON_SINGULAR NON_SINGULAR 0 0 0 0 0 0 } I I I I #\n\
End-of-ACIS-data\n";
    crate::test_support::with_service_context(sum_source.as_bytes(), |ctx| {
        let parsed = crate::sat::parse(ctx, sum_source.as_bytes()).unwrap();
        assert_eq!(parsed.legacy_cache_tail_records, 0);
        let brep = decode_parsed(ctx, &parsed, sum_source.as_bytes());
        assert_eq!(brep.surfaces.len(), 1);
        let pt = eval_surface(brep, 3.0, -2.0);
        let expected = Point3::new(3.0, 10.0, 0.0);
        assert!(
            pt.distance(expected) < 1.0e-9,
            "sumsur(3, -2) = {pt:?}, expected {expected:?}"
        );
    })
    .unwrap();

    // cacheless rotsur: line from (10, 0, 0) along +Z with u in [0, 4], revolved around +Z by [0, pi/2]
    let quarter = std::f64::consts::FRAC_PI_2;
    let rot_source = format!(
        "600 0 1 0\n\
1 T 4 ACIS 1 D\n\
1 1e-6 1e-10\n\
body $-1 $1 $-1 $-1 #\n\
lump $-1 $-1 $2 $0 #\n\
shell $-1 $-1 $-1 $3 $-1 $1 #\n\
face $-1 $-1 $-1 $2 $-1 $4 forward single #\n\
spline-surface $-1 forward {{ rotsur \
straight 10 0 0 0 0 1 F 0 F 4 \
0 0 0 0 0 1 \
none F 0 F 4 F 0 F {quarter} OPEN OPEN NON_SINGULAR NON_SINGULAR 0 0 0 0 0 0 }} I I I I #\n\
End-of-ACIS-data\n"
    );
    crate::test_support::with_service_context(rot_source.as_bytes(), |ctx| {
        let parsed = crate::sat::parse(ctx, rot_source.as_bytes()).unwrap();
        assert_eq!(parsed.legacy_cache_tail_records, 0);
        let brep = decode_parsed(ctx, &parsed, rot_source.as_bytes());
        assert_eq!(brep.surfaces.len(), 1);
        let pt = eval_surface(brep, 2.5, quarter);
        let expected = Point3::new(0.0, 10.0, 2.5);
        assert!(
            pt.distance(expected) < 1.0e-9,
            "rotsur(2.5, pi/2) = {pt:?}, expected {expected:?}"
        );
    })
    .unwrap();
}

#[test]
fn unstamped_surfintcur_projects_intersection_and_implicit_pcurve() {
    let source = "600 0 1 0\n\
1 T 4 ACIS 1 D\n\
1 1e-6 1e-10\n\
intcurve-curve $-1 forward { surfintcur full \
nubs 1 open 2 0 1 10 1 0 0 0 10 0 0 0 \
plane 0 0 0 0 0 1 1 0 0 forward_v I I I I \
plane 0 0 0 0 1 0 1 0 0 forward_v I I I I \
nubs 1 open 2 0 1 10 1 0 0 10 0 \
nubs 1 open 2 0 1 10 1 0 0 10 0 \
F 0 F 10 0 0 0 } I I #\n\
End-of-ACIS-data\n";
    crate::test_support::with_service_context(source.as_bytes(), |ctx| {
        let parsed = crate::sat::parse(ctx, source.as_bytes()).unwrap();
        assert_eq!(parsed.legacy_cache_tail_records, 0);
        let table = crate::nurbs::toks::SubtypeTable::from_records(&parsed.records);
        let decoded = crate::nurbs::proc_curve::procedural_curve_resolving_refs(
            ctx,
            &parsed.records[0].tokens,
            &table,
        )
        .expect("surfintcur should decode")
        .unwrap();
        assert!(matches!(
            decoded.construction,
            crate::nurbs::proc_curve::ProceduralCurveConstruction::Intersection(_, None)
        ));
        let (pcurve, _) = crate::nurbs::proc_curve::pcurve_for_selector_with_construction(
            ctx,
            &parsed.records[0].tokens,
            1,
            &table,
            &|| Some(Ok(decoded.clone())),
        )
        .expect("selector 1 pcurve should resolve")
        .unwrap();
        let end = pcurve.control_points().last().unwrap().get();
        assert!((end.u - 10.0).abs() < 1.0e-9 && end.v.abs() < 1.0e-9);
    })
    .unwrap();
}

#[test]
fn cacheless_parcur_does_not_steal_nested_support_path_curve_via_ref() {
    use cadmpeg_ir::math::Point3;
    let eval_ctx = cadmpeg_core::decode::test_support::service_decode_context();

    // Record 0: sweepsur (sub#0) whose nested path curve (sub#1, offsetintcur) lies along Z=0,
    // while the solved NURBS surface lies at Z=5.
    // Record 1: parcur summary whose support is `spline forward { ref 0 }` (the sweepsur) with
    // isoline u=0, v in [0, 10].
    // Direct-ownership ref resolution must NOT walk into { ref 0 } -> { ref 1 } and steal the Z=0 path.
    let source = "600 0 1 0\n\
1 T 4 ACIS 1 D\n\
1 1e-6 1e-10\n\
spline-surface $-1 forward { sweepsur normal \
straight 0 0 5 1 0 0 F 0 F 2 \
intcurve forward { exactcur full nubs 1 open 2 0 1 10 1 0 0 0 0 10 0 0 null_surface null_surface nullbs nullbs I I 0 0 0 I I } I I \
normal 0 1 0 0 0 0 1 0 0 0 0 1 0 1 0 0 10 0 0 0 0 0 0 0 0 \
full nubs 1 1 open open none none 2 2 0 1 2 1 0 1 10 1 \
0 0 5 2 0 5 0 10 5 2 10 5 0 0 0 0 0 0 0 } I I I I #\n\
intcurve-curve $-1 forward { parcur summary 2 0 10 0.01 OPEN \
spline forward { ref 0 } I I I I \
null_surface \
nubs 1 open 2 0 1 10 1 0 0 0 10 \
nullbs I I 0 0 0 surf1 } I I #\n\
End-of-ACIS-data\n";
    crate::test_support::with_service_context(source.as_bytes(), |ctx| {
        let parsed = crate::sat::parse(ctx, source.as_bytes()).unwrap();
        let table = crate::nurbs::toks::SubtypeTable::from_records(&parsed.records);
        let parcur_toks = &parsed.records[1].tokens;
        assert!(
            crate::nurbs::core::curve_cache_resolving_refs(parcur_toks, &table).is_none(),
            "parcur summary owns a non-ref subtype and must not steal nested curve caches through refs"
        );
        let isoline = crate::nurbs::proc_curve::par_int_cur_isoline(ctx, parcur_toks, Some(&table))
            .expect("parcur isoline should decode")
            .unwrap();
        let start = cadmpeg_ir::eval::decode::curve_point(
            &eval_ctx,
            &cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(isoline.clone()),
            0.0,
        )
        .unwrap()
        .get();
        let end = cadmpeg_ir::eval::decode::curve_point(
            &eval_ctx,
            &cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(isoline),
            10.0,
        )
        .unwrap()
        .get();
        assert!(start.distance(Point3::new(0.0, 0.0, 5.0)) < 1.0e-9, "start={start:?}");
        assert!(end.distance(Point3::new(0.0, 10.0, 5.0)) < 1.0e-9, "end={end:?}");
    })
    .unwrap();
}

#[test]
fn unstamped_acis5_ruled_two_section_skinsur_and_parcur_decode() {
    use cadmpeg_ir::math::Point3;
    let eval_ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let source = "500 0 1 0\n\
7 Unknown 13 ACIS 5.0.1 NT 24 Wed Jun 16 13:55:18 1999\n\
1 1e-6 1e-10\n\
spline-surface $-1 forward { skinsur FALSE ISO SKIN 2 \
-1 -1 -1 -1 0 straight 0 0 0 1 0 0 F 0 F 10 0 0 0 null_surface 0 8 null_law \
-1 -1 -1 -1 1 straight 0 0 5 1 0 0 F 0 F 10 0 0 0 null_surface 0 8 null_law \
0 full nubs 1 1 open open none none 2 2 0 1 10 1 0 1 1 1 \
0 0 0 10 0 0 0 0 5 10 0 5 0.001 0 0 0 0 0 0 } I I I I #\n\
intcurve-curve $-1 forward { parcur summary 2 0 1 0.001 OPEN \
spline forward { ref 0 } I I I I null_surface \
nubs 1 open 2 0 1 1 1 0 0 0 1 nullbs I I 0 0 0 surf1 } I I #\n\
End-of-ACIS-data\n";
    crate::test_support::with_service_context(source.as_bytes(), |ctx| {
        let parsed = crate::sat::parse(ctx, source.as_bytes()).unwrap();
        let table = crate::nurbs::toks::SubtypeTable::from_records(&parsed.records);
        let decoded = crate::nurbs::proc_surface::procedural_surface_resolving_refs(
            ctx,
            &parsed.records[0].tokens,
            &table,
        )
        .expect("skinsur should decode")
        .unwrap();
        assert!(matches!(
            decoded.definition(),
            crate::nurbs::proc_surface::DecodedProceduralSurfaceDefinition::Ruled { .. }
        ));
        let isoline = crate::nurbs::proc_curve::par_int_cur_isoline(
            ctx,
            &parsed.records[1].tokens,
            Some(&table),
        )
        .expect("parcur on skinsur should decode")
        .unwrap();
        let start = cadmpeg_ir::eval::decode::curve_point(
            &eval_ctx,
            &cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(isoline.clone()),
            0.0,
        )
        .unwrap()
        .get();
        let end = cadmpeg_ir::eval::decode::curve_point(
            &eval_ctx,
            &cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(isoline),
            1.0,
        )
        .unwrap()
        .get();
        assert!(
            start.distance(Point3::new(0.0, 0.0, 0.0)) < 1.0e-9,
            "start={start:?}"
        );
        assert!(
            end.distance(Point3::new(0.0, 0.0, 5.0)) < 1.0e-9,
            "end={end:?}"
        );
    })
    .unwrap();
}

#[test]
fn extended_base_strip_skips_attribute_records() {
    let source = "1500 0 1 0\n\
4 ACIS 4 15.0 9 Synthetic\n\
10 1e-6 1e-10\n\
body $-1 -1 -1 $-1 0 $-1 $-1 $-1 #\n\
rgb_color-st-attrib $-1 -1 99 $-1 $-1 $0 1 0 0 #\n\
End-of-ACIS-data\n";
    crate::test_support::with_service_context(source.as_bytes(), |ctx| {
        let parsed = crate::sat::parse(ctx, source.as_bytes()).unwrap();
        assert_eq!(parsed.records[1].name, "rgb_color-st-attrib");
        assert_eq!(
            parsed.records[1].tokens.get(2),
            Some(&crate::sab::Token::Long(99))
        );
        assert_eq!(parsed.removed.base_integers, 1);
        assert_eq!(parsed.removed.base_deviations, 0);
    })
    .unwrap();
}

#[test]
fn extended_base_strip_reports_non_constant_deviations() {
    let source = "2000 0 1 0\n\
4 ACIS 4 20.0 9 Synthetic\n\
10 1e-6 1e-10\n\
body $-1 0 42 $-1 7 $-1 $-1 $-1 #\n\
End-of-ACIS-data\n";
    crate::test_support::with_service_context(source.as_bytes(), |ctx| {
        let parsed = crate::sat::parse(ctx, source.as_bytes()).unwrap();
        assert_eq!(parsed.removed.base_integers, 1);
        assert_eq!(parsed.removed.body_integers, 1);
        assert_eq!(parsed.removed.base_deviations, 1);
        assert_eq!(parsed.removed.body_deviations, 1);
        assert!(parsed.removed.loss_text().is_some());
    })
    .unwrap();
}

#[test]
fn revision_skinsur_with_null_pcurve_keeps_present_bounds() {
    let source = "23200 0 1 0\n\
4 ACIS 4 23.0 9 Synthetic\n\
10 1e-6 1e-10\n\
spline-surface $-1 -1 $-1 forward { skinsur 0 F T F 2 \
-1 -1 -1 -1 0 straight 0 0 0 1 0 0 F 0 F 10 0 0 0 null_surface 0 @8 null_law null_pcurve \
-1 -1 -1 -1 1 straight 0 0 5 1 0 0 F 0 F 10 0 0 0 null_surface 0 @8 null_law null_pcurve \
0 full nubs 1 1 open open none none 2 2 0 1 10 1 0 1 1 1 \
0 0 0 10 0 0 0 0 5 10 0 5 0.001 0 0 0 0 0 0 } I I I I #\n\
End-of-ASM-data\n";
    crate::test_support::with_service_context(source.as_bytes(), |ctx| {
        let parsed = crate::sat::parse(ctx, source.as_bytes()).unwrap();
        let table = crate::nurbs::toks::SubtypeTable::from_records(&parsed.records);
        let decoded = crate::nurbs::proc_surface::procedural_surface_resolving_refs(
            ctx,
            &parsed.records[0].tokens,
            &table,
        )
        .expect("skinsur with revision flags and null_pcurve should decode")
        .unwrap();
        assert!(matches!(
            decoded.definition(),
            crate::nurbs::proc_surface::DecodedProceduralSurfaceDefinition::Ruled { .. }
        ));
    })
    .unwrap();
}

#[test]
fn cacheless_sumsur_support_resolves_intersection_support_surface() {
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::math::Point3;

    // Record 7 (subtype ref 0): cacheless sumsur (straight along +X in [0, 10], straight-nurbs along +Y in [0, 10]).
    // Record 8: surfintcur lying on z=0 plane and sumsur along u=t, v=t (t in [0, 10]).
    let source = "600 0 13 0\n\
1 T 4 ACIS 1 D\n\
1 1e-6 1e-10\n\
body $-1 $1 $-1 $-1 #\n\
lump $-1 $-1 $2 $0 #\n\
shell $-1 $-1 $-1 $3 $-1 $1 #\n\
face $-1 $-1 $4 $2 $-1 $7 forward single #\n\
loop $-1 $-1 $5 $3 #\n\
coedge $-1 $5 $5 $-1 $6 forward $4 $-1 #\n\
edge $-1 $9 0 $10 10 $5 $8 forward 7 unknown #\n\
spline-surface $-1 forward { sumsur \
straight 0 0 0 1 0 0 I I \
intcurve forward { exactcur full nubs 1 open 2 0 1 10 1 0 0 0 0 10 0 0 null_surface null_surface nullbs nullbs I I 0 0 0 I I } I I \
0 0 0 none F 0 F 10 F 0 F 10 OPEN OPEN NON_SINGULAR NON_SINGULAR 0 0 0 0 0 0 } I I I I #\n\
intcurve-curve $-1 forward { surfintcur full \
nubs 1 open 2 0 1 10 1 0 0 0 10 10 0 0 \
spline forward { ref 0 } I I I I \
plane 0 0 0 0 0 1 1 0 0 forward_v I I I I \
nubs 1 open 2 0 1 10 1 0 0 10 10 \
nullbs \
F 0 F 10 0 0 0 } I I #\n\
vertex $-1 $6 $11 #\n\
vertex $-1 $6 $12 #\n\
point $-1 0 0 0 #\n\
point $-1 10 10 0 #\n\
End-of-ACIS-data\n";
    crate::test_support::with_service_context(source.as_bytes(), |ctx| {
        let parsed = crate::sat::parse(ctx, source.as_bytes()).unwrap();
        assert_eq!(parsed.legacy_cache_tail_records, 0);
        let brep = decode_parsed(ctx, &parsed, source.as_bytes());
        assert_eq!(brep.procedural_curves.len(), 1);
        let pc = &brep.procedural_curves[0].1;
        assert_eq!(
            pc.unmapped_support_sides().count(),
            0,
            "cacheless sumsur side with pcurve must emit a neutral Sum support surface"
        );
        let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Intersection {
            context,
            ..
        } = pc.definition()
        else {
            panic!("expected intersection procedural curve");
        };
        let support_id = context.sides()[0]
            .surface
            .as_ref()
            .expect("side 0 support surface should be emitted")
            .clone();
        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.geometry.points = brep.points;
        ir.geometry.curves = brep.curves;
        ir.geometry.procedural_curves = brep
            .procedural_curves
            .into_iter()
            .map(|(_, curve)| curve)
            .collect();
        ir.geometry.pcurves = brep.pcurves;
        ir.geometry.surfaces = brep.surfaces;
        ir.geometry.procedural_surfaces = brep
            .procedural_surfaces
            .into_iter()
            .map(|(_, surface)| surface)
            .collect();
        let index = cadmpeg_ir::index::ModelIndex::build(&ir);
        let pt = cadmpeg_ir::eval::model_surface_point_by_id(
            EvaluationAdmission::Standard,
            &index,
            &support_id,
            4.0,
            4.0,
        )
        .expect("emitted sum support evaluates")
        .get();
        let expected = Point3::new(4.0, 4.0, 0.0);
        assert!(
            pt.distance(expected) < 1.0e-9,
            "sum support(4, 4) = {pt:?}, expected {expected:?}"
        );
    })
    .unwrap();
}

#[test]
fn unstamped_rbblnsur_with_summary_tail_decodes_as_blend() {
    let source = "500 0 1 0\n\
7 Unknown 13 ACIS 5.0.1 NT 24 Wed Aug 11 22:26:29 1999\n\
1 1e-6 1e-10\n\
spline-surface $-1 reversed { rbblnsur \
11 blendsupsur cone 0 0 0 0 0 1 5 0 0 1 I I 0 1 5 forward I I I I null_curve nullbs 0 0 0 \
11 blendsupsur plane 0 0 0 0 1 0 1 0 0 forward_v I I I I null_curve nullbs 0 0 0 \
ellipse 0 0 0 0 0 1 5 0 0 1 F 0 F 1.5707963267948966 \
-2 -2 no_radius F 0 F 1 I I 1 0.05 0.04 1 \
summary 3 0 0.5 1 2 0 1 0.04 OPEN OPEN NON_SINGULAR NON_SINGULAR \
0 0 0 0 0 0 } I I I I #\n\
End-of-ACIS-data\n";
    crate::test_support::with_service_context(source.as_bytes(), |ctx| {
        let parsed = crate::sat::parse(ctx, source.as_bytes()).unwrap();
        assert_eq!(parsed.legacy_cache_tail_records, 0);
        let table = crate::nurbs::toks::SubtypeTable::from_records(&parsed.records);
        let decoded = crate::nurbs::proc_surface::procedural_surface_resolving_refs(
            ctx,
            &parsed.records[0].tokens,
            &table,
        )
        .expect("unstamped rbblnsur with summary tail should decode")
        .unwrap();
        assert_eq!(
            decoded.cache_fit_tolerance(),
            None,
            "summary tail carries no solved surface cache fit tolerance"
        );
        let crate::nurbs::proc_surface::DecodedProceduralSurfaceDefinition::Blend {
            supports,
            spine,
            radius_offsets,
            cross_section,
            native,
        } = decoded.definition()
        else {
            panic!("expected Blend definition");
        };
        assert!(supports[0].is_some() && supports[1].is_some());
        assert!(spine.is_some());
        assert_eq!(*radius_offsets, [-2.0, -2.0]);
        assert_eq!(
            *cross_section,
            cadmpeg_ir::geometry::blends::BlendCrossSection::Circular
        );
        assert!(native.is_none());
    })
    .unwrap();
}

#[test]
fn save_format_106_numeric_bounds_decode_spline_intcurve_and_pcurve_geometrically() {
    use cadmpeg_ir::eval::decode::{curve_point, pcurve_uv, surface_point};
    use cadmpeg_ir::math::Point3;

    // Quarter-cylinder patch encoded as rational 2x1 B-spline surface with
    // numeric optional bounds (`0` absent, `1 <value>` present), matching
    // legacy ACIS 106 serialization.
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let source = format!(
        "106 10 1 0\n\
body $-1 $1 $-1 $-1 #\n\
lump $-1 $-1 $2 $0 #\n\
shell $-1 $-1 $-1 $3 $1 #\n\
face $-1 $-1 $4 $2 $-1 $5 0 0 #\n\
loop $-1 $-1 $6 $3 #\n\
spline-surface $-1 0 {{ exactsur nurbs 2 1 both open open none none 2 2 \
0 2 1 2 0 1 10 1 \
10 0 0 1 10 10 0 {w} 0 10 0 1 \
10 0 10 1 10 10 10 {w} 0 10 10 1 0 }} 1 0 1 1 1 0 1 10 #\n\
coedge $-1 $6 $6 $-1 $7 0 $4 $8 #\n\
edge $-1 $9 $10 $6 $11 0 #\n\
pcurve $-1 0 0 {{ exppc nubs 1 open 2 0 1 1 1 0 0 1 0 0 spline 0 {{ ref 0 }} 1 0 1 1 1 0 1 10 }} 0 0 #\n\
vertex $-1 $7 $12 #\n\
vertex $-1 $7 $13 #\n\
intcurve-curve $-1 0 {{ exactcur nurbs 2 open 2 0 2 1 2 \
10 0 0 1 10 10 0 {w} 0 10 0 1 0 null_surface null_surface nullbs nullbs }} 1 0 1 1 #\n\
point $-1 10 0 0 #\n\
point $-1 0 10 0 #\n\
End-of-ACIS-data\n"
    );
    let eval_ctx = cadmpeg_core::decode::test_support::service_decode_context();
    crate::test_support::with_service_context(source.as_bytes(), |ctx| {
        let parsed = crate::sat::parse(ctx, source.as_bytes()).unwrap();
        assert_eq!(parsed.legacy_cache_tail_records, 0);
        let brep = decode_parsed(ctx, &parsed, source.as_bytes());
        assert_eq!(brep.surfaces.len(), 1);
        assert_eq!(brep.curves.len(), 1);
        assert_eq!(brep.pcurves.len(), 1);
        assert!(
            brep.surfaces[0].geometry.solved().is_some(),
            "spline-surface must decode to a solved NURBS surface"
        );
        assert!(
            brep.curves[0].geometry.solved().is_some(),
            "intcurve-curve must decode to a solved NURBS curve"
        );
        let surface = &brep.surfaces[0].geometry;
        let curve = &brep.curves[0].geometry;
        let pcurve = &brep.pcurves[0].geometry;
        for i in 0..=8 {
            let t = f64::from(i) / 8.0;
            let uv = pcurve_uv(&eval_ctx, pcurve, t).unwrap().get();
            let on_surf = surface_point(&eval_ctx, surface, uv.u, uv.v).unwrap().get();
            let on_curve = curve_point(&eval_ctx, curve, t).unwrap().get();
            let dist = Point3::distance(on_surf, on_curve);
            assert!(dist < 1.0e-12, "t={t}: dist={dist}");
        }
        let v0 = brep.points[0].position().get();
        let v1 = brep.points[1].position().get();
        let c0 = curve_point(&eval_ctx, curve, 0.0).unwrap().get();
        let c1 = curve_point(&eval_ctx, curve, 1.0).unwrap().get();
        assert!(Point3::distance(c0, v0) < 1.0e-12);
        assert!(Point3::distance(c1, v1) < 1.0e-12);
    })
    .unwrap();
}

#[test]
fn cacheless_rbblnsur_intersection_support_resolves_to_blend_slot() {
    let source = "500 0 1 0\n\
7 Unknown 13 ACIS 5.0.1 NT 24 Wed Aug 11 22:26:29 1999\n\
1 1e-6 1e-10\n\
spline-surface $-1 reversed { rbblnsur \
11 blendsupsur cone 0 0 0 0 0 1 5 0 0 1 I I 0 1 5 forward I I I I null_curve nullbs 0 0 0 \
11 blendsupsur plane 0 0 0 0 1 0 1 0 0 forward_v I I I I null_curve nullbs 0 0 0 \
ellipse 0 0 0 0 0 1 5 0 0 1 F 0 F 1.5707963267948966 \
-2 -2 no_radius F 0 F 1 I I 1 0.05 0.04 1 \
summary 3 0 0.5 1 2 0 1 0.04 OPEN OPEN NON_SINGULAR NON_SINGULAR \
0 0 0 0 0 0 } I I I I #\n\
intcurve-curve $-1 forward { surfintcur full nubs 1 open 2 0 1 1 1 \
0 0 0 1 0 0 0.001 \
spline forward { ref 0 } I I I I \
plane 0 0 0 0 0 1 1 0 0 forward_v I I I I \
nubs 1 open 2 0 1 1 1 0 2 1 5 nullbs \
F 0 F 1 0 0 0 } I I #\n\
End-of-ACIS-data\n";
    crate::test_support::with_service_context(source.as_bytes(), |ctx| {
        let parsed = crate::sat::parse(ctx, source.as_bytes()).unwrap();
        let table = crate::nurbs::toks::SubtypeTable::from_records(&parsed.records);
        let decoded = crate::nurbs::proc_curve::procedural_curve_resolving_refs(
            ctx,
            &parsed.records[1].tokens,
            &table,
        )
        .expect("surfintcur should decode")
        .unwrap();
        let crate::nurbs::proc_curve::ProceduralCurveConstruction::Intersection(context, _) =
            decoded.construction
        else {
            panic!("expected Intersection construction");
        };
        assert!(
            matches!(
                &context.surfaces[0],
                crate::nurbs::proc_curve::SupportSlot::Blend(_)
            ),
            "cacheless rbblnsur support should resolve to SupportSlot::Blend"
        );
        let pcurve = context.pcurves[0]
            .as_ref()
            .expect("blend support pcurve should be retained");
        let poles = pcurve.control_points();
        assert_eq!(poles[0].get(), cadmpeg_ir::math::Point2::new(2.0, 0.0));
        assert_eq!(poles[1].get(), cadmpeg_ir::math::Point2::new(5.0, 1.0));
    })
    .unwrap();
}

#[test]
fn unstamped_pipesur_with_rail_evaluates_exact_tube_and_supports_ref_and_surfintcur() {
    // Straight spine along +X: C(v) = (v, 0, 0), T = (1, 0, 0).
    // Parallel rail offset along +Y: R(v) = (v, 2, 0), n = (0, 1, 0), b = T × n = (0, 0, 1).
    // So S(u, v) = (v, 2*cos(u), 2*sin(u)).
    let source = "600 0 1 0\n\
7 Unknown 13 ACIS 6.0.3 NT 24 Wed Aug 11 22:26:29 1999\n\
1 1e-6 1e-10\n\
spline-surface $-1 forward { pipesur 2 \
straight 0 0 0 1 0 0 I I \
straight 0 2 0 1 0 0 I I \
F -0.7853981633974483 F 0.7853981633974483 \
none F -0.7853981633974483 F 0.7853981633974483 F 0 F 5 \
OPEN OPEN NON_SINGULAR NON_SINGULAR \
0 0 0 0 0 0 } I I I I #\n\
spline-surface $-1 forward { ref 0 } F -0.5 F 0.5 F 0.5 F 4.5 #\n\
intcurve-curve $-1 forward { surfintcur full nubs 1 open 2 0 1 1 1 \
0 2 0 5 2 0 0.001 \
spline forward { ref 0 } I I I I \
plane 0 2 0 0 1 0 1 0 0 forward_v I I I I \
nubs 1 open 2 0 1 1 1 0 0 0 5 nullbs \
F 0 F 1 0 0 0 } I I #\n\
End-of-ACIS-data\n";
    crate::test_support::with_service_context(source.as_bytes(), |ctx| {
        let parsed = crate::sat::parse(ctx, source.as_bytes()).unwrap();
        let table = crate::nurbs::toks::SubtypeTable::from_records(&parsed.records);

        // Direct decode of pipesur and ref decode both yield the same NURBS tube.
        for rec_idx in [0, 1] {
            let surface = crate::nurbs::core::surface_cache_resolving_refs(
                ctx,
                &parsed.records[rec_idx].tokens,
                &table,
                crate::nurbs::core::SurfaceCacheFit::OnCache,
            )
            .expect("pipesur should decode")
            .unwrap();
            let solved = cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(surface);
            for u in [-0.7, -0.35, 0.0, 0.35, 0.7] {
                for v in [0.0, 1.25, 2.5, 5.0] {
                    let pt = cadmpeg_ir::eval::decode::surface_point(ctx, &solved, u, v)
                        .unwrap()
                        .get();
                    let expected = cadmpeg_ir::math::Point3::new(v, 2.0 * u.cos(), 2.0 * u.sin());
                    let err = pt.distance(expected);
                    assert!(err < 1.0e-3, "rec={rec_idx} u={u} v={v}: err={err}");
                }
            }
        }

        // surfintcur referencing the pipesur resolves cleanly with Canonical chart.
        let decoded = crate::nurbs::proc_curve::procedural_curve_resolving_refs(
            ctx,
            &parsed.records[2].tokens,
            &table,
        )
        .expect("surfintcur should decode")
        .unwrap();
        let crate::nurbs::proc_curve::ProceduralCurveConstruction::Intersection(context, _) =
            decoded.construction
        else {
            panic!("expected Intersection construction");
        };
        assert!(matches!(
            &context.surfaces[0],
            crate::nurbs::proc_curve::SupportSlot::Surface(
                cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                    cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(_)
                )
            )
        ));
    })
    .unwrap();
}

#[test]
fn unstamped_pipesur_with_ellipse_spine_and_radial_rail_matches_torus() {
    // Circular spine in XY plane, radius 10 mm, centered at origin, v in [0, pi/2].
    // Rail is a concentric circle of radius 12 mm in the same plane (exact r = 2 mm offset).
    // Note: in pipesur, b = T × n = (0, 0, -1), so S(u, v) = ((10+2*cos u)*cos v, (10+2*cos u)*sin v, -2*sin u).
    let source = "600 0 1 0\n\
7 Unknown 13 ACIS 6.0.3 NT 24 Wed Aug 11 22:26:29 1999\n\
1 1e-6 1e-10\n\
spline-surface $-1 forward { pipesur 2 \
ellipse 0 0 0 0 0 1 10 0 0 1 F 0 F 1.5707963267948966 \
ellipse 0 0 0 0 0 1 12 0 0 1 F 0 F 1.5707963267948966 \
F -0.7853981633974483 F 0.7853981633974483 \
none F -0.7853981633974483 F 0.7853981633974483 F 0 F 1.5707963267948966 \
OPEN OPEN NON_SINGULAR NON_SINGULAR \
0 0 0 0 0 0 } I I I I #\n\
End-of-ACIS-data\n";
    crate::test_support::with_service_context(source.as_bytes(), |ctx| {
        let parsed = crate::sat::parse(ctx, source.as_bytes()).unwrap();
        let table = crate::nurbs::toks::SubtypeTable::from_records(&parsed.records);
        let surface = crate::nurbs::core::surface_cache_resolving_refs(
            ctx,
            &parsed.records[0].tokens,
            &table,
            crate::nurbs::core::SurfaceCacheFit::OnCache,
        )
        .expect("ellipse pipesur should decode")
        .unwrap();
        let solved = cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(surface);
        for u in [-0.7, -0.35, 0.0, 0.35, 0.7] {
            for v in [0.0, 0.4, 0.8, 1.2, 1.57] {
                let pt = cadmpeg_ir::eval::decode::surface_point(ctx, &solved, u, v)
                    .unwrap()
                    .get();
                let rad = 10.0 + 2.0 * u.cos();
                let expected =
                    cadmpeg_ir::math::Point3::new(rad * v.cos(), rad * v.sin(), -2.0 * u.sin());
                let err = pt.distance(expected);
                assert!(err < 1.0e-3, "u={u} v={v}: err={err}");
            }
        }
    })
    .unwrap();
}

#[test]
fn unstamped_pipesur_rejects_invalid_or_incomplete_inputs() {
    let cases = [
        // Missing rail curve.
        "pipesur 2 straight 0 0 0 1 0 0 I I F 0 F 1 none F 0 F 1 F 0 F 5 OPEN OPEN NON_SINGULAR NON_SINGULAR 0 0 0 0 0 0",
        // Zero radius.
        "pipesur 0 straight 0 0 0 1 0 0 I I straight 0 2 0 1 0 0 I I F 0 F 1 none F 0 F 1 F 0 F 5 OPEN OPEN NON_SINGULAR NON_SINGULAR 0 0 0 0 0 0",
        // Rail collinear with spine tangent (zero perpendicular component).
        "pipesur 2 straight 0 0 0 1 0 0 I I straight 3 0 0 1 0 0 I I F 0 F 1 none F 0 F 1 F 0 F 5 OPEN OPEN NON_SINGULAR NON_SINGULAR 0 0 0 0 0 0",
        // u span exceeding full turn.
        "pipesur 2 straight 0 0 0 1 0 0 I I straight 0 2 0 1 0 0 I I F 0 F 7 none F 0 F 7 F 0 F 5 OPEN OPEN NON_SINGULAR NON_SINGULAR 0 0 0 0 0 0",
        // Inverted v interval.
        "pipesur 2 straight 0 0 0 1 0 0 I I straight 0 2 0 1 0 0 I I F 0 F 1 none F 0 F 1 F 5 F 0 OPEN OPEN NON_SINGULAR NON_SINGULAR 0 0 0 0 0 0",
    ];
    for (idx, body) in cases.iter().enumerate() {
        let source = format!(
            "600 0 1 0\n\
7 Unknown 13 ACIS 6.0.3 NT 24 Wed Aug 11 22:26:29 1999\n\
1 1e-6 1e-10\n\
spline-surface $-1 forward {{ {body} }} I I I I #\n\
End-of-ACIS-data\n"
        );
        crate::test_support::with_service_context(source.as_bytes(), |ctx| {
            let parsed = crate::sat::parse(ctx, source.as_bytes()).unwrap();
            let table = crate::nurbs::toks::SubtypeTable::from_records(&parsed.records);
            let result = crate::nurbs::core::surface_cache_resolving_refs(
                ctx,
                &parsed.records[0].tokens,
                &table,
                crate::nurbs::core::SurfaceCacheFit::OnCache,
            );
            assert!(result.is_none(), "case {idx} should be rejected");
        })
        .unwrap();
    }
}

#[test]
fn unstamped_pipesur_with_negative_radius_flips_binormal() {
    // Spine along +X through origin, rail offset along +Y => T = (1,0,0), n = (0,1,0).
    // With signed radius -2, radius magnitude is 2 and b = -(T × n) = (0,0,-1).
    let source = "\
600 0 1 0\n\
7 Unknown 13 ACIS 6.0.3 NT 24 Wed Aug 11 22:26:29 1999\n\
1 1e-6 1e-10\n\
spline-surface $-1 forward { pipesur -2 \
straight 0 0 0 1 0 0 I I \
straight 0 5 0 1 0 0 I I \
F -1.5707963267948966 F 1.5707963267948966 \
none F -1.5707963267948966 F 1.5707963267948966 F 0 F 5 \
OPEN OPEN NON_SINGULAR NON_SINGULAR 0 0 0 0 0 0 } I I I I #\n\
End-of-ACIS-data\n";
    crate::test_support::with_service_context(source.as_bytes(), |ctx| {
        let parsed = crate::sat::parse(ctx, source.as_bytes()).unwrap();
        let table = crate::nurbs::toks::SubtypeTable::from_records(&parsed.records);
        let surface = crate::nurbs::core::surface_cache_resolving_refs(
            ctx,
            &parsed.records[0].tokens,
            &table,
            crate::nurbs::core::SurfaceCacheFit::OnCache,
        )
        .expect("negative-radius pipesur should decode")
        .unwrap();
        for &(u, v) in &[
            (0.0, 0.0),
            (std::f64::consts::FRAC_PI_2, 2.5),
            (-std::f64::consts::FRAC_PI_4, 5.0),
        ] {
            let p = cadmpeg_ir::eval::decode::nurbs_surface_point(ctx, &surface, u, v)
                .unwrap()
                .get();
            let expected = cadmpeg_ir::math::Point3::new(v, 2.0 * u.cos(), -2.0 * u.sin());
            assert!(
                p.distance(expected) < 1.0e-6,
                "at ({u}, {v}): got {p:?}, expected {expected:?}"
            );
        }
    })
    .unwrap();
}

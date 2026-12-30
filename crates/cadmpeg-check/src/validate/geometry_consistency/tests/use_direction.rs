// SPDX-License-Identifier: Apache-2.0

use super::{check_pcurves, untrimmed_surface_curve};
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::topology::{EdgeEnds, Sense};

const AGAINST: &str = "geometry_consistency.pcurve-interval-runs-against-coedge";

fn broken_rules(sense: Sense, range: Option<[f64; 2]>, closed: bool) -> Vec<String> {
    let mut ir = untrimmed_surface_curve();
    let coedge = &mut ir.geometry.coedges[0];
    coedge.sense = sense;
    coedge.pcurves[0].parameter_range =
        range.map(|range| DirectedParameterRange::new(range).unwrap());
    if closed {
        let start = ir.geometry.edges[0].ends.as_ref().unwrap().start.clone();
        ir.geometry.edges[0].ends = Some(EdgeEnds::new(start.clone(), start));
    }
    let mut findings = Vec::new();
    check_pcurves(&ir, &mut findings);
    findings
        .into_iter()
        .map(|finding| finding.rule.as_str().to_owned())
        .collect()
}

#[test]
fn a_stated_pcurve_interval_runs_in_the_direction_of_its_coedge() {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let edge = [FRAC_PI_2, PI];
    let back = [PI, FRAC_PI_2];
    let none: [&str; 0] = [];
    assert_eq!(broken_rules(Sense::Forward, Some(edge), false), none);
    assert_eq!(broken_rules(Sense::Reversed, Some(back), false), none);
    assert_eq!(broken_rules(Sense::Reversed, Some(edge), false), [AGAINST]);
    assert_eq!(broken_rules(Sense::Forward, Some(back), false), [AGAINST]);
    for sense in [Sense::Forward, Sense::Reversed] {
        assert_eq!(broken_rules(sense, None, false), none);
        let turn = [FRAC_PI_2, FRAC_PI_2 + TAU];
        assert_eq!(broken_rules(sense, Some(turn), true), none);
    }
}

#[test]
fn a_reversed_pcurve_interval_on_a_linear_extrusion_is_flagged() {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction;
    use cadmpeg_ir::geometry::{
        CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::ProceduralSurfaceId;
    use cadmpeg_ir::math::{Point2, Point3, Vector3};

    let mut ir = untrimmed_surface_curve();
    let curve_id = ir.geometry.curves[0].id.clone();
    let len = 2.0_f64.sqrt();
    let inv = 1.0 / len;
    ir.geometry.curves[0].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 1.0, 0.0), Vector3::new(-inv, -inv, 0.0)).unwrap(),
    ));
    let proc_id = ProceduralSurfaceId::mint("test:model:procedural-surface#extrude").unwrap();
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Procedural {
        construction: proc_id.clone(),
        cache: None,
    };
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        proc_id,
        ProceduralSurfaceDefinition::Extrusion(
            ExtrusionSurfaceConstruction::try_new(
                curve_id,
                None,
                Vector3::new(0.0, 0.0, 1.0),
                None,
                None,
            )
            .unwrap(),
        ),
        None,
    ));
    ir.geometry.pcurves[0].geometry = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
    );
    ir.geometry.coedges[0].sense = Sense::Forward;
    ir.geometry.coedges[0].pcurves[0].parameter_range =
        Some(DirectedParameterRange::new([len, 0.0]).unwrap());
    let mut findings = Vec::new();
    check_pcurves(&ir, &mut findings);
    let rules: Vec<_> = findings.iter().map(|f| f.rule.as_str()).collect();
    assert_eq!(rules, [AGAINST], "{findings:?}");
}

#[test]
fn a_wavy_spline_pcurve_without_range_finds_its_vertices() {
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
    use cadmpeg_ir::math::{Point2, Point3};
    use cadmpeg_ir::scalar::FinitePoint3;

    let mut ir = untrimmed_surface_curve();
    let spans = 12_u32;
    let degree = 3_usize;
    let mut knots = vec![0.0; degree + 1];
    for step in 1..spans {
        knots.push(f64::from(step) / f64::from(spans));
    }
    knots.extend(std::iter::repeat_n(1.0, degree + 1));
    let poles = vec![
        Point2::new(0.0, 0.0),
        Point2::new(1.0, 0.0),
        Point2::new(0.0, 10.0),
        Point2::new(0.0, 20.0),
        Point2::new(0.0, 20.0),
        Point2::new(0.0, 10.0),
        Point2::new(-1.0, 0.0),
        Point2::new(0.0, 0.0),
        Point2::new(1.0, 0.0),
        Point2::new(0.0, -10.0),
        Point2::new(0.0, -20.0),
        Point2::new(0.0, -20.0),
        Point2::new(0.0, -10.0),
        Point2::new(-1.0, 0.0),
        Point2::new(0.0, 0.0),
    ];
    let pcurve_geom = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(3, knots, poles, None, false).unwrap(),
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("decode context");
    let start_uv = cadmpeg_ir::eval::decode::pcurve_uv(&ctx, &pcurve_geom, 0.25)
        .unwrap()
        .get();
    let end_uv = cadmpeg_ir::eval::decode::pcurve_uv(&ctx, &pcurve_geom, 0.75)
        .unwrap()
        .get();
    ir.geometry.points[0]
        .set_position(FinitePoint3::new(Point3::new(start_uv.u, start_uv.v, 0.0)).unwrap());
    ir.geometry.points[1]
        .set_position(FinitePoint3::new(Point3::new(end_uv.u, end_uv.v, 0.0)).unwrap());
    ir.geometry.pcurves[0].geometry = pcurve_geom;
    ir.geometry.coedges[0].pcurves[0].parameter_range = None;
    ir.geometry.edges[0].set_param_range(Some(
        cadmpeg_ir::scalar::ParameterInterval::new([0.0, 1.0]).unwrap(),
    ));
    let mut findings = Vec::new();
    check_pcurves(&ir, &mut findings);
    assert!(
        !findings.iter().any(|finding| {
            finding.rule.as_str()
                == "geometry_consistency.pcurve-mapped-through-face-surface-misses"
        }),
        "expected no miss finding for wavy spline pcurve, got: {findings:?}"
    );
}

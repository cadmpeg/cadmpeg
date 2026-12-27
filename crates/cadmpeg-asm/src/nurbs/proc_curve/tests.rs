// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::nurbs::blend::{
    compact_rb_blend_spl_sur, read_rolling_ball_curve, rolling_ball_side, SupportCaches,
};
use crate::nurbs::proc_surface::{law_formula_resolving, EmbeddedLawExpression};
use crate::test_support::sab::tokens;
use crate::test_support::with_service_context;
use std::f64::consts::{FRAC_PI_2, PI};

const LINE_CACHE: &str = "nubs L1 E0 L2 0. L1 1. L1 0. 0. 0. 1. 0. 0.";
const PLANE_CACHE: &str = "nubs L1 L1 E0 E0 E0 E0 L2 L2 0. L1 1. L1 0. L1 1. L1 \
     0. 0. 0. 1. 0. 0. 0. 1. 0. 1. 1. 0.";
const PCURVE: &str = "nubs L1 E0 L2 0. L1 1. L1 0. 0. 1. 1.";

fn empty() -> SubtypeTable {
    SubtypeTable::from_definitions(Vec::new())
}

fn nurbs(curve: &CurveGeometry) -> &NurbsCurve {
    match curve {
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)) => curve,
        other => panic!("expected a NURBS curve, got {other:?}"),
    }
}

fn ends(curve: &NurbsCurve) -> ([f64; 2], [Point3; 2]) {
    let poles = curve.control_points();
    (
        nurbs_curve_parameter_domain(curve).expect("a curve domain"),
        [poles[0].get(), poles[poles.len() - 1].get()],
    )
}

fn close(left: Point3, right: Point3) -> bool {
    left.distance(right) < 1.0e-9
}

fn base_curve(text: &str) -> (CurveGeometry, [Option<f64>; 2]) {
    let tokens = tokens(text);
    let mut cur = Cur::at(&tokens, 0);
    let (curve, bounds) = take_bounded_base_curve(&mut cur).expect("a base curve");
    assert_eq!(cur.pos(), tokens.len());
    let curve = curve.geometry(bounds, &empty()).expect("a solved shape");
    (curve, bounds)
}

fn blend_curve(text: &str) -> (CurveGeometry, [Option<f64>; 2]) {
    let tokens = tokens(text);
    let mut cur = Cur::at(&tokens, 0);
    let curve = with_service_context(&[], |ctx| {
        read_rolling_ball_curve(&mut cur, SupportCaches::Resolve(ctx, Some(&empty())))
            .expect("a blend curve")
            .expect("within limits")
            .expect("a resolved cache")
    })
    .expect("a context");
    assert_eq!(cur.pos(), tokens.len());
    (curve.curve, curve.parameter_range)
}

#[test]
fn a_line_applies_its_parameter_scale() {
    let (line, bounds) = base_curve("straight P1,0,0 V0,0,1 2. T 1. T 3.");
    assert_eq!(bounds, [Some(1.0), Some(3.0)]);
    assert_eq!(
        ends(nurbs(&line)),
        (
            [1.0, 3.0],
            [Point3::new(10.0, 0.0, 20.0), Point3::new(10.0, 0.0, 60.0)]
        )
    );
    let (_, bounds) = blend_curve("straight P1,0,0 V0,0,1 2. T 1. T 3.");
    assert_eq!(bounds, [Some(2.0), Some(6.0)]);
}

#[test]
fn a_reversed_base_curve_runs_backward_over_the_negated_parameter() {
    let expected = (
        [-1.0, 0.0],
        [Point3::new(10.0, 0.0, 0.0), Point3::new(0.0, 0.0, 0.0)],
    );
    for prefix in ["intcurve T", "T"] {
        let text = format!("{prefix} {{ exact_int_cur {LINE_CACHE} 0. }} T -1. T 0.");
        let (curve, _) = base_curve(&text);
        assert_eq!(ends(nurbs(&curve)), expected, "{prefix}");
    }
    let text = format!("intcurve T {{ exact_int_cur {LINE_CACHE} 0. }} T -1. T 0.");
    assert_eq!(ends(nurbs(&blend_curve(&text).0)), expected);
}

#[test]
fn an_ellipse_operand_keeps_its_angular_parameter() {
    let text =
        format!("\"f\" L1 \"EDGE\" ellipse P0,0,0 V0,0,1 V1,0,0 0.5 T 0. T {FRAC_PI_2:?} 0. 1.");
    let tokens = tokens(&text);
    let formula = with_service_context(&[], |ctx| {
        law_formula_resolving(ctx, &mut Cur::at(&tokens, 0), Some(&empty()))
            .expect("a law formula")
            .expect("within limits")
    })
    .expect("a context");
    let EmbeddedLawFormula::Named { variables, .. } = formula else {
        panic!("a named formula");
    };
    let [EmbeddedLawExpression::Edge { curve, .. }] = variables.as_slice() else {
        panic!("one edge operand");
    };
    let (domain, [start, end]) = ends(curve);
    assert_eq!(domain, [0.0, FRAC_PI_2]);
    assert!(close(start, Point3::new(10.0, 0.0, 0.0)));
    assert!(close(end, Point3::new(0.0, 5.0, 0.0)));
}

#[test]
fn a_blend_side_drops_a_pcurve_that_is_not_in_the_chart_of_its_cache() {
    for (profile, kept) in [
        ("ellipse P0,0,0 V0,0,1 V2,0,0 1.".to_owned(), false),
        (
            format!("intcurve F {{ exact_int_cur {LINE_CACHE} 0. }}"),
            true,
        ),
    ] {
        let text = format!(
            "\"blendsupsur\" spline F {{ cyl_spl_sur L22800 {profile} F F V0,0,1 P0,0,0 \
             E0 {PLANE_CACHE} 0. L0 L0 L0 L0 L0 L0 F }} F F F F null_curve {PCURVE} P0,0,0 nullbs"
        );
        let tokens = tokens(&text);
        let mut cur = Cur::at(&tokens, 0);
        let side = with_service_context(&[], |ctx| {
            rolling_ball_side(ctx, &mut cur, Some(&empty()))
                .expect("a blend side")
                .expect("within limits")
        })
        .expect("a context");
        assert_eq!(cur.pos(), tokens.len());
        assert!(side.surface.is_some());
        assert_eq!(side.pcurve.is_some(), kept, "{profile}");
    }
}

fn isoline(support: &str, pcurve: &str) -> Option<NurbsCurve> {
    let tokens = tokens(&format!(
        "{{ par_int_cur L22800 E2 T 0. T 1. E0 {support} null_surface {pcurve} nullbs }}"
    ));
    with_service_context(&[], |ctx| {
        par_int_cur_isoline(ctx, &tokens, Some(&empty()))
            .transpose()
            .expect("within limits")
    })
    .expect("a context")
}

#[test]
fn a_parametric_curve_reads_its_pcurve_in_the_chart_of_its_support() {
    let curve =
        isoline("plane P0,0,0 V0,0,1 V1,0,0 T F F F F", PCURVE).expect("a curve on a plane");
    let (_, [start, end]) = ends(&curve);
    assert!(close(start, Point3::new(0.0, 0.0, 0.0)));
    assert!(close(end, Point3::new(10.0, -10.0, 0.0)));
}

#[test]
fn a_curved_pcurve_on_a_plane_lifts_exactly() {
    let curve = isoline(
        "plane P0,0,0 V0,0,1 V1,0,0 F F F F F",
        "nubs L2 E0 L2 0. L2 1. L2 0. 0. 1. 2. 2. 0.",
    )
    .expect("a parabola on a plane");
    assert_eq!(curve.degree(), 2);
    assert_eq!(
        curve
            .control_points()
            .iter()
            .map(|pole| pole.get())
            .collect::<Vec<_>>(),
        [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(10.0, 20.0, 0.0),
            Point3::new(20.0, 0.0, 0.0),
        ]
    );
}

#[test]
fn an_isoline_follows_a_pcurve_that_runs_against_the_surface() {
    let spline = format!("spline {PLANE_CACHE} F F F F");
    let curve = isoline(&spline, "nubs L1 E0 L2 0. L1 1. L1 1. 0. 0. 0.").expect("an isoline");
    assert_eq!(
        ends(&curve),
        (
            [0.0, 1.0],
            [Point3::new(10.0, 0.0, 0.0), Point3::new(0.0, 0.0, 0.0)]
        )
    );
}

#[test]
fn a_compact_blend_keeps_a_bare_spline_support() {
    let tokens = tokens(&format!(
        "{{ rb_blend_spl_sur \"blend_support_surface\" {PLANE_CACHE} {LINE_CACHE} 1. 1. E-1 \
         {PLANE_CACHE} 0. }}"
    ));
    let decoded = compact_rb_blend_spl_sur(&tokens).expect("a compact blend");
    let DecodedProceduralSurfaceDefinition::Blend { supports, .. } = decoded.into_parts().0 else {
        panic!("a blend definition");
    };
    assert!(matches!(
        supports[0],
        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_)))
    ));
    assert!(supports[1].is_none());
}

#[test]
fn a_conic_beyond_one_turn_starts_at_its_low_bound() {
    assert_eq!(conic_range([Some(1.0), Some(20.0)]), [1.0, 1.0 + 2.0 * PI]);
}

#[test]
fn a_curved_support_keeps_its_stated_bounds() {
    let tokens = tokens("sphere P0,0,0 1. V1,0,0 V0,0,1 F T 0. T 1. F F");
    let mut cur = Cur::at(&tokens, 0);
    let support = with_service_context(&[], |ctx| {
        optional_embedded_surface_with_bounds(ctx, &mut cur, &empty())
            .expect("a bounded sphere")
            .expect("within limits")
    })
    .expect("a context");
    assert_eq!(cur.pos(), tokens.len());
    assert_eq!(support.bounds, [Some(0.0), Some(1.0), None, None]);
}

#[test]
fn a_support_that_names_an_undecoded_construction_keeps_its_pcurve() {
    let table = SubtypeTable::from_definitions(vec![(tokens("{ net_spl_sur }").into(), 0)]);
    for name in ["spring_int_cur", "par_int_cur"] {
        let record = tokens(&format!(
            "{{ {name} L22800 E0 {LINE_CACHE} 0. spline F {{ ref L0 }} F F F F null_surface \
             {PCURVE} nullbs }}"
        ));
        let selected = |selector| {
            with_service_context(&[], |ctx| {
                pcurve_for_selector_with_chart(ctx, &record, selector, &table)
                    .transpose()
                    .expect("within limits")
            })
            .expect("a context")
        };
        assert!(matches!(selected(1), Some((_, false))), "{name}");
        assert!(selected(2).is_none(), "{name}");
    }
}

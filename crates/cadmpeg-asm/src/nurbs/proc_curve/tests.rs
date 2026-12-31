// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::nurbs::blend::{compact_rb_blend_spl_sur, read_rolling_ball_curve, SupportCaches};
use crate::nurbs::proc_surface::{
    law_formula_resolving, procedural_surface_resolving_refs, EmbeddedLawExpression,
    EmbeddedVertexBlendBoundaryGeometry, LoftProfileData,
};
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
    let text = "straight P1,0,0 V0,0,1 2. T 1. T 3.";
    let expected = [Point3::new(10.0, 0.0, 20.0), Point3::new(10.0, 0.0, 60.0)];
    let (line, bounds) = base_curve(text);
    assert_eq!(bounds, [Some(1.0), Some(3.0)]);
    assert_eq!(ends(nurbs(&line)), ([1.0, 3.0], expected));

    let (carrier, bounds) = blend_curve(text);
    assert_eq!(bounds, [Some(20.0), Some(60.0)]);
    let points = with_service_context(&[], |ctx| {
        bounds.map(|bound| {
            cadmpeg_ir::eval::decode::curve_point(ctx, &carrier, bound.expect("a stated bound"))
                .expect("a point on the line")
                .get()
        })
    })
    .expect("a context");
    assert_eq!(points, expected);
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
    let quarter = Point3::new(0.0, 5.0, 0.0);
    let one = Point3::new(10.0 * 1.0_f64.cos(), 5.0 * 1.0_f64.sin(), 0.0);
    for (bounds, domain, points) in [
        (
            [0.0, FRAC_PI_2],
            [0.0, FRAC_PI_2],
            [Point3::new(10.0, 0.0, 0.0), quarter],
        ),
        ([1.0, 20.0], [1.0, 1.0 + 2.0 * PI], [one, one]),
    ] {
        let [low, high] = bounds;
        let text = format!(
            "\"f\" L1 \"EDGE\" ellipse P0,0,0 V0,0,1 V1,0,0 0.5 T {low:?} T {high:?} 0. 1."
        );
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
        let (stated, [start, end]) = ends(curve);
        assert_eq!(stated, domain);
        assert!(close(start, points[0]) && close(end, points[1]));
    }
}

#[test]
fn a_surface_record_without_a_sweep_or_a_component_states_no_construction() {
    let line = format!("intcurve F {{ exact_int_cur {LINE_CACHE} 0. }}");
    let tail = format!("E0 {PLANE_CACHE} 0. L0 L0 L0 L0 L0 L0 F");
    let extrusion =
        |direction: &str| format!("{{ cyl_spl_sur L22800 {line} F F {direction} P0,0,0 {tail} }}");
    let compound = |components: &str| format!("{{ comp_spl_sur {PLANE_CACHE} 0. {components} }}");
    for (record, stated) in [
        (extrusion("V0,0,1"), true),
        (extrusion("V0,0,0"), false),
        (compound(&format!("L1 0.25 spline {PLANE_CACHE}")), true),
        (compound("L0"), false),
    ] {
        let tokens = tokens(&record);
        let decoded = with_service_context(&[], |ctx| {
            procedural_surface_resolving_refs(ctx, &tokens, &empty())
                .map(|surface| surface.expect("within limits"))
        })
        .expect("a context");
        assert_eq!(decoded.is_some(), stated, "{record}");
    }
}

#[test]
fn a_dropped_support_pcurve_is_reported_by_each_surface_construction() {
    let tail = format!("E0 {PLANE_CACHE} 0. L0 L0 L0 L0 L0 L0 F");
    let line = format!("intcurve F {{ exact_int_cur {LINE_CACHE} 0. }}");
    let ellipse = "ellipse P0,0,0 V0,0,1 V2,0,0 1.";
    for (profile, kept) in [(ellipse, false), (line.as_str(), true)] {
        let support =
            format!("spline F {{ cyl_spl_sur L22800 {profile} F F V0,0,1 P0,0,0 {tail} }} F F F F");
        for record in [
            format!(
                "{{ rb_blend_spl_sur L22800 \"blendsupsur\" {support} null_curve {PCURVE} P0,0,0 \
                 nullbs \"blendsupsur\" null_surface null_curve nullbs P0,0,0 nullbs \
                 straight P0,0,0 V0,0,1 1. T 0. T 1. 1. 1. E-1 F F F F L0 0. 0. L0 {tail} \
                 L0 L0 L0 }}"
            ),
            format!(
                "{{ VBL_SURF L22800 L1 pcurve T V0,0,1 F F 0. {support} {PCURVE} F 0. L5 0. }}"
            ),
            format!(
                "{{ loft_spl_sur L22800 L1 0. L1 L1 {line} F F {support} {PCURVE} F L0 \
                 L211 L1 L1 0. 1. F null_curve L0 L0 L0 T 1. T 0. T 1. T 0. F F F F L0 L0 {tail} }}"
            ),
            format!("{{ ortho_spl_sur L22800 {support} {line} F F {PCURVE} 1. {tail} F }}"),
        ] {
            let tokens = tokens(&record);
            let decoded = with_service_context(&[], |ctx| {
                procedural_surface_resolving_refs(ctx, &tokens, &empty())
                    .unwrap_or_else(|| panic!("a construction: {record}"))
                    .expect("within limits")
            })
            .expect("a context");
            let (pcurve, surface) = match decoded.definition() {
                DecodedProceduralSurfaceDefinition::Blend {
                    native: Some(native),
                    ..
                } => (&native.sides[0].pcurve, native.sides[0].surface.is_some()),
                DecodedProceduralSurfaceDefinition::VertexBlend(blend) => {
                    let EmbeddedVertexBlendBoundaryGeometry::Pcurve { pcurve, .. } =
                        &blend.boundaries[0].geometry
                    else {
                        panic!("a pcurve boundary");
                    };
                    (pcurve, true)
                }
                DecodedProceduralSurfaceDefinition::Loft(loft) => {
                    let LoftProfileData::RevisionSupport {
                        pcurve, surface, ..
                    } = &loft.sections[0][0].profile[0].data
                    else {
                        panic!("a profile on a support");
                    };
                    (pcurve, surface.is_some())
                }
                DecodedProceduralSurfaceDefinition::Taper { pcurve, .. } => (pcurve, true),
                _ => panic!("an unexpected construction: {record}"),
            };
            assert!(surface, "{record}");
            assert_eq!(pcurve.is_some(), kept, "{record}");

            let mut brep = crate::brep::AsmBrep::default();
            brep.stats.count_dropped_fields(&decoded);
            let losses = brep.losses();
            if kept {
                assert!(losses.is_empty(), "{record}");
            } else {
                assert!(
                    matches!(
                        losses.as_slice(),
                        [crate::brep::loss::AsmLoss::SupportPcurveDropped { surfaces: 1 }]
                    ),
                    "{record}"
                );
            }
        }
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

#[test]
fn a_cacheless_revision_extrusion_support_resolves_with_canonical_chart() {
    use crate::nurbs::proc_curve::SupportSlot;
    use crate::nurbs::support_chart::SupportChart;
    use cadmpeg_ir::geometry::revision_forms::RevisionCacheForm;

    let cacheless_cyl = |profile: &str, reversed_directrix: bool| {
        let mut out = vec![
            Token::SubtypeOpen,
            Token::Ident("cyl_spl_sur".into()),
            Token::Long(22_800),
            Token::Ident(profile.into()),
        ];
        if profile == "ellipse" {
            out.extend([
                Token::Position([0.0, 0.0, 0.0]),
                Token::Vector3([0.0, 0.0, 1.0]),
                Token::Vector3([1.0, 0.0, 0.0]),
                Token::Double(0.5),
            ]);
        } else {
            out.extend([
                if reversed_directrix {
                    Token::True
                } else {
                    Token::False
                },
                Token::SubtypeOpen,
                Token::Ident("exact_int_cur".into()),
                Token::Ident("nubs".into()),
                Token::Long(1),
                Token::Enum(0),
                Token::Long(2),
                Token::Double(0.0),
                Token::Long(1),
                Token::Double(1.0),
                Token::Long(1),
                Token::Double(0.0),
                Token::Double(0.0),
                Token::Double(0.0),
                Token::Double(1.0),
                Token::Double(0.0),
                Token::Double(0.0),
                Token::Double(0.0),
                Token::SubtypeClose,
            ]);
        }
        out.extend([
            Token::True,
            Token::Double(0.0),
            Token::True,
            Token::Double(1.0),
            Token::Vector3([0.0, 0.0, 1.0]),
            Token::Position([0.5, 0.0, 0.0]),
            Token::Enum(2),
            Token::True,
            Token::Double(0.0),
            Token::True,
            Token::Double(1.0),
            Token::True,
            Token::Double(0.0),
            Token::True,
            Token::Double(2.0),
        ]);
        out.extend(std::iter::repeat_n(Token::Enum(0), 4));
        out.extend(std::iter::repeat_n(Token::Long(0), 6));
        out.push(Token::False);
        out.push(Token::SubtypeClose);
        out
    };

    for reversed_directrix in [false, true] {
        let table = SubtypeTable::from_definitions(vec![(
            cacheless_cyl("intcurve", reversed_directrix).into(),
            0,
        )]);
        let slot_tokens = tokens("spline F { ref L0 } F F F F");
        let mut cur = Cur::at(&slot_tokens, 0);
        let support = with_service_context(&[], |ctx| {
            optional_embedded_surface_with_bounds(ctx, &mut cur, &table)
                .expect("support parsed")
                .expect("within limits")
        })
        .expect("context");
        assert_eq!(support.chart, Some(SupportChart::Canonical));
        let SupportSlot::Extrusion(ext) = support.surface else {
            panic!("expected SupportSlot::Extrusion");
        };
        assert_eq!(ext.revision_form.flags, vec![reversed_directrix]);
        assert!(matches!(
            ext.revision_form.cache,
            RevisionCacheForm::Parameterization(_)
        ));
    }

    // An ellipse-profile revision-gated extrusion has a reparameterized cache
    // chart and stays DeclaredOnly when paired with a pcurve.
    let table = SubtypeTable::from_definitions(vec![(cacheless_cyl("ellipse", false).into(), 0)]);
    let slot_tokens = tokens("spline F { ref L0 } F F F F");
    let mut cur = Cur::at(&slot_tokens, 0);
    let support = with_service_context(&[], |ctx| {
        optional_embedded_surface_with_bounds(ctx, &mut cur, &table)
            .expect("support parsed")
            .expect("within limits")
    })
    .expect("context");
    assert_eq!(support.chart, None);
    assert!(matches!(
        support.into_curve_support(true),
        SupportSlot::DeclaredOnly
    ));
}

#[test]
fn an_embedded_curved_support_consumes_its_stated_bounds() {
    let tokens = tokens("sphere P0,0,0 1. V1,0,0 V0,0,1 F T 0. T 1. F F");
    let mut cur = Cur::at(&tokens, 0);
    assert!(embedded_support(&mut cur).is_some());
    assert_eq!(cur.pos(), tokens.len());
}

#[test]
fn a_cone_reads_bounds_stored_as_bare_values() {
    let record = |bounds: &[f64]| {
        let mut record = vec![
            Token::Position([0.0, 0.0, 0.0]),
            Token::Vector3([0.0, 0.0, 1.0]),
            Token::Vector3([1.0, 0.0, 0.0]),
            Token::Double(1.0),
        ];
        record.extend(bounds.iter().copied().map(Token::Double));
        record.extend([Token::Double(0.6), Token::Double(0.8)]);
        record
    };
    let mut charted = record(&[2.0, 3.0]);
    charted.extend([Token::Double(1.0), Token::True]);
    assert!(parse_analytic_surface("cone", &mut Cur::at(&charted, 0), true).is_some());
    for bounds in [&[2.0, 3.0][..], &[]] {
        let tokens = record(bounds);
        let mut cur = Cur::at(&tokens, 0);
        let plain = parse_analytic_surface("cone", &mut cur, false).expect("a cone");
        let expected = parse_analytic_surface("cone", &mut Cur::at(&record(&[]), 0), false)
            .expect("a cone without bounds");
        assert_eq!(plain.0, expected.0);
        assert_eq!(cur.pos(), tokens.len());
    }
}

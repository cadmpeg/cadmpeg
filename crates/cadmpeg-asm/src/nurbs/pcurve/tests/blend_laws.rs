// SPDX-License-Identifier: Apache-2.0

use crate::kernel_header::RefWidth;
use crate::nurbs::blend::{read_rolling_ball_curve, rolling_ball_radii_offsets, SupportCaches};
use crate::nurbs::pcurve::tests::curve_block;
use crate::nurbs::pcurve::tests::f64_at;
use crate::nurbs::pcurve::tests::push_f64;
use crate::nurbs::pcurve::tests::push_ident;
use crate::nurbs::pcurve::tests::push_position;
use crate::nurbs::pcurve::tests::push_string;
use crate::nurbs::pcurve::tests::push_vector;
use crate::nurbs::pcurve::tests::rolling_ball_side;
use crate::nurbs::pcurve::tests::surface_block;
use crate::nurbs::pcurve::tests::variable_blend_side;
use crate::nurbs::proc_surface::DecodedProceduralSurfaceDefinition;
use crate::nurbs::proc_surface::EmbeddedLawExpression;
use crate::nurbs::toks::{lex_test_span, test_table, Cur};
use crate::test_support::carrier::put_int;
use cadmpeg_ir::geometry::blends::RollingBallSupportCurve;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;

#[test]
fn variable_blend_side_integer_extension_decodes_at_both_integer_widths() {
    use cadmpeg_ir::geometry::variable_blends::VariableBlendSupportKind;

    let resource_arena = cadmpeg_core::decode::DecodeArena::new();
    let (resource_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &resource_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        for (name, kind) in [
            (
                "blend_support_cos_curve",
                VariableBlendSupportKind::CosineCurve,
            ),
            ("blendsupcos", VariableBlendSupportKind::CosineCurve),
            ("blend_support_curve", VariableBlendSupportKind::Curve),
            ("blendsupcur", VariableBlendSupportKind::Curve),
            (
                "blend_support_point_curve",
                VariableBlendSupportKind::PointCurve,
            ),
            ("blendsuppnt", VariableBlendSupportKind::PointCurve),
            ("blend_support_surface", VariableBlendSupportKind::Surface),
            ("blendsupsur", VariableBlendSupportKind::Surface),
            (
                "blend_support_zero_curve",
                VariableBlendSupportKind::ZeroCurve,
            ),
            ("blendsupzro", VariableBlendSupportKind::ZeroCurve),
        ] {
            for expected in [None, Some(0), Some(3)] {
                let bytes = variable_blend_side(int_width, name, expected);
                let tokens = lex_test_span(&bytes, int_width).expect("framed side");
                let mut cur = Cur::at(&tokens, 0);
                let side = crate::nurbs::blend::rolling_ball_side(&resource_ctx, &mut cur, None)
                    .transpose()
                    .expect("decode the rolling-ball side")
                    .unwrap_or_else(|| {
                        panic!(
                            "variable-blend support side {name} width {int_width} extension {expected:?}"
                        )
                    });
                assert_eq!(cur.pos(), tokens.len() - 1);
                assert_eq!(side.support_kind, kind);
                assert_eq!(
                    side.extension.as_ref().map(|extension| extension.value),
                    expected
                );
                assert_eq!(side.location, Point3::new(10.0, 20.0, 30.0));
                assert!(side.surface.is_none());
                assert!(side.curve.is_none());
                assert!(side.secondary_pcurve.is_none());
                assert!(side
                    .extension
                    .as_ref()
                    .and_then(|extension| extension.pcurve.as_ref())
                    .is_none());
            }
        }
    }
}

#[test]
fn fixed_arity_law_operators_decode_at_both_integer_widths() {
    let resource_arena = cadmpeg_core::decode::DecodeArena::new();
    let (resource_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &resource_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = Vec::new();
        push_string(&mut bytes, "SET");
        push_f64(&mut bytes, -2.0);
        push_string(&mut bytes, "ROTATE");
        push_vector(&mut bytes, [1.0, 2.0, 3.0]);
        push_string(&mut bytes, "TRANS");
        for scalar in 0..13 {
            push_f64(&mut bytes, f64::from(scalar));
        }
        for value in [4, 5, 6] {
            put_int(&mut bytes, int_width, 0x15, value);
        }
        push_string(&mut bytes, "TERM");
        push_vector(&mut bytes, [7.0, 8.0, 9.0]);
        put_int(&mut bytes, int_width, 0x04, 1);

        let toks = lex_test_span(&bytes, int_width).expect("valid single-record byte fixture");
        let mut cur = crate::nurbs::toks::Cur::at(&toks, 0);
        let set = crate::nurbs::proc_surface::law_expression(&resource_ctx, &mut cur, 0)
            .transpose()
            .expect("decode the law expression")
            .unwrap();
        let rotate = crate::nurbs::proc_surface::law_expression(&resource_ctx, &mut cur, 0)
            .transpose()
            .expect("decode the law expression")
            .unwrap();
        let term = crate::nurbs::proc_surface::law_expression(&resource_ctx, &mut cur, 0)
            .transpose()
            .expect("decode the law expression")
            .unwrap();
        assert_eq!(cur.pos(), toks.len());
        assert!(matches!(
            set,
            EmbeddedLawExpression::Algebraic { operator, operands }
                if operator == "SET" && operands.len() == 1
        ));
        assert!(matches!(
            rotate,
            EmbeddedLawExpression::Algebraic { operator, operands }
                if operator == "ROTATE" && operands.len() == 2
        ));
        assert!(matches!(
            term,
            EmbeddedLawExpression::Algebraic { operator, operands }
                if operator == "TERM" && operands.len() == 2
        ));
    }
}

#[test]
fn law_surface_layout_decodes_at_both_integer_widths() {
    let resource_arena = cadmpeg_core::decode::DecodeArena::new();
    let (resource_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &resource_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "law_spl_sur");
        push_string(&mut bytes, "primary-law");
        put_int(&mut bytes, int_width, 0x04, 1);
        push_string(&mut bytes, "SET");
        push_f64(&mut bytes, -2.5);
        put_int(&mut bytes, int_width, 0x04, 1);
        push_string(&mut bytes, "aux-law");
        put_int(&mut bytes, int_width, 0x04, 1);
        push_string(&mut bytes, "TERM");
        push_vector(&mut bytes, [1.0, 2.0, 3.0]);
        put_int(&mut bytes, int_width, 0x04, 1);
        put_int(&mut bytes, int_width, 0x15, 0);
        bytes.extend_from_slice(&surface_block(int_width));
        push_f64(&mut bytes, 0.007);
        for values in [
            &[0.1][..],
            &[0.2, 0.3][..],
            &[][..],
            &[][..],
            &[][..],
            &[][..],
        ] {
            put_int(
                &mut bytes,
                int_width,
                0x04,
                i64::try_from(values.len()).expect("test value fits"),
            );
            for value in values {
                push_f64(&mut bytes, *value);
            }
        }
        bytes.push(0x10);

        let decoded = crate::nurbs::proc_surface::law_spl_sur(
            &resource_ctx,
            &lex_test_span(&bytes, int_width).expect("valid single-record byte fixture"),
        )
        .transpose()
        .expect("decode the law spline surface")
        .unwrap_or_else(|| panic!("law surface at width {int_width}"));
        let cache_fit_tolerance = decoded.legacy_cache_fit_tolerance();
        let (definition, _) = decoded.into_parts();
        let DecodedProceduralSurfaceDefinition::Law(construction) = definition else {
            panic!("expected law surface at width {int_width}")
        };
        assert_eq!(construction.parameter_ranges, None);
        assert_eq!(construction.primary.name(), "primary-law");
        assert_eq!(construction.additional.len(), 1);
        assert_eq!(construction.discontinuities[1], [0.2, 0.3]);
        assert_eq!(cache_fit_tolerance, Some(0.07));
    }
}

#[test]
fn legacy_law_surface_uses_implicit_full_tail_at_both_integer_widths() {
    let resource_arena = cadmpeg_core::decode::DecodeArena::new();
    let (resource_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &resource_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "lawsur");
        for value in [-1.0, 2.0, -3.0, 4.0] {
            push_f64(&mut bytes, value);
        }
        push_string(&mut bytes, "null_law");
        put_int(&mut bytes, int_width, 0x04, 0);
        bytes.extend_from_slice(&surface_block(int_width));
        push_f64(&mut bytes, 0.007);
        for _ in 0..6 {
            put_int(&mut bytes, int_width, 0x04, 0);
        }
        bytes.push(0x10);

        let decoded = crate::nurbs::proc_surface::law_spl_sur(
            &resource_ctx,
            &lex_test_span(&bytes, int_width).expect("valid single-record byte fixture"),
        )
        .transpose()
        .expect("decode the law spline surface")
        .unwrap_or_else(|| panic!("legacy law surface at width {int_width}"));
        let cache_fit_tolerance = decoded.legacy_cache_fit_tolerance();
        let (definition, _) = decoded.into_parts();
        let DecodedProceduralSurfaceDefinition::Law(construction) = definition else {
            panic!("expected legacy law surface")
        };
        assert_eq!(
            construction.parameter_ranges,
            Some([[-1.0, 2.0], [-3.0, 4.0]])
        );
        assert!(matches!(
            construction.tail,
            cadmpeg_ir::geometry::laws::LawSurfaceTail::Full { .. }
        ));
        assert_eq!(cache_fit_tolerance, Some(0.07));
    }
}

#[test]
fn cacheless_law_surface_tails_decode_at_both_integer_widths() {
    let resource_arena = cadmpeg_core::decode::DecodeArena::new();
    let (resource_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &resource_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        for selector in 1..=4 {
            let mut bytes = vec![0x0f];
            push_ident(&mut bytes, "law_spl_sur");
            push_string(&mut bytes, "null_law");
            put_int(&mut bytes, int_width, 0x04, 0);
            put_int(&mut bytes, int_width, 0x15, selector);
            match selector {
                1 => {
                    for values in [&[0.0, 1.0][..], &[-1.0, 2.0][..]] {
                        put_int(
                            &mut bytes,
                            int_width,
                            0x04,
                            i64::try_from(values.len()).expect("test value fits"),
                        );
                        for value in values {
                            push_f64(&mut bytes, *value);
                        }
                    }
                    push_f64(&mut bytes, 0.008);
                    for value in [0, 2, 1, 3] {
                        put_int(&mut bytes, int_width, 0x15, value);
                    }
                }
                2 => {
                    for value in [-0.5, 1.5, -2.0, 2.0] {
                        push_f64(&mut bytes, value);
                    }
                    for value in [1, 2, 0, 4] {
                        put_int(&mut bytes, int_width, 0x15, value);
                    }
                }
                3 | 4 => {}
                _ => panic!("unexpected branch"),
            }
            for _ in 0..6 {
                put_int(&mut bytes, int_width, 0x04, 0);
            }
            bytes.push(0x10);

            let decoded = crate::nurbs::proc_surface::law_spl_sur(
                &resource_ctx,
                &lex_test_span(&bytes, int_width).expect("valid single-record byte fixture"),
            )
            .transpose()
            .expect("decode the law spline surface")
            .unwrap_or_else(|| panic!("law tail {selector} at integer width {int_width}"));
            let cache_fit_tolerance = decoded.legacy_cache_fit_tolerance();
            let (definition, _) = decoded.into_parts();
            let DecodedProceduralSurfaceDefinition::Law(construction) = definition else {
                panic!("expected law surface")
            };
            assert_eq!(cache_fit_tolerance, None);
            assert!(matches!(
                (&construction.tail, selector),
                (
                    cadmpeg_ir::geometry::laws::LawSurfaceTail::Summary { .. },
                    1
                ) | (cadmpeg_ir::geometry::laws::LawSurfaceTail::None { .. }, 2)
                    | (cadmpeg_ir::geometry::laws::LawSurfaceTail::Historical {}, 3)
                    | (cadmpeg_ir::geometry::laws::LawSurfaceTail::Optimal {}, 4)
            ));
        }
    }
}

#[test]
fn sub_surface_layout_decodes_at_both_integer_widths() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        for name in ["sub_spl_sur", "subsur"] {
            let mut bytes = vec![0x0f];
            push_ident(&mut bytes, name);
            for value in [-1.0, 2.0, -3.0, 4.0] {
                push_f64(&mut bytes, value);
            }
            push_ident(&mut bytes, "plane");
            push_position(&mut bytes, [0.1, -0.2, 0.3]);
            push_vector(&mut bytes, [0.0, 0.0, 1.0]);
            push_vector(&mut bytes, [1.0, 0.0, 0.0]);
            bytes.push(0x0b);
            bytes.push(0x10);

            let decoded = crate::nurbs::proc_surface::sub_spl_sur(
                &lex_test_span(&bytes, int_width).expect("valid single-record byte fixture"),
            )
            .unwrap_or_else(|| panic!("{name} at integer width {int_width}"));
            let cache_fit_tolerance = decoded.legacy_cache_fit_tolerance();
            let (definition, _) = decoded.into_parts();
            let DecodedProceduralSurfaceDefinition::SubSurface {
                support,
                parameter_ranges,
            } = definition
            else {
                panic!("expected sub-surface")
            };
            assert_eq!(parameter_ranges, [[-1.0, 2.0], [-3.0, 4.0]]);
            assert!(
                matches!(support, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface))
                if {
                    let origin = plane_surface.origin();
                    *origin == Point3::new(1.0, -2.0, 3.0)
                })
            );
            assert_eq!(cache_fit_tolerance, None);
        }
    }
}

#[test]
fn rolling_ball_radii_are_found_at_both_integer_widths() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "rb_blend_spl_sur");
        put_int(&mut bytes, int_width, 0x04, 22507);
        bytes.extend_from_slice(&rolling_ball_side(int_width, "left"));
        bytes.extend_from_slice(&rolling_ball_side(int_width, "right"));
        bytes.extend_from_slice(&curve_block(int_width));
        bytes.extend_from_slice(&[0x0b, 0x0b]);
        push_f64(&mut bytes, -0.3);
        push_f64(&mut bytes, -0.6);
        put_int(&mut bytes, int_width, 0x15, -1);
        bytes.push(0x10);

        let offsets = rolling_ball_radii_offsets(&bytes, int_width)
            .unwrap_or_else(|| panic!("rolling-ball radii at width {int_width}"));
        assert_eq!(offsets.map(|offset| f64_at(&bytes, offset)), [-0.3, -0.6]);

        let mut compact = vec![0x0f];
        push_ident(&mut compact, "pipe_spl_sur");
        for kind in ["plane", "sphere"] {
            push_string(&mut compact, "blend_support_surface");
            push_ident(&mut compact, kind);
            compact.extend_from_slice(&surface_block(int_width));
        }
        compact.extend_from_slice(&curve_block(int_width));
        push_f64(&mut compact, -1.5);
        push_f64(&mut compact, -2.5);
        put_int(&mut compact, int_width, 0x15, -1);
        compact.push(0x10);
        let offsets = rolling_ball_radii_offsets(&compact, int_width)
            .unwrap_or_else(|| panic!("compact rolling-ball radii at width {int_width}"));
        assert_eq!(offsets.map(|offset| f64_at(&compact, offset)), [-1.5, -2.5]);
    }
}

/// The endpoints of the slice range are doubles too, and a support that is a
/// subtype reference stores no surface at its place.
#[test]
fn rolling_ball_radii_follow_referenced_supports_and_the_slice_range() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let push_reference = |bytes: &mut Vec<u8>, kind: &str, bounds: usize| {
            push_ident(bytes, kind);
            bytes.extend_from_slice(&[0x0b, 0x0f]);
            push_ident(bytes, "ref");
            put_int(bytes, int_width, 0x04, 7);
            bytes.push(0x10);
            bytes.extend(std::iter::repeat_n(0x0b, bounds));
        };
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "rb_blend_spl_sur");
        put_int(&mut bytes, int_width, 0x04, 22507);
        for _ in 0..2 {
            push_string(&mut bytes, "blend_support_surface");
            push_reference(&mut bytes, "spline", 4);
            push_reference(&mut bytes, "intcurve", 2);
            push_ident(&mut bytes, "nullbs");
            push_position(&mut bytes, [7.0, 8.0, 9.0]);
            push_ident(&mut bytes, "nullbs");
        }
        bytes.extend_from_slice(&curve_block(int_width));
        for endpoint in [0.25, 0.75] {
            bytes.push(0x0a);
            push_f64(&mut bytes, endpoint);
        }
        push_f64(&mut bytes, 0.3);
        push_f64(&mut bytes, -0.6);
        put_int(&mut bytes, int_width, 0x15, -1);
        bytes.push(0x10);

        let offsets = rolling_ball_radii_offsets(&bytes, int_width)
            .unwrap_or_else(|| panic!("rolling-ball radii at width {int_width}"));
        assert_eq!(offsets.map(|offset| f64_at(&bytes, offset)), [0.3, -0.6]);
    }
}

#[test]
fn rolling_ball_curves_decode_analytic_and_nested_intcurve_forms() {
    let resource_arena = cadmpeg_core::decode::DecodeArena::new();
    let (resource_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &resource_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut straight = Vec::new();
        push_ident(&mut straight, "straight");
        push_position(&mut straight, [1.0, 2.0, 3.0]);
        push_vector(&mut straight, [0.0, 2.0, 0.0]);
        straight.push(0x0a);
        push_f64(&mut straight, -2.0);
        straight.push(0x0a);
        push_f64(&mut straight, 3.0);
        let decode = |bytes: &[u8]| {
            let tokens = lex_test_span(bytes, int_width).expect("framed curve slot");
            let mut cur = Cur::at(&tokens, 0);
            let curve =
                read_rolling_ball_curve(&mut cur, SupportCaches::Resolve(&resource_ctx, None))
                    .transpose()
                    .expect("decode the rolling-ball support curve")
                    .flatten();
            assert_eq!(cur.pos(), tokens.len());
            curve
        };
        assert!(matches!(decode(&straight),
            Some(RollingBallSupportCurve {
                curve: CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)),
                parameter_range: [Some(-2.0), Some(3.0)],
            }) if {
                let origin = line_curve.origin().get();
                let direction = *line_curve.direction().as_raw();
                origin == Point3::new(10.0, 20.0, 30.0)
                    && direction == Vector3::new(0.0, 1.0, 0.0)
            }
        ));

        let mut intcurve = Vec::new();
        push_ident(&mut intcurve, "intcurve");
        intcurve.push(0x0b);
        intcurve.push(0x0f);
        push_ident(&mut intcurve, "exact_int_cur");
        intcurve.extend_from_slice(&curve_block(int_width));
        intcurve.push(0x10);
        intcurve.extend_from_slice(&[0x0b, 0x0b]);
        assert!(matches!(
            decode(&intcurve),
            Some(RollingBallSupportCurve {
                curve: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                parameter_range: [None, None],
        }) if curve.degree() == 1
        ));

        let mut active = vec![0x0f];
        push_ident(&mut active, "exact_int_cur");
        active.extend_from_slice(&curve_block(int_width));
        active.push(0x10);
        let mut reference = vec![0x0f];
        push_ident(&mut reference, "holder");
        reference.push(0x0f);
        push_ident(&mut reference, "ref");
        put_int(&mut reference, int_width, 0x04, 0);
        reference.push(0x10);
        reference.push(0x10);
        active.extend_from_slice(&reference);
        let table = test_table(&active, int_width).expect("framed active definitions");
        let mut intcurve = Vec::new();
        push_ident(&mut intcurve, "intcurve");
        intcurve.push(0x0b);
        intcurve.extend_from_slice(&reference);
        intcurve.extend_from_slice(&[0x0b, 0x0b]);
        let tokens = lex_test_span(&intcurve, int_width).expect("framed intcurve reference");
        let mut cur = Cur::at(&tokens, 0);
        assert!(matches!(
            read_rolling_ball_curve(&mut cur, SupportCaches::Resolve(&resource_ctx, Some(&table))).transpose().expect("decode the rolling-ball support curve").flatten(),
            Some(RollingBallSupportCurve {
                curve: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                parameter_range: [None, None],
        }) if curve.degree() == 1
        ));
        assert_eq!(cur.pos(), tokens.len());
    }
}

#[test]
fn rolling_ball_surfaces_decode_framed_spline_supports() {
    let resource_arena = cadmpeg_core::decode::DecodeArena::new();
    let (resource_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &resource_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = Vec::new();
        push_ident(&mut bytes, "spline");
        bytes.push(0x0b);
        bytes.push(0x0f);
        push_ident(&mut bytes, "exact_spl_sur");
        bytes.extend_from_slice(&surface_block(int_width));
        bytes.push(0x10);
        for value in [-1.0, 2.0, -3.0, 4.0] {
            bytes.push(0x0a);
            push_f64(&mut bytes, value);
        }
        let tokens = lex_test_span(&bytes, int_width).expect("framed support slot");
        let mut cur = Cur::at(&tokens, 0);
        let support =
            crate::nurbs::blend::optional_rolling_ball_surface(&resource_ctx, &mut cur, None)
                .transpose()
                .expect("decode the rolling-ball support surface")
                .and_then(crate::nurbs::reader::Nullable::value);
        let Some((support, _)) = support else {
            panic!("a framed spline support at width {int_width}");
        };
        assert_eq!(
            support.parameter_ranges,
            [[Some(-1.0), Some(2.0)], [Some(-3.0), Some(4.0)]]
        );
        assert!(matches!(
            support.surface,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface))
                if surface.u_degree() == 1 && surface.v_degree() == 1
        ));
        assert_eq!(cur.pos(), tokens.len());
    }
}

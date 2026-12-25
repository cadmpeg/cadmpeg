// SPDX-License-Identifier: Apache-2.0

use crate::kernel_header::RefWidth;
use crate::nurbs::pcurve::tests::decode_surface_record;
use crate::nurbs::pcurve::tests::number_at;
use crate::nurbs::pcurve::tests::pcurve_block;
use crate::nurbs::pcurve::tests::push_f64;
use crate::nurbs::pcurve::tests::push_ident;
use crate::nurbs::pcurve::tests::push_position;
use crate::nurbs::pcurve::tests::push_vector;
use crate::nurbs::pcurve::tests::surface_block;
use crate::nurbs::pcurve::tests::tokens;
use crate::nurbs::proc_surface::DecodedProceduralSurfaceDefinition;
use crate::nurbs::toks::lex_test_span;
use crate::test_support::carrier::put_int;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::math::Point3;

#[test]
fn a_revolved_analytic_profile_keeps_the_parameter_of_its_bounds() {
    type Profile<'a> = &'a dyn Fn(&mut Vec<u8>);

    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    let ellipse = |ratio: f64| {
        move |bytes: &mut Vec<u8>| {
            push_ident(bytes, "ellipse");
            push_position(bytes, [4.0, 0.0, 0.0]);
            push_vector(bytes, [0.0, -1.0, 0.0]);
            push_vector(bytes, [2.0, 0.0, 0.0]);
            push_f64(bytes, ratio);
        }
    };
    let straight = |bytes: &mut Vec<u8>| {
        push_ident(bytes, "straight");
        push_position(bytes, [4.0, 0.0, 0.0]);
        push_vector(bytes, [0.0, 0.0, 2.0]);
    };
    let (sin, cos) = 0.5_f64.sin_cos();
    let quarter = std::f64::consts::FRAC_PI_2;
    let cases: [(Profile<'_>, f64, Point3); 5] = [
        (
            &ellipse(1.0),
            0.5,
            Point3::new(40.0 + 20.0 * cos, 0.0, 20.0 * sin),
        ),
        (
            &ellipse(0.5),
            0.5,
            Point3::new(40.0 + 20.0 * cos, 0.0, 10.0 * sin),
        ),
        (
            &ellipse(-0.5),
            0.5,
            Point3::new(40.0 + 20.0 * cos, 0.0, -10.0 * sin),
        ),
        (&straight, 0.5, Point3::new(40.0, 0.0, 10.0)),
        // A minor radius above the major one is a rational arc, which keeps
        // the angle at its joints.
        (
            &ellipse(1.0 + 1.0e-12),
            quarter,
            Point3::new(40.0, 0.0, 20.0),
        ),
    ];
    let bounds = [-quarter, quarter];
    for (push_profile, parameter, expected) in cases {
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "rot_spl_sur");
        put_int(&mut bytes, RefWidth::Four, 0x04, 23_100);
        push_profile(&mut bytes);
        for bound in bounds {
            bytes.push(0x0a);
            push_f64(&mut bytes, bound);
        }
        push_position(&mut bytes, [0.0, 0.0, 0.0]);
        push_vector(&mut bytes, [0.0, 0.0, 1.0]);
        put_int(&mut bytes, RefWidth::Four, 0x15, 0);
        bytes.extend_from_slice(&surface_block(RefWidth::Four));
        push_f64(&mut bytes, 0.001);
        for _ in 0..6 {
            put_int(&mut bytes, RefWidth::Four, 0x04, 0);
        }
        bytes.extend_from_slice(&[0x0b, 0x10]);

        let decoded = decode_surface_record(&ctx, &bytes, RefWidth::Four).expect("revolution");
        let (definition, _) = decoded.into_parts();
        let DecodedProceduralSurfaceDefinition::Revolution {
            directrix: CurveGeometry::Solved(directrix),
            parameter_interval,
            ..
        } = definition
        else {
            panic!("expected revision revolution surface");
        };
        assert_eq!(parameter_interval, bounds);
        let point = cadmpeg_ir::eval::decode::curve_point_solved(&ctx, &directrix, parameter)
            .expect("a parameter inside the bounds")
            .get();
        assert!(point.distance(expected) < 1.0e-9, "{point:?} {expected:?}");
    }
}

fn curve_context_record(name: &str, int_width: RefWidth) -> Vec<u8> {
    let mut bytes = vec![0x0f];
    push_ident(&mut bytes, name);
    for _ in 0..2 {
        push_ident(&mut bytes, "spline");
        bytes.extend_from_slice(&surface_block(int_width));
    }
    bytes.extend_from_slice(&pcurve_block(int_width));
    bytes.extend_from_slice(&pcurve_block(int_width));
    push_f64(&mut bytes, -2.0);
    push_f64(&mut bytes, 3.0);
    for values in [&[0.25][..], &[][..], &[0.5, 0.75][..]] {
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
    bytes
}

/// The decoder states the support context of a reversed intcurve cache on
/// `-t`. Patching that context writes the record's subtype parameter again,
/// for a reversed record, for a curve used only by reversed edges, and not
/// when the two reversals cancel.
#[test]
fn a_reversed_intersection_context_patches_on_the_subtype_parameter() {
    use crate::sab::{Record, Token};
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::procedural_curves::{IntersectionAsm, ProceduralCurveDefinition};

    let int_width = RefWidth::Four;
    for (record_reversed, edge_reversed) in [(true, false), (false, true), (true, true)] {
        let mut bytes = vec![if record_reversed { 0x0a } else { 0x0b }];
        bytes.extend(curve_context_record("int_int_cur", int_width));
        bytes.push(0x0b);
        bytes.push(0x10);
        let curve = Record {
            index: 1,
            name: "intcurve-curve".into(),
            tokens: lex_test_span(&bytes, int_width).expect("valid intcurve fixture"),
            offset: 0,
            len: bytes.len(),
        };
        let mut edge_tokens = vec![Token::Ref(-1); 8];
        edge_tokens.push(Token::Ref(1));
        edge_tokens.push(if edge_reversed {
            Token::True
        } else {
            Token::False
        });
        let edge = Record {
            index: 2,
            name: "edge".into(),
            tokens: edge_tokens.into(),
            offset: 0,
            len: 0,
        };
        let edits = crate::edit::AsmEditSet::from_framed(vec![curve.clone(), edge], int_width);
        let unsupported = || IntcurveSupportSide {
            surface: None,
            pcurve: None,
        };
        let reversed_once = record_reversed != edge_reversed;
        let context = if reversed_once {
            IntcurveSupportContext::try_new(
                [unsupported(), unsupported()],
                [-3.0, 2.0],
                [vec![-0.25], vec![], vec![-0.8, -0.5]],
            )
        } else {
            IntcurveSupportContext::try_new(
                [unsupported(), unsupported()],
                [-2.0, 3.0],
                [vec![0.25], vec![], vec![0.5, 0.8]],
            )
        }
        .expect("valid support context");
        let definition = ProceduralCurveDefinition::Intersection {
            context,
            asm: Some(IntersectionAsm {
                discontinuity_flag: false,
            }),
            cache: None,
        };
        edits
            .patch_procedural_curve_definition(&mut bytes, &curve, &definition)
            .expect("patch the intersection context");

        let tokens = tokens(&bytes, int_width);
        let layout = crate::nurbs::proc_curve::intersection_fields(&tokens)
            .expect("fields")
            .context;
        let read = |position: usize| number_at(&tokens, position);
        assert_eq!(
            layout.parameter_range.map(read),
            [-2.0, 3.0],
            "record {record_reversed}, edge {edge_reversed}"
        );
        assert_eq!(
            layout
                .discontinuities
                .map(|positions| positions.map(read).collect::<Vec<_>>()),
            [vec![0.25], vec![], vec![0.5, 0.8]],
            "record {record_reversed}, edge {edge_reversed}"
        );
        assert_eq!(bytes[0], if record_reversed { 0x0a } else { 0x0b });
    }
}

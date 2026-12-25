// SPDX-License-Identifier: Apache-2.0

use crate::kernel_header::RefWidth;
use crate::nurbs::core::curve_cache;
use crate::nurbs::core::curve_cache_resolving_refs;
use crate::nurbs::core::solved_curve_patch_layout;
use crate::nurbs::pcurve::tests::assert_no_procedural_curve;
use crate::nurbs::pcurve::tests::assert_no_procedural_surface;
use crate::nurbs::pcurve::tests::curve_block;
use crate::nurbs::pcurve::tests::curve_block_with_endpoint;
use crate::nurbs::pcurve::tests::decode_surface_record;
use crate::nurbs::pcurve::tests::number_at;
use crate::nurbs::pcurve::tests::pcurve_block;
use crate::nurbs::pcurve::tests::push_f64;
use crate::nurbs::pcurve::tests::push_ident;
use crate::nurbs::pcurve::tests::push_position;
use crate::nurbs::pcurve::tests::push_string;
use crate::nurbs::pcurve::tests::push_vector;
use crate::nurbs::pcurve::tests::selects_pcurve;
use crate::nurbs::pcurve::tests::surface_block;
use crate::nurbs::pcurve::tests::surface_block_with_x_offset;
use crate::nurbs::pcurve::tests::tokens;
use crate::nurbs::proc_curve::EmbeddedSurfaceCurve;
use crate::nurbs::proc_curve::ProjectionTailFields;
use crate::nurbs::proc_surface::DecodedProceduralSurfaceDefinition;
use crate::nurbs::proc_surface::OffsetSupport;
use crate::nurbs::proc_surface::TaperReference;
use crate::nurbs::toks::lex_test_span;
use crate::nurbs::toks::test_table;
use crate::nurbs::toks::LexedPayload;
use crate::test_support::carrier::put_int;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;

#[test]
fn offset_surface_uses_direct_support_fields_then_cache() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        for name in ["off_spl_sur", "offsur"] {
            let mut bytes = vec![0x0f];
            push_ident(&mut bytes, name);
            push_ident(&mut bytes, "plane");
            push_position(&mut bytes, [0.5, 1.0, 1.5]);
            push_vector(&mut bytes, [0.0, 0.0, 1.0]);
            push_vector(&mut bytes, [1.0, 0.0, 0.0]);
            bytes.push(0x0b);
            push_f64(&mut bytes, -0.25);
            put_int(&mut bytes, int_width, 0x15, 2);
            put_int(&mut bytes, int_width, 0x15, 3);
            if name == "off_spl_sur" {
                bytes.push(0x0b);
            }
            bytes.extend_from_slice(&surface_block(int_width));
            push_f64(&mut bytes, 0.001);
            bytes.push(0x10);

            let decoded = decode_surface_record(&asm_decode_ctx, &bytes, int_width)
                .unwrap_or_else(|| panic!("offset surface {name} at width {int_width}"));
            let fit_tolerance = decoded.legacy_cache_fit_tolerance().expect("fit tolerance");
            let (definition, _) = decoded.into_parts();
            let DecodedProceduralSurfaceDefinition::Offset {
                support,
                distance,
                layout:
                    crate::nurbs::proc_surface::EmbeddedOffsetLayout::Legacy {
                        u_sense,
                        v_sense,
                        extension: flags,
                    },
            } = definition
            else {
                panic!("expected legacy offset surface");
            };

            assert!(
                matches!(support, OffsetSupport::Surface(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)))
                if {
                    let origin = plane_surface.origin();
                    (origin.x - 5.0).abs() < f64::EPSILON
                        && (origin.y - 10.0).abs() < f64::EPSILON
                        && (origin.z - 15.0).abs() < f64::EPSILON
                })
            );
            assert!((distance - -2.5).abs() < f64::EPSILON);
            assert_eq!(u_sense, 2);
            assert_eq!(v_sense, 3);
            assert_eq!(
                flags,
                if name == "off_spl_sur" {
                    cadmpeg_ir::geometry::LegacyExtensionFlags::Disabled {}
                } else {
                    cadmpeg_ir::geometry::LegacyExtensionFlags::Absent {}
                }
            );
            assert!((fit_tolerance - 0.01).abs() < f64::EPSILON * 10.0);
        }
    }
}

#[test]
fn offset_surface_rejects_nested_cache_substitution() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "offsur");
        push_ident(&mut bytes, "plane");
        push_position(&mut bytes, [0.0, 0.0, 0.0]);
        push_vector(&mut bytes, [0.0, 0.0, 1.0]);
        push_vector(&mut bytes, [1.0, 0.0, 0.0]);
        bytes.push(0x0b);
        push_f64(&mut bytes, 0.25);
        put_int(&mut bytes, int_width, 0x15, 0);
        put_int(&mut bytes, int_width, 0x15, 0);
        bytes.push(0x0f);
        push_ident(&mut bytes, "support");
        bytes.extend_from_slice(&surface_block(int_width));
        bytes.push(0x10);
        push_f64(&mut bytes, 0.001);
        bytes.push(0x10);

        assert_no_procedural_surface(&bytes, int_width);
    }
}

#[test]
fn revision_deformable_surface_mode3_preserves_its_distinct_frame() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for revision in [22_506_i64, 22_800] {
        for int_width in [RefWidth::Four, RefWidth::Eight] {
            let mut bytes = vec![0x0f];
            push_ident(&mut bytes, "defm_spl_sur");
            put_int(&mut bytes, int_width, 0x04, revision);
            push_ident(&mut bytes, "cone");
            push_position(&mut bytes, [0.0, 0.0, 0.0]);
            push_vector(&mut bytes, [0.0, 0.0, 1.0]);
            push_vector(&mut bytes, [2.0, 0.0, 0.0]);
            push_f64(&mut bytes, 1.2);
            bytes.push(0x0b);
            bytes.push(0x0b);
            push_f64(&mut bytes, 0.5);
            push_f64(&mut bytes, 0.866_025_403_784_438_6);
            push_f64(&mut bytes, 0.25);
            bytes.push(0x0a);
            for bound in [0.0, 1.0, 0.0, 1.0] {
                bytes.push(0x0a);
                push_f64(&mut bytes, bound);
            }
            put_int(&mut bytes, int_width, 0x04, 3);
            for vector in [
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 1.0, 1.0],
            ] {
                push_vector(&mut bytes, vector);
            }
            push_f64(&mut bytes, 2.5);
            bytes.extend_from_slice(&[0x0a, 0x0b, 0x0a]);
            push_position(&mut bytes, [1.0, 2.0, 3.0]);
            push_vector(&mut bytes, [2.0, 0.0, 0.0]);
            push_vector(&mut bytes, [0.0, 2.0, 0.0]);
            push_f64(&mut bytes, 3.5);
            bytes.extend_from_slice(&[0x0b, 0x0a]);
            for value in [4.5, 5.5, 6.5] {
                push_f64(&mut bytes, value);
            }
            bytes.extend_from_slice(&[0x0a, 0x0b, 0x0a, 0x0b, 0x0a]);
            push_f64(&mut bytes, 7.5);
            put_int(&mut bytes, int_width, 0x04, 19);
            put_int(&mut bytes, int_width, 0x15, 0);
            bytes.extend_from_slice(&surface_block(int_width));
            push_f64(&mut bytes, 0.001);
            for _ in 0..6 {
                put_int(&mut bytes, int_width, 0x04, 0);
            }
            bytes.push(0x0b);
            bytes.push(0x10);

            let decoded = decode_surface_record(&asm_decode_ctx, &bytes, int_width)
                .unwrap_or_else(|| panic!("revision deformable surface at width {int_width}"));
            assert_eq!(decoded.legacy_cache_fit_tolerance(), None);
            let (definition, _) = decoded.into_parts();
            let DecodedProceduralSurfaceDefinition::Deformable(construction) = definition else {
                panic!("expected deformable surface");
            };
            let crate::nurbs::proc_surface::EmbeddedDeformableSurfaceLayout::Revision(
                revision_form,
            ) = construction.layout
            else {
                panic!("expected revision form");
            };
            assert_eq!(revision_form.revision.get(), revision);
            assert!(revision_form.cache.parameterization().is_none());
            assert_eq!(
                revision_form
                    .cache
                    .fit_tolerance()
                    .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
                Some(0.01)
            );
            assert_eq!(
                revision_form.support_bounds,
                [Some(0.0), Some(1.0), Some(0.0), Some(1.0)]
            );
            let crate::nurbs::proc_surface::EmbeddedDeformableSurfaceData::Resolved(data) =
                construction.data
            else {
                panic!("expected resolved revision mode-3 data")
            };
            let cadmpeg_ir::geometry::deformable_surfaces::DeformableSurfaceData::RevisionMode3 {
                leading_parameter,
                trailing_point,
                trailing_vectors,
                frame_parameter,
                parameters,
                trailing_parameter,
                trailing_value,
                ..
            } = data
            else {
                panic!("expected revision mode-3 data");
            };
            assert_eq!(leading_parameter, 2.5);
            assert_eq!(trailing_point, Point3::new(10.0, 20.0, 30.0));
            assert_eq!(trailing_vectors[1], Vector3::new(0.0, 2.0, 0.0));
            assert_eq!(frame_parameter, 3.5);
            assert_eq!(parameters, [4.5, 5.5, 6.5]);
            assert_eq!(trailing_parameter, 7.5);
            assert_eq!(trailing_value, 19);
        }
    }
}

#[test]
fn taper_surface_uses_direct_construction_cache_then_variant_tail() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    let variants = [
        ("taper_spl_sur", 0u8),
        ("ortho_spl_sur", 1),
        ("orthosur", 1),
        ("edge_tpr_spl_sur", 2),
        ("shadow_tpr_spl_sur", 3),
        ("shadowtapersur", 3),
        ("ruled_tpr_spl_sur", 4),
        ("ruledtapersur", 4),
        ("swept_tpr_spl_sur", 5),
        ("swepttapersur", 5),
    ];
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        for (name, kind) in variants {
            let mut bytes = vec![0x0f];
            push_ident(&mut bytes, name);
            push_ident(&mut bytes, "plane");
            push_position(&mut bytes, [0.0, 0.0, 0.0]);
            push_vector(&mut bytes, [0.0, 0.0, 1.0]);
            push_vector(&mut bytes, [1.0, 0.0, 0.0]);
            bytes.push(0x0b);
            bytes.extend_from_slice(&curve_block_with_endpoint(int_width, [4.0, 0.0, 0.0]));
            push_ident(&mut bytes, "nullbs");
            push_f64(&mut bytes, 0.25);
            bytes.extend_from_slice(&surface_block(int_width));
            push_f64(&mut bytes, 0.001);
            if kind == 1 {
                bytes.push(0x0a);
            }
            if kind >= 2 {
                push_vector(&mut bytes, [1.0, 2.0, 3.0]);
            }
            if matches!(kind, 3..=5) {
                push_f64(&mut bytes, 0.6);
                push_f64(&mut bytes, 0.8);
            }
            if kind == 4 {
                push_f64(&mut bytes, 1.5);
            }
            bytes.push(0x10);

            let decoded = decode_surface_record(&asm_decode_ctx, &bytes, int_width)
                .unwrap_or_else(|| panic!("taper surface {name} at width {int_width}"));
            let fit_tolerance = decoded.legacy_cache_fit_tolerance().expect("fit tolerance");
            let (definition, _) = decoded.into_parts();
            let DecodedProceduralSurfaceDefinition::Taper {
                reference,
                pcurve,
                parameter,
                taper,
                revision_form: None,
                ..
            } = definition
            else {
                panic!("expected legacy taper surface");
            };

            let TaperReference::Nurbs(reference) = reference else {
                panic!("expected a solved reference curve");
            };
            assert!((reference.control_points()[1].x - 40.0).abs() < f64::EPSILON);
            assert!(pcurve.is_none());
            assert!((parameter - 0.25).abs() < f64::EPSILON);
            assert!((fit_tolerance - 0.01).abs() < f64::EPSILON * 10.0);
            assert!(matches!(
                (kind, taper),
                (
                    0,
                    cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Standard {}
                ) | (
                    1,
                    cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Orthogonal {
                        sense: true
                    }
                ) | (
                    2,
                    cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Edge { .. }
                ) | (
                    3,
                    cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Shadow { .. }
                ) | (
                    4,
                    cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Ruled { .. }
                ) | (
                    5,
                    cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Swept { .. }
                )
            ));
        }
    }
}

#[test]
fn taper_surface_rejects_nested_cache_substitution() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "taper_spl_sur");
        push_ident(&mut bytes, "plane");
        push_position(&mut bytes, [0.0, 0.0, 0.0]);
        push_vector(&mut bytes, [0.0, 0.0, 1.0]);
        push_vector(&mut bytes, [1.0, 0.0, 0.0]);
        bytes.push(0x0b);
        bytes.extend_from_slice(&curve_block(int_width));
        push_ident(&mut bytes, "nullbs");
        push_f64(&mut bytes, 0.25);
        bytes.push(0x0f);
        push_ident(&mut bytes, "support");
        bytes.extend_from_slice(&surface_block(int_width));
        bytes.push(0x10);
        push_f64(&mut bytes, 0.001);
        bytes.push(0x10);

        assert_no_procedural_surface(&bytes, int_width);
    }
}

#[test]
fn compound_surface_uses_leading_cache_then_parameterized_components() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "comp_spl_sur");
        bytes.extend_from_slice(&surface_block_with_x_offset(int_width, 5.0));
        push_f64(&mut bytes, 0.001);
        put_int(&mut bytes, int_width, 0x04, 2);
        push_f64(&mut bytes, 0.25);
        push_f64(&mut bytes, 0.75);
        for origin in [[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]] {
            push_ident(&mut bytes, "plane");
            push_position(&mut bytes, origin);
            push_vector(&mut bytes, [0.0, 0.0, 1.0]);
            push_vector(&mut bytes, [1.0, 0.0, 0.0]);
            bytes.push(0x0b);
        }
        bytes.push(0x10);

        let decoded = decode_surface_record(&asm_decode_ctx, &bytes, int_width)
            .unwrap_or_else(|| panic!("compound surface at width {int_width}"));
        let fit_tolerance = decoded.legacy_cache_fit_tolerance().expect("fit tolerance");
        let (definition, _) = decoded.into_parts();
        let DecodedProceduralSurfaceDefinition::Compound { components } = definition else {
            panic!("expected compound surface");
        };

        assert!((components[0].parameter - 0.25).abs() < f64::EPSILON);
        assert!((components[1].parameter - 0.75).abs() < f64::EPSILON);
        assert_eq!(components.len(), 2);
        assert!(
            matches!(components[0].component, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface))
            if {
                let origin = plane_surface.origin();
                (origin.x - 10.0).abs() < f64::EPSILON
                    && (origin.y - 20.0).abs() < f64::EPSILON
                    && (origin.z - 30.0).abs() < f64::EPSILON
            })
        );
        assert!(
            matches!(components[1].component, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface))
            if {
                let origin = plane_surface.origin();
                (origin.x - 40.0).abs() < f64::EPSILON
                    && (origin.y - 50.0).abs() < f64::EPSILON
                    && (origin.z - 60.0).abs() < f64::EPSILON
            })
        );
        assert!((fit_tolerance - 0.01).abs() < f64::EPSILON * 10.0);
    }
}

#[test]
fn compound_surface_rejects_nonleading_cache_and_trailing_fields() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        for malformed in [0u8, 1] {
            let mut bytes = vec![0x0f];
            push_ident(&mut bytes, "comp_spl_sur");
            if malformed == 0 {
                bytes.push(0x0f);
                push_ident(&mut bytes, "support");
            }
            bytes.extend_from_slice(&surface_block(int_width));
            if malformed == 0 {
                bytes.push(0x10);
            }
            push_f64(&mut bytes, 0.001);
            put_int(&mut bytes, int_width, 0x04, 0);
            if malformed == 1 {
                bytes.push(0x0b);
            }
            bytes.push(0x10);

            assert_no_procedural_surface(&bytes, int_width);
        }
    }
}

#[test]
fn loft_surface_walks_bridge_to_direct_cache() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        for name in ["loft_spl_sur", "loftsur"] {
            let mut bytes = vec![0x0f];
            push_ident(&mut bytes, name);
            put_int(&mut bytes, int_width, 0x04, 0);
            put_int(&mut bytes, int_width, 0x04, 0);
            for value in [-1.0, 2.0, -3.0, 4.0] {
                push_f64(&mut bytes, value);
            }
            for value in [1, 2, 3, 4] {
                put_int(&mut bytes, int_width, 0x15, value);
            }
            put_int(&mut bytes, int_width, 0x04, 7);
            bytes.push(0x0a);
            put_int(&mut bytes, int_width, 0x04, 11);
            push_f64(&mut bytes, 0.25);
            put_int(&mut bytes, int_width, 0x15, 12);
            push_string(&mut bytes, "bridge");
            bytes.extend_from_slice(&surface_block(int_width));
            push_f64(&mut bytes, 0.001);
            bytes.push(0x10);

            let decoded = decode_surface_record(&asm_decode_ctx, &bytes, int_width)
                .unwrap_or_else(|| panic!("loft surface {name} at width {int_width}"));
            let fit_tolerance = decoded.legacy_cache_fit_tolerance().expect("fit tolerance");
            let (definition, _) = decoded.into_parts();
            let DecodedProceduralSurfaceDefinition::Loft(loft) = definition else {
                panic!("expected legacy loft surface");
            };

            assert!(loft.sections.iter().all(Vec::is_empty));
            let crate::nurbs::proc_surface::EmbeddedLoftLayout::Legacy {
                closures,
                singularities,
                mode,
                bridge,
                ..
            } = loft.layout
            else {
                panic!("expected legacy loft layout")
            };
            assert_eq!(
                closures,
                [
                    cadmpeg_ir::geometry::surface_payloads::LoftClosure::Closed { interval: None },
                    cadmpeg_ir::geometry::surface_payloads::LoftClosure::Periodic {},
                ]
            );
            assert_eq!(singularities, [3, 4]);
            assert_eq!(mode, 7);
            assert_eq!(bridge.len(), 5);
            assert!(matches!(
                bridge.as_slice(),
                [
                    cadmpeg_ir::geometry::lofts::LoftBridgeToken::Boolean(true),
                    cadmpeg_ir::geometry::lofts::LoftBridgeToken::Integer(11),
                    cadmpeg_ir::geometry::lofts::LoftBridgeToken::Double(value),
                    cadmpeg_ir::geometry::lofts::LoftBridgeToken::Enum(12),
                    cadmpeg_ir::geometry::lofts::LoftBridgeToken::Text(text),
                ] if (*value - 0.25).abs() < f64::EPSILON && text == "bridge"
            ));
            assert!((fit_tolerance - 0.01).abs() < f64::EPSILON * 10.0);
        }
    }
}

#[test]
fn loft_surface_rejects_nested_cache_substitution() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "loftsur");
        put_int(&mut bytes, int_width, 0x04, 0);
        put_int(&mut bytes, int_width, 0x04, 0);
        for value in [-1.0, 2.0, -3.0, 4.0] {
            push_f64(&mut bytes, value);
        }
        for value in [0, 0, 0, 0] {
            put_int(&mut bytes, int_width, 0x15, value);
        }
        put_int(&mut bytes, int_width, 0x04, 0);
        bytes.push(0x0f);
        push_ident(&mut bytes, "support");
        bytes.extend_from_slice(&surface_block(int_width));
        bytes.push(0x10);
        push_f64(&mut bytes, 0.001);
        bytes.push(0x10);

        assert_no_procedural_surface(&bytes, int_width);
    }
}

#[test]
fn exact_surface_uses_leading_cache_ranges_then_extension() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        for name in ["exact_spl_sur", "exactsur"] {
            let mut bytes = vec![0x0f];
            push_ident(&mut bytes, name);
            bytes.extend_from_slice(&surface_block(int_width));
            push_f64(&mut bytes, 0.001);
            for value in [-1.0, 2.0, -3.0, 4.0] {
                push_f64(&mut bytes, value);
            }
            put_int(&mut bytes, int_width, 0x04, 9);
            bytes.push(0x10);

            let decoded = decode_surface_record(&asm_decode_ctx, &bytes, int_width)
                .unwrap_or_else(|| panic!("exact surface {name} at width {int_width}"));
            let fit_tolerance = decoded.legacy_cache_fit_tolerance().expect("fit tolerance");
            let (definition, _) = decoded.into_parts();
            let DecodedProceduralSurfaceDefinition::Exact {
                parameter_ranges: Some(ranges),
                asm:
                    cadmpeg_ir::geometry::procedural_surfaces::ExactSpline::Legacy { extension, .. },
            } = definition
            else {
                panic!("expected legacy exact surface");
            };

            assert!((ranges[0][0] - -1.0).abs() < f64::EPSILON);
            assert!((ranges[0][1] - 2.0).abs() < f64::EPSILON);
            assert!((ranges[1][0] - -3.0).abs() < f64::EPSILON);
            assert!((ranges[1][1] - 4.0).abs() < f64::EPSILON);
            assert_eq!(extension, 9);
            assert!((fit_tolerance - 0.01).abs() < f64::EPSILON * 10.0);
        }
    }
}

#[test]
fn exact_surface_rejects_nonleading_cache_and_trailing_fields() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        for malformed in [0u8, 1] {
            let mut bytes = vec![0x0f];
            push_ident(&mut bytes, "exactsur");
            if malformed == 0 {
                bytes.push(0x0f);
                push_ident(&mut bytes, "support");
            }
            bytes.extend_from_slice(&surface_block(int_width));
            if malformed == 0 {
                bytes.push(0x10);
            }
            push_f64(&mut bytes, 0.001);
            for value in [-1.0, 2.0, -3.0, 4.0] {
                push_f64(&mut bytes, value);
            }
            put_int(&mut bytes, int_width, 0x04, 9);
            if malformed == 1 {
                bytes.push(0x0b);
            }
            bytes.push(0x10);

            assert_no_procedural_surface(&bytes, int_width);
        }
    }
}

#[test]
fn ruled_surface_uses_two_direct_profiles_then_cache() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "rule_sur");
        bytes.extend_from_slice(&curve_block_with_endpoint(int_width, [1.0, 0.0, 0.0]));
        bytes.extend_from_slice(&curve_block_with_endpoint(int_width, [4.0, 0.0, 0.0]));
        bytes.extend_from_slice(&surface_block(int_width));
        push_f64(&mut bytes, 0.001);
        bytes.push(0x10);

        let decoded = decode_surface_record(&asm_decode_ctx, &bytes, int_width)
            .unwrap_or_else(|| panic!("ruled surface at width {int_width}"));
        let cache_fit_tolerance = decoded.legacy_cache_fit_tolerance();
        let (definition, _) = decoded.into_parts();
        let DecodedProceduralSurfaceDefinition::Ruled { first, second } = definition else {
            panic!("expected ruled surface");
        };

        assert!((first.control_points()[1].x - 10.0).abs() < f64::EPSILON);
        assert!((second.control_points()[1].x - 40.0).abs() < f64::EPSILON);
        assert!((cache_fit_tolerance.expect("fit tolerance") - 0.01).abs() < f64::EPSILON * 10.0);
    }
}

#[test]
fn ruled_surface_rejects_nested_profile_substitution() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "rule_sur");
        bytes.push(0x0f);
        push_ident(&mut bytes, "support");
        bytes.extend_from_slice(&curve_block(int_width));
        bytes.push(0x10);
        bytes.extend_from_slice(&curve_block(int_width));
        bytes.extend_from_slice(&curve_block(int_width));
        bytes.extend_from_slice(&surface_block(int_width));
        push_f64(&mut bytes, 0.001);
        bytes.push(0x10);

        assert_no_procedural_surface(&bytes, int_width);
    }
}

#[test]
fn sum_surface_uses_two_direct_curves_origin_then_cache() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "sum_spl_sur");
        bytes.extend_from_slice(&curve_block_with_endpoint(int_width, [1.0, 0.0, 0.0]));
        bytes.extend_from_slice(&curve_block_with_endpoint(int_width, [4.0, 0.0, 0.0]));
        push_position(&mut bytes, [0.5, 1.0, 1.5]);
        bytes.extend_from_slice(&surface_block(int_width));
        push_f64(&mut bytes, 0.001);
        bytes.push(0x10);

        let decoded = decode_surface_record(&asm_decode_ctx, &bytes, int_width)
            .unwrap_or_else(|| panic!("sum surface at width {int_width}"));
        let fit_tolerance = decoded.legacy_cache_fit_tolerance().expect("fit tolerance");
        let (definition, _) = decoded.into_parts();
        let DecodedProceduralSurfaceDefinition::Sum {
            first,
            second,
            basepoint,
            revision_form: None,
        } = definition
        else {
            panic!("expected legacy sum surface");
        };
        let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(first)) = first else {
            panic!("expected first NURBS curve");
        };
        let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(second)) = second else {
            panic!("expected second NURBS curve");
        };

        assert!((first.control_points()[1].x - 10.0).abs() < f64::EPSILON);
        assert!((second.control_points()[1].x - 40.0).abs() < f64::EPSILON);
        assert!((basepoint.x - 5.0).abs() < f64::EPSILON);
        assert!((basepoint.y - 10.0).abs() < f64::EPSILON);
        assert!((basepoint.z - 15.0).abs() < f64::EPSILON);
        assert!((fit_tolerance - 0.01).abs() < f64::EPSILON * 10.0);
    }
}

#[test]
fn sum_surface_rejects_nested_curve_substitution() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "sum_spl_sur");
        bytes.push(0x0f);
        push_ident(&mut bytes, "support");
        bytes.extend_from_slice(&curve_block(int_width));
        bytes.push(0x10);
        bytes.extend_from_slice(&curve_block(int_width));
        bytes.extend_from_slice(&curve_block(int_width));
        push_position(&mut bytes, [0.0, 0.0, 0.0]);
        bytes.extend_from_slice(&surface_block(int_width));
        push_f64(&mut bytes, 0.001);
        bytes.push(0x10);

        assert_no_procedural_surface(&bytes, int_width);
    }
}

#[test]
fn revolution_surface_uses_direct_profile_axis_then_cache() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "rot_spl_sur");
        bytes.extend_from_slice(&curve_block_with_endpoint(int_width, [4.0, 0.0, 0.0]));
        push_position(&mut bytes, [0.5, 1.0, 1.5]);
        push_vector(&mut bytes, [0.0, 0.0, 2.0]);
        bytes.extend_from_slice(&surface_block(int_width));
        push_f64(&mut bytes, 0.001);
        bytes.push(0x10);

        let decoded = decode_surface_record(&asm_decode_ctx, &bytes, int_width)
            .unwrap_or_else(|| panic!("revolution surface at width {int_width}"));
        let fit_tolerance = decoded.legacy_cache_fit_tolerance().expect("fit tolerance");
        let (definition, _) = decoded.into_parts();
        let DecodedProceduralSurfaceDefinition::Revolution {
            directrix,
            axis_origin,
            axis_direction,
            angular_interval,
            parameter_interval,
            revision_form: None,
        } = definition
        else {
            panic!("expected legacy revolution surface");
        };
        let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(directrix)) = directrix else {
            panic!("expected NURBS profile");
        };

        assert!((directrix.control_points()[1].x - 40.0).abs() < f64::EPSILON);
        assert!((axis_origin.x - 5.0).abs() < f64::EPSILON);
        assert!((axis_origin.y - 10.0).abs() < f64::EPSILON);
        assert!((axis_origin.z - 15.0).abs() < f64::EPSILON);
        assert!((axis_direction.as_raw().x - 0.0).abs() < f64::EPSILON);
        assert!((axis_direction.as_raw().y - 0.0).abs() < f64::EPSILON);
        assert!((axis_direction.as_raw().z - 1.0).abs() < f64::EPSILON);
        assert!((angular_interval[0] - 0.0).abs() < f64::EPSILON);
        assert!((angular_interval[1] - 1.0).abs() < f64::EPSILON);
        assert!((parameter_interval[0] - 0.0).abs() < f64::EPSILON);
        assert!((parameter_interval[1] - 1.0).abs() < f64::EPSILON);
        assert!((fit_tolerance - 0.01).abs() < f64::EPSILON * 10.0);
    }
}

#[test]
fn revolution_surface_rejects_nested_profile_substitution() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "rot_spl_sur");
        bytes.push(0x0f);
        push_ident(&mut bytes, "support");
        bytes.extend_from_slice(&curve_block(int_width));
        bytes.push(0x10);
        bytes.extend_from_slice(&curve_block(int_width));
        push_position(&mut bytes, [0.0, 0.0, 0.0]);
        push_vector(&mut bytes, [0.0, 0.0, 1.0]);
        bytes.extend_from_slice(&surface_block(int_width));
        push_f64(&mut bytes, 0.001);
        bytes.push(0x10);

        assert_no_procedural_surface(&bytes, int_width);
    }
}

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

#[test]
fn revision_revolution_uses_the_shared_tails_solved_cache_domain() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "rot_spl_sur");
        put_int(&mut bytes, int_width, 0x04, 23_100);
        bytes.extend_from_slice(&curve_block_with_endpoint(int_width, [4.0, 0.0, 0.0]));
        bytes.extend_from_slice(&[0x0b, 0x0b]);
        push_position(&mut bytes, [0.5, 1.0, 1.5]);
        push_vector(&mut bytes, [0.0, 0.0, 2.0]);
        put_int(&mut bytes, int_width, 0x15, 0);
        bytes.extend_from_slice(&surface_block(int_width));
        push_f64(&mut bytes, 0.001);
        for _ in 0..6 {
            put_int(&mut bytes, int_width, 0x04, 0);
        }
        bytes.push(0x0b);
        bytes.push(0x10);

        let decoded = decode_surface_record(&asm_decode_ctx, &bytes, int_width)
            .unwrap_or_else(|| panic!("revision revolution surface at width {int_width}"));
        let (definition, _) = decoded.into_parts();
        let DecodedProceduralSurfaceDefinition::Revolution {
            angular_interval,
            parameter_interval,
            revision_form: Some(_),
            ..
        } = definition
        else {
            panic!("expected revision revolution surface");
        };

        assert!((angular_interval[0] - 0.0).abs() < f64::EPSILON);
        assert!((angular_interval[1] - 1.0).abs() < f64::EPSILON);
        assert!((parameter_interval[0] - 0.0).abs() < f64::EPSILON);
        assert!((parameter_interval[1] - 1.0).abs() < f64::EPSILON);
    }
}

/// The surface cache that `record` resolves through the subtype table of
/// `active`.
fn resolve_surface_cache(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    record: &[u8],
    active: &[u8],
    int_width: RefWidth,
) -> Option<cadmpeg_ir::geometry::nurbs::NurbsSurface> {
    crate::nurbs::core::surface_cache_resolving_refs(
        ctx,
        &crate::nurbs::toks::lex_test_span(record, int_width)
            .expect("valid single-record byte fixture"),
        &crate::nurbs::toks::test_table(active, int_width)
            .expect("valid single-record byte fixture"),
    )
    .transpose()
    .expect("resolve the surface cache reference")
}

#[test]
fn surface_cache_resolves_width4_subtype_ref() {
    let resource_arena = cadmpeg_core::decode::DecodeArena::new();
    let (resource_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &resource_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    // Active slice: one named subtype span holding the surface cache.
    let mut active = vec![0x0f, 0x0d, 0x07];
    active.extend_from_slice(b"spl_sur");
    active.extend_from_slice(&surface_block(RefWidth::Four));
    active.push(0x10);
    // Record: `ref 0` into the subtype table, 4-byte index payload.
    let mut record = vec![0x0f, 0x0d, 0x03];
    record.extend_from_slice(b"ref");
    put_int(&mut record, RefWidth::Four, 0x04, 0);
    record.push(0x10);
    let surface = resolve_surface_cache(&resource_ctx, &record, &active, RefWidth::Four)
        .expect("resolved width-4 ref");
    assert_eq!((surface.u_count(), surface.v_count()), (2, 2));
}

#[test]
fn surface_cache_resolves_compact_subtype_refs_at_both_widths() {
    let resource_arena = cadmpeg_core::decode::DecodeArena::new();
    let (resource_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &resource_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut active = vec![0x0f];
        push_ident(&mut active, "spl_sur");
        active.extend_from_slice(&surface_block(int_width));
        active.push(0x10);
        let mut record = vec![0x0f];
        put_int(&mut record, int_width, 0x04, 0);
        record.push(0x10);
        let surface = resolve_surface_cache(&resource_ctx, &record, &active, int_width)
            .unwrap_or_else(|| panic!("compact subtype ref at width {int_width}"));
        assert_eq!((surface.u_count(), surface.v_count()), (2, 2));
    }
}

#[test]
fn spring_layout_walks_both_integer_widths() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = vec![0x0f, 0x0d, 0x0e];
        bytes.extend_from_slice(b"spring_int_cur");
        for _ in 0..2 {
            bytes.extend_from_slice(&[0x0d, 0x0c]);
            bytes.extend_from_slice(b"null_surface");
            for value in [0.0, 1.0, 2.0, 3.0] {
                push_f64(&mut bytes, value);
            }
        }
        bytes.extend_from_slice(&[0x0d, 0x06]);
        bytes.extend_from_slice(b"nullbs");
        push_f64(&mut bytes, -1.0);
        push_f64(&mut bytes, 1.0);
        bytes.extend_from_slice(&[0x0d, 0x06]);
        bytes.extend_from_slice(b"nullbs");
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
        bytes.push(0x0a);
        let direction = bytes.len();
        put_int(&mut bytes, int_width, 0x15, -3);
        bytes.push(0x10);

        let payload = LexedPayload::new(&bytes, int_width);
        let fields = crate::nurbs::proc_curve::spring_fields(payload.tokens())
            .unwrap_or_else(|| panic!("spring fields at width {int_width}"));
        assert_eq!(payload.offset(fields.direction), Some(direction));
        assert_context_fields(&payload, fields.context);
        assert_eq!(fields.discontinuity_flag + 1, fields.direction);
    }
}

/// The fields name the range `[-2, 3]` and the discontinuity lists
/// `[0.25]`, `[]` and `[0.5, 0.75]`.
fn assert_context_fields(payload: &LexedPayload, fields: crate::nurbs::proc_curve::ContextFields) {
    let number = |position| number_at(payload.tokens(), position);
    assert_eq!(fields.parameter_range.map(number), [-2.0, 3.0]);
    assert_eq!(
        fields
            .discontinuities
            .map(|positions| positions.map(number).collect::<Vec<_>>()),
        [vec![0.25], vec![], vec![0.5, 0.75]]
    );
}

/// An open subtype scope `name` with two surface supports, their pcurves, the
/// range `[-2, 3]`, and discontinuity lists of one, no, and two values.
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

#[test]
fn three_surface_layout_walks_both_integer_widths() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = curve_context_record("sss_int_cur", int_width);
        let selector = bytes.len();
        put_int(&mut bytes, int_width, 0x04, 7);
        bytes.extend_from_slice(&[0x0d, 0x06]);
        bytes.extend_from_slice(b"spline");
        bytes.extend_from_slice(&surface_block(int_width));
        bytes.extend_from_slice(&pcurve_block(int_width));

        let payload = LexedPayload::new(&bytes, int_width);
        let (_, fields) =
            crate::nurbs::proc_curve::embedded_three_surface_intersection(payload.tokens())
                .unwrap_or_else(|| panic!("three-surface fields at width {int_width}"));
        assert_eq!(payload.offset(fields.selector), Some(selector));
        assert_context_fields(&payload, fields.context);
    }
}

#[test]
fn surface_curve_layout_walks_each_family_at_both_widths() {
    use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamilyKind;
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        for (name, family) in [
            ("blend_int_cur", SurfaceCurveFamilyKind::Blend),
            ("surf_int_cur", SurfaceCurveFamilyKind::SurfaceConstrained),
            ("par_int_cur", SurfaceCurveFamilyKind::Parametric),
            ("skin_int_cur", SurfaceCurveFamilyKind::Skin),
        ] {
            let bytes = curve_context_record(name, int_width);

            let payload = LexedPayload::new(&bytes, int_width);
            let (stored, fields) = crate::nurbs::proc_curve::surface_curve_fields(payload.tokens())
                .unwrap_or_else(|| panic!("{name} fields at width {int_width}"));
            assert_eq!(stored, family);
            assert_context_fields(&payload, fields);
        }
    }
}

#[test]
fn intersection_layout_walks_modern_and_legacy_names_at_both_widths() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        for name in ["int_int_cur", "surf_surf_int_cur", "surfintcur"] {
            let mut bytes = curve_context_record(name, int_width);
            let flag = bytes.len();
            bytes.push(0x0a);

            let payload = LexedPayload::new(&bytes, int_width);
            let fields = crate::nurbs::proc_curve::intersection_fields(payload.tokens())
                .unwrap_or_else(|| panic!("{name} fields at width {int_width}"));
            assert_eq!(payload.offset(fields.discontinuity_flag), Some(flag));
            assert_context_fields(&payload, fields.context);
        }
    }
}

/// Decodes the curve `record` with a subtype table that holds the surface scope
/// `support` as entry 0 and then `record`.
fn decode_over_support(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    support: &str,
    record: &[u8],
    int_width: RefWidth,
) -> Option<crate::nurbs::proc_curve::DecodedProceduralCurve> {
    let mut active = vec![0x0f];
    push_ident(&mut active, support);
    active.extend_from_slice(&surface_block(int_width));
    active.push(0x10);
    active.extend_from_slice(record);
    crate::nurbs::proc_curve::procedural_curve_resolving_refs(
        ctx,
        &lex_test_span(record, int_width).expect("valid single-record byte fixture"),
        &test_table(&active, int_width).expect("valid single-record byte fixture"),
    )
    .transpose()
    .expect("decode the procedural curve")
}

#[test]
fn cache_first_intersection_resolves_support_ref_and_nullable_pcurve() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut record = vec![0x0f];
        push_ident(&mut record, "int_int_cur");
        put_int(&mut record, int_width, 0x04, 22_507);
        put_int(&mut record, int_width, 0x15, 0);
        record.extend_from_slice(&curve_block(int_width));
        push_f64(&mut record, 1.0e-6);
        push_ident(&mut record, "plane");
        push_position(&mut record, [0.0, 0.0, 0.0]);
        push_vector(&mut record, [0.0, 0.0, 1.0]);
        push_vector(&mut record, [1.0, 0.0, 0.0]);
        record.push(0x0b);
        record.extend_from_slice(&[0x0b; 4]);
        push_ident(&mut record, "spline");
        record.push(0x0b);
        record.push(0x0f);
        push_ident(&mut record, "ref");
        put_int(&mut record, int_width, 0x04, 0);
        record.push(0x10);
        for value in [-2.0, 2.0, -3.0, 3.0] {
            record.push(0x0a);
            push_f64(&mut record, value);
        }
        push_ident(&mut record, "nullbs");
        record.extend_from_slice(&pcurve_block(int_width));
        record.extend_from_slice(&[0x0b, 0x0b]);
        for _ in 0..4 {
            put_int(&mut record, int_width, 0x04, 0);
        }
        record.push(0x10);

        let decoded =
            decode_over_support(&asm_decode_ctx, "intersection_support", &record, int_width)
                .unwrap_or_else(|| panic!("cache-first intersection at width {int_width}"));
        let crate::nurbs::proc_curve::ProceduralCurveConstruction::Intersection(context, flag) =
            decoded.construction
        else {
            panic!("typed intersection context")
        };
        assert!(!flag);
        assert_eq!(context.parameter_range, [0.0, 1.0]);
        assert!(matches!(
            context.surfaces[0],
            crate::nurbs::proc_curve::SupportSlot::Surface(SurfaceGeometry::Solved(
                SolvedSurfaceGeometry::Plane(_)
            ))
        ));
        assert!(matches!(
            context.surfaces[1],
            crate::nurbs::proc_curve::SupportSlot::Surface(SurfaceGeometry::Solved(
                SolvedSurfaceGeometry::Nurbs(_)
            ))
        ));
        assert!(context.pcurves[0].is_none());
        assert!(context.pcurves[1].is_some());
        assert!(context.discontinuities.iter().all(Vec::is_empty));
    }
}

#[test]
fn intersection_selector_keeps_pcurve_for_cacheless_surface_support_in_both_forms() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut support = vec![0x0f];
        push_ident(&mut support, "helix_spl_line");
        put_int(&mut support, int_width, 0x04, 23_100);
        for value in [-0.5, 0.5, -2.0, 3.0, 0.0, std::f64::consts::TAU] {
            push_f64(&mut support, value);
        }
        push_position(&mut support, [1.0, 2.0, 3.0]);
        push_vector(&mut support, [2.0, 0.0, 0.0]);
        push_vector(&mut support, [0.0, 2.0, 0.0]);
        push_vector(&mut support, [0.0, 0.0, 4.0]);
        push_f64(&mut support, 0.25);
        push_vector(&mut support, [0.0, 0.0, 1.0]);
        for sentinel in ["null_surface", "null_surface", "nullbs", "nullbs"] {
            push_ident(&mut support, sentinel);
        }
        push_vector(&mut support, [5.0, 6.0, 7.0]);
        support.push(0x10);

        for inline in [false, true] {
            let form = if inline { "inline" } else { "reference" };
            let mut record = vec![0x0f];
            push_ident(&mut record, "int_int_cur");
            put_int(&mut record, int_width, 0x04, 22_507);
            put_int(&mut record, int_width, 0x15, 0);
            record.extend_from_slice(&curve_block(int_width));
            push_f64(&mut record, 1.0e-6);
            push_ident(&mut record, "spline");
            record.push(0x0b);
            if inline {
                record.extend_from_slice(&support);
            } else {
                record.extend_from_slice(&[0x0f]);
                push_ident(&mut record, "ref");
                put_int(&mut record, int_width, 0x04, 0);
                record.push(0x10);
            }
            record.extend_from_slice(&[0x0b; 4]);
            push_ident(&mut record, "null_surface");
            record.extend_from_slice(&pcurve_block(int_width));
            push_ident(&mut record, "nullbs");
            record.extend_from_slice(&[0x0b, 0x0b]);
            for _ in 0..4 {
                put_int(&mut record, int_width, 0x04, 0);
            }
            record.push(0x10);

            let mut active = support.clone();
            active.extend_from_slice(&record);
            let toks = lex_test_span(&record, int_width).expect("valid single-record byte fixture");
            let table = test_table(&active, int_width).expect("valid single-record byte fixture");
            let decoded = crate::nurbs::proc_curve::procedural_curve_resolving_refs(
                &asm_decode_ctx,
                &toks,
                &table,
            )
            .transpose()
            .expect("decode the procedural curve")
            .unwrap_or_else(|| panic!("cacheless support intersection at {int_width}: {form}"));
            let crate::nurbs::proc_curve::ProceduralCurveConstruction::Intersection(context, _) =
                &decoded.construction
            else {
                panic!("typed intersection context")
            };
            assert!(matches!(
                context.surfaces,
                [
                    crate::nurbs::proc_curve::SupportSlot::HelixLine(_),
                    crate::nurbs::proc_curve::SupportSlot::Absent
                ]
            ));
            assert!(context.pcurves[0].is_some());
            assert!(selects_pcurve(&asm_decode_ctx, &toks, 1, &table));
            assert!(!selects_pcurve(&asm_decode_ctx, &toks, 2, &table));
        }
    }
}

#[test]
fn cache_first_blend_curve_retains_nullable_supports_and_tail() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut record = vec![0x0f];
        push_ident(&mut record, "blend_int_cur");
        put_int(&mut record, int_width, 0x04, 22_507);
        put_int(&mut record, int_width, 0x15, 0);
        record.extend_from_slice(&curve_block(int_width));
        push_f64(&mut record, 1.0e-6);
        push_ident(&mut record, "spline");
        record.push(0x0b);
        record.push(0x0f);
        push_ident(&mut record, "ref");
        put_int(&mut record, int_width, 0x04, 0);
        record.push(0x10);
        record.extend_from_slice(&[0x0b; 4]);
        push_ident(&mut record, "null_surface");
        record.extend_from_slice(&pcurve_block(int_width));
        push_ident(&mut record, "nullbs");
        record.extend_from_slice(&[0x0b, 0x0b]);
        for _ in 0..3 {
            put_int(&mut record, int_width, 0x04, 0);
        }
        put_int(&mut record, int_width, 0x04, 7);
        record.push(0x0a);
        record.push(0x10);

        let decoded = decode_over_support(&asm_decode_ctx, "blend_support", &record, int_width)
            .unwrap_or_else(|| panic!("cache-first blend curve at width {int_width}"));
        let crate::nurbs::proc_curve::ProceduralCurveConstruction::SurfaceCurve(
            EmbeddedSurfaceCurve::Blend(
                crate::nurbs::proc_curve::EmbeddedSurfaceCurveLayout::CacheFirst { context, flags },
            ),
        ) = decoded.construction
        else {
            panic!("blend surface-curve family")
        };
        let (context, form) = context.into_intersection(
            crate::nurbs::proc_curve::nurbs_curve_parameter_domain(&decoded.curve).unwrap(),
        );
        assert_eq!(context.parameter_range, [0.0, 1.0]);
        assert!(matches!(
            context.surfaces[0],
            crate::nurbs::proc_curve::SupportSlot::Surface(SurfaceGeometry::Solved(
                SolvedSurfaceGeometry::Nurbs(_)
            ))
        ));
        assert!(matches!(
            context.surfaces[1],
            crate::nurbs::proc_curve::SupportSlot::Absent
                | crate::nurbs::proc_curve::SupportSlot::DeclaredOnly
        ));
        assert!(context.pcurves[0].is_some());
        assert!(context.pcurves[1].is_none());
        assert_eq!(form.extension, 7);
        assert!(flags);
    }
}

#[test]
fn cache_first_par_curve_selects_mirrored_support_slot() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    // `flag1 = F` mirrors the support onto the second serialized slot:
    // surface slot 1 and pcurve slot 1 are null, while slot 2 carries the
    // parametric support surface and its bs2 pcurve. `par_int_cur`
    // terminates on two booleans, so `flag2` is read after `flag1`.
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut record = vec![0x0f];
        push_ident(&mut record, "par_int_cur");
        put_int(&mut record, int_width, 0x04, 22_507);
        put_int(&mut record, int_width, 0x15, 0);
        record.extend_from_slice(&curve_block(int_width));
        push_f64(&mut record, 1.0e-6);
        // Surface slot 1: null; slot 2: reference into the support table.
        push_ident(&mut record, "null_surface");
        push_ident(&mut record, "spline");
        record.push(0x0b);
        record.push(0x0f);
        push_ident(&mut record, "ref");
        put_int(&mut record, int_width, 0x04, 0);
        record.push(0x10);
        record.extend_from_slice(&[0x0b; 4]);
        // Pcurve slot 1: null; slot 2: populated bs2 pcurve.
        push_ident(&mut record, "nullbs");
        record.extend_from_slice(&pcurve_block(int_width));
        record.extend_from_slice(&[0x0b, 0x0b]);
        for _ in 0..3 {
            put_int(&mut record, int_width, 0x04, 0);
        }
        put_int(&mut record, int_width, 0x04, 7);
        record.push(0x0b);
        record.push(0x0b);
        record.push(0x10);

        let decoded = decode_over_support(&asm_decode_ctx, "par_support", &record, int_width)
            .unwrap_or_else(|| panic!("cache-first par curve at width {int_width}"));
        let crate::nurbs::proc_curve::ProceduralCurveConstruction::SurfaceCurve(
            EmbeddedSurfaceCurve::Parametric(
                crate::nurbs::proc_curve::EmbeddedSurfaceCurveLayout::CacheFirst { context, flags },
            ),
        ) = decoded.construction
        else {
            panic!("parametric surface-curve family")
        };
        assert!(matches!(
            context.surfaces[0],
            crate::nurbs::proc_curve::SupportSlot::Absent
                | crate::nurbs::proc_curve::SupportSlot::DeclaredOnly
        ));
        assert!(matches!(
            context.surfaces[1],
            crate::nurbs::proc_curve::SupportSlot::Surface(SurfaceGeometry::Solved(
                SolvedSurfaceGeometry::Nurbs(_)
            ))
        ));
        assert!(context.pcurves[0].is_none());
        assert!(context.pcurves[1].is_some());
        assert_eq!(context.form.extension, 7);
        assert!(!flags.flag);
        assert_eq!(flags.second_flag, Some(false));
    }
}

#[test]
fn an_early_close_projection_takes_the_curve_after_its_subtype() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut record = curve_context_record("proj_int_cur", int_width);
        record.push(0x0a);
        record.extend_from_slice(&curve_block_with_endpoint(int_width, [2.0, 0.0, 0.0]));
        record.extend_from_slice(&[0x0b, 0x10]);
        assert_no_procedural_curve(&record, int_width);

        record.extend_from_slice(&curve_block_with_endpoint(int_width, [7.0, 0.0, 0.0]));
        push_f64(&mut record, 1.0e-6);
        let tokens = lex_test_span(&record, int_width).expect("a record");
        let curve = curve_cache(&tokens).expect("the solved curve");
        assert!((curve.control_points()[1].x - 70.0).abs() < f64::EPSILON);
        let layout = solved_curve_patch_layout(&record, int_width).expect("the solved curve");
        assert_eq!(layout.curve, curve);
        assert_eq!(layout.end(), record.len() - 9);
    }
}

/// The source curve of a projection is a reference, and its supports are blocks or
/// references. The source curve is not the solved curve.
#[test]
fn an_early_close_projection_does_not_take_a_curve_that_it_refers_to() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let reference = |index| {
            let mut bytes = vec![0x0f];
            push_ident(&mut bytes, "ref");
            put_int(&mut bytes, int_width, 0x04, index);
            bytes.push(0x10);
            bytes
        };
        let mut source = vec![0x0f];
        push_ident(&mut source, "exact_int_cur");
        source.extend_from_slice(&curve_block_with_endpoint(int_width, [2.0, 0.0, 0.0]));
        source.push(0x10);
        let mut referred = vec![0x0f];
        push_ident(&mut referred, "proj_int_cur");
        for _ in 0..2 {
            push_ident(&mut referred, "spline");
            referred.extend_from_slice(&reference(0));
        }
        for start in [curve_context_record("proj_int_cur", int_width), referred] {
            let mut projection = start;
            projection.push(0x0a);
            push_ident(&mut projection, "intcurve");
            projection.push(0x0b);
            projection.extend_from_slice(&reference(0));
            projection.extend_from_slice(&[0x0b, 0x10]);
            let table = test_table(&[&source[..], &projection].concat(), int_width)
                .expect("the subtype table");
            let curve_of = |record: &[u8]| {
                let tokens = lex_test_span(record, int_width).expect("a record");
                let curve = curve_cache_resolving_refs(&tokens, &table);
                let arena = cadmpeg_core::decode::DecodeArena::new();
                let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
                    &[],
                    &arena,
                    &cadmpeg_core::decode::DecodePolicy::default(),
                )
                .expect("test decode context");
                let decoded = crate::nurbs::proc_curve::procedural_curve_resolving_refs(
                    &ctx, &tokens, &table,
                )
                .transpose()
                .expect("no resource limit");
                assert_eq!(decoded.map(|decoded| decoded.curve), curve);
                curve
            };
            assert_eq!(curve_of(&projection), None);
            assert_eq!(curve_of(&reference(1)), None);

            projection.extend_from_slice(&curve_block_with_endpoint(int_width, [7.0, 0.0, 0.0]));
            push_f64(&mut projection, 1.0e-6);
            let curve = curve_of(&projection).expect("the solved curve");
            assert!((curve.control_points()[1].x - 70.0).abs() < f64::EPSILON);
            let layout =
                solved_curve_patch_layout(&projection, int_width).expect("the solved curve");
            assert_eq!(layout.curve, curve);
        }
    }
}

#[test]
fn projection_layout_walks_both_tail_forms_at_both_widths() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        for early_close in [false, true] {
            let mut bytes = curve_context_record("proj_int_cur", int_width);
            let context_flag = bytes.len();
            bytes.push(0x0a);
            bytes.extend_from_slice(&curve_block(int_width));
            let tail_flag = bytes.len();
            bytes.push(0x0b);
            if early_close {
                bytes.push(0x10);
            } else {
                push_f64(&mut bytes, -1.0);
                push_f64(&mut bytes, 1.0);
                bytes.extend_from_slice(&[0x07, 0x05]);
                bytes.extend_from_slice(b"surf1");
            }

            let payload = LexedPayload::new(&bytes, int_width);
            let (_, fields) = crate::nurbs::proc_curve::embedded_projection(payload.tokens())
                .unwrap_or_else(|| panic!("projection fields at width {int_width}"));
            assert_eq!(
                payload.offset(fields.discontinuity_flag),
                Some(context_flag)
            );
            assert_context_fields(&payload, fields.context);
            match fields.tail {
                ProjectionTailFields::EarlyClose { flag } => {
                    assert!(early_close);
                    assert_eq!(payload.offset(flag), Some(tail_flag));
                }
                ProjectionTailFields::Ranged { flag, role, .. } => {
                    assert!(!early_close);
                    assert_eq!(payload.offset(flag), Some(tail_flag));
                    let role = payload.offset(role).expect("the role") + 2..bytes.len();
                    assert_eq!(&bytes[role.clone()], b"surf1");
                    for word in [b"surf".as_slice(), b"surf12", b"wrong"] {
                        let mut malformed = bytes[..role.start - 1].to_vec();
                        malformed.push(u8::try_from(word.len()).expect("test value fits"));
                        malformed.extend_from_slice(word);
                        let record = crate::sab::Record {
                            index: 0,
                            name: "intcurve".into(),
                            tokens: Vec::new().into(),
                            offset: 0,
                            len: malformed.len(),
                        };
                        let edits =
                            crate::edit::AsmEditSet::from_framed(vec![record.clone()], int_width);
                        let definition =
                            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Projection(cadmpeg_ir::geometry::curve_payloads::ProjectionCurvePayload::try_new(cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(
                                    std::array::from_fn(|_| {
                                        cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide {
                                            surface: None,
                                            pcurve: None,
                                        }
                                    }),
                                    [-2.0, 3.0],
                                    [vec![0.25], vec![], vec![0.5, 0.75]],
                                )
                                .expect("valid projection support fixture"), true, cadmpeg_ir::ids::CurveId::mint("f3d:brep:entity#1")
                                    .unwrap(), cadmpeg_ir::geometry::surface_curves::ProjectionTail::Ranged {
                                    flag: false,
                                    parameter_range: [-1.0, 1.0],
                                    role: cadmpeg_ir::geometry::surface_curves::ProjectionRole::Surf1,
                                }, None).unwrap());
                        let before = malformed.clone();
                        assert!(matches!(
                            edits.patch_procedural_curve_definition(
                                &mut malformed,
                                &record,
                                &definition
                            ),
                            Err(cadmpeg_core::CodecError::Malformed(_))
                        ));
                        assert_eq!(malformed, before);
                    }
                }
            }
        }
    }
}

#[test]
fn silhouette_layout_walks_each_family_at_both_widths() {
    use cadmpeg_ir::geometry::surface_curves::SilhouetteKind;
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        for (name, kind) in [
            ("silh_int_cur", SilhouetteKind::Standard {}),
            ("para_silh_int_cur", SilhouetteKind::Parametric {}),
            (
                "taper_silh_int_cur",
                SilhouetteKind::Taper {
                    draft_factor: cadmpeg_ir::scalar::FiniteReal::new(0.5).unwrap(),
                },
            ),
        ] {
            let mut bytes = curve_context_record(name, int_width);
            bytes.extend_from_slice(&[0x0d, 0x06]);
            bytes.extend_from_slice(b"spline");
            bytes.extend_from_slice(&surface_block(int_width));
            bytes.push(0x14);
            let light = bytes.len();
            for value in [0.0f64, -1.0, 0.0] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            if matches!(kind, SilhouetteKind::Taper { .. }) {
                push_f64(&mut bytes, 0.5);
            }

            let payload = LexedPayload::new(&bytes, int_width);
            let (silhouette, fields) =
                crate::nurbs::proc_curve::embedded_silhouette(payload.tokens())
                    .unwrap_or_else(|| panic!("{name} fields at width {int_width}"));
            assert_eq!(silhouette.silhouette, kind);
            assert_eq!(payload.value_offset(fields.light_direction), Some(light));
            assert_eq!(fields.draft_factor.is_some(), name.starts_with("taper"));
        }
    }
}

#[test]
fn surface_offset_layout_walks_both_integer_widths() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let name = "off_surf_int_cur";
        let mut bytes = curve_context_record(name, int_width);
        let flag = bytes.len();
        bytes.push(0x0a);
        for value in [-1.0, 1.0, -2.0, 2.0] {
            push_f64(&mut bytes, value);
        }
        bytes.extend_from_slice(&curve_block(int_width));
        for value in [-3.0, 3.0, 0.5, 0.25, 1.5] {
            push_f64(&mut bytes, value);
        }

        let payload = LexedPayload::new(&bytes, int_width);
        let fields = crate::nurbs::proc_curve::surface_offset_fields(payload.tokens())
            .unwrap_or_else(|| panic!("surface-offset fields at width {int_width}"));
        assert_eq!(payload.offset(fields.discontinuity_flag), Some(flag));
        assert_context_fields(&payload, fields.context);
        let number = |position| number_at(payload.tokens(), position);
        assert_eq!(fields.base_u_range.map(number), [-1.0, 1.0]);
        assert_eq!(fields.base_v_range.map(number), [-2.0, 2.0]);
        assert_eq!(fields.base_range.map(number), [-3.0, 3.0]);
        assert_eq!(
            fields.scalars.map(number).collect::<Vec<_>>(),
            [0.5, 0.25, 1.5]
        );
    }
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
        // The edit moves the last discontinuity, stated on `-t` when the
        // cache is reversed once.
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

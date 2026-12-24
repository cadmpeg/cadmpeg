// SPDX-License-Identifier: Apache-2.0

use crate::kernel_header::RefWidth;
use crate::nurbs::core::curve_cache;
use crate::nurbs::core::decode_curve_cache;
use crate::nurbs::core::decode_surface_cache;
use crate::nurbs::core::final_curve_patch_layout;
use crate::nurbs::core::solved_curve_patch_layout;
use crate::nurbs::core::solved_surface_patch_layout;
use crate::nurbs::core::surface_cache;
use crate::nurbs::core::surface_patch_layout_at;
use crate::nurbs::pcurve::tests::assert_no_procedural_curve;
use crate::nurbs::pcurve::tests::curve_block;
use crate::nurbs::pcurve::tests::curve_block_with_endpoint;
use crate::nurbs::pcurve::tests::decode_curve_record;
use crate::nurbs::pcurve::tests::pcurve_block;
use crate::nurbs::pcurve::tests::push_f64;
use crate::nurbs::pcurve::tests::push_ident;
use crate::nurbs::pcurve::tests::push_string;
use crate::nurbs::pcurve::tests::push_vector;
use crate::nurbs::pcurve::tests::surface_block;
use crate::nurbs::pcurve::tests::surface_block_with_x_offset;
use crate::nurbs::proc_curve::procedural_curve_resolving_refs;
use crate::nurbs::toks::lex_test_span;
use crate::nurbs::toks::test_table;
use crate::test_support::carrier::put_int;

#[test]
fn curve_cache_decodes_in_both_integer_widths() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let block = curve_block(int_width);
        let curve = decode_curve_cache(&block)
            .unwrap_or_else(|| panic!("curve cache at width {int_width}"));
        assert_eq!(curve.degree(), 1);
        assert_eq!(curve.control_points().len(), 2);
        assert_eq!(curve.control_points()[1].x, 10.0); // cm→mm ×10
        assert_eq!(curve.knots().as_slice(), [0.0, 0.0, 1.0, 1.0]);
        assert!(solved_curve_patch_layout(&block, int_width).is_some());
        assert!(final_curve_patch_layout(&block, int_width).is_some());
        let other_width = match int_width {
            RefWidth::Four => RefWidth::Eight,
            RefWidth::Eight => RefWidth::Four,
        };
        assert!(solved_curve_patch_layout(&block, other_width).is_none());
        assert!(final_curve_patch_layout(&block, other_width).is_none());
    }
}

#[test]
fn generic_curve_and_pcurve_caches_withhold_multiple_candidates() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut curves = curve_block(int_width);
        curves.extend_from_slice(&curve_block(int_width));
        assert!(decode_curve_cache(&curves).is_none());

        let mut pcurves = pcurve_block(int_width);
        pcurves.extend_from_slice(&pcurve_block(int_width));
        assert!(super::decode_pcurve_cache(&pcurves).is_none());

        let block = pcurve_block(int_width);
        assert!(super::final_pcurve_patch_layout(&block, int_width).is_some());
        let other_width = match int_width {
            RefWidth::Four => RefWidth::Eight,
            RefWidth::Eight => RefWidth::Four,
        };
        assert!(super::final_pcurve_patch_layout(&block, other_width).is_none());

        let mut surfaces = b"comp_spl_sur".to_vec();
        surfaces.extend_from_slice(&surface_block(int_width));
        surfaces.extend_from_slice(&surface_block(int_width));
        assert!(decode_surface_cache(&surfaces).is_none());
    }
}

#[test]
fn wrapper_directrix_fields_reject_nested_curve_substitution() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut subset = vec![0x0f];
        push_ident(&mut subset, "subset_int_cur");
        subset.push(0x0f);
        push_ident(&mut subset, "support");
        subset.extend_from_slice(&curve_block(int_width));
        subset.push(0x10);
        push_f64(&mut subset, -1.0);
        push_f64(&mut subset, 2.0);
        subset.extend_from_slice(&curve_block(int_width));
        push_f64(&mut subset, 0.001);
        subset.push(0x10);
        let subset_tokens =
            lex_test_span(&subset, int_width).expect("valid single-record byte fixture");
        let subset_decoded = procedural_curve_resolving_refs(
            &asm_decode_ctx,
            &subset_tokens,
            &test_table(&subset, int_width).expect("valid single-record byte fixture"),
        )
        .transpose()
        .expect("decode the procedural curve")
        .unwrap_or_else(|| panic!("nested subset source at width {int_width}"));
        assert!(!matches!(
            subset_decoded.construction,
            crate::nurbs::proc_curve::ProceduralCurveConstruction::Subset(_)
        ));

        let mut offset = vec![0x0f];
        push_ident(&mut offset, "offset_int_cur");
        offset.push(0x0b);
        offset.push(0x0f);
        push_ident(&mut offset, "support");
        offset.extend_from_slice(&curve_block(int_width));
        offset.push(0x10);
        push_f64(&mut offset, -1.0);
        push_f64(&mut offset, 2.0);
        push_vector(&mut offset, [1.0, 2.0, 3.0]);
        push_string(&mut offset, "first");
        put_int(&mut offset, int_width, 0x04, 4);
        push_string(&mut offset, "second");
        put_int(&mut offset, int_width, 0x04, 5);
        offset.extend_from_slice(&curve_block(int_width));
        push_f64(&mut offset, 0.001);
        offset.push(0x10);
        let offset_tokens =
            lex_test_span(&offset, int_width).expect("valid single-record byte fixture");
        let offset_decoded = procedural_curve_resolving_refs(
            &asm_decode_ctx,
            &offset_tokens,
            &test_table(&offset, int_width).expect("valid single-record byte fixture"),
        )
        .transpose()
        .expect("decode the procedural curve")
        .unwrap_or_else(|| panic!("nested vector-offset source at width {int_width}"));
        assert!(!matches!(
            offset_decoded.construction,
            crate::nurbs::proc_curve::ProceduralCurveConstruction::VectorOffset(_)
        ));
    }
}

#[test]
fn pcurve_fit_tolerance_withholds_nested_only_cache() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "exp_par_cur");
        bytes.push(0x0f);
        push_ident(&mut bytes, "support");
        bytes.extend_from_slice(&pcurve_block(int_width));
        push_f64(&mut bytes, 0.9);
        bytes.push(0x10);
        bytes.push(0x10);

        let tokens = lex_test_span(&bytes, int_width).expect("valid single-record byte fixture");
        let scope = crate::nurbs::toks::subtype_span(&tokens, 0)
            .expect("the fixture opens one balanced scope");
        assert!(super::pcurve_fit_tolerance(scope).is_none());
    }
}

#[test]
fn patch_layout_roles_exclude_nested_construction_caches() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut surfaces = Vec::new();
        push_ident(&mut surfaces, "spline");
        surfaces.push(0x0f);
        push_ident(&mut surfaces, "auxiliary");
        surfaces.push(0x10);
        surfaces.push(0x0f);
        push_ident(&mut surfaces, "carrier");
        surfaces.extend_from_slice(&surface_block(int_width));
        let surface_end = surfaces.len();
        surfaces.push(0x0f);
        push_ident(&mut surfaces, "support");
        surfaces.extend_from_slice(&surface_block_with_x_offset(int_width, 9.0));
        surfaces.extend_from_slice(&[0x10, 0x10]);
        assert_eq!(
            solved_surface_patch_layout(&surfaces, int_width)
                .expect("owned surface layout")
                .end(),
            surface_end
        );
        assert!(surface_patch_layout_at(&surfaces, 1, int_width).is_none());
        let mut ambiguous_surfaces = surfaces.clone();
        ambiguous_surfaces.push(0x0f);
        push_ident(&mut ambiguous_surfaces, "competing");
        ambiguous_surfaces.extend_from_slice(&surface_block(int_width));
        ambiguous_surfaces.push(0x10);
        assert!(solved_surface_patch_layout(&ambiguous_surfaces, int_width).is_none());

        let mut curves = Vec::new();
        push_ident(&mut curves, "intcurve");
        curves.push(0x0f);
        push_ident(&mut curves, "auxiliary");
        curves.push(0x10);
        curves.push(0x0f);
        push_ident(&mut curves, "carrier");
        curves.extend_from_slice(&curve_block(int_width));
        let curve_end = curves.len();
        curves.push(0x0f);
        push_ident(&mut curves, "support");
        curves.extend_from_slice(&curve_block_with_endpoint(int_width, [9.0, 0.0, 0.0]));
        curves.extend_from_slice(&[0x10, 0x10]);
        assert_eq!(
            solved_curve_patch_layout(&curves, int_width)
                .expect("solved curve layout")
                .end(),
            curve_end
        );
        assert_eq!(
            final_curve_patch_layout(&curves, int_width)
                .expect("final owned curve layout")
                .end(),
            curve_end
        );

        let mut pcurves = Vec::new();
        push_ident(&mut pcurves, "pcurve");
        pcurves.push(0x0f);
        push_ident(&mut pcurves, "auxiliary");
        pcurves.push(0x10);
        pcurves.push(0x0f);
        push_ident(&mut pcurves, "carrier");
        pcurves.extend_from_slice(&pcurve_block(int_width));
        let pcurve_end = pcurves.len();
        pcurves.push(0x0f);
        push_ident(&mut pcurves, "support");
        pcurves.extend_from_slice(&pcurve_block(int_width));
        pcurves.extend_from_slice(&[0x10, 0x10]);
        assert_eq!(
            super::final_pcurve_patch_layout(&pcurves, int_width)
                .expect("final owned pcurve layout")
                .control_end(),
            pcurve_end
        );
    }
}

#[test]
fn surface_cache_decodes_in_both_integer_widths() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let block = surface_block(int_width);
        let surface = decode_surface_cache(&block)
            .unwrap_or_else(|| panic!("surface cache at width {int_width}"));
        assert_eq!((surface.u_degree(), surface.v_degree()), (1, 1));
        assert_eq!((surface.u_count(), surface.v_count()), (2, 2));
        assert!(solved_surface_patch_layout(&block, int_width).is_some());
        let other_width = match int_width {
            RefWidth::Four => RefWidth::Eight,
            RefWidth::Eight => RefWidth::Four,
        };
        assert!(solved_surface_patch_layout(&block, other_width).is_none());
    }
}

/// A patch layout needs a record whose scopes all close.
#[test]
fn patch_layouts_refuse_a_record_with_an_open_scope() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        for (name, block) in [
            ("carrier", curve_block(int_width)),
            ("exact_int_cur", curve_block(int_width)),
        ] {
            let mut bytes = vec![0x0f];
            push_ident(&mut bytes, name);
            bytes.extend_from_slice(&block);
            assert!(solved_curve_patch_layout(&bytes, int_width).is_none());
            bytes.push(0x10);
            assert!(solved_curve_patch_layout(&bytes, int_width).is_some());
            bytes.push(0x0f);
            push_ident(&mut bytes, "support");
            assert!(solved_curve_patch_layout(&bytes, int_width).is_some());
        }
    }
}

/// One framed `head` record that holds the construction scope `scope`.
fn framed_record(
    head: &str,
    scope: &[u8],
    int_width: RefWidth,
) -> (Vec<u8>, Vec<crate::sab::Record>) {
    let mut bytes = Vec::new();
    push_ident(&mut bytes, head);
    bytes.push(0x0b);
    bytes.extend_from_slice(scope);
    bytes.push(0x11);
    let records = crate::test_support::sab::frame(&bytes, 0, bytes.len(), int_width)
        .expect("one framed record");
    (bytes, records)
}

/// `docs/formats/asm.md` states that the leading block of a `comp_spl_sur` is
/// the face cache, and that the component surfaces after it do not replace it.
#[test]
fn an_edit_of_a_compound_face_writes_the_block_that_the_decoder_reads() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut scope = vec![0x0f];
        push_ident(&mut scope, "comp_spl_sur");
        scope.extend_from_slice(&surface_block_with_x_offset(int_width, 5.0));
        push_f64(&mut scope, 0.001);
        put_int(&mut scope, int_width, 0x04, 1);
        push_f64(&mut scope, 0.25);
        push_ident(&mut scope, "spline");
        let component = surface_block_with_x_offset(int_width, 7.0);
        scope.extend_from_slice(&component);
        scope.push(0x10);
        let (mut bytes, records) = framed_record("spline", &scope, int_width);
        let edits = crate::edit::AsmEditSet::from_framed(records.clone(), int_width);

        let moved = decode_surface_cache(&surface_block_with_x_offset(int_width, 6.0))
            .expect("the moved face");
        edits
            .patch_nurbs_surface(
                &mut bytes,
                &records[0],
                crate::edit::NurbsSurfaceEdit {
                    surface: &moved,
                    periodic: None,
                },
                None,
            )
            .expect("patch the face");
        edits
            .patch_procedural_surface_fit(&mut bytes, &records[0], 0.02)
            .expect("patch the fit");

        let tokens = crate::test_support::sab::frame(&bytes, 0, bytes.len(), int_width)
            .expect("the patched record")
            .remove(0)
            .tokens;
        assert_eq!(surface_cache(&tokens), Some(moved));
        let fit = tokens
            .iter()
            .position(|token| matches!(token, crate::sab::Token::Double(value) if *value == 0.002));
        let count = tokens
            .iter()
            .position(|token| matches!(token, crate::sab::Token::Double(value) if *value == 0.25));
        assert_eq!(fit.map(|fit| fit + 2), count);
        assert!(bytes
            .windows(component.len())
            .any(|window| window == component));
    }
}

/// `docs/formats/asm.md` states that `offset_int_cur`, `subset_int_cur` and
/// `comp_int_cur` store their source curves before the solved curve.
#[test]
fn an_edit_of_a_curve_that_wraps_its_source_writes_the_solved_block() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let source = curve_block_with_endpoint(int_width, [3.0, 0.0, 0.0]);
        let solved = curve_block_with_endpoint(int_width, [5.0, 0.0, 0.0]);
        let mut offset = vec![0x0f];
        push_ident(&mut offset, "offset_int_cur");
        offset.push(0x0b);
        offset.extend_from_slice(&source);
        push_f64(&mut offset, 0.0);
        push_f64(&mut offset, 1.0);
        push_vector(&mut offset, [2.0, 0.0, 0.0]);
        for (label, code) in [("source", 7), ("offset", 9)] {
            push_string(&mut offset, label);
            put_int(&mut offset, int_width, 0x04, code);
        }
        let mut subset = vec![0x0f];
        push_ident(&mut subset, "subset_int_cur");
        subset.extend_from_slice(&source);
        push_f64(&mut subset, 0.0);
        push_f64(&mut subset, 1.0);
        let mut compound = vec![0x0f];
        push_ident(&mut compound, "comp_int_cur");
        put_int(&mut compound, int_width, 0x04, 0);
        put_int(&mut compound, int_width, 0x04, 1);
        push_f64(&mut compound, 0.0);
        compound.push(0x0b);
        compound.extend_from_slice(&source);

        for mut scope in [offset, subset, compound] {
            scope.extend_from_slice(&solved);
            push_f64(&mut scope, 0.001);
            scope.push(0x10);
            let (mut bytes, records) = framed_record("intcurve", &scope, int_width);
            let edits = crate::edit::AsmEditSet::from_framed(records.clone(), int_width);

            let moved = decode_curve_cache(&curve_block_with_endpoint(int_width, [6.0, 0.0, 0.0]))
                .expect("the moved curve");
            edits
                .patch_nurbs_curve(
                    &mut bytes,
                    &records[0],
                    crate::edit::NurbsCurveEdit {
                        curve: &moved,
                        periodic: None,
                    },
                    crate::edit::CacheTarget::Solved,
                )
                .expect("patch the curve");

            let tokens = crate::test_support::sab::frame(&bytes, 0, bytes.len(), int_width)
                .expect("the patched record")
                .remove(0)
                .tokens;
            assert_eq!(curve_cache(&tokens), Some(moved));
            assert!(bytes.windows(source.len()).any(|window| window == source));
        }
    }
}

/// The surface-related prefix of a context-first intcurve (`asm.md` §6.3).
/// With `bare_interval`, the poles of the second parameter curve and the
/// interval after it also read as the two poles of a 3D curve.
fn surface_related_prefix(name: &str, int_width: RefWidth, bare_interval: bool) -> Vec<u8> {
    let mut scope = vec![0x0f];
    push_ident(&mut scope, name);
    for _ in 0..2 {
        push_ident(&mut scope, "spline");
        scope.extend_from_slice(&surface_block(int_width));
    }
    for _ in 0..2 {
        scope.extend_from_slice(&pcurve_block(int_width));
    }
    for bound in [-2.0, 3.0] {
        if !bare_interval {
            scope.push(0x0a);
        }
        push_f64(&mut scope, bound);
    }
    for _ in 0..3 {
        put_int(&mut scope, int_width, 0x04, 0);
    }
    scope
}

/// `docs/formats/asm.md` §6.3 stores the solved curve and its fit tolerance
/// after the supports, the parameter curves and the source curve of a
/// context-first construction.
#[test]
fn a_context_first_curve_reads_and_writes_the_block_after_its_source() {
    const FIT: f64 = 0.001;
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let source = curve_block_with_endpoint(int_width, [3.0, 0.0, 0.0]);
        let solved = curve_block_with_endpoint(int_width, [5.0, 0.0, 0.0]);
        for bare_interval in [false, true] {
            let prefix = |name| surface_related_prefix(name, int_width, bare_interval);
            let mut surface_offset = prefix("off_surf_int_cur");
            surface_offset.push(0x0a);
            for bound in [-1.0, 1.0, -2.0, 2.0] {
                push_f64(&mut surface_offset, bound);
            }
            surface_offset.extend_from_slice(&source);
            for value in [0.125, 3.0, 0.5, 0.25, 1.5] {
                push_f64(&mut surface_offset, value);
            }
            let mut projection = prefix("proj_int_cur");
            projection.push(0x0a);
            projection.extend_from_slice(&source);
            projection.push(0x0b);
            for bound in [-1.0, 1.0] {
                push_f64(&mut projection, bound);
            }
            push_string(&mut projection, "surf1");
            let mut two_sided = prefix("off_int_cur");
            two_sided.push(0x0a);
            for offset in [-0.2, 0.4] {
                push_f64(&mut two_sided, offset);
            }

            for before in [
                surface_offset,
                projection,
                two_sided,
                prefix("surf_int_cur"),
            ] {
                let record_with = |curve: &[u8], fit: f64| {
                    let mut scope = before.clone();
                    scope.extend_from_slice(curve);
                    push_f64(&mut scope, fit);
                    scope.push(0x10);
                    framed_record("intcurve", &scope, int_width)
                };
                let (mut bytes, records) = record_with(&solved, FIT);
                assert_eq!(curve_cache(&records[0].tokens), decode_curve_cache(&solved));

                let edits = crate::edit::AsmEditSet::from_framed(records.clone(), int_width);
                let moved_block = curve_block_with_endpoint(int_width, [6.0, 0.0, 0.0]);
                let moved = decode_curve_cache(&moved_block).expect("the moved curve");
                edits
                    .patch_nurbs_curve(
                        &mut bytes,
                        &records[0],
                        crate::edit::NurbsCurveEdit {
                            curve: &moved,
                            periodic: None,
                        },
                        crate::edit::CacheTarget::Solved,
                    )
                    .expect("patch the curve");
                edits
                    .patch_procedural_curve_fit(&mut bytes, &records[0], 0.02)
                    .expect("patch the fit");
                assert_eq!(bytes, record_with(&moved_block, 0.002).0);
            }
        }
    }
}

/// `docs/formats/asm.md` §6.3: a cache-first construction stores its solved
/// shape before its supports and source shapes, with or without the revision
/// and the form enum of the later layouts.
#[test]
fn a_cache_first_construction_reads_the_block_that_opens_it() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        for (revision, form) in [(None, false), (None, true), (Some(23_100), true)] {
            let scope_with = |name: &str, solved: &[u8], source: &[u8]| {
                let mut scope = vec![0x0f];
                push_ident(&mut scope, name);
                if let Some(revision) = revision {
                    put_int(&mut scope, int_width, 0x04, revision);
                }
                if form {
                    put_int(&mut scope, int_width, 0x15, 0);
                }
                scope.extend_from_slice(solved);
                push_f64(&mut scope, 0.001);
                push_ident(&mut scope, "spline");
                scope.extend_from_slice(source);
                scope.push(0x10);
                lex_test_span(&scope, int_width).expect("valid single-record byte fixture")
            };
            let curve = curve_block_with_endpoint(int_width, [5.0, 0.0, 0.0]);
            let source = curve_block_with_endpoint(int_width, [3.0, 0.0, 0.0]);
            for name in ["int_int_cur", "off_surf_int_cur", "unknown_int_cur"] {
                assert_eq!(
                    curve_cache(&scope_with(name, &curve, &source)),
                    decode_curve_cache(&curve)
                );
            }
            let surface = surface_block_with_x_offset(int_width, 5.0);
            let support = surface_block_with_x_offset(int_width, 9.0);
            for name in ["comp_spl_sur", "cl_loft_spl_sur", "unknown_spl_sur"] {
                assert_eq!(
                    surface_cache(&scope_with(name, &surface, &support)),
                    decode_surface_cache(&surface)
                );
            }
        }
    }
}

/// `docs/formats/asm.md` §5.2: a tolerant coedge stores its use curve in one
/// balanced subtype without a name, so the B-spline marker opens the scope.
#[test]
fn a_scope_without_a_name_reads_the_curve_that_opens_it() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let curve = curve_block_with_endpoint(int_width, [5.0, 0.0, 0.0]);
        let mut scope = vec![0x0f];
        scope.extend_from_slice(&curve);
        scope.push(0x10);
        let tokens = lex_test_span(&scope, int_width).expect("valid single-record byte fixture");
        assert_eq!(curve_cache(&tokens), decode_curve_cache(&curve));
        assert!(solved_curve_patch_layout(&scope, int_width).is_some());
    }
}

/// `docs/formats/asm.md` §6.3: only form zero of the cache-first context
/// stores a solved curve. The base curve of the construction is not one.
#[test]
fn a_cache_first_curve_without_a_solved_form_states_no_cache() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut scope = vec![0x0f];
        push_ident(&mut scope, "off_surf_int_cur");
        put_int(&mut scope, int_width, 0x04, 23_100);
        put_int(&mut scope, int_width, 0x15, 2);
        for bound in [0.0, 1.0] {
            scope.push(0x0a);
            push_f64(&mut scope, bound);
        }
        put_int(&mut scope, int_width, 0x15, 0);
        scope.extend_from_slice(&curve_block(int_width));
        scope.push(0x10);
        let tokens = lex_test_span(&scope, int_width).expect("valid single-record byte fixture");
        assert_eq!(curve_cache(&tokens), None);
    }
}

/// `docs/formats/asm.md` §6.6: the final surface block of a construction that
/// stores its supports first is the face surface, also in a nested scope.
#[test]
fn a_nested_construction_reads_the_surface_after_its_supports() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let solved = surface_block_with_x_offset(int_width, 5.0);
        let mut nested = vec![0x0f];
        push_ident(&mut nested, "off_spl_sur");
        push_ident(&mut nested, "spline");
        nested.extend_from_slice(&surface_block_with_x_offset(int_width, 9.0));
        push_f64(&mut nested, 0.25);
        nested.extend_from_slice(&solved);
        push_f64(&mut nested, 0.001);
        nested.push(0x10);
        let tokens = lex_test_span(&nested, int_width).expect("valid single-record byte fixture");
        let (surface, _) =
            crate::nurbs::core::solved_surface_block(&tokens).expect("the solved surface");
        assert_eq!(Some(surface), decode_surface_cache(&solved));
    }
}

/// A scope `name` that holds a nested `support` scope with `nested`, and then
/// `owned`.
fn scope_with_nested_support(name: &str, nested: &[u8], owned: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0x0f];
    push_ident(&mut bytes, name);
    bytes.push(0x0f);
    push_ident(&mut bytes, "support");
    bytes.extend_from_slice(nested);
    bytes.push(0x10);
    bytes.extend_from_slice(owned);
    bytes.push(0x10);
    bytes
}

#[test]
fn token_curve_cache_ignores_nested_support_scope() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let bytes = scope_with_nested_support(
            "exact_int_cur",
            &curve_block_with_endpoint(int_width, [2.0, 0.0, 0.0]),
            &curve_block_with_endpoint(int_width, [7.0, 0.0, 0.0]),
        );

        let tokens = lex_test_span(&bytes, int_width).expect("valid single-record byte fixture");
        let curve = curve_cache(&tokens)
            .unwrap_or_else(|| panic!("owned curve cache at width {int_width}"));

        assert!((curve.control_points()[1].x - 70.0).abs() < f64::EPSILON);
    }
}

#[test]
fn procedural_curve_cache_ignores_nested_support_scope() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let bytes = scope_with_nested_support(
            "spring_int_cur",
            &curve_block_with_endpoint(int_width, [2.0, 0.0, 0.0]),
            &curve_block_with_endpoint(int_width, [7.0, 0.0, 0.0]),
        );

        let decoded = decode_curve_record(&asm_decode_ctx, &bytes, int_width)
            .unwrap_or_else(|| panic!("procedural curve at width {int_width}"));

        assert!((decoded.curve.control_points()[1].x - 70.0).abs() < f64::EPSILON);
    }
}

#[test]
fn procedural_curve_with_only_nested_cache_is_withheld() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let bytes = scope_with_nested_support("spring_int_cur", &curve_block(int_width), &[]);

        assert_no_procedural_curve(&bytes, int_width);
    }
}

#[test]
fn token_surface_cache_ignores_later_nested_support_scope() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "off_spl_sur");
        bytes.extend_from_slice(&surface_block_with_x_offset(int_width, 5.0));
        bytes.push(0x0f);
        push_ident(&mut bytes, "support");
        bytes.extend_from_slice(&surface_block_with_x_offset(int_width, 9.0));
        bytes.push(0x10);
        bytes.push(0x10);

        let tokens = lex_test_span(&bytes, int_width).expect("valid single-record byte fixture");
        let surface = surface_cache(&tokens)
            .unwrap_or_else(|| panic!("owned surface cache at width {int_width}"));

        assert!((surface.poles()[0].x - 50.0).abs() < f64::EPSILON);
    }
}

/// `docs/formats/asm.md` states construction-cache ownership: "the outer
/// non-`ref` procedural subtype owns the record's solved curve or surface
/// cache". Two cache-bearing owned scopes name no single owner, so the record
/// states no cache and every route that reads one refuses. The record's own
/// stream is not a second answer.
#[test]
fn two_cache_bearing_owned_scopes_state_no_record_cache() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "exact_int_cur");
        bytes.extend_from_slice(&curve_block_with_endpoint(int_width, [2.0, 0.0, 0.0]));
        bytes.push(0x10);
        bytes.push(0x0f);
        push_ident(&mut bytes, "exact_int_cur");
        bytes.extend_from_slice(&curve_block_with_endpoint(int_width, [7.0, 0.0, 0.0]));
        bytes.push(0x10);

        let tokens = lex_test_span(&bytes, int_width).expect("valid single-record byte fixture");
        assert!(crate::nurbs::toks::cache_scope(&tokens).is_none());
        assert!(curve_cache(&tokens).is_none());
        assert_no_procedural_curve(&bytes, int_width);

        let mut surfaces = vec![0x0f];
        push_ident(&mut surfaces, "off_spl_sur");
        surfaces.extend_from_slice(&surface_block_with_x_offset(int_width, 5.0));
        surfaces.push(0x10);
        surfaces.push(0x0f);
        push_ident(&mut surfaces, "off_spl_sur");
        surfaces.extend_from_slice(&surface_block_with_x_offset(int_width, 9.0));
        surfaces.push(0x10);

        let surface_tokens =
            lex_test_span(&surfaces, int_width).expect("valid single-record byte fixture");
        assert!(crate::nurbs::toks::cache_scope(&surface_tokens).is_none());
        assert!(surface_cache(&surface_tokens).is_none());
    }
}

/// A record that owns a construction whose scopes bear no B-spline marker
/// states no cache: the blocks that remain belong to nested support, source,
/// guide or child fields, which the ownership sentence excludes.
#[test]
fn a_construction_with_no_cache_bearing_owned_scope_states_no_record_cache() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let bytes = scope_with_nested_support("spring_int_cur", &curve_block(int_width), &[]);

        let tokens = lex_test_span(&bytes, int_width).expect("valid single-record byte fixture");
        assert!(crate::nurbs::toks::cache_scope(&tokens).is_none());
        assert!(curve_cache(&tokens).is_none());
        assert!(surface_cache(&tokens).is_none());
    }
}

/// A record that owns no non-`ref` subtype states no construction, so no
/// construction's ownership rule applies to its blocks and its own stream is
/// the cache span.
#[test]
fn a_record_with_no_construction_carries_its_cache_in_its_own_stream() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let bytes = curve_block(int_width);
        let tokens = lex_test_span(&bytes, int_width).expect("valid single-record byte fixture");

        assert_eq!(crate::nurbs::toks::cache_scope(&tokens), Some(&tokens[..]));
        let curve = curve_cache(&tokens)
            .unwrap_or_else(|| panic!("record-stream curve cache at width {int_width}"));
        assert_eq!(curve.degree(), 1);
    }
}

/// The token-space owned-cache decoder reads the scope, not a raw stream.
/// `subtype_span` is its only source, so the balance the raw walk refuses is a
/// state the argument cannot hold and the decoder states no refusal for it.
#[test]
fn a_token_scope_decodes_the_curve_cache_it_owns_through_the_scope_type() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let bytes = scope_with_nested_support(
            "exact_int_cur",
            &curve_block_with_endpoint(int_width, [2.0, 0.0, 0.0]),
            &curve_block_with_endpoint(int_width, [7.0, 0.0, 0.0]),
        );

        let tokens = lex_test_span(&bytes, int_width).expect("valid single-record byte fixture");
        let scope = crate::nurbs::toks::subtype_span(&tokens, 0).expect("balanced scope");
        let curve = crate::nurbs::core::owned_curve_cache(scope)
            .unwrap_or_else(|| panic!("owned curve cache at width {int_width}"));

        assert!((curve.control_points()[1].x - 70.0).abs() < f64::EPSILON);
    }
}

/// The byte-space owned-cache decoder reads the scope, not a raw stream.
#[test]
fn a_byte_scope_decodes_the_curve_cache_it_owns_through_the_scope_type() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let bytes = scope_with_nested_support(
            "exact_int_cur",
            &curve_block_with_endpoint(int_width, [2.0, 0.0, 0.0]),
            &curve_block_with_endpoint(int_width, [7.0, 0.0, 0.0]),
        );

        let scope =
            crate::nurbs::subtypes::subtype_span(&bytes, 0, int_width).expect("balanced scope");
        let curve = crate::nurbs::core::decode_owned_curve_cache_at(scope, int_width)
            .unwrap_or_else(|| panic!("owned curve cache at width {int_width}"));

        assert!((curve.control_points()[1].x - 70.0).abs() < f64::EPSILON);
    }
}

/// The explicit-pcurve decoder reads an `exp_par_cur` scope, not a raw stream.
/// `subtype_span` and `payload_subtype_toks` are its only sources, so the
/// unbalanced stream the free walk refuses is a state the argument cannot hold.
#[test]
fn an_exp_par_cur_scope_decodes_its_own_bs2_field_through_the_scope_type() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = vec![0x0f];
        push_ident(&mut bytes, "exp_par_cur");
        bytes.extend_from_slice(&pcurve_block(int_width));
        bytes.push(0x10);

        let tokens = lex_test_span(&bytes, int_width).expect("valid single-record byte fixture");
        let scope = crate::nurbs::toks::subtype_span(&tokens, 0).expect("balanced scope");
        let pcurve = crate::nurbs::pcurve::explicit_pcurve_cache(scope)
            .unwrap_or_else(|| panic!("explicit pcurve cache at width {int_width}"));

        assert_eq!(pcurve.degree(), 1);
        assert_eq!(pcurve.knots().as_slice(), [0.0, 0.0, 1.0, 1.0]);
    }
}

/// Each subtype definition contributes one table entry in stream order, so an
/// index at or beyond the table's length names no definition the stream states
/// (`docs/formats/asm.md`). The decoder's decision at such an index: the
/// reference search refuses the stream there and does not go on to the
/// resolvable reference behind it.
#[test]
fn an_unresolvable_subtype_reference_refuses_the_search_behind_it() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut definition = vec![0x0f];
        push_ident(&mut definition, "exact_int_cur");
        definition.extend_from_slice(&curve_block(int_width));
        definition.push(0x10);

        let mut references = vec![0x0f];
        push_ident(&mut references, "ref");
        put_int(&mut references, int_width, 0x04, 99);
        references.push(0x10);
        references.push(0x0f);
        push_ident(&mut references, "ref");
        put_int(&mut references, int_width, 0x04, 0);
        references.push(0x10);

        let definition_tokens =
            lex_test_span(&definition, int_width).expect("valid single-record byte fixture");
        let reference_tokens =
            lex_test_span(&references, int_width).expect("valid single-record byte fixture");
        let records = [
            crate::sab::Record {
                index: 0,
                name: String::new(),
                tokens: definition_tokens,
                offset: 0,
                len: 0,
            },
            crate::sab::Record {
                index: 1,
                name: String::new(),
                tokens: reference_tokens.clone(),
                offset: 0,
                len: 0,
            },
        ];
        let table = crate::nurbs::toks::SubtypeTable::from_records(&records);

        // Entry zero is the cache-bearing definition, and the record states
        // `{ref 99}` before `{ref 0}`.
        assert!(table.span(0).is_some());
        assert!(table.span(99).is_none());
        assert!(
            crate::nurbs::core::curve_cache_resolving_refs(&reference_tokens, &table,).is_none(),
            "the unresolvable reference at width {int_width} must refuse the search"
        );
    }
}

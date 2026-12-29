// SPDX-License-Identifier: Apache-2.0

use crate::kernel_header::RefWidth;
use crate::nurbs::core::curve_cache;
use crate::nurbs::core::surface_cache;
use crate::nurbs::pcurve::tests::block_curve;
use crate::nurbs::pcurve::tests::block_surface;
use crate::nurbs::pcurve::tests::curve_block;
use crate::nurbs::pcurve::tests::curve_block_with_endpoint;
use crate::nurbs::pcurve::tests::pcurve_block;
use crate::nurbs::pcurve::tests::push_f64;
use crate::nurbs::pcurve::tests::push_ident;
use crate::nurbs::pcurve::tests::push_string;
use crate::nurbs::pcurve::tests::push_vector;
use crate::nurbs::pcurve::tests::surface_block;
use crate::nurbs::pcurve::tests::surface_block_with_x_offset;
use crate::nurbs::pcurve::{explicit_pcurve_cache, pcurve_fit_tolerance};
use crate::nurbs::toks::{lex_test_span, subtype_span};
use crate::test_support::carrier::put_int;
use crate::test_support::sab::tokens;

#[test]
fn a_pcurve_layout_reads_at_the_stream_width_only() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let block = pcurve_block(int_width);
        assert!(super::final_pcurve_patch_layout(&block, int_width).is_some());
        let other_width = match int_width {
            RefWidth::Four => RefWidth::Eight,
            RefWidth::Eight => RefWidth::Four,
        };
        assert!(super::final_pcurve_patch_layout(&block, other_width).is_none());
    }
}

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

        let moved = block_surface(&surface_block_with_x_offset(int_width, 6.0), int_width);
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
            .patch_procedural_fit(
                &mut bytes,
                &records[0],
                crate::edit::ProceduralCacheKind::Surface,
                0.02,
            )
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

            let moved = block_curve(
                &curve_block_with_endpoint(int_width, [6.0, 0.0, 0.0]),
                int_width,
            );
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
                assert_eq!(
                    curve_cache(&records[0].tokens),
                    Some(block_curve(&solved, int_width))
                );

                let edits = crate::edit::AsmEditSet::from_framed(records.clone(), int_width);
                let moved_block = curve_block_with_endpoint(int_width, [6.0, 0.0, 0.0]);
                let moved = block_curve(&moved_block, int_width);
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
                    .patch_procedural_fit(
                        &mut bytes,
                        &records[0],
                        crate::edit::ProceduralCacheKind::Curve,
                        0.02,
                    )
                    .expect("patch the fit");
                assert_eq!(bytes, record_with(&moved_block, 0.002).0);
            }
        }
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

        assert!(table.span(0).is_some());
        assert!(table.span(99).is_none());
        assert!(
            crate::nurbs::core::curve_cache_resolving_refs(&reference_tokens, &table,).is_none(),
            "the unresolvable reference at width {int_width} must refuse the search"
        );
    }
}

#[test]
fn an_explicit_pcurve_reads_more_than_a_thousand_knots() {
    let knots = (0..1_001).map(|knot| format!("{knot}. L1"));
    let poles = (0..1_001).map(|pole| format!("{pole}. 0."));
    let fields: Vec<String> = knots.chain(poles).collect();
    let scope = tokens(&format!(
        "{{ exp_par_cur nubs L1 E0 L1001 {} 0.5 }}",
        fields.join(" ")
    ));
    let scope = subtype_span(&scope, 0).expect("a closed scope");
    let pcurve = explicit_pcurve_cache(scope).expect("a long pcurve");
    assert_eq!(pcurve.control_points().len(), 1_001);
    assert_eq!(pcurve_fit_tolerance(scope), Some(0.5));
}

#[test]
fn the_fit_tolerance_belongs_to_the_explicit_pcurve() {
    let line = "nubs L1 E0 L2 0. L1 1. L1 0. 0. 1. 1.";
    let scope = tokens(&format!("{{ exp_par_cur {line} 0.25 {line} 0.5 }}"));
    let scope = subtype_span(&scope, 0).expect("a closed scope");
    assert!(explicit_pcurve_cache(scope).is_some());
    assert_eq!(pcurve_fit_tolerance(scope), Some(0.25));
}

/// `docs/formats/asm.md` stores closure as open (0), closed (1), or periodic (2).
/// The reader keeps only periodic, so an edit that passes that flag must leave
/// a stored closed curve closed, clear a periodic curve that is no longer
/// periodic, and write 2 when the edit is periodic.
#[test]
fn a_non_periodic_edit_keeps_a_closed_curve_and_clears_only_periodic() {
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        for (stored, periodic, written) in [(1_i64, false, 1_i64), (2, false, 0), (0, true, 2)] {
            let source = curve_block_with_endpoint(int_width, [3.0, 0.0, 0.0]);
            let mut solved = curve_block_with_endpoint(int_width, [1.0, 0.0, 0.0]);
            // `nubs` is 6 bytes, then the degree tag, its payload, and the closure tag.
            let closure_at = 8 + int_width.bytes();
            let width = int_width.bytes();
            solved[closure_at..closure_at + width].copy_from_slice(&stored.to_le_bytes()[..width]);
            let mut scope = vec![0x0f];
            push_ident(&mut scope, "subset_int_cur");
            scope.extend_from_slice(&source);
            push_f64(&mut scope, 0.0);
            push_f64(&mut scope, 1.0);
            scope.extend_from_slice(&solved);
            push_f64(&mut scope, 0.001);
            scope.push(0x10);
            let (mut bytes, records) = framed_record("intcurve", &scope, int_width);
            let curve = block_curve(&solved, int_width);
            let block_at = bytes
                .windows(solved.len())
                .rposition(|window| window == solved)
                .expect("solved block");
            crate::edit::AsmEditSet::from_framed(records.clone(), int_width)
                .patch_nurbs_curve(
                    &mut bytes,
                    &records[0],
                    crate::edit::NurbsCurveEdit {
                        curve: &curve,
                        periodic: Some(periodic),
                    },
                    crate::edit::CacheTarget::Solved,
                )
                .expect("patch the curve");
            let payload = &bytes[block_at + closure_at..block_at + closure_at + width];
            assert_eq!(
                payload,
                &written.to_le_bytes()[..width],
                "stored {stored} with periodic {periodic} at width {int_width}"
            );
        }
    }
}

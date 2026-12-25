// SPDX-License-Identifier: Apache-2.0

use super::{final_pcurve_patch_layout, pcurve_fit_tolerance};
use crate::kernel_header::RefWidth;
use crate::nurbs::reader::NUBS_MARKER;
use crate::test_support::carrier::put_int;

/// The tokens of a fixture record.
fn tokens(bytes: &[u8], int_width: RefWidth) -> crate::sab::TokenSlice {
    crate::nurbs::toks::lex_test_span(bytes, int_width).expect("valid record fixture")
}

/// The curve of a bare block.
fn block_curve(block: &[u8], int_width: RefWidth) -> cadmpeg_ir::geometry::nurbs::NurbsCurve {
    crate::nurbs::core::curve_cache(&tokens(block, int_width)).expect("a curve block")
}

/// The surface of a bare block.
fn block_surface(block: &[u8], int_width: RefWidth) -> cadmpeg_ir::geometry::nurbs::NurbsSurface {
    crate::nurbs::core::surface_cache(&tokens(block, int_width)).expect("a surface block")
}

/// The number that the token at `position` stores, or the first number of a
/// vector or position.
fn number_at(tokens: &[crate::sab::Token], position: usize) -> f64 {
    use crate::sab::Token;
    match &tokens[position] {
        Token::Double(value) => *value,
        Token::Vector3([first, ..]) | Token::Position([first, ..]) => *first,
        token => panic!("{token:?} stores no number"),
    }
}

/// The little-endian `f64` at `offset` of a record.
fn f64_at(bytes: &[u8], offset: usize) -> f64 {
    f64::from_le_bytes(bytes[offset..offset + 8].try_into().expect("f64 payload"))
}

fn push_f64(out: &mut Vec<u8>, value: f64) {
    out.push(0x06);
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_ident(out: &mut Vec<u8>, value: &str) {
    out.extend_from_slice(&[0x0d, u8::try_from(value.len()).expect("test value fits")]);
    out.extend_from_slice(value.as_bytes());
}

fn push_string(out: &mut Vec<u8>, value: &str) {
    out.extend_from_slice(&[0x07, u8::try_from(value.len()).expect("test value fits")]);
    out.extend_from_slice(value.as_bytes());
}

fn push_position(out: &mut Vec<u8>, values: [f64; 3]) {
    out.push(0x13);
    for value in values {
        out.extend_from_slice(&value.to_le_bytes());
    }
}

fn push_vector(out: &mut Vec<u8>, values: [f64; 3]) {
    out.push(0x14);
    for value in values {
        out.extend_from_slice(&value.to_le_bytes());
    }
}

/// A degree-1 two-pole 3D `nubs` curve block over `[0, 1]`.
fn curve_block_with_endpoint(int_width: RefWidth, endpoint: [f64; 3]) -> Vec<u8> {
    let mut b = NUBS_MARKER.to_vec();
    put_int(&mut b, int_width, 0x04, 1); // degree
    put_int(&mut b, int_width, 0x15, 0); // open closure
    put_int(&mut b, int_width, 0x04, 2); // unique knot count
    push_f64(&mut b, 0.0);
    put_int(&mut b, int_width, 0x04, 1);
    push_f64(&mut b, 1.0);
    put_int(&mut b, int_width, 0x04, 1);
    for component in [0.0, 0.0, 0.0, endpoint[0], endpoint[1], endpoint[2]] {
        push_f64(&mut b, component);
    }
    b
}

fn curve_block(int_width: RefWidth) -> Vec<u8> {
    curve_block_with_endpoint(int_width, [1.0, 2.0, 3.0])
}

/// A degree-1 2×2-pole `nubs` surface block over `[0, 1]²`.
fn surface_block_with_x_offset(int_width: RefWidth, x_offset: f64) -> Vec<u8> {
    let mut b = NUBS_MARKER.to_vec();
    put_int(&mut b, int_width, 0x04, 1); // u degree
    put_int(&mut b, int_width, 0x04, 1); // v degree
    for _ in 0..4 {
        put_int(&mut b, int_width, 0x15, 0); // periodic/singularity enums
    }
    put_int(&mut b, int_width, 0x04, 2); // unique u knots
    put_int(&mut b, int_width, 0x04, 2); // unique v knots
    for _ in 0..2 {
        push_f64(&mut b, 0.0);
        put_int(&mut b, int_width, 0x04, 1);
        push_f64(&mut b, 1.0);
        put_int(&mut b, int_width, 0x04, 1);
    }
    for pole in 0..4 {
        push_f64(&mut b, x_offset + f64::from(pole));
        push_f64(&mut b, 0.0);
        push_f64(&mut b, 0.0);
    }
    b
}

fn surface_block(int_width: RefWidth) -> Vec<u8> {
    surface_block_with_x_offset(int_width, 0.0)
}

fn pcurve_block(int_width: RefWidth) -> Vec<u8> {
    let mut b = NUBS_MARKER.to_vec();
    put_int(&mut b, int_width, 0x04, 1);
    put_int(&mut b, int_width, 0x15, 0);
    put_int(&mut b, int_width, 0x04, 2);
    for knot in [0.0, 1.0] {
        push_f64(&mut b, knot);
        put_int(&mut b, int_width, 0x04, 1);
    }
    for component in [0.0, 0.0, 1.0, 1.0] {
        push_f64(&mut b, component);
    }
    b
}

/// A revision-gated exact curve with one plane support and one paired BS2
/// pcurve in the shared cache-first context.
fn exact_cache_first_curve(int_width: RefWidth) -> Vec<u8> {
    let mut bytes = vec![0x0f];
    push_ident(&mut bytes, "exact_int_cur");
    put_int(&mut bytes, int_width, 0x04, 23_100);
    put_int(&mut bytes, int_width, 0x15, 0);
    bytes.extend_from_slice(&curve_block(int_width));
    push_f64(&mut bytes, 0.0);

    // Slot 1 is an inline plane support with one paired UV curve.
    push_ident(&mut bytes, "plane");
    push_position(&mut bytes, [0.0, 0.0, 0.0]);
    push_vector(&mut bytes, [0.0, 0.0, 1.0]);
    push_vector(&mut bytes, [1.0, 0.0, 0.0]);
    bytes.extend_from_slice(&[0x0b; 5]);
    push_ident(&mut bytes, "null_surface");

    // Slot 1 has one paired UV curve; slot 2 has pcurve absence.
    bytes.extend_from_slice(&pcurve_block(int_width));
    push_ident(&mut bytes, "nullbs");
    bytes.extend_from_slice(&[0x0b; 2]);
    for _ in 0..3 {
        put_int(&mut bytes, int_width, 0x04, 0);
    }
    put_int(&mut bytes, int_width, 0x04, 0);

    // Exact-curve fields after the shared cache-first context.
    bytes.push(0x0a);
    push_f64(&mut bytes, 1.0);
    bytes.push(0x0a);
    push_f64(&mut bytes, 0.0);
    put_int(&mut bytes, int_width, 0x15, 0);
    put_int(&mut bytes, int_width, 0x15, 0);
    bytes.push(0x10);
    bytes
}

/// Decodes the procedural curve record `bytes` against its own subtype table.
#[track_caller]
fn decode_curve_record(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    int_width: RefWidth,
) -> Option<crate::nurbs::proc_curve::DecodedProceduralCurve> {
    let tokens = crate::nurbs::toks::lex_test_span(bytes, int_width)
        .expect("valid single-record byte fixture");
    crate::nurbs::proc_curve::procedural_curve_resolving_refs(
        ctx,
        &tokens,
        &crate::nurbs::toks::test_table(bytes, int_width)
            .expect("valid single-record byte fixture"),
    )
    .transpose()
    .expect("decode the procedural curve")
}

/// Asserts that the record `bytes` decodes to no procedural curve.
#[track_caller]
fn assert_no_procedural_curve(bytes: &[u8], int_width: RefWidth) {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    assert!(decode_curve_record(&asm_decode_ctx, bytes, int_width).is_none());
}

/// Decodes the procedural surface record `bytes` against its own subtype table.
#[track_caller]
fn decode_surface_record(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    bytes: &[u8],
    int_width: RefWidth,
) -> Option<crate::nurbs::proc_surface::DecodedProceduralSurface> {
    let tokens = crate::nurbs::toks::lex_test_span(bytes, int_width)
        .expect("valid single-record byte fixture");
    crate::nurbs::proc_surface::procedural_surface_resolving_refs(
        ctx,
        &tokens,
        &crate::nurbs::toks::test_table(bytes, int_width)
            .expect("valid single-record byte fixture"),
    )
    .transpose()
    .expect("decode the procedural surface")
}

/// Asserts that the record `bytes` decodes to no procedural surface.
#[track_caller]
fn assert_no_procedural_surface(bytes: &[u8], int_width: RefWidth) {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    assert!(decode_surface_record(&asm_decode_ctx, bytes, int_width).is_none());
}

/// Whether `selector` gives a pcurve with its chart.
#[track_caller]
fn selects_pcurve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    toks: &[crate::sab::Token],
    selector: i64,
    table: &crate::nurbs::toks::SubtypeTable,
) -> bool {
    crate::nurbs::proc_curve::pcurve_for_selector_with_chart(ctx, toks, selector, table)
        .transpose()
        .expect("decode the selected pcurve with its chart")
        .is_some()
}

#[test]
fn intcurve_selector_uses_the_serialized_direct_slot() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = curve_block(int_width);
        bytes.extend_from_slice(&pcurve_block(int_width));
        let toks = crate::nurbs::toks::lex_test_span(&bytes, int_width)
            .expect("valid single-record byte fixture");
        let table = crate::nurbs::toks::test_table(&bytes, int_width)
            .expect("valid single-record byte fixture");

        assert!(selects_pcurve(&asm_decode_ctx, &toks, 2, &table));
        assert!(selects_pcurve(&asm_decode_ctx, &toks, -2, &table));
        assert!(!selects_pcurve(&asm_decode_ctx, &toks, 1, &table));
    }
}

#[test]
fn exact_curve_selector_uses_its_cache_first_support_slot() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let bytes = exact_cache_first_curve(int_width);

        let toks = crate::nurbs::toks::lex_test_span(&bytes, int_width)
            .expect("valid single-record byte fixture");
        let table = crate::nurbs::toks::test_table(&bytes, int_width)
            .expect("valid single-record byte fixture");
        let decoded = crate::nurbs::proc_curve::procedural_curve_resolving_refs(
            &asm_decode_ctx,
            &toks,
            &table,
        )
        .transpose()
        .expect("decode the procedural curve")
        .unwrap_or_else(|| panic!("exact curve at width {int_width}"));
        assert!(matches!(
            decoded.construction,
            crate::nurbs::proc_curve::ProceduralCurveConstruction::Exact
        ));
        let (pcurve, _) = crate::nurbs::proc_curve::pcurve_for_selector_with_chart(
            &asm_decode_ctx,
            &toks,
            1,
            &table,
        )
        .transpose()
        .expect("decode the selected pcurve with its chart")
        .unwrap_or_else(|| panic!("exact curve pcurve at width {int_width}"));
        // A `forward_v` plane stores native lengths along `u_dir` and
        // `normal × u_dir`.
        assert_eq!(
            pcurve.control_points()[1],
            cadmpeg_ir::math::Point2::new(10.0, 10.0)
        );
        assert!(selects_pcurve(&asm_decode_ctx, &toks, -1, &table));
        assert!(!selects_pcurve(&asm_decode_ctx, &toks, 2, &table));
    }
}

#[test]
fn exact_curve_selector_follows_subtype_reference() {
    let asm_decode_arena = cadmpeg_core::decode::DecodeArena::new();
    let (asm_decode_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &asm_decode_arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    for int_width in [RefWidth::Four, RefWidth::Eight] {
        let active = exact_cache_first_curve(int_width);
        for named in [false, true] {
            let mut wrapper = vec![0x0f];
            if named {
                push_ident(&mut wrapper, "ref");
            }
            put_int(&mut wrapper, int_width, 0x04, 0);
            wrapper.push(0x10);
            let toks = crate::nurbs::toks::lex_test_span(&wrapper, int_width)
                .expect("valid single-record byte fixture");
            let table = crate::nurbs::toks::test_table(&active, int_width)
                .expect("valid single-record byte fixture");
            assert!(selects_pcurve(&asm_decode_ctx, &toks, -1, &table));
            assert!(!selects_pcurve(&asm_decode_ctx, &toks, 2, &table));
        }
    }
}

fn rolling_ball_side(int_width: RefWidth, label: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_string(
        &mut bytes,
        if label == "left" {
            "blend_support_surface"
        } else {
            "blend_support_curve"
        },
    );
    push_ident(&mut bytes, "null_surface");
    bytes.extend_from_slice(&curve_block(int_width));
    bytes.extend_from_slice(&[0x0b, 0x0b]);
    bytes.extend_from_slice(&pcurve_block(int_width));
    push_position(&mut bytes, [7.0, 8.0, 9.0]);
    push_ident(&mut bytes, "nullbs");
    put_int(&mut bytes, int_width, 0x04, 0);
    push_ident(&mut bytes, "nullbs");
    bytes
}

fn variable_blend_side(int_width: RefWidth, name: &str, extension: Option<i64>) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_string(&mut bytes, name);
    push_ident(&mut bytes, "null_surface");
    push_ident(&mut bytes, "null_curve");
    bytes.extend_from_slice(&pcurve_block(int_width));
    push_position(&mut bytes, [1.0, 2.0, 3.0]);
    push_ident(&mut bytes, "nullbs");
    if let Some(extension) = extension {
        put_int(&mut bytes, int_width, 0x04, extension);
        push_ident(&mut bytes, "nullbs");
    }
    bytes
}

mod blend_laws;
mod cache_selection;
mod procedural_curves;
mod procedural_surfaces;
mod side_charts;

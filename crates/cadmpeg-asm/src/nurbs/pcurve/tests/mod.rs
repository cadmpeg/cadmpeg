// SPDX-License-Identifier: Apache-2.0

use super::final_pcurve_patch_layout;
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

mod cache_selection;
mod procedural_curves;
mod procedural_surfaces;
mod side_charts;

// SPDX-License-Identifier: Apache-2.0

use crate::kernel_header::RefWidth;
use crate::nurbs::reader::NUBS_MARKER;
use crate::test_support::carrier::put_int;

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

mod cache_selection;
mod procedural_curves;
mod procedural_surfaces;
mod side_charts;

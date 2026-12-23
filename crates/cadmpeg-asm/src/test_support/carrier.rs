// SPDX-License-Identifier: Apache-2.0
//! Byte writers of synthetic binary ASM records.

#![allow(clippy::expect_used)]

use crate::kernel_header::RefWidth;

/// Tag byte of an integer token.
pub const INT: u8 = 0x04;

/// Tag byte of a record reference token.
pub const REF: u8 = 0x0c;

/// One tagged integer at the stream's reference width.
pub fn put_int(out: &mut Vec<u8>, width: RefWidth, tag: u8, value: i64) {
    out.push(tag);
    match width {
        RefWidth::Four => out.extend_from_slice(
            &i32::try_from(value)
                .expect("fixture value fits i32")
                .to_le_bytes(),
        ),
        RefWidth::Eight => out.extend_from_slice(&value.to_le_bytes()),
    }
}

/// One tagged double.
pub fn put_double(out: &mut Vec<u8>, value: f64) {
    out.push(0x06);
    out.extend_from_slice(&value.to_le_bytes());
}

/// One tagged vector or position.
pub fn put_triple(out: &mut Vec<u8>, tag: u8, values: [f64; 3]) {
    out.push(tag);
    for value in values {
        out.extend_from_slice(&value.to_le_bytes());
    }
}

/// A record name chain: each `-`-separated part before the last is a
/// sub-identifier.
pub fn put_name(out: &mut Vec<u8>, name: &str) {
    let parts: Vec<&str> = name.split('-').collect();
    for (index, part) in parts.iter().enumerate() {
        out.push(if index + 1 == parts.len() { 0x0d } else { 0x0e });
        out.push(u8::try_from(part.len()).expect("fixture name fits a byte"));
        out.extend_from_slice(part.as_bytes());
    }
}

/// A record whose payload is references and integers: `(tag, value)` pairs.
pub fn put_plain(out: &mut Vec<u8>, width: RefWidth, name: &str, fields: &[(u8, i64)]) {
    put_fields(out, width, name, fields);
    out.push(0x11);
}

/// The name and fields of a record, before its terminator.
pub fn put_fields(out: &mut Vec<u8>, width: RefWidth, name: &str, fields: &[(u8, i64)]) {
    put_name(out, name);
    for &(tag, value) in fields {
        put_int(out, width, tag, value);
    }
}

/// The binary file header of an ASM carrier.
pub fn put_header(out: &mut Vec<u8>, width: RefWidth) {
    let (magic, len): (&[u8], usize) = match width {
        RefWidth::Four => (b"ASM BinaryFile4", 31),
        RefWidth::Eight => (b"ASM BinaryFile8", 47),
    };
    out.extend_from_slice(magic);
    out.extend_from_slice(&23_200_u32.to_le_bytes());
    out.resize(len, 0);
    for _ in 0..3 {
        out.extend_from_slice(&[0x07, 0]);
    }
    for _ in 0..3 {
        put_double(out, 1.0);
    }
}

/// A `delta_state` record with one board of `(old, new)` changes.
pub fn put_state(
    out: &mut Vec<u8>,
    width: RefWidth,
    ids: (i64, i64, i64, i64),
    changes: &[(i64, i64)],
) {
    let (id, previous, next, node) = ids;
    put_name(out, "delta_state");
    for value in [id, 1, 0] {
        put_int(out, width, INT, value);
    }
    for value in [previous, next, node, -1, -1] {
        put_int(out, width, REF, value);
    }
    out.push(0x0b);
    put_int(out, width, INT, 1);
    put_int(out, width, REF, node);
    put_int(out, width, INT, 1);
    for &(old, new) in changes {
        put_int(out, width, INT, 1);
        put_int(out, width, REF, old);
        put_int(out, width, REF, new);
    }
    put_int(out, width, INT, 0);
    put_int(out, width, INT, 0);
    out.push(0x11);
}

/// The records of a sphere solid below a body, from slot `body + 1` on:
/// lump, shell, face, sphere surface. `body` is the slot of the body record,
/// which states `attribute`, `key` and `refer`.
pub fn put_sphere_solid(
    out: &mut Vec<u8>,
    width: RefWidth,
    body: i64,
    [attribute, key, refer]: [i64; 3],
    center: [f64; 3],
) {
    let (lump, shell, face, surface) = (body + 1, body + 2, body + 3, body + 4);
    put_plain(
        out,
        width,
        "body",
        &[
            (REF, attribute),
            (INT, key),
            (REF, refer),
            (REF, lump),
            (REF, -1),
            (REF, -1),
        ],
    );
    put_plain(
        out,
        width,
        "lump",
        &[
            (REF, -1),
            (INT, -1),
            (REF, -1),
            (REF, -1),
            (REF, shell),
            (REF, body),
        ],
    );
    put_plain(
        out,
        width,
        "shell",
        &[
            (REF, -1),
            (INT, -1),
            (REF, -1),
            (REF, -1),
            (REF, -1),
            (REF, face),
            (REF, -1),
            (REF, lump),
        ],
    );
    put_fields(
        out,
        width,
        "face",
        &[
            (REF, -1),
            (INT, -1),
            (REF, -1),
            (REF, -1),
            (REF, -1),
            (REF, shell),
            (REF, -1),
            (REF, surface),
        ],
    );
    out.extend_from_slice(&[0x0b, 0x0b, 0x11]);
    put_surface(out, width, center);
}

/// A sphere surface of radius 2.5 at `center`.
pub fn put_surface(out: &mut Vec<u8>, width: RefWidth, center: [f64; 3]) {
    put_name(out, "sphere-surface");
    put_int(out, width, REF, -1);
    put_int(out, width, INT, -1);
    put_int(out, width, REF, -1);
    out.push(0x13);
    for value in center {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.push(0x06);
    out.extend_from_slice(&2.5f64.to_le_bytes());
    for triple in [[1.0f64, 0.0, 0.0], [0.0, 0.0, 1.0]] {
        out.push(0x14);
        for value in triple {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
    out.extend_from_slice(&[0x0b; 5]);
    out.push(0x11);
}

/// A degree-one sum surface of two straight profiles with its bilinear
/// solved cache at `tolerance`.
pub fn push_bilinear_sum_spline(out: &mut Vec<u8>, width: RefWidth, tolerance: f64) {
    put_name(out, "spline");
    out.extend_from_slice(&[0x0b, 0x0f]);
    put_name(out, "sum_spl_sur");
    put_int(out, width, INT, 23_100);
    for direction in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
        put_name(out, "straight");
        put_triple(out, 0x13, [0.0; 3]);
        put_triple(out, 0x14, direction);
        out.extend_from_slice(&[0x0b, 0x0b]);
    }
    put_triple(out, 0x13, [0.0; 3]);
    put_int(out, width, 0x15, 0);
    put_name(out, "nubs");
    for _ in 0..2 {
        put_int(out, width, INT, 1);
    }
    for _ in 0..4 {
        put_int(out, width, 0x15, 0);
    }
    for _ in 0..2 {
        put_int(out, width, INT, 2);
    }
    for _ in 0..2 {
        for knot in [0.0, 1.0] {
            put_double(out, knot);
            put_int(out, width, INT, 1);
        }
    }
    for pole in [
        [0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
    ] {
        for coordinate in pole {
            put_double(out, coordinate);
        }
    }
    put_double(out, tolerance);
    for _ in 0..6 {
        put_int(out, width, INT, 0);
    }
    out.extend_from_slice(&[0x0b, 0x10, 0x0b, 0x0b, 0x0b, 0x0b, 0x11]);
}

/// A spline surface whose construction is a stub.
pub fn push_stub_spline(out: &mut Vec<u8>) {
    put_name(out, "spline");
    out.extend_from_slice(&[0x0b, 0x0f]);
    put_name(out, "stub");
    out.extend_from_slice(&[0x10, 0x11]);
}

/// A spline surface that refers to the construction at `index`.
pub fn push_ref_spline(out: &mut Vec<u8>, width: RefWidth, index: i64) {
    put_name(out, "spline");
    out.push(0x0b);
    out.push(0x0f);
    put_name(out, "ref");
    put_int(out, width, INT, index);
    out.extend_from_slice(&[0x10, 0x11]);
}

/// The face, shell, lump and body of a solid on the surface record at slot
/// `surface`, in the four slots that follow it.
pub fn push_solid_on_surface(out: &mut Vec<u8>, width: RefWidth, surface: i64) {
    let face = surface + 1;
    let shell = surface + 2;
    let lump = surface + 3;
    let body = surface + 4;
    put_name(out, "face");
    for reference in [-1, -1, -1, -1, -1, shell, -1, surface] {
        put_int(out, width, REF, reference);
    }
    out.push(0x11);
    put_name(out, "shell");
    for reference in [-1, -1, -1, -1, -1, face, -1, lump] {
        put_int(out, width, REF, reference);
    }
    out.push(0x11);
    put_name(out, "lump");
    for reference in [-1, -1, -1, -1, shell, body] {
        put_int(out, width, REF, reference);
    }
    out.push(0x11);
    put_name(out, "body");
    for reference in [-1, -1, -1, lump] {
        put_int(out, width, REF, reference);
    }
    out.push(0x11);
}

// SPDX-License-Identifier: Apache-2.0
//! ASM binary (SMBH) record-token writers and shared synthetic body builders.

use std::io;

fn push_byte_counted_string(b: &mut Vec<u8>, tag: u8, s: &str) -> io::Result<()> {
    let len = u8::try_from(s.len())
        .map_err(|_| io::Error::other("ASM token string exceeds 255 bytes"))?;
    b.push(tag);
    b.push(len);
    b.extend_from_slice(s.as_bytes());
    Ok(())
}

/// Write a `0x07`-tagged length-prefixed string.
pub fn try_push_u8_string(b: &mut Vec<u8>, s: &str) -> io::Result<()> {
    push_byte_counted_string(b, 0x07, s)
}

/// Write a `0x0c`-tagged 64-bit reference.
pub fn t_ref(b: &mut Vec<u8>, v: i64) {
    b.push(0x0c);
    b.extend_from_slice(&v.to_le_bytes());
}

/// Write a `0x04`-tagged 64-bit integer.
pub fn t_long(b: &mut Vec<u8>, v: i64) {
    b.push(0x04);
    b.extend_from_slice(&v.to_le_bytes());
}

/// Write a `0x06`-tagged 64-bit float.
pub fn t_dbl(b: &mut Vec<u8>, v: f64) {
    b.push(0x06);
    b.extend_from_slice(&v.to_le_bytes());
}

/// Write a `0x13`-tagged 3D position.
pub fn t_pos(b: &mut Vec<u8>, p: [f64; 3]) {
    b.push(0x13);
    for c in p {
        b.extend_from_slice(&c.to_le_bytes());
    }
}

/// Write a `0x14`-tagged 3D vector.
pub fn t_vec(b: &mut Vec<u8>, p: [f64; 3]) {
    b.push(0x14);
    for c in p {
        b.extend_from_slice(&c.to_le_bytes());
    }
}

/// Write a `0x0d`-tagged identifier.
pub fn try_t_ident(b: &mut Vec<u8>, s: &str) -> io::Result<()> {
    push_byte_counted_string(b, 0x0d, s)
}

/// Write a `0x0e`-tagged subidentifier.
pub fn try_t_subident(b: &mut Vec<u8>, s: &str) -> io::Result<()> {
    push_byte_counted_string(b, 0x0e, s)
}

/// Write a `0x11` record terminator.
pub fn t_end(b: &mut Vec<u8>) {
    b.push(0x11);
}

/// Build the record stream of a minimal two-face body with one planar face and
/// one spline face, followed by `delta_state`.
pub fn synthetic_mixed_smbh_records() -> Vec<u8> {
    let mut r = Vec::new();

    try_t_ident(&mut r, "asmheader").expect("short ident");
    try_push_u8_string(&mut r, "231.6.3.65535").expect("short version");
    t_end(&mut r);

    try_t_ident(&mut r, "body").expect("short ident");
    t_ref(&mut r, -1);
    t_long(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, 2);
    t_ref(&mut r, -1);
    t_ref(&mut r, -1);
    t_end(&mut r);

    try_t_ident(&mut r, "region").expect("short ident");
    t_ref(&mut r, -1);
    t_long(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, 3);
    t_ref(&mut r, 1);
    t_end(&mut r);

    try_t_ident(&mut r, "shell").expect("short ident");
    t_ref(&mut r, -1);
    t_long(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, -1);
    t_ref(&mut r, 4);
    t_ref(&mut r, -1);
    t_ref(&mut r, 2);
    t_end(&mut r);

    let face = |r: &mut Vec<u8>, next: i64, first_loop: i64, surface: i64| {
        try_t_ident(r, "face").expect("short ident");
        t_ref(r, -1);
        t_long(r, -1);
        t_ref(r, -1);
        t_ref(r, next);
        t_ref(r, first_loop);
        t_ref(r, 3);
        t_ref(r, -1);
        t_ref(r, surface);
        r.push(0x0b);
        r.push(0x0b);
        t_end(r);
    };
    face(&mut r, 5, 6, 8);
    face(&mut r, -1, 7, 9);

    let lp = |r: &mut Vec<u8>, first_coedge: i64, owner_face: i64| {
        try_t_ident(r, "loop").expect("short ident");
        t_ref(r, -1);
        t_long(r, -1);
        t_ref(r, -1);
        t_ref(r, -1);
        t_ref(r, first_coedge);
        t_ref(r, owner_face);
        t_end(r);
    };
    lp(&mut r, 10, 4);
    lp(&mut r, 13, 5);

    try_t_subident(&mut r, "plane").expect("short subident");
    try_t_ident(&mut r, "surface").expect("short ident");
    t_ref(&mut r, -1);
    t_long(&mut r, -1);
    t_ref(&mut r, -1);
    t_pos(&mut r, [0.0, 0.0, 0.0]);
    t_vec(&mut r, [0.0, 0.0, 1.0]);
    t_vec(&mut r, [1.0, 0.0, 0.0]);
    r.push(0x0b);
    t_end(&mut r);

    try_t_subident(&mut r, "spline").expect("short subident");
    try_t_ident(&mut r, "surface").expect("short ident");
    t_ref(&mut r, -1);
    t_long(&mut r, -1);
    t_ref(&mut r, -1);
    t_dbl(&mut r, 0.0);
    r.push(0x0b);
    t_end(&mut r);

    let ce =
        |r: &mut Vec<u8>, next: i64, prev: i64, partner: i64, edge: i64, rev: bool, owner: i64| {
            try_t_ident(r, "coedge").expect("short ident");
            t_ref(r, -1);
            t_long(r, -1);
            t_ref(r, -1);
            t_ref(r, next);
            t_ref(r, prev);
            t_ref(r, partner);
            t_ref(r, edge);
            r.push(if rev { 0x0a } else { 0x0b });
            t_ref(r, owner);
            t_long(r, 0);
            t_ref(r, -1);
            t_end(r);
        };
    ce(&mut r, 11, 12, 13, 16, false, 6);
    ce(&mut r, 12, 10, -1, 17, false, 6);
    ce(&mut r, 10, 11, -1, 18, false, 6);
    ce(&mut r, 14, 15, 10, 16, true, 7);
    ce(&mut r, 15, 13, -1, 19, false, 7);
    ce(&mut r, 13, 14, -1, 20, false, 7);

    let edge = |r: &mut Vec<u8>, start: i64, end: i64| {
        try_t_ident(r, "edge").expect("short ident");
        t_ref(r, -1);
        t_long(r, -1);
        t_ref(r, -1);
        t_ref(r, start);
        t_dbl(r, 0.0);
        t_ref(r, end);
        t_dbl(r, 1.0);
        t_ref(r, -1);
        t_ref(r, -1);
        r.push(0x0b);
        try_push_u8_string(r, "unknown").expect("short string");
        t_end(r);
    };
    edge(&mut r, 21, 22);
    edge(&mut r, 22, 23);
    edge(&mut r, 23, 21);
    edge(&mut r, 21, 24);
    edge(&mut r, 24, 22);

    let vert = |r: &mut Vec<u8>, owning_edge: i64, index_flag: i64, point: i64| {
        try_t_ident(r, "vertex").expect("short ident");
        t_ref(r, -1);
        t_long(r, -1);
        t_ref(r, -1);
        t_ref(r, owning_edge);
        t_long(r, index_flag);
        t_ref(r, point);
        t_end(r);
    };
    vert(&mut r, 16, 0, 25);
    vert(&mut r, 16, 1, 26);
    vert(&mut r, 17, 1, 27);
    vert(&mut r, 19, 1, 28);

    for p in [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
    ] {
        try_t_ident(&mut r, "point").expect("short ident");
        t_ref(&mut r, -1);
        t_long(&mut r, -1);
        t_ref(&mut r, -1);
        t_pos(&mut r, p);
        t_end(&mut r);
    }

    try_t_ident(&mut r, "delta_state").expect("short ident");
    r
}

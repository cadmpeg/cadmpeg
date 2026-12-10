//! Face, edge, loop and vertex references.

use super::super::reader::{bad, Reader, Res, V};
use super::feature::before_named_string;
use crate::layout::identity_reference_header as header;

#[cfg(test)]
mod tests;

/// The zero bytes that end the entries of a reference in a file whose `swVersion` is below 10000.
const REF_TRAILER_BEFORE_10000: usize = 4;
const REFERENCE_HOP_LIMIT: u32 = 4096;

const MARKER: [u8; 16] = [
    0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2, 0x54, 0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2, 0x54,
];

pub(super) fn identity_reference_at(r: &Reader<'_>, at: usize) -> bool {
    r.pu32(at + header::FORM).ok() == Some(header::FORM_VALUE)
        && r.pu32(at + header::ZERO_WORD).ok() == Some(header::ZERO_WORD_VALUE)
        && r.pu32(at + header::HOP_COUNT)
            .is_ok_and(|count| count <= REFERENCE_HOP_LIMIT)
        && r.eq(at + header::MARKER, &header::MARKER_VALUE)
        && r.pu16(at + header::ZERO_TAIL).ok() == Some(header::ZERO_TAIL_VALUE)
}

/// `moFaceRef_c`, `moEdgeRef_c`, `moLoopRef_c`, `moSilhEdgeRef_c`,
/// `moSilhVertexRef_c` (`ref`).
pub(crate) fn ref_(r: &mut Reader<'_>) -> Res<V> {
    let face = r.last_class().is_some_and(|c| &*c == "moFaceRef_c");
    r.st.face = face;
    let h = r.p;
    let kind2 = r.eq(h, &[2, 0, 0, 0]);
    r.skip(if kind2 { 36 } else { 38 });
    if !r.eq(h + 20, &MARKER) {
        return Err(bad("no marker"));
    }
    let cnt = r.pu32(h + 8)?;
    if cnt > REFERENCE_HOP_LIMIT {
        return Err(bad("count"));
    }
    if kind2 {
        r.ptr(Some(&["moVertexRef_c"]))?;
    }
    for _ in 0..cnt {
        r.ptr(None)?;
    }
    if !r.zeros(r.p, 8) {
        // Below 10000 the entries end with four zero bytes; the structure after the reference
        // can begin with four more, which the eight-byte read above takes in.
        if !face && before_named_string(r) && r.zeros(r.p, 4) {
            r.skip(REF_TRAILER_BEFORE_10000);
            return Ok(V::map([("cnt", V::from(cnt))]));
        }
        return Err(bad("trailer zeros"));
    }
    r.skip(8);
    let nv = if r.p + 8 <= r.len() {
        Some(r.pu32(r.p)?)
    } else {
        None
    };
    if nv.is_some_and(|nv| (9000..=40000).contains(&nv) && nv % 100 == 0) && r.zeros(r.p + 4, 4) {
        r.skip(8);
        if r.st.face && r.zeros(r.p, 4) {
            r.skip(4);
        }
    } else if r.st.face && super::feature::ver_or(r, 99999) < 14000 && r.zeros(r.p, 4) {
        r.skip(4);
    }
    Ok(V::map([("cnt", V::from(cnt))]))
}

/// `moVertexRef_c`.
pub(crate) fn vertexref(r: &mut Reader<'_>) -> Res<V> {
    let h = r.p;
    r.skip(38);
    let cnt = r.pu32(h + 8)?;
    if !r.ffs(h, 8) || cnt > 4096 {
        return Err(bad("vertex ref header"));
    }
    for _ in 0..cnt {
        r.ptr(None)?;
    }
    if r.eq(r.p, &[2, 0, 0, 0]) && r.zeros(r.p + 4, 4) {
        r.skip(8);
    } else {
        r.expect_zeros(8, "vertex ref 8 zero")?;
    }
    let nv = r.pu32(r.p)?;
    if (9000..=40000).contains(&nv) && nv % 100 == 0 && r.zeros(r.p + 4, 4) {
        r.skip(8);
    }
    let k = r.u32()?;
    for _ in 0..k {
        r.f64()?;
        r.f64()?;
        r.f64()?;
    }
    Ok(V::from(cnt))
}

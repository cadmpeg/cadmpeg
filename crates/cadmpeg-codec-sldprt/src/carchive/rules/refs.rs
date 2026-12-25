//! Face, edge, loop and vertex references.

use super::super::reader::{bad, Ptr, Reader, Res, V};
use super::feature::{before_named_string, isclass, objat, two_handle_at, M12345, TWO_HANDLE_RUN};
use crate::framed_string::text_range;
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

/// Whether an identity-hop object (a `*IdRep_c` or `*IdRep2_c` class) starts at `at`.
pub(crate) fn hop_at(r: &Reader<'_>, at: usize) -> bool {
    let Ok(word) = r.pu16(at) else {
        return false;
    };
    let class = if word == 0xffff {
        let Ok(count) = r.pu16(at + 4) else {
            return false;
        };
        r.slice(at + 6, usize::from(count))
    } else if let Some(class) = r.tagged_class_at(at) {
        class.as_bytes()
    } else {
        return false;
    };
    class.ends_with(b"IdRep_c") || class.ends_with(b"IdRep2_c")
}

/// Whether a back-reference (a u16 index) to an earlier identity object stands at `at`.
fn back_ref_hop_at(r: &Reader<'_>, at: usize) -> bool {
    r.pu16(at)
        .ok()
        .filter(|&word| word != 0 && word < 0x7fff)
        .and_then(|word| r.objs.get(&u32::from(word)))
        .is_some_and(|class| class.ends_with("IdRep_c") || class.ends_with("IdRep2_c"))
}

/// The most zero bytes before a hop a reference writes after its counted hops.
const EXTRA_HOP_ZEROS: usize = 16;
/// The most identity hops a reference writes after its counted hops.
const EXTRA_HOPS: usize = 256;

/// The oldest version number a reference's trailer writes.
const REFERENCE_VERSION_MIN: u32 = 3000;
/// The newest version number a reference's trailer writes.
const REFERENCE_VERSION_MAX: u32 = 40000;

/// Whether `word` is a version number a reference's trailer writes: a
/// multiple of 100 from `REFERENCE_VERSION_MIN` to `REFERENCE_VERSION_MAX`.
fn reference_version(word: u32) -> bool {
    (REFERENCE_VERSION_MIN..=REFERENCE_VERSION_MAX).contains(&word) && word.is_multiple_of(100)
}

/// The zero bytes a reference's trailer writes before its version.
const TRAILER_LEAD: usize = 8;
/// The shorter zero runs that can stand before the trailer's version in place of those bytes.
const SHORT_TRAILER_LEADS: [usize; 2] = [2, 4];

/// The zero bytes of a reference's trailer at the reader's position: eight, or two or four when
/// the version and four zero bytes follow them.
fn trailer_lead(r: &Reader<'_>) -> Option<usize> {
    if r.zeros(r.p, TRAILER_LEAD) {
        return Some(TRAILER_LEAD);
    }
    SHORT_TRAILER_LEADS
        .into_iter()
        .find(|&z| r.zeros(r.p, z) && super::feature::isver(r, r.p + z) && r.zeros(r.p + z + 4, 4))
}

/// The zero bytes a reference can write between its trailer and its version.
pub(crate) const VERSION_GAPS: [usize; 3] = [2, 4, 6];
/// The zero bytes a reference can write between its trailer and its version besides those gaps.
const REFERENCE_LONG_VERSION_GAP: usize = 8;
/// The largest u32 a reference writes between two of its extra hops.
const HOP_SEPARATOR_MAX: u32 = 1;
/// The largest middle word of a three-word hop separator.
const HOP_GROUP_WORD_MAX: u32 = 16;
/// The header bytes of a reference that holds a `moVertexRef_c`.
const VERTEX_HEADER: usize = 36;
/// The hop separator u32 `1` that can follow a reference's last hop.
const LAST_HOP_SEPARATOR: [u8; 4] = [1, 0, 0, 0];
/// The u32 `2`, alone or before u32 `0`, that can follow one of a
/// reference's hops.
const HOP_WORD: [u8; 4] = [2, 0, 0, 0];
/// The zero bytes after the trailer of a face reference whose counted hops
/// hold that word.
const WORDED_FACE_TAIL: usize = 6;
/// The zero bytes after the trailer of an edge reference whose last hop
/// is followed by that word or by u32 `1`.
const WORDED_EDGE_TAIL: usize = 4;
/// The most zero bytes between the last word of a reference's tail and the face GUID that follows
/// it: the four optional zero bytes, the u16 `0` that opens the GUID's `CString` and fourteen
/// further zero bytes (§2.3).
const GUID_LEAD: usize = 20;
/// The class that writes the GUID of each of its faces itself.
const MARK_RECORD: &str = "moPMarkRecord_c";
/// The UTF-16 code units of a GUID: eight, four, four, four and twelve
/// hexadecimal digits, separated by hyphens.
const GUID_UNITS: usize = 36;
/// The code units of a GUID that hold a hyphen.
const GUID_HYPHENS: [usize; 4] = [8, 13, 18, 23];

/// Whether the Unicode `CString` at `at` holds a GUID.
fn guid_at(r: &Reader<'_>, at: usize) -> bool {
    let Some(text) = text_range(r.b, at).filter(|text| text.len() == 2 * GUID_UNITS) else {
        return false;
    };
    (0..GUID_UNITS).all(|i| {
        let Ok(unit) = r.pu16(text.start + 2 * i) else {
            return false;
        };
        if GUID_HYPHENS.contains(&i) {
            unit == u16::from(b'-')
        } else {
            u8::try_from(unit)
                .ok()
                .is_some_and(|byte| char::from(byte).is_ascii_hexdigit())
        }
    })
}

/// `moFaceRef_c`, `moEdgeRef_c`, `moLoopRef_c`, `moSilhEdgeRef_c`,
/// `moSilhVertexRef_c` (`ref`).
pub(crate) fn ref_(r: &mut Reader<'_>) -> Res<V> {
    let face = r.last_class().is_some_and(|c| &*c == "moFaceRef_c");
    let h = r.p;
    let pushed = if face && !r.eq(h, &[2, 0, 0, 0]) && r.eq(h + 20, &MARKER) {
        if let Some(&(_, start)) = r.open.last() {
            r.begin_face_ref(start, h + 20);
            true
        } else {
            false
        }
    } else {
        false
    };
    let edge = r.last_class().is_some_and(|c| &*c == "moEdgeRef_c") && r.eq(h + 20, &MARKER);
    let [mut from, _] = r.hop_marks();
    let result = ref_inner(r, &mut from);
    if edge && result.is_ok() {
        let entries = r.pu32(h + 8)?;
        r.note_edge_ref(h + 20, entries, from);
    }
    if pushed {
        r.end_face_ref(result.is_ok());
    }
    result
}

/// The index of the entry of an edge reference that names the edge itself, after the two faces
/// beside it and what lies at its two ends.
const EDGE_IDENTITY_ENTRY: u32 = 4;

/// Whether the body of a face, edge, loop or silhouette reference at `body` holds its marker.
pub(crate) fn marker_at(r: &Reader<'_>, body: usize) -> bool {
    r.eq(body + 20, &MARKER)
}

/// The body of a reference, with `from` moved past the hops of a vertex that it holds before its
/// own.
fn ref_inner(r: &mut Reader<'_>, from: &mut usize) -> Res<V> {
    let face = r.last_class().is_some_and(|c| &*c == "moFaceRef_c");
    let edge = r.last_class().is_some_and(|c| &*c == "moEdgeRef_c");
    r.st.face = face;
    let h = r.p;
    let kind2 = r.eq(h, &[2, 0, 0, 0])
        || super::feature::isclass(r, h + VERTEX_HEADER, &["moVertexRef_c"])?;
    r.skip(if kind2 { VERTEX_HEADER } else { 38 });
    if !r.eq(h + 20, &MARKER) {
        return Err(bad("no marker"));
    }
    let cnt = r.pu32(h + 8)?;
    if cnt > REFERENCE_HOP_LIMIT {
        return Err(bad("count"));
    }
    if kind2 {
        // The hops after the counted ones of the vertex are the reference's own.
        let [before, _] = r.hop_marks();
        let vertex = r.ptr(Some(&["moVertexRef_c"]))?;
        if let Ptr::Obj { value, .. } = &vertex {
            let counted = value.as_int().and_then(|n| usize::try_from(n).ok());
            *from += counted.unwrap_or(0);
        } else {
            // A pointer to an earlier vertex repeats its hops, which are not the reference's.
            r.forget_hops(before);
        }
    }
    let mut worded = false;
    let mut last_null = false;
    for entry in 0..cnt {
        let [before, _] = r.hop_marks();
        last_null = r.ptr(None)?.is_null();
        if edge && entry == EDGE_IDENTITY_ENTRY {
            r.note_edge_identity(h + 20, before);
        }
        if r.eq(r.p, &HOP_WORD) && (hop_at(r, r.p + 4) || r.zeros(r.p + 4, 8)) {
            r.skip(HOP_WORD.len());
            worded = true;
        } else if r.eq(r.p, &HOP_WORD) && r.zeros(r.p + 4, 4) && hop_at(r, r.p + 8) {
            r.skip(HOP_WORD.len() + 4);
            worded = true;
        }
    }
    let mut extra = 0;
    loop {
        if extra >= EXTRA_HOPS {
            break;
        }
        if r.zeros(r.p, 8) {
            // Zero bytes before a further hop.
            let Some(z) = (8..=EXTRA_HOP_ZEROS).find(|&z| r.zeros(r.p, z) && hop_at(r, r.p + z))
            else {
                break;
            };
            r.skip(z);
        }
        if !hop_at(r, r.p) && r.pu32(r.p)? <= HOP_SEPARATOR_MAX && hop_at(r, r.p + 4) {
            r.skip(4);
        } else if !hop_at(r, r.p)
            && r.pu32(r.p)? <= HOP_SEPARATOR_MAX
            && r.zeros(r.p + 4, 4)
            && hop_at(r, r.p + 8)
        {
            r.skip(8);
        } else if r.eq(r.p, &HOP_WORD) && hop_at(r, r.p + 4) {
            r.skip(HOP_WORD.len());
            worded = true;
        } else if !hop_at(r, r.p)
            && r.zeros(r.p, 4)
            && (r.eq(r.p + 4, &HOP_WORD) || r.pu32(r.p + 4).is_ok_and(|w| w <= HOP_SEPARATOR_MAX))
            && hop_at(r, r.p + 8)
        {
            // u32 `0` before the hop word or a separator.
            worded |= r.eq(r.p + 4, &HOP_WORD);
            r.skip(8);
        } else if r.eq(r.p, &HOP_WORD) && r.zeros(r.p + 4, 4) && hop_at(r, r.p + 8) {
            r.skip(HOP_WORD.len() + 4);
            worded = true;
        } else if !hop_at(r, r.p) && r.zeros(r.p, 2) && hop_at(r, r.p + 2) {
            r.skip(2);
        } else if !hop_at(r, r.p) && r.zeros(r.p, 6) && hop_at(r, r.p + 6) {
            // u32 `0` and u16 `0`.
            r.skip(6);
        } else if !hop_at(r, r.p)
            && r.pu32(r.p)? <= HOP_SEPARATOR_MAX
            && r.pu32(r.p + 4)? <= HOP_GROUP_WORD_MAX
            && r.pu32(r.p + 8)? <= HOP_SEPARATOR_MAX
            && hop_at(r, r.p + 12)
        {
            // Three words: a flag, a small count and a flag.
            r.skip(12);
        }
        if !hop_at(r, r.p) {
            break;
        }
        r.ptr(None)?;
        extra += 1;
    }
    if r.eq(r.p, &HOP_WORD) && r.zeros(r.p + HOP_WORD.len(), 8) {
        r.skip(HOP_WORD.len());
        worded = true;
    } else if r.zeros(r.p, 4) && r.eq(r.p + 4, &HOP_WORD) && r.zeros(r.p + 4 + HOP_WORD.len(), 8) {
        // u32 `0` before the hop word.
        r.skip(4 + HOP_WORD.len());
        worded = true;
    }
    let mut separated = worded;
    if r.eq(r.p, &LAST_HOP_SEPARATOR) && r.zeros(r.p + LAST_HOP_SEPARATOR.len(), 8) {
        r.skip(LAST_HOP_SEPARATOR.len());
        separated = true;
    }
    if !r.zeros(r.p, 8) && r.zeros(r.p, 2) && back_ref_hop_at(r, r.p + 2) && r.zeros(r.p + 4, 8) {
        // u16 `0` and a further hop written as a back-reference before the trailer.
        r.skip(2);
        r.ptr(None)?;
    }
    if !r.zeros(r.p, 8)
        && r.zeros(r.p, 4)
        && r.eq(r.p + 4, &LAST_HOP_SEPARATOR)
        && r.zeros(r.p + 4 + LAST_HOP_SEPARATOR.len(), 8)
    {
        // u32 `0` before the last hop's separator.
        r.skip(4 + LAST_HOP_SEPARATOR.len());
        separated = true;
    }
    let Some(lead) = trailer_lead(r) else {
        // Below 10000 the entries end with four zero bytes; the structure after the reference
        // can begin with four more, which the eight-byte read above takes in.
        if !face && before_named_string(r) && r.zeros(r.p, 4) {
            r.skip(REF_TRAILER_BEFORE_10000);
            return Ok(V::map([("cnt", V::from(cnt))]));
        }
        if last_null && extra == 0 {
            // A reference whose last counted hop is null ends after it, with no trailer.
            return Ok(V::map([("cnt", V::from(cnt)), ("guid", V::None)]));
        }
        return Err(bad("trailer zeros"));
    };
    r.skip(lead);
    if let Some(gap) = VERSION_GAPS
        .into_iter()
        .chain([REFERENCE_LONG_VERSION_GAP])
        .find(|&gap| {
            r.zeros(r.p, gap) && super::feature::isver(r, r.p + gap) && r.zeros(r.p + gap + 4, 4)
        })
    {
        r.skip(gap);
    }
    let nv = if r.p + 8 <= r.len() {
        Some(r.pu32(r.p)?)
    } else {
        None
    };
    let padded = !r.st.reference.unpadded_face;
    if nv.is_some_and(reference_version) && r.zeros(r.p + 4, 4) {
        r.skip(8);
        if r.st.face && padded && r.zeros(r.p, 4) {
            r.skip(4);
        }
    } else if r.st.face && padded && worded && r.zeros(r.p, WORDED_FACE_TAIL) {
        r.skip(WORDED_FACE_TAIL);
    } else if !r.st.face && separated && r.zeros(r.p, WORDED_EDGE_TAIL) {
        r.skip(WORDED_EDGE_TAIL);
    } else if r.st.face && padded && super::feature::ver_or(r, 99999) < 14000 && r.zeros(r.p, 4) {
        r.skip(4);
        if !super::feature::objat(r, r.p)
            && r.zeros(r.p, 2)
            && (super::feature::objat(r, r.p + 2) || r.eq(r.p + 2, &[0, 0, 0xff, 0xfe, 0xff]))
        {
            r.skip(2);
        }
    }
    let mut guid = V::None;
    if r.st.face && !r.open.iter().any(|(class, _)| &**class == MARK_RECORD) {
        // The face's GUID stands behind the tail bytes this reference wrote, its version among
        // them. A mark record writes the GUID of each of its faces itself.
        if let Some(z) = (0..=GUID_LEAD)
            .step_by(2)
            .find(|&z| r.zeros(r.p, z) && guid_at(r, r.p + z))
        {
            // The lead bytes are zero, so no object stands in them and the walk passes over
            // nothing.
            r.skip(z);
            guid = V::from(r.cstring()?);
        }
    }
    Ok(V::map([("cnt", V::from(cnt)), ("guid", guid)]))
}

/// The words between a vertex reference's hop chains: u32 `1` and eight zero bytes.
const VERTEX_HOP_SEPARATOR: [u8; 12] = [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

/// The largest first u32 of a vertex reference trailer.
const VERTEX_TRAILER_WORD_MAX: u32 = 3;

/// Whether a vertex reference's 8-byte trailer starts at `at`: eight zero
/// bytes, or u32 `1` to `3` and u32 `0`.
fn vertex_trailer_at(r: &Reader<'_>, at: usize) -> bool {
    r.pu32(at).is_ok_and(|word| word <= VERTEX_TRAILER_WORD_MAX) && r.zeros(at + 4, 4)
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
    let mut own_hops = None;
    loop {
        let skip = if r.eq(r.p, &VERTEX_HOP_SEPARATOR)
            && hop_at(r, r.p + VERTEX_HOP_SEPARATOR.len())
        {
            // u32 `1` and eight zero bytes before further hops.
            VERTEX_HOP_SEPARATOR.len()
        } else if !vertex_trailer_at(r, r.p) || hop_at(r, r.p + 8) {
            // Zero bytes before further hops.
            let Some(z) = (2..=EXTRA_HOP_ZEROS).find(|&z| r.zeros(r.p, z) && hop_at(r, r.p + z))
            else {
                break;
            };
            z
        } else {
            break;
        };
        r.skip(skip);
        own_hops.get_or_insert_with(|| r.snapshot());
        while hop_at(r, r.p) {
            r.ptr(None)?;
        }
    }
    if r.eq(r.p, &LAST_HOP_SEPARATOR) && vertex_trailer_at(r, r.p + LAST_HOP_SEPARATOR.len()) {
        r.skip(LAST_HOP_SEPARATOR.len());
    }
    if !vertex_trailer_at(r, r.p) {
        return Err(bad(format!("vertex ref trailer at +{}", r.p)));
    }
    if let Some(end) =
        own_hops.filter(|_| super::feature::isclass(r, r.p + 8, &["moEdgeRef_c"]).unwrap_or(false))
    {
        // The next edge follows the trailer, so the trailer and the further hops are the owning
        // edge's: the vertex ends after its counted hops, with no coordinate list.
        r.restore(end);
        return Ok(V::from(cnt));
    }
    r.skip(8);
    let nv = r.pu32(r.p)?;
    if reference_version(nv) && r.zeros(r.p + 4, 4) {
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

/// The bytes before the -12345 run in a reference block's long form.
const REF_BLOCK_LONG_LEAD: usize = 44;

/// The bytes of a handle block's -12345 run and the u32 `0` after it.
const REF_BLOCK_RUN: usize = 16;

/// Whether three u32, u32 `0` and a version number stand at the reader's position, where a
/// handle block's -12345 run and u32 `0` stand before the version.
fn words_before_version(r: &Reader<'_>) -> bool {
    r.zeros(r.p + REF_BLOCK_RUN - 4, 4) && super::feature::isver(r, r.p + REF_BLOCK_RUN)
}

/// `refblock`: a reference's handle block.
pub(crate) fn refblock(r: &mut Reader<'_>) -> Res<()> {
    if r.eq(r.p, &[0, 0, 1, 0]) && isclass(r, r.p + 4, &["moContextChainComponent_c"])? {
        r.skip(4);
        r.ptr(None)?;
        if r.zeros(r.p, 12) && !r.ffs(r.p + 12, 4) {
            r.skip(12);
        } else {
            let mut x = vec![0; 12];
            x.extend_from_slice(&[0xff; 4]);
            r.expect_bytes(&x, "ref block context -1")?;
        }
        return Ok(());
    }
    let mut z = 0;
    while r.byte(r.p + z)? == 0 {
        z += 1;
    }
    let long = r.p + z;
    if r.eq(long, &[1, 0, 0, 0])
        && r.ffs(long + 8, 4)
        && r.zeros(long + 12, 16)
        && r.zeros(long + 32, 4)
        && r.ffs(long + 36, 4)
        && r.zeros(long + 40, 4)
        && (r.eq(long + REF_BLOCK_LONG_LEAD, &M12345)
            || two_handle_at(r, long + REF_BLOCK_LONG_LEAD))
    {
        // u32 `1`, a u32, i32 `-1`, sixteen zero bytes, a u32, u32 `0`, i32 `-1` and u32 `0`.
        r.skip(z + REF_BLOCK_LONG_LEAD);
    } else if r.eq(r.p + z, &[1, 0, 0, 0])
        && (r.eq(r.p + z + 24, &M12345) || two_handle_at(r, r.p + z + 24))
    {
        r.skip(z + 8);
        r.u32()?;
        // Zero bytes, or u32 `0`, u32 `1` and u32 `0`.
        if r.zeros(r.p, 4) && r.eq(r.p + 4, &[1, 0, 0, 0]) && r.zeros(r.p + 8, 4) {
            r.skip(12);
        } else {
            r.expect_zeros(12, "ref block 12 zero")?;
        }
    } else if r.zeros(r.p, 10) && r.zeros(r.p + 14, 12) && r.eq(r.p + 26, &M12345) {
        r.skip(10);
        r.u32()?;
        r.skip(12);
    } else {
        r.expect_zeros(10, "ref block 10 zero")?;
        r.u32()?;
        r.expect_bytes(
            &[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0],
            "ref block 0 -1 0",
        )?;
    }
    if two_handle_at(r, r.p) {
        r.skip(TWO_HANDLE_RUN);
        r.u32()?;
        return r.expect_zeros(8, "ref block 8 zero after the version");
    }
    let mut m = M12345.to_vec();
    m.extend_from_slice(&[0; 4]);
    if !r.eq(r.p, &m) && words_before_version(r) {
        // Three u32 and u32 `0` in place of the -12345 run, then the version.
        r.skip(REF_BLOCK_RUN);
    } else {
        r.expect_bytes(&m, "ref block -12345")?;
    }
    version_tail(r)
}

/// The bytes of a handle-only reference before its back-reference.
const HANDLE_ONLY_LEAD: [u8; 10] = [0, 0, 1, 0, 0, 0, 0, 0, 0, 0];
/// The zero bytes between that back-reference and the handle run.
const HANDLE_ONLY_ZEROS: usize = 14;
/// The bytes from the start of a handle-only reference to its handle run.
const HANDLE_ONLY_RUN: usize = 26;

/// Whether a reference that is a handle block alone stands at the reader.
pub(crate) fn handle_only_at(r: &Reader<'_>) -> bool {
    r.eq(r.p, &HANDLE_ONLY_LEAD) && r.eq(r.p + HANDLE_ONLY_RUN, &M12345)
}

/// The handle block of a reference that writes no reference object: u16 `0`,
/// u32 `1`, u32 `0`, a back-reference, fourteen zero bytes, three i32
/// `-12345`, u32 `0` and the version with its tail.
pub(crate) fn handle_only(r: &mut Reader<'_>) -> Res<()> {
    r.skip(HANDLE_ONLY_LEAD.len());
    r.ptr(None)?;
    r.expect_zeros(HANDLE_ONLY_ZEROS, "handle-only reference zero bytes")?;
    r.skip(M12345.len());
    r.expect_zeros(4, "handle-only reference u32 0")?;
    version_tail(r)
}

/// The version that follows a handle run, twelve zero bytes and, in one form,
/// i32 `-1`.
fn version_tail(r: &mut Reader<'_>) -> Res<()> {
    r.u32()?;
    r.expect_zeros(12, "handle block 12 zero")?;
    if r.ffs(r.p, 4) {
        r.skip(4);
    }
    Ok(())
}

/// The zero bytes before a mark record's back-reference count after its GUID entries.
const PMARK_GUID_REFS_LEAD: usize = 8;
/// The zero bytes after those back-references.
const PMARK_GUID_REFS_TAIL: usize = 4;
/// The most back-references after a mark record's GUID entries.
const PMARK_GUID_REFS: u16 = 4096;

/// The back-references at `at` after a mark record's GUID entries and where they end: eight
/// zero bytes, a u16 count, that many back-references to earlier objects (a u16, or `ff 7f` and
/// a u32) and four zero bytes.
pub(crate) fn pmark_guid_refs_at(r: &Reader<'_>, at: usize) -> Option<(Vec<u32>, usize)> {
    let n = r.pu16(at + PMARK_GUID_REFS_LEAD).ok()?;
    if !r.zeros(at, PMARK_GUID_REFS_LEAD) || !(1..=PMARK_GUID_REFS).contains(&n) {
        return None;
    }
    let mut q = at + PMARK_GUID_REFS_LEAD + 2;
    let mut refs = Vec::new();
    for _ in 0..n {
        let w = r.pu16(q).ok()?;
        let index = if w == 0x7fff {
            let long = r.pu32(q + 2).ok()?;
            q += 6;
            long
        } else {
            q += 2;
            u32::from(w)
        };
        if index == 0
            || index & 0x8000_0000 != 0
            || (w != 0x7fff && w & 0x8000 != 0)
            || index >= r.counter
        {
            return None;
        }
        refs.push(index);
    }
    r.zeros(q, PMARK_GUID_REFS_TAIL)
        .then_some((refs, q + PMARK_GUID_REFS_TAIL))
}

/// How far the words of a derived feature reference's feature can run before its `moFR_c`.
const DERIVED_FIELDS_REACH: usize = 256;

/// `moDerivedFeatRef_w`: a feature of the source part of a derived part, its `moFR_c`, a u32 and
/// the feature's data object.
pub(crate) fn derivedfeatref(r: &mut Reader<'_>) -> Res<V> {
    let feature = r.ptr(None)?;
    if r.ffs(r.p, 4) && isclass(r, r.p + 4, &["moFR_c"])? {
        // i32 `-1` after the feature's component.
        r.skip(4);
    } else if let Some(at) = (r.p..r.p + DERIVED_FIELDS_REACH)
        .find(|&q| r.ffs(q, 4) && isclass(r, q + 4, &["moFR_c"]).unwrap_or(false))
        .filter(|&at| !(r.p..at).any(|q| objat(r, q)))
    {
        // The feature's words and handle block, which end with i32 `-1`, before its `moFR_c`.
        r.p = at + 4;
    }
    let fr = r.ptr(Some(&["moFR_c"]))?;
    let word = r.u32()?;
    if r.zeros(r.p, 2) && objat(r, r.p + 2) {
        // u16 `0` before the feature's data object.
        r.skip(2);
    }
    let data = r.ptr(None)?;
    Ok(V::map([
        ("feature", V::from(feature)),
        ("fr", V::from(fr)),
        ("word", V::from(word)),
        ("data", V::from(data)),
    ]))
}

/// The most identifiers a body selector in a framed block lists.
const SELECTOR_WORD_IDS: u32 = 4096;
/// How far words without `ff` bytes, or a handle block, run after such a selector before the
/// next object.
const SELECTOR_WORDS_REACH: usize = 200;

/// The u16 that opens a long class tag.
const LONG_TAG: u16 = 0x7fff;

/// The next object after a body selector at the reader's position and the words that follow it:
/// a u32 count, that many u32 identifiers, three u32, then words without `ff` bytes.
pub(crate) fn selector_words_end(r: &Reader<'_>) -> Option<usize> {
    let n = r.pu32(r.p).ok()?;
    if !(1..=SELECTOR_WORD_IDS).contains(&n) {
        return None;
    }
    let ids = usize::try_from(n).ok()?;
    if !(0..ids).all(|i| {
        r.pu32(r.p + 4 + 4 * i)
            .is_ok_and(|id| id != 0 && u16::try_from(id).is_ok())
    }) {
        return None;
    }
    let words = r.p + 4 + 4 * ids + 12;
    if (r.p..words)
        .any(|q| r.pu16(q).is_ok_and(|word| word == LONG_TAG) && r.tagged_class_at(q).is_some())
    {
        // A long class tag opens an object among these bytes: they are no selector.
        return None;
    }
    (words..words + SELECTOR_WORDS_REACH)
        .find(|&q| objat(r, q))
        .filter(|&q| {
            let between = r.slice(words, q - words);
            // Words without `ff` bytes, or a reference handle block (its i32 `-12345` run).
            !between.contains(&0xff) || between.windows(8).any(|w| w == &M12345[..8])
        })
}

/// The most zero bytes before a counted word list in a framed block.
const COUNTED_WORDS_LEAD: usize = 128;
/// The fewest words such a list holds.
const COUNTED_WORDS_MIN: u16 = 8;
/// The largest word such a list holds.
const COUNTED_WORD_MAX: u32 = 0xffff;

/// The end of zero bytes, a u16 count and that many small u32 at the reader's position (a
/// framed block's index list): no objects among them.
pub(crate) fn counted_words_end(r: &Reader<'_>) -> Option<usize> {
    let start = (0..=COUNTED_WORDS_LEAD)
        .take_while(|&z| r.zeros(r.p, z))
        .last()
        .map(|z| r.p + z)?;
    let n = r.pu16(start).ok().filter(|&n| n >= COUNTED_WORDS_MIN)?;
    let words = start + 2;
    let end = words + 4 * usize::from(n);
    (end <= r.len()
        && (0..usize::from(n)).all(|i| r.pu32(words + 4 * i).is_ok_and(|w| w <= COUNTED_WORD_MAX))
        && !r.zeros(words, 4 * usize::from(n)))
    .then_some(end)
}

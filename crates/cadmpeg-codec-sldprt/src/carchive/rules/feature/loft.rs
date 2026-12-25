// SPDX-License-Identifier: Apache-2.0
//! Lofts and loft cuts (`moBlend_c`, `moBlendCut_c`).

use super::{
    bodies_with_selectors, bodyhead, feature, framed_members, isclass, objat, units, PMARK,
};
use crate::carchive::reader::{bad, Reader, Res, V};

/// The most bytes a loft's block spans between its objects.
const LOFT_FRAME_REACH: usize = 32768;

/// The classes a loft's block holds among its values.
const LOFT_MEMBERS: &[&str] = &[
    "moGeneralCurveRef_w",
    "moCompEntGroup_c",
    "moContourChooser_c",
    "moWireContact_c",
    "moLoftSynchRef_c",
    "moCompProfile_c",
    "moCompEdge_c",
    "moCompFace_c",
];

/// The u32 `1` and u16 `1` before a loft cut's units.
const LOFT_CUT_UNITS_LEAD: [u8; 6] = [1, 0, 0, 0, 1, 0];

/// The bytes that end a solid loft, after the word that states whether it merges its result. Its
/// 201-byte options block ends with four zero bytes more.
const LOFT_ENDS: [&[u8]; 2] = [&[1; 5], &[1, 1, 1, 1, 1, 0, 0, 0, 0]];

/// Keep the merge word of the solid loft (`moBlend_c`) that ends at the read position.
pub(crate) fn note_merge(r: &mut Reader<'_>) {
    let name = r.open.last().and_then(|(_, at)| r.names.get(at).cloned());
    let mut ends = LOFT_ENDS.iter().filter_map(|end| {
        let at = r.p.checked_sub(end.len())?;
        r.eq(at, end).then_some(at)
    });
    let end = ends.next();
    let word = end.and_then(|end| r.pu32(end.checked_sub(size_of::<u32>())?).ok());
    if let (Some(name), Some(word)) = (name, word) {
        r.loft_merges.push((name, word));
    }
}

/// `moBlend_c`, `moBlendCut_c`: a loft or a loft cut: a feature, a body head,
/// the profile ids, a closing id, the option words (a loft cut's units), a
/// mark record, the profile curves, the wire contact pairs and a block that
/// ends at the next named object. The block is open item EV-10.
pub(crate) fn loft(r: &mut Reader<'_>) -> Res<V> {
    let class = r.last_class().map_or_else(String::new, |c| c.to_string());
    let mut n = feature(r, &class)?;
    let head = bodyhead(r, &class)?;
    let (profiles, closing) = if isclass(r, r.p, PMARK)? {
        (V::None, 0)
    } else {
        let profiles = loft_ids(r)?;
        let closing = r.u32()?;
        r.expect_zeros(8, "loft zeros after the profile ids")?;
        if r.eq(r.p, &[1, 0, 0, 0]) && isclass(r, r.p + 4, PMARK)? {
            // u32 `1` and the mark record, without option words.
            r.skip(4);
        } else if r.eq(r.p, &LOFT_CUT_UNITS_LEAD) {
            // A loft cut's u32 `1` and u16 `1`, then its per-body units.
            r.skip(LOFT_CUT_UNITS_LEAD.len());
            units(r)?;
        } else {
            r.expect_bytes(&LOFT_OPTIONS, "loft options")?;
        }
        (profiles, closing)
    };
    let mark = r.ptr(Some(PMARK))?;
    r.u32()?;
    let k = r.u16()?;
    let mut curves = Vec::new();
    for _ in 0..k {
        curves.push(V::from(r.ptr(None)?));
    }
    let c = r.u16()?;
    let mut contacts = Vec::new();
    for _ in 0..c {
        let contact = r.ptr(Some(&["moWireContact_c"]))?;
        let curve = r.ptr(None)?;
        contacts.push(V::List(vec![V::from(contact), V::from(curve)]));
    }
    let at = r.p;
    let mut parts = Vec::new();
    framed_members(r, &mut parts, LOFT_MEMBERS, LOFT_FRAME_REACH, false)?;
    let block = r.slice(at, r.p - at).to_vec();
    n.set("head", head);
    n.set("profiles", profiles);
    n.set("closing", V::from(closing));
    n.set("mark", V::from(mark));
    n.set("curves", V::from(curves));
    n.set("contacts", V::from(contacts));
    n.set("parts", V::from(parts));
    n.set("block", V::Bytes(block));
    Ok(n)
}

/// The bytes after a loft's closing id and zero bytes: u32 `1` and the
/// option words.
const LOFT_OPTIONS: [u8; 30] = [
    1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0,
];
/// The most profile ids a loft holds.
const LOFT_PROFILES: u32 = 1024;

/// A loft's u32 profile count and that many u32 profile ids.
fn loft_ids(r: &mut Reader<'_>) -> Res<V> {
    let n = r.u32()?;
    if n > LOFT_PROFILES {
        return Err(bad(format!("loft profile count {n}")));
    }
    let mut ids = Vec::new();
    for _ in 0..n {
        ids.push(V::from(r.u32()?));
    }
    Ok(V::from(ids))
}

/// The zero bytes before u32 `1` in a body head that lists bodies after that word.
pub(super) const BODY_LIST_HEAD_ZEROS: usize = 10;
/// The most bodies such a head lists.
const BODY_LIST_HEAD_BODIES: u16 = 64;

/// Whether ten zero bytes, u32 `1`, u32 `1`, a u16 count and an object stand at `at`.
pub(super) fn body_list_head_at(r: &Reader<'_>, at: usize) -> bool {
    let words = at + BODY_LIST_HEAD_ZEROS;
    r.zeros(at, BODY_LIST_HEAD_ZEROS)
        && r.eq(words, &[1, 0, 0, 0])
        && r.eq(words + 4, &[1, 0, 0, 0])
        && r.pu16(words + 8)
            .is_ok_and(|n| (1..=BODY_LIST_HEAD_BODIES).contains(&n))
        && objat(r, words + 10)
}

/// The bodies of such a head after its first u32 `1`: u32 `1`, a u16 count and that many bodies, a
/// body selector before each body after the first.
pub(super) fn head_bodies(r: &mut Reader<'_>) -> Res<V> {
    r.skip(4);
    bodies_with_selectors(r).map(V::from)
}

#[cfg(test)]
mod tests {
    use crate::test_support::carchive::read_with;

    #[test]
    fn the_merge_word_of_a_loft_stands_before_five_bytes_of_one() {
        let merge = |bytes: &[u8]| {
            read_with(bytes, None, |reader| {
                reader.open.push(("moBlend_c".into(), 0));
                reader.names.insert(0, "Loft1".to_owned());
                reader.p = bytes.len();
                super::note_merge(reader);
                reader.loft_merges.clone()
            })
        };
        let ends =
            |word: u8, last: u8| [&[1, 0, 0, 0, word, 0, 0, 0][..], &[1, 1, 1, 1, last]].concat();
        assert_eq!(merge(&ends(0, 1)), [("Loft1".to_owned(), 0)]);
        assert_eq!(merge(&ends(2, 1)), [("Loft1".to_owned(), 2)]);
        let block = [&ends(1, 1)[..], &[0; 4]].concat();
        assert_eq!(merge(&block), [("Loft1".to_owned(), 1)]);
        assert_eq!(merge(&ends(1, 0)), []);
        assert_eq!(merge(&[1; 5]), []);
    }
}
